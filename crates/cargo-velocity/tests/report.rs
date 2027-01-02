#![cfg(unix)]
//! `cargo velocity report` through the command itself: over a project checked twice with its
//! behavior changed between, it shows the change, writes the same bytes each time, and
//! leaves the store exactly as it found it.
use serde_json::Value;
use std::{collections::BTreeMap, fs, path::Path, process::Command};

const CONFIG: &str = r#"
[project]
id = "app"
[policy]
hash = "p"
[[components]]
id = "Runner"
required_ports = ["stream"]
transitions = ["stream.run.v1"]
[components.contract]
initial = "Ready"
states = ["Ready", "Done"]
terminal = ["Done"]
rules = [{transition = "stream.run.v1", from = ["Ready"], to = "Done"}]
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
[[outside]]
path = "draw.rs"
reason = "draws on the terminal"
"#;

const STORE: &str = ".velocity-store";

/// An application whose one test records the content of `behavior`.
fn project() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir_all(root.path().join("velocity/policies")).unwrap();
    let write = |name: &str, body: &str| fs::write(root.path().join(name), body).unwrap();
    write("Velocity.toml", CONFIG);
    write(
        "velocity/policies/stream.yaml",
        include_str!("fixtures/stream.yaml"),
    );
    write(
        "test.sh",
        r#"printf '{"kind":"monitor","transitions":["stream.run.v1"],"outline":"%s"}' "$(cat behavior)" > "$VELOCITY_TRACE_DIR/stream.json"
"#,
    );
    write("draw.rs", "");
    root
}

fn behave(root: &Path, said: &str) {
    let outline = format!(
        "#1 stream.run.v1 on Runner.stream [Tokens Replay] capability=stream.run approval=none -> applied\\n    state Ready -> Done\\n    in  {{}}\\n    out {said}\\n"
    );
    fs::write(root.join("behavior"), outline).unwrap();
}

fn run(root: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_cargo-velocity"))
        .current_dir(root)
        .args(args)
        .output()
        .unwrap()
}

fn model(root: &Path, extra: &[&str]) -> Value {
    let mut args = vec!["report", STORE, "--json"];
    args.extend(extra);
    let out = run(root, &args);
    assert!(out.status.success(), "{out:?}");
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e} {out:?}"))
}

/// Every file under the store with its bytes and the time it was last written.
fn snapshot(directory: &Path) -> BTreeMap<String, (Vec<u8>, std::time::SystemTime)> {
    let mut files = BTreeMap::new();
    let mut pending = vec![directory.to_path_buf()];
    while let Some(next) = pending.pop() {
        for entry in fs::read_dir(&next).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                files.insert(
                    format!("{}/", path.display()),
                    (Vec::new(), modified(&path)),
                );
                pending.push(path);
            } else {
                files.insert(
                    path.display().to_string(),
                    (fs::read(&path).unwrap(), modified(&path)),
                );
            }
        }
    }
    files
}

fn modified(path: &Path) -> std::time::SystemTime {
    fs::metadata(path).unwrap().modified().unwrap()
}

/// A project checked with one behavior and then with another.
fn checked_twice() -> tempfile::TempDir {
    let root = project();
    for said in ["one", "two"] {
        behave(root.path(), said);
        let out = run(root.path(), &["check", "--json"]);
        assert!(out.status.success(), "{out:?}");
    }
    root
}

#[test]
fn a_behavior_change_between_two_checks_is_in_the_history_with_its_diff() {
    let root = checked_twice();
    let report = model(root.path(), &[]);
    assert_eq!(report["model"], 1);
    assert_eq!(report["header"]["kind"], "check");
    assert_eq!(report["header"]["application"], "app");
    assert_eq!(report["header"]["latest"]["number"], 2);
    assert_eq!(report["header"]["latest"]["passed"], true);
    assert_eq!(report["header"]["counts"]["revisions"], 2);
    let changes = report["history"]["tests"][0]["changes"].as_array().unwrap();
    let what: Vec<&str> = changes
        .iter()
        .map(|c| c["what"].as_str().unwrap())
        .collect();
    assert_eq!(what, ["first recorded", "changed"]);
    assert_eq!(changes[1]["revision"], 2);
    assert_eq!(changes[1]["trace"], "stream");
    let diff: Vec<&str> = changes[1]["diff"]
        .as_array()
        .unwrap()
        .iter()
        .map(|line| line.as_str().unwrap())
        .collect();
    assert!(
        diff.contains(&"-     out one") && diff.contains(&"+     out two"),
        "{diff:?}"
    );
    assert_eq!(report["history"]["revisions"][1]["changes"], 1);
    // Nobody approved anything, and the page says so instead of leaving it out.
    assert_eq!(report["tests"][0]["traces"][0]["baseline"], "no baseline");
    // The one edge of the contract was travelled by the trace of the latest result.
    assert_eq!(report["graphs"][0]["edges"][0]["travelled"], 1);
    assert_eq!(report["graphs"][0]["current"], Value::Null);
    // A check store holds a policy's name and hash and not its terms.
    let row = &report["policies"][0];
    assert_eq!(row["policy"], "stream.run");
    assert_eq!(row["terms"], "none");
    assert_eq!(row["limit"], Value::Null);
    assert_eq!(row["tests"], serde_json::json!(["stream"]));
    assert_eq!(report["composition"]["outside_declared"], Value::Null);
}

#[test]
fn with_the_config_the_policy_terms_and_the_declared_outside_places_are_read_from_its_files() {
    let root = checked_twice();
    let report = model(root.path(), &["--config=Velocity.toml"]);
    let row = &report["policies"][0];
    assert_eq!(row["terms"], "config");
    assert_eq!(row["capability"], "stream.run");
    assert_eq!(row["limit"], 1);
    assert_eq!(row["trace"], "values");
    assert_eq!(row["flags"], serde_json::json!([]));
    assert_eq!(
        report["composition"]["outside_declared"],
        serde_json::json!([{"path": "draw.rs", "reason": "draws on the terminal"}])
    );
    // The file changes after the check: the row says the terms are not the ones checked.
    let policy = root.path().join("velocity/policies/stream.yaml");
    let text = fs::read_to_string(&policy).unwrap();
    fs::write(&policy, text.replace("limit: 1", "limit: 7")).unwrap();
    let report = model(root.path(), &["--config=Velocity.toml"]);
    assert_eq!(report["policies"][0]["limit"], 7);
    assert_eq!(
        report["policies"][0]["flags"],
        serde_json::json!(["policy file differs from the one checked"])
    );
}

#[test]
fn two_runs_write_the_same_bytes_and_the_store_is_left_as_it_was() {
    let root = checked_twice();
    let store = root.path().join(STORE);
    let before = snapshot(&store);
    let out = run(root.path(), &["report", STORE]);
    assert!(out.status.success(), "{out:?}");
    let said = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(said.starts_with("wrote velocity-report.html ("), "{said}");
    let first = fs::read(root.path().join("velocity-report.html")).unwrap();
    // A second run replaces the first, which is a report, with the same bytes.
    assert!(run(root.path(), &["report", STORE]).status.success());
    assert_eq!(
        first,
        fs::read(root.path().join("velocity-report.html")).unwrap()
    );
    let out = run(
        root.path(),
        &["report", STORE, "--out=other.html", "--limit=3"],
    );
    assert!(out.status.success(), "{out:?}");
    assert_eq!(model(root.path(), &[]), model(root.path(), &[]));
    assert!(before == snapshot(&store), "the report wrote to the store");
    assert!(!store.join("velocity-report.html").exists());

    // Only `--stamp` puts a time on it.
    let page = String::from_utf8(first).unwrap();
    assert!(page.contains("no time is written unless"));
    assert_eq!(model(root.path(), &[])["header"]["generated"], Value::Null);
    let stamped = model(root.path(), &["--stamp"]);
    assert!(
        stamped["header"]["generated"]
            .as_str()
            .unwrap()
            .ends_with('Z')
    );
}

#[test]
fn what_it_refuses_and_how_it_exits() {
    let root = checked_twice();
    let refused = |args: &[&str], code: i32, said: &str| {
        let out = run(root.path(), args);
        let error = String::from_utf8_lossy(&out.stderr).into_owned();
        assert_eq!(out.status.code(), Some(code), "{args:?} {out:?}");
        assert!(error.contains(said), "{args:?}: {error}");
    };
    // The command line: exit 2, as every command does.
    refused(&["report"], 2, "usage");
    refused(&["report", "nowhere"], 2, "there is no store at nowhere");
    refused(&["report", STORE, "--approve"], 2, "usage");
    assert!(!root.path().join("nowhere").exists(), "it creates no store");
    // What it will not do: exit 1.
    refused(&["report", STORE, "--json", "--out=x.html"], 1, "not both");
    refused(&["report", STORE, "--limit=0"], 1, "not a count above zero");
    let inside = format!("--out={STORE}/report.html");
    refused(&["report", STORE, &inside], 1, "inside the store");
    fs::write(root.path().join("mine.html"), "notes").unwrap();
    refused(
        &["report", STORE, "--out=mine.html"],
        1,
        "not overwriting it",
    );
    assert_eq!(fs::read(root.path().join("mine.html")).unwrap(), b"notes");
    // A failing check is still reported, and the report still exits 0: it judges nothing.
    fs::write(root.path().join("test.sh"), "exit 1\n").unwrap();
    assert!(!run(root.path(), &["check", "--json"]).status.success());
    let report = model(root.path(), &[]);
    assert_eq!(report["header"]["latest"]["passed"], false);
}
