//! An agent control room: an AI agent proposes shell commands, file edits and web requests,
//! and every one of them is a governed transition. Policy decides which run freely, which wait
//! for the operator's click, and how many of each a session may make.
//!
//! The model and the three tools are ports. With the replay bindings a recorded session runs
//! again exactly, with no model, no shell and no network.

use example_ui::{HeadlessHost, Shell};
use serde::{Deserialize, Serialize};
use std::cell::Cell;
use velocity::{
    BindingDescriptor, CompositionDescriptor, DispatchMode, Lifecycle, Policy, PortDescriptor,
    ThreadSafety, binding, compile_policy_yaml, component,
};

pub mod app;
pub mod archive;
#[cfg(feature = "live")]
pub mod claude;
pub mod production;

pub use app::{ControlRoom, Entry, Lane, Msg, Outcome, Status};
pub mod web;
pub use web::{ReplayWeb, Web};

/// What the agent wants to do next.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "tool", rename_all = "snake_case")]
pub enum Proposal {
    Shell {
        command: String,
    },
    WriteFile {
        path: String,
        content: String,
    },
    ReadFile {
        path: String,
    },
    HttpGet {
        url: String,
    },
    /// The agent considers the task done.
    Finish {
        summary: String,
    },
}

impl Proposal {
    /// One line naming the action, such as `shell: cargo test`.
    pub fn title(&self) -> String {
        match self {
            Self::Shell { command } => format!("shell: {command}"),
            Self::WriteFile { path, content } => format!("write {path} ({} bytes)", content.len()),
            Self::ReadFile { path } => format!("read {path}"),
            Self::HttpGet { url } => format!("get {url}"),
            Self::Finish { .. } => "finish".into(),
        }
    }
}

/// One step of the agent: what it said and what it proposes.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Turn {
    /// The model's own name for this call, echoed back with the result.
    pub call_id: String,
    pub note: String,
    pub proposal: Proposal,
}

/// How a proposal ended, as the agent is told.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum Verdict {
    /// It ran and this is its output.
    Ran,
    /// It ran and failed.
    Failed,
    /// It was not allowed to run.
    Refused,
}

/// A proposal together with what came of it. The list of these is what the model sees.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Exchange {
    pub turn: Turn,
    pub verdict: Verdict,
    pub output: String,
}

/// Proposes the next step from the task and everything that has happened so far.
pub trait Model {
    fn next(&self, task: &str, history: &[Exchange]) -> Result<Turn, String>;
}

pub trait Terminal {
    fn run(&self, command: &str) -> Result<String, String>;
}

pub trait Files {
    fn read(&self, path: &str) -> Result<String, String>;
    fn write(&self, path: &str, content: &str) -> Result<String, String>;
}

/// The agent's hands. Each method is a transition, so each call is checked against its policy
/// and recorded before and after it reaches the bound model or tool.
#[component(id = "Operator")]
pub struct Operator<M, T, F, W> {
    #[port("agent.model")]
    model: M,
    #[port("tools.terminal")]
    terminal: T,
    #[port("tools.files")]
    files: F,
    #[port("tools.web")]
    web: W,
}

#[component]
impl<M: Model, T: Terminal, F: Files, W: Web> Operator<M, T, F, W> {
    pub fn new(model: M, terminal: T, files: F, web: W) -> Self {
        Self {
            model,
            terminal,
            files,
            web,
        }
    }

    /// Asks the model for its next step. Budgeted, so a session cannot run forever.
    #[transition(
        id = "agent.think.v1",
        port = "agent.model",
        policy = "agent.think",
        capability = "model.call"
    )]
    pub fn think(&self, task: String, history: Vec<Exchange>) -> Result<Turn, String> {
        self.model.next(&task, &history)
    }

    #[transition(
        id = "agent.shell.run.v1",
        port = "tools.terminal",
        policy = "agent.shell",
        capability = "shell.run"
    )]
    pub fn run_command(&self, command: String) -> Result<String, String> {
        self.terminal.run(&command)
    }

    #[transition(
        id = "agent.file.write.v1",
        port = "tools.files",
        policy = "agent.file.write",
        capability = "file.write"
    )]
    pub fn write_file(&self, path: String, content: String) -> Result<String, String> {
        self.files.write(&path, &content)
    }

    #[transition(
        id = "agent.file.read.v1",
        port = "tools.files",
        policy = "agent.file.read",
        capability = "file.read"
    )]
    pub fn read_file(&self, path: String) -> Result<String, String> {
        self.files.read(&path)
    }

    #[transition(
        id = "agent.web.get.v1",
        port = "tools.web",
        policy = "agent.web",
        capability = "web.get"
    )]
    pub fn fetch(&self, url: String) -> Result<String, String> {
        self.web.get(&url)
    }
}

/// One call that reached a tool, and what the tool returned.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Recorded {
    /// `terminal`, `files.read`, `files.write` or `web`.
    pub tool: String,
    pub input: String,
    pub result: Result<String, String>,
}

/// A whole session on disk: enough to run it again without a model, a shell or a network.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct SessionFile {
    pub task: String,
    pub turns: Vec<Turn>,
    pub calls: Vec<Recorded>,
}

impl SessionFile {
    pub fn parse(json: &str) -> Result<Self, String> {
        serde_json::from_str(json).map_err(|error| format!("invalid session file: {error}"))
    }

    /// The replay bindings for this session, composed into an operator.
    pub fn operator(&self) -> ReplayOperator {
        let tape = |prefix: &str| Tape {
            calls: self
                .calls
                .iter()
                .filter(|call| call.tool.starts_with(prefix))
                .cloned()
                .collect(),
            next: Cell::new(0),
        };
        Operator::new(
            ScriptedModel {
                turns: self.turns.clone(),
                next: Cell::new(0),
            },
            ReplayTerminal {
                tape: tape("terminal"),
            },
            ReplayFiles {
                tape: tape("files."),
            },
            ReplayWeb::new(
                self.calls
                    .iter()
                    .filter(|call| call.tool == "web")
                    .map(|call| (call.input.clone(), call.result.clone())),
            ),
        )
    }
}

pub type ReplayOperator = Operator<ScriptedModel, ReplayTerminal, ReplayFiles, ReplayWeb>;

/// Recorded calls for one tool, handed back in order.
#[derive(Debug)]
struct Tape {
    calls: Vec<Recorded>,
    next: Cell<usize>,
}

impl Tape {
    /// The recorded result of the next call, provided it is the call being made now. A
    /// session that asks for something else has diverged from its recording.
    fn play(&self, tool: &str, input: &str) -> Result<String, String> {
        let Some(call) = self.calls.get(self.next.get()) else {
            return Err(format!(
                "replay diverged: nothing more was recorded, but {tool} {input:?} was asked"
            ));
        };
        if call.tool != tool || call.input != input {
            return Err(format!(
                "replay diverged: recorded {} {:?}, but {tool} {input:?} was asked",
                call.tool, call.input
            ));
        }
        self.next.set(self.next.get() + 1);
        call.result.clone()
    }
}

/// Proposes the recorded turns in order, whatever happened in between.
#[binding(port = "agent.model", mode = "replay")]
#[derive(Debug)]
pub struct ScriptedModel {
    turns: Vec<Turn>,
    next: Cell<usize>,
}

#[binding]
impl Model for ScriptedModel {
    fn next(&self, _task: &str, _history: &[Exchange]) -> Result<Turn, String> {
        let turn = self
            .turns
            .get(self.next.get())
            .cloned()
            .ok_or("the recorded session has no more turns")?;
        self.next.set(self.next.get() + 1);
        Ok(turn)
    }
}

#[binding(port = "tools.terminal", mode = "replay")]
#[derive(Debug)]
pub struct ReplayTerminal {
    tape: Tape,
}

#[binding]
impl Terminal for ReplayTerminal {
    fn run(&self, command: &str) -> Result<String, String> {
        self.tape.play("terminal", command)
    }
}

#[binding(port = "tools.files", mode = "replay")]
#[derive(Debug)]
pub struct ReplayFiles {
    tape: Tape,
}

#[binding]
impl Files for ReplayFiles {
    fn read(&self, path: &str) -> Result<String, String> {
        self.tape.play("files.read", path)
    }
    fn write(&self, path: &str, _content: &str) -> Result<String, String> {
        self.tape.play("files.write", path)
    }
}

/// The approval the shell and file-write policies ask for.
pub const OPERATOR_APPROVAL: &str = "operator";

/// The five policies, compiled from the YAML files in `velocity/policies/`.
pub fn policies() -> Vec<Policy> {
    [
        include_str!("../velocity/policies/agent.think.yaml"),
        include_str!("../velocity/policies/agent.shell.yaml"),
        include_str!("../velocity/policies/agent.file.write.yaml"),
        include_str!("../velocity/policies/agent.file.read.yaml"),
        include_str!("../velocity/policies/agent.web.yaml"),
    ]
    .into_iter()
    .map(|yaml| {
        compile_policy_yaml(yaml)
            .expect("bundled policy compiles")
            .policy
    })
    .collect()
}

/// Which implementation is bound to each port of the app.
pub struct Bindings {
    pub model: BindingDescriptor,
    pub terminal: BindingDescriptor,
    pub files: BindingDescriptor,
    pub web: BindingDescriptor,
    pub host: BindingDescriptor,
}

impl Bindings {
    /// Everything replayed from a recording, with no window.
    pub fn replay() -> Self {
        let operator = ReplayOperator::VELOCITY_COMPONENT_ID;
        Self {
            model: ScriptedModel::velocity_binding(operator),
            terminal: ReplayTerminal::velocity_binding(operator),
            files: ReplayFiles::velocity_binding(operator),
            web: ReplayWeb::velocity_binding(operator),
            host: HeadlessHost::velocity_binding(Shell::<HeadlessHost>::VELOCITY_COMPONENT_ID),
        }
    }
}

/// The composition root: the operator's four ports and the UI shell's host port.
pub fn composition(bindings: Bindings) -> CompositionDescriptor {
    let port = |id: &str, contract: &str| PortDescriptor {
        id: id.into(),
        contract: contract.into(),
        dispatch: DispatchMode::Static,
        lifecycle: Lifecycle::Transient,
        thread_safety: ThreadSafety::Local,
    };
    CompositionDescriptor {
        id: "control-room".into(),
        components: vec![
            ReplayOperator::velocity_component(),
            Shell::<HeadlessHost>::velocity_component(),
        ],
        ports: vec![
            port("agent.model", "Model"),
            port("tools.terminal", "Terminal"),
            port("tools.files", "Files"),
            web::port(),
            Shell::<HeadlessHost>::host_port(),
        ],
        bindings: vec![
            bindings.model,
            bindings.terminal,
            bindings.files,
            bindings.web,
            bindings.host,
        ],
        policy_hash: "control-room-policies-v1".into(),
        guards: Vec::new(),
    }
}

/// What `cargo velocity check` tracks: the app with everything replayed, and the archive of
/// the files the command line names, held in memory. The app runs under [`composition`]; the
/// archive has a monitor of its own, built from [`archive::composition`]. `check` reads this
/// from the library's test binary.
#[velocity::composition]
pub fn tracked() -> CompositionDescriptor {
    let mut tracked = composition(Bindings::replay());
    let archive = archive::composition::<archive::MemoryArchive>();
    tracked.components.extend(archive.components);
    tracked.ports.extend(archive.ports);
    tracked.bindings.extend(archive.bindings);
    tracked
}

#[cfg(test)]
mod tests {
    use super::*;
    use example_ui::{Runtime, Session};
    use velocity::{Denial, LocalTransitionMonitor, Outcome as Settled, TransitionMonitor};

    type Room = Runtime<
        ControlRoom<ScriptedModel, ReplayTerminal, ReplayFiles, ReplayWeb>,
        LocalTransitionMonitor,
    >;

    const RUN: &str = "root/decision/run";
    const APPROVE: &str = "root/decision/buttons/approve";
    const DENY: &str = "root/decision/buttons/deny";

    fn bundled() -> SessionFile {
        SessionFile::parse(include_str!("../sessions/fix-the-build.json")).expect("bundled session")
    }

    fn room(session: &SessionFile) -> Room {
        let monitor = LocalTransitionMonitor::new(&composition(Bindings::replay()), policies())
            .expect("valid composition and policies");
        let app = ControlRoom::new(
            session.operator(),
            Session::new("test-session", "control-room-test"),
            session.task.clone(),
            &policies(),
        );
        Runtime::new(app, monitor).expect("first frame draws")
    }

    fn statuses(room: &Room) -> Vec<(String, Status)> {
        room.app()
            .entries()
            .iter()
            .filter(|entry| entry.lane != Lane::Model)
            .map(|entry| (entry.title.clone(), entry.status.clone()))
            .collect()
    }

    #[test]
    fn nothing_happens_until_the_operator_starts_the_agent() {
        let room = room(&bundled());
        assert_eq!(room.frame().text("root/head/state"), Some("Ready"));
        assert_eq!(room.frame().clickable(), [RUN]);
        assert!(room.monitor().events().is_empty());
    }

    #[test]
    fn the_agent_stops_at_the_first_action_that_needs_approval() {
        let mut room = room(&bundled());
        room.click(RUN).expect("run");
        assert_eq!(
            room.frame().text("root/head/state"),
            Some("Waiting for you")
        );
        assert_eq!(
            room.frame().text("root/decision/action"),
            Some("shell: cargo test")
        );
        // The model was asked once and nothing has touched the shell.
        assert_eq!(room.monitor().events().len(), 1);
        assert_eq!(
            room.monitor().events()[0].request.transition,
            "agent.think.v1"
        );
        assert_eq!(
            room.frame().text("root/ledger/waiting"),
            Some("waiting: shell: cargo test")
        );
    }

    #[test]
    fn reads_and_fetches_run_without_asking_and_writes_wait() {
        let mut room = room(&bundled());
        room.replay(&[RUN, APPROVE])
            .expect("run, approve the test run");
        // After the approved shell call, the read and the fetch ran on their own and the agent
        // is now waiting on the file write.
        assert_eq!(
            statuses(&room),
            [
                ("shell: cargo test".to_owned(), Status::Applied),
                ("read src/parse.rs".to_owned(), Status::Applied),
                (
                    "get https://doc.rust-lang.org/std/num/enum.IntErrorKind.html".to_owned(),
                    Status::Applied
                ),
            ]
        );
        assert_eq!(
            room.frame().text("root/decision/action"),
            Some("write src/parse.rs (193 bytes)")
        );
        assert!(
            room.frame()
                .text("root/decision/preview")
                .is_some_and(|preview| preview.contains("input.trim().parse()"))
        );
    }

    #[test]
    fn the_whole_session_is_governed_recorded_and_replayable() {
        let session = bundled();
        let mut room = room(&session);
        room.replay(&[RUN, APPROVE, APPROVE, APPROVE, DENY, APPROVE, APPROVE])
            .expect("the demo clicks apply");

        assert_eq!(room.frame().text("root/head/state"), Some("Finished"));
        assert_eq!(
            room.frame().text("root/budgets"),
            Some("think 9/12   shell 3/3   write 1/5   read 1/20   web 1/2")
        );
        let acted = statuses(&room);
        assert_eq!(acted.len(), 8);
        // The operator declined the force push, so it never reached the shell.
        assert_eq!(
            acted[5],
            (
                "shell: git push --force origin main".to_owned(),
                Status::Denied(Denial::Approval)
            )
        );
        // The operator approved the publish, but the policy's shell budget was already spent.
        assert_eq!(
            acted[7],
            (
                "shell: cargo publish".to_owned(),
                Status::Denied(Denial::Budget)
            )
        );

        // Every step is in the evidence chain, in order, and the chain verifies.
        let events = room.monitor().events();
        assert_eq!(events.len(), 17);
        assert_eq!(
            events
                .iter()
                .filter(|event| matches!(event.outcome, Settled::Denied { .. }))
                .count(),
            2
        );
        assert!(room.monitor().verify(&room.monitor().checkpoint()).is_ok());
        for (entry, event) in room.app().entries().iter().zip(events) {
            assert_eq!(
                entry.evidence.as_ref().map(|e| &e.event_hash),
                Some(&event.hash)
            );
        }

        // What was recorded is exactly the session that was replayed.
        assert_eq!(room.app().recording(), session);
        room.trace().export("fix-the-build").expect("trace exports");
    }

    #[test]
    fn declining_everything_leaves_the_tools_untouched() {
        let mut room = room(&bundled());
        room.click(RUN).expect("run");
        while room.app().waiting().is_some() {
            room.click(DENY).expect("deny");
        }
        // The scripted agent keeps proposing; every write and shell call is refused, and the
        // refusals are recorded. Its read and fetch need no approval and still run.
        assert!(
            statuses(&room)
                .iter()
                .filter(|(title, _)| title.starts_with("shell") || title.starts_with("write"))
                .all(|(_, status)| *status == Status::Denied(Denial::Approval))
        );
        let recording = room.app().recording();
        assert_eq!(
            recording
                .calls
                .iter()
                .map(|call| call.tool.as_str())
                .collect::<Vec<_>>(),
            ["files.read", "web"]
        );
        assert_eq!(room.frame().text("root/head/state"), Some("Finished"));
        room.trace()
            .export("decline-everything")
            .expect("trace exports");
    }

    #[test]
    fn the_thinking_budget_halts_an_agent_that_never_finishes() {
        let mut session = bundled();
        let read = Turn {
            call_id: "loop".into(),
            note: "Reading it again.".into(),
            proposal: Proposal::ReadFile {
                path: "src/parse.rs".into(),
            },
        };
        session.turns = vec![read; 30];
        session.calls = vec![
            Recorded {
                tool: "files.read".into(),
                input: "src/parse.rs".into(),
                result: Ok("fn main() {}".into()),
            };
            30
        ];
        let mut room = room(&session);
        room.click(RUN).expect("run");
        assert_eq!(room.frame().text("root/head/state"), Some("Halted"));
        assert_eq!(
            room.frame().text("root/decision/summary"),
            Some("Stopped: The policy budget for this kind of action is spent.")
        );
        // Twelve thoughts and twelve reads ran; the thirteenth thought was refused.
        assert_eq!(room.monitor().events().len(), 25);
        assert_eq!(
            room.app().outcome(),
            Some(&Outcome::Halted(
                "The policy budget for this kind of action is spent.".into()
            ))
        );
    }

    #[test]
    fn a_session_that_departs_from_its_recording_fails_loudly() {
        let mut session = bundled();
        session.calls[0].input = "cargo build".into();
        let mut room = room(&session);
        room.replay(&[RUN, APPROVE]).expect("run, approve");
        let (title, status) = statuses(&room).remove(0);
        assert_eq!(
            (title.as_str(), status),
            ("shell: cargo test", Status::Failed)
        );
        room.click("root/ledger/step-1")
            .expect("select the failed step");
        assert_eq!(
            room.frame().text("root/lower/detail/output"),
            Some(
                "replay diverged: recorded terminal \"cargo build\", but terminal \"cargo test\" was asked"
            )
        );
    }

    #[test]
    fn clicking_a_block_shows_its_evidence_and_clicking_again_hides_it() {
        let mut room = room(&bundled());
        room.replay(&[RUN, APPROVE, "root/ledger/step-1"])
            .expect("clicks apply");
        assert_eq!(
            room.frame().text("root/lower/detail/title"),
            Some("shell: cargo test")
        );
        let evidence = room
            .frame()
            .text("root/lower/detail/evidence")
            .expect("evidence shown");
        assert!(evidence.starts_with("Ledger entry 2, event "));
        room.click("root/ledger/step-1").expect("deselect");
        assert_eq!(
            room.frame().text("root/lower/detail/hint"),
            Some("Click a block to see its evidence.")
        );
    }
}
