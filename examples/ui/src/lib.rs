//! A small app model for Velocity user interfaces, built as a Velocity component.
//!
//! An app is a value that draws itself into a [`View`] and reacts to messages in
//! [`App::on`]. Drawing produces a plain [`Frame`]: a keyed tree of text, buttons, toggles and
//! progress bars. Nothing here draws pixels.
//!
//! [`Shell`] is the component that runs an app. What presents its frames and supplies its clicks
//! is the `ui.host` port: [`HeadlessHost`] is a replay binding that clicks a fixed list of
//! paths, and `EguiHost` (the `window` feature) is the production binding over eframe. The
//! composition names the host binding, so every ledger entry records which one was in use.
//! A [`Runtime`] is the shell's inner loop, also usable directly to step an app in a test.
//!
//! Messages that do something privileged call a `#[transition]` method on a component, using the
//! monitor the runtime hands to `on`. Each message also appends a step to the runtime's
//! [`Trace`]: what was sent, a hash of the view it produced, and where the monitor's evidence
//! chain stood afterwards. A trace is the record of a UI behavior, tied to the ledger.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use velocity::{
    Checkpoint, DispatchMode, Lifecycle, PortDescriptor, ThreadSafety, TransitionMonitor, binding,
    component,
};
use velocity_store::{Object, ObjectId, ObjectKind, Store, StoreError};

#[cfg(feature = "egui")]
pub mod egui_view;
pub mod scene3d;

/// An application: state that can draw itself and react to messages.
pub trait App {
    type Msg: Clone + Serialize;

    /// Describes the current view. Must not change state: it runs after every message.
    fn draw(&self, view: &mut View<Self::Msg>);

    /// Applies one message. Privileged work goes through `monitor`.
    fn on<M: TransitionMonitor>(&mut self, msg: Self::Msg, monitor: &mut M);
}

/// One element of a frame. `path` is its key joined to its ancestors' keys with `/`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Node<Msg> {
    pub key: String,
    pub path: String,
    pub kind: Kind<Msg>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub enum Kind<Msg> {
    Col(Vec<Node<Msg>>),
    Row(Vec<Node<Msg>>),
    Text(String),
    Button {
        label: String,
        enabled: bool,
        msg: Msg,
    },
    Toggle {
        label: String,
        checked: bool,
        msg: Msg,
    },
    /// A fraction from 0 to 1.
    Progress(f32),
    /// A title, drawn larger than text.
    Heading(String),
    /// Boxes in space, drawn in perspective. `blocks` holds only [`Kind::Block`] nodes, and
    /// each link joins two of them by key.
    Scene {
        blocks: Vec<Node<Msg>>,
        links: Vec<(String, String)>,
    },
    /// One box in a scene. Y is up.
    Block {
        label: String,
        center: [f32; 3],
        size: [f32; 3],
        tone: Tone,
        selected: bool,
        /// Sent when the block is clicked, if it can be.
        msg: Option<Msg>,
    },
}

/// What a block stands for, which decides its color.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum Tone {
    Neutral,
    Good,
    Bad,
    Warn,
    /// Something proposed that has not happened yet.
    Pending,
    Accent,
}

impl Tone {
    pub fn rgb(self) -> [u8; 3] {
        match self {
            Self::Neutral => [124, 134, 156],
            Self::Good => [46, 196, 124],
            Self::Bad => [238, 82, 83],
            Self::Warn => [242, 178, 56],
            Self::Pending => [132, 146, 255],
            Self::Accent => [64, 186, 242],
        }
    }
}

/// How a scene is looked at: the camera's turn around it and height above it, in radians, and
/// a zoom factor where larger is farther away.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Orbit {
    pub yaw: f32,
    pub pitch: f32,
    pub zoom: f32,
}

impl Default for Orbit {
    fn default() -> Self {
        Self {
            yaw: 0.4,
            pitch: 0.5,
            zoom: 1.0,
        }
    }
}

/// Reduces a scene's blocks and links to flat shapes for a surface of `viewport` size. The
/// window and [`Frame::scene_svg`] both paint exactly this.
pub fn draw_scene<Msg>(
    blocks: &[Node<Msg>],
    links: &[(String, String)],
    orbit: Orbit,
    viewport: [f32; 2],
) -> scene3d::Drawing {
    use scene3d::{Camera, Cuboid, Drawing, Label, Line, Quad};
    let parts: Vec<(Cuboid, Tone, bool, &str)> = blocks
        .iter()
        .filter_map(|node| match &node.kind {
            Kind::Block {
                label,
                center,
                size,
                tone,
                selected,
                ..
            } => Some((
                Cuboid {
                    center: *center,
                    size: *size,
                },
                *tone,
                *selected,
                label.as_str(),
            )),
            _ => None,
        })
        .collect();
    let cuboids: Vec<Cuboid> = parts.iter().map(|part| part.0).collect();
    let mut camera = Camera::fitting(&cuboids, orbit.yaw, orbit.pitch, viewport);
    camera.distance *= orbit.zoom;
    let mut drawing = Drawing::default();
    let mut line = |from: [f32; 3], to: [f32; 3], color: [u8; 4], width: f32| {
        if let (Some((from, _)), Some((to, _))) =
            (camera.project(from, viewport), camera.project(to, viewport))
        {
            drawing.lines.push(Line {
                from,
                to,
                color,
                width,
            });
        }
    };

    // A floor grid one unit apart, a little wider than the blocks.
    let span = |axis: usize| {
        let low = cuboids
            .iter()
            .map(|c| c.center[axis] - c.size[axis] / 2.0)
            .fold(-1.0, f32::min);
        let high = cuboids
            .iter()
            .map(|c| c.center[axis] + c.size[axis] / 2.0)
            .fold(1.0, f32::max);
        ((low - 1.0).floor() as i32, (high + 1.0).ceil() as i32)
    };
    let ((x0, x1), (z0, z1)) = (span(0), span(2));
    const GRID: [u8; 4] = [150, 170, 255, 34];
    for x in x0..=x1 {
        line(
            [x as f32, 0.0, z0 as f32],
            [x as f32, 0.0, z1 as f32],
            GRID,
            1.0,
        );
    }
    for z in z0..=z1 {
        line(
            [x0 as f32, 0.0, z as f32],
            [x1 as f32, 0.0, z as f32],
            GRID,
            1.0,
        );
    }
    let index_of = |key: &String| blocks.iter().position(|block| block.key == *key);
    for (from, to) in links {
        if let (Some(from), Some(to)) = (index_of(from), index_of(to)) {
            line(
                cuboids[from].center,
                cuboids[to].center,
                [168, 180, 255, 170],
                1.6,
            );
        }
    }

    for face in camera.faces(&cuboids, viewport) {
        let (_, tone, selected, _) = parts[face.cuboid];
        let lit = |channel: u8, light: f32| (channel as f32 * light).round() as u8;
        let [r, g, b] = tone.rgb();
        let opacity = if tone == Tone::Pending { 120 } else { 255 };
        drawing.quads.push(Quad {
            points: face.points,
            fill: [
                lit(r, face.light),
                lit(g, face.light),
                lit(b, face.light),
                opacity,
            ],
            outline: if selected {
                [255, 255, 255, 255]
            } else {
                [lit(r, 0.3), lit(g, 0.3), lit(b, 0.3), 255]
            },
            block: face.cuboid,
        });
    }
    for (cuboid, tone, selected, label) in &parts {
        drawing
            .anchors
            .push(camera.project(cuboid.center, viewport).map(|(at, _)| at));
        if *selected || *tone == Tone::Pending {
            let above = [
                cuboid.center[0],
                cuboid.center[1] + cuboid.size[1] / 2.0 + 0.3,
                cuboid.center[2],
            ];
            if let Some((mut at, _)) = camera.project(above, viewport) {
                // Keep the whole label on the surface, taking a character as about 7 wide.
                let half = (label.chars().count() as f32 * 3.5 + 6.0).min(viewport[0] / 2.0);
                at[0] = at[0].clamp(half, viewport[0] - half);
                at[1] = at[1].max(16.0);
                drawing.labels.push(Label {
                    at,
                    text: (*label).to_owned(),
                });
            }
        }
    }
    drawing
}

/// A box to add to a scene.
#[derive(Clone, Debug, PartialEq)]
pub struct BlockSpec<Msg> {
    pub label: String,
    pub center: [f32; 3],
    pub size: [f32; 3],
    pub tone: Tone,
    pub selected: bool,
    pub msg: Option<Msg>,
}

/// What an app draws into. Keys name a node among its siblings and must be unique there.
pub struct View<Msg> {
    path: Vec<String>,
    levels: Vec<Vec<Node<Msg>>>,
    links: Vec<(String, String)>,
    error: Option<UiError>,
}

impl<Msg> View<Msg> {
    fn new() -> Self {
        Self {
            path: Vec::new(),
            levels: vec![Vec::new()],
            links: Vec::new(),
            error: None,
        }
    }

    /// Children laid out top to bottom.
    pub fn col(&mut self, key: &str, children: impl FnOnce(&mut Self)) {
        let children = self.group(key, children);
        self.push(key, Kind::Col(children));
    }

    /// Children laid out left to right.
    pub fn row(&mut self, key: &str, children: impl FnOnce(&mut Self)) {
        let children = self.group(key, children);
        self.push(key, Kind::Row(children));
    }

    pub fn text(&mut self, key: &str, text: impl Into<String>) {
        self.push(key, Kind::Text(text.into()));
    }

    /// A button that sends `msg` when clicked.
    pub fn button(&mut self, key: &str, label: impl Into<String>, msg: Msg) {
        self.button_enabled(key, label, true, msg);
    }

    /// A button that can only be clicked while `enabled` is true.
    pub fn button_enabled(&mut self, key: &str, label: impl Into<String>, enabled: bool, msg: Msg) {
        self.push(
            key,
            Kind::Button {
                label: label.into(),
                enabled,
                msg,
            },
        );
    }

    /// An on/off control that sends `msg` when clicked.
    pub fn toggle(&mut self, key: &str, label: impl Into<String>, checked: bool, msg: Msg) {
        self.push(
            key,
            Kind::Toggle {
                label: label.into(),
                checked,
                msg,
            },
        );
    }

    /// A progress bar. `fraction` is clamped to the range 0 to 1.
    pub fn progress(&mut self, key: &str, fraction: f32) {
        let fraction = if fraction.is_nan() {
            0.0
        } else {
            fraction.clamp(0.0, 1.0)
        };
        self.push(key, Kind::Progress(fraction));
    }

    pub fn heading(&mut self, key: &str, text: impl Into<String>) {
        self.push(key, Kind::Heading(text.into()));
    }

    /// Boxes in space. Inside `contents`, add them with [`View::block`] and join them with
    /// [`View::link`]; anything else drawn there is an error.
    pub fn scene(&mut self, key: &str, contents: impl FnOnce(&mut Self)) {
        let outer = std::mem::take(&mut self.links);
        let blocks = self.group(key, contents);
        let links = std::mem::replace(&mut self.links, outer);
        if self.error.is_none() {
            let known = |name: &String| blocks.iter().any(|block| block.key == *name);
            if let Some(stray) = blocks
                .iter()
                .find(|node| !matches!(node.kind, Kind::Block { .. }))
            {
                self.error = Some(UiError::InvalidScene(format!(
                    "{} is not a block",
                    stray.path
                )));
            } else if let Some((from, to)) = links.iter().find(|(a, b)| !known(a) || !known(b)) {
                self.error = Some(UiError::InvalidScene(format!(
                    "the link {from} to {to} names a block that scene {key} does not have"
                )));
            }
        }
        self.push(key, Kind::Scene { blocks, links });
    }

    /// One box in the enclosing scene.
    pub fn block(&mut self, key: &str, block: BlockSpec<Msg>) {
        self.push(
            key,
            Kind::Block {
                label: block.label,
                center: block.center,
                size: block.size,
                tone: block.tone,
                selected: block.selected,
                msg: block.msg,
            },
        );
    }

    /// A line between two blocks of the enclosing scene, named by key.
    pub fn link(&mut self, from: &str, to: &str) {
        self.links.push((from.to_owned(), to.to_owned()));
    }

    fn group(&mut self, key: &str, children: impl FnOnce(&mut Self)) -> Vec<Node<Msg>> {
        self.path.push(key.to_owned());
        self.levels.push(Vec::new());
        children(self);
        self.path.pop();
        self.levels.pop().unwrap_or_default()
    }

    fn push(&mut self, key: &str, kind: Kind<Msg>) {
        let mut path = self.path.join("/");
        if !path.is_empty() {
            path.push('/');
        }
        path.push_str(key);
        let Some(siblings) = self.levels.last_mut() else {
            return;
        };
        if self.error.is_none() {
            if key.is_empty() || key.contains('/') {
                self.error = Some(UiError::InvalidKey(path.clone()));
            } else if siblings.iter().any(|node| node.key == key) {
                self.error = Some(UiError::DuplicateKey(path.clone()));
            }
        }
        siblings.push(Node {
            key: key.to_owned(),
            path,
            kind,
        });
    }
}

/// One drawn view: the whole node tree at a point in time.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(transparent)]
pub struct Frame<Msg> {
    pub nodes: Vec<Node<Msg>>,
}

impl<Msg> Frame<Msg> {
    fn draw<A: App<Msg = Msg>>(app: &A) -> Result<Self, UiError> {
        let mut view = View::new();
        app.draw(&mut view);
        match view.error {
            Some(error) => Err(error),
            None => Ok(Self {
                nodes: view.levels.pop().unwrap_or_default(),
            }),
        }
    }

    /// The node at `path`, such as `root/card/tests`.
    pub fn find(&self, path: &str) -> Option<&Node<Msg>> {
        fn search<'a, Msg>(nodes: &'a [Node<Msg>], path: &str) -> Option<&'a Node<Msg>> {
            nodes.iter().find_map(|node| {
                if node.path == path {
                    return Some(node);
                }
                match &node.kind {
                    Kind::Col(children)
                    | Kind::Row(children)
                    | Kind::Scene {
                        blocks: children, ..
                    } if path.starts_with(&format!("{}/", node.path)) => search(children, path),
                    _ => None,
                }
            })
        }
        search(&self.nodes, path)
    }

    /// The visible text of a text node, or the label of a button or toggle.
    pub fn text(&self, path: &str) -> Option<&str> {
        match &self.find(path)?.kind {
            Kind::Text(text) | Kind::Heading(text) => Some(text),
            Kind::Button { label, .. } | Kind::Toggle { label, .. } | Kind::Block { label, .. } => {
                Some(label)
            }
            _ => None,
        }
    }

    /// Whether the toggle at `path` is on. `None` when there is no toggle there.
    pub fn checked(&self, path: &str) -> Option<bool> {
        match &self.find(path)?.kind {
            Kind::Toggle { checked, .. } => Some(*checked),
            _ => None,
        }
    }

    /// Whether the button at `path` can be clicked. `None` when there is no button there.
    pub fn enabled(&self, path: &str) -> Option<bool> {
        match &self.find(path)?.kind {
            Kind::Button { enabled, .. } => Some(*enabled),
            _ => None,
        }
    }

    /// A picture of the scene at `path` as SVG, seen from the default angle. This is how a
    /// test or an agent looks at a scene without a window.
    pub fn scene_svg(&self, path: &str, viewport: [f32; 2]) -> Option<String> {
        match &self.find(path)?.kind {
            Kind::Scene { blocks, links } => {
                Some(draw_scene(blocks, links, Orbit::default(), viewport).svg(viewport))
            }
            _ => None,
        }
    }

    /// The paths of everything that can be clicked right now.
    pub fn clickable(&self) -> Vec<&str> {
        fn collect<'a, Msg>(nodes: &'a [Node<Msg>], found: &mut Vec<&'a str>) {
            for node in nodes {
                match &node.kind {
                    Kind::Col(children)
                    | Kind::Row(children)
                    | Kind::Scene {
                        blocks: children, ..
                    } => collect(children, found),
                    Kind::Button { enabled: true, .. }
                    | Kind::Toggle { .. }
                    | Kind::Block { msg: Some(_), .. } => {
                        found.push(&node.path);
                    }
                    _ => (),
                }
            }
        }
        let mut found = Vec::new();
        collect(&self.nodes, &mut found);
        found
    }

    /// The frame as indented text, one node per line. Meant for test failures and for agents
    /// reading what the app currently shows.
    pub fn outline(&self) -> String {
        fn write<Msg>(nodes: &[Node<Msg>], depth: usize, out: &mut String) {
            for node in nodes {
                out.push_str(&"  ".repeat(depth));
                match &node.kind {
                    Kind::Col(children) | Kind::Row(children) => {
                        let name = if matches!(node.kind, Kind::Col(_)) {
                            "col"
                        } else {
                            "row"
                        };
                        out.push_str(&format!("{name} {}\n", node.key));
                        write(children, depth + 1, out);
                    }
                    Kind::Text(text) => out.push_str(&format!("text {} {text:?}\n", node.key)),
                    Kind::Button { label, enabled, .. } => {
                        let state = if *enabled { "" } else { " (disabled)" };
                        out.push_str(&format!("button {}{state} {label:?}\n", node.key));
                    }
                    Kind::Toggle { label, checked, .. } => {
                        let mark = if *checked { "[x]" } else { "[ ]" };
                        out.push_str(&format!("toggle {} {mark} {label:?}\n", node.key));
                    }
                    Kind::Progress(fraction) => out.push_str(&format!(
                        "progress {} {}%\n",
                        node.key,
                        (fraction * 100.0).round()
                    )),
                    Kind::Heading(text) => {
                        out.push_str(&format!("heading {} {text:?}\n", node.key));
                    }
                    Kind::Scene { blocks, links } => {
                        out.push_str(&format!(
                            "scene {} ({} blocks, {} links)\n",
                            node.key,
                            blocks.len(),
                            links.len()
                        ));
                        write(blocks, depth + 1, out);
                    }
                    Kind::Block {
                        label,
                        tone,
                        selected,
                        ..
                    } => {
                        let mark = if *selected { " (selected)" } else { "" };
                        out.push_str(&format!("block {} {tone:?}{mark} {label:?}\n", node.key));
                    }
                }
            }
        }
        let mut out = String::new();
        write(&self.nodes, 0, &mut out);
        out
    }
}

impl<Msg: Serialize> Frame<Msg> {
    /// A hash of everything in the frame, including the message each control would send.
    pub fn hash(&self) -> Result<String, UiError> {
        digest(self)
    }
}

/// How a message reached the app.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum Action {
    /// The control at this path was clicked.
    Click { path: String },
    /// The message was sent directly, with no control involved.
    Send,
}

/// One message and what followed from it.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Step {
    pub action: Action,
    pub message: serde_json::Value,
    /// Hash of the frame drawn after the message was applied.
    pub view: String,
    /// That frame as text, so two traces can be compared line by line.
    pub outline: String,
    /// The monitor's evidence chain after the message was applied. A step that ran a governed
    /// transition advances `sequence`.
    pub ledger: Checkpoint,
}

/// The record of one run of an app: every message, the view it led to, and the position of the
/// evidence chain at each step. Two runs with equal traces behaved identically.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Trace {
    /// Hash of the first frame, before any message.
    pub initial_view: String,
    /// The first frame as text.
    pub initial_outline: String,
    pub steps: Vec<Step>,
}

impl Trace {
    pub fn hash(&self) -> Result<String, UiError> {
        digest(self)
    }

    /// Publishes the trace as an immutable store object, so a verification result can name it.
    pub fn store(&self, store: &Store) -> Result<ObjectId, UiError> {
        let payload =
            serde_json::to_vec(self).map_err(|error| UiError::Encode(error.to_string()))?;
        store
            .put(&Object {
                kind: ObjectKind::Trace,
                payload,
            })
            .map_err(|error: StoreError| UiError::Store(error.to_string()))
    }

    /// Writes the trace where `cargo-velocity` collects it, so the verification result of the
    /// test that produced it names it. Does nothing, and returns `None`, when the test is not
    /// running under `cargo-velocity` (`VELOCITY_TRACE_DIR` is unset).
    pub fn export(&self, name: &str) -> Result<Option<PathBuf>, UiError> {
        velocity::export_record(name, &self.record(name)?).map_err(UiError::Export)
    }

    /// Writes the trace to `<directory>/<name>.json`, in the same bytes [`Trace::store`]
    /// publishes, so both give the same object ID.
    pub fn export_to(&self, directory: &Path, name: &str) -> Result<PathBuf, UiError> {
        // Writing evidence where `cargo-velocity` collects it is the framework's: this crate
        // makes no file of its own.
        velocity::export_record_to(directory, name, &self.record(name)?).map_err(UiError::Export)
    }

    /// The bytes that are exported under `name`, which has to be a plain one.
    fn record(&self, name: &str) -> Result<Vec<u8>, UiError> {
        let plain = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
        if name.is_empty() || !name.chars().all(plain) {
            return Err(UiError::Export(format!(
                "trace name {name:?} must be letters, digits, '-' or '_'"
            )));
        }
        serde_json::to_vec(self).map_err(|error| UiError::Encode(error.to_string()))
    }

    /// The clicks in this trace, in order, ready to pass to [`Runtime::replay`].
    pub fn clicks(&self) -> Vec<&str> {
        self.steps
            .iter()
            .filter_map(|step| match &step.action {
                Action::Click { path } => Some(path.as_str()),
                Action::Send => None,
            })
            .collect()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum UiError {
    /// Two siblings share this key.
    DuplicateKey(String),
    /// A key is empty or contains `/`.
    InvalidKey(String),
    /// Nothing is drawn at this path.
    NoSuchNode {
        path: String,
        clickable: Vec<String>,
    },
    /// The node at this path is not a button or toggle.
    NotClickable(String),
    /// The button at this path is disabled.
    Disabled(String),
    Encode(String),
    Store(String),
    /// A scene holds something other than blocks, or a link names a block it does not have.
    InvalidScene(String),
    /// The trace could not be written for `cargo-velocity` to collect.
    Export(String),
    /// The host could not present the app, for example because no window could be opened.
    Host(String),
}

impl std::fmt::Display for UiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DuplicateKey(path) => write!(f, "two sibling nodes share the key at {path}"),
            Self::InvalidKey(path) => {
                write!(f, "the key at {path:?} is empty or contains a slash")
            }
            Self::NoSuchNode { path, clickable } => write!(
                f,
                "nothing is drawn at {path}; clickable now: {}",
                clickable.join(", ")
            ),
            Self::NotClickable(path) => write!(f, "{path} is not a button or toggle"),
            Self::Disabled(path) => write!(f, "the button at {path} is disabled"),
            Self::Encode(message) => write!(f, "encode: {message}"),
            Self::Store(message) => write!(f, "store: {message}"),
            Self::InvalidScene(message) => write!(f, "scene: {message}"),
            Self::Export(message) => write!(f, "export: {message}"),
            Self::Host(message) => write!(f, "host: {message}"),
        }
    }
}

impl std::error::Error for UiError {}

/// Drives an app with no window: draw, click, send, and record the trace.
pub struct Runtime<A: App, M: TransitionMonitor> {
    app: A,
    monitor: M,
    frame: Frame<A::Msg>,
    trace: Trace,
}

impl<A: App, M: TransitionMonitor> Runtime<A, M> {
    pub fn new(app: A, monitor: M) -> Result<Self, UiError> {
        let frame = Frame::draw(&app)?;
        let trace = Trace {
            initial_view: frame.hash()?,
            initial_outline: frame.outline(),
            steps: Vec::new(),
        };
        Ok(Self {
            app,
            monitor,
            frame,
            trace,
        })
    }

    pub fn app(&self) -> &A {
        &self.app
    }

    pub fn monitor(&self) -> &M {
        &self.monitor
    }

    /// The view as currently drawn.
    pub fn frame(&self) -> &Frame<A::Msg> {
        &self.frame
    }

    pub fn trace(&self) -> &Trace {
        &self.trace
    }

    /// Clicks the button or toggle at `path`.
    pub fn click(&mut self, path: &str) -> Result<(), UiError> {
        let node = self.frame.find(path).ok_or_else(|| UiError::NoSuchNode {
            path: path.to_owned(),
            clickable: self
                .frame
                .clickable()
                .into_iter()
                .map(str::to_owned)
                .collect(),
        })?;
        let msg = match &node.kind {
            Kind::Button { enabled: false, .. } => return Err(UiError::Disabled(path.to_owned())),
            Kind::Button { msg, .. }
            | Kind::Toggle { msg, .. }
            | Kind::Block { msg: Some(msg), .. } => msg.clone(),
            _ => return Err(UiError::NotClickable(path.to_owned())),
        };
        self.dispatch(
            Action::Click {
                path: path.to_owned(),
            },
            msg,
        )
    }

    /// Sends a message that no control produced, such as a timer or an external event.
    pub fn send(&mut self, msg: A::Msg) -> Result<(), UiError> {
        self.dispatch(Action::Send, msg)
    }

    /// Clicks each path in order, stopping at the first one that cannot be clicked.
    pub fn replay(&mut self, clicks: &[&str]) -> Result<(), UiError> {
        clicks.iter().try_for_each(|path| self.click(path))
    }

    fn dispatch(&mut self, action: Action, msg: A::Msg) -> Result<(), UiError> {
        let message = serde_json::to_value(&msg)
            .map(velocity::sorted_keys)
            .map_err(|error| UiError::Encode(error.to_string()))?;
        self.app.on(msg, &mut self.monitor);
        self.frame = Frame::draw(&self.app)?;
        self.trace.steps.push(Step {
            action,
            message,
            view: self.frame.hash()?,
            outline: self.frame.outline(),
            ledger: self.monitor.checkpoint(),
        });
        Ok(())
    }

    /// Ends the run, returning the app, the monitor and the recorded trace.
    pub fn finish(self) -> (A, M, Trace) {
        (self.app, self.monitor, self.trace)
    }
}

/// The `ui.host` port: whatever presents an app's frames and turns input into clicks.
pub trait Host {
    /// Presents the runtime's app until the host is finished with it, then hands it back with
    /// every click applied and recorded in its trace.
    fn run<A, M>(&self, runtime: Runtime<A, M>) -> Result<Runtime<A, M>, UiError>
    where
        A: App + 'static,
        M: TransitionMonitor + 'static;
}

/// A host with no window: it clicks a fixed list of paths in order. This is the binding tests
/// and coding agents use.
#[binding(port = "ui.host", mode = "replay")]
#[derive(Clone, Debug, Default)]
pub struct HeadlessHost {
    clicks: Vec<String>,
}

impl HeadlessHost {
    pub fn new(clicks: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self {
            clicks: clicks.into_iter().map(Into::into).collect(),
        }
    }
}

#[binding]
impl Host for HeadlessHost {
    fn run<A, M>(&self, mut runtime: Runtime<A, M>) -> Result<Runtime<A, M>, UiError>
    where
        A: App + 'static,
        M: TransitionMonitor + 'static,
    {
        for path in &self.clicks {
            runtime.click(path)?;
        }
        Ok(runtime)
    }
}

/// The component that runs an app on whichever host its `ui.host` port is bound to.
#[component(id = "UiShell")]
pub struct Shell<H> {
    #[port("ui.host")]
    host: H,
}

#[component]
impl<H: Host> Shell<H> {
    pub fn new(host: H) -> Self {
        Self { host }
    }

    /// Draws the app's first frame and hands it to the host. Returns the finished runtime: its
    /// last frame, the app, the monitor and the trace of the run.
    pub fn run<A, M>(&self, app: A, monitor: M) -> Result<Runtime<A, M>, UiError>
    where
        A: App + 'static,
        M: TransitionMonitor + 'static,
    {
        let runtime = Runtime::new(app, monitor)?;
        // The host is where the app runs, not an action the app takes: every click it delivers
        // is governed by the transition it leads to. So the host is used outside the monitor,
        // and only the host.
        velocity::outside_monitor("ui.host", || self.host.run(runtime))
    }

    /// The `ui.host` port descriptor for a composition.
    pub fn host_port() -> PortDescriptor {
        PortDescriptor {
            id: "ui.host".into(),
            contract: "Host".into(),
            dispatch: DispatchMode::Static,
            lifecycle: Lifecycle::Transient,
            thread_safety: ThreadSafety::Local,
        }
    }
}

/// Builds the `Invocation` for each governed action a user takes in one sitting. It lives in
/// `velocity` so that code without a UI can use it too.
pub use velocity::Session;

fn digest(value: &impl Serialize) -> Result<String, UiError> {
    let bytes = serde_json::to_vec(value).map_err(|error| UiError::Encode(error.to_string()))?;
    Ok(Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}
