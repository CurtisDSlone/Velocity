#![cfg(unix)]
//! The security gate through the command itself. No test here can waive a finding or accept
//! a tool list, because each takes a person at a terminal: what happens once a person has is
//! tested inside the crate, where a test can stand in for that person. Every run names the
//! scanners it wants, so none starts a real tool or reaches the network.
use serde_json::Value;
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

const TOOL: &str = r#"
[[secure.tools]]
id = "lint"
command = ["sh", "lint.sh"]
format = "jsonl"
ssdf = ["PW.7.2"]
"#;

/// A made-up token of a provider's shape, put together here so that no file holds one.
fn made_up() -> String {
    let filler: String = "Zq7Xw2Lk9Vb4Nm6Hj8Tr3Pf5Gd1Sc0Ya"
        .chars()
        .cycle()
        .take(36)
        .collect();
    format!("ghp_{filler}")
}

/// An application whose one test records the content of `behavior`, and whose `[secure]`
/// table declares one tool: a script that leaves a file behind when it is started.
fn project(config: &str) -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir_all(root.path().join("velocity/policies")).unwrap();
    let write = |name: &str, body: &str| fs::write(root.path().join(name), body).unwrap();
    write("Velocity.toml", config);
    write(
        "velocity/policies/stream.yaml",
        include_str!("fixtures/stream.yaml"),
    );
    write(
        "test.sh",
        r#"printf '{"kind":"monitor","transitions":["stream.run.v1"],"outline":"%s"}' "$(cat behavior)" > "$VELOCITY_TRACE_DIR/stream.json"
"#,
    );
    write("behavior", "#1 stream.run.v1 -> applied");
    write(
        "lint.sh",
        "touch started\necho '{\"rule\":\"weak-hash\",\"message\":\"md5\",\"severity\":\"high\"}'\n",
    );
    root
}

fn run(root: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_cargo-velocity"))
        .current_dir(root)
        .args(args)
        .output()
        .unwrap()
}

fn json(root: &Path, args: &[&str], code: i32) -> Value {
    let out = run(root, args);
    assert_eq!(out.status.code(), Some(code), "{out:?}");
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e} {out:?}"))
}

fn refs(root: &Path, prefix: &str) -> Vec<String> {
    Store::open(root.join(".velocity-store"))
        .unwrap()
        .refs()
        .unwrap()
        .into_iter()
        .map(|(name, _)| name)
        .filter(|name| name.starts_with(prefix))
        .collect()
}

#[test]
fn no_command_an_agent_can_run_accepts_a_tool_or_waives_a_finding() {
    let root = project(&format!("{CONFIG}{TOOL}"));
    let root = root.path();
    // The tool is declared and nobody accepted it. It is not started, the gate says whose
    // decision it is, and the report reads like a check's.
    let first = json(root, &["secure", "--only=lint", "--json"], 0);
    assert!(!root.join("started").exists());
    assert_eq!(first["ok"], true);
    assert_eq!(first["complete"], false);
    assert_eq!(first["accepted"], false);
    assert_eq!(first["fail_on"], "high");
    assert_eq!(first["ssdf"], "1.1");
    let lint = first["scanners"]
        .as_array()
        .unwrap()
        .iter()
        .find(|scanner| scanner["id"] == "lint")
        .unwrap();
    assert_eq!(lint["status"], "not_run");
    assert_eq!(lint["why"], "not_accepted");
    assert_eq!(lint["kind"], "tool");
    let step = first["next"][0].as_str().unwrap();
    assert!(
        step.contains("cargo velocity bootstrap .velocity-store Velocity.toml")
            && step.contains("Do not run it"),
        "{step}"
    );
    assert_eq!(first["practices"].as_array().unwrap().len(), 19);
    assert!(first["revision"].is_string() && first["elapsed_ms"].is_u64());
    // --strict is the form a pipeline runs: over less than was asked, it does not stand.
    let strict = json(root, &["secure", "--only=lint", "--strict", "--json"], 1);
    assert_eq!(strict["ok"], false);
    assert!(!root.join("started").exists());

    // `bootstrap` from a shell with no terminal on its input selects the composition, as it
    // always could while nobody had accepted one. It accepts nothing for the gate.
    let out = run(root, &["bootstrap", ".velocity-store", "Velocity.toml"]);
    assert!(out.status.success(), "{out:?}");
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(!said.contains("accepted"), "{said}");
    assert!(refs(root, "security/accepted").is_empty());
    json(root, &["secure", "--only=lint", "--json"], 0);
    assert!(
        !root.join("started").exists(),
        "the tool ran without a person"
    );

    // No option, variable or spelling of the command lets the tool through or waives.
    for (name, value) in [("VELOCITY_ACCEPT", "1"), ("CI", "true"), ("TERM", "xterm")] {
        let out = Command::new(env!("CARGO_BIN_EXE_cargo-velocity"))
            .current_dir(root)
            .env(name, value)
            .args(["secure", "--only=lint", "--json"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        assert!(!root.join("started").exists(), "{name} started the tool");
    }
    for flag in [
        "--accept",
        "--yes",
        "--waive=all",
        "--by=curtis",
        "--fail-on=critical",
    ] {
        let out = run(root, &["secure", "--only=lint", flag]);
        assert_eq!(out.status.code(), Some(2), "{flag}: {out:?}");
    }

    // `waive` refuses before it reads anything, whatever it is given.
    let id = "0123456789abcdef";
    for args in [
        vec![
            "waive",
            ".velocity-store",
            id,
            "--by=curtis",
            "--reason=fine",
            "--until=30d",
        ],
        vec![
            "waive",
            ".velocity-store",
            id,
            "--by=auto",
            "--reason=fine",
            "--until=30d",
        ],
        vec!["waive", ".velocity-store", id, "--revoke", "--by=curtis"],
    ] {
        let out = run(root, &args);
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(
            said.contains("waive must be run by a person at a terminal"),
            "{said}"
        );
    }
    assert!(refs(root, "security/waiver").is_empty());
    // A command line that is not a waiver is refused as any wrong command line is.
    for args in [
        vec!["waive", ".velocity-store"],
        vec!["waive", ".velocity-store", id, "--force"],
        vec!["waive", "--by=curtis", ".velocity-store", id],
    ] {
        assert_eq!(run(root, &args).status.code(), Some(2), "{args:?}");
    }

    // `findings` reads the last run and runs nothing.
    let listed = json(root, &["findings", ".velocity-store", "--json"], 0);
    assert_eq!(listed["run"], first["revision"]);
    assert_eq!(listed["findings"], serde_json::json!([]));
    assert!(!root.join("started").exists());
}

#[test]
fn a_file_of_checks_has_only_the_gate_s_table_to_accept_and_only_a_person_may() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    fs::write(
        root.join("Velocity.toml"),
        format!("[[checks]]\nid = \"fine\"\ncommand = [\"true\"]\n{TOOL}"),
    )
    .unwrap();
    let out = run(root, &["bootstrap", ".velocity-store", "Velocity.toml"]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(
        said.contains("which a person must do at a terminal"),
        "{said}"
    );
    assert!(refs(root, "security/").is_empty());
}

#[test]
fn a_check_points_at_the_gate_and_reports_a_credential_it_recorded_without_failing() {
    let root = project(CONFIG);
    let root = root.path();
    let token = made_up();
    fs::write(
        root.join("behavior"),
        format!("#1 stream.run.v1 -> applied {token}"),
    )
    .unwrap();
    // Before any gate run the report has no pointer.
    let report = json(root, &["check", "--json"], 0);
    assert_eq!(report["ok"], true);
    assert!(report.get("security").is_none());
    // The credential is placed and never shown.
    assert_eq!(
        report["secrets_in_traces"],
        serde_json::json!([{
            "test": "stream", "trace": "stream", "transition": null, "side": "view",
            "rule": "github-pat", "shown": "ghp_... (40 characters, not shown)",
        }])
    );
    let diagnostic = report["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|diagnostic| diagnostic["code"] == "secret_in_trace")
        .expect("diagnostic");
    assert_eq!(diagnostic["severity"], "review");
    assert_eq!(diagnostic["evidence"], "/secrets_in_traces/0");
    assert_eq!(report["review"], "available");
    let printed = serde_json::to_string(&report).unwrap();
    assert!(
        !printed.replace(&token, "").contains(&token[4..]),
        "the value is printed outside the trace under review"
    );

    // The gate finds the same value in the store's traces, and that does fail it.
    let gate = json(root, &["secure", "--only=secrets-traces", "--json"], 1);
    assert_eq!(gate["ok"], false);
    assert_eq!(gate["findings"][0]["rule"], "github-pat");
    assert_eq!(gate["findings"][0]["severity"], "high");
    assert!(!serde_json::to_string(&gate).unwrap().contains(&token[4..]));
    let sarif = root.join("out.sarif");
    let again = run(
        root,
        &[
            "secure",
            "--only=secrets-traces",
            &format!("--sarif={}", sarif.display()),
        ],
    );
    assert_eq!(again.status.code(), Some(1));
    let text = String::from_utf8_lossy(&again.stdout);
    assert!(
        text.starts_with("security=failed complete=no accepted=yes fail_on=high ssdf=1.1"),
        "{text}"
    );
    assert!(!text.contains(&token[4..]));
    let log: Value = serde_json::from_slice(&fs::read(&sarif).unwrap()).unwrap();
    assert_eq!(log["version"], "2.1.0");
    assert_eq!(log["runs"][0]["results"][0]["level"], "error");

    // The next check points at that run. Nothing about the check's own verdict moved.
    fs::write(root.join("behavior"), "#1 stream.run.v1 -> applied").unwrap();
    let report = json(root, &["check", "--json"], 0);
    assert_eq!(report["ok"], true);
    assert!(report.get("secrets_in_traces").is_none());
    let pointer = &report["security"];
    assert_eq!(pointer["revision"], gate["revision"]);
    assert_eq!(pointer["ok"], false);
    assert_eq!(pointer["open"], 1);
    assert_eq!(pointer["complete"], false);
    assert_eq!(pointer["stale"], false);
    // A changed [secure] table makes the pointer stale, and the check says to run the gate.
    fs::write(
        root.join("Velocity.toml"),
        format!("{CONFIG}[secure]\nfail_on = \"low\"\n"),
    )
    .unwrap();
    let report = json(root, &["check", "--json"], 0);
    assert_eq!(report["security"]["stale"], true);
    let next = serde_json::to_string(&report["next"]).unwrap();
    assert!(next.contains("cargo velocity secure --json"), "{next}");
    assert_eq!(report["ok"], true);
}
