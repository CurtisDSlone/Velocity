//! In-memory experiment only. No process, network or real service bindings.
#![cfg(test)]
mod drivers;
mod tests;

use std::{cell::RefCell, collections::VecDeque, rc::Rc};
use velocity::{
    CompositionDescriptor, Guard, LocalTransitionMonitor, PortFailure, Session, TransitionError,
    TransitionMonitor, binding, component, state,
};

const PROBE: &str = "service.probe";
const CONTROL: &str = "service.control";
const DESK: &str = "incident.desk";
const OBSERVE: &str = "probe.observe.v1";
const VERIFY: &str = "probe.verify.v1";
const RESTART: &str = "service.restart.v1";
const SETTLE: &str = "service.settle.v1";
const ESCALATE: &str = "incident.escalate.v1";
const ATTEMPTS: usize = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Call {
    Observe,
    Restart,
    Settle,
    Verify,
    Escalate,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Done,
    Rejected,
    Lost,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    Healthy,
    Remediated,
    Escalated,
    Suspended,
    Failed,
    Cancelled,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reply {
    Health(bool),
    Done,
    Denied,
    Rejected,
    Unknown,
    Cancelled,
}

#[derive(Default)]
struct Counters {
    readings: VecDeque<bool>,
    actions: VecDeque<Action>,
    calls: Vec<Call>,
    effects: usize,
    fail_notification: bool,
}
type World = Rc<RefCell<Counters>>;

trait Health {
    fn sample(&self, verify: bool) -> Result<bool, String>;
}
trait Service {
    fn restart(&self) -> Result<(), PortFailure>;
    fn settle(&self);
}
trait Notify {
    fn notify(&self) -> Result<(), String>;
}

#[binding(port=PROBE,mode="fake")]
struct Sensor(World);
#[binding(port=CONTROL,mode="fake")]
struct Machine(World);
#[binding(port=DESK,mode="fake")]
struct Pager(World);

#[binding]
impl Health for Sensor {
    fn sample(&self, verify: bool) -> Result<bool, String> {
        let mut w = self.0.borrow_mut();
        w.calls
            .push(if verify { Call::Verify } else { Call::Observe });
        w.readings
            .pop_front()
            .ok_or_else(|| "probe unavailable".into())
    }
}
#[binding]
impl Service for Machine {
    fn restart(&self) -> Result<(), PortFailure> {
        let mut w = self.0.borrow_mut();
        w.calls.push(Call::Restart);
        let answer = w.actions.pop_front().expect("unexpected restart");
        if answer == Action::Rejected {
            return Err(PortFailure::Rejected("definitively not applied".into()));
        }
        w.effects += 1;
        if answer == Action::Lost {
            return Err(PortFailure::Unknown("acknowledgement lost".into()));
        }
        Ok(())
    }
    fn settle(&self) {
        self.0.borrow_mut().calls.push(Call::Settle)
    }
}
#[binding]
impl Notify for Pager {
    fn notify(&self) -> Result<(), String> {
        let mut w = self.0.borrow_mut();
        w.calls.push(Call::Escalate);
        if w.fail_notification {
            return Err("notification failed".into());
        }
        Ok(())
    }
}

#[component(id = "Probe")]
struct Probe<P> {
    #[port(PROBE)]
    sensor: P,
}
#[component]
impl<P: Health> Probe<P> {
    #[transition(id=OBSERVE,port=PROBE,kind="read")]
    fn observe(&self) -> Result<bool, String> {
        self.sensor.sample(false)
    }
    #[transition(id=VERIFY,port=PROBE,kind="read")]
    fn verify(&self) -> Result<bool, String> {
        self.sensor.sample(true)
    }
}
#[state(initial=Idle)]
enum Phase {
    Idle,
    Restarted,
    Settled,
}
#[component(id = "Actuator")]
struct Actuator<P> {
    #[port(CONTROL)]
    service: P,
}
#[component(state=Phase)]
impl<P: Service> Actuator<P> {
    #[transition(id=RESTART,port=CONTROL,from=[Idle,Settled],to=Restarted)]
    fn restart(&self) -> Result<(), PortFailure> {
        self.service.restart()
    }
    #[transition(id=SETTLE,port=CONTROL,from=[Restarted],to=Settled)]
    fn settle(&self) -> Result<(), String> {
        self.service.settle();
        Ok(())
    }
}
#[component(id = "Desk")]
struct Desk<P> {
    #[port(DESK)]
    pager: P,
}
#[component]
impl<P: Notify> Desk<P> {
    #[transition(id=ESCALATE,port=DESK)]
    fn escalate(&self) -> Result<(), String> {
        self.pager.notify()
    }
}

#[velocity::composition]
fn composition() -> CompositionDescriptor {
    CompositionDescriptor::new("remediation", &velocity::policies!())
        .with::<Probe<Sensor>>()
        .with::<Actuator<Machine>>()
        .with::<Desk<Pager>>()
        .guard(Guard::on(VERIFY).while_in("Actuator", ["Settled"]))
}

struct Host {
    world: World,
    monitor: LocalTransitionMonitor,
    session: Session,
    authorize: bool,
    cancel_at: Option<usize>,
    events: Vec<(Call, Reply)>,
}
impl Host {
    fn new(readings: &[bool], actions: &[Action]) -> Self {
        Self {
            world: Rc::new(RefCell::new(Counters {
                readings: readings.iter().copied().collect(),
                actions: actions.iter().copied().collect(),
                ..Default::default()
            })),
            monitor: LocalTransitionMonitor::new(&composition(), velocity::policies!()).unwrap(),
            session: Session::new("experiment", "fixture"),
            authorize: true,
            cancel_at: None,
            events: vec![],
        }
    }
    fn call(&mut self, call: Call) -> Reply {
        let answer = if self.cancel_at == Some(self.events.len()) {
            Reply::Cancelled
        } else {
            self.run(call).unwrap_or_else(|e| match e {
                TransitionError::Unknown { .. } => Reply::Unknown,
                TransitionError::Denied { .. } => Reply::Denied,
                TransitionError::Rejected { .. } => Reply::Rejected,
                TransitionError::Monitor(msg) => panic!("monitor failure: {msg}"),
            })
        };
        self.events.push((call, answer));
        answer
    }
    fn run(&mut self, call: Call) -> Result<Reply, TransitionError> {
        let m = &mut self.monitor;
        let req = self.session.invocation(m, "dispatch");
        let probe = Probe {
            sensor: Sensor(self.world.clone()),
        };
        let actuator = Actuator {
            service: Machine(self.world.clone()),
        };
        match call {
            Call::Observe => return Ok(Reply::Health(probe.observe(m, &req)?.output)),
            Call::Verify => return Ok(Reply::Health(probe.verify(m, &req)?.output)),
            Call::Restart => {
                let req = if self.authorize {
                    req.approved_by("operator")
                } else {
                    req
                };
                actuator.restart(m, &req)?;
            }
            Call::Settle => {
                actuator.settle(m, &req)?;
            }
            Call::Escalate => {
                Desk {
                    pager: Pager(self.world.clone()),
                }
                .escalate(m, &req)?;
            }
        }
        Ok(Reply::Done)
    }
}
