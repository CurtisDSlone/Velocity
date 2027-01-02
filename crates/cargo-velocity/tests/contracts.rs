#![cfg(unix)]
use serde_json::Value;
use std::{fs, process::Command};

#[test]
fn graph_and_cache_follow_contract_changes_without_source_changes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cli = |command: &str| {
        let out = Command::new(env!("CARGO_BIN_EXE_cargo-velocity"))
            .current_dir(root)
            .args([command, "--json"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    let config = CONFIG;
    fs::create_dir_all(root.join("velocity/policies")).unwrap();
    fs::write(
        root.join("velocity/policies/stream.yaml"),
        include_str!("fixtures/stream.yaml"),
    )
    .unwrap();
    fs::write(root.join("input.txt"), "unchanged").unwrap();
    fs::write(root.join("Velocity.toml"), config).unwrap();
    let graph = cli("graph");
    assert_eq!(
        graph["components"]["Runner"]["analysis"]["paths"]["Done"],
        serde_json::json!(["stream.run.v1"])
    );
    let check = cli("check");
    assert_eq!(
        check["contracts"]["Runner"],
        graph["components"]["Runner"]["hash"]
    );
    assert_eq!(cli("check")["reused"], 1);
    fs::write(
        root.join("Velocity.toml"),
        config.replace("to=\"Done\"", "to=\"Ready\""),
    )
    .unwrap();
    let planned = cli("plan");
    let changed = cli("check");
    assert_eq!(
        planned["tests"][0]["changed_inputs"],
        changed["tests"][0]["changed_inputs"]
    );
    assert_eq!(changed["ran"], 1);
    assert_eq!(
        changed["diagnosis"]["classification"],
        "obligations_changed"
    );
    assert!(
        changed["diagnosis"]["obligation_changes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x.as_str().unwrap().contains("Ready"))
    );
    assert_eq!(
        changed["tests"][0]["changed_inputs"],
        serde_json::json!(["contract:Runner"])
    );
    assert_eq!(
        cli("graph")["components"]["Runner"]["analysis"]["unreachable"],
        serde_json::json!(["Done"])
    );
}

const CONFIG: &str = r#"
[project]
id="app"
[policy]
hash="p"
[[components]]
id="Runner"
required_ports=["stream"]
transitions=["stream.run.v1"]
[components.contract]
initial="Ready"
states=["Ready","Done"]
terminal=["Done"]
rules=[{transition="stream.run.v1",from=["Ready"],to="Done"}]
[[ports]]
id="stream"
contract="Stream"
dispatch="static"
lifecycle="transient"
thread_safety="local"
[[bindings]]
component="Runner"
port="stream"
implementation="Replay"
crate_name="app"
crate_version="0.1"
feature_hash="none"
mode="replay"
dispatch="static"
lifecycle="transient"
thread_safety="local"
[[tests]]
id="stream"
transition="stream.run.v1"
binding="Runner.stream"
command=["true"]
inputs=["input.txt"]
"#;

#[test]
fn diagnose_and_recover_only_failed_inputs() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let write = |name: &str, content: &str| fs::write(root.join(name), content).unwrap();
    let cli = |args: &[&str], ok: bool| {
        let output = Command::new(env!("CARGO_BIN_EXE_cargo-velocity"))
            .current_dir(root)
            .args(args)
            .arg("--json")
            .output()
            .unwrap();
        assert_eq!(output.status.success(), ok, "{output:?}");
        if output.stdout.is_empty() && !ok {
            return Value::String(String::from_utf8_lossy(&output.stderr).into());
        }
        serde_json::from_slice(&output.stdout).unwrap_or_else(|e| panic!("{e} {output:?}"))
    };
    let config = CONFIG
        .replace(
            "command=[\"true\"]",
            "command=[\"grep\",\"-q\",\"good\",\"logic.rs\"]",
        )
        .replace("input.txt", "logic.rs")
        + r#"
[[tests]]
id="separate"
transition="stream.run.v1"
binding="Runner.stream"
command=["true"]
inputs=["other.rs"]
"#;
    fs::create_dir_all(root.join("velocity/policies")).unwrap();
    let policy = include_str!("fixtures/stream.yaml");
    let policy_path = "velocity/policies/stream.yaml";
    write(policy_path, policy);
    write("Velocity.toml", &config);
    write("logic.rs", "good");
    write("other.rs", "initial");
    let good = cli(&["checkpoint"], true);
    write("logic.rs", "bad");
    write("other.rs", "user edit");
    let first = cli(&["check"], false);
    let failed = cli(&["check", "--objective=update logic"], false);
    let d = cli(&["diagnose", ".velocity-store"], true);
    assert_eq!(d, failed["diagnosis"]);
    assert_eq!(d["classification"], "observed_regression");
    assert_eq!(d["baseline"], good["revision"]);
    assert_eq!(d["failures"]["stream"]["first_observed"], first["revision"]);
    assert_eq!(
        d["failures"]["stream"]["changed_inputs"],
        serde_json::json!(["logic.rs"])
    );
    let preview = cli(&["recover", ".velocity-store"], true);
    assert_eq!(preview["selected"], serde_json::json!(["logic.rs"]));
    let from = format!("--from={}", failed["revision"].as_str().unwrap());
    let stale = format!("--from={}", first["revision"].as_str().unwrap());
    assert!(
        cli(&["recover", ".velocity-store", "--apply", &stale], false)
            .as_str()
            .unwrap()
            .contains("expected --from")
    );
    assert!(
        cli(
            &[
                "recover",
                ".velocity-store",
                "--apply",
                &from,
                "--path=other.rs"
            ],
            false
        )
        .as_str()
        .unwrap()
        .contains("outside")
    );
    let apply = ["recover", ".velocity-store", "--apply", &from];
    write(policy_path, &policy.replace("limit: 1", "limit: 2"));
    assert!(
        cli(&apply, false)
            .as_str()
            .unwrap()
            .contains("policy changed")
    );
    write(policy_path, policy);
    assert_eq!(fs::read_to_string(root.join("logic.rs")).unwrap(), "bad");
    write("logic.rs", "new changes");
    assert!(
        cli(&apply, false)
            .as_str()
            .unwrap()
            .contains("restore conflict")
    );
    write("logic.rs", "bad");
    let repaired = cli(&apply, true);
    assert_eq!(repaired["diagnosis"]["classification"], "recovered");
    assert_eq!(repaired["recovery"]["baseline"], good["revision"]);
    assert_eq!(repaired["ran"], 1);
    assert_eq!(repaired["reused"], 1);
    assert_eq!(repaired["previous"], failed["revision"]);
    assert_eq!(
        fs::read_to_string(root.join("other.rs")).unwrap(),
        "user edit"
    );
    assert_eq!(fs::read_to_string(root.join(policy_path)).unwrap(), policy);
    let history = cli(&["history", ".velocity-store"], true);
    assert_eq!(history[0]["recovery"]["paths"], preview["selected"]);
    assert_eq!(history[0]["objective"], "update logic");
    assert_eq!(history[1]["passed"], false);
    write("logic.rs", "bad");
    write(
        "Velocity.toml",
        &config.replace("to=\"Done\"", "to=\"Ready\""),
    );
    let changed = cli(&["check", "--reason=allow repetition"], false);
    assert_eq!(
        changed["diagnosis"]["classification"],
        "obligations_changed"
    );
    assert_eq!(changed["diagnosis"]["reason"], "allow repetition");
    assert!(
        changed["diagnosis"]["candidates"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        cli(&["history", ".velocity-store"], true)[0]["reason"],
        "allow repetition"
    );
}

#[test]
fn ambiguous_repair_needs_paths_and_invalid_partial_composition_is_undone() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let write = |name: &str, content: &str| fs::write(root.join(name), content).unwrap();
    let cli = |args: &[&str], ok: bool| {
        let out = Command::new(env!("CARGO_BIN_EXE_cargo-velocity"))
            .current_dir(root)
            .args(args)
            .arg("--json")
            .output()
            .unwrap();
        assert_eq!(out.status.success(), ok, "{out:?}");
        if out.stdout.is_empty() && !ok {
            return Value::String(String::from_utf8_lossy(&out.stderr).into());
        }
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    fs::create_dir_all(root.join("velocity/policies")).unwrap();
    write(
        "velocity/policies/stream.yaml",
        include_str!("fixtures/stream.yaml"),
    );
    write("Velocity.toml", CONFIG);
    write("input.txt", "fixture");
    let seed = cli(&["check"], true);
    let store = velocity_store::Store::open(root.join(".velocity-store")).unwrap();
    let id = velocity_store::ObjectId::from_hex(seed["composition"].as_str().unwrap()).unwrap();
    fs::write(
        root.join("composition.json"),
        store.get(&id).unwrap().payload,
    )
    .unwrap();
    write(
        "Velocity.toml",
        r#"
[composition]
command=["sh","describe.sh"]
[[tests]]
id="stream"
transition="stream.run.v1"
binding="Runner.stream"
inputs=["left.rs","right.rs"]
command=["grep","-q","good","left.rs"]
"#,
    );
    write(
        "describe.sh",
        r#"cmp -s left.rs right.rs || exit 1
cat composition.json
"#,
    );
    for name in ["left.rs", "right.rs"] {
        write(name, "good")
    }
    cli(&["checkpoint"], true);
    for name in ["left.rs", "right.rs"] {
        write(name, "bad")
    }
    let failure = cli(&["check"], false);
    let from = format!("--from={}", failure["revision"].as_str().unwrap());
    assert_eq!(
        failure["diagnosis"]["candidates"],
        serde_json::json!(["left.rs", "right.rs"])
    );
    assert!(
        cli(&["recover", ".velocity-store", "--apply", &from], false)
            .as_str()
            .unwrap()
            .contains("no unique")
    );
    let partial = cli(
        &[
            "recover",
            ".velocity-store",
            "--apply",
            &from,
            "--path=left.rs",
        ],
        false,
    );
    assert!(partial.as_str().unwrap().contains("recovery undone"));
    assert_eq!(fs::read_to_string(root.join("left.rs")).unwrap(), "bad");
    let both = cli(
        &[
            "recover",
            ".velocity-store",
            "--apply",
            &from,
            "--path=left.rs",
            "--path=right.rs",
        ],
        true,
    );
    assert_eq!(both["diagnosis"]["classification"], "recovered");
    assert_eq!(both["previous"], failure["revision"]);
}

#[test]
fn stale_verification_requires_revisiting_verified() {
    let dir = tempfile::tempdir().unwrap();
    let model = r#"
[project]
id="app"
[policy]
hash="p"
[[components]]
id="Task"
required_ports=[]
transitions=["edit","verify","revise","complete"]
[components.contract]
initial="Ready"
states=["Ready","Dirty","Verified","Done"]
terminal=["Done"]
rules=[
 {transition="edit",from=["Ready"],to="Dirty"},
 {transition="verify",from=["Dirty"],to="Verified"},
 {transition="revise",from=["Verified"],to="Verified"},
 {transition="complete",from=["Verified"],to="Done"}
]
[[invariants]]
id="fresh"
component="Task"
assertion={kind="requires",transition="complete",prerequisite="verify",invalidated_by=["edit","revise"]}
"#;
    let run = |config: &str, args: &[&str], code: i32| {
        fs::write(dir.path().join("Velocity.toml"), config).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_cargo-velocity"))
            .current_dir(dir.path())
            .args(args)
            .arg("--json")
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(code), "{out:?}");
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    assert_eq!(run(model, &["invariants"], 0)[0]["id"], "fresh");
    assert_eq!(
        run(model, &["explore", "--depth=3"], 2)["results"]["fresh"]["verdict"],
        "bounded"
    );
    let bad = run(model, &["counterexample", "--depth=4"], 1);
    let path = bad["results"]["fresh"]["counterexample"]
        .as_array()
        .unwrap();
    assert_eq!(
        path.iter()
            .map(|s| s["transition"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["edit", "verify", "revise", "complete"]
    );
    let fixed = model.replace(
        r#"from=["Verified"],to="Verified""#,
        r#"from=["Verified"],to="Dirty""#,
    );
    assert_eq!(run(&fixed, &["explore"], 0)["status"], "verified");
    let trap = model.replace(
        r#"from=["Dirty"],to="Verified""#,
        r#"from=["Dirty"],to="Dirty""#,
    );
    assert_eq!(
        run(&trap, &["explore"], 2)["results"]["fresh"]["verdict"],
        "vacuous"
    );
    let property = |kind: &str| {
        format!(
            "{}assertion={{kind=\"{kind}\"}}",
            trap.split_once("assertion=").unwrap().0
        )
    };
    assert_eq!(
        run(&property("can_finish"), &["explore"], 1)["results"]["fresh"]["counterexample"],
        serde_json::json!([])
    );
    assert_eq!(
        run(&property("no_dead_ends"), &["explore"], 0)["status"],
        "verified"
    );
}

#[test]
fn reused_passing_test_cannot_hide_invariant_failure() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("velocity/policies")).unwrap();
    fs::write(
        root.join("velocity/policies/stream.yaml"),
        include_str!("fixtures/stream.yaml"),
    )
    .unwrap();
    fs::write(root.join("input.txt"), "unchanged").unwrap();
    let check = |cfg: &str, ok: bool| {
        fs::write(root.join("Velocity.toml"), cfg).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_cargo-velocity"))
            .current_dir(root)
            .args(["check", "--json"])
            .output()
            .unwrap();
        assert_eq!(out.status.success(), ok, "{out:?}");
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    check(CONFIG, true);
    let cfg = format!(
        "{CONFIG}\n[[invariants]]\nid='blocked'\ncomponent='Runner'\nassertion={{kind='forbid_state',state='Done'}}"
    );
    let report = check(&cfg, false);
    assert_eq!(report["reused"], 1);
    assert_eq!(report["failed"], 0);
    assert!(
        report["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["code"] == "invariant_unverified" && d["subject"] == "invariant:blocked")
    );
    assert_eq!(report["diagnosis"]["classification"], "invariant_violation");
    assert_eq!(
        report["invariants"]["blocked"]["counterexample"][0]["transition"],
        "stream.run.v1"
    );
    assert_eq!(check(&cfg, false)["ok"], false);
}

#[test]
fn plan_predicts_commands_without_running_or_publishing() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir_all(root.join("velocity/policies")).unwrap();
    fs::write(
        root.join("velocity/policies/stream.yaml"),
        include_str!("fixtures/stream.yaml"),
    )
    .unwrap();
    let cfg = CONFIG.replace(
        "command=[\"true\"]",
        r#"command=["sh","-c","echo ran >> test.log && grep -q good input.txt"]"#,
    );
    let checks = r#"
[[checks]]
id="lint"
command=["sh","-c","echo ran >> check.log"]
inputs=["input.txt"]
"#;
    fs::write(root.join("Velocity.toml"), format!("{cfg}{checks}")).unwrap();
    fs::write(root.join("input.txt"), "good").unwrap();
    let cli = |cmd: &str, pass: bool| {
        let out = Command::new(env!("CARGO_BIN_EXE_cargo-velocity"))
            .current_dir(root)
            .args([cmd, "--json"])
            .output()
            .unwrap();
        assert_eq!(out.status.success(), pass, "{out:?}");
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    let cold = cli("plan", true);
    assert_eq!(cold["run"], 2);
    assert!(cold.get("ok").is_none());
    for path in ["test.log", "check.log", ".velocity-store"] {
        assert!(!root.join(path).exists())
    }
    let first = cli("check", true);
    assert!(
        first["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["code"] == "uncovered_transition" && d["severity"] == "review")
    );
    assert_eq!(cli("plan", true)["reuse"], 2);
    let second = cli("check", true);
    assert_eq!(second["previous"], first["revision"]);
    assert_eq!(second["reused"], 1);
    assert_eq!(second["checks"][0]["status"], "reused");
    fs::write(root.join("input.txt"), "bad").unwrap();
    let edit = cli("plan", true);
    assert_eq!(edit["run"], 2);
    assert_eq!(
        edit["tests"][0]["changed_inputs"],
        serde_json::json!(["input.txt"])
    );
    for path in ["test.log", "check.log"] {
        assert_eq!(fs::read_to_string(root.join(path)).unwrap(), "ran\n")
    }
    let failed = cli("check", false);
    assert_eq!(failed["diagnostics"][0]["code"], "failed_test");
    for report in [&first, &failed] {
        for item in report["diagnostics"].as_array().unwrap() {
            assert!(report.pointer(item["evidence"].as_str().unwrap()).is_some());
        }
    }
    assert_eq!(cli("plan", true)["tests"][0]["reason"], "previous_failure");
    fs::write(
        root.join("Velocity.toml"),
        checks.replace("inputs=[\"input.txt\"]", ""),
    )
    .unwrap();
    assert_eq!(
        cli("plan", true)["checks"][0]["reason"],
        "no_declared_inputs"
    );
}
