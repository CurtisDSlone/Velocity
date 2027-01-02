//! `cargo velocity find` on a directory that is no Velocity project, in more than one language.

use std::{fs, path::Path, process::Command, process::Output};

fn run(root: &Path, args: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_cargo-velocity"));
    command.current_dir(root).arg("find").args(args);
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
        &["--limit=none", "letter"],
        &["--in=nope", "letter"],
    ] {
        let out = run(dir.path(), args);
        assert!(!out.status.success(), "{args:?}");
        assert!(!out.stderr.is_empty(), "{args:?}");
    }
}

#[test]
fn a_name_is_asked_about_without_words() {
    let root = tempfile::tempdir().unwrap();
    let app = root.path().join("app");
    std::fs::create_dir(&app).unwrap();
    let mail = "def send(to):\n    # Sends one letter.\n    post(to)\n";
    std::fs::write(app.join("mail.py"), mail).unwrap();
    let news = "from mail import send\n\ndef publish():\n    send(1)\n";
    std::fs::write(app.join("news.py"), news).unwrap();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_cargo-velocity"))
        .args(["find", "--callers=send"])
        .current_dir(root.path())
        .env("VELOCITY_FIND_CACHE", root.path().join(".kept"))
        .output()
        .unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    assert_eq!(
        text,
        "app/mail.py:1-3  def send\n    app/news.py:3-4  def publish  at line 4\n"
    );
}
