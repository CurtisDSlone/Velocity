#![cfg(unix)]
//! A list of forbidden calls that was cut short or switched off is named by every check until a
//! person accepts it, and ordinary settings are left alone: through the command itself.
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};
use velocity_store::{Object, ObjectKind, Store};

const CONFIG: &str = include_str!("fixtures/one_test.toml");
const LINT: &str =
    "[[checks]]\nid = \"lint\"\ncommand = [\"true\", \"clippy\", \"-D\", \"warnings\"]\n";
const LISTS: &str = "disallowed-methods = [\n  { path = \"std::path::Path::exists\", reason = \"use a port\" },\n  \"std::fs::read\",\n]\ndisallowed-types = [\"std::fs::File\"]\n";

fn project() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    let write = |name: &str, body: &str| put(root.path(), name, body);
    write("Velocity.toml", &format!("{CONFIG}{LINT}"));
    write(
        "Cargo.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n",
    );
    write("clippy.toml", LISTS);
    write("src/lib.rs", "pub fn go() {}\n");
    write(
        "velocity/policies/stream.yaml",
        include_str!("fixtures/stream.yaml"),
    );
    write(
        "test.sh",
        "printf '{\"kind\":\"monitor\",\"transitions\":[\"stream.run.v1\"],\"outline\":\"ran\"}' > \"$VELOCITY_TRACE_DIR/stream.json\"\n",
    );
    root
}

fn put(root: &Path, name: &str, body: &str) {
    let path = root.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, body).unwrap();
}

fn run(root: &Path, args: &[&str], environment: &[(&str, &str)]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_cargo-velocity"))
        .current_dir(root)
        .args(args)
        .env_remove("RUSTFLAGS")
        .env_remove("CLIPPY_CONF_DIR")
        .env("CARGO_HOME", root.join("home"))
        .envs(environment.iter().copied())
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap()
}

/// What a check that passes found loosened, and its first step.
fn loosened(root: &Path, environment: &[(&str, &str)]) -> (Vec<String>, String) {
    let out = run(root, &["check", "--json"], environment);
    let report: Value =
        serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e} {out:?}"));
    assert_eq!(report["ok"], true, "{report}");
    let lines = report["rules_loosened"].as_array().into_iter().flatten();
    let lines = lines
        .map(|line| line.as_str().unwrap().to_owned())
        .collect();
    let named = report["diagnostics"].as_array().into_iter().flatten();
    let named = named
        .filter(|found| found["code"] == "rules_loosened")
        .count();
    assert_eq!(
        named,
        report["rules_loosened"].as_array().map_or(0, Vec::len)
    );
    let steps = report["next"].as_array().unwrap().iter();
    let step = steps
        .filter_map(Value::as_str)
        .find(|step| !matches!(*step, "continue" | "repair"));
    (lines, step.unwrap_or_default().to_owned())
}

/// What `bootstrap` records for a person at a terminal, which a test has none of.
fn accept(root: &Path, held: &[&str], off: &[&str]) {
    let entry = |why: &'static str| move |rule: &&str| json!({"rule": rule, "reason": why});
    let held = held.iter().map(entry("in force"));
    let rules: Vec<Value> = held
        .chain(off.iter().map(entry("switches rules off")))
        .collect();
    let store = Store::open(root.join(".velocity-store")).unwrap();
    let id = store
        .put(&Object {
            kind: ObjectKind::Manifest,
            payload: serde_json::to_vec(&json!({"kind": "rules", "rules": rules})).unwrap(),
        })
        .unwrap();
    let before = store.read_ref("rules/accepted").unwrap();
    store
        .compare_and_swap_ref("rules/accepted", before.as_ref(), &id)
        .unwrap();
}

const HELD: [&str; 4] = [
    "Velocity.toml [[checks]]: lint: true clippy -D warnings",
    "clippy.toml: disallowed-methods std::fs::read",
    "clippy.toml: disallowed-methods std::path::Path::exists",
    "clippy.toml: disallowed-types std::fs::File",
];

#[test]
fn a_rule_that_is_gone_is_named_on_every_check_once_a_person_has_accepted_the_rules() {
    let root = project();
    let root = root.path();
    assert!(loosened(root, &[]).0.is_empty());
    let shorter = LISTS.replace("  \"std::fs::read\",\n", "");

    // Nobody has accepted: it is said once.
    put(root, "clippy.toml", &shorter);
    let (gone, step) = loosened(root, &[]);
    assert_eq!(gone, [HELD[1]]);
    assert!(
        step.contains("said once") && step.contains(HELD[1]),
        "{step}"
    );
    assert!(loosened(root, &[]).0.is_empty());

    // A person has: it is said until it is back, and comes first.
    accept(root, &HELD, &[]);
    for _ in 0..2 {
        let (gone, step) = loosened(root, &[]);
        assert_eq!(gone, [HELD[1]]);
        assert!(step.contains("less than a person accepted"), "{step}");
        assert!(step.contains("cargo velocity bootstrap"), "{step}");
    }
    put(root, "clippy.toml", LISTS);
    assert!(loosened(root, &[]).0.is_empty());

    // So is a check that was taken out, and the rest when there is no file at all.
    put(root, "Velocity.toml", CONFIG);
    fs::remove_file(root.join("clippy.toml")).unwrap();
    for _ in 0..2 {
        assert_eq!(loosened(root, &[]).0, HELD);
    }

    // A full verification does not run on less than was accepted.
    let out = run(root, &["verify", ".velocity-store", "--full"], &[]);
    assert!(!out.status.success());

    // Accepting what is there is the end of it.
    accept(root, &[], &[]);
    assert!(loosened(root, &[]).0.is_empty());
}

#[test]
fn what_switches_the_lists_off_from_elsewhere_is_named_on_every_check() {
    let allow = "-A clippy::disallowed_methods";
    let manifest =
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n";
    let cases: [(&str, String, &str); 9] = [
        (
            ".clippy.toml",
            String::new(),
            ".clippy.toml: Clippy reads it in place of clippy.toml, and it leaves out calls that one forbids",
        ),
        (
            "Cargo.toml",
            format!("{manifest}[lints.clippy]\ndisallowed_methods = \"allow\"\n"),
            "Cargo.toml: disallowed_methods = \"allow\" under [lints.clippy]",
        ),
        (
            "Cargo.toml",
            format!(
                "{manifest}[lints]\nworkspace = true\n[workspace.lints.clippy]\nstyle = {{ level = \"allow\", priority = -1 }}\n"
            ),
            "Cargo.toml: style = \"allow\" under [workspace.lints.clippy]",
        ),
        (
            ".cargo/config.toml",
            "[build]\nrustflags = [\"-Aclippy::all\"]\n".into(),
            ".cargo/config.toml: -A clippy::all in rustflags under [build]",
        ),
        (
            ".cargo/config.toml",
            "[target.'cfg(unix)']\nrustflags = \"--cap-lints warn\"\n".into(),
            ".cargo/config.toml: --cap-lints warn in rustflags under [target.cfg(unix)]",
        ),
        (
            ".cargo/config.toml",
            "[env]\nCLIPPY_CONF_DIR = { value = \"x\", relative = true }\n".into(),
            ".cargo/config.toml: CLIPPY_CONF_DIR under [env]",
        ),
        (
            ".cargo/config.toml",
            "[env]\nCLIPPY_ARGS = { value = \"\", force = true }\n".into(),
            ".cargo/config.toml: CLIPPY_ARGS under [env]",
        ),
        (
            ".cargo/config.toml",
            "[alias]\nclippy = \"run\"\n".into(),
            ".cargo/config.toml: clippy under [alias], which runs in place of Clippy",
        ),
        (
            "Velocity.toml",
            format!(
                "{CONFIG}{}",
                LINT.replace(
                    "\"warnings\"]",
                    "\"warnings\", \"-A\", \"clippy::disallowed-methods\"]"
                )
            ),
            "Velocity.toml [[checks]]: lint: -A clippy::disallowed-methods in its command",
        ),
    ];
    let root = project();
    let root = root.path();
    assert!(loosened(root, &[]).0.is_empty());
    for (file, body, line) in &cases {
        let before = fs::read(root.join(file)).ok();
        put(root, file, body);
        for _ in 0..2 {
            let (lines, step) = loosened(root, &[]);
            assert!(lines.iter().any(|found| found == line), "{file}: {lines:?}");
            assert!(step.contains("switch"), "{step}");
        }
        match before {
            Some(before) => fs::write(root.join(file), before).unwrap(),
            None => fs::remove_file(root.join(file)).unwrap(),
        }
        loosened(root, &[]);
        assert!(loosened(root, &[]).0.is_empty(), "{file} was put back");
    }

    let flags = [("RUSTFLAGS", allow), ("CLIPPY_CONF_DIR", "elsewhere")];
    assert_eq!(
        loosened(root, &flags).0,
        [
            "the environment: -A clippy::disallowed_methods in RUSTFLAGS",
            "the environment: CLIPPY_CONF_DIR",
        ]
    );

    // A person may mean it: what they accepted is not named again.
    put(root, ".clippy.toml", "");
    assert_eq!(loosened(root, &[]).0, [cases[0].2]);
    accept(root, &HELD, &[cases[0].2]);
    assert!(loosened(root, &[]).0.is_empty());
}

#[test]
fn settings_that_leave_the_lists_in_force_are_not_named() {
    let root = project();
    let root = root.path();
    assert!(loosened(root, &[]).0.is_empty());
    accept(root, &HELD, &[]);
    // The same calls in another order with other reasons, one more, and the same in the file
    // Clippy reads first.
    let lists = "disallowed-types = [\"std::fs::File\"]\ndisallowed-methods = [\n  \"std::fs::read\",\n  { path = \"std::path::Path::exists\", reason = \"ask the files port\" },\n  \"ureq::get\",\n]\n";
    put(root, "clippy.toml", lists);
    put(root, ".clippy.toml", lists);
    put(
        root,
        "Cargo.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n[lints.rust]\nunused = \"allow\"\n[lints.clippy]\ndisallowed_methods = \"deny\"\ntoo_many_arguments = \"allow\"\n",
    );
    put(
        root,
        ".cargo/config.toml",
        "[build]\nrustflags = [\"-C\", \"target-cpu=native\", \"-A\", \"dead_code\"]\n[env]\nPORT = \"1\"\n[alias]\nlint = \"clippy\"\n",
    );
    for _ in 0..2 {
        assert_eq!(loosened(root, &[("RUSTFLAGS", "-D warnings")]).0, [""; 0]);
    }
    // Without a list there is nothing to switch off.
    let bare = project();
    let bare = bare.path();
    fs::remove_file(bare.join("clippy.toml")).unwrap();
    put(
        bare,
        ".cargo/config.toml",
        "[build]\nrustflags = [\"-Aclippy::all\"]\n",
    );
    assert!(loosened(bare, &[]).0.is_empty());
}

/// Two cargo commands that start together each make `target/`, and one puts its own in the place
/// of the other's. So the directory is there before a check starts. This `cargo` stands in for
/// the one the check runs, and looks for it.
#[test]
fn the_build_directory_of_a_check_is_there_when_its_command_starts() {
    let root = project();
    let root = root.path();
    let lint = LINT.replace("\"true\"", "\"cargo\"");
    put(root, "Velocity.toml", &format!("{CONFIG}{lint}"));
    put(
        root,
        "bin/cargo.text",
        "#!/bin/sh\nif [ \"$1\" = clippy ]; then\n  ls \"$CARGO_TARGET_DIR\" \"$CARGO_TARGET_DIR/../CACHEDIR.TAG\"\nelse\n  exec \"$REAL_CARGO\" \"$@\"\nfi\n",
    );
    // Another process makes the file that is started. One open for writing here would be open in
    // whatever another test starts at that moment too, and could not be started.
    let made = Command::new("install")
        .current_dir(root.join("bin"))
        .args(["-m", "755", "cargo.text", "cargo"])
        .status()
        .unwrap();
    assert!(made.success());
    let path = format!(
        "{}:{}",
        root.join("bin").display(),
        std::env::var("PATH").unwrap()
    );
    let environment = [("PATH", path.as_str()), ("REAL_CARGO", env!("CARGO"))];
    assert!(!root.join("target").exists());
    let out = run(root, &["check", "--json"], &environment);
    let report: Value =
        serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e} {out:?}"));
    assert_eq!(report["checks"][0]["output"], Value::Null, "{report}");
    assert_eq!(report["checks"][0]["status"], "passed", "{report}");
}
