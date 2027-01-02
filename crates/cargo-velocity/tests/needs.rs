#![cfg(unix)]
//! What each component needs is in every check, and a port one gains is the first change said:
//! through the command itself.
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};
use velocity_store::Store;

const CONFIG: &str = r#"
[project]
id = "app"
[policy]
hash = "p"
[[components]]
id = "Runner"
required_ports = ["stream"]
transitions = ["stream.run.v1"]
[[tests]]
id = "stream"
transition = "stream.run.v1"
binding = "Runner.stream"
package = "app"
command = ["sh","test.sh"]
"#;

/// A port, with what is bound to it for `Runner`.
fn bound(port: &str, implementation: &str) -> String {
    format!(
        r#"
[[ports]]
id = "{port}"
contract = "Any"
dispatch = "static"
lifecycle = "transient"
thread_safety = "local"
[[bindings]]
component = "Runner"
port = "{port}"
implementation = "{implementation}"
crate_name = "app"
crate_version = "0.1.0"
feature_hash = "none"
mode = "replay"
dispatch = "static"
lifecycle = "transient"
thread_safety = "local"
"#
    )
}

fn first() -> String {
    format!("{CONFIG}{}", bound("stream", "Tokens"))
}

/// The same application, whose component also reads files.
fn gained() -> String {
    let both = CONFIG.replace("[\"stream\"]", "[\"stream\", \"files.in\"]");
    both + &bound("stream", "Tokens") + &bound("files.in", "Disk")
}

fn project() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    let at = |name: &str| root.path().join(name);
    fs::create_dir_all(at("velocity/policies")).unwrap();
    fs::create_dir_all(at("src")).unwrap();
    fs::write(at("Velocity.toml"), first()).unwrap();
    fs::write(
        at("Cargo.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[workspace]\n",
    )
    .unwrap();
    fs::write(at("src/lib.rs"), "").unwrap();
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

fn run(root: &Path, args: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_cargo-velocity"))
        .current_dir(root)
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    String::from_utf8(out.stdout).unwrap()
}

fn check(root: &Path) -> Value {
    serde_json::from_str(&run(root, &["check", "--json"])).unwrap()
}

/// What `bootstrap` records for a person at a terminal, which a test has none of.
fn accept(root: &Path) {
    let store = Store::open(root.join(".velocity-store")).unwrap();
    let current = store.read_ref("composition/current").unwrap().unwrap();
    store
        .compare_and_swap_ref("composition/accepted", None, &current)
        .unwrap();
}

#[test]
fn a_gained_port_is_the_first_change_against_what_a_person_accepted() {
    let root = project();
    let root = root.path();
    let report = check(root);
    assert_eq!(report["needs"], json!({"Runner": {"stream": "Tokens"}}));
    assert_eq!(report["composition_change"], json!([]));
    accept(root);

    fs::write(root.join("Velocity.toml"), gained()).unwrap();
    // Said on every check until a person accepts it.
    for _ in 0..2 {
        let report = check(root);
        let lines = report["composition_change"].as_array().unwrap();
        assert_eq!(lines[0], "Runner now needs files.in");
        assert!(lines.len() > 1, "the difference by path follows");
        assert_eq!(report["needs"]["Runner"]["files.in"], "Disk");
        assert_eq!(report["review"], "available");
    }
    let said = run(root, &["check"]);
    let lines: Vec<&str> = said.lines().collect();
    assert!(
        lines.contains(&"Runner needs files.in and stream"),
        "{said}"
    );
    let verdict = lines
        .iter()
        .position(|line| line.starts_with("verification="))
        .unwrap();
    assert_eq!(lines[verdict + 1], "composition changed, not accepted yet:");
    assert_eq!(lines[verdict + 2], "  Runner now needs files.in");

    // Another binding for a port it had, and a port it lost.
    let other = format!("{CONFIG}{}", bound("stream", "Recorded"));
    fs::write(root.join("Velocity.toml"), other).unwrap();
    assert_eq!(
        check(root)["composition_change"][0],
        "stream of Runner is now bound to Recorded (Replay, from app), before to Tokens (Replay, from app)"
    );
}

#[test]
fn with_nothing_accepted_a_change_of_needs_is_said_by_the_check_that_finds_it() {
    let root = project();
    let root = root.path();
    check(root);
    fs::write(root.join("Velocity.toml"), gained()).unwrap();
    let report = check(root);
    assert_eq!(
        report["composition_change"],
        json!(["Runner now needs files.in"])
    );
    let said = report["next"].to_string();
    assert!(
        said.contains("is not what it was at the last check: Runner now needs files.in")
            && !said.contains("Full verification"),
        "{said}"
    );
    assert_eq!(check(root)["composition_change"], json!([]));

    // And what it lost, which no gain hides.
    fs::write(root.join("Velocity.toml"), first()).unwrap();
    assert_eq!(
        check(root)["composition_change"],
        json!(["Runner no longer needs files.in"])
    );
}

#[test]
fn a_change_of_policy_alone_is_no_change_of_needs() {
    let root = project();
    let root = root.path();
    check(root);
    accept(root);
    let policy = first().replace("hash = \"p\"", "hash = \"q\"");
    fs::write(root.join("Velocity.toml"), policy).unwrap();
    let report = check(root);
    assert_eq!(
        report["composition_change"],
        json!(["policy_hash: \"p\" -> \"q\""])
    );
}
