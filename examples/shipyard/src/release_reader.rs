//! `ReleaseReader`: reads what is being released from the project's own files.

use crate::shell::inside;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use velocity::{binding, component};

const PORT: &str = "project.files";
pub const TRANSITION: &str = "release.read.v1";

const MANIFEST: &str = "shipyard.toml";
const CHANGELOG: &str = "CHANGELOG.md";

/// Reads a text file of the project being released.
pub trait ProjectFiles {
    fn read(&self, path: &str) -> Result<String, String>;
}

/// `shipyard.toml` in the project being released.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    name: String,
    version: String,
    test: String,
    build: String,
    artifact: String,
}

/// What is being released and how to test and build it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Release {
    pub name: String,
    pub version: String,
    /// The changelog entry for this version.
    pub changelog: String,
    pub test: String,
    pub build: String,
    /// The file the build produces, relative to the project.
    pub artifact: String,
}

impl Release {
    fn parse(manifest: &str, changelog: &str) -> Result<Self, String> {
        let manifest: Manifest = toml::from_str(manifest)
            .map_err(|error| format!("{MANIFEST}: {}", error.message().replace('\n', " ")))?;
        check_name(&manifest.name)?;
        check_version(&manifest.version)?;
        let entry = changelog_entry(changelog, &manifest.version)
            .ok_or_else(|| format!("{CHANGELOG} has no entry for {}", manifest.version))?;
        Ok(Self {
            name: manifest.name,
            version: manifest.version,
            changelog: entry,
            test: manifest.test,
            build: manifest.build,
            artifact: manifest.artifact,
        })
    }
}

/// Names and versions become registry paths and URLs, so they are kept to a plain alphabet.
pub fn check_name(name: &str) -> Result<(), String> {
    let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_';
    if name.starts_with(|c: char| c.is_ascii_lowercase()) && name.chars().all(plain) {
        Ok(())
    } else {
        Err(format!(
            "name {name:?} must be lower-case letters, digits, '-' or '_', starting with a letter"
        ))
    }
}

pub fn check_version(version: &str) -> Result<(), String> {
    let plain = |c: char| c.is_ascii_alphanumeric() || ".-+".contains(c);
    let numbers = version.split(['-', '+']).next().unwrap_or_default();
    let three = numbers.split('.').count() == 3
        && numbers
            .split('.')
            .all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit()));
    if three && version.chars().all(plain) {
        Ok(())
    } else {
        Err(format!("version {version:?} must look like 1.2.3"))
    }
}

/// The text under the `## 1.2.0` or `## [1.2.0] - <date>` heading, if there is any.
fn changelog_entry(changelog: &str, version: &str) -> Option<String> {
    let names_version = |line: &str| {
        line.strip_prefix("## ")
            .and_then(|heading| heading.split_whitespace().next())
            .is_some_and(|word| word.trim_matches(['[', ']']) == version)
    };
    let entry: Vec<&str> = changelog
        .lines()
        .skip_while(|line| !names_version(line))
        .skip(1)
        .take_while(|line| !line.starts_with("## "))
        .collect();
    let entry = entry.join("\n").trim().to_owned();
    (!entry.is_empty()).then_some(entry)
}

/// Files given as data, for replays.
#[binding(port = PORT, mode = "replay")]
#[derive(Debug)]
pub struct ReplayFiles {
    pub files: BTreeMap<String, String>,
}

#[binding]
impl ProjectFiles for ReplayFiles {
    fn read(&self, path: &str) -> Result<String, String> {
        self.files
            .get(path)
            .cloned()
            .ok_or_else(|| format!("{path}: not in the scenario"))
    }
}

/// The files of a project on disk.
#[binding(port = PORT, mode = "production")]
#[derive(Debug)]
pub struct DiskFiles {
    pub project: PathBuf,
}

#[binding]
impl ProjectFiles for DiskFiles {
    fn read(&self, path: &str) -> Result<String, String> {
        std::fs::read_to_string(inside(&self.project, path)?)
            .map_err(|error| format!("{path}: {error}"))
    }
}

#[component(id = "ReleaseReader")]
pub struct ReleaseReader<P> {
    #[port(PORT)]
    pub port: P,
}

#[component]
impl<P: ProjectFiles> ReleaseReader<P> {
    #[transition(
        id = TRANSITION,
        port = PORT,
        policy = "release.read",
        capability = "project.read"
    )]
    pub fn release_read(&self) -> Result<Release, String> {
        let manifest = self.port.read(MANIFEST)?;
        let changelog = self.port.read(CHANGELOG)?;
        Release::parse(&manifest, &changelog)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::composition::replay_monitor;
    use crate::shell::Scratch;
    use velocity::{Denial, Session, TransitionError};

    const MANIFEST_TEXT: &str = "name = \"widget\"\nversion = \"1.2.0\"\ntest = \"sh test.sh\"\nbuild = \"sh build.sh\"\nartifact = \"dist/widget.txt\"\n";
    const CHANGELOG_TEXT: &str =
        "# Changes\n\n## [1.2.0] - 2026-01-02\n\n- Adds a lid.\n\n## 1.1.0\n\n- Older.\n";

    fn reader(manifest: &str, changelog: &str) -> ReleaseReader<ReplayFiles> {
        ReleaseReader {
            port: ReplayFiles {
                files: [
                    (MANIFEST.to_owned(), manifest.to_owned()),
                    (CHANGELOG.to_owned(), changelog.to_owned()),
                ]
                .into(),
            },
        }
    }

    #[test]
    fn a_release_is_read_once_per_run() {
        let mut monitor = replay_monitor();
        let mut session = Session::new("read-budget", "test");
        let reader = reader(MANIFEST_TEXT, CHANGELOG_TEXT);
        let invocation = session.invocation(&monitor, "read");
        let release = reader
            .release_read(&mut monitor, &invocation)
            .expect("the first read is allowed")
            .output;
        assert_eq!(
            (release.name.as_str(), release.version.as_str()),
            ("widget", "1.2.0")
        );
        assert_eq!(release.changelog, "- Adds a lid.");
        let invocation = session.invocation(&monitor, "read");
        assert!(matches!(
            reader.release_read(&mut monitor, &invocation),
            Err(TransitionError::Denied {
                reason: Denial::Budget,
                ..
            })
        ));
    }

    #[test]
    fn a_version_without_a_changelog_entry_is_rejected() {
        let mut monitor = replay_monitor();
        let mut session = Session::new("read-changelog", "test");
        let invocation = session.invocation(&monitor, "read");
        let error = reader(MANIFEST_TEXT, "## 1.1.0\n\n- Older.\n")
            .release_read(&mut monitor, &invocation)
            .expect_err("no entry for 1.2.0");
        assert_eq!(
            error.to_string(),
            "transition rejected: CHANGELOG.md has no entry for 1.2.0"
        );
    }

    #[test]
    fn names_and_versions_that_could_leave_the_registry_are_refused() {
        for (from, to) in [
            ("widget\"\nv", "../widget\"\nv"),
            ("1.2.0", "1.2"),
            ("1.2.0", "../1.2.0"),
            ("1.2.0", "1.2.0/.."),
        ] {
            let manifest = MANIFEST_TEXT.replacen(from, to, 1);
            assert!(Release::parse(&manifest, CHANGELOG_TEXT).is_err(), "{to}");
        }
    }

    #[test]
    fn the_production_binding_reads_only_inside_the_project() {
        // A test of the binding itself, with no monitor in front of it.
        velocity::outside_monitor("project.files", || {
            let scratch = Scratch::new("files");
            scratch.write("project/shipyard.toml", "hello");
            scratch.write("secret", "no");
            let files = DiskFiles {
                project: scratch.0.join("project"),
            };
            assert_eq!(files.read("shipyard.toml").as_deref(), Ok("hello"));
            assert!(files.read("../secret").is_err());
            assert!(files.read("absent").is_err());
        });
    }
}
