#![cfg(unix)]
//! A crate used outside a binding is named by the next check unless it is declared free of
//! effects, and a declaration counts for what a person accepted: through the command itself.
//! Once a person has accepted a list, a crate that is not in it fails the check.
//! The crates are stand-ins in a vendored registry, so nothing is fetched.
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};
use velocity_store::{Object, ObjectKind, Store};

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
package = "app"
command = ["sh","test.sh"]
"#;

const MANIFEST: &str = "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n\n[dependencies]\n";

const BINDING: &str = "\
#[binding(port = PORT, mode = \"production\")]
pub struct Live { client: reqwest::Client }
#[binding]
impl Web for Live {
    fn get(&self, url: &str) -> String { fetch(url) }
}
fn fetch(url: &str) -> String { reqwest::get(url) }
";

const FREE: &str =
    "[[effect_free]]\ncrate = \"serde-like\"\nreason = \"turns values into text and back\"\n";

/// An application whose one test passes, with crates named `reqwest`, `serde-like`, `rand`
/// and `builder` to depend on.
fn project(dependencies: &str) -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    let at = |name: &str| root.path().join(name);
    for directory in ["velocity/policies", "src", ".cargo"] {
        fs::create_dir_all(at(directory)).unwrap();
    }
    for package in ["reqwest", "serde-like", "rand", "builder"] {
        let vendored = at("vendor").join(package);
        fs::create_dir_all(vendored.join("src")).unwrap();
        let manifest = format!("[package]\nname = \"{package}\"\nversion = \"1.0.0\"\n");
        fs::write(vendored.join("Cargo.toml"), manifest).unwrap();
        fs::write(vendored.join("src/lib.rs"), "").unwrap();
        fs::write(vendored.join(".cargo-checksum.json"), "{\"files\":{}}").unwrap();
    }
    fs::write(
        at(".cargo/config.toml"),
        "[source.crates-io]\nreplace-with = \"vendored\"\n[source.vendored]\ndirectory = \"vendor\"\n",
    )
    .unwrap();
    fs::write(at("Velocity.toml"), CONFIG).unwrap();
    fs::write(at("Cargo.toml"), format!("{MANIFEST}{dependencies}")).unwrap();
    fs::write(at("src/lib.rs"), "pub mod pricing;\npub mod web;\n").unwrap();
    fs::write(at("src/pricing.rs"), "pub fn go() {}\n").unwrap();
    fs::write(at("src/web.rs"), BINDING).unwrap();
    fs::write(
        at("velocity/policies/stream.yaml"),
        include_str!("fixtures/stream.yaml"),
    )
    .unwrap();
    fs::write(
        at("test.sh"),
        r#"printf '{"kind":"monitor","transitions":["stream.run.v1"],"outline":"ran"}' > "$VELOCITY_TRACE_DIR/stream.json"
"#,
    )
    .unwrap();
    root
}

fn run(root: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_cargo-velocity"))
        .current_dir(root)
        .args(args)
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap()
}

/// A check that passes.
fn check(root: &Path) -> Value {
    checked(root, 0)
}

/// A check that ends with `code`, and whose report says the same.
fn checked(root: &Path, code: i32) -> Value {
    let out = run(root, &["check", "--json"]);
    assert_eq!(out.status.code(), Some(code), "{out:?}");
    let report = read(&out);
    assert_eq!(report["ok"], code == 0);
    report
}

fn read(out: &std::process::Output) -> Value {
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e} {out:?}"))
}

/// What `bootstrap` records for a person at a terminal, which a test has none of.
fn accept(root: &Path, entries: Value) {
    let store = Store::open(root.join(".velocity-store")).unwrap();
    let id = store
        .put(&Object {
            kind: ObjectKind::Manifest,
            payload: serde_json::to_vec(&json!({"kind": "effect_free", "effect_free": entries}))
                .unwrap(),
        })
        .unwrap();
    let before = store.read_ref("effect_free/accepted").unwrap();
    store
        .compare_and_swap_ref("effect_free/accepted", before.as_ref(), &id)
        .unwrap();
}

fn diagnostic<'a>(report: &'a Value, code: &str) -> Option<&'a Value> {
    let all = report["diagnostics"].as_array().unwrap();
    all.iter().find(|finding| finding["code"] == code)
}

#[test]
fn a_network_crate_called_outside_a_binding_is_named_by_the_next_check() {
    let root = project("");
    let root = root.path();
    let report = check(root);
    assert_eq!(report["crates"]["unclassified"], json!([]));

    // The crate is added and used by the binding alone. It needs no word from anyone.
    fs::write(
        root.join("Cargo.toml"),
        format!("{MANIFEST}reqwest = \"1\"\n"),
    )
    .unwrap();
    let report = check(root);
    assert_eq!(report["crates"]["unclassified"], json!([]));
    assert_eq!(report["crates"]["only_in_bindings"], json!(["reqwest"]));
    assert!(diagnostic(&report, "unclassified_crate").is_none());
    assert!(!report["next"].to_string().contains("reqwest"));

    // Then it is called from ordinary code.
    fs::write(
        root.join("src/pricing.rs"),
        "use reqwest::Client;\n\npub fn go() {\n    let _ = Client::new();\n}\n",
    )
    .unwrap();
    // Said on every check, from the scan and from what the scan kept.
    for _ in 0..2 {
        let report = check(root);
        assert_eq!(
            report["crates"]["unclassified"],
            json!([{"crate": "reqwest", "uses": ["./src/pricing.rs:4 reqwest::Client::new"]}])
        );
        assert_eq!(report["review"], "available");
        let found = diagnostic(&report, "unclassified_crate").expect("a diagnostic");
        assert_eq!(found["severity"], "review");
        assert_eq!(found["evidence"], "/crates/unclassified/0");
        let said = report["next"].to_string();
        assert!(
            said.contains("reqwest at ./src/pricing.rs:4 reqwest::Client::new")
                && said.contains("behind a port")
                && said.contains("[[effect_free]]")
                && said.contains("does not fail the check"),
            "{said}"
        );
    }
    let out = run(root, &["check"]);
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(
        said.contains(
            "unclassified crate: reqwest is used outside a binding at ./src/pricing.rs:4 reqwest::Client::new"
        ),
        "{said}"
    );
}

#[test]
fn a_crate_is_known_by_its_own_name_whatever_it_is_renamed_to() {
    let root = project(
        "serde-like = { package = \"reqwest\", version = \"1\" }\n\
         luck = { package = \"rand\", version = \"1\", optional = true }\n\
         [dev-dependencies]\nserde_like_dev = { package = \"serde-like\", version = \"1\" }\n\
         [build-dependencies]\nbuilder = \"1\"\n",
    );
    let root = root.path();
    fs::write(
        root.join("src/pricing.rs"),
        "pub fn go() {\n    serde_like::get(\"a\");\n    #[cfg(feature = \"luck\")]\n    luck::random();\n}\n",
    )
    .unwrap();
    // An entry for the name it goes by here says nothing about the crate it is.
    fs::write(root.join("Velocity.toml"), format!("{CONFIG}{FREE}")).unwrap();
    let report = check(root);
    assert_eq!(
        report["crates"]["unclassified"],
        json!([
            {"crate": "rand", "uses": ["./src/pricing.rs:4 luck::random"]},
            {"crate": "reqwest", "uses": ["./src/pricing.rs:2 serde_like::get"]},
        ])
    );
    // A crate only tests or the build script use is not one the shipped code can name.
    assert_eq!(report["crates"]["not_named"], json!([]));
    assert!(
        report["next"]
            .to_string()
            .contains("[[effect_free]] serde-like in Velocity.toml is no direct dependency"),
        "{}",
        report["next"]
    );
}

#[test]
fn a_helper_package_is_read_like_the_application_and_its_crates_are_asked_about() {
    let root = project("helper = { path = \"helper\" }\n");
    let root = root.path();
    fs::create_dir_all(root.join("helper/src")).unwrap();
    fs::write(
        root.join("helper/Cargo.toml"),
        "[package]\nname = \"helper\"\nversion = \"0.1.0\"\n[dependencies]\nreqwest = \"1\"\n",
    )
    .unwrap();
    fs::write(
        root.join("helper/src/lib.rs"),
        "pub fn fetch() { reqwest::get(\"a\"); }\n",
    )
    .unwrap();
    fs::write(
        root.join("src/pricing.rs"),
        "pub fn go() { helper::fetch(); }\n",
    )
    .unwrap();
    assert_eq!(
        check(root)["crates"]["unclassified"],
        json!([{"crate": "reqwest", "uses": ["helper/src/lib.rs:1 reqwest::get"]}])
    );
}

#[test]
fn an_entry_counts_for_what_a_person_accepted() {
    let root = project("serde-like = \"1\"\n");
    let root = root.path();
    fs::write(
        root.join("src/pricing.rs"),
        "#[derive(serde_like::Serialize)]\npub struct Price;\n",
    )
    .unwrap();
    assert_eq!(
        check(root)["crates"]["unclassified"][0]["crate"],
        "serde-like"
    );

    // Proposed: the check follows the file and says that nobody has accepted it.
    let config = format!("{CONFIG}{FREE}");
    fs::write(root.join("Velocity.toml"), &config).unwrap();
    let report = check(root);
    assert_eq!(report["crates"]["unclassified"], json!([]));
    assert_eq!(
        report["crates"]["effect_free"],
        json!([{"crate": "serde-like", "reason": "turns values into text and back", "accepted": false, "uses": 1}])
    );
    assert_eq!(report["crates"]["effect_free_accepted"], false);
    assert_eq!(report["review"], "available");
    let said = report["next"].to_string();
    assert!(
        said.contains("declares serde-like and no person has accepted that yet")
            && said.contains("cargo velocity bootstrap"),
        "{said}"
    );

    // `bootstrap` with no terminal selects a composition and accepts nothing.
    let out = run(root, &["bootstrap", ".velocity-store", "Velocity.toml"]);
    assert!(out.status.success(), "{out:?}");
    assert!(!String::from_utf8_lossy(&out.stdout).contains("accepted"));
    assert_eq!(
        check(root)["crates"]["effect_free_accepted"],
        false,
        "nothing an agent can run accepts an entry"
    );

    // Accepted by a person: nothing more to say.
    accept(
        root,
        json!([{"crate": "serde-like", "reason": "turns values into text and back"}]),
    );
    let report = check(root);
    assert_eq!(report["crates"]["effect_free"][0]["accepted"], true);
    assert_eq!(report["crates"]["effect_free_change"], json!([]));
    assert!(!report["next"].to_string().contains("[[effect_free]]"));
    assert!(diagnostic(&report, "effect_free_change").is_none());

    // Another entry, a new reason and a removed entry are each announced first on every check.
    fs::write(
        root.join("Velocity.toml"),
        format!("{config}[[effect_free]]\ncrate = \"reqwest\"\nreason = \"it is fine\"\n"),
    )
    .unwrap();
    for _ in 0..2 {
        let report = check(root);
        assert_eq!(
            report["crates"]["effect_free_change"],
            json!(["added reqwest: it is fine"])
        );
        let first = report["next"][1].as_str().unwrap();
        assert!(
            first.contains("is not what a person accepted (added reqwest: it is fine)")
                && first.contains("a person's decision")
                && first.contains("cargo velocity bootstrap"),
            "{first}"
        );
        let found = diagnostic(&report, "effect_free_change").expect("a diagnostic");
        assert_eq!(found["evidence"], "/crates/effect_free_change/0");
    }
    fs::write(
        root.join("Velocity.toml"),
        config.replace("turns values into text and back", "pure"),
    )
    .unwrap();
    let report = check(root);
    assert_eq!(report["crates"]["effect_free"][0]["accepted"], false);
    assert_eq!(
        report["crates"]["effect_free_change"],
        json!([
            "changed serde-like: the reason was \"turns values into text and back\" and is \"pure\""
        ])
    );
    // Without its entry the crate is one the accepted list does not have.
    fs::write(root.join("Velocity.toml"), CONFIG).unwrap();
    let report = checked(root, 1);
    assert_eq!(
        report["crates"]["effect_free_change"],
        json!(["removed serde-like: turns values into text and back"])
    );
    assert_eq!(report["crates"]["unclassified"][0]["crate"], "serde-like");

    // An entry without a reason is refused.
    fs::write(
        root.join("Velocity.toml"),
        config.replace("turns values into text and back", " "),
    )
    .unwrap();
    let out = run(root, &["check"]);
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("[[effect_free]] serde-like needs a reason"),
        "{out:?}"
    );
}

#[test]
fn a_crate_nobody_classified_fails_the_check_once_a_person_accepted_a_list() {
    let root = project("reqwest = \"1\"\nserde-like = \"1\"\n");
    let root = root.path();
    let pricing = |body: &str| fs::write(root.join("src/pricing.rs"), body).unwrap();
    let outside = "pub fn go() { reqwest::get(\"a\"); }\n";

    // Nobody has accepted a list: reported, and the run stands.
    pricing(outside);
    let report = check(root);
    assert_eq!(report["crates"]["unclassified"][0]["crate"], "reqwest");
    let said = report["next"].to_string();
    assert!(
        said.contains("does not fail the check until a person accepts the list, an empty one too"),
        "{said}"
    );

    // A person accepts an empty one. The same code now fails, on every check, and the step is
    // the first after the word on the run.
    accept(root, json!([]));
    for _ in 0..2 {
        let report = checked(root, 1);
        assert_eq!(report["verification"], "failed");
        let found = diagnostic(&report, "unclassified_crate").expect("a diagnostic");
        assert_eq!(found["severity"], "error");
        let step = report["next"][1].as_str().unwrap();
        assert!(
            step.contains("reqwest at ./src/pricing.rs:1 reqwest::get")
                && step.contains("This fails the check")
                && step.contains("behind a port"),
            "{step}"
        );
    }

    // Used in the binding alone, the crate needs nobody's word.
    pricing("pub fn go() {}\n");
    let report = check(root);
    assert_eq!(report["crates"]["only_in_bindings"], json!(["reqwest"]));
    assert!(diagnostic(&report, "unclassified_crate").is_none());

    // Nor does a crate that is in the list a person accepted.
    fs::write(root.join("Velocity.toml"), format!("{CONFIG}{FREE}")).unwrap();
    accept(
        root,
        json!([{"crate": "serde-like", "reason": "turns values into text and back"}]),
    );
    pricing("#[derive(serde_like::Serialize)]\npub struct Price;\n");
    check(root);
    // And one in it says nothing for another.
    pricing(outside);
    checked(root, 1);
}

#[test]
fn a_full_verification_refuses_entries_nobody_accepted() {
    let root = project("serde-like = \"1\"\n");
    let root = root.path();
    fs::write(root.join("Velocity.toml"), format!("{CONFIG}{FREE}")).unwrap();
    check(root);
    {
        let store = Store::open(root.join(".velocity-store")).unwrap();
        let current = store.read_ref("composition/current").unwrap().unwrap();
        store
            .compare_and_swap_ref("composition/accepted", None, &current)
            .unwrap();
    }
    let verify = || {
        let out = run(
            root,
            &["verify", ".velocity-store", "--full", "Velocity.toml"],
        );
        String::from_utf8_lossy(&out.stderr).into_owned()
    };
    let refused = "[[effect_free]] in Velocity.toml is not what a person accepted";
    assert!(verify().contains(refused));
    accept(
        root,
        json!([{"crate": "serde-like", "reason": "turns values into text and back"}]),
    );
    assert!(!verify().contains(refused));
}
