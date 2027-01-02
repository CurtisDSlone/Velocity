#![cfg(unix)]
//! `check` keeps what the module scan found while nothing it follows from has changed. A kept
//! answer must be the answer a fresh scan would give, so every test here asks two things: is
//! the kept answer used, and is it dropped the moment something it depends on changes.
//!
//! Whether a check used what was kept cannot be seen in a report that is right either way. So
//! the tests write a finding of their own into the cache, under the key that is there: a
//! check that reports it read the cache, and one that does not scanned afresh.
use serde_json::Value;
use std::{fs, path::Path, process::Command};

const CONFIG: &str = r#"
[project]
id = "app"
[policy]
hash = "p"
[[components]]
id = "Runner"
required_ports = ["stream"]
transitions = ["stream.run.v1"]
[[ports]]
id = "stream"
contract = "Stream"
dispatch = "static"
lifecycle = "transient"
thread_safety = "local"
[[bindings]]
component = "Runner"
port = "stream"
implementation = "Tokens"
crate_name = "app"
crate_version = "0.1.0"
feature_hash = "none"
mode = "replay"
dispatch = "static"
lifecycle = "transient"
thread_safety = "local"
[[tests]]
id = "stream"
transition = "stream.run.v1"
binding = "Runner.stream"
command = ["sh","test.sh"]

[[modules]]
name = "crate"
uses = ["a"]
[[modules]]
name = "a"
uses = ["b"]
[[modules]]
name = "b"
"#;

const PLANTED: &str = "planted by the test: only the cache says this";

/// An application of three modules that keep to what `[[modules]]` lets them name.
fn project() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir_all(root.path().join("velocity/policies")).unwrap();
    fs::create_dir_all(root.path().join("src")).unwrap();
    let write = |name: &str, body: &str| fs::write(root.path().join(name), body).unwrap();
    write("Velocity.toml", CONFIG);
    write(
        "velocity/policies/stream.yaml",
        include_str!("fixtures/stream.yaml"),
    );
    write(
        "test.sh",
        r#"printf '{"kind":"monitor","transitions":["stream.run.v1"],"outline":"ran"}' > "$VELOCITY_TRACE_DIR/stream.json"
"#,
    );
    write(
        "Cargo.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\nserde = \"1\"\n",
    );
    write(
        "src/main.rs",
        "mod a;\nmod b;\n\nfn main() {\n    a::go();\n}\n",
    );
    write("src/a.rs", "pub fn go() {\n    crate::b::help();\n}\n");
    write("src/b.rs", "pub fn help() {}\n");
    root
}

fn check_in(root: &Path, store: &str) -> (bool, Value) {
    let out = Command::new(env!("CARGO_BIN_EXE_cargo-velocity"))
        .current_dir(root)
        .args(["check", "--json"])
        .arg(format!("--store={store}"))
        .output()
        .unwrap();
    let report = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e} {out:?}"));
    (out.status.success(), report)
}

fn check(root: &Path) -> (bool, Value) {
    check_in(root, ".velocity-store")
}

fn cache(root: &Path) -> Value {
    let kept = fs::read(root.join(".velocity-store/cache/modules.json")).unwrap();
    serde_json::from_slice(&kept).unwrap()
}

/// The key the one kept answer is under.
fn key(root: &Path) -> String {
    let kept = cache(root);
    let entries = kept.as_object().unwrap();
    assert_eq!(entries.len(), 1, "{kept}");
    entries.values().next().unwrap()[0].as_str().unwrap().into()
}

/// Puts a finding no scan would make into the kept answer, leaving its key as it is.
fn plant(root: &Path) {
    let mut kept = cache(root);
    for entry in kept.as_object_mut().unwrap().values_mut() {
        entry[1]["violations"] = serde_json::json!([PLANTED]);
    }
    fs::write(
        root.join(".velocity-store/cache/modules.json"),
        kept.to_string(),
    )
    .unwrap();
}

fn planted(report: &Value) -> bool {
    report["modules"]["violations"] == serde_json::json!([PLANTED])
}

#[test]
fn what_the_module_scan_found_is_kept_while_nothing_it_follows_from_changes() {
    let root = project();
    let (ok, first) = check(root.path());
    assert!(ok, "{first}");
    assert_eq!(first["modules"]["violations"], serde_json::json!([]));
    let kept_under = key(root.path());

    // Nothing changed: the kept answer is the one reported, and it is what a scan gave.
    let (ok, again) = check(root.path());
    assert!(ok);
    assert_eq!(again["modules"].to_string(), first["modules"].to_string());
    assert_eq!(key(root.path()), kept_under);
    plant(root.path());
    let (ok, served) = check(root.path());
    assert!(planted(&served), "{}", served["modules"]);
    // A finding fails the check from the cache as it would from a scan.
    assert!(!ok);

    // Each of these is something the answer follows from. After each the check scans afresh:
    // what was planted is gone, the answer is the true one, and it is kept under a new key.
    let edit = |name: &str, change: &dyn Fn(&str) -> String| {
        let path = root.path().join(name);
        let text = fs::read_to_string(&path).unwrap_or_default();
        fs::write(path, change(&text)).unwrap();
    };
    type Change<'a> = (&'a str, &'a str, &'a dyn Fn(&str) -> String);
    let changes: [Change; 6] = [
        ("a source file", "src/b.rs", &|text| {
            format!("{text}// a comment\n")
        }),
        ("a new source file", "src/b/inner.rs", &|_| {
            "pub fn deep() {}\n".to_owned()
        }),
        (
            "a file renamed in effect: the same text elsewhere",
            "src/b/other.rs",
            &|_| "pub fn deep() {}\n".to_owned(),
        ),
        ("an entry under [[modules]]", "Velocity.toml", &|text| {
            text.replace(
                "name = \"a\"\nuses = [\"b\"]",
                "name = \"a\"\nuses = [\"b\"]\ncrates = [\"serde\"]",
            )
        }),
        ("the order of the entries", "Velocity.toml", &|text| {
            let (rest, last) = text.rsplit_once("[[modules]]").unwrap();
            let (rest, middle) = rest.rsplit_once("[[modules]]").unwrap();
            format!("{rest}[[modules]]{last}[[modules]]{middle}")
        }),
        ("the manifest", "Cargo.toml", &|text| {
            format!("{text}toml = \"0.8\"\n")
        }),
    ];
    let mut keys = vec![kept_under];
    for (about, name, change) in changes {
        plant(root.path());
        if let Some(parent) = root.path().join(name).parent() {
            fs::create_dir_all(parent).unwrap();
        }
        edit(name, change);
        let (_, fresh) = check(root.path());
        assert!(!planted(&fresh), "{about}: {}", fresh["modules"]);
        assert_eq!(
            fresh["modules"]["violations"],
            serde_json::json!([]),
            "{about}"
        );
        let now = key(root.path());
        assert!(!keys.contains(&now), "{about}");
        keys.push(now);
        // And the fresh answer is the one kept: the next check reports it again.
        let (_, kept) = check(root.path());
        assert_eq!(
            kept["modules"].to_string(),
            fresh["modules"].to_string(),
            "{about}"
        );
    }
}

#[test]
fn a_violation_is_reported_from_the_cache_exactly_as_a_scan_reports_it() {
    let root = project();
    // `a` names a crate its entry does not list, and `b` names a module it may not.
    fs::write(
        root.path().join("src/a.rs"),
        "use serde::Serialize;\n\npub fn go() {\n    crate::b::help();\n}\n",
    )
    .unwrap();
    fs::write(
        root.path().join("src/b.rs"),
        "pub fn help() {\n    crate::a::go();\n}\n",
    )
    .unwrap();
    let (ok, scanned) = check(root.path());
    assert!(!ok);
    assert_eq!(
        scanned["modules"]["violations"],
        serde_json::json!([
            "app/src/a.rs:1 a names the crate serde, which its `crates` does not list",
            "app/src/b.rs:2 b names the module a, which its `uses` does not list",
        ])
    );
    let (ok, kept) = check(root.path());
    assert!(!ok);
    assert_eq!(kept["modules"].to_string(), scanned["modules"].to_string());
    assert_eq!(kept["ok"], false);
    // A store with nothing kept scans, and says the same thing byte for byte.
    let (ok, elsewhere) = check_in(root.path(), "another-store");
    assert!(!ok);
    assert_eq!(
        elsewhere["modules"].to_string(),
        kept["modules"].to_string()
    );

    // Putting the code right is seen at once: the kept violation does not outlive its cause.
    fs::write(root.path().join("src/b.rs"), "pub fn help() {}\n").unwrap();
    let (_, mended) = check(root.path());
    assert_eq!(
        mended["modules"]["violations"],
        serde_json::json!([
            "app/src/a.rs:1 a names the crate serde, which its `crates` does not list"
        ])
    );
}

#[test]
fn a_cache_that_cannot_be_read_is_a_scan_and_not_an_error() {
    let root = project();
    let (ok, first) = check(root.path());
    assert!(ok);
    fs::write(
        root.path().join(".velocity-store/cache/modules.json"),
        "not json",
    )
    .unwrap();
    let (ok, again) = check(root.path());
    assert!(ok);
    assert_eq!(again["modules"].to_string(), first["modules"].to_string());
    // What it found is kept again.
    key(root.path());
}
