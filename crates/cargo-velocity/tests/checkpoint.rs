#![cfg(unix)]
use serde_json::Value;
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    process::Command,
};

#[test]
fn native_recovery_without_a_repository_or_git_binary() {
    let root = std::env::temp_dir().join(format!(
        "velocity-recovery-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(root.join("velocity/policies")).unwrap();
    let write = |name: &str, body: &str| fs::write(root.join(name), body).unwrap();
    let bin = tempfile::tempdir().unwrap();
    for name in ["cargo", "rustc", "sh", "grep", "cat"] {
        let program = std::env::split_paths(&std::env::var_os("PATH").unwrap())
            .map(|dir| dir.join(name))
            .find(|p| p.is_file())
            .unwrap();
        symlink(program, bin.path().join(name)).unwrap();
    }
    write(".velocityignore", "private.json\n");
    write(".gitignore", "ignored.rs\n");
    write("private.json", "private");
    write("ignored.rs", "ignored");
    write(".env.json", "local");
    write(
        "Velocity.toml",
        r#"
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
"#,
    );
    write(
        "velocity/policies/stream.yaml",
        include_str!("fixtures/stream.yaml"),
    );
    write(
        "test.sh",
        r#"printf '{"kind":"monitor","transitions":["stream.run.v1"],"outline":"%s"}' "$(cat 'a file.rs')" > "$VELOCITY_TRACE_DIR/stream.json"
grep -q good "a file.rs"
"#,
    );
    write("a file.rs", "good\n");
    write("other.rs", "staged\n");
    write("deleted.rs", "initial\n");
    fs::set_permissions(root.join("deleted.rs"), fs::Permissions::from_mode(0o751)).unwrap();
    let cli = |args: &[&str], expected: bool| {
        let out = Command::new(env!("CARGO_BIN_EXE_cargo-velocity"))
            .current_dir(&root)
            .env("PATH", bin.path())
            .args(args)
            .arg("--json")
            .output()
            .unwrap();
        assert_eq!(out.status.success(), expected, "{out:?}");
        if out.stdout.is_empty() && !expected {
            return Value::String(String::from_utf8_lossy(&out.stderr).into_owned());
        }
        serde_json::from_slice::<Value>(&out.stdout).unwrap_or_else(|e| panic!("{e} {out:?}"))
    };
    let transition = cli(&["describe", "transition", "stream.run.v1"], true);
    assert_eq!(transition["component"]["id"], "Runner");
    assert_eq!(
        cli(&["impact", "component:Runner"], true)["tests"],
        serde_json::json!(["stream"])
    );
    assert_eq!(
        cli(&["dependencies", "test:stream"], true)["dependencies"],
        serde_json::json!(["binding:Runner.stream", "transition:stream.run.v1"])
    );
    assert_eq!(cli(&["impact", "transition:typo"], false)["ok"], false);
    assert!(!root.join(".velocity-store").exists());
    let first = cli(&["checkpoint", "--objective=first"], true);
    assert_eq!(first.get("evidence_gap_diff"), Some(&Value::Null));
    assert_eq!(first["behavioral_changes"], 1);
    assert_eq!(first["behavior_diff"][0]["before"], Value::Null);
    assert_eq!(first["review"], "available");
    assert!(!root.join(".git").exists());
    assert!(!root.join(".velocity-store/source.git").exists());
    let history = cli(&["history", ".velocity-store"], true);
    let source = &history[0]["source"];
    assert_eq!(source["format"], "velocity-source-v1");
    let store = velocity_store::Store::open(root.join(".velocity-store")).unwrap();
    let tree = store
        .get(&velocity_store::ObjectId::from_hex(source["tree"].as_str().unwrap()).unwrap())
        .unwrap();
    assert_eq!(tree.kind, velocity_store::ObjectKind::SourceTree);
    let files = serde_json::from_slice::<Value>(&tree.payload).unwrap();
    for excluded in ["private.json", "ignored.rs", ".env.json"] {
        assert!(files.get(excluded).is_none());
    }
    let id = first["revision"].as_str().unwrap();
    write("a file.rs", "bad\n");
    write("new.rs", "new\n");
    fs::remove_file(root.join("deleted.rs")).unwrap();
    let second = cli(&["check"], false);
    assert!(second["evidence_gap_diff"]["added"]["transitions"].is_array());
    assert_eq!(second["previous"], id);
    assert_eq!(second["behavioral_changes"], 1);
    assert_eq!(
        second["behavior_diff"][0]["before"],
        first["behavior_diff"][0]["after"]
    );
    assert_eq!(second["last_good"], id);
    assert_eq!(second["next"][0], "repair");
    assert_eq!(cli(&["last-good", ".velocity-store"], true)["revision"], id);
    assert_eq!(
        cli(&["history", ".velocity-store"], true)[1]["objective"],
        "first"
    );
    let diff = cli(&["diff", ".velocity-store", id, "feedback/latest"], true);
    assert!(!diff["diff"].as_array().unwrap().is_empty());
    let one = cli(
        &["restore", ".velocity-store", id, "--path=a file.rs"],
        true,
    );
    assert_eq!(one["paths"], serde_json::json!(["a file.rs"]));
    write("other.rs", "unrelated\n");
    let preview = cli(&["restore", ".velocity-store", "feedback/latest~1"], true);
    assert_eq!(preview["paths"].as_array().unwrap().len(), 3);
    assert_eq!(fs::read_to_string(root.join("a file.rs")).unwrap(), "bad\n");
    write("a file.rs", "user change\n");
    let apply = ["restore", ".velocity-store", id, "--apply"];
    assert!(
        cli(&apply, false)
            .as_str()
            .unwrap()
            .contains("restore conflict")
    );
    assert!(root.join("new.rs").exists());
    write("a file.rs", "bad\n");
    // A newly introduced symlink must never redirect a write outside the root.
    let external = bin.path().join("external");
    fs::write(&external, "unchanged").unwrap();
    symlink(&external, root.join("deleted.rs")).unwrap();
    assert!(
        cli(&apply, false)
            .as_str()
            .unwrap()
            .contains("unsafe restore path")
    );
    assert_eq!(fs::read_to_string(external).unwrap(), "unchanged");
    assert_eq!(fs::read_to_string(root.join("a file.rs")).unwrap(), "bad\n");
    fs::remove_file(root.join("deleted.rs")).unwrap();
    cli(&apply, true);
    assert_eq!(
        fs::read_to_string(root.join("a file.rs")).unwrap(),
        "good\n"
    );
    assert_eq!(
        fs::read_to_string(root.join("other.rs")).unwrap(),
        "unrelated\n"
    );
    assert!(root.join("deleted.rs").exists());
    assert!(!root.join("new.rs").exists());
    assert_eq!(
        root.join("deleted.rs")
            .metadata()
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o751
    );
    let third = cli(&["check"], true);
    assert_eq!(third["previous"], second["revision"]);
    assert_eq!(third["next"][0], "continue");
    assert_eq!(third["review"], "available");
    let same = cli(&["check"], true);
    assert_eq!(same["review"], "clear");
    assert_eq!(same["behavioral_changes"], 0);
    write("a file.rs", "good change");
    let intentional = cli(&["check"], true);
    assert_eq!(intentional["review"], "available");
    assert_eq!(intentional["behavioral_changes"], 1);
    assert_eq!(intentional["next"][0], "continue");
    write(
        "Velocity.toml",
        &format!(
            "{}\n# changed requirements",
            fs::read_to_string(root.join("Velocity.toml")).unwrap()
        ),
    );
    write("a file.rs", "broken");
    let incompatible = cli(&["check"], false);
    assert_eq!(incompatible["verification"], "failed");
    assert_eq!(incompatible["last_good"], Value::Null);
    fs::remove_dir_all(root).unwrap();
}
