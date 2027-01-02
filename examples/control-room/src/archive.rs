//! The files the command line names: a recorded session to replay, and where a recording or a
//! picture of the ledger is saved.
//!
//! None of these is something the agent does, so none belongs to the operator's ports, and a
//! session is read before the run's own monitor is open. A monitor held in memory governs them
//! instead, over a composition of this one component. A test answers with [`MemoryArchive`];
//! nothing in the program touches such a file except through the port.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use velocity::{
    CompositionDescriptor, DispatchMode, Lifecycle, Policy, PortDescriptor, ThreadSafety,
    TransitionError, binding, compile_policy_yaml, component,
};

pub const PORT: &str = "session.files";

pub const LOAD: &str = "session.load.v1";
pub const SAVE: &str = "session.save.v1";

/// A failure is the system's own words for it; the component puts the path in front.
pub trait SessionFiles {
    fn read(&self, path: &str) -> Result<String, String>;
    fn write(&self, path: &str, content: &str) -> Result<(), String>;
}

pub fn port() -> PortDescriptor {
    PortDescriptor {
        id: PORT.into(),
        contract: "SessionFiles".into(),
        dispatch: DispatchMode::Static,
        lifecycle: Lifecycle::Transient,
        thread_safety: ThreadSafety::Local,
    }
}

/// The disk, wherever the command line pointed.
#[binding(port = PORT, mode = "production")]
#[derive(Clone, Debug, Default)]
pub struct DiskArchive;

#[binding]
impl SessionFiles for DiskArchive {
    fn read(&self, path: &str) -> Result<String, String> {
        std::fs::read_to_string(path).map_err(|error| error.to_string())
    }

    fn write(&self, path: &str, content: &str) -> Result<(), String> {
        std::fs::write(path, content).map_err(|error| error.to_string())
    }
}

/// Files held in memory, for tests. Clones share them.
#[binding(port = PORT, mode = "fake")]
#[derive(Clone, Debug, Default)]
pub struct MemoryArchive {
    pub held: Rc<RefCell<BTreeMap<String, String>>>,
}

#[binding]
impl SessionFiles for MemoryArchive {
    fn read(&self, path: &str) -> Result<String, String> {
        self.held
            .borrow()
            .get(path)
            .cloned()
            .ok_or_else(|| "No such file or directory".to_owned())
    }

    fn write(&self, path: &str, content: &str) -> Result<(), String> {
        self.held
            .borrow_mut()
            .insert(path.to_owned(), content.to_owned());
        Ok(())
    }
}

#[component(id = "Archive")]
pub struct Archive<F> {
    #[port(PORT)]
    pub files: F,
}

#[component]
impl<F: SessionFiles> Archive<F> {
    /// A recorded session, as text. A read: it changes nothing.
    #[transition(id = LOAD, port = PORT, kind = "read")]
    pub fn load(&self, path: String) -> Result<String, String> {
        self.files
            .read(&path)
            .map_err(|error| format!("{path}: {error}"))
    }

    /// Saves a recording or a picture where the command line said. The output is how many
    /// bytes were written.
    #[transition(id = SAVE, port = PORT)]
    pub fn save(&self, path: String, content: String) -> Result<usize, String> {
        self.files
            .write(&path, &content)
            .map_err(|error| format!("{path}: {error}"))?;
        Ok(content.len())
    }
}

/// The two policies, compiled from the YAML files in `velocity/policies/`.
pub fn policies() -> Vec<Policy> {
    [
        include_str!("../velocity/policies/session.load.yaml"),
        include_str!("../velocity/policies/session.save.yaml"),
    ]
    .into_iter()
    .map(|yaml| {
        compile_policy_yaml(yaml)
            .expect("bundled policy compiles")
            .policy
    })
    .collect()
}

/// The archive alone, over the binding named: what the monitor that governs it is built from.
pub fn composition<F>() -> CompositionDescriptor
where
    F: SessionFiles + velocity::Binding,
{
    CompositionDescriptor {
        id: "control-room-archive".into(),
        components: vec![Archive::<F>::velocity_component()],
        ports: vec![port()],
        bindings: vec![F::velocity_binding(Archive::<F>::VELOCITY_COMPONENT_ID)],
        policy_hash: "control-room-archive-policies-v1".into(),
        guards: Vec::new(),
    }
}

/// What a step that did not happen says: the reason alone when the step itself failed, and the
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
    use velocity::{LocalTransitionMonitor, Session};

    #[test]
    fn a_session_is_loaded_and_a_recording_saved_through_the_monitor() {
        let mut monitor =
            LocalTransitionMonitor::new(&composition::<MemoryArchive>(), policies()).unwrap();
        let mut session = Session::new("archive", "test");
        let files = MemoryArchive::default();
        let archive = Archive {
            files: files.clone(),
        };
        let call = session.invocation(&monitor, "save");
        let saved = archive.save(&mut monitor, &call, "run.json".into(), "{}".into());
        assert_eq!(saved.unwrap().output, 2);
        assert_eq!(files.held.borrow()["run.json"], "{}");
        let call = session.invocation(&monitor, "load");
        let loaded = archive.load(&mut monitor, &call, "run.json".into());
        assert_eq!(loaded.unwrap().output, "{}");
        let call = session.invocation(&monitor, "missing");
        let missing = archive.load(&mut monitor, &call, "none.json".into());
        assert_eq!(
            reason(missing.unwrap_err()),
            "none.json: No such file or directory"
        );
        assert_eq!(monitor.events().len(), 3);
    }

    #[test]
    fn the_disk_binding_writes_where_it_is_told_and_reads_it_back() {
        let directory =
            std::env::temp_dir().join(format!("control-room-archive-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        let at = |name: &str| directory.join(name).display().to_string();
        let mut monitor =
            LocalTransitionMonitor::new(&composition::<DiskArchive>(), policies()).unwrap();
        let mut session = Session::new("archive-disk", "test");
        let archive = Archive { files: DiskArchive };
        let call = session.invocation(&monitor, "save");
        let saved = archive.save(&mut monitor, &call, at("run.json"), "{\"task\":1}".into());
        assert_eq!(saved.unwrap().output, 10);
        assert_eq!(
            std::fs::read_to_string(at("run.json")).unwrap(),
            "{\"task\":1}"
        );
        let call = session.invocation(&monitor, "load");
        let loaded = archive.load(&mut monitor, &call, at("run.json"));
        assert_eq!(loaded.unwrap().output, "{\"task\":1}");
        let call = session.invocation(&monitor, "missing");
        let refused = reason(
            archive
                .load(&mut monitor, &call, at("none.json"))
                .unwrap_err(),
        );
        assert!(refused.starts_with(&at("none.json")), "{refused}");
        let call = session.invocation(&monitor, "nowhere");
        let refused = archive.save(&mut monitor, &call, at("no/such/dir.json"), "x".into());
        assert!(refused.is_err());
        std::fs::remove_dir_all(&directory).unwrap();
    }
}
