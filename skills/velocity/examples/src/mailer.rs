//! `Mailer`: one governed action behind one port, with an approval and a budget.

use velocity::{binding, component};

// Each name is declared once and used everywhere, so a misspelt one does not compile.
pub const PORT: &str = "mail.out";
pub const SEND: &str = "mail.send.v1";

/// The outside capability, in this application's own terms.
pub trait Mail {
    fn send(&self, to: &str) -> Result<String, String>;
}

/// Stands in for the real thing in tests. Answers predictably and touches nothing.
#[binding(port = PORT, mode = "fake")]
pub struct FakeMail;

// `#[binding]` on the impl makes each method refuse to run outside a transition on this port.
#[binding]
impl Mail for FakeMail {
    fn send(&self, to: &str) -> Result<String, String> {
        Ok(format!("queued for {to}"))
    }
}

#[component(id = "Mailer")]
pub struct Mailer<M> {
    #[port(PORT)]
    pub mail: M,
}

#[component]
impl<M: Mail> Mailer<M> {
    /// The only code that may call the port. The policy and the capability default to
    /// `mail.send`, the transition's ID without its version.
    #[transition(id = SEND, port = PORT)]
    pub fn send(&self, to: String) -> Result<String, String> {
        self.mail.send(&to)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use velocity::{
        CompositionDescriptor, Denial, LocalTransitionMonitor, Session, TransitionError,
    };

    /// The mailer with no task beside it, so these tests are about the mailer. In the
    /// application a guard lets it send only for verified work.
    fn alone() -> CompositionDescriptor {
        CompositionDescriptor::new("mailer", &crate::composition::policies())
            .with::<Mailer<FakeMail>>()
    }

    #[velocity::test(composition = alone())]
    fn an_approved_letter_is_sent(monitor: &mut LocalTransitionMonitor, session: &mut Session) {
        let desk = Mailer { mail: FakeMail };
        let invocation = session.invocation(monitor, "send").approved_by("editor");
        let receipt = desk
            .send(monitor, &invocation, "ada@example.test".to_owned())
            .expect("allowed");
        assert_eq!(receipt.output, "queued for ada@example.test");
    }

    #[velocity::test(composition = alone())]
    fn a_letter_nobody_approved_is_denied_and_the_body_never_runs(
        monitor: &mut LocalTransitionMonitor,
        session: &mut Session,
    ) {
        let desk = Mailer { mail: FakeMail };
        let invocation = session.invocation(monitor, "send");
        assert!(matches!(
            desk.send(monitor, &invocation, "ada@example.test".to_owned()),
            Err(TransitionError::Denied {
                reason: Denial::Approval,
                ..
            })
        ));
    }

    #[velocity::test(composition = alone())]
    fn the_third_letter_is_past_the_budget(
        monitor: &mut LocalTransitionMonitor,
        session: &mut Session,
    ) {
        let desk = Mailer { mail: FakeMail };
        let mut outcomes = Vec::new();
        for call in 1..=3 {
            let invocation = session.invocation(monitor, "send").approved_by("editor");
            outcomes.push(desk.send(monitor, &invocation, format!("reader{call}@example.test")));
        }
        let refused = outcomes.pop().expect("one call past the limit");
        assert!(outcomes.iter().all(Result::is_ok));
        assert!(matches!(
            refused,
            Err(TransitionError::Denied {
                reason: Denial::Budget,
                ..
            })
        ));
    }

    /// The whole application: the guard in `composition.rs` holds the mailer back until the
    /// task is verified.
    #[velocity::test]
    fn in_the_application_mail_waits_for_verified_work(
        monitor: &mut LocalTransitionMonitor,
        session: &mut Session,
    ) {
        use crate::notes::ReplayNotes;
        use crate::task::Task;

        let desk = Mailer { mail: FakeMail };
        let task = Task {
            notes: ReplayNotes::new(),
        };
        let early = session.invocation(monitor, "early").approved_by("editor");
        assert!(matches!(
            desk.send(monitor, &early, "ada@example.test".to_owned()),
            Err(TransitionError::Denied {
                reason: Denial::GuardNotMet { .. },
                ..
            })
        ));

        let edit = session.invocation(monitor, "edit");
        task.edit(monitor, &edit, "notes.save".to_owned())
            .expect("edit");
        let verify = session.invocation(monitor, "verify");
        task.verify(monitor, &verify, true).expect("verify");

        let send = session.invocation(monitor, "send").approved_by("editor");
        desk.send(monitor, &send, "ada@example.test".to_owned())
            .expect("verified work may be mailed");
    }
}
