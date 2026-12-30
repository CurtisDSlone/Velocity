//! `Task`: a state contract. The states are declared once and each transition says where it
//! may start and where it leads, so the monitor refuses a step taken out of order.

use crate::notes::{Notes, PORT};
use velocity::{component, state};

pub const EDIT: &str = "task.edit.v1";
pub const VERIFY: &str = "task.verify.v1";
pub const COMPLETE: &str = "task.complete.v1";

#[state(initial = Ready, terminal = [Completed])]
pub enum Phase {
    Ready,
    Modified,
    Verified,
    Completed,
}

/// The task is about the notes, so it is declared on their port. It only records.
#[component(id = "Task")]
pub struct Task<N> {
    // Held so the monitor knows which binding the task runs beside; no transition uses it.
    #[port(PORT)]
    #[allow(dead_code)]
    pub notes: N,
}

#[component(state = Phase)]
impl<N: Notes> Task<N> {
    /// Something changed the notes: `cause` names what did.
    #[transition(id = EDIT, port = PORT, from = [Ready, Modified, Verified], to = Modified)]
    pub fn edit(&self, cause: String) -> Result<(), String> {
        let _ = cause;
        Ok(())
    }

    /// A check ran on the notes as they stand. Only one that passed verifies the task.
    #[transition(id = VERIFY, port = PORT, from = [Modified], to = Verified)]
    pub fn verify(&self, passed: bool) -> Result<(), String> {
        match passed {
            true => Ok(()),
            // A body that decides not to act returns `Err`. It is recorded as `rejected` and
            // the state stays where it was.
            false => Err("the check did not pass".into()),
        }
    }

    #[transition(id = COMPLETE, port = PORT, from = [Verified], to = Completed)]
    pub fn complete(&self) -> Result<(), String> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notes::ReplayNotes;
    use velocity::{Denial, LocalTransitionMonitor, Session, TransitionError};

    fn task() -> Task<ReplayNotes> {
        Task {
            notes: ReplayNotes::new(),
        }
    }

    #[velocity::test]
    fn a_task_cannot_be_completed_before_it_is_verified(
        monitor: &mut LocalTransitionMonitor,
        session: &mut Session,
    ) {
        let task = task();
        let early = session.invocation(monitor, "early");
        assert!(matches!(
            task.complete(monitor, &early),
            Err(TransitionError::Denied {
                reason: Denial::InvalidState { current },
                ..
            }) if current == "Ready"
        ));
    }

    #[velocity::test]
    fn a_change_after_verification_must_be_verified_again(
        monitor: &mut LocalTransitionMonitor,
        session: &mut Session,
    ) {
        let task = task();
        for (name, passed) in [("first", false), ("second", true)] {
            let edit = session.invocation(monitor, &format!("edit {name}"));
            task.edit(monitor, &edit, "notes.save".to_owned())
                .expect("edit");
            let verify = session.invocation(monitor, &format!("verify {name}"));
            assert_eq!(task.verify(monitor, &verify, passed).is_ok(), passed);
        }
        let again = session.invocation(monitor, "edit again");
        task.edit(monitor, &again, "notes.save".to_owned())
            .expect("edit");
        let complete = session.invocation(monitor, "complete");
        assert!(task.complete(monitor, &complete).is_err());

        let verify = session.invocation(monitor, "verify again");
        task.verify(monitor, &verify, true).expect("verify");
        let complete = session.invocation(monitor, "complete now");
        task.complete(monitor, &complete).expect("complete");
    }
}
