//! Scenarios: whole runs as data, answered by the replay bindings. Each is a JSON file saying
//! what every port would answer, what approval is presented, and how often publishing is asked.

use crate::builder::{BuildOrder, Builder, Built, ReplayBuild};
use crate::pipeline::{Pipeline, Run, Stages};
use crate::preflight::Preflight;
use crate::publisher::{Package, Publisher, ReplayRegistry};
use crate::release_reader::{ReleaseReader, ReplayFiles};
use crate::shell::{Allowlist, Ran};
use crate::signer::{ReplaySigner, Signature, Signer};
use crate::tape::{Call, Tape};
use crate::test_runner::{ReplayTests, TestRunner};
use crate::web::{ReplayWeb, Response};
use serde::Deserialize;
use std::collections::BTreeMap;
use velocity::{Session, TransitionMonitor};

/// The scenarios in `scenarios/`, by name.
pub const BUNDLED: [(&str, &str); 6] = [
    ("ships", include_str!("../scenarios/ships.json")),
    ("tests-fail", include_str!("../scenarios/tests-fail.json")),
    ("no-approval", include_str!("../scenarios/no-approval.json")),
    (
        "already-published",
        include_str!("../scenarios/already-published.json"),
    ),
    (
        "second-publish",
        include_str!("../scenarios/second-publish.json"),
    ),
    (
        "command-not-allowed",
        include_str!("../scenarios/command-not-allowed.json"),
    ),
];

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scenario {
    /// What this scenario shows.
    pub about: String,
    /// The approval presented when publishing, if any.
    pub approval: Option<String>,
    /// How many times publishing is asked for once the package is signed.
    pub publish_attempts: u32,
    pub index: String,
    pub files: BTreeMap<String, String>,
    // What each port would answer. A port no stage should reach can still have answers here: then
    // only the pipeline or the policy can be what stopped it.
    pub web: Vec<Call<String, Response>>,
    pub test: Vec<Call<String, Ran>>,
    pub build: Vec<Call<BuildOrder, Built>>,
    pub sign: Vec<Call<String, Signature>>,
    pub publish: Vec<Call<Package, String>>,
}

pub type ReplayPipeline =
    Pipeline<ReplayFiles, ReplayWeb, ReplayTests, ReplayBuild, ReplaySigner, ReplayRegistry>;

impl Scenario {
    pub fn parse(json: &str) -> Result<Self, String> {
        serde_json::from_str(json).map_err(|error| format!("invalid scenario: {error}"))
    }

    /// The bundled scenario with this name.
    pub fn bundled(name: &str) -> Option<Self> {
        BUNDLED
            .iter()
            .find(|(known, _)| *known == name)
            .map(|(_, json)| Self::parse(json).expect("bundled scenarios parse"))
    }

    pub fn pipeline(&self) -> ReplayPipeline {
        let allowlist = Allowlist::standard([]);
        let stages = Stages {
            reader: ReleaseReader {
                port: ReplayFiles {
                    files: self.files.clone(),
                },
            },
            preflight: Preflight {
                port: ReplayWeb::new(
                    self.web
                        .iter()
                        .map(|call| (call.input.clone(), call.result.clone())),
                ),
            },
            tests: TestRunner {
                port: ReplayTests {
                    tape: Tape::new(self.test.clone()),
                },
                allowlist: allowlist.clone(),
            },
            builder: Builder {
                port: ReplayBuild {
                    tape: Tape::new(self.build.clone()),
                },
                allowlist,
            },
            signer: Signer {
                port: ReplaySigner {
                    tape: Tape::new(self.sign.clone()),
                },
            },
            publisher: Publisher {
                port: ReplayRegistry {
                    tape: Tape::new(self.publish.clone()),
                },
            },
        };
        let session = Session::new("replay", "shipyard@replay");
        Pipeline::new(stages, session, self.index.clone())
    }

    /// The whole run, start to finish.
    pub fn run(&self, monitor: &mut impl TransitionMonitor) -> ReplayPipeline {
        let mut pipeline = self.pipeline();
        pipeline.prepare(monitor);
        for _ in 0..self.publish_attempts {
            pipeline.publish(monitor, self.approval.as_deref());
        }
        pipeline
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::composition::replay_monitor;
    use crate::pipeline::{Stage, StageReport, Status, succeeded};
    use Status::{Failed, NotReached, Ran as Done, Refused};
    use velocity::LocalTransitionMonitor;

    /// Runs a bundled scenario. The second value counts the calls that reached the test shell,
    /// the build shell, the signer and the registry.
    fn replay(name: &str) -> (Vec<StageReport>, [usize; 4], LocalTransitionMonitor) {
        let mut monitor = replay_monitor();
        let pipeline = Scenario::bundled(name)
            .expect("bundled scenario")
            .run(&mut monitor);
        let stages = pipeline.stages();
        let reached = [
            stages.tests.port.tape.played(),
            stages.builder.port.tape.played(),
            stages.signer.port.tape.played(),
            stages.publisher.port.tape.played(),
        ];
        (pipeline.report(), reached, monitor)
    }

    fn statuses(report: &[StageReport]) -> Vec<Status> {
        report.iter().map(|stage| stage.status).collect()
    }

    #[test]
    fn everything_succeeds_with_approval() {
        let (report, reached, monitor) = replay("ships");
        assert!(succeeded(&report));
        assert_eq!(
            report.iter().map(|r| r.stage).collect::<Vec<_>>(),
            Stage::ALL
        );
        assert_eq!(report[5].detail, "published as widget/1.2.0");
        assert_eq!(reached, [1, 1, 1, 1]);
        assert!(monitor.verify(&monitor.checkpoint()).is_ok());
    }

    #[test]
    fn failing_tests_stop_the_run_before_anything_is_built() {
        let (report, reached, monitor) = replay("tests-fail");
        assert_eq!(
            statuses(&report),
            [Done, Done, Failed, NotReached, NotReached, NotReached]
        );
        assert_eq!(
            report[2].detail,
            "tests failed, exit 1: lid does not close / 1 of 4 failed"
        );
        assert_eq!(reached, [1, 0, 0, 0]);
        assert_eq!(monitor.events().len(), 3);
    }

    #[test]
    fn without_approval_nothing_is_published() {
        let (report, reached, _monitor) = replay("no-approval");
        assert_eq!(statuses(&report), [Done, Done, Done, Done, Done, Refused]);
        assert_eq!(
            report[5].detail,
            "policy requires an approval that was not given"
        );
        assert_eq!(reached, [1, 1, 1, 0]);
    }

    #[test]
    fn a_published_version_stops_at_preflight() {
        let (report, reached, monitor) = replay("already-published");
        assert_eq!(
            statuses(&report),
            [Done, Failed, NotReached, NotReached, NotReached, NotReached]
        );
        assert_eq!(report[1].detail, "widget 1.2.0 is already published");
        assert_eq!(reached, [0, 0, 0, 0]);
        assert_eq!(monitor.events().len(), 2);
    }

    #[test]
    fn a_second_publish_in_one_run_is_refused_on_budget() {
        let (report, reached, _monitor) = replay("second-publish");
        assert_eq!(
            statuses(&report),
            [Done, Done, Done, Done, Done, Done, Refused]
        );
        assert_eq!(report[6].stage, Stage::Publish);
        assert_eq!(
            report[6].detail,
            "policy allows no more of these in one run"
        );
        // The recording would have answered a second publish, so only the policy stopped it.
        assert_eq!(reached, [1, 1, 1, 1]);
        assert!(!succeeded(&report));
    }

    #[test]
    fn a_test_command_off_the_allowlist_is_refused_and_never_run() {
        let (report, reached, _monitor) = replay("command-not-allowed");
        assert_eq!(
            statuses(&report),
            [Done, Done, Refused, NotReached, NotReached, NotReached]
        );
        assert_eq!(reached, [0, 0, 0, 0]);
    }

    #[test]
    fn a_stopped_run_cannot_be_published_afterwards() {
        let mut monitor = replay_monitor();
        let scenario = Scenario::bundled("no-approval").expect("bundled scenario");
        let mut pipeline = scenario.run(&mut monitor);
        let before = pipeline.report();
        pipeline.prepare(&mut monitor);
        pipeline.publish(&mut monitor, Some(crate::pipeline::APPROVAL));
        assert_eq!(pipeline.report(), before);
        assert_eq!(monitor.events().len(), 6);
    }
}
