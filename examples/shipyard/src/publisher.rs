//! `Publisher`: publishes the signed artifact. Needs the release manager's approval, and runs at
//! most once per run.

use crate::builder::digest;
use crate::release_reader::{check_name, check_version};
use crate::shell::inside;
use crate::signer::Signature;
use crate::tape::Tape;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use velocity::{binding, component};

const PORT: &str = "registry.publish";
pub const TRANSITION: &str = "release.publish.v1";

/// Everything a registry is given.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Package {
    pub name: String,
    pub version: String,
    pub changelog: String,
    /// The artifact's path in the project.
    pub artifact: String,
    pub digest: String,
    pub signature: Signature,
}

/// Publishes a package and returns where it went, relative to the registry.
pub trait Registry {
    fn publish(&self, package: &Package) -> Result<String, String>;
}

#[binding(port = PORT, mode = "replay")]
#[derive(Debug)]
pub struct ReplayRegistry {
    pub tape: Tape<Package, String>,
}

#[binding]
impl Registry for ReplayRegistry {
    fn publish(&self, package: &Package) -> Result<String, String> {
        self.tape.play(package)
    }
}

/// A registry that is a directory. A version is `<name>/<version>/`, holding the artifact and
/// `release.json`. A version that is there is never written again.
#[binding(port = PORT, mode = "production")]
#[derive(Debug)]
pub struct DirectoryRegistry {
    pub project: PathBuf,
    pub registry: PathBuf,
}

#[binding]
impl Registry for DirectoryRegistry {
    fn publish(&self, package: &Package) -> Result<String, String> {
        check_name(&package.name)?;
        check_version(&package.version)?;
        if !self.registry.is_dir() {
            return Err("the registry directory does not exist".into());
        }
        let artifact = inside(&self.project, &package.artifact)?;
        let content =
            std::fs::read(&artifact).map_err(|error| format!("{}: {error}", package.artifact))?;
        // Approval can take a while. What is published must be what was built and signed.
        if digest(&content) != package.digest {
            return Err(format!("{} changed after it was signed", package.artifact));
        }
        let place = format!("{}/{}", package.name, package.version);
        let target = self.registry.join(&place);
        if target.exists() {
            return Err(format!("{place} is already in the registry"));
        }
        // Written beside the target and renamed, so a version is never seen half written.
        let staging = self
            .registry
            .join(&package.name)
            .join(format!(".staging-{}", package.version));
        let file = artifact
            .file_name()
            .ok_or("the artifact has no file name")?;
        let record = serde_json::to_string_pretty(package).map_err(|error| error.to_string())?;
        fill(&staging, file.as_ref(), &content, &record)
            .and_then(|()| std::fs::rename(&staging, &target))
            .map_err(|error| {
                let _ = std::fs::remove_dir_all(&staging);
                format!("could not write {place}: {error}")
            })?;
        Ok(place)
    }
}

fn fill(directory: &Path, file: &Path, content: &[u8], record: &str) -> std::io::Result<()> {
    if directory.exists() {
        std::fs::remove_dir_all(directory)?;
    }
    std::fs::create_dir_all(directory)?;
    std::fs::write(directory.join("release.json"), record)?;
    std::fs::write(directory.join(file), content)
}

#[component(id = "Publisher")]
pub struct Publisher<P> {
    #[port(PORT)]
    pub port: P,
}

#[component]
impl<P: Registry> Publisher<P> {
    #[transition(
        id = TRANSITION,
        port = PORT,
        policy = "release.publish",
        capability = "registry.publish"
    )]
    pub fn release_publish(&self, package: Package) -> Result<String, String> {
        self.port.publish(&package)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::composition::replay_monitor;
    use crate::pipeline::APPROVAL;
    use crate::shell::Scratch;
    use crate::tape::Call;
    use velocity::{Denial, Session, TransitionError};

    fn package() -> Package {
        Package {
            name: "widget".into(),
            version: "1.2.0".into(),
            changelog: "- Adds a lid.".into(),
            artifact: "dist/widget.txt".into(),
            digest: digest(b"widget"),
            signature: Signature {
                public_key: "key".into(),
                signature: "signature".into(),
            },
        }
    }

    fn publisher() -> Publisher<ReplayRegistry> {
        let published = Call {
            input: package(),
            result: Ok("widget/1.2.0".to_owned()),
        };
        Publisher {
            port: ReplayRegistry {
                tape: Tape::new(vec![published; 2]),
            },
        }
    }

    fn denied(result: Result<impl Sized, TransitionError>) -> Option<Denial> {
        match result {
            Err(TransitionError::Denied { reason, .. }) => Some(reason),
            _ => None,
        }
    }

    #[test]
    fn publishing_needs_the_release_manager() {
        let mut monitor = replay_monitor();
        let mut session = Session::new("publish-approval", "test");
        let publisher = publisher();
        let plain = session.invocation(&monitor, "publish");
        let refused = publisher.release_publish(&mut monitor, &plain, package());
        assert_eq!(denied(refused), Some(Denial::Approval));
        let wrong = session
            .invocation(&monitor, "publish")
            .approved_by("intern");
        let refused = publisher.release_publish(&mut monitor, &wrong, package());
        assert_eq!(denied(refused), Some(Denial::Approval));
        assert_eq!(publisher.port.tape.played(), 0);
    }

    #[test]
    fn an_approved_publish_runs_once_per_run() {
        let mut monitor = replay_monitor();
        let mut session = Session::new("publish-budget", "test");
        let publisher = publisher();
        let first = session
            .invocation(&monitor, "publish")
            .approved_by(APPROVAL);
        let receipt = publisher
            .release_publish(&mut monitor, &first, package())
            .expect("approved and within budget");
        assert_eq!(receipt.output, "widget/1.2.0");
        let second = session
            .invocation(&monitor, "publish")
            .approved_by(APPROVAL);
        let refused = publisher.release_publish(&mut monitor, &second, package());
        assert_eq!(denied(refused), Some(Denial::Budget));
        assert_eq!(publisher.port.tape.played(), 1);
    }

    #[test]
    fn a_directory_registry_never_replaces_a_version_or_takes_a_changed_artifact() {
        // A test of the binding itself, with no monitor in front of it.
        velocity::outside_monitor("registry.publish", || {
            let scratch = Scratch::new("registry");
            scratch.write("project/dist/widget.txt", "widget");
            scratch.write("registry/.keep", "");
            let registry = DirectoryRegistry {
                project: scratch.0.join("project"),
                registry: scratch.0.join("registry"),
            };
            assert_eq!(registry.publish(&package()).as_deref(), Ok("widget/1.2.0"));
            let place = scratch.0.join("registry/widget");
            let artifact = std::fs::read_to_string(place.join("1.2.0/widget.txt"));
            assert_eq!(artifact.expect("published"), "widget");
            let record = std::fs::read(place.join("1.2.0/release.json")).expect("published");
            let record: Package = serde_json::from_slice(&record).expect("a package");
            assert_eq!(record, package());
            assert_eq!(std::fs::read_dir(&place).expect("listed").count(), 1);

            assert_eq!(
                registry.publish(&package()).unwrap_err(),
                "widget/1.2.0 is already in the registry"
            );
            scratch.write("project/dist/widget.txt", "tampered");
            let next = Package {
                version: "1.3.0".into(),
                ..package()
            };
            assert_eq!(
                registry.publish(&next).unwrap_err(),
                "dist/widget.txt changed after it was signed"
            );
            assert!(!place.join("1.3.0").exists());
        });
    }
}
