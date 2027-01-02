//! Private, in-memory comparison. Run with cargo test -p velocity-file-workflow.
#![cfg(test)]
mod drivers;
mod tests;

use serde::{Deserialize, Serialize};
use std::{cell::RefCell, rc::Rc};
use velocity::{
    CompositionDescriptor, Guard, LocalTransitionMonitor, PortFailure, Session, TransitionError,
    TransitionMonitor, binding, component, state,
};

const SOURCE: &str = "source";
const DEST: &str = "destination";
const OPEN: &str = "batch.open.v1";
const REPORT: &str = "batch.report.v1";
const READ: &str = "item.read.v1";
const VALIDATE: &str = "item.validate.v1";
const SAVE: &str = "item.save.v1";
const CLOSE: &str = "item.close.v1";
const SKIP: &str = "item.skip.v1";
const LIMIT: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Status {
    Pending,
    Saved,
    Invalid,
    Uncertain,
    Rejected,
    Unchanged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    Succeeded,
    PartiallyFailed,
    Failed,
    Suspended,
    Exhausted,
    Cancelled,
}

#[derive(Clone, Copy, Debug, Default)]
enum Fault {
    #[default]
    None,
    Deny,
    Unknown,
    Edit,
    Reject,
}

#[derive(Clone, Debug, Default)]
struct Disk {
    sources: Vec<String>,
    destinations: Vec<Option<String>>,
    writes: Vec<usize>,
    reads: Vec<usize>,
    fault: Fault,
    reports: Vec<Vec<Status>>,
}

// The destination snapshot is compared under the same borrow as the write.
// Exact bytes are the revision identity in this small synthetic fixture.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Artifact {
    index: usize,
    source: String,
    previous: Option<String>,
    transformed: String,
}

trait Source {
    fn count(&self) -> usize;
    fn read(&self, index: usize) -> Result<Artifact, String>;
}
trait Destination {
    fn save(&self, artifact: Artifact) -> Result<Status, PortFailure>;
    fn report(&self, status: Vec<Status>);
}

#[binding(port=SOURCE,mode="fake")]
struct Input(Rc<RefCell<Disk>>);
#[binding(port=DEST,mode="fake")]
struct Output(Rc<RefCell<Disk>>);
#[binding]
impl Source for Input {
    fn count(&self) -> usize {
        self.0.borrow().sources.len()
    }
    fn read(&self, index: usize) -> Result<Artifact, String> {
        let mut d = self.0.borrow_mut();
        d.reads.push(index);
        let source = d.sources.get(index).ok_or("missing")?.clone();
        Ok(Artifact {
            index,
            previous: d.destinations[index].clone(),
            transformed: source.trim().to_uppercase(),
            source,
        })
    }
}
#[binding]
impl Destination for Output {
    fn save(&self, a: Artifact) -> Result<Status, PortFailure> {
        let mut d = self.0.borrow_mut();
        let i = a.index;
        d.writes.push(i);
        if matches!(d.fault, Fault::Edit) {
            d.destinations[i] = Some("human edit".into())
        }
        if d.sources[i] != a.source || d.destinations[i] != a.previous {
            return Err(PortFailure::Rejected("revision conflict".into()));
        }
        if matches!(d.fault, Fault::Reject) {
            return Err(PortFailure::Rejected("read only".into()));
        }
        if d.destinations[i].as_ref() == Some(&a.transformed) {
            return Ok(Status::Unchanged);
        }
        d.destinations[i] = Some(a.transformed);
        if matches!(d.fault, Fault::Unknown) {
            return Err(PortFailure::Unknown("lost acknowledgement".into()));
        }
        Ok(Status::Saved)
    }
    fn report(&self, status: Vec<Status>) {
        self.0.borrow_mut().reports.push(status)
    }
}

#[state(initial=New,terminal=[Done])]
enum BatchPhase {
    New,
    Active,
    Done,
}
#[component(id = "Batch")]
struct Batch<S, D> {
    #[port(SOURCE)]
    source: S,
    #[port(DEST)]
    destination: D,
}
#[component(state=BatchPhase)]
impl<S: Source, D: Destination> Batch<S, D> {
    #[transition(id=OPEN,port=SOURCE,from=[New],to=Active)]
    fn open(&self) -> Result<usize, String> {
        Ok(self.source.count())
    }
    #[transition(id=REPORT,port=DEST,from=[Active],to=Done)]
    fn report(&self, status: Vec<Status>) -> Result<(), String> {
        self.destination.report(status);
        Ok(())
    }
}

#[state(initial=Ready,terminal=[Closed])]
enum Phase {
    Ready,
    Loaded,
    Checked,
    Closed,
}
#[component(id = "Item")]
struct Item<S, D> {
    checked: RefCell<Option<Artifact>>,
    #[port(SOURCE)]
    source: S,
    #[port(DEST)]
    destination: D,
}
#[component(state=Phase)]
impl<S: Source, D: Destination> Item<S, D> {
    #[transition(id=READ,port=SOURCE,from=[Ready],to=Loaded)]
    fn read(&self, index: usize) -> Result<Artifact, String> {
        self.source.read(index)
    }
    #[transition(id=VALIDATE,port=SOURCE,from=[Loaded],to=Checked)]
    fn validate(&self, a: Artifact) -> Result<bool, String> {
        let ok = valid(&a) && a.previous.as_ref() != Some(&a.transformed);
        self.checked.replace(ok.then_some(a));
        Ok(ok)
    }
    #[transition(id=SAVE,port=DEST,from=[Checked],to=Ready)]
    fn save(&self, a: Artifact) -> Result<Status, PortFailure> {
        if self.checked.borrow().as_ref() != Some(&a) {
            return Err(PortFailure::Rejected("invalid artifact".into()));
        }
        self.destination.save(a)
    }
    #[transition(id=CLOSE,port=SOURCE,from=[Ready],to=Closed)]
    fn close(&self) -> Result<(), String> {
        Ok(())
    }
    #[transition(id=SKIP,port=SOURCE,from=[Checked],to=Ready)]
    fn skip(&self) -> Result<(), String> {
        Ok(())
    }
}
fn valid(a: &Artifact) -> bool {
    !a.transformed.is_empty() && a.transformed == a.source.trim().to_uppercase()
}

#[velocity::composition]
fn composition() -> CompositionDescriptor {
    CompositionDescriptor::new("file-workflow", &velocity::policies!())
        .with::<Batch<Input, Output>>()
        .with::<Item<Input, Output>>()
        .guard(Guard::on_component("Item").while_in("Batch", ["Active"]))
        .guard(Guard::on(REPORT).while_in("Item", ["Closed"]))
}
