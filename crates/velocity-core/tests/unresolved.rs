//! `unresolved` names the transition whose unknown outcome left a component waiting for
//! reconciliation, on both monitors, and changes nothing by doing so.

mod fixture;

use std::future::Future;
use std::task::{Context, Poll, Waker};

use fixture::*;
use velocity_core::{
    Acceptance, AsyncTransitionMonitor, Denial, LocalTransitionMonitor, Outcome, PortFailure,
    StoreTransitionMonitor, TransitionError, TransitionMonitor,
};

/// The body shared by both monitors: what is identified, and that later calls do not move it.
fn the_original_unknown_is_identified(monitor: &mut impl Ledger) {
    let world = World::default();
    let mut session = session();
    assert_eq!(monitor.unresolved_in(ACTUATOR), None);

    let (invocation, error) = lose_a_restart(monitor, &world, &mut session);
    let found = monitor.unresolved_in(ACTUATOR).expect("unresolved");
    assert_eq!(found.component, ACTUATOR);
    assert_eq!(Some(&found.receipt), error.evidence());
    assert_eq!(found.event, monitor.recorded()[0]);
    assert!(matches!(found.event.outcome, Outcome::Unknown { .. }));
    assert_eq!(
        found.event.request.idempotency_key,
        invocation.idempotency_key
    );
    assert_eq!(found.event.request.transition, RESTART);

    // Looking is not an event, and looking twice finds the same thing.
    let before = snapshot(monitor);
    assert_eq!(monitor.unresolved_in(ACTUATOR), Some(found.clone()));
    assert_eq!(snapshot(monitor), before);

    // An exact redelivery is given the receipt `unresolved` names, and runs nothing.
    let again = restart(monitor, &world, &invocation, Answer::Done).expect_err("still unknown");
    assert_eq!(again.evidence(), Some(&found.receipt));
    assert_eq!(snapshot(monitor), before);

    // A fresh action and an ordinary read are denied, and the denials are not mistaken for it.
    let fresh = session.invocation(monitor, "restart-again");
    assert_eq!(
        denial(restart(monitor, &world, &fresh, Answer::Done)),
        Denial::ReconciliationRequired
    );
    let read = session.invocation(monitor, "status");
    assert_eq!(
        denial(status(monitor, &world, &read, Answer::Done)),
        Denial::ReconciliationRequired
    );

    // A healthy answer from an independent probe is evidence. It clears nothing.
    let probe = session.invocation(monitor, "observe");
    assert_eq!(
        observe(monitor, &world, &probe, Answer::Done)
            .expect("the probe is another component")
            .output,
        "healthy"
    );
    assert_eq!(monitor.unresolved_in(ACTUATOR), Some(found));
    assert_eq!(
        monitor.state_of(ACTUATOR),
        Err(Denial::ReconciliationRequired)
    );
    let read = session.invocation(monitor, "status-after-probe");
    assert_eq!(
        denial(status(monitor, &world, &read, Answer::Done)),
        Denial::ReconciliationRequired
    );
    assert_eq!(monitor.unresolved_in(PROBE), None);
    assert_eq!(world.effects(), (1, 0, 1));
}

#[test]
fn the_local_monitor_identifies_the_original_unknown() {
    the_original_unknown_is_identified(&mut local(None));
}

#[test]
fn the_store_monitor_identifies_the_original_unknown() {
    let path = store_path("identify");
    the_original_unknown_is_identified(&mut stored(&path, None));
    let _ = std::fs::remove_dir_all(path);
}

#[test]
fn nothing_is_unresolved_while_every_state_is_known() {
    let mut monitor = local(None);
    let world = World::default();
    let mut session = session();
    for component in [ACTUATOR, PROBE, "Nobody"] {
        assert_eq!(monitor.unresolved(component), None);
    }
    // An unknown read and an unknown call on a component with no contract change no state.
    let read = session.invocation(&monitor, "status");
    assert!(matches!(
        status(&mut monitor, &world, &read, Answer::Lost),
        Err(TransitionError::Unknown { .. })
    ));
    let probe = session.invocation(&monitor, "observe");
    assert!(matches!(
        observe(&mut monitor, &world, &probe, Answer::Lost),
        Err(TransitionError::Unknown { .. })
    ));
    let applied = session.invocation(&monitor, "restart");
    restart(&mut monitor, &world, &applied, Answer::Done).expect("applied");
    for component in [ACTUATOR, PROBE] {
        assert_eq!(monitor.unresolved(component), None);
    }
    assert_eq!(monitor.component_state(ACTUATOR), Ok(Some("Restarted")));
}

#[test]
fn an_earlier_unknown_read_is_not_taken_for_the_unresolved_action() {
    let mut monitor = local(None);
    let world = World::default();
    let mut session = session();
    let read = session.invocation(&monitor, "status");
    status(&mut monitor, &world, &read, Answer::Lost).expect_err("unknown read");
    let (_, error) = lose_a_restart(&mut monitor, &world, &mut session);
    let found = monitor.unresolved(ACTUATOR).expect("unresolved");
    assert_eq!(found.event.request.transition, RESTART);
    assert_eq!(Some(&found.receipt), error.evidence());
    assert_eq!(found.receipt.sequence, 2);
}

#[test]
fn the_receipt_carries_the_state_version_the_action_was_asked_at() {
    let mut monitor = local(None);
    let world = World::default();
    let mut session = session();
    for action in ["first", "second"] {
        let invocation = session.invocation(&monitor, action);
        restart(&mut monitor, &world, &invocation, Answer::Done).expect("applied");
    }
    let (_, error) = lose_a_restart(&mut monitor, &world, &mut session);
    // The probe advances the version afterwards; the receipt keeps the version of its time.
    let probe = session.invocation(&monitor, "observe");
    observe(&mut monitor, &world, &probe, Answer::Done).expect("applied");
    let found = monitor.unresolved(ACTUATOR).expect("unresolved");
    assert_eq!(found.receipt.state_version, 2);
    assert_eq!(monitor.state_version(), 3);
    assert_eq!(Some(&found.receipt), error.evidence());
}

/// Both monitors with a budget of one restart: the budget is what a fresh restart is told,
/// and the unresolved action is still the one identified.
fn a_spent_budget_does_not_hide_the_unknown(monitor: &mut impl Ledger) {
    let world = World::default();
    let mut session = session();
    let (invocation, error) = lose_a_restart(monitor, &world, &mut session);
    let fresh = session.invocation(monitor, "restart-again");
    assert_eq!(
        denial(restart(monitor, &world, &fresh, Answer::Done)),
        Denial::Budget
    );
    let found = monitor.unresolved_in(ACTUATOR).expect("unresolved");
    assert_eq!(Some(&found.receipt), error.evidence());
    assert_eq!(found.receipt.sequence, 1);
    // The charge was made once and a redelivery makes no other.
    let again = restart(monitor, &world, &invocation, Answer::Done).expect_err("still unknown");
    assert_eq!(again.evidence(), Some(&found.receipt));
    assert_eq!(world.effects(), (1, 0, 0));
}

#[test]
fn a_spent_budget_does_not_hide_the_unknown_on_the_local_monitor() {
    a_spent_budget_does_not_hide_the_unknown(&mut local(Some(1)));
}

#[test]
fn a_spent_budget_does_not_hide_the_unknown_on_the_store_monitor() {
    let path = store_path("budget");
    a_spent_budget_does_not_hide_the_unknown(&mut stored(&path, Some(1)));
    let _ = std::fs::remove_dir_all(path);
}

#[test]
fn an_interrupted_async_action_is_identified() {
    let mut monitor = local(None);
    let mut session = session();
    let invocation = session.invocation(&monitor, "restart");
    {
        let restart = spec(RESTART);
        let call = monitor.around_async(&restart, &invocation, &SERVICE, async {
            std::future::pending::<()>().await;
            Ok::<String, PortFailure>("restarted".into())
        });
        let mut call = std::pin::pin!(call);
        let mut context = Context::from_waker(Waker::noop());
        assert!(matches!(call.as_mut().poll(&mut context), Poll::Pending));
    }
    let found = monitor.unresolved(ACTUATOR).expect("unresolved");
    assert_eq!(
        found.event.request.idempotency_key,
        invocation.idempotency_key
    );
    assert_eq!(found.event, monitor.events()[0]);
}

#[test]
fn the_unknown_is_identified_again_after_the_store_is_reopened() {
    let path = store_path("reopen");
    let world = World::default();
    let mut session = session();
    let mut monitor = stored(&path, Some(1));
    let (invocation, error) = lose_a_restart(&mut monitor, &world, &mut session);
    let found = monitor.unresolved(ACTUATOR).expect("unresolved");
    let head = |path: &std::path::Path| {
        velocity_store::Store::open(path)
            .expect("open store")
            .read_ref("monitor-head")
            .expect("read ref")
    };
    let committed = head(&path);
    drop(monitor);

    let mut monitor = stored(&path, Some(1));
    assert_eq!(monitor.unresolved(ACTUATOR), Some(found.clone()));
    assert_eq!(Some(&found.receipt), error.evidence());
    // Reading wrote nothing to the store.
    assert_eq!(head(&path), committed);
    monitor.verify_store().expect("the store is whole");

    // After the reopen the redelivery, the budget, the read and the probe stand as before.
    let again =
        restart(&mut monitor, &world, &invocation, Answer::Done).expect_err("still unknown");
    assert_eq!(again.evidence(), Some(&found.receipt));
    assert_eq!(head(&path), committed);
    let fresh = session.invocation(&monitor, "restart-again");
    assert_eq!(
        denial(restart(&mut monitor, &world, &fresh, Answer::Done)),
        Denial::Budget
    );
    let read = session.invocation(&monitor, "status");
    assert_eq!(
        denial(status(&mut monitor, &world, &read, Answer::Done)),
        Denial::ReconciliationRequired
    );
    let probe = session.invocation(&monitor, "observe");
    observe(&mut monitor, &world, &probe, Answer::Done).expect("the probe is independent");
    drop(monitor);

    let monitor = stored(&path, Some(1));
    assert_eq!(monitor.unresolved(ACTUATOR), Some(found));
    assert_eq!(
        monitor.component_state(ACTUATOR),
        Err(Denial::ReconciliationRequired)
    );
    assert_eq!(world.effects(), (1, 0, 1));
    let _ = std::fs::remove_dir_all(path);
}

#[test]
fn the_unknown_is_still_identified_after_the_ledger_is_carried_forward() {
    let path = store_path("carried");
    let world = World::default();
    let mut session = session();
    let mut monitor = stored(&path, Some(1));
    let (_, error) = lose_a_restart(&mut monitor, &world, &mut session);
    let found = monitor.unresolved(ACTUATOR).expect("unresolved");
    drop(monitor);

    // A person accepts a wider budget and names no state, so the actuator stays unresolved.
    let wider = policies(Some(5));
    assert!(StoreTransitionMonitor::open(&path, wider.clone()).is_err());
    let acceptance = Acceptance {
        by: "a person".into(),
        reason: "a wider restart budget".into(),
        states: Default::default(),
    };
    let carried = StoreTransitionMonitor::carry_forward(&path, wider.clone(), &acceptance)
        .expect("carried forward");
    assert_eq!(carried.change.unresolved, [ACTUATOR]);

    let mut monitor = StoreTransitionMonitor::open(&path, wider).expect("open");
    assert_eq!(monitor.unresolved(ACTUATOR), Some(found));
    assert_eq!(
        monitor.unresolved(ACTUATOR).map(|found| found.receipt),
        error.evidence().cloned()
    );
    // The wider budget does not let the restart through: the state is still not known.
    let fresh = session.invocation(&monitor, "restart-again");
    assert_eq!(
        denial(restart(&mut monitor, &world, &fresh, Answer::Done)),
        Denial::ReconciliationRequired
    );
    assert_eq!(world.effects(), (1, 0, 0));
    let _ = std::fs::remove_dir_all(path);
}

/// A second local monitor knows nothing of the first: the lookup reads one ledger.
#[test]
fn a_new_ledger_has_nothing_unresolved() {
    let world = World::default();
    let mut session = session();
    let mut first = local(None);
    lose_a_restart(&mut first, &world, &mut session);
    assert!(first.unresolved(ACTUATOR).is_some());
    let second: LocalTransitionMonitor = local(None);
    assert_eq!(second.unresolved(ACTUATOR), None);
}
