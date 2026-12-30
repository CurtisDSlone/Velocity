//! `Notebook`: a port over the file system, with a production binding, a generated replay, a
//! transition that only reads, and a policy that tests the input.

use std::path::PathBuf;
use velocity::{binding, component, replay};

pub const PORT: &str = "notes.files";
pub const LOAD: &str = "notes.load.v1";
pub const SAVE: &str = "notes.save.v1";

/// Keep the port narrow: only what this application needs, in its own types.
///
/// `#[replay]` generates `ReplayNotes`, a binding in `replay` mode with `on_load` and `on_save`.
/// Each records the next expected call and its answer; any other call is refused.
#[replay(port = PORT)]
pub trait Notes {
    fn load(&self, name: &str) -> Result<String, String>;
    fn save(&self, name: &str, text: &str) -> Result<(), String>;
}

/// The real thing. The file calls live here and nowhere else: `#[binding]` exempts what it
/// marks from the calls `clippy.toml` forbids.
#[binding(port = PORT, mode = "production")]
pub struct DiskNotes {
    pub root: PathBuf,
}

#[binding]
impl Notes for DiskNotes {
    fn load(&self, name: &str) -> Result<String, String> {
        std::fs::read_to_string(self.root.join(name)).map_err(|error| format!("{name}: {error}"))
    }

    fn save(&self, name: &str, text: &str) -> Result<(), String> {
        let path = self.root.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| format!("{name}: {error}"))?;
        }
        std::fs::write(path, text).map_err(|error| format!("{name}: {error}"))
    }
}

#[component(id = "Notebook")]
pub struct Notebook<N> {
    #[port(PORT)]
    pub notes: N,
}

// `call = "json"` generates `velocity_signatures()` and `velocity_call`, for a caller that has
// only a transition's ID and JSON.
#[component(call = "json")]
impl<N: Notes> Notebook<N> {
    /// Returns a note's text.
    // A read is governed and recorded like any transition. It changes no state and does not
    // advance the state version.
    #[transition(id = LOAD, port = PORT, kind = "read")]
    pub fn load(&self, name: String) -> Result<String, String> {
        self.notes.load(&name)
    }

    /// Writes a note, replacing what was there.
    #[transition(id = SAVE, port = PORT)]
    pub fn save(&self, name: String, text: String) -> Result<(), String> {
        self.notes.save(&name, &text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use velocity::{CallError, Denial, LocalTransitionMonitor, Session, TransitionError};

    #[velocity::test]
    fn a_note_is_saved_and_read_back_in_the_order_recorded(
        monitor: &mut LocalTransitionMonitor,
        session: &mut Session,
    ) {
        let notebook = Notebook {
            notes: ReplayNotes::new()
                .on_save("drafts/today", "milk", Ok(()))
                .on_load("drafts/today", Ok("milk".to_owned())),
        };
        // Under `drafts/` the policy waives the approval.
        let save = session.invocation(monitor, "save");
        notebook
            .save(monitor, &save, "drafts/today".to_owned(), "milk".to_owned())
            .expect("a draft needs nobody");
        let load = session.invocation(monitor, "load");
        let receipt = notebook
            .load(monitor, &load, "drafts/today".to_owned())
            .expect("reading needs nobody");
        assert_eq!(receipt.output, "milk");
        assert_eq!(notebook.notes.remaining(), 0);
    }

    #[velocity::test]
    fn the_policy_decides_on_the_name(monitor: &mut LocalTransitionMonitor, session: &mut Session) {
        let notebook = Notebook {
            notes: ReplayNotes::new().on_save("published/today", "milk", Ok(())),
        };
        let unapproved = session.invocation(monitor, "unapproved");
        assert!(matches!(
            notebook.save(
                monitor,
                &unapproved,
                "published/today".to_owned(),
                "milk".to_owned()
            ),
            Err(TransitionError::Denied {
                reason: Denial::Approval,
                ..
            })
        ));
        let approved = session
            .invocation(monitor, "approved")
            .approved_by("editor");
        notebook
            .save(
                monitor,
                &approved,
                "published/today".to_owned(),
                "milk".to_owned(),
            )
            .expect("an editor may publish");
        // Refused whoever approves, and the binding is never reached.
        let climbing = session
            .invocation(monitor, "climbing")
            .approved_by("editor");
        assert!(matches!(
            notebook.save(monitor, &climbing, "../secrets".to_owned(), String::new()),
            Err(TransitionError::Denied {
                reason: Denial::InputDenied { .. },
                ..
            })
        ));
    }

    #[velocity::test]
    fn a_caller_with_an_id_and_json_reaches_the_same_transition(
        monitor: &mut LocalTransitionMonitor,
        session: &mut Session,
    ) {
        let notebook = Notebook {
            notes: ReplayNotes::new().on_load("drafts/today", Ok("milk".to_owned())),
        };
        let ids: Vec<_> = Notebook::<ReplayNotes>::velocity_signatures()
            .into_iter()
            .map(|signature| signature.id)
            .collect();
        assert_eq!(ids, [LOAD, SAVE]);

        // JSON that does not fit is refused before the monitor is asked.
        let misfit = session.invocation(monitor, "misfit");
        assert!(matches!(
            notebook.velocity_call(monitor, &misfit, LOAD, json!({ "nam": "x" })),
            Err(CallError::Input { .. })
        ));
        let call = session.invocation(monitor, "call");
        let receipt = notebook
            .velocity_call(monitor, &call, LOAD, json!({ "name": "drafts/today" }))
            .expect("fits and is allowed");
        assert_eq!(receipt.output, json!("milk"));
    }
}
