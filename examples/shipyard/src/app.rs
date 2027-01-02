//! The front end: each stage with its status, a Run button, and Approve and Decline when the
//! package is waiting to be published. It draws and it asks; the pipeline and the monitor decide.

use crate::pipeline::{APPROVAL, Run, Status, succeeded};
use example_ui::{App, View};
use serde::Serialize;
use velocity::TransitionMonitor;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub enum Msg {
    /// Run every stage up to the decision to publish.
    Run,
    /// Publish, presenting the release manager's approval.
    Approve,
    /// Ask to publish with no approval, so that the refusal is on the record.
    Decline,
}

pub struct Desk<P> {
    pipeline: P,
}

impl<P: Run> Desk<P> {
    pub fn new(pipeline: P) -> Self {
        Self { pipeline }
    }

    #[cfg(test)]
    pub fn pipeline(&self) -> &P {
        &self.pipeline
    }
}

impl<P: Run> App for Desk<P> {
    type Msg = Msg;

    fn draw(&self, v: &mut View<Msg>) {
        let report = self.pipeline.report();
        let waiting = self.pipeline.waiting();
        let started = report.iter().any(|s| s.status != Status::NotReached);
        let stopped = report
            .iter()
            .find(|s| matches!(s.status, Status::Refused | Status::Failed));
        v.col("root", |v| {
            v.row("head", |v| {
                v.heading("title", "Shipyard");
                v.text(
                    "state",
                    if succeeded(&report) {
                        "Published"
                    } else if stopped.is_some() {
                        "Stopped"
                    } else if waiting.is_some() {
                        "Waiting for you"
                    } else {
                        "Ready"
                    },
                );
            });
            v.col("stages", |v| {
                for stage in &report {
                    let pending = waiting.is_some() && stage.status == Status::NotReached;
                    v.row(stage.stage.name(), |v| {
                        v.text("name", stage.stage.name());
                        v.text(
                            "status",
                            if pending {
                                "waiting"
                            } else {
                                stage.status.word()
                            },
                        );
                        v.text("detail", &stage.detail);
                    });
                }
            });
            v.col("decision", |v| {
                if let Some(package) = waiting {
                    v.text(
                        "package",
                        format!("Publish {} {}?", package.name, package.version),
                    );
                    v.text("changelog", &package.changelog);
                    v.text("digest", &package.digest);
                    v.row("buttons", |v| {
                        v.button("approve", "Approve", Msg::Approve);
                        v.button("decline", "Decline", Msg::Decline);
                    });
                } else if let Some(stage) = stopped {
                    v.text(
                        "summary",
                        format!(
                            "{} {}: {}",
                            stage.stage.name(),
                            stage.status.word(),
                            stage.detail
                        ),
                    );
                } else if !started {
                    v.button("run", "Run", Msg::Run);
                }
            });
        });
    }

    fn on<M: TransitionMonitor>(&mut self, msg: Msg, monitor: &mut M) {
        match msg {
            Msg::Run => self.pipeline.prepare(monitor),
            Msg::Approve => self.pipeline.publish(monitor, Some(APPROVAL)),
            Msg::Decline => self.pipeline.publish(monitor, None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::composition::replay_monitor;
    use crate::scenario::{ReplayPipeline, Scenario};
    use example_ui::Runtime;
    use velocity::LocalTransitionMonitor;

    const RUN: &str = "root/decision/run";
    const APPROVE: &str = "root/decision/buttons/approve";
    const DECLINE: &str = "root/decision/buttons/decline";

    fn desk(scenario: &str) -> Runtime<Desk<ReplayPipeline>, LocalTransitionMonitor> {
        let scenario = Scenario::bundled(scenario).expect("bundled scenario");
        Runtime::new(Desk::new(scenario.pipeline()), replay_monitor()).expect("first frame draws")
    }

    fn published(desk: &Runtime<Desk<ReplayPipeline>, LocalTransitionMonitor>) -> usize {
        desk.app().pipeline().stages().publisher.port.tape.played()
    }

    #[test]
    fn approving_publishes_what_was_shown() {
        let mut desk = desk("ships");
        assert_eq!(desk.frame().clickable(), [RUN]);
        assert!(desk.monitor().events().is_empty());

        desk.click(RUN).expect("run");
        assert_eq!(
            desk.frame().text("root/head/state"),
            Some("Waiting for you")
        );
        assert_eq!(desk.frame().text("root/stages/sign/status"), Some("ran"));
        assert_eq!(
            desk.frame().text("root/stages/publish/status"),
            Some("waiting")
        );
        assert_eq!(desk.frame().clickable(), [APPROVE, DECLINE]);
        assert_eq!(published(&desk), 0);

        desk.click(APPROVE).expect("approve");
        assert_eq!(desk.frame().text("root/head/state"), Some("Published"));
        assert_eq!(
            desk.frame().text("root/stages/publish/detail"),
            Some("published as widget/1.2.0")
        );
        assert!(desk.frame().clickable().is_empty());
        assert_eq!(published(&desk), 1);
        desk.trace().export("desk-approve").expect("trace exports");
    }

    #[test]
    fn declining_is_recorded_and_publishes_nothing() {
        let mut desk = desk("ships");
        desk.replay(&[RUN, DECLINE]).expect("run, decline");
        assert_eq!(desk.frame().text("root/head/state"), Some("Stopped"));
        assert_eq!(
            desk.frame().text("root/stages/publish/status"),
            Some("refused")
        );
        assert!(desk.frame().clickable().is_empty());
        assert_eq!(published(&desk), 0);
        assert_eq!(desk.monitor().events().len(), 6);
        desk.trace().export("desk-decline").expect("trace exports");
    }

    #[test]
    fn a_failed_stage_never_offers_approval() {
        let mut desk = desk("tests-fail");
        desk.click(RUN).expect("run");
        assert_eq!(desk.frame().text("root/head/state"), Some("Stopped"));
        assert_eq!(
            desk.frame().text("root/stages/build/status"),
            Some("not reached")
        );
        assert!(desk.frame().clickable().is_empty());
        desk.trace()
            .export("desk-tests-fail")
            .expect("trace exports");
    }
}
