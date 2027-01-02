use example_ui::{HeadlessHost, Host, Session, Shell};
use velocity::{BindingDescriptor, StoreTransitionMonitor, TransitionMonitor};
use velocity_release_checklist::{
    Checklist, RecordingPublisher, ReleaseDesk, composition, headless_binding, policy, tracked,
};
use velocity_store::Store;

fn flag(name: &str) -> Option<String> {
    let prefix = format!("--{name}=");
    std::env::args()
        .skip(1)
        .find_map(|arg| arg.strip_prefix(&prefix).map(str::to_owned))
}

fn main() {
    // The composition `cargo velocity check` tracks, as JSON, for a person to read.
    if std::env::args().any(|arg| arg == "--composition") {
        println!("{}", tracked().to_json());
        return;
    }
    match flag("clicks") {
        // Headless: click the given comma-separated paths, as a test or an agent would.
        Some(clicks) => run(HeadlessHost::new(clicks.split(',')), headless_binding()),
        None => open_window(),
    }
}

#[cfg(feature = "window")]
fn open_window() {
    use example_ui::egui_view::EguiHost;
    run(
        EguiHost::new("Release checklist", [400.0, 350.0]),
        EguiHost::velocity_binding(Shell::<EguiHost>::VELOCITY_COMPONENT_ID),
    );
}

#[cfg(not(feature = "window"))]
fn open_window() {
    eprintln!(
        "built without a window; pass --clicks=root/card/item-3,root/publish or rebuild with --features window"
    );
    std::process::exit(2);
}

/// Composes the app with the given host, runs it, and reports what happened.
fn run<H: Host>(host: H, host_binding: BindingDescriptor) {
    let store_dir = flag("store").unwrap_or_else(|| ".velocity-store".into());
    let store = Store::open(&store_dir).expect("open Velocity store");
    let expected = store
        .read_ref("composition/current")
        .expect("read composition ref");
    composition(host_binding)
        .select(&store, expected.as_ref())
        .expect("select composition");
    let monitor = StoreTransitionMonitor::open(&store_dir, vec![policy()])
        .expect("open store-backed monitor");

    // Request IDs must not repeat across runs on one store, so the session is named after the
    // ledger position it starts from.
    let mut session = Session::new(
        format!("session-at-{}", monitor.checkpoint().sequence),
        concat!("release-checklist@", env!("CARGO_PKG_VERSION")),
    );
    if let Some(approval) = flag("approval") {
        session = session.with_approval(approval);
    }
    let app = Checklist::new(
        ReleaseDesk::new(RecordingPublisher::default()),
        session,
        flag("version").unwrap_or_else(|| "v1.4.0".into()),
    );

    let finished = match Shell::new(host).run(app, monitor) {
        Ok(finished) => finished,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    print!("{}", finished.frame().outline());
    let (_, monitor, trace) = finished.finish();
    monitor.verify_store().expect("verify transition evidence");
    let trace_id = trace.store(&store).expect("store trace");
    println!(
        "steps={}\nledger_entries={}\ntrace={}",
        trace.steps.len(),
        monitor.checkpoint().sequence,
        trace_id.as_str()
    );
}
