use example_ui::{HeadlessHost, Host, Session, Shell};
use velocity::{LocalTransitionMonitor, StoreTransitionMonitor, TransitionMonitor};
use velocity_control_room::archive::{self, Archive, DiskArchive};
use velocity_control_room::{
    Bindings, ControlRoom, Files, Model, Operator, SessionFile, Terminal, Web, composition,
    policies, tracked,
};
use velocity_store::Store;

const BUNDLED_SESSION: &str = include_str!("../sessions/fix-the-build.json");
const USAGE: &str = "\
usage: velocity-control-room [options]

Replays the bundled recorded session unless told otherwise.

  --session=<file>     replay this recorded session
  --live               drive the agent with Claude (build with --features live)
  --task=<text>        the task for a live agent
  --workspace=<dir>    where a live agent's shell and files work (default: .)
  --model=<id>         the Claude model for a live agent
  --record=<file>      save the session so it can be replayed
  --clicks=<a,b,...>   click these paths with no window, then exit
  --unattended=<a,b>   no window: approve file writes and shell commands that start
                       with one of these prefixes, and decline every other one
  --snapshot=<file>    save a picture of the 3D ledger as SVG
  --store=<dir>        the Velocity store (default: .velocity-store)
  --composition        print the replay composition as JSON

Without --clicks the app opens a window (build with --features window).";

fn flag(name: &str) -> Option<String> {
    let prefix = format!("--{name}=");
    std::env::args()
        .skip(1)
        .find_map(|arg| arg.strip_prefix(&prefix).map(str::to_owned))
}

fn switch(name: &str) -> bool {
    std::env::args()
        .skip(1)
        .any(|arg| arg == format!("--{name}"))
}

fn fail(message: impl std::fmt::Display) -> ! {
    eprintln!("velocity-control-room: {message}");
    std::process::exit(1);
}

/// The files the command line names, read and written through the archive's port. Its monitor
/// is held in memory: a session is read before the run's own monitor is open, and what is
/// saved afterwards is no action of the agent's.
struct Desk {
    archive: Archive<DiskArchive>,
    monitor: LocalTransitionMonitor,
    session: Session,
}

impl Desk {
    fn open() -> Self {
        Self {
            archive: Archive { files: DiskArchive },
            monitor: LocalTransitionMonitor::new(
                &archive::composition::<DiskArchive>(),
                archive::policies(),
            )
            .unwrap_or_else(|error| fail(error)),
            session: Session::new("desk", concat!("control-room@", env!("CARGO_PKG_VERSION"))),
        }
    }

    fn load(mut self, path: String) -> String {
        let call = self.session.invocation(&self.monitor, "load");
        match self.archive.load(&mut self.monitor, &call, path) {
            Ok(read) => read.output,
            Err(error) => fail(archive::reason(error)),
        }
    }

    fn save(mut self, path: &str, content: String) {
        let call = self.session.invocation(&self.monitor, "save");
        if let Err(error) = self
            .archive
            .save(&mut self.monitor, &call, path.to_owned(), content)
        {
            fail(archive::reason(error));
        }
    }
}

fn main() {
    if switch("help") {
        println!("{USAGE}");
        return;
    }
    if switch("composition") {
        println!("{}", tracked().to_json());
        return;
    }
    if switch("live") {
        live();
    } else {
        let json = match flag("session") {
            Some(path) => Desk::open().load(path),
            None => BUNDLED_SESSION.to_owned(),
        };
        let session = SessionFile::parse(&json).unwrap_or_else(|error| fail(error));
        present(session.operator(), Bindings::replay(), session.task.clone());
    }
}

#[cfg(feature = "live")]
fn live() {
    use velocity_control_room::claude::ClaudeModel;
    use velocity_control_room::production::{DiskFiles, ProcessTerminal, UreqWeb};

    let workspace = flag("workspace").unwrap_or_else(|| ".".into());
    let task =
        flag("task").unwrap_or_else(|| fail("--live needs --task=<what the agent should do>"));
    let model = ClaudeModel::from_env(flag("model")).unwrap_or_else(|error| fail(error));
    let mut bindings = Bindings::replay();
    let operator =
        <Operator<ClaudeModel, ProcessTerminal, DiskFiles, UreqWeb>>::VELOCITY_COMPONENT_ID;
    bindings.model = ClaudeModel::velocity_binding(operator);
    bindings.terminal = ProcessTerminal::velocity_binding(operator);
    bindings.files = DiskFiles::velocity_binding(operator);
    bindings.web = UreqWeb::velocity_binding(operator);
    present(
        Operator::new(
            model,
            ProcessTerminal::new(&workspace),
            DiskFiles::new(&workspace),
            UreqWeb,
        ),
        bindings,
        task,
    );
}

#[cfg(not(feature = "live"))]
fn live() {
    fail("built without the live agent; rebuild with --features live (needs Rust 1.94.1 or later)");
}

/// A host with no person at it. It starts the agent, approves file writes and the shell
/// commands on its list, and declines everything else until the session ends.
#[velocity::binding(port = "ui.host", mode = "fake")]
struct Unattended {
    allowed: Vec<String>,
}

#[velocity::binding]
impl Host for Unattended {
    fn run<A, Mon>(
        &self,
        mut runtime: example_ui::Runtime<A, Mon>,
    ) -> Result<example_ui::Runtime<A, Mon>, example_ui::UiError>
    where
        A: example_ui::App + 'static,
        Mon: TransitionMonitor + 'static,
    {
        const RUN: &str = "root/decision/run";
        const APPROVE: &str = "root/decision/buttons/approve";
        const DENY: &str = "root/decision/buttons/deny";
        loop {
            let clickable = runtime.frame().clickable();
            let next = if clickable.contains(&RUN) {
                RUN
            } else if clickable.contains(&APPROVE) {
                let action = runtime.frame().text("root/decision/action").unwrap_or("");
                let approved = match action.strip_prefix("shell: ") {
                    Some(command) => self
                        .allowed
                        .iter()
                        .any(|prefix| command.starts_with(prefix)),
                    None => action.starts_with("write "),
                };
                eprintln!("{} {action}", if approved { "approve" } else { "decline" });
                if approved { APPROVE } else { DENY }
            } else {
                return Ok(runtime);
            };
            runtime.click(next)?;
        }
    }
}

/// Picks the host: headless when clicks are given, a window otherwise.
fn present<M, T, F, W>(operator: Operator<M, T, F, W>, bindings: Bindings, task: String)
where
    M: Model + 'static,
    T: Terminal + 'static,
    F: Files + 'static,
    W: Web + 'static,
{
    if let Some(allowed) = flag("unattended") {
        let mut bindings = bindings;
        bindings.host = Unattended::velocity_binding(Shell::<Unattended>::VELOCITY_COMPONENT_ID);
        let allowed = allowed.split(',').map(str::to_owned).collect();
        return run(Unattended { allowed }, operator, bindings, task);
    }
    match flag("clicks") {
        Some(clicks) => {
            let clicks = clicks.split(',').filter(|path| !path.is_empty());
            run(HeadlessHost::new(clicks), operator, bindings, task);
        }
        None => open_window(operator, bindings, task),
    }
}

#[cfg(feature = "window")]
fn open_window<M, T, F, W>(operator: Operator<M, T, F, W>, mut bindings: Bindings, task: String)
where
    M: Model + 'static,
    T: Terminal + 'static,
    F: Files + 'static,
    W: Web + 'static,
{
    use example_ui::egui_view::EguiHost;
    bindings.host = EguiHost::velocity_binding(Shell::<EguiHost>::VELOCITY_COMPONENT_ID);
    run(
        EguiHost::new("Agent control room", [1040.0, 860.0]),
        operator,
        bindings,
        task,
    );
}

#[cfg(not(feature = "window"))]
fn open_window<M, T, F, W>(_: Operator<M, T, F, W>, _: Bindings, _: String) {
    fail(
        "built without a window; pass --clicks=root/decision/run or rebuild with --features window",
    );
}

/// Composes the app with the given host, runs it, and reports what happened.
fn run<H, M, T, F, W>(host: H, operator: Operator<M, T, F, W>, bindings: Bindings, task: String)
where
    H: Host,
    M: Model + 'static,
    T: Terminal + 'static,
    F: Files + 'static,
    W: Web + 'static,
{
    let store_dir = flag("store").unwrap_or_else(|| ".velocity-store".into());
    let store = Store::open(&store_dir).unwrap_or_else(|error| fail(error));
    let expected = store
        .read_ref("composition/current")
        .unwrap_or_else(|error| fail(error));
    composition(bindings)
        .select(&store, expected.as_ref())
        .unwrap_or_else(|error| fail(error));
    let policies = policies();
    let monitor = StoreTransitionMonitor::open(&store_dir, policies.clone())
        .unwrap_or_else(|error| fail(error));

    // Request IDs must not repeat across runs on one store, so the session is named after the
    // ledger position it starts from.
    let session = Session::new(
        format!("session-at-{}", monitor.checkpoint().sequence),
        concat!("control-room@", env!("CARGO_PKG_VERSION")),
    );
    let app = ControlRoom::new(operator, session, task, &policies);

    let finished = Shell::new(host)
        .run(app, monitor)
        .unwrap_or_else(|error| fail(error));
    print!("{}", finished.frame().outline());
    if let Some(path) = flag("snapshot") {
        let picture = finished
            .frame()
            .scene_svg("root/ledger", [1000.0, 420.0])
            .expect("the control room draws a ledger scene");
        Desk::open().save(&path, picture);
        println!("snapshot={path}");
    }
    if let Some(path) = flag("record") {
        let recording = serde_json::to_string_pretty(&finished.app().recording())
            .expect("a session serializes");
        Desk::open().save(&path, recording);
        println!("recording={path}");
    }
    let (_, monitor, trace) = finished.finish();
    monitor.verify_store().unwrap_or_else(|error| fail(error));
    let trace_id = trace.store(&store).unwrap_or_else(|error| fail(error));
    println!(
        "steps={}\nledger_entries={}\ntrace={}",
        trace.steps.len(),
        monitor.checkpoint().sequence,
        trace_id.as_str()
    );
}
