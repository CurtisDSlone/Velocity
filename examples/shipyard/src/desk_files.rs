//! The files the command line itself names, before any release stage runs: a scenario to
//! replay, and the directory a real run keeps its ledger in.
//!
//! Neither belongs to a stage, and the second is looked at before the run's own monitor can
//! open on it. So a monitor held in memory governs both, over a composition of this one
//! component. A test answers with [`MemoryDesk`]; nothing here touches a file except through
//! the port.

use std::collections::BTreeMap;
use velocity::{TransitionError, binding, component};

pub const PORT: &str = "desk.files";

pub const SCENARIO: &str = "scenario.read.v1";
pub const VACANT: &str = "evidence.vacant.v1";

pub trait DeskFiles {
    /// The file's text. A failure is the system's own words for it.
    fn read(&self, path: &str) -> Result<String, String>;
    /// Whether a directory holds anything. One that is not there holds nothing.
    fn holds_something(&self, directory: &str) -> bool;
}

/// The disk.
#[binding(port = PORT, mode = "production")]
pub struct DiskDesk;

#[binding]
impl DeskFiles for DiskDesk {
    fn read(&self, path: &str) -> Result<String, String> {
        std::fs::read_to_string(path).map_err(|error| error.to_string())
    }

    fn holds_something(&self, directory: &str) -> bool {
        std::fs::read_dir(directory).is_ok_and(|mut entries| entries.next().is_some())
    }
}

/// Files given as data, for tests: each path and its text. A directory holds something when
/// any path is under it.
#[binding(port = PORT, mode = "fake")]
#[derive(Default)]
pub struct MemoryDesk(pub BTreeMap<String, String>);

#[binding]
impl DeskFiles for MemoryDesk {
    fn read(&self, path: &str) -> Result<String, String> {
        self.0
            .get(path)
            .cloned()
            .ok_or_else(|| "No such file or directory".to_owned())
    }

    fn holds_something(&self, directory: &str) -> bool {
        self.0
            .keys()
            .any(|path| std::path::Path::new(path).starts_with(directory) && path != directory)
    }
}

#[component(id = "Desk")]
pub struct Desk<F> {
    #[port(PORT)]
    pub files: F,
}

#[component]
impl<F: DeskFiles> Desk<F> {
    /// A scenario file the command line named, as text. A read: it changes nothing.
    #[transition(id = SCENARIO, port = PORT, kind = "read")]
    pub fn scenario(&self, path: String) -> Result<String, String> {
        self.files.read(&path)
    }

    /// Whether a directory is free to hold one run's ledger: new, or empty. A read.
    #[transition(id = VACANT, port = PORT, kind = "read")]
    pub fn vacant(&self, directory: String) -> Result<bool, String> {
        Ok(!self.files.holds_something(&directory))
    }
}

/// What a read that did not happen says: the reason alone when the read itself failed, and the
/// monitor's words when it refused.
pub fn reason(error: TransitionError) -> String {
    match error {
        TransitionError::Rejected { reason, .. } => reason,
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::composition::{desk, policies};
    use crate::shell::Scratch;
    use velocity::{LocalTransitionMonitor, Session};

    #[test]
    fn a_scenario_file_and_the_evidence_directory_are_read_through_the_monitor() {
        let mut monitor = crate::composition::replay_monitor();
        let mut session = Session::new("desk-files", "test");
        let held = Desk {
            files: MemoryDesk(BTreeMap::from([
                ("/runs/mine.json".to_owned(), "{}".to_owned()),
                ("/ledgers/used/refs".to_owned(), "r".to_owned()),
            ])),
        };
        let call = session.invocation(&monitor, "scenario");
        let read = held.scenario(&mut monitor, &call, "/runs/mine.json".into());
        assert_eq!(read.expect("read").output, "{}");
        let call = session.invocation(&monitor, "missing");
        let missing = held.scenario(&mut monitor, &call, "/runs/none.json".into());
        assert_eq!(
            reason(missing.expect_err("no such file")),
            "No such file or directory"
        );
        for (directory, vacant) in [("/ledgers/used", false), ("/ledgers/new", true)] {
            let call = session.invocation(&monitor, "vacant");
            let found = held.vacant(&mut monitor, &call, directory.into());
            assert_eq!(found.expect("looked").output, vacant, "{directory}");
        }
        assert_eq!(monitor.events().len(), 4);
    }

    #[test]
    fn the_disk_binding_reads_a_file_and_sees_what_a_directory_holds() {
        let scratch = Scratch::new("desk-files");
        scratch.write("mine.json", "{\"about\":\"mine\"}");
        let at = |name: &str| scratch.0.join(name).display().to_string();
        let mut monitor = LocalTransitionMonitor::new(&desk(), policies()).expect("valid");
        let mut session = Session::new("desk-disk", "test");
        let held = Desk { files: DiskDesk };
        let call = session.invocation(&monitor, "scenario");
        let read = held.scenario(&mut monitor, &call, at("mine.json"));
        assert_eq!(read.expect("read").output, "{\"about\":\"mine\"}");
        let call = session.invocation(&monitor, "missing");
        assert!(held.scenario(&mut monitor, &call, at("none.json")).is_err());
        for (directory, vacant) in [("", false), ("none", true)] {
            let call = session.invocation(&monitor, "vacant");
            let found = held.vacant(&mut monitor, &call, at(directory));
            assert_eq!(found.expect("looked").output, vacant, "{directory}");
        }
    }
}
