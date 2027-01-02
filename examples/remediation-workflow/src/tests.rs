use super::{Call::*, drivers::*, *};
use velocity::Outcome;

const DRIVERS: [fn(&mut Host) -> End; 3] = [handwritten, contract, reducer];

fn compare(
    readings: &[bool],
    actions: &[Action],
    setup: impl Fn(&mut Host),
    end: End,
    calls: &[Call],
    effects: usize,
) {
    let mut baseline = None;
    for run in DRIVERS {
        let mut h = Host::new(readings, actions);
        setup(&mut h);
        assert_eq!(run(&mut h), end);
        assert_eq!(h.world.borrow().calls, calls);
        assert_eq!(h.world.borrow().effects, effects);
        h.monitor.verify(&h.monitor.checkpoint()).unwrap();
        let records = h.monitor.events();
        if end == End::Suspended {
            // No inference from the next denial. There must be no next call.
            let last = records.last().unwrap();
            assert_eq!(last.request.transition, RESTART);
            assert!(matches!(last.outcome, Outcome::Unknown { .. }));
            assert_eq!(h.events.last(), Some(&(Restart, Reply::Unknown)));
            assert_eq!(records.len(), calls.len());
            assert_eq!(h.world.borrow().readings.front(), Some(&true));
        }
        let mut route = Route::Request(Observe);
        let mut attempts = 0;
        for &(call, reply) in &h.events {
            assert_eq!(route, Route::Request(call));
            attempts += usize::from(call == Restart);
            assert!(attempts <= ATTEMPTS);
            route = advance(call, reply, attempts);
        }
        assert_eq!(route, Route::Stop(end));
        let history = (h.events, records.to_vec());
        assert_eq!(baseline.get_or_insert_with(|| history.clone()), &history);
    }
}

#[test]
fn lost_first_acknowledgement_stops_immediately() {
    compare(
        &[false, true],
        &[Action::Lost],
        |_| {},
        End::Suspended,
        &[Observe, Restart],
        1,
    );
}
#[test]
fn lost_last_acknowledgement_wins_over_budget_and_cancellation() {
    for cancel in [None, Some(6)] {
        compare(
            &[false, false, false, true],
            &[Action::Done, Action::Lost],
            |h| h.cancel_at = cancel,
            End::Suspended,
            &[Observe, Restart, Settle, Verify, Observe, Restart],
            2,
        );
    }
}
#[test]
fn happy_paths() {
    compare(&[true], &[], |_| {}, End::Healthy, &[Observe], 0);
    compare(
        &[false, true],
        &[Action::Done],
        |_| {},
        End::Remediated,
        &[Observe, Restart, Settle, Verify],
        1,
    );
}
#[test]
fn rejected_action_requires_a_fresh_observation() {
    compare(
        &[false, true],
        &[Action::Rejected],
        |_| {},
        End::Healthy,
        &[Observe, Restart, Observe],
        0,
    );
    compare(
        &[false, false, true],
        &[Action::Rejected, Action::Done],
        |_| {},
        End::Remediated,
        &[Observe, Restart, Observe, Restart, Settle, Verify],
        1,
    );
}
#[test]
fn no_progress_escalates_once() {
    compare(
        &[false; 4],
        &[Action::Done; 2],
        |_| {},
        End::Escalated,
        &[
            Observe, Restart, Settle, Verify, Observe, Restart, Settle, Verify, Escalate,
        ],
        2,
    );
}
#[test]
fn denial_never_reaches_actuator() {
    compare(
        &[false],
        &[],
        |h| h.authorize = false,
        End::Escalated,
        &[Observe, Escalate],
        0,
    );
    compare(
        &[false],
        &[],
        |h| {
            h.authorize = false;
            h.world.borrow_mut().fail_notification = true
        },
        End::Failed,
        &[Observe, Escalate],
        0,
    );
}
#[test]
fn missing_observations_do_not_establish_health() {
    compare(&[], &[], |_| {}, End::Failed, &[Observe], 0);
    compare(
        &[false],
        &[Action::Done],
        |_| {},
        End::Escalated,
        &[Observe, Restart, Settle, Verify, Escalate],
        1,
    );
}
#[test]
fn cancellation_blocks_new_dispatch() {
    let sequence = [Observe, Restart, Settle, Verify];
    for i in 0..sequence.len() {
        compare(
            &[false, true],
            &[Action::Done],
            |h| h.cancel_at = Some(i),
            End::Cancelled,
            &sequence[..i],
            usize::from(i >= 2),
        );
    }
}
