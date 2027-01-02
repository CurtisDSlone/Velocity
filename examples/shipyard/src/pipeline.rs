//! The release pipeline: six governed stages in order. It stops at the first one that is refused
//! or fails, and nothing after that stage runs.

use crate::builder::{self, BuildOrder, BuildShell, Builder};
use crate::preflight::{self, Preflight};
use crate::publisher::{self, Package, Publisher, Registry};
use crate::release_reader::{self, ProjectFiles, ReleaseReader};
use crate::shell::NOT_ALLOWED;
use crate::signer::{self, DigestSigner, Signer};
use crate::test_runner::{self, TestRunner, TestShell};
use crate::web::Web;
use velocity::{Denial, Session, TransitionError, TransitionMonitor, TransitionReceipt};

/// The approval `velocity/policies/release.publish.yaml` asks for.
pub const APPROVAL: &str = "release-manager";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stage {
    Read,
    Preflight,
    Test,
    Build,
    Sign,
    Publish,
}

impl Stage {
    /// In the order they run.
    pub const ALL: [Self; 6] = [
        Self::Read,
        Self::Preflight,
        Self::Test,
        Self::Build,
        Self::Sign,
        Self::Publish,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Preflight => "preflight",
            Self::Test => "test",
            Self::Build => "build",
            Self::Sign => "sign",
            Self::Publish => "publish",
        }
    }

    pub fn transition(self) -> &'static str {
        match self {
            Self::Read => release_reader::TRANSITION,
            Self::Preflight => preflight::TRANSITION,
            Self::Test => test_runner::TRANSITION,
            Self::Build => builder::TRANSITION,
            Self::Sign => signer::TRANSITION,
            Self::Publish => publisher::TRANSITION,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Status {
    Ran,
    /// Policy or the allowlist stopped it before it touched anything.
    Refused,
    /// It ran and failed, or the monitor could not record it.
    Failed,
    NotReached,
}

impl Status {
    pub fn word(self) -> &'static str {
        match self {
            Self::Ran => "ran",
            Self::Refused => "refused",
            Self::Failed => "failed",
            Self::NotReached => "not reached",
        }
    }
}

/// What became of one stage.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StageReport {
    pub stage: Stage,
    pub status: Status,
    /// What it produced, or why it stopped.
    pub detail: String,
}

/// The six components a pipeline drives.
pub struct Stages<F, W, T, B, S, R> {
    pub reader: ReleaseReader<F>,
    pub preflight: Preflight<W>,
    pub tests: TestRunner<T>,
    pub builder: Builder<B>,
    pub signer: Signer<S>,
    pub publisher: Publisher<R>,
}

/// One run. Publishing is a separate call, so that a person can look at what was built and
/// signed before deciding.
pub struct Pipeline<F, W, T, B, S, R> {
    stages: Stages<F, W, T, B, S, R>,
    session: Session,
    /// The base address of the registry's index.
    index: String,
    records: Vec<StageReport>,
    /// Built and signed. Present only while publishing may still be asked for.
    package: Option<Package>,
}

/// What a front end needs of a run, whatever its stages are bound to.
pub trait Run {
    /// Runs every stage before publishing, stopping at the first that does not succeed.
    fn prepare<M: TransitionMonitor>(&mut self, monitor: &mut M);

    /// Asks to publish what was prepared, presenting `approval`. Does nothing when an earlier
    /// stage stopped the run.
    fn publish<M: TransitionMonitor>(&mut self, monitor: &mut M, approval: Option<&str>);

    /// The package waiting for a decision, if there is one.
    fn waiting(&self) -> Option<&Package>;

    /// Every stage in order, including those never reached.
    fn report(&self) -> Vec<StageReport>;
}

impl<F, W, T, B, S, R> Pipeline<F, W, T, B, S, R> {
    pub fn new(stages: Stages<F, W, T, B, S, R>, session: Session, index: String) -> Self {
        Self {
            stages,
            session,
            index,
            records: Vec::new(),
            package: None,
        }
    }

    #[cfg(test)]
    pub fn stages(&self) -> &Stages<F, W, T, B, S, R> {
        &self.stages
    }

    /// Records how a stage ended. `None` means the run stops here.
    fn settle<O>(
        &mut self,
        stage: Stage,
        result: Result<TransitionReceipt<O>, TransitionError>,
        describe: impl FnOnce(&O) -> String,
    ) -> Option<O> {
        let (status, detail, output) = match result {
            Ok(receipt) => (Status::Ran, describe(&receipt.output), Some(receipt.output)),
            Err(TransitionError::Denied { reason, .. }) => {
                let why = match reason {
                    Denial::Approval => "policy requires an approval that was not given".into(),
                    Denial::Budget => "policy allows no more of these in one run".into(),
                    other => format!("policy does not allow it ({other:?})"),
                };
                (Status::Refused, why, None)
            }
            Err(TransitionError::Rejected { reason, .. }) if reason.starts_with(NOT_ALLOWED) => {
                (Status::Refused, reason, None)
            }
            Err(TransitionError::Rejected { reason, .. }) => (Status::Failed, reason, None),
            Err(other) => (Status::Failed, other.to_string(), None),
        };
        self.records.push(StageReport {
            stage,
            status,
            detail,
        });
        output
    }
}

impl<F, W, T, B, S, R> Pipeline<F, W, T, B, S, R>
where
    F: ProjectFiles,
    W: Web,
    T: TestShell,
    B: BuildShell,
    S: DigestSigner,
    R: Registry,
{
    /// Each `?` is where a stopped stage ends the run.
    fn up_to_signature<M: TransitionMonitor>(&mut self, monitor: &mut M) -> Option<Package> {
        let call = self.session.invocation(monitor, Stage::Read.name());
        let result = self.stages.reader.release_read(monitor, &call);
        let release = self.settle(Stage::Read, result, |release| {
            format!("{} {}", release.name, release.version)
        })?;

        let call = self.session.invocation(monitor, Stage::Preflight.name());
        let result = self.stages.preflight.release_preflight(
            monitor,
            &call,
            self.index.clone(),
            release.name.clone(),
            release.version.clone(),
        );
        self.settle(Stage::Preflight, result, String::clone)?;

        let call = self.session.invocation(monitor, Stage::Test.name());
        let result = self
            .stages
            .tests
            .release_test(monitor, &call, release.test.clone());
        self.settle(Stage::Test, result, String::clone)?;

        let call = self.session.invocation(monitor, Stage::Build.name());
        let order = BuildOrder {
            command: release.build.clone(),
            artifact: release.artifact.clone(),
        };
        let result = self.stages.builder.release_build(monitor, &call, order);
        let built = self.settle(Stage::Build, result, |built| {
            format!("{} ({} bytes)", built.digest, built.bytes)
        })?;

        let call = self.session.invocation(monitor, Stage::Sign.name());
        let result = self
            .stages
            .signer
            .release_sign(monitor, &call, built.digest.clone());
        let signature = self.settle(Stage::Sign, result, |signature| {
            format!("signed with key {}", signature.public_key)
        })?;

        Some(Package {
            name: release.name,
            version: release.version,
            changelog: release.changelog,
            artifact: release.artifact,
            digest: built.digest,
            signature,
        })
    }
}

impl<F, W, T, B, S, R> Run for Pipeline<F, W, T, B, S, R>
where
    F: ProjectFiles,
    W: Web,
    T: TestShell,
    B: BuildShell,
    S: DigestSigner,
    R: Registry,
{
    fn prepare<M: TransitionMonitor>(&mut self, monitor: &mut M) {
        if self.records.is_empty() {
            self.package = self.up_to_signature(monitor);
        }
    }

    fn publish<M: TransitionMonitor>(&mut self, monitor: &mut M, approval: Option<&str>) {
        // Taken, and put back only on success: a refused or failed publish ends the run, while
        // asking again after a success is left for the policy's budget to refuse.
        let Some(package) = self.package.take() else {
            return;
        };
        let mut call = self.session.invocation(monitor, Stage::Publish.name());
        call.approval = approval.map(str::to_owned);
        let result = self
            .stages
            .publisher
            .release_publish(monitor, &call, package.clone());
        let published = self.settle(Stage::Publish, result, |place| {
            format!("published as {place}")
        });
        self.package = published.map(|_| package);
    }

    fn waiting(&self) -> Option<&Package> {
        let asked = self.records.iter().any(|r| r.stage == Stage::Publish);
        self.package.as_ref().filter(|_| !asked)
    }

    fn report(&self) -> Vec<StageReport> {
        let missing = Stage::ALL
            .into_iter()
            .filter(|stage| self.records.iter().all(|record| record.stage != *stage))
            .map(|stage| StageReport {
                stage,
                status: Status::NotReached,
                detail: String::new(),
            });
        self.records.iter().cloned().chain(missing).collect()
    }
}

/// Whether every stage ran and none was refused or failed.
pub fn succeeded(report: &[StageReport]) -> bool {
    report.iter().all(|stage| stage.status == Status::Ran)
}

/// The report as text, one line per stage.
pub fn outline(report: &[StageReport]) -> String {
    report
        .iter()
        .map(|stage| {
            let line = format!(
                "{:<10} {:<12} {}",
                stage.stage.name(),
                stage.status.word(),
                stage.detail
            );
            format!("{}\n", line.trim_end())
        })
        .collect()
}
