//! A real release: the production bindings composed for one project and one registry.

use crate::builder::{Builder, ProjectBuild};
use crate::composition::{self, Index, policies};
use crate::desk_files;
use crate::pipeline::{Pipeline, Run, StageReport, Stages};
use crate::preflight::{DirectoryIndex, LOCAL_INDEX, Preflight};
use crate::publisher::{DirectoryRegistry, Publisher};
use crate::release_reader::{DiskFiles, ReleaseReader};
use crate::shell::Allowlist;
use crate::signer::{KeyFileSigner, Signer};
use crate::test_runner::{ProjectShell, TestRunner};
use crate::web::{UreqWeb, Web};
use std::path::PathBuf;
use velocity::{LocalTransitionMonitor, Session, StoreTransitionMonitor, TransitionMonitor};
use velocity_store::Store;

/// What the command line asked to release, and how.
#[derive(Clone, Debug, Default)]
pub struct Order {
    pub project: PathBuf,
    pub registry: PathBuf,
    pub key: PathBuf,
    pub approval: Option<String>,
    pub allow: Vec<String>,
    /// An index to ask over HTTPS. Without one, the registry directory is asked.
    pub index: Option<String>,
    pub evidence: Option<PathBuf>,
}

impl Order {
    pub fn parse(arguments: &[String]) -> Result<Self, String> {
        let mut order = Self::default();
        for argument in arguments {
            let (flag, value) = argument
                .split_once('=')
                .filter(|(_, value)| !value.is_empty())
                .ok_or_else(|| format!("{argument}: expected --option=value"))?;
            let value = value.to_owned();
            match flag {
                "--project" => order.project = value.into(),
                "--registry" => order.registry = value.into(),
                "--key" => order.key = value.into(),
                "--approval" => order.approval = Some(value),
                "--allow" => order.allow.push(value),
                "--index" => order.index = Some(value),
                "--evidence" => order.evidence = Some(value.into()),
                _ => return Err(format!("unknown option {flag}")),
            }
        }
        for (flag, path) in [
            ("--project", &order.project),
            ("--registry", &order.registry),
            ("--key", &order.key),
        ] {
            if path.as_os_str().is_empty() {
                return Err(format!("release needs {flag}=<path>"));
            }
        }
        Ok(order)
    }

    fn composition(&self) -> velocity::CompositionDescriptor {
        composition::production(match self.index {
            Some(_) => Index::Https,
            None => Index::Directory,
        })
    }

    /// Releases the project. An error means the run could not start; a stage that stopped it is
    /// in the report.
    pub fn run(&self) -> Result<Vec<StageReport>, String> {
        let composition = self.composition();
        let Some(directory) = &self.evidence else {
            let mut monitor = LocalTransitionMonitor::new(&composition, policies())?;
            return Ok(self.drive(&mut monitor));
        };
        // A stored ledger keeps its budgets, so a second run on it would find them spent.
        // The directory is looked at through a port, under a monitor held in memory: the
        // run's own monitor opens on it only once it is known to be free.
        let files = desk_files::Desk {
            files: desk_files::DiskDesk,
        };
        let mut early = LocalTransitionMonitor::new(&composition::desk(), policies())?;
        let call = Session::new("evidence", "shipyard").invocation(&early, "vacant");
        let vacant = files
            .vacant(&mut early, &call, directory.display().to_string())
            .map_err(desk_files::reason)?
            .output;
        if !vacant {
            return Err(format!(
                "{} already holds something; give each run its own evidence directory",
                directory.display()
            ));
        }
        let store = Store::open(directory).map_err(|error| error.to_string())?;
        composition.select(&store, None)?;
        let mut monitor = StoreTransitionMonitor::open(directory, policies())?;
        let report = self.drive(&mut monitor);
        monitor.verify_store()?;
        Ok(report)
    }

    fn drive(&self, monitor: &mut impl TransitionMonitor) -> Vec<StageReport> {
        match &self.index {
            Some(index) => self.release(UreqWeb, index, monitor),
            None => {
                let index = DirectoryIndex {
                    registry: self.registry.clone(),
                };
                self.release(index, LOCAL_INDEX, monitor)
            }
        }
    }

    fn release(
        &self,
        web: impl Web,
        index: &str,
        monitor: &mut impl TransitionMonitor,
    ) -> Vec<StageReport> {
        let project = || self.project.clone();
        let allowlist = Allowlist::standard(self.allow.iter().cloned());
        let stages = Stages {
            reader: ReleaseReader {
                port: DiskFiles { project: project() },
            },
            preflight: Preflight { port: web },
            tests: TestRunner {
                port: ProjectShell { project: project() },
                allowlist: allowlist.clone(),
            },
            builder: Builder {
                port: ProjectBuild { project: project() },
                allowlist,
            },
            signer: Signer {
                port: KeyFileSigner {
                    key: self.key.clone(),
                },
            },
            publisher: Publisher {
                port: DirectoryRegistry {
                    project: project(),
                    registry: self.registry.clone(),
                },
            },
        };
        let session = Session::new("release", concat!("shipyard@", env!("CARGO_PKG_VERSION")));
        let mut pipeline = Pipeline::new(stages, session, index.to_owned());
        pipeline.prepare(monitor);
        pipeline.publish(monitor, self.approval.as_deref());
        pipeline.report()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipeline::{APPROVAL, Status, succeeded};
    use crate::shell::Scratch;

    /// A small project, an empty registry and a key, all on disk.
    fn yard(name: &str) -> (Scratch, Order) {
        let scratch = Scratch::new(name);
        scratch.write(
            "project/shipyard.toml",
            "name = \"widget\"\nversion = \"1.2.0\"\ntest = \"sh test.sh\"\nbuild = \"sh build.sh\"\nartifact = \"dist/widget.txt\"\n",
        );
        scratch.write("project/CHANGELOG.md", "## 1.2.0\n\n- Adds a lid.\n");
        scratch.write("project/test.sh", "echo 4 of 4 passed\n");
        scratch.write(
            "project/build.sh",
            "mkdir -p dist && echo widget 1.2.0 > dist/widget.txt\n",
        );
        scratch.write("key", &"07".repeat(32));
        scratch.write("registry/.keep", "");
        let order = Order {
            project: scratch.0.join("project"),
            registry: scratch.0.join("registry"),
            key: scratch.0.join("key"),
            approval: Some(APPROVAL.to_owned()),
            ..Order::default()
        };
        (scratch, order)
    }

    fn monitor(order: &Order) -> LocalTransitionMonitor {
        LocalTransitionMonitor::new(&order.composition(), policies())
            .expect("the production composition is valid")
    }

    #[test]
    fn a_real_release_reaches_the_registry_and_only_once() {
        let (scratch, order) = yard("release");
        let report = order.drive(&mut monitor(&order));
        assert!(succeeded(&report), "{report:?}");
        let published = scratch.0.join("registry/widget/1.2.0/widget.txt");
        assert_eq!(
            std::fs::read_to_string(published).expect("published"),
            "widget 1.2.0\n"
        );
        // A second run has fresh budgets, and is stopped by what the first one published.
        let again = order.drive(&mut monitor(&order));
        assert_eq!(again[1].status, Status::Failed);
        assert_eq!(again[1].detail, "widget 1.2.0 is already published");
        assert_eq!(again[2].status, Status::NotReached);
    }

    #[test]
    fn a_real_release_without_approval_leaves_the_registry_alone() {
        let (scratch, mut order) = yard("unapproved");
        order.approval = None;
        let report = order.drive(&mut monitor(&order));
        assert_eq!(report[5].status, Status::Refused);
        assert!(!scratch.0.join("registry/widget").exists());
    }

    #[test]
    fn an_https_index_composes_with_the_ureq_binding() {
        let (_scratch, mut order) = yard("https");
        order.index = Some("https://index.example.test".into());
        monitor(&order);
    }

    #[test]
    fn evidence_is_kept_for_one_run_only() {
        let (scratch, mut order) = yard("evidence");
        order.evidence = Some(scratch.0.join("ledger"));
        assert!(succeeded(&order.run().expect("a new ledger")));
        let error = order.run().expect_err("the ledger is used");
        assert!(error.contains("give each run its own evidence directory"));
    }

    #[test]
    fn options_are_checked() {
        let parse = |arguments: &[&str]| {
            Order::parse(
                &arguments
                    .iter()
                    .map(|a| (*a).to_owned())
                    .collect::<Vec<_>>(),
            )
        };
        let needed = ["--project=p", "--registry=r", "--key=k"];
        assert!(parse(&needed).is_ok());
        assert!(parse(&needed[..2]).is_err());
        assert!(parse(&["--project=p", "--registry=r", "--key=k", "--approve=x"]).is_err());
        assert!(parse(&["--project"]).is_err());
    }
}
