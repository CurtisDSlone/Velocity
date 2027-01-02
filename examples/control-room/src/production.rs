//! The production bindings: a real shell, the real file system and real HTTP, each confined
//! to what a session should touch. HTTP is the `ureq` crate, bound in `web.rs`.

use crate::{Files, Terminal};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use velocity::binding;

pub use crate::web::{UreqWeb, Web};

/// The most tool output handed back to the model, in characters.
const OUTPUT_LIMIT: usize = 6000;

fn clip(text: &str) -> String {
    match text.char_indices().nth(OUTPUT_LIMIT) {
        Some((end, _)) => format!(
            "{}\n[output cut at {OUTPUT_LIMIT} characters]",
            &text[..end]
        ),
        None => text.to_owned(),
    }
}

/// Runs commands with `sh -c` inside the workspace directory.
#[binding(port = "tools.terminal", mode = "production")]
#[derive(Clone, Debug)]
pub struct ProcessTerminal {
    workspace: PathBuf,
}

impl ProcessTerminal {
    pub fn new(workspace: impl Into<PathBuf>) -> Self {
        Self {
            workspace: workspace.into(),
        }
    }
}

#[binding]
impl Terminal for ProcessTerminal {
    /// A command that exits non-zero still ran: its exit code and output are the result.
    /// Only failing to start it is an error.
    fn run(&self, command: &str) -> Result<String, String> {
        let output = Command::new("sh")
            .arg("-c")
            .arg(command)
            .current_dir(&self.workspace)
            .output()
            .map_err(|error| format!("could not start the command: {error}"))?;
        let code = output
            .status
            .code()
            .map_or("killed by a signal".to_owned(), |code| {
                format!("exit {code}")
            });
        let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
        text.push_str(&String::from_utf8_lossy(&output.stderr));
        Ok(format!("{code}\n{}", clip(&text)))
    }
}

/// Reads and writes files under the workspace directory and nowhere else.
#[binding(port = "tools.files", mode = "production")]
#[derive(Clone, Debug)]
pub struct DiskFiles {
    workspace: PathBuf,
}

impl DiskFiles {
    pub fn new(workspace: impl Into<PathBuf>) -> Self {
        Self {
            workspace: workspace.into(),
        }
    }

    /// The path inside the workspace, refusing absolute paths and any `..`.
    fn resolve(&self, path: &str) -> Result<PathBuf, String> {
        let relative = Path::new(path);
        let inside = relative
            .components()
            .all(|part| matches!(part, Component::Normal(_) | Component::CurDir));
        if path.is_empty() || !inside {
            return Err(format!("{path:?} is outside the workspace"));
        }
        Ok(self.workspace.join(relative))
    }
}

#[binding]
impl Files for DiskFiles {
    fn read(&self, path: &str) -> Result<String, String> {
        let text = std::fs::read_to_string(self.resolve(path)?)
            .map_err(|error| format!("{path}: {error}"))?;
        Ok(clip(&text))
    }

    fn write(&self, path: &str, content: &str) -> Result<String, String> {
        let target = self.resolve(path)?;
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|error| format!("{path}: {error}"))?;
        }
        std::fs::write(target, content).map_err(|error| format!("{path}: {error}"))?;
        Ok(format!("wrote {} bytes to {path}", content.len()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("control-room-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("create workspace");
        path
    }

    #[test]
    fn files_stay_inside_the_workspace() {
        // A test of the binding itself, with no monitor in front of it.
        velocity::outside_monitor("tools.files", || {
            let root = workspace("files");
            let files = DiskFiles::new(&root);
            assert_eq!(
                files.write("notes/a.txt", "hello").as_deref(),
                Ok("wrote 5 bytes to notes/a.txt")
            );
            assert_eq!(files.read("./notes/a.txt").as_deref(), Ok("hello"));
            for outside in ["../escape.txt", "/etc/passwd", "notes/../../escape.txt", ""] {
                assert!(files.read(outside).is_err(), "{outside:?} must be refused");
                assert!(
                    files.write(outside, "x").is_err(),
                    "{outside:?} must be refused"
                );
            }
            assert!(!root.parent().expect("parent").join("escape.txt").exists());
            std::fs::remove_dir_all(root).expect("clean up");
        });
    }

    #[test]
    fn a_command_runs_in_the_workspace_and_reports_its_exit_code() {
        // A test of the binding itself, with no monitor in front of it.
        velocity::outside_monitor("tools.terminal", || {
            let root = workspace("terminal");
            let terminal = ProcessTerminal::new(&root);
            std::fs::write(root.join("marker"), "").expect("write marker");
            assert_eq!(terminal.run("ls").as_deref(), Ok("exit 0\nmarker\n"));
            assert_eq!(
                terminal.run("echo oops >&2; exit 3").as_deref(),
                Ok("exit 3\noops\n")
            );
            std::fs::remove_dir_all(root).expect("clean up");
        });
    }

    #[test]
    fn only_https_addresses_are_fetched() {
        // A test of the binding itself, with no monitor in front of it.
        velocity::outside_monitor("tools.web", || {
            assert!(UreqWeb.get("http://example.com").is_err());
            assert!(UreqWeb.get("file:///etc/passwd").is_err());
        });
    }
}
