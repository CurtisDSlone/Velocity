#![cfg(unix)]
//! An effect with no port fails the check unless a person declared its place, and a declaration
//! counts for what a person accepted: through the command itself.
use serde_json::Value;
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

const HOST: &str = "[[outside]]\npath = \"src/host.rs\"\nreason = \"draws on the terminal\"\n";

const EFFECT: &str = "pub fn go() { let _ = std::fs::read(\"a\"); }\n";

/// An application of one package whose one test always passes and crosses its transition.
fn project(outside: &str) -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir_all(root.path().join("velocity/policies")).unwrap();
    fs::create_dir_all(root.path().join("src")).unwrap();
    let write = |name: &str, body: &str| fs::write(root.path().join(name), body).unwrap();
    write("Velocity.toml", &format!("{CONFIG}{outside}"));
    write(
        "Cargo.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
    );
    write("src/lib.rs", "pub mod host;\npub mod desk;\n");
    write("src/host.rs", EFFECT);
    write("src/desk.rs", "pub fn go() {}\n");
    write(
        "velocity/policies/stream.yaml",
        include_str!("fixtures/stream.yaml"),
    );
    write(
        "test.sh",
        r#"printf '{"kind":"monitor","transitions":["stream.run.v1"],"outline":"ran"}' > "$VELOCITY_TRACE_DIR/stream.json"
"#,
    );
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

fn check(root: &Path, expected: bool) -> Value {
    let out = run(root, &["check", "--json"]);
    assert_eq!(out.status.success(), expected, "{out:?}");
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e} {out:?}"))
}

/// What `bootstrap` records for a person at a terminal, which a test has none of: the selected
/// composition as the accepted one, and these `[[outside]]` declarations with it.
fn accept(root: &Path, places: &[(&str, &str)]) {
    let store = Store::open(root.join(".velocity-store")).unwrap();
    let current = store.read_ref("composition/current").unwrap().unwrap();
    let accepted = store.read_ref("composition/accepted").unwrap();
    if accepted.as_ref() != Some(&current) {
        store
            .compare_and_swap_ref("composition/accepted", accepted.as_ref(), &current)
            .unwrap();
    }
    let outside: Vec<Value> = places
        .iter()
        .map(|(path, reason)| serde_json::json!({"path": path, "reason": reason}))
        .collect();
    let id = store
        .put(&Object {
            kind: ObjectKind::Manifest,
            payload: serde_json::to_vec(
                &serde_json::json!({"kind": "outside", "outside": outside}),
            )
            .unwrap(),
        })
        .unwrap();
    let before = store.read_ref("outside/accepted").unwrap();
    store
        .compare_and_swap_ref("outside/accepted", before.as_ref(), &id)
        .unwrap();
}

#[test]
fn an_effect_with_no_port_fails_the_check_and_a_declared_place_does_not() {
    let root = project("");
    let root = root.path();
    let failed = check(root, false);
    assert_eq!(failed["ok"], false);
    assert_eq!(failed["verification"], "failed");
    assert_eq!(
        failed["effects_without_port"],
        serde_json::json!(["./src/host.rs:1 std::fs::read"])
    );
    // The test itself passed: the effect alone is what fails the run.
    assert_eq!(failed["failed"], 0);
    assert_eq!(failed["next"][0], "repair");
    let said = failed["next"].to_string();
    assert!(
        said.contains("./src/host.rs:1 std::fs::read")
            && said.contains("behind a port")
            && said.contains("call it from a transition")
            && said.contains("Do not declare it under [[outside]]")
            && said.contains("a person's decision"),
        "{said}"
    );
    let finding = failed["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|finding| finding["code"] == "effects_without_port")
        .expect("a diagnostic for the effect");
    assert_eq!(finding["severity"], "error");
    assert_eq!(finding["evidence"], "/effects_without_port/0");

    // Declared, the same code passes, and the place stays in view with its count.
    fs::write(root.join("Velocity.toml"), format!("{CONFIG}{HOST}")).unwrap();
    let passed = check(root, true);
    assert_eq!(passed["ok"], true);
    assert_eq!(passed["effects_without_port"], serde_json::json!([]));
    assert_eq!(passed["effects_declared_outside"][0]["path"], "src/host.rs");
    assert_eq!(passed["effects_declared_outside"][0]["uses"], 1);

    // A declaration covers its own place and no other.
    fs::write(root.join("src/desk.rs"), EFFECT).unwrap();
    let other = check(root, false);
    assert_eq!(
        other["effects_without_port"],
        serde_json::json!(["./src/desk.rs:1 std::fs::read"])
    );

    // The effect behind test code is nobody's concern.
    fs::write(
        root.join("src/desk.rs"),
        format!("#[cfg(test)]\nmod tests {{ {EFFECT} }}\n"),
    )
    .unwrap();
    assert_eq!(check(root, true)["ok"], true);
}

#[test]
fn the_environment_and_standard_input_are_read_where_the_program_starts() {
    let root = project("");
    let root = root.path();
    let reads = "pub fn go() {\n    let _ = std::env::var(\"PRICE\");\n    let _ = std::io::stdin();\n    println!(\"{:?}\", std::env::args());\n}\n";
    fs::write(root.join("src/host.rs"), reads).unwrap();
    let report = check(root, false);
    assert_eq!(
        report["effects_without_port"],
        serde_json::json!([
            "./src/host.rs:2 std::env::var",
            "./src/host.rs:3 std::io::stdin"
        ])
    );
    let said = report["next"].to_string();
    assert!(
        said.contains("is read in `main.rs` and handed on as a value")
            && said.contains("in an `impl` block of its struct"),
        "{said}"
    );

    // The same lines where the program starts are what it is given.
    fs::write(root.join("src/host.rs"), "pub fn go() {}\n").unwrap();
    fs::write(
        root.join("src/main.rs"),
        reads.replace("pub fn go", "fn main"),
    )
    .unwrap();
    check(root, true);

    // Another kind of effect is found there as before, and is told nothing of `main.rs`.
    fs::write(
        root.join("src/main.rs"),
        "fn main() { let _ = std::fs::read(\"a\"); }\n",
    )
    .unwrap();
    let report = check(root, false);
    assert_eq!(
        report["effects_without_port"],
        serde_json::json!(["./src/main.rs:1 std::fs::read"])
    );
    assert!(!report["next"].to_string().contains("handed on as a value"));
}

#[test]
fn a_file_its_parent_declares_as_a_test_module_is_not_scanned_as_shipped_code() {
    let root = project(HOST);
    let root = root.path();
    fs::create_dir_all(root.join("src/desk")).unwrap();
    fs::write(
        root.join("src/desk.rs"),
        "#[cfg(test)]\nmod testing;\nmod live;\npub fn go() {}\n",
    )
    .unwrap();
    fs::write(root.join("src/desk/testing.rs"), EFFECT).unwrap();
    fs::write(root.join("src/desk/live.rs"), "pub fn go() {}\n").unwrap();
    let report = check(root, true);
    assert_eq!(report["effects_without_port"], serde_json::json!([]));

    // The same file declared without the attribute ships, and its effect fails the check.
    fs::write(
        root.join("src/desk.rs"),
        "mod testing;\nmod live;\npub fn go() {}\n",
    )
    .unwrap();
    assert_eq!(
        check(root, false)["effects_without_port"],
        serde_json::json!(["./src/desk/testing.rs:1 std::fs::read"])
    );
}

#[test]
fn until_a_person_accepts_the_check_follows_the_file_and_says_so() {
    let root = project(HOST);
    let root = root.path();
    let report = check(root, true);
    assert_eq!(report["outside_accepted"], false);
    assert_eq!(report["outside_change"], serde_json::json!([]));
    assert_eq!(report["review"], "available");
    let said = report["next"].to_string();
    assert!(
        said.contains("declares src/host.rs and no person has accepted that yet")
            && said.contains("cargo velocity bootstrap"),
        "{said}"
    );

    // `bootstrap` with no terminal selects a composition and accepts nothing.
    let out = run(root, &["bootstrap", ".velocity-store", "Velocity.toml"]);
    assert!(out.status.success(), "{out:?}");
    assert!(!String::from_utf8_lossy(&out.stdout).contains("accepted"));
    let store = Store::open(root.join(".velocity-store")).unwrap();
    assert_eq!(store.read_ref("outside/accepted").unwrap(), None);
    assert_eq!(check(root, true)["outside_accepted"], false);

    // A project that declares nothing has nothing to say.
    let plain = project("");
    fs::write(plain.path().join("src/host.rs"), "pub fn go() {}\n").unwrap();
    let report = check(plain.path(), true);
    assert_eq!(report["outside_accepted"], false);
    assert!(!report["next"].to_string().contains("[[outside]]"));
}

#[test]
fn a_change_to_what_a_person_accepted_is_announced_first_on_every_check() {
    let root = project(HOST);
    let root = root.path();
    check(root, true);
    accept(root, &[("src/host.rs", "draws on the terminal")]);
    let same = check(root, true);
    assert_eq!(same["outside_accepted"], true);
    assert_eq!(same["outside_change"], serde_json::json!([]));
    assert!(!same["next"].to_string().contains("[[outside]]"));

    // An agent declares its own effect instead of putting it behind a port.
    fs::write(root.join("src/desk.rs"), EFFECT).unwrap();
    let declared =
        format!("{CONFIG}{HOST}[[outside]]\npath = \"src/desk.rs\"\nreason = \"it is fine\"\n");
    fs::write(root.join("Velocity.toml"), &declared).unwrap();
    for _ in 0..2 {
        // The declaration is honoured, so the run stands; what it reports does not go away.
        let report = check(root, true);
        assert_eq!(
            report["outside_change"],
            serde_json::json!(["added src/desk.rs: it is fine"])
        );
        assert_eq!(report["next"][0], "continue");
        let first = report["next"][1].as_str().unwrap();
        assert!(
            first.contains("is not what a person accepted (added src/desk.rs: it is fine)")
                && first.contains("a person's decision")
                && first.contains("put it back")
                && first.contains("cargo velocity bootstrap"),
            "{first}"
        );
        assert_eq!(report["review"], "available");
        let finding = report["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .find(|finding| finding["code"] == "outside_change")
            .expect("a diagnostic for the change");
        assert_eq!(finding["evidence"], "/outside_change/0");
    }

    // The strict form refuses to vouch for it.
    let out = run(
        root,
        &["verify", ".velocity-store", "--full", "Velocity.toml"],
    );
    assert!(!out.status.success(), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("is not what a person accepted"),
        "{out:?}"
    );

    // A removed declaration and a rewritten reason are changes too.
    fs::write(
        root.join("Velocity.toml"),
        format!("{CONFIG}{}", HOST.replace("draws on the terminal", "hosts")),
    )
    .unwrap();
    fs::write(root.join("src/desk.rs"), "pub fn go() {}\n").unwrap();
    assert_eq!(
        check(root, true)["outside_change"],
        serde_json::json!([
            "changed src/host.rs: the reason was \"draws on the terminal\" and is \"hosts\""
        ])
    );
    fs::write(root.join("Velocity.toml"), CONFIG).unwrap();
    let removed = check(root, false);
    assert_eq!(
        removed["outside_change"],
        serde_json::json!(["removed src/host.rs: draws on the terminal"])
    );
    assert_eq!(
        removed["effects_without_port"],
        serde_json::json!(["./src/host.rs:1 std::fs::read"])
    );

    // Put back as accepted, there is nothing to announce; and a person's acceptance of a
    // longer list is what clears a change.
    fs::write(root.join("Velocity.toml"), format!("{CONFIG}{HOST}")).unwrap();
    assert_eq!(check(root, true)["outside_change"], serde_json::json!([]));
    fs::write(root.join("src/desk.rs"), EFFECT).unwrap();
    fs::write(root.join("Velocity.toml"), &declared).unwrap();
    accept(
        root,
        &[
            ("src/host.rs", "draws on the terminal"),
            ("src/desk.rs", "it is fine"),
        ],
    );
    let accepted = check(root, true);
    assert_eq!(accepted["outside_change"], serde_json::json!([]));
    // The strict form now gets as far as the tests. It still fails here, for a trace nobody
    // approved, which a test cannot do without a terminal.
    let out = run(
        root,
        &["verify", ".velocity-store", "--full", "Velocity.toml"],
    );
    assert!(
        !String::from_utf8_lossy(&out.stderr).contains("is not what a person accepted")
            && String::from_utf8_lossy(&out.stdout).contains("not approved yet"),
        "{out:?}"
    );
}

#[test]
fn the_accepted_declarations_and_the_approval_marker_are_separate_records() {
    let root = project(HOST);
    let root = root.path();
    check(root, true);
    // What `approvals --auto=on` records for a person at a terminal.
    let marker = {
        let store = Store::open(root.join(".velocity-store")).unwrap();
        let id = store
            .put(&Object {
                kind: ObjectKind::TraceApproval,
                payload: serde_json::to_vec(
                    &serde_json::json!({"auto": true, "by": "ana", "previous": null}),
                )
                .unwrap(),
            })
            .unwrap();
        store
            .compare_and_swap_ref("approval/auto", None, &id)
            .unwrap();
        id
    };
    // The marker is no acceptance of the declarations.
    let report = check(root, true);
    assert_eq!(report["outside_accepted"], false);
    assert_eq!(report["outside_change"], serde_json::json!([]));

    accept(root, &[("src/host.rs", "draws on the terminal")]);
    let report = check(root, true);
    assert_eq!(report["outside_accepted"], true);
    assert_eq!(report["outside_change"], serde_json::json!([]));

    // The accepted list is no baseline and does not move the marker.
    let out = run(root, &["approvals", ".velocity-store", "--json"]);
    assert!(out.status.success(), "{out:?}");
    let list: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(list["auto"]["on"], true);
    assert_eq!(list["auto"]["by"], "ana");
    assert_eq!(list["automatic"], serde_json::json!([]));
    assert_eq!(list["by_person"], serde_json::json!([]));
    let store = Store::open(root.join(".velocity-store")).unwrap();
    assert_eq!(store.read_ref("approval/auto").unwrap(), Some(marker));
    assert_eq!(store.history("outside/accepted").unwrap().len(), 1);
}

/// A binding with what the scan does not follow it to: a method, a function handed on as a
/// value, and a struct with an `allow` of its own. Each still fails, and says what to write.
#[test]
fn what_a_binding_reaches_and_the_scan_does_not_follow_is_told_what_to_write() {
    let binding = |body: &str, rest: &str| {
        format!(
            "#[binding(port = PORT, mode = \"production\")]\npub struct Disk;\n#[binding]\nimpl Files for Disk {{\n    fn read(&self, path: Option<&str>) -> String {{ {body} }}\n}}\n{rest}"
        )
    };
    let allowed = "#[allow(clippy::disallowed_methods)]\nfn load(path: &str) -> String { std::fs::read_to_string(path).unwrap() }\n";
    let root = project(HOST);
    let root = root.path();
    let said = |source: &str| {
        fs::write(root.join("src/desk.rs"), source).unwrap();
        let report = check(root, false);
        let found = (
            report["effects_without_port"].clone(),
            report["exemptions_outside_bindings"].clone(),
        );
        (found, report["next"].to_string())
    };
    let places = (
        serde_json::json!(["./src/desk.rs:9 std::fs::read_to_string"]),
        serde_json::json!(["./src/desk.rs:8 #[allow(clippy::disallowed_methods)]"]),
    );

    // Called by its name, a free function is the binding's and passes.
    fs::write(
        root.join("src/desk.rs"),
        binding("load(path.unwrap())", allowed),
    )
    .unwrap();
    check(root, true);

    let (found, next) = said(&binding(
        "Reader.load(path.unwrap())",
        &format!("struct Reader; impl Reader {{\n{allowed}}}\n"),
    ));
    assert_eq!(found, places);
    assert_eq!(
        next.matches("`Reader::load` is a method").count(),
        2,
        "{next}"
    );
    assert!(next.contains("make it a free function"), "{next}");

    let (found, next) = said(&binding(
        "path.map(load).unwrap_or_default()",
        &format!("\n{allowed}"),
    ));
    assert_eq!(found, places);
    assert!(
        next.contains("does not see a binding call `load`"),
        "{next}"
    );
    assert!(next.contains("handed on as a value"), "{next}");

    let (found, next) = said(&binding(
        "Held::default().text",
        "#[allow(clippy::disallowed_types)]\n#[derive(Default)]\nstruct Held { file: Option<std::fs::File>, text: String }\n",
    ));
    assert_eq!(
        found,
        (
            serde_json::json!([]),
            serde_json::json!(["./src/desk.rs:7 #[allow(clippy::disallowed_types)]"])
        )
    );
    assert!(next.contains("`Held` is not a binding"), "{next}");
    assert!(next.contains("std::os::fd::OwnedFd"), "{next}");

    // The same code beside a binding that has nothing to do with it is told none of this.
    let (found, next) = said(&binding(
        "String::new()",
        &format!("struct Reader; impl Reader {{\n{allowed}}}\n"),
    ));
    assert_eq!(found, places);
    assert!(!next.contains("is a method"), "{next}");
}
