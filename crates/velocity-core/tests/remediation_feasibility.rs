//! Feasibility experiment for the service-remediation workflow.
//!
//! What the monitor does today, through its public API only, once a stateful action settles
//! as unknown: an exact redelivery, a fresh action, a read on the same component, an
//! observation on another component, and a guard that names the unresolved component. Every
//! test counts what the synthetic service was actually asked to do, so a decision is checked
//! against its effect and not only against its receipt.
//!
//! Nothing here resolves an unknown. There is no public operation that does.

use std::cell::Cell;
use std::future::Future;
use std::task::{Context, Poll, Waker};

use velocity_core::{
    AsyncTransitionMonitor, BindingDescriptor, BindingMode, ComponentDescriptor,
    CompositionDescriptor, Contract, Denial, DispatchMode, Guard, Invocation, Lifecycle,
    LocalTransitionMonitor, Outcome, Policy, PortFailure, Rule, Session, ThreadSafety,
    TransitionError, TransitionMonitor, TransitionReceipt, TransitionSpec,
};

const ACTUATOR: &str = "Actuator";
const PROBE: &str = "Probe";
const DESK: &str = "Desk";

const CONTROL_PORT: &str = "service.control";
const PROBE_PORT: &str = "service.probe";
const DESK_PORT: &str = "incident.desk";

const RESTART: &str = "service.restart.v1";
const STATUS: &str = "service.status.v1";
const OBSERVE: &str = "probe.observe.v1";
const CLOSE: &str = "incident.close.v1";
const ESCALATE: &str = "incident.escalate.v1";

const SERVICE: &str = "api";

/// What the synthetic service and desk were actually asked to do. A count moves only inside a
/// join point, so it is the effect and not the monitor's account of it.
#[derive(Default)]
struct World {
    restarts: Cell<u32>,
    status_reads: Cell<u32>,
    observations: Cell<u32>,
    closes: Cell<u32>,
    escalations: Cell<u32>,
}

impl World {
    fn count(cell: &Cell<u32>) {
        cell.set(cell.get() + 1);
    }
}

/// How the synthetic actuator answers a restart it has carried out.
#[derive(Clone, Copy)]
enum Answer {
    Done,
    /// The request was sent and the reply was lost.
    Lost,
}

fn spec(id: &'static str) -> TransitionSpec {
    let (component, port, policy) = match id {
        RESTART => (ACTUATOR, CONTROL_PORT, "service.restart"),
        STATUS => (ACTUATOR, CONTROL_PORT, "service.status"),
        OBSERVE => (PROBE, PROBE_PORT, "probe.observe"),
        CLOSE => (DESK, DESK_PORT, "incident.close"),
        ESCALATE => (DESK, DESK_PORT, "incident.escalate"),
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

fn policies(restart_limit: Option<u64>) -> Vec<Policy> {
    [RESTART, STATUS, OBSERVE, CLOSE, ESCALATE]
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

/// An actuator with a state contract and a read, a stateless probe on a port of its own, and
/// a desk whose close is guarded on the actuator's state.
fn composition(policies: &[Policy]) -> CompositionDescriptor {
    let actuator = ComponentDescriptor {
        contract: Some(Contract {
            states: vec!["Idle".into(), "Restarted".into()],
            initial: "Idle".into(),
            terminal: Vec::new(),
            rules: vec![Rule {
                transition: RESTART.into(),
                from: vec!["Idle".into(), "Restarted".into()],
                to: "Restarted".into(),
            }],
        }),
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
    let desk = ComponentDescriptor {
        contract: None,
        id: DESK.into(),
        required_ports: vec![DESK_PORT.into()],
        transitions: vec![CLOSE.into(), ESCALATE.into()],
        reads: Vec::new(),
    };
    CompositionDescriptor::new("remediation-feasibility", policies)
        .with_parts(actuator, vec![fake(ACTUATOR, CONTROL_PORT)])
        .with_parts(probe, vec![fake(PROBE, PROBE_PORT)])
        .with_parts(desk, vec![fake(DESK, DESK_PORT)])
        .guard(Guard::on(CLOSE).while_in(ACTUATOR, ["Restarted"]))
}

fn monitor_with(restart_limit: Option<u64>) -> LocalTransitionMonitor {
    let policies = policies(restart_limit);
    LocalTransitionMonitor::new(&composition(&policies), policies).expect("composition is valid")
}

fn monitor() -> LocalTransitionMonitor {
    monitor_with(None)
}

fn session() -> Session {
    Session::new("remediation", "feasibility@1")
}

type Called = Result<TransitionReceipt<String>, TransitionError>;

fn restart(
    monitor: &mut LocalTransitionMonitor,
    world: &World,
    invocation: &Invocation,
    service: &str,
    answer: Answer,
) -> Called {
    monitor.around(&spec(RESTART), invocation, &service, || {
        World::count(&world.restarts);
        match answer {
            Answer::Done => Ok("restarted".to_owned()),
            Answer::Lost => Err(PortFailure::Unknown(
                "reply lost after the request was sent".into(),
            )),
        }
    })
}

fn status(monitor: &mut LocalTransitionMonitor, world: &World, invocation: &Invocation) -> Called {
    monitor.around(&spec(STATUS), invocation, &SERVICE, || {
        World::count(&world.status_reads);
        Ok::<_, PortFailure>("running".to_owned())
    })
}

fn observe(monitor: &mut LocalTransitionMonitor, world: &World, invocation: &Invocation) -> Called {
    monitor.around(&spec(OBSERVE), invocation, &SERVICE, || {
        World::count(&world.observations);
        Ok::<_, PortFailure>("healthy".to_owned())
    })
}

fn close(monitor: &mut LocalTransitionMonitor, world: &World, invocation: &Invocation) -> Called {
    monitor.around(&spec(CLOSE), invocation, &SERVICE, || {
        World::count(&world.closes);
        Ok::<_, PortFailure>("closed".to_owned())
    })
}

fn escalate(
    monitor: &mut LocalTransitionMonitor,
    world: &World,
    invocation: &Invocation,
) -> Called {
    monitor.around(&spec(ESCALATE), invocation, &SERVICE, || {
        World::count(&world.escalations);
        Ok::<_, PortFailure>("paged".to_owned())
    })
}

fn denial(called: Called) -> Denial {
    match called {
        Err(TransitionError::Denied { reason, .. }) => reason,
        other => panic!("expected a denial, got {other:?}"),
    }
}

/// Each recorded decision as `transition outcome`, in order.
fn ledger(monitor: &LocalTransitionMonitor) -> Vec<String> {
    monitor
        .events()
        .iter()
        .map(|event| {
            let outcome = match &event.outcome {
                Outcome::Applied { .. } => "applied",
                Outcome::Rejected { .. } => "rejected",
                Outcome::Denied { .. } => "denied",
                Outcome::Unknown { .. } => "unknown",
                Outcome::Interrupted { .. } => "interrupted",
            };
            format!("{} {outcome}", event.request.transition)
        })
        .collect()
}

/// A restart whose reply is lost: one effect, an unknown receipt, an unresolved actuator.
fn lose_a_restart(
    monitor: &mut LocalTransitionMonitor,
    world: &World,
    session: &mut Session,
) -> (Invocation, TransitionError) {
    let invocation = session.invocation(monitor, "restart");
    let error = restart(monitor, world, &invocation, SERVICE, Answer::Lost)
        .expect_err("a lost reply is not a success");
    (invocation, error)
}

#[test]
fn an_unknown_action_runs_once_and_leaves_the_component_unresolved() {
    let (mut monitor, world, mut session) = (monitor(), World::default(), session());
    assert_eq!(monitor.component_state(ACTUATOR), Ok(Some("Idle")));

    let (_, error) = lose_a_restart(&mut monitor, &world, &mut session);

    assert!(matches!(error, TransitionError::Unknown { .. }));
    assert_eq!(world.restarts.get(), 1, "the effect may have happened once");
    assert_eq!(
        monitor.component_state(ACTUATOR),
        Err(Denial::ReconciliationRequired)
    );
    // Only an applied change advances the version, so a call prepared before is not stale.
    assert_eq!(monitor.state_version(), 0);
    assert_eq!(ledger(&monitor), ["service.restart.v1 unknown"]);
}

#[test]
fn an_exact_redelivery_returns_the_recorded_unknown_and_runs_nothing() {
    let (mut monitor, world, mut session) = (monitor(), World::default(), session());
    let (invocation, first) = lose_a_restart(&mut monitor, &world, &mut session);
    let before = monitor.checkpoint();

    // The binding would now succeed. The monitor must not ask it.
    let again = restart(&mut monitor, &world, &invocation, SERVICE, Answer::Done)
        .expect_err("the recorded outcome is returned");

    assert_eq!(again, first, "same outcome, same receipt");
    assert_eq!(world.restarts.get(), 1);
    assert_eq!(monitor.checkpoint(), before, "a redelivery records nothing");

    // The same key with another input is a different request under an old name.
    let other = restart(&mut monitor, &world, &invocation, "billing", Answer::Done);
    assert_eq!(denial(other), Denial::IdempotencyConflict);
    assert_eq!(world.restarts.get(), 1);
}

#[test]
fn a_fresh_action_on_the_unresolved_component_is_denied_before_the_binding() {
    let (mut monitor, world, mut session) = (monitor(), World::default(), session());
    lose_a_restart(&mut monitor, &world, &mut session);

    let fresh = session.invocation(&monitor, "restart");
    let second = restart(&mut monitor, &world, &fresh, SERVICE, Answer::Done);

    assert_eq!(denial(second), Denial::ReconciliationRequired);
    assert_eq!(world.restarts.get(), 1, "no automatic second action");
}

#[test]
fn a_read_on_the_unresolved_component_is_denied() {
    let (mut monitor, world, mut session) = (monitor(), World::default(), session());

    // Before the unknown, the read runs in any state and changes nothing.
    let invocation = session.invocation(&monitor, "status");
    let read = status(&mut monitor, &world, &invocation).expect("a read is allowed");
    assert_eq!(read.output, "running");
    assert_eq!(monitor.state_version(), 0);

    lose_a_restart(&mut monitor, &world, &mut session);

    let invocation = session.invocation(&monitor, "status");
    let blocked = status(&mut monitor, &world, &invocation);
    assert_eq!(denial(blocked), Denial::ReconciliationRequired);
    assert_eq!(
        world.status_reads.get(),
        1,
        "the second read never reached the binding"
    );
}

#[test]
fn an_independent_observation_is_allowed_and_resumes_nothing() {
    let (mut monitor, world, mut session) = (monitor(), World::default(), session());
    lose_a_restart(&mut monitor, &world, &mut session);

    let invocation = session.invocation(&monitor, "observe");
    let seen = observe(&mut monitor, &world, &invocation).expect("another component is free");
    assert_eq!(seen.output, "healthy");
    assert_eq!(world.observations.get(), 1);

    // A healthy observation is evidence. It is not permission: the actuator is still
    // unresolved, and the next action is still denied.
    assert_eq!(
        monitor.component_state(ACTUATOR),
        Err(Denial::ReconciliationRequired)
    );
    let fresh = session.invocation(&monitor, "restart");
    let second = restart(&mut monitor, &world, &fresh, SERVICE, Answer::Done);
    assert_eq!(denial(second), Denial::ReconciliationRequired);
    assert_eq!(world.restarts.get(), 1);

    assert_eq!(
        ledger(&monitor),
        [
            "service.restart.v1 unknown",
            "probe.observe.v1 applied",
            "service.restart.v1 denied",
        ]
    );
    monitor
        .verify(&monitor.checkpoint())
        .expect("the chain holds with an unknown on it");
}

#[test]
fn a_guard_that_names_the_unresolved_component_is_not_met() {
    let (mut monitor, world, mut session) = (monitor(), World::default(), session());

    let invocation = session.invocation(&monitor, "close");
    match denial(close(&mut monitor, &world, &invocation)) {
        Denial::GuardNotMet { found, .. } => assert_eq!(found, "Actuator is Idle"),
        other => panic!("expected an unmet guard, got {other:?}"),
    }

    lose_a_restart(&mut monitor, &world, &mut session);

    let invocation = session.invocation(&monitor, "close");
    match denial(close(&mut monitor, &world, &invocation)) {
        Denial::GuardNotMet { guard, found } => {
            assert_eq!(guard, "incident.close.v1 while Actuator in [Restarted]");
            assert_eq!(found, "Actuator is not known");
        }
        other => panic!("expected an unmet guard, got {other:?}"),
    }
    assert_eq!(world.closes.get(), 0, "nothing was reported as done");

    // The unguarded way out stays open: a person can still be told.
    let invocation = session.invocation(&monitor, "escalate");
    let paged = escalate(&mut monitor, &world, &invocation).expect("escalation is not guarded");
    assert_eq!(paged.output, "paged");
    assert_eq!(world.escalations.get(), 1);
}

#[test]
fn the_guard_is_met_once_the_action_is_known_to_have_applied() {
    let (mut monitor, world, mut session) = (monitor(), World::default(), session());

    let invocation = session.invocation(&monitor, "restart");
    restart(&mut monitor, &world, &invocation, SERVICE, Answer::Done).expect("restart applies");
    assert_eq!(monitor.component_state(ACTUATOR), Ok(Some("Restarted")));

    let invocation = session.invocation(&monitor, "close");
    close(&mut monitor, &world, &invocation).expect("the guard is met");
    assert_eq!((world.restarts.get(), world.closes.get()), (1, 1));
}

#[test]
fn a_spent_budget_is_reported_before_the_unresolved_state() {
    let (mut monitor, world, mut session) = (monitor_with(Some(1)), World::default(), session());
    lose_a_restart(&mut monitor, &world, &mut session);

    // The unknown call kept its charge, and policy is checked before state. A driver that
    // reads only the denial would see an exhausted budget and miss the unresolved effect.
    let fresh = session.invocation(&monitor, "restart");
    let second = restart(&mut monitor, &world, &fresh, SERVICE, Answer::Done);
    assert_eq!(denial(second), Denial::Budget);
    assert_eq!(
        monitor.component_state(ACTUATOR),
        Err(Denial::ReconciliationRequired)
    );
    assert_eq!(world.restarts.get(), 1);
}

#[test]
fn an_interrupted_async_action_is_recorded_as_unknown() {
    let (mut monitor, world, mut session) = (monitor(), World::default(), session());
    let invocation = session.invocation(&monitor, "restart");
    let restart_spec = spec(RESTART);

    {
        // The request is sent, then the reply never arrives and the caller gives up.
        let call = monitor.around_async(&restart_spec, &invocation, &SERVICE, async {
            World::count(&world.restarts);
            std::future::pending::<Result<String, PortFailure>>().await
        });
        let mut call = std::pin::pin!(call);
        let mut context = Context::from_waker(Waker::noop());
        assert!(matches!(call.as_mut().poll(&mut context), Poll::Pending));
    }

    assert_eq!(world.restarts.get(), 1);
    assert_eq!(ledger(&monitor), ["service.restart.v1 unknown"]);
    assert_eq!(
        monitor.component_state(ACTUATOR),
        Err(Denial::ReconciliationRequired)
    );

    // Redelivered, it answers from the record.
    let again = restart(&mut monitor, &world, &invocation, SERVICE, Answer::Done);
    assert!(matches!(again, Err(TransitionError::Unknown { .. })));
    assert_eq!(world.restarts.get(), 1);
}

#[test]
fn a_new_ledger_forgets_the_unknown_instead_of_resolving_it() {
    let (mut first, world, mut session) = (monitor(), World::default(), session());
    lose_a_restart(&mut first, &world, &mut session);

    // The only way to act again through the public API is a monitor with no history. It has
    // no record of the unknown, so it lets the same effect happen a second time.
    let mut second = monitor();
    let invocation = session.invocation(&second, "restart");
    restart(&mut second, &world, &invocation, SERVICE, Answer::Done)
        .expect("a ledger with no history allows it");
    assert_eq!(world.restarts.get(), 2, "the action was repeated");

    // The first ledger is unchanged and still says so.
    assert_eq!(
        first.component_state(ACTUATOR),
        Err(Denial::ReconciliationRequired)
    );
    assert_eq!(ledger(&first), ["service.restart.v1 unknown"]);
}
