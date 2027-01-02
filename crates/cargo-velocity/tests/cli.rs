//! A command line that is wrong leaves the directory it ran in exactly as it was.
use std::{fs, path::Path, process::Command};

fn run(root: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_cargo-velocity"))
        .current_dir(root)
        .args(args)
        .output()
        .expect("run cargo-velocity")
}

fn entries(root: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(root)
        .expect("read the directory")
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    names
}

#[test]
fn a_malformed_invocation_creates_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let malformed: &[&[&str]] = &[
        // The two that were seen to create a directory named after the option.
        &["metrics", "--json"],
        &["history", "--config=examples/app/Velocity.toml"],
        &["last-good", "--json"],
        &["diagnose", "--json"],
        &["recover", "--apply"],
        &["inspect", "--json"],
        &["log", "--json"],
        &["show", "--json", "test"],
        &["diff", "--json", "a", "b"],
        &["affected", "--config=Velocity.toml", "component:A"],
        &["bootstrap", "--json", "Velocity.toml"],
        &["bootstrap", "store"],
        &["test", "--affected", "component:A"],
        &["verify", "--full"],
        &["approve", "--by", "someone", "test"],
        &["rollback", "--json"],
        &["restore", "--apply", "current"],
        &["init", "--json"],
        &["init", "a.toml", "b.toml"],
        &["skill", "--json"],
        &["new"],
        &["new", "app", "--unknown=1"],
        &["add", "component"],
        &["check", "store"],
        &["check", "--stroe=store"],
        &["check", "--store="],
        &["checkpoint", "--store=a", "--store=b"],
        &["plan", "--store"],
        &["graph", "extra"],
        &["metrics"],
        &["metrcs", "store"],
        &["--json"],
    ];
    for args in malformed {
        let out = run(root, args);
        assert_eq!(out.status.code(), Some(2), "{args:?} {out:?}");
        assert!(
            entries(root).is_empty(),
            "{args:?} left {:?}",
            entries(root)
        );
    }
}

#[test]
fn a_malformed_invocation_that_asks_for_json_says_so_on_standard_output() {
    let dir = tempfile::tempdir().unwrap();
    let out = run(dir.path(), &["metrics", "--json"]);
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).expect("json");
    assert_eq!(report["ok"], false);
    assert!(String::from_utf8_lossy(&out.stderr).contains("usage: cargo-velocity history|metrics"));
}

#[test]
fn inspecting_a_store_that_is_not_there_does_not_create_it() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let inspections: &[&[&str]] = &[
        &["metrics", "missing"],
        &["metrics", "missing", "--json"],
        &["history", "missing"],
        &["last-good", "missing"],
        &["diagnose", "missing"],
        &["recover", "missing"],
        &["restore", "missing", "current"],
        &["inspect", "missing"],
        &["log", "missing"],
        &["show", "missing", "test"],
        &["diff", "missing", "a", "b"],
        &["affected", "missing", "component:A"],
        &["test", "missing", "--affected", "component:A"],
        &["verify", "missing", "--full"],
        &["approve", "missing", "test", "--by", "someone"],
        &["rollback", "missing", "composition/current"],
    ];
    for args in inspections {
        let out = run(root, args);
        assert_eq!(out.status.code(), Some(2), "{args:?} {out:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("there is no store at missing"),
            "{args:?} {out:?}"
        );
        assert!(
            entries(root).is_empty(),
            "{args:?} left {:?}",
            entries(root)
        );
    }
    // A directory that is not a store is not made into one either.
    fs::create_dir(root.join("plain")).unwrap();
    assert_eq!(run(root, &["log", "plain"]).status.code(), Some(2));
    assert_eq!(fs::read_dir(root.join("plain")).unwrap().count(), 0);
}

#[test]
fn the_commands_that_create_still_create() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    assert!(run(root, &["init"]).status.success());
    assert!(run(root, &["init", "other/Velocity.toml"]).status.success());
    assert!(root.join("Velocity.toml").is_file());
    assert!(root.join("other/Velocity.toml").is_file());
    assert!(run(root, &["skill", "project"]).status.success());
    assert!(root.join("project").is_dir());
    // An existing store is read where it is, with the option after it.
    velocity_store::Store::open(root.join("store")).unwrap();
    let out = run(root, &["history", "store", "--json"]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("no development history"));
    assert_eq!(
        entries(root),
        ["Velocity.toml", "other", "project", "store"]
    );
}

#[test]
fn the_version_is_printed_however_it_is_started() {
    let dir = tempfile::tempdir().unwrap();
    let line = format!("cargo-velocity {}\n", env!("CARGO_PKG_VERSION"));
    // Cargo passes its subcommand's name first.
    for args in [&["--version"][..], &["-V"], &["velocity", "--version"]] {
        let output = run(dir.path(), args);
        assert!(output.status.success(), "{args:?}");
        assert_eq!(String::from_utf8_lossy(&output.stdout), line, "{args:?}");
    }
    let more = run(dir.path(), &["--version", "check"]);
    assert_eq!(more.status.code(), Some(2));
    assert!(more.stdout.is_empty());
    assert!(entries(dir.path()).is_empty());
}
