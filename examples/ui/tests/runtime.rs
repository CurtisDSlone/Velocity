//! The runtime and view builder, without a toolkit.

use example_ui::{Action, App, HeadlessHost, Runtime, Session, Shell, UiError, View};
use serde::Serialize;
use velocity::{CompositionDescriptor, LocalTransitionMonitor, TransitionMonitor};
use velocity_store::{ObjectKind, Store};

#[derive(Clone, Debug, PartialEq, Serialize)]
enum Msg {
    Add(u32),
    Reset,
}

struct Counter {
    count: u32,
    duplicate_keys: bool,
}

impl App for Counter {
    type Msg = Msg;

    fn draw(&self, v: &mut View<Msg>) {
        v.col("root", |v| {
            v.text("count", format!("Clicked {} times", self.count));
            v.row("buttons", |v| {
                v.button("add", "Add one", Msg::Add(1));
                v.button_enabled("reset", "Reset", self.count > 0, Msg::Reset);
                if self.duplicate_keys && self.count > 0 {
                    v.button("add", "Add again", Msg::Add(1));
                }
            });
        });
    }

    fn on<M: TransitionMonitor>(&mut self, msg: Msg, _monitor: &mut M) {
        match msg {
            Msg::Add(n) => self.count += n,
            Msg::Reset => self.count = 0,
        }
    }
}

fn monitor() -> LocalTransitionMonitor {
    let composition = CompositionDescriptor {
        id: "counter".into(),
        components: Vec::new(),
        ports: Vec::new(),
        bindings: Vec::new(),
        policy_hash: "none".into(),
        guards: Vec::new(),
    };
    LocalTransitionMonitor::new(&composition, Vec::new()).expect("empty monitor")
}

fn counter() -> Runtime<Counter, LocalTransitionMonitor> {
    Runtime::new(
        Counter {
            count: 0,
            duplicate_keys: false,
        },
        monitor(),
    )
    .expect("first frame draws")
}

#[test]
fn clicks_and_sent_messages_update_the_view_and_the_trace() {
    let mut counter = counter();
    assert_eq!(counter.frame().clickable(), ["root/buttons/add"]);
    counter.click("root/buttons/add").expect("add");
    counter.send(Msg::Add(4)).expect("send");
    assert_eq!(counter.frame().text("root/count"), Some("Clicked 5 times"));
    assert_eq!(counter.frame().enabled("root/buttons/reset"), Some(true));

    let trace = counter.trace();
    assert_eq!(trace.steps.len(), 2);
    assert_eq!(
        trace.steps[0].action,
        Action::Click {
            path: "root/buttons/add".into()
        }
    );
    assert_eq!(trace.steps[1].action, Action::Send);
    assert_eq!(trace.steps[1].message, serde_json::json!({ "Add": 4 }));
    assert_ne!(trace.initial_view, trace.steps[0].view);
    assert_eq!(trace.steps[1].view, counter.frame().hash().expect("hash"));
    // Nothing here is governed, so the ledger never moves.
    assert!(trace.steps.iter().all(|step| step.ledger.sequence == 0));
}

#[test]
fn clicks_that_cannot_happen_are_errors_and_change_nothing() {
    let mut counter = counter();
    assert_eq!(
        counter.click("root/buttons/reset"),
        Err(UiError::Disabled("root/buttons/reset".into()))
    );
    assert_eq!(
        counter.click("root/count"),
        Err(UiError::NotClickable("root/count".into()))
    );
    assert!(matches!(
        counter.click("root/buttons"),
        Err(UiError::NotClickable(_))
    ));
    assert!(matches!(
        counter.click("root/missing"),
        Err(UiError::NoSuchNode { .. })
    ));
    assert!(counter.trace().steps.is_empty());
    assert_eq!(counter.app().count, 0);
}

#[test]
fn duplicate_sibling_keys_are_reported() {
    let mut counter = Runtime::new(
        Counter {
            count: 0,
            duplicate_keys: true,
        },
        monitor(),
    )
    .expect("first frame has no duplicate yet");
    assert_eq!(
        counter.click("root/buttons/add"),
        Err(UiError::DuplicateKey("root/buttons/add".into()))
    );
}

#[test]
fn a_trace_is_stored_as_an_immutable_object() {
    let mut counter = counter();
    counter.click("root/buttons/add").expect("add");
    let (_, _, trace) = counter.finish();
    let path = std::env::temp_dir().join(format!("example-ui-trace-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    let store = Store::open(&path).expect("open store");
    let id = trace.store(&store).expect("store trace");
    assert_eq!(id, trace.store(&store).expect("same trace, same object"));
    let object = store.get(&id).expect("read trace back");
    assert_eq!(object.kind, ObjectKind::Trace);
    let read: example_ui::Trace = serde_json::from_slice(&object.payload).expect("decode trace");
    assert_eq!(read, trace);

    // An exported trace is the same bytes, so collecting it gives the same object.
    let file = trace.export_to(&path, "counter-add").expect("export");
    let exported = velocity_store::Object {
        kind: ObjectKind::Trace,
        payload: std::fs::read(file).expect("read export"),
    };
    assert_eq!(exported.id(), id);
    assert!(matches!(
        trace.export_to(&path, "../escape"),
        Err(UiError::Export(_))
    ));
    let _ = std::fs::remove_dir_all(path);
}

#[test]
fn a_session_numbers_its_requests_and_tracks_the_state_version() {
    let monitor = monitor();
    let mut session = Session::new("desk-7", "build-9").with_approval("release-manager");
    let first = session.invocation(&monitor, "publish");
    let second = session.invocation(&monitor, "publish");
    assert_eq!(first.request_id, "desk-7/publish-1");
    assert_eq!(first.idempotency_key, first.request_id);
    assert_eq!(second.request_id, "desk-7/publish-2");
    assert_eq!(first.artifact, "build-9");
    assert_eq!(first.approval.as_deref(), Some("release-manager"));
    assert_eq!(first.expected_state_version, 0);
}

#[test]
fn the_shell_is_a_component_whose_host_is_a_bound_port() {
    let component = Shell::<HeadlessHost>::velocity_component();
    assert_eq!(component.id, "UiShell");
    assert_eq!(component.required_ports, ["ui.host"]);
    assert!(component.transitions.is_empty());

    let binding = HeadlessHost::velocity_binding(&component.id);
    assert_eq!(binding.port, "ui.host");
    assert_eq!(binding.implementation, "HeadlessHost");
    assert_eq!(binding.mode, velocity::BindingMode::Replay);
    assert_eq!(binding.crate_name, "example-ui");

    // A composition with the shell, its port and the headless binding is valid.
    let composition = CompositionDescriptor {
        id: "counter".into(),
        components: vec![component],
        ports: vec![Shell::<HeadlessHost>::host_port()],
        bindings: vec![binding],
        policy_hash: "none".into(),
        guards: Vec::new(),
    };
    assert_eq!(composition.validate(), Ok(()));
}

#[test]
fn the_shell_runs_an_app_on_its_host() {
    let shell = Shell::new(HeadlessHost::new(["root/buttons/add", "root/buttons/add"]));
    let app = Counter {
        count: 0,
        duplicate_keys: false,
    };
    let finished = shell.run(app, monitor()).expect("replay applies");
    assert_eq!(finished.app().count, 2);
    assert_eq!(finished.trace().clicks(), ["root/buttons/add"; 2]);

    let stuck = Shell::new(HeadlessHost::new(["root/buttons/reset"]));
    let app = Counter {
        count: 0,
        duplicate_keys: false,
    };
    assert_eq!(
        stuck.run(app, monitor()).err(),
        Some(UiError::Disabled("root/buttons/reset".into()))
    );
}
