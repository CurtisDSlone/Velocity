//! The control room itself: the agent's steps, the operator's decisions and the evidence
//! chain, drawn as text and as a 3D scene.

use crate::{
    Exchange, Files, Model, OPERATOR_APPROVAL, Operator, Proposal, Recorded, SessionFile, Terminal,
    Turn, Verdict, Web,
};
use example_ui::{App, BlockSpec, Session, Tone, View};
use serde::Serialize;
use std::collections::BTreeMap;
use velocity::{Denial, Policy, Receipt, TransitionError, TransitionMonitor, TransitionReceipt};

#[derive(Clone, Debug, PartialEq, Serialize)]
pub enum Msg {
    /// Let the agent work until it needs a decision, finishes or is stopped.
    Run,
    /// Let the waiting action run.
    Approve,
    /// Refuse the waiting action. The refusal is recorded and the agent is told.
    Deny,
    /// Show the details of one step.
    Select(usize),
}

/// Which port a step went through. Each lane is a row of the 3D scene.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Lane {
    Model,
    Terminal,
    Files,
    Web,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Status {
    Applied,
    /// It reached the model or tool, which failed.
    Failed,
    /// The monitor stopped it before it reached anything.
    Denied(Denial),
}

/// One governed step, as shown in the feed and the scene.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Entry {
    pub lane: Lane,
    pub title: String,
    pub status: Status,
    pub detail: String,
    /// Where the step sits in the evidence chain. `None` only if the monitor itself failed.
    pub evidence: Option<Receipt>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Outcome {
    Finished(String),
    /// The agent could not continue, for example because its thinking budget ran out.
    Halted(String),
}

const THINK: &str = "agent.think.v1";
const SHELL: &str = "agent.shell.run.v1";
const WRITE: &str = "agent.file.write.v1";
const READ: &str = "agent.file.read.v1";
const WEB: &str = "agent.web.get.v1";
/// Transition IDs with their short names, in the order budgets are listed.
const BUDGETS: [(&str, &str); 5] = [
    (THINK, "think"),
    (SHELL, "shell"),
    (WRITE, "write"),
    (READ, "read"),
    (WEB, "web"),
];

pub struct ControlRoom<M, T, F, W> {
    operator: Operator<M, T, F, W>,
    session: Session,
    task: String,
    /// For each transition: its request limit and whether it needs the operator's approval.
    rules: BTreeMap<String, (u64, bool)>,
    /// How many times each transition has reached its model or tool.
    used: BTreeMap<&'static str, u64>,
    history: Vec<Exchange>,
    turns: Vec<Turn>,
    calls: Vec<Recorded>,
    entries: Vec<Entry>,
    waiting: Option<Turn>,
    outcome: Option<Outcome>,
    selected: Option<usize>,
}

impl<M: Model, T: Terminal, F: Files, W: Web> ControlRoom<M, T, F, W> {
    pub fn new(
        operator: Operator<M, T, F, W>,
        session: Session,
        task: impl Into<String>,
        policies: &[Policy],
    ) -> Self {
        Self {
            operator,
            session,
            task: task.into(),
            rules: policies
                .iter()
                .map(|policy| {
                    let rule = (
                        policy.request_limit.unwrap_or(u64::MAX),
                        policy.required_approval.is_some(),
                    );
                    (policy.transition.clone(), rule)
                })
                .collect(),
            used: BTreeMap::new(),
            history: Vec::new(),
            turns: Vec::new(),
            calls: Vec::new(),
            entries: Vec::new(),
            waiting: None,
            outcome: None,
            selected: None,
        }
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn outcome(&self) -> Option<&Outcome> {
        self.outcome.as_ref()
    }

    /// The action waiting for the operator, if any.
    pub fn waiting(&self) -> Option<&Turn> {
        self.waiting.as_ref()
    }

    /// Everything needed to run this session again without a model or tools.
    pub fn recording(&self) -> SessionFile {
        SessionFile {
            task: self.task.clone(),
            turns: self.turns.clone(),
            calls: self.calls.clone(),
        }
    }

    fn needs_approval(&self, transition: &str) -> bool {
        self.rules.get(transition).is_some_and(|rule| rule.1)
    }

    /// Records how a governed call ended and returns what the agent should be told.
    fn settle<O>(
        &mut self,
        lane: Lane,
        transition: &'static str,
        title: String,
        result: Result<TransitionReceipt<O>, TransitionError>,
        describe: impl FnOnce(&O) -> String,
    ) -> (Verdict, String, Option<O>) {
        let (status, detail, evidence, output) = match result {
            Ok(receipt) => {
                let detail = describe(&receipt.output);
                (
                    Status::Applied,
                    detail,
                    Some(receipt.evidence),
                    Some(receipt.output),
                )
            }
            Err(TransitionError::Denied { reason, evidence }) => {
                let detail = match &reason {
                    Denial::Approval => "The operator declined this action.".to_owned(),
                    Denial::Budget => "The policy budget for this kind of action is spent.".into(),
                    other => format!("The policy does not allow this action ({other:?})."),
                };
                (Status::Denied(reason), detail, Some(evidence), None)
            }
            Err(TransitionError::Rejected { reason, evidence })
            | Err(TransitionError::Unknown { reason, evidence }) => {
                (Status::Failed, reason, Some(evidence), None)
            }
            Err(TransitionError::Monitor(message)) => (Status::Failed, message, None, None),
        };
        if !matches!(status, Status::Denied(_)) {
            *self.used.entry(transition).or_default() += 1;
        }
        let verdict = match status {
            Status::Applied => Verdict::Ran,
            Status::Failed => Verdict::Failed,
            Status::Denied(_) => Verdict::Refused,
        };
        self.entries.push(Entry {
            lane,
            title,
            status,
            detail: detail.clone(),
            evidence,
        });
        (verdict, detail, output)
    }

    /// Asks the model for its next step. `None` means the session cannot go on.
    fn think<Mon: TransitionMonitor>(&mut self, monitor: &mut Mon) -> Option<Turn> {
        let invocation = self.session.invocation(&*monitor, "think");
        let result = self.operator.think(
            monitor,
            &invocation,
            self.task.clone(),
            self.history.clone(),
        );
        let (verdict, detail, turn) =
            self.settle(Lane::Model, THINK, "think".into(), result, |turn| {
                format!("{}\nProposes: {}", turn.note, turn.proposal.title())
            });
        if verdict != Verdict::Ran {
            self.outcome = Some(Outcome::Halted(detail));
        }
        if let Some(turn) = &turn {
            self.turns.push(turn.clone());
        }
        turn
    }

    /// Sends a proposal through its transition, with or without the operator's approval.
    fn act<Mon: TransitionMonitor>(&mut self, turn: Turn, approved: bool, monitor: &mut Mon) {
        let mut invocation = self.session.invocation(&*monitor, "act");
        invocation.approval = approved.then(|| OPERATOR_APPROVAL.to_owned());
        let title = turn.proposal.title();
        let same = |output: &String| output.clone();
        let (tool, input, (verdict, output, _)) = match &turn.proposal {
            Proposal::Shell { command } => {
                let result = self
                    .operator
                    .run_command(monitor, &invocation, command.clone());
                let settled = self.settle(Lane::Terminal, SHELL, title, result, same);
                ("terminal", command, settled)
            }
            Proposal::WriteFile { path, content } => {
                let result =
                    self.operator
                        .write_file(monitor, &invocation, path.clone(), content.clone());
                let settled = self.settle(Lane::Files, WRITE, title, result, same);
                ("files.write", path, settled)
            }
            Proposal::ReadFile { path } => {
                let result = self.operator.read_file(monitor, &invocation, path.clone());
                let settled = self.settle(Lane::Files, READ, title, result, same);
                ("files.read", path, settled)
            }
            Proposal::HttpGet { url } => {
                let result = self.operator.fetch(monitor, &invocation, url.clone());
                let settled = self.settle(Lane::Web, WEB, title, result, same);
                ("web", url, settled)
            }
            Proposal::Finish { .. } => return,
        };
        // Only calls that reached a tool are part of the recording.
        if verdict != Verdict::Refused {
            self.calls.push(Recorded {
                tool: tool.to_owned(),
                input: input.clone(),
                result: match verdict {
                    Verdict::Ran => Ok(output.clone()),
                    _ => Err(output.clone()),
                },
            });
        }
        self.history.push(Exchange {
            turn,
            verdict,
            output,
        });
    }

    /// Thinks and acts until an action needs the operator, the agent finishes, or it halts.
    fn run<Mon: TransitionMonitor>(&mut self, monitor: &mut Mon) {
        while self.waiting.is_none() && self.outcome.is_none() {
            let Some(turn) = self.think(monitor) else {
                return;
            };
            let transition = match &turn.proposal {
                Proposal::Finish { summary } => {
                    self.outcome = Some(Outcome::Finished(summary.clone()));
                    return;
                }
                Proposal::Shell { .. } => SHELL,
                Proposal::WriteFile { .. } => WRITE,
                Proposal::ReadFile { .. } => READ,
                Proposal::HttpGet { .. } => WEB,
            };
            if self.needs_approval(transition) {
                self.waiting = Some(turn);
            } else {
                self.act(turn, false, monitor);
            }
        }
    }

    fn budgets(&self) -> String {
        let parts: Vec<String> = BUDGETS
            .iter()
            .map(|(transition, name)| {
                let used = self.used.get(transition).copied().unwrap_or(0);
                let limit = self.rules.get(*transition).map_or(0, |rule| rule.0);
                format!("{name} {used}/{limit}")
            })
            .collect();
        parts.join("   ")
    }
}

fn shorten(text: &str, limit: usize) -> String {
    match text.char_indices().nth(limit) {
        Some((end, _)) => format!("{}...", &text[..end]),
        None => text.to_owned(),
    }
}

impl Entry {
    fn mark(&self) -> &'static str {
        match self.status {
            Status::Applied => "ok",
            Status::Failed => "failed",
            Status::Denied(Denial::Approval) => "declined",
            Status::Denied(Denial::Budget) => "over budget",
            Status::Denied(_) => "denied",
        }
    }

    fn line(&self) -> String {
        let sequence = self
            .evidence
            .as_ref()
            .map_or("-".to_owned(), |evidence| evidence.sequence.to_string());
        format!("#{sequence} {} [{}]", shorten(&self.title, 60), self.mark())
    }

    /// The step as a block: one lane per port, taller when it ran, flat when it was stopped.
    fn block(&self, index: usize, selected: bool) -> BlockSpec<Msg> {
        let (depth, ran) = match self.lane {
            Lane::Model => (-2.1, Tone::Accent),
            Lane::Terminal => (-0.7, Tone::Good),
            Lane::Files => (0.7, Tone::Good),
            Lane::Web => (2.1, Tone::Good),
        };
        let (height, tone) = match (&self.status, self.lane) {
            (Status::Applied, Lane::Model) => (0.45, ran),
            (Status::Applied, _) => (1.3, ran),
            (Status::Failed, _) => (0.9, Tone::Warn),
            (Status::Denied(_), _) => (0.25, Tone::Bad),
        };
        BlockSpec {
            label: self.line(),
            center: [index as f32 * 1.25, height / 2.0, depth],
            size: [0.9, height, 0.9],
            tone,
            selected,
            msg: Some(Msg::Select(index)),
        }
    }
}

impl<M: Model, T: Terminal, F: Files, W: Web> App for ControlRoom<M, T, F, W> {
    type Msg = Msg;

    fn draw(&self, v: &mut View<Msg>) {
        v.col("root", |v| {
            v.row("head", |v| {
                v.heading("title", "Agent control room");
                v.text(
                    "state",
                    match (&self.outcome, &self.waiting) {
                        (Some(Outcome::Finished(_)), _) => "Finished",
                        (Some(Outcome::Halted(_)), _) => "Halted",
                        (None, Some(_)) => "Waiting for you",
                        (None, None) if self.entries.is_empty() => "Ready",
                        (None, None) => "Paused",
                    },
                );
            });
            v.text("task", format!("Task: {}", self.task));
            v.text("budgets", self.budgets());

            v.col("decision", |v| match (&self.outcome, &self.waiting) {
                (Some(Outcome::Finished(summary)), _) => v.text("summary", summary),
                (Some(Outcome::Halted(reason)), _) => {
                    v.text("summary", format!("Stopped: {reason}"));
                }
                (None, Some(turn)) => {
                    v.text("note", &turn.note);
                    v.text("action", turn.proposal.title());
                    if let Proposal::WriteFile { content, .. } = &turn.proposal {
                        v.text("preview", shorten(content, 400));
                    }
                    v.row("buttons", |v| {
                        v.button("approve", "Approve", Msg::Approve);
                        v.button("deny", "Deny", Msg::Deny);
                    });
                }
                (None, None) => v.button("run", "Run agent", Msg::Run),
            });

            v.scene("ledger", |v| {
                for (index, entry) in self.entries.iter().enumerate() {
                    v.block(
                        &format!("step-{index}"),
                        entry.block(index, self.selected == Some(index)),
                    );
                    if index > 0 {
                        v.link(&format!("step-{}", index - 1), &format!("step-{index}"));
                    }
                }
                if let Some(turn) = &self.waiting {
                    let index = self.entries.len();
                    v.block(
                        "waiting",
                        BlockSpec {
                            label: format!("waiting: {}", shorten(&turn.proposal.title(), 60)),
                            center: [index as f32 * 1.25, 0.65, 0.0],
                            size: [0.9, 1.3, 0.9],
                            tone: Tone::Pending,
                            selected: false,
                            msg: None,
                        },
                    );
                    if index > 0 {
                        v.link(&format!("step-{}", index - 1), "waiting");
                    }
                }
            });
            v.text(
                "lanes",
                "Rows, back to front: model, terminal, files, web. Tall blocks ran; flat red ones were stopped.",
            );

            v.row("lower", |v| {
                v.col("feed", |v| {
                    for (index, entry) in self.entries.iter().enumerate() {
                        v.text(&format!("step-{index}"), entry.line());
                    }
                });
                v.col("detail", |v| {
                    let Some(entry) = self.selected.and_then(|index| self.entries.get(index))
                    else {
                        v.text("hint", "Click a block to see its evidence.");
                        return;
                    };
                    v.text("title", &entry.title);
                    v.text("status", entry.mark());
                    if let Some(evidence) = &entry.evidence {
                        v.text(
                            "evidence",
                            format!(
                                "Ledger entry {}, event {}",
                                evidence.sequence,
                                shorten(&evidence.event_hash, 16)
                            ),
                        );
                    }
                    v.text("output", shorten(&entry.detail, 700));
                });
            });
        });
    }

    fn on<Mon: TransitionMonitor>(&mut self, msg: Msg, monitor: &mut Mon) {
        match msg {
            Msg::Run => self.run(monitor),
            Msg::Approve | Msg::Deny => {
                if let Some(turn) = self.waiting.take() {
                    self.act(turn, msg == Msg::Approve, monitor);
                    self.run(monitor);
                }
            }
            Msg::Select(index) => {
                self.selected = (self.selected != Some(index)).then_some(index);
            }
        }
    }
}
