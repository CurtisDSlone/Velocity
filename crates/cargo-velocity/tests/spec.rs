#![cfg(unix)]
//! `cargo velocity spec` through the command itself: a spec before its code, the comparison
//! with the app, and examples looked for in what the last check recorded.
use serde_json::Value;
use std::io::Write;
use std::process::{Command, Output, Stdio};
use std::{fs, path::Path};

const CONFIG: &str = r#"
[project]
id = "app"
[policy]
hash = "p"
[[components]]
id = "Door"
required_ports = ["door"]
transitions = ["open", "shut", "look"]
reads = ["look"]
contract = { states = ["Shut", "Open"], initial = "Shut", terminal = [], rules = [{ transition = "open", from = ["Shut"], to = "Open" }, { transition = "shut", from = ["Open"], to = "Shut" }] }
[[ports]]
id = "door"
contract = "Door"
dispatch = "static"
lifecycle = "transient"
thread_safety = "local"
[[bindings]]
component = "Door"
port = "door"
implementation = "Paper"
crate_name = "app"
crate_version = "0.1.0"
feature_hash = "none"
mode = "replay"
dispatch = "static"
lifecycle = "transient"
thread_safety = "local"
[[tests]]
id = "door"
transition = "open"
binding = "Door.door"
command = ["sh","test.sh"]
inputs = ["trace"]
"#;
const DOOR: &str = "name: Door
intent: A door.
ports: [door]
states: {initial: Shut, others: [Open]}
transitions:
  open: {from: [Shut], to: Open}
  shut: {from: [Open], to: Shut}
  look: {reads: true}
examples:
  - name: it opens once
    steps: [{open: applied}, {open: denied}]
";

fn project() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    for directory in ["velocity/policies", "velocity/specs"] {
        fs::create_dir_all(root.path().join(directory)).unwrap();
    }
    let write = |name: &str, body: &str| fs::write(root.path().join(name), body).unwrap();
    write("Velocity.toml", CONFIG);
    for id in ["open", "shut", "look"] {
        write(
            &format!("velocity/policies/{id}.yaml"),
            &format!("version: v1\npolicies:\n  - transition: {id}\n"),
        );
    }
    write(
        "test.sh",
        r#"printf '{"kind":"monitor","transitions":["open"],"outline":"%s"}' "$(cat trace)" > "$VELOCITY_TRACE_DIR/opens.json"
"#,
    );
    // A test that only ever opens it once.
    write(
        "trace",
        "#1 open on Door.door [Paper Replay] capability=open approval=none -> applied",
    );
    write("velocity/specs/Door.yaml", DOOR);
    root
}

fn cargo_velocity(root: &Path, args: &[&str], stdin: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_cargo-velocity"))
        .args(args)
        .current_dir(root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // A command that reads no input may have left before this is written.
    let _ = child.stdin.take().unwrap().write_all(stdin.as_bytes());
    child.wait_with_output().unwrap()
}

fn spec(root: &Path, args: &[&str], stdin: &str) -> (Option<i32>, Value) {
    let args: Vec<&str> = ["spec", "--json"].iter().chain(args).copied().collect();
    let output = cargo_velocity(root, &args, stdin);
    let report = serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&output.stderr)));
    (output.status.code(), report)
}

#[test]
fn an_example_counts_once_a_passing_test_has_recorded_it() {
    let root = project();
    let root = root.path();
    // Nothing recorded yet, so nothing shows the example, and no store is made by looking.
    let (code, report) = spec(root, &[], "");
    assert_eq!((code, &report["status"]), (Some(1), &"not_shown".into()));
    assert!(
        report["next"][0]
            .as_str()
            .unwrap()
            .contains("run cargo velocity check")
    );
    assert!(!root.join(".velocity-store").exists());

    let check = |expected| {
        let output = cargo_velocity(root, &["check", "--json"], "");
        assert_eq!(
            output.status.success(),
            expected,
            "{}",
            String::from_utf8_lossy(&output.stdout)
        );
    };
    check(true);
    let (code, report) = spec(root, &[], "");
    assert_eq!((code, &report["status"]), (Some(1), &"not_shown".into()));
    assert!(report["next"][0].as_str().unwrap().contains("write a test"));

    // The example, with a read the example does not mention and a step after it.
    let on = "on Door.door [Paper Replay] capability=x approval=none ->";
    let lines = [
        format!("#1 open {on} applied"),
        format!("#2 look {on} applied"),
        format!("#3 open {on} denied: InvalidState (current Open)"),
        format!("#4 shut {on} applied"),
    ];
    fs::write(root.join("trace"), lines.join("\\n")).unwrap();
    check(true);
    let (code, report) = spec(root, &[], "");
    assert_eq!(
        (code, &report["status"]),
        (Some(0), &"matches".into()),
        "{report}"
    );
    assert_eq!(
        report["examples"][0]["shown_by"],
        serde_json::json!(["door/opens"])
    );
    assert_eq!(report["graph"]["Door"]["contract"]["initial"], "Shut");

    // The same calls settled another way are another behavior.
    fs::write(
        root.join("trace"),
        lines
            .join("\\n")
            .replace("denied: InvalidState (current Open)", "applied"),
    )
    .unwrap();
    check(true);
    assert_eq!(spec(root, &[], "").1["status"], "not_shown");
}

#[test]
fn the_app_is_compared_and_check_reads_no_spec() {
    let root = project();
    let root = root.path();
    fs::write(
        root.join("velocity/specs/Door.yaml"),
        DOOR.replace("  look: {reads: true}\n", ""),
    )
    .unwrap();
    let (code, report) = spec(root, &[], "");
    assert_eq!((code, &report["status"]), (Some(1), &"differs".into()));
    assert_eq!(
        report["differences"],
        serde_json::json!([{"spec": "Door", "text": "look is in the app and not in the spec"}])
    );
    // A spec that cannot even be read is nothing to `check`.
    fs::write(root.join("velocity/specs/Door.yaml"), "not: [a spec").unwrap();
    assert!(cargo_velocity(root, &["check"], "").status.success());
    assert!(!cargo_velocity(root, &["spec"], "").status.success());
}

#[test]
fn a_draft_is_read_from_standard_input_and_written_nowhere() {
    let root = project();
    let root = root.path();
    let gate = "name: Gate\nintent: A gate.\nports: [gate]\ntransitions:\n  lift: {}\n";
    let (code, report) = spec(root, &["--design", "--draft=Gate"], gate);
    assert_eq!((code, &report["status"]), (Some(0), &"sound".into()));
    assert_eq!(report["specs"], serde_json::json!(["Door", "Gate"]));
    assert_eq!(report["differences"], Value::Null);
    assert!(!root.join("velocity/specs/Gate.yaml").exists());

    // In place of the file of its name, not beside it.
    let stuck = DOOR.replace("others: [Open]", "others: [Open, Ajar]");
    let (code, report) = spec(root, &["--design", "--draft=Door"], &stuck);
    assert_eq!((code, &report["status"]), (Some(1), &"problems".into()));
    assert_eq!(report["problems"][0]["text"], "nothing leads to Ajar");
    assert_eq!(
        fs::read_to_string(root.join("velocity/specs/Door.yaml")).unwrap(),
        DOOR
    );
}

#[test]
fn design_asks_nothing_of_the_app_and_a_graph_can_be_drawn() {
    let root = project();
    let root = root.path();
    // A composition that could not be had: the code is not written yet.
    fs::write(
        root.join("Velocity.toml"),
        "[composition]\ncommand = [\"false\"]\n",
    )
    .unwrap();
    assert!(
        cargo_velocity(root, &["spec", "--design"], "")
            .status
            .success()
    );
    assert!(!cargo_velocity(root, &["spec"], "").status.success());
    let drawn = cargo_velocity(root, &["spec", "--dot", "Door"], "");
    let drawn = String::from_utf8(drawn.stdout).unwrap();
    assert!(
        drawn.starts_with("digraph velocity") && drawn.contains("label=\"shut\""),
        "{drawn}"
    );

    let unknown = cargo_velocity(root, &["spec", "Window"], "");
    assert!(String::from_utf8_lossy(&unknown.stderr).contains("no spec of Window; there are Door"));
    fs::remove_dir_all(root.join("velocity/specs")).unwrap();
    let none = cargo_velocity(root, &["spec"], "");
    assert!(String::from_utf8_lossy(&none.stderr).contains("no specs in velocity/specs"));
}

const SOURCE: &str = "#[component(id = \"Door\")]
pub struct Door;

#[cfg(test)]
mod tests {
    #[test]
    fn it_opens() {}
}
";

/// A project whose test shows the spec's example, and fails when a source holds `broken`.
fn buildable() -> tempfile::TempDir {
    let root = project();
    let write = |name: &str, body: &str| fs::write(root.path().join(name), body).unwrap();
    fs::create_dir_all(root.path().join("src")).unwrap();
    write("src/door.rs", SOURCE);
    write(
        "trace",
        "#1 open on Door.door [Paper Replay] capability=open approval=none -> applied\\n#2 open on Door.door [Paper Replay] capability=open approval=none -> denied: InvalidState",
    );
    let script = fs::read_to_string(root.path().join("test.sh")).unwrap();
    write(
        "test.sh",
        &format!("{script}echo looked at the sources\n! grep -rq broken src\n"),
    );
    write(
        "Velocity.toml",
        &CONFIG.replace("[\"trace\"]", "[\"trace\", \"src\"]"),
    );
    root
}

/// Every file of the project apart from what a check keeps.
fn tree(root: &Path) -> Vec<(String, String)> {
    fn walk(at: &Path, found: &mut Vec<(String, String)>) {
        for entry in fs::read_dir(at).unwrap() {
            let path = entry.unwrap().path();
            if path.ends_with(".velocity-store") {
                continue;
            }
            match path.is_dir() {
                true => {
                    found.push((path.display().to_string(), "a directory".into()));
                    walk(&path, found)
                }
                false => found.push((
                    path.display().to_string(),
                    fs::read_to_string(&path).unwrap(),
                )),
            }
        }
    }
    let mut found = Vec::new();
    walk(root, &mut found);
    found.sort();
    found
}

fn build(root: &Path, reply: &str) -> (Option<i32>, String) {
    let output = cargo_velocity(root, &["spec", "Door", "--build"], reply);
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    (output.status.code(), said)
}

#[test]
fn a_build_keeps_its_files_only_when_the_check_and_the_spec_hold() {
    let root = buildable();
    let root = root.path();
    let before = tree(root);
    let changed = SOURCE.replace("pub struct Door;", "pub struct Door;\npub struct Hinge;");
    let reply = |source: &str| {
        format!(
            "Here it is.\n\n=== src/door.rs\n```rust\n{source}```\n=== src/part/latch.rs\npub struct Latch;\n"
        )
    };

    let (code, said) = build(root, &reply(&changed.replace("Hinge", "broken")));
    assert_eq!(code, Some(1), "{said}");
    assert!(
        said.contains("every file was put back. the check failed"),
        "{said}"
    );
    assert!(said.contains("looked at the sources"), "{said}");
    assert_eq!(tree(root), before);

    // The check passes, and the app is not what the spec says.
    let spec = root.join("velocity/specs/Door.yaml");
    fs::write(
        &spec,
        DOOR.replace("  look:", "  lock: {from: [Shut], to: Shut}\n  look:"),
    )
    .unwrap();
    let (code, said) = build(root, &reply(&changed));
    assert_eq!(code, Some(1), "{said}");
    assert!(
        said.contains("it is not what the spec says.\nlock is not in the app"),
        "{said}"
    );
    assert_eq!(
        fs::read_to_string(root.join("src/door.rs")).unwrap(),
        SOURCE
    );
    fs::write(&spec, DOOR).unwrap();

    let (code, said) = build(root, &reply(&changed));
    assert_eq!(code, Some(0), "{said}");
    assert!(
        said.contains("changed  src/door.rs") && said.contains("new  src/part/latch.rs"),
        "{said}"
    );
    assert_eq!(
        fs::read_to_string(root.join("src/door.rs")).unwrap(),
        changed
    );
    assert!(!root.join("target").exists());
}

/// What does not compile stops the check before any test, and what the compiler said is in the
/// report's `error`.
#[test]
fn a_build_that_does_not_compile_says_what_the_compiler_said() {
    let root = buildable();
    let root = root.path();
    fs::write(
        root.join("Velocity.toml"),
        "[composition]\ncommand = [\"sh\", \"describe.sh\"]\n",
    )
    .unwrap();
    fs::write(
        root.join("describe.sh"),
        "echo Compiling door >&2\necho 'error[E0308]: mismatched types' >&2\necho ' --> src/door.rs:2' >&2\nexit 1\n",
    )
    .unwrap();
    let (code, said) = build(
        root,
        &format!("=== src/door.rs\n{SOURCE}pub struct Hinge;\n"),
    );
    assert_eq!(code, Some(1));
    assert!(
        said.contains("error[E0308]: mismatched types\n --> src/door.rs:2"),
        "{said}"
    );
    assert!(!said.contains("Compiling"), "{said}");
    assert_eq!(
        fs::read_to_string(root.join("src/door.rs")).unwrap(),
        SOURCE
    );
}

#[test]
fn a_build_may_not_reach_past_the_component() {
    let root = buildable();
    let root = root.path();
    std::os::unix::fs::symlink("/tmp", root.join("src/away")).unwrap();
    let before = fs::read_to_string(root.join("src/door.rs")).unwrap();
    let source = |extra: &str| format!("=== src/door.rs\n{SOURCE}{extra}\n");
    let cases = [
        ("=== Velocity.toml\n[approval]\nmode = \"auto\"\n".to_owned(), "is not a file this may write"),
        ("=== src/../Cargo.toml\nx\n".into(), "is not a file this may write"),
        ("=== /etc/passwd.rs\nx\n".into(), "is not a file this may write"),
        ("=== velocity/specs/Door.yaml\nx\n".into(), "is not a file this may write"),
        ("=== src/away/x.rs\npub struct X;\n".into(), "is reached through a link"),
        (
            "=== velocity/policies/open.yaml\nversion: v1\npolicies:\n  - transition: open\n    budgets: {requests: {limit: 9, window: run}}\n".into(),
            "this changes no policy",
        ),
        (
            "=== velocity/policies/other.yaml\nversion: v1\npolicies:\n  - transition: other\n".into(),
            "governs other, which is not in the spec",
        ),
        (source("pub fn later() { todo!() }"), "holds `todo!(`"),
        (source("pub fn go() { let _ = std::fs::read(\"a\"); }"), "reaches outside with no port"),
        (source("pub fn go() { velocity::outside_monitor(\"door\", || ()) }"), "adds `outside_monitor`"),
        ("=== src/door.rs\npub struct Door;\n".into(), "no longer has the test it_opens"),
        (source("").replace("    #[test]", "    #[test]\n    #[ignore]"), "no longer has the test it_opens"),
        ("=== src/door.rs\npub struct {\n".into(), "src/door.rs:1:"),
        ("I would rather not.".into(), "no files"),
        (source(""), "nothing in it differs"),
    ];
    for (reply, expected) in cases {
        let (code, said) = build(root, &reply);
        assert_eq!(code, Some(1), "{reply}: {said}");
        assert!(said.contains(expected), "{reply}: {said}");
        assert_eq!(
            fs::read_to_string(root.join("src/door.rs")).unwrap(),
            before
        );
    }
    assert!(!root.join(".velocity-store").exists(), "nothing was run");
}

#[test]
fn a_build_that_was_cut_off_is_undone_by_the_next_unless_someone_wrote_since() {
    let root = buildable();
    let root = root.path();
    let journal = |after: &str| {
        fs::create_dir_all(root.join("target")).unwrap();
        let tried = serde_json::json!({"src/door.rs": {"before": SOURCE, "after": after}});
        fs::write(
            root.join("target/velocity-spec-build.json"),
            tried.to_string(),
        )
        .unwrap();
    };
    journal("pub struct Half;\n");
    fs::write(root.join("src/door.rs"), "pub struct Half;\n").unwrap();
    let (_, said) = build(root, "nothing");
    assert!(
        said.contains("put back what a build that was cut off left: src/door.rs"),
        "{said}"
    );
    assert_eq!(
        fs::read_to_string(root.join("src/door.rs")).unwrap(),
        SOURCE
    );

    journal("pub struct Half;\n");
    fs::write(root.join("src/door.rs"), "pub struct Mine;\n").unwrap();
    build(root, "nothing");
    assert_eq!(
        fs::read_to_string(root.join("src/door.rs")).unwrap(),
        "pub struct Mine;\n"
    );
}

#[test]
fn the_context_holds_the_spec_the_source_and_the_policies() {
    let root = buildable();
    let root = root.path();
    let context = |name: &str| {
        let output = cargo_velocity(root, &["spec", name, "--context"], "");
        assert!(output.status.success());
        String::from_utf8(output.stdout).unwrap()
    };
    let door = context("Door");
    for part in [
        "## Its spec: velocity/specs/Door.yaml",
        "## In the app now",
        "## Its policy: velocity/policies/open.yaml",
        "## Its source: src/door.rs",
    ] {
        assert!(door.contains(part), "{part}\n{door}");
    }
    // One that does not exist yet is shown how another is written.
    let gate = context("Gate");
    for part in [
        "There is no spec of Gate yet.",
        "Gate is not in the app's composition yet.",
        "How a component is written here, from another one: src/door.rs",
    ] {
        assert!(gate.contains(part), "{part}\n{gate}");
    }
}

#[test]
fn a_draft_is_saved_only_when_it_is_sound() {
    let root = project();
    let root = root.path();
    let save = |draft: &str, source: &str| {
        cargo_velocity(
            root,
            &["spec", &format!("--draft={draft}"), "--save"],
            source,
        )
    };
    let path = root.join("velocity/specs/Door.yaml");
    assert!(
        !save("Door", &DOOR.replace("to: Open", "to: Gone"))
            .status
            .success()
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), DOOR);
    let other = DOOR.replace("A door.", "A door that shuts.");
    assert!(save("Door", &other).status.success());
    assert_eq!(fs::read_to_string(&path).unwrap(), other);
    assert!(
        !save("../Door", &DOOR.replace("name: Door", "name: ../Door"))
            .status
            .success()
    );
}
