//! What the shell-backed bindings share: the allowlist, running a command in the project, and
//! keeping paths inside it. Only production bindings call the functions that touch anything.

use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

/// Starts the reason given when a command is not on the allowlist, so a report can tell a
/// refusal from a command that ran and failed.
pub const NOT_ALLOWED: &str = "not on the allowlist";

/// The commands that may be run. The person releasing owns this list; the project being released
/// only names commands and cannot add to it.
#[derive(Clone, Debug)]
pub struct Allowlist(Vec<String>);

impl Allowlist {
    /// What is allowed unless the command line adds to it.
    pub const STANDARD: [&str; 8] = [
        "cargo test",
        "cargo build --release",
        "make test",
        "make build",
        "npm test",
        "npm run build",
        "sh test.sh",
        "sh build.sh",
    ];

    pub fn standard(more: impl IntoIterator<Item = String>) -> Self {
        Self(
            Self::STANDARD
                .iter()
                .map(|command| (*command).to_owned())
                .chain(more)
                .collect(),
        )
    }

    /// Matches the whole command. A prefix would let `cargo test; <anything>` through.
    pub fn check(&self, command: &str) -> Result<(), String> {
        if self.0.iter().any(|allowed| allowed == command) {
            Ok(())
        } else {
            Err(format!("{NOT_ALLOWED}: {command:?}"))
        }
    }

    pub fn commands(&self) -> &[String] {
        &self.0
    }
}

/// How a command ended.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Ran {
    /// The exit code, or `None` when a signal ended it.
    pub exit: Option<i32>,
    pub output: String,
}

impl Ran {
    /// The exit code and the last lines of output, on one line. A line of a trace is one
    /// decision, so a reason must not contain line breaks.
    pub fn summary(&self) -> String {
        let exit = self.exit.map_or("killed by a signal".to_owned(), |code| {
            format!("exit {code}")
        });
        let lines: Vec<&str> = self
            .output
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect();
        let tail = lines[lines.len().saturating_sub(3)..].join(" / ");
        if tail.is_empty() {
            exit
        } else {
            format!("{exit}: {tail}")
        }
    }
}

/// Runs `command` with `sh -c` in `directory`, with nothing on its input. Only failing to start
/// it is an error.
pub fn run(directory: &Path, command: &str) -> Result<Ran, String> {
    let output = Command::new("sh")
        .args(["-c", command])
        .current_dir(directory)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("could not start the command: {error}"))?;
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    Ok(Ran {
        exit: output.status.code(),
        output: text,
    })
}

/// `path` under `root`, refusing absolute paths and any `..`.
pub fn inside(root: &Path, path: &str) -> Result<PathBuf, String> {
    let relative = Path::new(path);
    let plain = relative
        .components()
        .all(|part| matches!(part, Component::Normal(_)));
    if path.is_empty() || !plain {
        return Err(format!("{path:?} is outside the project"));
    }
    Ok(root.join(relative))
}

/// An empty directory for one test, removed when dropped.
#[cfg(test)]
pub struct Scratch(pub PathBuf);

#[cfg(test)]
impl Scratch {
    pub fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("shipyard-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("create scratch directory");
        Self(path)
    }

    pub fn write(&self, path: &str, content: &str) {
        let target = self.0.join(path);
        std::fs::create_dir_all(target.parent().expect("parent")).expect("create parent");
        std::fs::write(target, content).expect("write scratch file");
    }
}

#[cfg(test)]
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_whole_commands_on_the_list_are_allowed() {
        let list = Allowlist::standard(["just check".to_owned()]);
        assert!(list.check("cargo test").is_ok());
        assert!(list.check("just check").is_ok());
        for command in [
            "cargo test; rm -rf .",
            "cargo test --all",
            " cargo test",
            "",
        ] {
            assert_eq!(
                list.check(command),
                Err(format!("not on the allowlist: {command:?}"))
            );
        }
    }

    #[test]
    fn a_command_runs_in_its_directory_and_reports_how_it_ended() {
        let scratch = Scratch::new("shell");
        scratch.write("marker", "");
        let ran = run(&scratch.0, "ls; echo oops >&2; exit 3").expect("sh starts");
        assert_eq!(ran.exit, Some(3));
        assert_eq!(ran.summary(), "exit 3: marker / oops");
    }

    #[test]
    fn paths_stay_inside_the_project() {
        let root = Path::new("/project");
        assert_eq!(inside(root, "dist/a"), Ok(PathBuf::from("/project/dist/a")));
        for outside in ["../a", "/etc/passwd", "dist/../../a", ""] {
            assert!(inside(root, outside).is_err(), "{outside:?}");
        }
    }
}
