//! A release checklist: four switches, a progress bar and a Publish button. Toggling a switch is
//! ordinary UI state. Publishing is a governed transition, so the monitor decides whether it
//! runs and records the decision either way.

use example_ui::{App, HeadlessHost, Session, Shell, View};
use serde::Serialize;
use velocity::{
    BindingDescriptor, BoundPort, CompositionDescriptor, DispatchMode, Lifecycle, Policy,
    PortDescriptor, ThreadSafety, TransitionError, TransitionMonitor, binding, compile_policy_yaml,
    component,
};

pub const ITEMS: [&str; 4] = [
    "Tests pass",
    "Changelog written",
    "Version updated",
    "Docs reviewed",
];

/// The dependency port a release goes out through.
pub trait Publisher: BoundPort<String, String, String> {}

impl<T: BoundPort<String, String, String>> Publisher for T {}

/// A publisher that only records what it was asked to publish.
#[binding(port = "release.publisher", mode = "fake")]
#[derive(Default)]
pub struct RecordingPublisher {
    published: std::cell::RefCell<Vec<String>>,
}

impl RecordingPublisher {
    pub fn published(&self) -> Vec<String> {
        self.published.borrow().clone()
    }
}

#[binding]
impl BoundPort<String, String, String> for RecordingPublisher {
    fn execute(&self, version: &String) -> Result<String, String> {
        self.published.borrow_mut().push(version.clone());
        Ok(format!("published {version}"))
    }
}

#[component(id = "ReleaseDesk")]
pub struct ReleaseDesk<P> {
    #[port("release.publisher")]
    publisher: P,
}

#[component]
impl<P: Publisher> ReleaseDesk<P> {
    pub fn new(publisher: P) -> Self {
        Self { publisher }
    }

    pub fn publisher(&self) -> &P {
        &self.publisher
    }

    /// Publishes a version through the bound publisher.
    #[transition(
        id = "release.publish.v1",
        port = "release.publisher",
        policy = "release.publish",
        capability = "release.publish"
    )]
    pub fn publish(&self, version: String) -> Result<String, String> {
        self.publisher.execute(&version)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub enum Msg {
    Toggle(usize),
    Publish,
}

/// What the last Publish click led to.
#[derive(Clone, Debug, PartialEq)]
pub enum Publication {
    NotAttempted,
    Published {
        evidence: u64,
    },
    Refused {
        reason: String,
        evidence: Option<u64>,
    },
}

pub struct Checklist<P> {
    desk: ReleaseDesk<P>,
    session: Session,
    version: String,
    done: [bool; 4],
    publication: Publication,
}

impl<P: Publisher> Checklist<P> {
    pub fn new(desk: ReleaseDesk<P>, session: Session, version: impl Into<String>) -> Self {
        Self {
            desk,
            session,
            version: version.into(),
            done: [true, true, true, false],
            publication: Publication::NotAttempted,
        }
    }

    pub fn desk(&self) -> &ReleaseDesk<P> {
        &self.desk
    }

    pub fn publication(&self) -> &Publication {
        &self.publication
    }

    fn published(&self) -> bool {
        matches!(self.publication, Publication::Published { .. })
    }
}

impl<P: Publisher> App for Checklist<P> {
    type Msg = Msg;

    fn draw(&self, v: &mut View<Msg>) {
        let done = self.done.iter().filter(|ok| **ok).count();
        v.col("root", |v| {
            v.row("head", |v| {
                v.text("title", "Release checklist");
                v.text("count", format!("{done} of {}", ITEMS.len()));
            });
            v.progress("bar", done as f32 / ITEMS.len() as f32);
            v.col("card", |v| {
                for (index, item) in ITEMS.iter().enumerate() {
                    v.toggle(
                        &format!("item-{index}"),
                        *item,
                        self.done[index],
                        Msg::Toggle(index),
                    );
                }
            });
            let label = if self.published() {
                "Published"
            } else {
                "Publish"
            };
            v.button_enabled(
                "publish",
                label,
                done == ITEMS.len() && !self.published(),
                Msg::Publish,
            );
            match &self.publication {
                Publication::NotAttempted => (),
                Publication::Published { evidence } => v.text(
                    "status",
                    format!("{} is out. Ledger entry {evidence}.", self.version),
                ),
                Publication::Refused { reason, evidence } => {
                    let entry =
                        evidence.map_or_else(String::new, |n| format!(" Ledger entry {n}."));
                    v.text("status", format!("Not published: {reason}.{entry}"));
                }
            }
        });
    }

    fn on<M: TransitionMonitor>(&mut self, msg: Msg, monitor: &mut M) {
        match msg {
            Msg::Toggle(index) => {
                if let Some(item) = self.done.get_mut(index) {
                    *item = !*item;
                }
            }
            Msg::Publish => {
                let invocation = self.session.invocation(monitor, "publish");
                self.publication =
                    match self
                        .desk
                        .publish(monitor, &invocation, self.version.clone())
                    {
                        Ok(receipt) => Publication::Published {
                            evidence: receipt.evidence.sequence,
                        },
                        Err(error) => Publication::Refused {
                            reason: refusal(&error),
                            evidence: error.evidence().map(|receipt| receipt.sequence),
                        },
                    };
            }
        }
    }
}

fn refusal(error: &TransitionError) -> String {
    match error {
        TransitionError::Denied { reason, .. } => format!("the policy denied it ({reason:?})"),
        TransitionError::Rejected { reason, .. } => format!("the publisher refused ({reason})"),
        TransitionError::Unknown { reason, .. } => {
            format!("the outcome is unknown ({reason}); check before retrying")
        }
        TransitionError::Monitor(message) => format!("the monitor failed ({message})"),
    }
}

/// What `cargo velocity check` tracks: the checklist with the headless host bound. `check`
/// reads it from the library's test binary.
#[velocity::composition]
pub fn tracked() -> CompositionDescriptor {
    composition(headless_binding())
}

/// The policy the checklist runs under.
pub fn policy() -> Policy {
    compile_policy_yaml(include_str!("../velocity/policies/release.publish.yaml"))
        .expect("checked-in policy must compile")
        .policy
}

/// The composition root: the desk's publisher port is bound to `RecordingPublisher`, and the
/// UI shell's host port to whichever host binding the caller selects.
pub fn composition(host: BindingDescriptor) -> CompositionDescriptor {
    CompositionDescriptor {
        id: "release-checklist".into(),
        components: vec![
            ReleaseDesk::<RecordingPublisher>::velocity_component(),
            Shell::<HeadlessHost>::velocity_component(),
        ],
        ports: vec![
            PortDescriptor {
                id: "release.publisher".into(),
                contract: "Publisher".into(),
                dispatch: DispatchMode::Static,
                lifecycle: Lifecycle::Transient,
                thread_safety: ThreadSafety::Local,
            },
            Shell::<HeadlessHost>::host_port(),
        ],
        bindings: vec![
            RecordingPublisher::velocity_binding(
                ReleaseDesk::<RecordingPublisher>::VELOCITY_COMPONENT_ID,
            ),
            host,
        ],
        policy_hash: "release-publish-policy-v1".into(),
        guards: Vec::new(),
    }
}

/// The headless host binding for the UI shell.
pub fn headless_binding() -> BindingDescriptor {
    HeadlessHost::velocity_binding(Shell::<HeadlessHost>::VELOCITY_COMPONENT_ID)
}

#[cfg(test)]
mod tests {
    use super::*;
    use example_ui::{Runtime, UiError};
    use velocity::{Denial, LocalTransitionMonitor, Outcome};

    type Desk = Runtime<Checklist<RecordingPublisher>, LocalTransitionMonitor>;

    fn desk(approval: Option<&str>) -> Desk {
        let mut session = Session::new("test-session", "checklist-build-1");
        if let Some(approval) = approval {
            session = session.with_approval(approval);
        }
        let app = Checklist::new(
            ReleaseDesk::new(RecordingPublisher::default()),
            session,
            "v1.4.0",
        );
        let monitor = LocalTransitionMonitor::new(&composition(headless_binding()), vec![policy()])
            .expect("valid composition and policy");
        Runtime::new(app, monitor).expect("first frame draws")
    }

    const FINISH_AND_PUBLISH: [&str; 2] = ["root/card/item-3", "root/publish"];

    #[test]
    fn first_frame_shows_three_of_four_done_and_publish_disabled() {
        let desk = desk(Some("release-manager"));
        assert_eq!(
            desk.frame().outline(),
            "col root\n  row head\n    text title \"Release checklist\"\n    text count \"3 of 4\"\n  progress bar 75%\n  col card\n    toggle item-0 [x] \"Tests pass\"\n    toggle item-1 [x] \"Changelog written\"\n    toggle item-2 [x] \"Version updated\"\n    toggle item-3 [ ] \"Docs reviewed\"\n  button publish (disabled) \"Publish\"\n"
        );
    }

    #[test]
    fn publish_cannot_be_clicked_until_every_item_is_done() {
        let mut desk = desk(Some("release-manager"));
        assert_eq!(
            desk.click("root/publish"),
            Err(UiError::Disabled("root/publish".into()))
        );
        assert!(desk.monitor().events().is_empty());
        assert!(desk.app().desk().publisher().published().is_empty());
    }

    #[test]
    fn approved_publish_runs_once_and_is_recorded() {
        let mut desk = desk(Some("release-manager"));
        desk.replay(&FINISH_AND_PUBLISH).expect("clicks apply");
        assert_eq!(
            desk.frame().text("root/status"),
            Some("v1.4.0 is out. Ledger entry 1.")
        );
        assert_eq!(desk.frame().text("root/publish"), Some("Published"));
        assert_eq!(desk.frame().enabled("root/publish"), Some(false));
        assert_eq!(desk.app().desk().publisher().published(), ["v1.4.0"]);

        let events = desk.monitor().events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].request.transition, "release.publish.v1");
        assert_eq!(events[0].request.artifact, "checklist-build-1");
        assert!(matches!(events[0].outcome, Outcome::Applied { .. }));
        // The toggle did not touch the ledger; the publish advanced it.
        let steps = &desk.trace().steps;
        assert_eq!(steps[0].ledger.sequence, 0);
        assert_eq!(steps[1].ledger.sequence, 1);
        assert_eq!(steps[1].ledger.head, events[0].hash);
        desk.trace()
            .export("approved-publish")
            .expect("trace exports");
    }

    #[test]
    fn publish_without_approval_is_denied_and_the_denial_is_recorded() {
        let mut desk = desk(None);
        desk.replay(&FINISH_AND_PUBLISH).expect("clicks apply");
        assert_eq!(
            desk.frame().text("root/status"),
            Some("Not published: the policy denied it (Approval). Ledger entry 1.")
        );
        assert!(desk.app().desk().publisher().published().is_empty());
        assert_eq!(
            desk.monitor().events()[0].outcome,
            Outcome::Denied {
                reason: Denial::Approval
            }
        );
        // Still unpublished, so the button stays available for an approved retry.
        assert_eq!(desk.frame().enabled("root/publish"), Some(true));
        desk.trace()
            .export("publish-without-approval")
            .expect("trace exports");
    }

    #[test]
    fn unchecking_an_item_disables_publish_again() {
        let mut desk = desk(Some("release-manager"));
        desk.replay(&["root/card/item-3", "root/card/item-0"])
            .expect("clicks apply");
        assert_eq!(desk.frame().text("root/head/count"), Some("3 of 4"));
        assert_eq!(desk.frame().checked("root/card/item-0"), Some(false));
        assert_eq!(desk.frame().enabled("root/publish"), Some(false));
    }

    #[test]
    fn the_same_clicks_produce_the_same_trace() {
        let run = |approval| {
            let mut desk = desk(approval);
            desk.replay(&FINISH_AND_PUBLISH).expect("clicks apply");
            desk.finish().2
        };
        let approved = run(Some("release-manager"));
        assert_eq!(approved.clicks(), FINISH_AND_PUBLISH);
        assert_eq!(approved, run(Some("release-manager")));
        assert_eq!(
            approved.hash().expect("trace hashes"),
            run(Some("release-manager")).hash().expect("trace hashes")
        );
        // A different behavior is a different trace.
        assert_ne!(approved.hash(), run(None).hash());
    }

    #[test]
    fn a_missing_control_names_what_can_be_clicked() {
        let mut desk = desk(None);
        let error = desk.click("root/ship").expect_err("no such control");
        assert_eq!(
            error.to_string(),
            "nothing is drawn at root/ship; clickable now: root/card/item-0, root/card/item-1, root/card/item-2, root/card/item-3"
        );
    }
}
