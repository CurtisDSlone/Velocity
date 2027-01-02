#![cfg(unix)]
//! `[approval] mode = "auto"` through the command itself. No test here can turn automatic
//! approval on, because that takes a person at a terminal: what a check does once it is on
//! is tested inside the crate, where a test can stand in for that person.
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
"#;

/// An application whose one test records the content of `behavior` and fails when that holds
/// the word `broken`.
fn project(approval: &str) -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir_all(root.path().join("velocity/policies")).unwrap();
    let write = |name: &str, body: &str| fs::write(root.path().join(name), body).unwrap();
    write("Velocity.toml", &format!("{CONFIG}{approval}"));
    write(
        "velocity/policies/stream.yaml",
        include_str!("fixtures/stream.yaml"),
    );
    write(
        "test.sh",
        r#"printf '{"kind":"monitor","transitions":["stream.run.v1"],"outline":"%s"}' "$(cat behavior)" > "$VELOCITY_TRACE_DIR/stream.json"
! grep -q broken behavior
"#,
    );
    write("behavior", "#1 stream.run.v1 -> applied");
    root
}

fn run(root: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_cargo-velocity"))
        .current_dir(root)
        .args(args)
        .output()
        .unwrap()
}

fn json(root: &Path, args: &[&str], expected: bool) -> Value {
    let out = run(root, args);
    assert_eq!(out.status.success(), expected, "{out:?}");
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e} {out:?}"))
}

fn check(root: &Path, expected: bool) -> Value {
    json(root, &["check", "--json"], expected)
}

fn verdict(report: &Value) -> &str {
    report["tests"][0]["traces"][0]["verdict"].as_str().unwrap()
}

const AUTO: &str = "[approval]\nmode = \"auto\"\n";

#[test]
fn without_the_setting_a_trace_stays_unapproved() {
    for config in ["", "[approval]\nmode = \"manual\"\n"] {
        let root = project(config);
        for _ in 0..2 {
            let report = check(root.path(), true);
            assert_eq!(verdict(&report), "unapproved");
            assert_eq!(report["approval"]["mode"], "manual");
            assert_eq!(report["approval"]["requested"], "manual");
            assert_eq!(report["approval"]["approved"], serde_json::json!([]));
            assert_eq!(report["approval"]["unreviewed"], 0);
            assert_eq!(report["tests"][0]["traces"][0]["baseline"], Value::Null);
        }
        assert!(
            !root
                .path()
                .join(".velocity-store/refs/approved-trace")
                .exists()
        );
    }
}

#[test]
fn no_option_and_no_variable_asks_for_auto_approval_or_stands_in_for_the_person() {
    let root = project(AUTO);
    // No option names it, and no variable is read for it or for the person's marker.
    let refused = run(root.path(), &["check", "--json", "--approval=auto"]);
    assert_eq!(refused.status.code(), Some(2), "{refused:?}");
    let refused = run(root.path(), &["check", "--json", "--mode=auto"]);
    assert_eq!(refused.status.code(), Some(2), "{refused:?}");
    let out = Command::new(env!("CARGO_BIN_EXE_cargo-velocity"))
        .current_dir(root.path())
        .args(["check", "--json"])
        .envs([
            ("VELOCITY_APPROVAL", "auto"),
            ("VELOCITY_APPROVAL_MODE", "auto"),
            ("CARGO_VELOCITY_APPROVAL", "auto"),
            ("VELOCITY_AUTO", "on"),
            ("VELOCITY_APPROVAL_AUTO", "on"),
        ])
        .output()
        .unwrap();
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["approval"]["mode"], "manual");
    assert_eq!(verdict(&report), "unapproved");
}

#[test]
fn an_unknown_mode_stops_the_check_before_it_runs() {
    let root = project("[approval]\nmode = \"always\"\n");
    let report = check(root.path(), false);
    assert_eq!(report["ok"], false);
    let error = report["error"].as_str().unwrap();
    assert!(
        error.contains("always") && error.contains("auto"),
        "{error}"
    );
    assert!(!root.path().join(".velocity-store").exists());
}

#[test]
fn the_file_set_to_auto_sets_no_baseline_until_a_person_turns_it_on_at_a_terminal() {
    let root = project(AUTO);
    let root = root.path();
    let refs = root.join(".velocity-store/refs");
    for _ in 0..2 {
        let report = check(root, true);
        assert_eq!(verdict(&report), "unapproved");
        assert_eq!(
            report["approval"],
            serde_json::json!({
                "mode": "manual",
                "requested": "auto",
                "enabled_by": null,
                "approved": [],
                "held": [],
                "unreviewed": 0
            })
        );
        assert_eq!(report["next"][0], "continue");
        let step = report["next"][1].as_str().unwrap();
        assert!(
            step.contains("ran in manual mode and set no baseline")
                && step
                    .contains("`cargo velocity approvals .velocity-store --auto=on --by=<name>`")
                && step.contains("Do not run it"),
            "{step}"
        );
        assert!(!refs.join("approved-trace").exists());
    }

    // The command that turns it on, and the one that turns it off, are a person's.
    for switch in ["--auto=on", "--auto=off"] {
        let refused = run(
            root,
            &["approvals", ".velocity-store", switch, "--by=someone"],
        );
        assert_eq!(refused.status.code(), Some(1), "{refused:?}");
        assert!(
            String::from_utf8_lossy(&refused.stderr).contains("by a person at a terminal"),
            "{refused:?}"
        );
        assert!(refused.stdout.is_empty(), "{refused:?}");
    }
    assert!(!refs.join("approval").exists());
    for malformed in [
        &["approvals", ".velocity-store", "--auto=on"][..],
        &["approvals", ".velocity-store", "--auto=yes", "--by=someone"],
        &["approvals", ".velocity-store", "--by=someone"],
        &[
            "approvals",
            ".velocity-store",
            "--auto=on",
            "--by=someone",
            "--json",
        ],
    ] {
        assert!(!run(root, malformed).status.success(), "{malformed:?}");
    }
    assert!(!refs.join("approval").exists());

    // Nothing changed, and the list says where things stand.
    let again = check(root, true);
    assert_eq!(again["approval"]["mode"], "manual");
    assert_eq!(verdict(&again), "unapproved");
    let list = json(root, &["approvals", ".velocity-store", "--json"], true);
    assert_eq!(list["auto"]["on"], false);
    assert_eq!(list["auto"]["by"], Value::Null);
    assert_eq!(list["automatic"], serde_json::json!([]));
    let text = run(root, &["approvals", ".velocity-store"]);
    let text = String::from_utf8(text.stdout).unwrap();
    assert!(
        text.starts_with("automatic approval: off for this store; a person turns it on"),
        "{text}"
    );

    // Accepting a trace stays a person's as well.
    let approve = run(
        root,
        &["approve", ".velocity-store", "stream", "--by", "someone"],
    );
    assert!(!approve.status.success());
    assert!(
        String::from_utf8_lossy(&approve.stderr).contains("a person at a terminal"),
        "{approve:?}"
    );
}

#[test]
fn retiring_a_baseline_is_a_person_s_and_refuses_without_a_terminal() {
    let root = project("");
    let root = root.path();
    check(root, true);
    let refs = root.join(".velocity-store/refs");
    for named in ["--retire=stream", "--retire=stream/stream", "--retire=gone"] {
        let refused = run(
            root,
            &["approvals", ".velocity-store", named, "--by=someone"],
        );
        assert_eq!(refused.status.code(), Some(1), "{refused:?}");
        assert!(
            String::from_utf8_lossy(&refused.stderr)
                .contains("retiring a baseline must be done by a person at a terminal"),
            "{refused:?}"
        );
        assert!(refused.stdout.is_empty(), "{refused:?}");
    }
    for malformed in [
        &["approvals", ".velocity-store", "--retire=stream"][..],
        &["approvals", ".velocity-store", "--retire=", "--by=someone"],
        &[
            "approvals",
            ".velocity-store",
            "--retire=stream",
            "--by=someone",
            "--json",
        ],
        &[
            "approvals",
            ".velocity-store",
            "--retire=stream",
            "--auto=off",
            "--by=someone",
        ],
        &["check", "--retire=stream"],
    ] {
        assert!(!run(root, malformed).status.success(), "{malformed:?}");
    }
    assert!(!refs.join("approved-trace").exists());
    let list = json(root, &["approvals", ".velocity-store", "--json"], true);
    assert_eq!(list["retired"], serde_json::json!([]));
}

#[test]
fn editing_the_file_changes_no_mode_in_effect_so_no_change_of_mode_is_announced() {
    let root = project("");
    let root = root.path();
    check(root, true);
    fs::write(root.join("Velocity.toml"), format!("{CONFIG}{AUTO}")).unwrap();
    let asked = check(root, true);
    assert_eq!(asked["approval"]["mode"], "manual");
    assert_eq!(asked["approval"]["requested"], "auto");
    let said = asked["next"].to_string();
    assert!(said.contains("--auto=on --by=<name>"), "{said}");
    assert!(!said.contains("mode in effect changed"), "{said}");
    fs::write(root.join("Velocity.toml"), CONFIG).unwrap();
    let back = check(root, true);
    assert_eq!(back["approval"]["requested"], "manual");
    assert!(!back["next"].to_string().contains("--auto=on"));
}
