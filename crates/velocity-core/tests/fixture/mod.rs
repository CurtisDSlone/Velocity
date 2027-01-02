//! A synthetic service shared by the tests of unknown outcomes: an actuator with a state
//! contract and a read, and a stateless probe on a port of its own. Every effect is a count
//! that moves only inside a join point.
#![allow(dead_code)]

use std::cell::Cell;
use std::path::{Path, PathBuf};

use velocity_core::{
    BindingDescriptor, BindingMode, Checkpoint, ComponentDescriptor, CompositionDescriptor,
    Contract, Denial, DispatchMode, Event, Invocation, Lifecycle, LocalTransitionMonitor, Policy,
    PortFailure, Rule, Session, StoreTransitionMonitor, ThreadSafety, TransitionError,
    TransitionMonitor, TransitionReceipt, TransitionSpec, Unresolved,
};
use velocity_store::Store;

pub const ACTUATOR: &str = "Actuator";
pub const PROBE: &str = "Probe";
pub const CONTROL_PORT: &str = "service.control";
pub const PROBE_PORT: &str = "service.probe";
pub const RESTART: &str = "service.restart.v1";
pub const STATUS: &str = "service.status.v1";
pub const OBSERVE: &str = "probe.observe.v1";
pub const SERVICE: &str = "api";

/// What the synthetic service was actually asked to do.
#[derive(Default)]
pub struct World {
    pub restarts: Cell<u32>,
    pub status_reads: Cell<u32>,
    pub observations: Cell<u32>,
}

impl World {
    fn count(cell: &Cell<u32>) {
        cell.set(cell.get() + 1);
    }

    pub fn effects(&self) -> (u32, u32, u32) {
        (
            self.restarts.get(),
            self.status_reads.get(),
            self.observations.get(),
        )
    }
}

/// How the synthetic service answers a call it has carried out.
#[derive(Clone, Copy)]
pub enum Answer {
    Done,
    /// The request was sent and the reply was lost.
    Lost,
}

pub fn spec(id: &'static str) -> TransitionSpec {
    let (component, port, policy) = match id {
        RESTART => (ACTUATOR, CONTROL_PORT, "service.restart"),
        STATUS => (ACTUATOR, CONTROL_PORT, "service.status"),
        OBSERVE => (PROBE, PROBE_PORT, "probe.observe"),
        other => panic!("no spec for {other}"),
    };
    TransitionSpec {
        id,
        component,
        port,
        policy,
        capability: policy,
    }
}

fn fake(component: &str, port: &str) -> BindingDescriptor {
    BindingDescriptor {
        component: component.into(),
        port: port.into(),
        implementation: format!("Synthetic{component}"),
        crate_name: "velocity-core-tests".into(),
        crate_version: "0.0.0".into(),
        feature_hash: String::new(),
        mode: BindingMode::Fake,
        dispatch: DispatchMode::Static,
        lifecycle: Lifecycle::Transient,
        thread_safety: ThreadSafety::Local,
    }
}

pub fn policies(restart_limit: Option<u64>) -> Vec<Policy> {
    [RESTART, STATUS, OBSERVE]
        .into_iter()
        .map(|transition| {
            let id = spec(transition).policy.to_owned();
            Policy {
                capability: id.clone(),
                id,
                transition: transition.into(),
                required_approval: None,
                request_limit: if transition == RESTART {
                    restart_limit
                } else {
                    None
                },
                hashes_only: false,
                approval_unless: Vec::new(),
                denied_when: Vec::new(),
            }
        })
        .collect()
}

pub fn contract() -> Contract {
    Contract {
        states: vec!["Idle".into(), "Restarted".into()],
        initial: "Idle".into(),
        terminal: Vec::new(),
        rules: vec![Rule {
            transition: RESTART.into(),
            from: vec!["Idle".into(), "Restarted".into()],
            to: "Restarted".into(),
        }],
    }
}

pub fn composition(policies: &[Policy]) -> CompositionDescriptor {
    let actuator = ComponentDescriptor {
        contract: Some(contract()),
        id: ACTUATOR.into(),
        required_ports: vec![CONTROL_PORT.into()],
        transitions: vec![RESTART.into(), STATUS.into()],
        reads: vec![STATUS.into()],
    };
    let probe = ComponentDescriptor {
        contract: None,
        id: PROBE.into(),
        required_ports: vec![PROBE_PORT.into()],
        transitions: vec![OBSERVE.into()],
        reads: Vec::new(),
    };
    CompositionDescriptor::new("unknown-outcomes", policies)
        .with_parts(actuator, vec![fake(ACTUATOR, CONTROL_PORT)])
        .with_parts(probe, vec![fake(PROBE, PROBE_PORT)])
}

pub fn local(restart_limit: Option<u64>) -> LocalTransitionMonitor {
    let policies = policies(restart_limit);
    LocalTransitionMonitor::new(&composition(&policies), policies).expect("composition is valid")
}

/// A directory for one test's store, under the system's temporary directory and empty.
pub fn store_path(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "velocity-unknown-outcomes-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&path);
    path
}

/// Opens the store-backed monitor at `path`, selecting the composition the first time.
pub fn stored(path: &Path, restart_limit: Option<u64>) -> StoreTransitionMonitor {
    let policies = policies(restart_limit);
    let store = Store::open(path).expect("open store");
    if store
        .read_ref("composition/current")
        .expect("read ref")
        .is_none()
    {
        composition(&policies)
            .select(&store, None)
            .expect("select composition");
    }
    StoreTransitionMonitor::open(path, policies).expect("open monitor")
}

/// What both monitors offer for looking at a ledger, so one test body covers both.
pub trait Ledger: TransitionMonitor {
    fn unresolved_in(&self, component: &str) -> Option<Unresolved>;
    fn recorded(&self) -> &[Event];
    fn state_of(&self, component: &str) -> Result<Option<&str>, Denial>;
}

impl Ledger for LocalTransitionMonitor {
    fn unresolved_in(&self, component: &str) -> Option<Unresolved> {
        self.unresolved(component)
    }
    fn recorded(&self) -> &[Event] {
        self.events()
    }
    fn state_of(&self, component: &str) -> Result<Option<&str>, Denial> {
        self.component_state(component)
    }
}

impl Ledger for StoreTransitionMonitor {
    fn unresolved_in(&self, component: &str) -> Option<Unresolved> {
        self.unresolved(component)
    }
    fn recorded(&self) -> &[Event] {
        self.events()
    }
    fn state_of(&self, component: &str) -> Result<Option<&str>, Denial> {
        self.component_state(component)
    }
}

pub fn session() -> Session {
    Session::new("remediation", "unknown-outcomes@1")
}

pub type Called = Result<TransitionReceipt<String>, TransitionError>;

fn answered(answer: Answer, done: &str) -> Result<String, PortFailure> {
    match answer {
        Answer::Done => Ok(done.to_owned()),
        Answer::Lost => Err(PortFailure::Unknown(
            "reply lost after the request was sent".into(),
        )),
    }
}

pub fn restart(
    monitor: &mut impl TransitionMonitor,
    world: &World,
    invocation: &Invocation,
    answer: Answer,
) -> Called {
    monitor.around(&spec(RESTART), invocation, &SERVICE, || {
        World::count(&world.restarts);
        answered(answer, "restarted")
    })
}

pub fn status(
    monitor: &mut impl TransitionMonitor,
    world: &World,
    invocation: &Invocation,
    answer: Answer,
) -> Called {
    monitor.around(&spec(STATUS), invocation, &SERVICE, || {
        World::count(&world.status_reads);
        answered(answer, "running")
    })
}

pub fn observe(
    monitor: &mut impl TransitionMonitor,
    world: &World,
    invocation: &Invocation,
    answer: Answer,
) -> Called {
    monitor.around(&spec(OBSERVE), invocation, &SERVICE, || {
        World::count(&world.observations);
        answered(answer, "healthy")
    })
}

pub fn denial(called: Called) -> Denial {
    match called {
        Err(TransitionError::Denied { reason, .. }) => reason,
        other => panic!("expected a denial, got {other:?}"),
    }
}

/// A restart whose reply is lost: one effect, an unknown receipt, an unresolved actuator.
pub fn lose_a_restart(
    monitor: &mut impl TransitionMonitor,
    world: &World,
    session: &mut Session,
) -> (Invocation, TransitionError) {
    let invocation = session.invocation(monitor, "restart");
    let error = restart(monitor, world, &invocation, Answer::Lost)
        .expect_err("a lost reply is not a success");
    assert!(matches!(error, TransitionError::Unknown { .. }));
    (invocation, error)
}

/// Everything about a ledger that reading it must leave alone.
pub fn snapshot(monitor: &impl Ledger) -> (Checkpoint, u64, Vec<Event>) {
    (
        monitor.checkpoint(),
        monitor.state_version(),
        monitor.recorded().to_vec(),
    )
}
