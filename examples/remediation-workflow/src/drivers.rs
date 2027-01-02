use super::{Call::*, *};

fn notify(h: &mut Host) -> End {
    match h.call(Escalate) {
        Reply::Done => End::Escalated,
        Reply::Cancelled => End::Cancelled,
        Reply::Unknown => End::Suspended,
        _ => End::Failed,
    }
}

pub(super) fn handwritten(h: &mut Host) -> End {
    for _ in 0..ATTEMPTS {
        match h.call(Observe) {
            Reply::Health(true) => return End::Healthy,
            Reply::Health(false) => (),
            Reply::Cancelled => return End::Cancelled,
            _ => return End::Failed,
        }
        match h.call(Restart) {
            Reply::Unknown => return End::Suspended,
            Reply::Denied => return notify(h),
            Reply::Rejected => continue,
            Reply::Cancelled => return End::Cancelled,
            Reply::Done => (),
            Reply::Health(_) => unreachable!(),
        }
        match h.call(Settle) {
            Reply::Done => (),
            Reply::Cancelled => return End::Cancelled,
            Reply::Unknown => return End::Suspended,
            _ => return notify(h),
        }
        match h.call(Verify) {
            Reply::Health(true) => return End::Remediated,
            Reply::Health(false) => (),
            Reply::Cancelled => return End::Cancelled,
            _ => return notify(h),
        }
    }
    notify(h)
}

// Only inspect phase after a known applied action. The monitor has no
// application state for a lost acknowledgement.
pub(super) fn contract(h: &mut Host) -> End {
    let mut remaining = ATTEMPTS;
    let mut next = Observe;
    loop {
        let reply = h.call(next);
        next = match (next, reply) {
            (_, Reply::Unknown) => return End::Suspended,
            (_, Reply::Cancelled) => return End::Cancelled,
            (Observe, Reply::Health(true)) => return End::Healthy,
            (Observe, Reply::Health(false)) => {
                remaining -= 1;
                Restart
            }
            (Observe, _) => return End::Failed,
            (Restart | Settle, Reply::Done) => match h.monitor.component_state("Actuator") {
                Ok(Some("Restarted")) => Settle,
                Ok(Some("Settled")) => Verify,
                _ => return End::Failed,
            },
            (Verify, Reply::Health(true)) => return End::Remediated,
            (Restart, Reply::Rejected) | (Verify, Reply::Health(false)) if remaining > 0 => Observe,
            _ => return notify(h),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Route {
    Request(Call),
    Stop(End),
}
use Route::*;

// Pure decision function. No monitor access, so a later denial cannot
// substitute for the result of the action itself.
pub(super) fn advance(call: Call, reply: Reply, attempts: usize) -> Route {
    match (call, reply) {
        (_, Reply::Unknown) => Stop(End::Suspended),
        (_, Reply::Cancelled) => Stop(End::Cancelled),
        (Observe, Reply::Health(true)) => Stop(End::Healthy),
        (Observe, Reply::Health(false)) => Request(Restart),
        (Restart, Reply::Done) => Request(Settle),
        (Settle, Reply::Done) => Request(Verify),
        (Verify, Reply::Health(true)) => Stop(End::Remediated),
        (Restart, Reply::Rejected) | (Verify, Reply::Health(false)) if attempts < ATTEMPTS => {
            Request(Observe)
        }
        (Restart | Verify | Settle, _) => Request(Escalate),
        (Escalate, Reply::Done) => Stop(End::Escalated),
        _ => Stop(End::Failed),
    }
}

pub(super) fn reducer(h: &mut Host) -> End {
    let mut attempts = 0;
    let mut route = Request(Observe);
    loop {
        let call = match route {
            Request(call) => call,
            Stop(end) => return end,
        };
        attempts += usize::from(call == Restart);
        route = advance(call, h.call(call), attempts);
    }
}
