//! Three drivers over the same monitored dispatch boundary.
use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Call {
    Open,
    Read,
    Validate,
    Save,
    Skip,
    Close,
    Report,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reply {
    Opened(usize),
    Loaded,
    Checked(bool),
    Finished,
    Closed,
    Reported { partial: bool },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    Denied,
    Rejected,
    Unknown,
    Exhausted,
    Cancelled,
}
impl From<Stop> for End {
    fn from(reason: Stop) -> End {
        match reason {
            Stop::Denied | Stop::Rejected => End::Failed,
            Stop::Unknown => End::Suspended,
            Stop::Exhausted => End::Exhausted,
            Stop::Cancelled => End::Cancelled,
        }
    }
}
type Step = Result<Reply, Stop>;

pub struct Host {
    pub disk: Rc<RefCell<Disk>>,
    batch: Batch<Input, Output>,
    item: Item<Input, Output>,
    pub monitor: LocalTransitionMonitor,
    session: Session,
    pub visits: Vec<(Call, Step)>,
    pub results: Vec<Status>,
    index: usize,
    pub(super) artifact: Option<Artifact>,
    pub limit: usize,
    pub cancel_at: Option<usize>,
}

impl Host {
    pub fn new(sources: &[&str], fault: Fault) -> Self {
        let disk = Rc::new(RefCell::new(Disk {
            sources: sources.iter().map(|s| s.to_string()).collect(),
            destinations: vec![None; sources.len()],
            fault,
            ..Disk::default()
        }));
        Self {
            batch: Batch {
                source: Input(disk.clone()),
                destination: Output(disk.clone()),
            },
            item: Item {
                source: Input(disk.clone()),
                destination: Output(disk.clone()),
                checked: RefCell::default(),
            },
            monitor: LocalTransitionMonitor::new(&composition(), velocity::policies!()).unwrap(),
            session: Session::new("batch", "fixture"),
            disk,
            visits: vec![],
            results: vec![],
            index: 0,
            artifact: None,
            limit: 3 + 3 * LIMIT,
            cancel_at: None,
        }
    }

    pub fn invoke(&mut self, call: Call) -> Step {
        let step = if self.cancel_at == Some(self.visits.len()) {
            Err(Stop::Cancelled)
        } else if self.visits.len() >= self.limit {
            Err(Stop::Exhausted)
        } else {
            self.dispatch(call).map_err(|e| match e {
                TransitionError::Unknown { .. } => {
                    self.results[self.index] = Status::Uncertain;
                    Stop::Unknown
                }
                TransitionError::Denied {
                    reason: velocity::Denial::Budget,
                    ..
                } => Stop::Exhausted,
                TransitionError::Rejected { .. } => {
                    self.results[self.index] = Status::Rejected;
                    Stop::Rejected
                }
                TransitionError::Denied { .. } => Stop::Denied,
                TransitionError::Monitor(reason) => panic!("fixture monitor error: {reason}"),
            })
        };
        self.visits.push((call, step));
        step
    }

    fn dispatch(&mut self, call: Call) -> Result<Reply, TransitionError> {
        let m = &mut self.monitor;
        let request = self.session.invocation(m, "dispatch");
        let i = self.index;
        Ok(match call {
            Call::Open => {
                let n = self.batch.open(m, &request)?.output;
                if n <= LIMIT {
                    self.results = vec![Status::Pending; n]
                }
                Reply::Opened(n)
            }
            Call::Read => {
                self.artifact = Some(self.item.read(m, &request, i)?.output);
                Reply::Loaded
            }
            Call::Validate => Reply::Checked(
                self.item
                    .validate(m, &request, self.artifact.clone().unwrap())?
                    .output,
            ),
            Call::Save | Call::Skip => {
                self.results[i] = if call == Call::Skip {
                    self.item.skip(m, &request)?;
                    if valid(self.artifact.as_ref().unwrap()) {
                        Status::Unchanged
                    } else {
                        Status::Invalid
                    }
                } else {
                    let request = if matches!(self.disk.borrow().fault, Fault::Deny) {
                        request
                    } else {
                        request.approved_by("writer")
                    };
                    self.item
                        .save(m, &request, self.artifact.take().unwrap())?
                        .output
                };
                self.artifact = None;
                self.index += 1;
                Reply::Finished
            }
            Call::Close => {
                self.item.close(m, &request)?;
                Reply::Closed
            }
            Call::Report => {
                self.batch.report(m, &request, self.results.clone())?;
                Reply::Reported {
                    partial: self.results.contains(&Status::Invalid),
                }
            }
        })
    }
}

pub fn handwritten(h: &mut Host) -> Result<End, End> {
    let Reply::Opened(n) = h.invoke(Call::Open)? else {
        unreachable!()
    };
    if n > LIMIT {
        return Err(End::Failed);
    }
    for _ in 0..n {
        h.invoke(Call::Read)?;
        let Reply::Checked(pass) = h.invoke(Call::Validate)? else {
            unreachable!()
        };
        h.invoke(if pass { Call::Save } else { Call::Skip })?;
    }
    h.invoke(Call::Close)?;
    let Reply::Reported { partial } = h.invoke(Call::Report)? else {
        unreachable!()
    };
    Ok(reported(partial))
}
fn reported(partial: bool) -> End {
    if partial {
        End::PartiallyFailed
    } else {
        End::Succeeded
    }
}

// The monitor knows which phase was reached. The host retains data that the
// phase alone does not encode, including the applied validation verdict.
pub fn contract(h: &mut Host) -> Result<End, End> {
    let mut valid = false;
    loop {
        let call = match (
            h.monitor.component_state("Batch").unwrap(),
            h.monitor.component_state("Item").unwrap(),
        ) {
            (Some("New"), _) => Call::Open,
            (Some("Active"), Some("Ready")) if h.index == h.results.len() => Call::Close,
            (Some("Active"), Some("Closed")) => Call::Report,
            (Some("Active"), Some("Ready")) => Call::Read,
            (Some("Active"), Some("Loaded")) => Call::Validate,
            (Some("Active"), Some("Checked")) => {
                if valid {
                    Call::Save
                } else {
                    Call::Skip
                }
            }
            _ => return Err(End::Failed),
        };
        match h.invoke(call)? {
            Reply::Opened(n) if n > LIMIT => return Err(End::Failed),
            Reply::Checked(ok) => valid = ok,
            Reply::Reported { partial } => return Ok(reported(partial)),
            _ => (),
        }
    }
}

// A closed, typed fragment. Each expanded item has both branches, each
// converging at the next item. No dynamic destinations or recursion.
#[derive(Clone, Copy)]
enum Node {
    Read { next: usize },
    Validate { pass: usize, fail: usize },
    Save { next: usize },
    Skip { next: usize },
    Close,
    Report,
}
fn expand(n: usize) -> Result<Vec<Node>, End> {
    if n > LIMIT {
        return Err(End::Failed);
    }
    let mut nodes = Vec::new();
    for _ in 0..n {
        let i = nodes.len();
        nodes.extend([
            Node::Read { next: i + 1 },
            Node::Validate {
                pass: i + 2,
                fail: i + 3,
            },
            Node::Save { next: i + 4 },
            Node::Skip { next: i + 4 },
        ]);
    }
    nodes.push(Node::Close);
    nodes.push(Node::Report);
    Ok(nodes)
}
#[derive(Default)]
pub struct Cursor {
    nodes: Vec<Node>,
    pc: usize,
    visit: usize,
    terminal: Option<End>,
}
impl Cursor {
    pub fn request(&self) -> Option<(usize, Call)> {
        if self.terminal.is_some() {
            return None;
        }
        let call = match self.nodes.get(self.pc) {
            None if self.visit == 0 => Call::Open,
            Some(Node::Read { .. }) => Call::Read,
            Some(Node::Validate { .. }) => Call::Validate,
            Some(Node::Save { .. }) => Call::Save,
            Some(Node::Skip { .. }) => Call::Skip,
            Some(Node::Close) => Call::Close,
            Some(Node::Report) => Call::Report,
            None => unreachable!(),
        };
        Some((self.visit, call))
    }
    pub fn accept(&mut self, visit: usize, call: Call, step: Step) -> bool {
        if self.request() != Some((visit, call)) {
            return false;
        }
        match (self.nodes.get(self.pc), step) {
            (_, Err(stop)) => self.terminal = Some(stop.into()),
            (None, Ok(Reply::Opened(n))) => match expand(n) {
                Ok(nodes) => self.nodes = nodes,
                Err(end) => self.terminal = Some(end),
            },
            (Some(Node::Read { next }), Ok(Reply::Loaded))
            | (Some(Node::Save { next } | Node::Skip { next }), Ok(Reply::Finished)) => {
                self.pc = *next
            }
            (Some(Node::Validate { pass, fail }), Ok(Reply::Checked(ok))) => {
                self.pc = if ok { *pass } else { *fail }
            }
            (Some(Node::Close), Ok(Reply::Closed)) => self.pc += 1,
            (Some(Node::Report), Ok(Reply::Reported { partial })) => {
                self.terminal = Some(reported(partial))
            }
            _ => return false,
        }
        self.visit += 1;
        true
    }
    pub fn end(&self) -> Option<End> {
        self.terminal
    }
}
pub fn reducer(h: &mut Host) -> Result<End, End> {
    let mut cursor = Cursor::default();
    while let Some((visit, call)) = cursor.request() {
        assert!(cursor.accept(visit, call, h.invoke(call)));
    }
    Ok(cursor.end().unwrap())
}
