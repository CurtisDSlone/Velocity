//! A small Velocity application, kept passing by the workspace's tests. Each file shows one
//! thing:
//!
//! - `mailer.rs`: a component, its port, a fake binding, an approval and a budget.
//! - `notes.rs`: a production binding, a generated replay, a read-only transition, a policy
//!   that tests the input, and calling a transition by its ID with JSON.
//! - `task.rs`: a state contract, and the invariants in `Velocity.toml` that hold it to account.
//! - `composition.rs`: the replay and production compositions from one list, and a guard
//!   between two components.

mod composition;
mod mailer;
mod notes;
mod task;

use velocity::{LocalTransitionMonitor, Session};

/// The command that does real work builds the production composition, makes its own monitor
/// from it, and gives each component its production binding.
fn main() {
    let mut monitor =
        LocalTransitionMonitor::new(&composition::production(), composition::policies())
            .expect("valid composition and policies");
    let mut session = Session::new("run", concat!("examples@", env!("CARGO_PKG_VERSION")));
    if let Err(error) = run(&mut monitor, &mut session) {
        eprintln!("examples: {error}");
        std::process::exit(1);
    }
}

/// Every step is a transition. A refusal is an error like any other, and it is on the record.
fn run(monitor: &mut LocalTransitionMonitor, session: &mut Session) -> Result<(), String> {
    let root = std::env::temp_dir().join("velocity-skill-examples");
    let notebook = notes::Notebook {
        notes: notes::DiskNotes { root: root.clone() },
    };
    let task = task::Task {
        notes: notes::DiskNotes { root },
    };
    let desk = mailer::Mailer {
        mail: mailer::FakeMail,
    };

    let save = session.invocation(monitor, "save");
    notebook
        .save(monitor, &save, "drafts/today".into(), "milk".into())
        .map_err(|error| error.to_string())?;
    let edit = session.invocation(monitor, "edit");
    task.edit(monitor, &edit, notes::SAVE.into())
        .map_err(|error| error.to_string())?;

    let load = session.invocation(monitor, "load");
    let text = notebook
        .load(monitor, &load, "drafts/today".into())
        .map_err(|error| error.to_string())?
        .output;
    let verify = session.invocation(monitor, "verify");
    task.verify(monitor, &verify, text == "milk")
        .map_err(|error| error.to_string())?;

    // A real program asks a person here and names whoever said yes.
    let send = session.invocation(monitor, "send").approved_by("editor");
    let receipt = desk
        .send(monitor, &send, "ada@example.test".into())
        .map_err(|error| error.to_string())?;
    println!("{}", receipt.output);

    let complete = session.invocation(monitor, "complete");
    task.complete(monitor, &complete)
        .map_err(|error| error.to_string())?;
    Ok(())
}
