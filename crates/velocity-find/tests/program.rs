//! The program by itself on a directory that is no Velocity project, in more than one language.

use std::{fs, path::Path, process::Command, process::Output};

fn run(root: &Path, args: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_velocity-find"));
    command.current_dir(root).args(args);
    command.output().unwrap()
}

fn project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (path, text) in [
        (
            "app/mail.py",
            "def send(to):\n    \"\"\"Sends one letter.\"\"\"\n    return to\n",
        ),
        (
            "web/post.ts",
            "// Sends a letter from the browser.\nexport function post(to: string) {\n  return to;\n}\n",
        ),
        ("docs/mail.md", "# Letters\n\nHow a letter is sent.\n"),
        (
            "built/mail.py",
            "def send_built(to):\n    \"\"\"Sends one letter.\"\"\"\n",
        ),
        (
            ".hidden/mail.py",
            "def send_hidden(to):\n    \"\"\"Sends one letter.\"\"\"\n",
        ),
        (".gitignore", "built/\n"),
    ] {
        let path = dir.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    dir
}

#[test]
fn code_is_found_in_any_language_and_nothing_is_written() {
    let dir = project();
    let out = run(dir.path(), &["send", "a", "letter"]);
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(out.status.success(), "{text}");
    assert!(text.contains("app/mail.py:1-3  def send\n"), "{text}");
    assert!(text.contains("web/post.ts:1-4"), "{text}");
    for absent in ["built", "hidden", "docs/"] {
        assert!(!text.contains(absent), "{absent}: {text}");
    }
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 6);
}

#[test]
fn its_options_narrow_the_search_and_json_says_what_was_read() {
    let dir = project();
    let out = run(
        dir.path(),
        &["--json", "--in=app", "--limit=1", "send", "letter"],
    );
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["files"], 1);
    assert_eq!(report["hits"].as_array().unwrap().len(), 1);
    assert_eq!(report["hits"][0]["path"], "app/mail.py");
    let out = run(dir.path(), &["--scope=docs", "letter"]);
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(
        text.contains("docs/mail.md:") && !text.contains(".py"),
        "{text}"
    );
}

#[test]
fn what_cannot_be_searched_is_said() {
    let dir = project();
    assert_eq!(run(dir.path(), &["zebra"]).status.code(), Some(1));
    for args in [
        &[][..],
        &["--scope=tests", "letter"],
        &["--sort=name", "letter"],
        &["--limit=none", "letter"],
        &["--in=nope", "letter"],
    ] {
        let out = run(dir.path(), args);
        assert!(!out.status.success(), "{args:?}");
        assert!(!out.stderr.is_empty(), "{args:?}");
    }
}

const LIB: &str = "/// Opens the door.\npub fn open_door() {\n    lift_latch();\n}\nfn lift_latch() {}\nfn visit() {\n    open_door();\n}\n";

fn asked(root: &std::path::Path, args: &[&str]) -> (Option<i32>, String) {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_velocity-find"))
        .args(args)
        .current_dir(root)
        .env("VELOCITY_FIND_CACHE", root.join(".kept"))
        .output()
        .unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    (output.status.code(), text)
}

#[test]
fn the_map_answers_and_follows_what_changes() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let file = root.join("lib.rs");
    let write = |text: &str, ago: u64| {
        std::fs::write(&file, text).unwrap();
        let when = std::time::SystemTime::now() - std::time::Duration::from_secs(ago);
        let file = std::fs::File::options().write(true).open(&file).unwrap();
        file.set_modified(when).unwrap();
    };
    write(LIB, 60);
    let callers = ["--callers=open_door"];
    let first = "lib.rs:1-4  fn open_door\n    lib.rs:6-8  fn visit  at line 7\n";
    assert_eq!(asked(root, &callers), (Some(0), first.into()));
    // The second answer comes from what was kept.
    let kept = || {
        std::fs::read_dir(root.join(".kept"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path()
    };
    assert_eq!(asked(root, &callers), (Some(0), first.into()));
    // A damaged one is made again.
    std::fs::write(kept(), "velocity-find map").unwrap();
    assert_eq!(asked(root, &callers), (Some(0), first.into()));
    write(&LIB.replace("visit", "enter"), 30);
    assert!(asked(root, &callers).1.contains("fn enter"));

    let (_, text) = asked(root, &["--impact=lift_latch", "--json"]);
    let impact: serde_json::Value = serde_json::from_str(&text).unwrap();
    let reached = impact["places"][0]["reached"].as_array().unwrap();
    assert_eq!(
        (reached[1]["name"].as_str(), reached[1]["step"].as_u64()),
        (Some("enter"), Some(2))
    );
    assert!(
        asked(root, &["--uses=open_door"])
            .1
            .contains("fn lift_latch")
    );

    let (code, text) = asked(root, &["--explain", "open", "the", "door"]);
    assert_eq!(code, Some(0));
    for part in [
        "    2  pub fn open_door() {",
        "used by",
        "fn enter",
        "uses",
        "fn lift_latch",
    ] {
        assert!(text.contains(part), "{part}: {text}");
    }

    std::fs::remove_file(&file).unwrap();
    assert_eq!(asked(root, &callers).0, Some(1));
    for wrong in [
        &["--callers=a", "--uses=b"][..],
        &["--callers=a", "words"],
        &["--callers=a", "--scope=docs"],
        &["words", "--depth=2"],
        &["--impact=a", "--depth=0"],
    ] {
        assert_eq!(asked(root, wrong).0, Some(2), "{wrong:?}");
    }
}
