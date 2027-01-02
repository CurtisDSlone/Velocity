# example-ui

An example library: an app model for user interfaces built on Velocity. It is not part of the framework; the other examples that have a front end depend on it. It does not draw pixels: an existing toolkit does that. It gives an app a shape that a coding agent can drive without a window, and it ties what the user did to the monitor's ledger.

## The model

An app is a value with two functions:

```rust
impl App for Checklist {
    type Msg = Msg;

    fn draw(&self, v: &mut View<Msg>) {
        v.col("root", |v| {
            v.text("count", format!("{} of 4", self.done()));
            v.toggle("tests", "Tests pass", self.tests, Msg::ToggleTests);
            v.button_enabled("publish", "Publish", self.ready(), Msg::Publish);
        });
    }

    fn on<M: TransitionMonitor>(&mut self, msg: Msg, monitor: &mut M) {
        match msg {
            Msg::ToggleTests => self.tests = !self.tests,
            Msg::Publish => {
                let invocation = self.session.invocation(monitor, "publish");
                self.result = self.desk.publish(monitor, &invocation, self.version.clone());
            }
        }
    }
}
```

`draw` produces a `Frame`: a keyed tree of columns, rows, text, buttons, toggles and progress bars. Every node has a path such as `root/publish`. Ordinary messages just change state. A message that does something privileged calls a `#[transition]` method, so the monitor decides whether it runs and records the decision.

## Built as a Velocity component

`Shell` is a `#[component]` with one port, `ui.host`: whatever presents frames and supplies clicks. `HeadlessHost` is its replay binding and clicks a fixed list of paths; `EguiHost` is its production binding. The composition names the host binding, so each ledger entry records which host was in use.

```rust
let finished = Shell::new(HeadlessHost::new(["root/tests", "root/publish"])).run(app, monitor)?;
```

`Runtime` is the shell's inner loop. Use it directly to step an app one click at a time in a test.

## Driving it without a window

```rust
let mut desk = Runtime::new(app, monitor)?;
desk.replay(&["root/tests", "root/publish"])?;
assert_eq!(desk.frame().text("root/status"), Some("v1.4.0 is out. Ledger entry 1."));
```

- `frame().outline()` prints the view as indented text, one node per line.
- `click(path)` fails with a specific error for a missing, disabled or non-clickable node; a missing node lists what can be clicked.
- `trace()` is the record of the run: each message, a hash of the view it produced, and the position of the monitor's evidence chain afterwards. Equal traces mean identical behavior. `Trace::store` publishes it as an immutable store object.
- `trace().export("name")` hands the trace to `cargo-velocity`, which stores it and names it in the test's verification result. Outside `cargo-velocity` it does nothing. Once a trace has a baseline, `cargo velocity check` reports a later difference as `changed` with the diff, and `verify --full` fails on it. Each step carries the view as text, so the diff shows the lines that changed.

`View::scene` draws boxes in space, joined by links. Each block is a keyed node: it has a label, a tone that decides its color, and optionally a message it sends when clicked, so `click("root/ledger/step-3")` works headlessly. `frame().scene_svg(path, size)` returns a picture of the scene, drawn by the same projection the window uses. In the window, dragging orbits the camera and scrolling zooms; the camera is not part of the frame and never appears in a trace.

`Session` builds the `Invocation` for each governed action: a fresh request ID, the artifact, the approval, and the monitor's current state version. It is `velocity::Session`, re-exported here, so code without a UI uses the same type.

## Drawing it

| Feature | Adds |
|---|---|
| `egui` | `egui_view::render(frame, ui)`: draws a frame into an egui `Ui` and returns the clicked controls. No window system needed. |
| `window` | `egui_view::EguiHost`: the production `ui.host` binding, a native window through eframe. |

The crates are pinned to egui and eframe 0.35, the newest release that builds on Rust 1.92.

## Example

[`examples/release-checklist`](../../examples/release-checklist/) is a release checklist whose Publish button is a governed transition that needs the `release-manager` approval.

```text
cargo test -p velocity-release-checklist
cargo run -p velocity-release-checklist -- --store=/tmp/checklist-store --clicks=root/card/item-3,root/publish
cargo run -p velocity-release-checklist -- --store=/tmp/checklist-store --approval=release-manager --clicks=root/card/item-3,root/publish
cargo run -p velocity-release-checklist --features window -- --store=/tmp/checklist-store --approval=release-manager
```

The first run is denied and the second publishes; both are entries in the same ledger.

## Not included

Styling, themes, text input, lists, images, animation, keyboard shortcuts and accessibility metadata. The node set is deliberately small; add a node kind when an app needs one.
