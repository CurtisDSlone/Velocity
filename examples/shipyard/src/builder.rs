//! `Builder`: runs the project's build command and digests the artifact it produces.

use crate::shell::{self, Allowlist, inside};
use crate::tape::Tape;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use velocity::{binding, component};

const PORT: &str = "build.shell";
pub const TRANSITION: &str = "release.build.v1";

/// What a build was asked for.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct BuildOrder {
    pub command: String,
    pub artifact: String,
}

/// What a build produced.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Built {
    /// `sha256:` and the artifact's SHA-256 in hexadecimal.
    pub digest: String,
    pub bytes: u64,
}

/// Builds the project being released and digests the result.
pub trait BuildShell {
    fn build(&self, order: &BuildOrder) -> Result<Built, String>;
}

#[binding(port = PORT, mode = "replay")]
#[derive(Debug)]
pub struct ReplayBuild {
    pub tape: Tape<BuildOrder, Built>,
}

#[binding]
impl BuildShell for ReplayBuild {
    fn build(&self, order: &BuildOrder) -> Result<Built, String> {
        self.tape.play(order)
    }
}

#[binding(port = PORT, mode = "production")]
#[derive(Debug)]
pub struct ProjectBuild {
    pub project: PathBuf,
}

#[binding]
impl BuildShell for ProjectBuild {
    fn build(&self, order: &BuildOrder) -> Result<Built, String> {
        let artifact = inside(&self.project, &order.artifact)?;
        let ran = shell::run(&self.project, &order.command)?;
        if ran.exit != Some(0) {
            return Err(format!("the build failed, {}", ran.summary()));
        }
        let content = std::fs::read(artifact)
            .map_err(|error| format!("the build left no {}: {error}", order.artifact))?;
        Ok(Built {
            digest: digest(&content),
            bytes: content.len() as u64,
        })
    }
}

pub fn digest(content: &[u8]) -> String {
    format!("sha256:{}", hex(&Sha256::digest(content)))
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[component(id = "Builder")]
pub struct Builder<P> {
    #[port(PORT)]
    pub port: P,
    pub allowlist: Allowlist,
}

#[component]
impl<P: BuildShell> Builder<P> {
    /// The build command comes from the project too, so it answers to the same allowlist.
    #[transition(
        id = TRANSITION,
        port = PORT,
        policy = "release.build",
        capability = "shell.build"
    )]
    pub fn release_build(&self, order: BuildOrder) -> Result<Built, String> {
        self.allowlist.check(&order.command)?;
        self.port.build(&order)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::composition::replay_monitor;
    use crate::shell::Scratch;
    use crate::tape::Call;
    use velocity::{Denial, Session, TransitionError};

    fn order(command: &str) -> BuildOrder {
        BuildOrder {
            command: command.into(),
            artifact: "dist/widget.txt".into(),
        }
    }

    fn builder(command: &str) -> Builder<ReplayBuild> {
        let built = Call {
            input: order(command),
            result: Ok(Built {
                digest: digest(b"widget"),
                bytes: 6,
            }),
        };
        Builder {
            port: ReplayBuild {
                tape: Tape::new(vec![built; 2]),
            },
            allowlist: Allowlist::standard([]),
        }
    }

    #[test]
    fn the_build_runs_once_per_run() {
        let mut monitor = replay_monitor();
        let mut session = Session::new("build-budget", "test");
        let builder = builder("sh build.sh");
        let invocation = session.invocation(&monitor, "build");
        let receipt = builder
            .release_build(&mut monitor, &invocation, order("sh build.sh"))
            .expect("an allowed command");
        assert_eq!(receipt.output.bytes, 6);
        let invocation = session.invocation(&monitor, "build");
        assert!(matches!(
            builder.release_build(&mut monitor, &invocation, order("sh build.sh")),
            Err(TransitionError::Denied {
                reason: Denial::Budget,
                ..
            })
        ));
    }

    #[test]
    fn a_build_command_off_the_allowlist_never_reaches_the_shell() {
        let mut monitor = replay_monitor();
        let mut session = Session::new("build-allowlist", "test");
        let builder = builder("sh steal.sh");
        let invocation = session.invocation(&monitor, "build");
        assert!(matches!(
            builder.release_build(&mut monitor, &invocation, order("sh steal.sh")),
            Err(TransitionError::Rejected { .. })
        ));
        assert_eq!(builder.port.tape.played(), 0);
    }

    #[test]
    fn the_production_binding_digests_what_the_build_left() {
        // A test of the binding itself, with no monitor in front of it.
        velocity::outside_monitor("build.shell", || {
            let scratch = Scratch::new("build");
            let build = ProjectBuild {
                project: scratch.0.clone(),
            };
            let made = build.build(&order("mkdir dist && printf abc > dist/widget.txt"));
            assert_eq!(
                made,
                Ok(Built {
                    digest:
                        "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
                            .into(),
                    bytes: 3
                })
            );
            assert_eq!(
                build.build(&order("echo no compiler >&2; exit 2")),
                Err("the build failed, exit 2: no compiler".into())
            );
            std::fs::remove_dir_all(scratch.0.join("dist")).expect("clear the artifact");
            let nothing = build.build(&order("true")).expect_err("no artifact");
            assert!(nothing.starts_with("the build left no dist/widget.txt"));
        });
    }
}
