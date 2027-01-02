//! Draws a [`Frame`] with egui. The toolkit does the layout, text and input; this module only
//! maps frame nodes onto egui widgets and reports which controls were clicked.

use crate::{Frame, Kind, Node};

/// A control the user clicked during one egui pass.
#[derive(Clone, Debug, PartialEq)]
pub struct Clicked<Msg> {
    pub path: String,
    pub msg: Msg,
}

/// Draws `frame` into `ui` and returns the controls clicked during this pass.
pub fn render<Msg: Clone>(frame: &Frame<Msg>, ui: &mut egui::Ui) -> Vec<Clicked<Msg>> {
    let mut clicked = Vec::new();
    render_nodes(&frame.nodes, ui, &mut clicked, &mut |_, _| ());
    clicked
}

/// `placed` is told where each control ended up, so a test can aim a pointer at it.
fn render_nodes<Msg: Clone>(
    nodes: &[Node<Msg>],
    ui: &mut egui::Ui,
    clicked: &mut Vec<Clicked<Msg>>,
    placed: &mut dyn FnMut(&str, egui::Rect),
) {
    for node in nodes {
        ui.push_id(&node.key, |ui| match &node.kind {
            Kind::Col(children) => {
                ui.vertical(|ui| render_nodes(children, ui, clicked, placed));
            }
            Kind::Row(children) => {
                ui.horizontal(|ui| render_nodes(children, ui, clicked, placed));
            }
            Kind::Text(text) => {
                ui.label(text);
            }
            Kind::Button {
                label,
                enabled,
                msg,
            } => {
                let response = ui.add_enabled(*enabled, egui::Button::new(label));
                placed(&node.path, response.rect);
                if response.clicked() {
                    clicked.push(Clicked {
                        path: node.path.clone(),
                        msg: msg.clone(),
                    });
                }
            }
            Kind::Toggle {
                label,
                checked,
                msg,
            } => {
                // The app owns the state: draw a copy and report the click as a message.
                let mut shown = *checked;
                let response = ui.checkbox(&mut shown, label);
                placed(&node.path, response.rect);
                if response.clicked() {
                    clicked.push(Clicked {
                        path: node.path.clone(),
                        msg: msg.clone(),
                    });
                }
            }
            Kind::Progress(fraction) => {
                ui.add(egui::ProgressBar::new(*fraction));
            }
            Kind::Heading(text) => {
                ui.heading(text);
            }
            Kind::Scene { blocks, links } => scene(blocks, links, ui, clicked, placed),
            // Blocks are only drawn by the scene that holds them.
            Kind::Block { .. } => (),
        });
    }
}

const SCENE_HEIGHT: f32 = 340.0;

fn color(c: [u8; 4]) -> egui::Color32 {
    egui::Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3])
}

/// Draws a scene in perspective. Dragging orbits the camera, scrolling zooms, and it turns
/// slowly by itself while the pointer is elsewhere. The camera is the window's own state:
/// it is not part of the frame, so it never shows up in a trace.
fn scene<Msg: Clone>(
    blocks: &[Node<Msg>],
    links: &[(String, String)],
    ui: &mut egui::Ui,
    clicked: &mut Vec<Clicked<Msg>>,
    placed: &mut dyn FnMut(&str, egui::Rect),
) {
    let size = egui::vec2(ui.available_width().max(240.0), SCENE_HEIGHT);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
    let id = ui.id().with("orbit");
    let default = crate::Orbit::default();
    let [mut yaw, mut pitch, mut zoom] = ui.data(|data| data.get_temp::<[f32; 3]>(id)).unwrap_or([
        default.yaw,
        default.pitch,
        default.zoom,
    ]);
    if response.dragged() {
        let delta = response.drag_delta();
        yaw -= delta.x * 0.008;
        pitch = (pitch + delta.y * 0.006).clamp(0.08, 1.35);
    } else if response.hovered() {
        let scroll = ui.input(|input| input.smooth_scroll_delta.y);
        zoom = (zoom * (1.0 - scroll * 0.002)).clamp(0.45, 3.0);
    } else {
        yaw += ui.input(|input| input.stable_dt).min(0.05) * 0.1;
        ui.ctx().request_repaint();
    }
    ui.data_mut(|data| data.insert_temp(id, [yaw, pitch, zoom]));

    let orbit = crate::Orbit { yaw, pitch, zoom };
    let drawing = crate::draw_scene(blocks, links, orbit, [rect.width(), rect.height()]);
    let at = |point: [f32; 2]| rect.min + egui::vec2(point[0], point[1]);
    let painter = ui.painter_at(rect);
    let [r, g, b] = crate::scene3d::BACKGROUND;
    painter.rect_filled(rect, 8.0, egui::Color32::from_rgb(r, g, b));
    for line in &drawing.lines {
        painter.line_segment(
            [at(line.from), at(line.to)],
            egui::Stroke::new(line.width, color(line.color)),
        );
    }
    for quad in &drawing.quads {
        painter.add(egui::Shape::convex_polygon(
            quad.points.iter().map(|point| at(*point)).collect(),
            color(quad.fill),
            egui::Stroke::new(1.0, color(quad.outline)),
        ));
    }
    let write = |position: egui::Pos2, text: &str| {
        painter.text(
            position,
            egui::Align2::CENTER_BOTTOM,
            text,
            egui::FontId::proportional(13.0),
            egui::Color32::WHITE,
        );
    };
    for label in &drawing.labels {
        write(at(label.at), &label.text);
    }

    let under = |position: egui::Pos2| {
        let local = position - rect.min;
        drawing.hit([local.x, local.y]).map(|index| &blocks[index])
    };
    // Name whatever the pointer rests on.
    if let Some(position) = response.hover_pos()
        && let Some(Node {
            kind:
                Kind::Block {
                    label,
                    selected: false,
                    ..
                },
            ..
        }) = under(position)
    {
        write(position - egui::vec2(0.0, 10.0), label);
    }
    for (block, anchor) in blocks.iter().zip(&drawing.anchors) {
        if let (Kind::Block { msg: Some(_), .. }, Some(anchor)) = (&block.kind, anchor) {
            placed(
                &block.path,
                egui::Rect::from_center_size(at(*anchor), egui::vec2(4.0, 4.0)),
            );
        }
    }
    if response.clicked()
        && let Some(position) = response.interact_pointer_pos()
        && let Some(block) = under(position)
        && let Kind::Block { msg: Some(msg), .. } = &block.kind
    {
        clicked.push(Clicked {
            path: block.path.clone(),
            msg: msg.clone(),
        });
    }
}

/// The production `ui.host` binding: a native window drawn by eframe.
#[cfg(feature = "window")]
#[velocity::binding(
    port = "ui.host",
    mode = "production",
    crate_name = "eframe",
    crate_version = "0.35"
)]
#[derive(Clone, Debug)]
pub struct EguiHost {
    title: String,
    size: [f32; 2],
}

#[cfg(feature = "window")]
impl EguiHost {
    /// A window with this title and inner size in points.
    pub fn new(title: impl Into<String>, size: [f32; 2]) -> Self {
        Self {
            title: title.into(),
            size,
        }
    }
}

#[cfg(feature = "window")]
#[velocity::binding]
impl crate::Host for EguiHost {
    /// Opens the window and returns the runtime when it closes.
    fn run<A, M>(
        &self,
        runtime: crate::Runtime<A, M>,
    ) -> Result<crate::Runtime<A, M>, crate::UiError>
    where
        A: crate::App + 'static,
        M: velocity::TransitionMonitor + 'static,
    {
        use std::cell::RefCell;
        use std::rc::Rc;

        let shared = Rc::new(RefCell::new(runtime));
        let window = Rc::clone(&shared);
        let options = eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default().with_inner_size(self.size),
            ..Default::default()
        };
        eframe::run_ui_native(&self.title, options, move |ui, _frame| {
            let mut runtime = window.borrow_mut();
            for click in render(runtime.frame(), ui) {
                // The click came from the frame just drawn, so it can only fail if drawing the
                // next frame does. Say so and keep the window open on the last good frame.
                if let Err(error) = runtime.click(&click.path) {
                    eprintln!("example-ui: {error}");
                }
            }
        })
        .map_err(|error| crate::UiError::Host(error.to_string()))?;
        Rc::try_unwrap(shared)
            .map(RefCell::into_inner)
            .map_err(|_| crate::UiError::Host("the window still holds the runtime".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{App, Runtime, View};
    use std::collections::BTreeMap;
    use velocity::{CompositionDescriptor, LocalTransitionMonitor, TransitionMonitor};

    struct Counter {
        count: u32,
        armed: bool,
    }

    #[derive(Clone, Debug, PartialEq, serde::Serialize)]
    enum Msg {
        Add,
        Arm,
    }

    impl App for Counter {
        type Msg = Msg;

        fn draw(&self, v: &mut View<Msg>) {
            v.col("root", |v| {
                v.text("count", format!("Clicked {} times", self.count));
                v.progress("bar", self.count as f32 / 4.0);
                v.row("controls", |v| {
                    v.toggle("arm", "Armed", self.armed, Msg::Arm);
                    v.button_enabled("add", "Add one", self.armed, Msg::Add);
                });
                v.scene("space", |v| {
                    v.block(
                        "cube",
                        crate::BlockSpec {
                            label: "Arm".into(),
                            center: [0.0, 0.5, 0.0],
                            size: [1.0, 1.0, 1.0],
                            tone: crate::Tone::Accent,
                            selected: self.armed,
                            msg: Some(Msg::Arm),
                        },
                    );
                });
            });
        }

        fn on<M: TransitionMonitor>(&mut self, msg: Msg, _monitor: &mut M) {
            match msg {
                Msg::Add => self.count += 1,
                Msg::Arm => self.armed = !self.armed,
            }
        }
    }

    fn runtime() -> Runtime<Counter, LocalTransitionMonitor> {
        let composition = CompositionDescriptor {
            id: "counter".into(),
            components: Vec::new(),
            ports: Vec::new(),
            bindings: Vec::new(),
            policy_hash: "none".into(),
            guards: Vec::new(),
        };
        let monitor = LocalTransitionMonitor::new(&composition, Vec::new()).expect("empty monitor");
        Runtime::new(
            Counter {
                count: 0,
                armed: false,
            },
            monitor,
        )
        .expect("first frame draws")
    }

    /// Runs one egui pass with the given pointer events and applies the resulting clicks.
    fn pass(
        ctx: &egui::Context,
        runtime: &mut Runtime<Counter, LocalTransitionMonitor>,
        events: Vec<egui::Event>,
    ) -> BTreeMap<String, egui::Rect> {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(400.0, 500.0),
            )),
            events,
            ..Default::default()
        };
        let mut rects = BTreeMap::new();
        let mut clicked = Vec::new();
        let _ = ctx.run_ui(input, |ui| {
            render_nodes(
                &runtime.frame().nodes,
                ui,
                &mut clicked,
                &mut |path, rect| {
                    rects.insert(path.to_owned(), rect);
                },
            );
        });
        for click in clicked {
            runtime.click(&click.path).expect("click applies");
        }
        rects
    }

    fn click_at(
        ctx: &egui::Context,
        runtime: &mut Runtime<Counter, LocalTransitionMonitor>,
        path: &str,
    ) {
        let position = pass(ctx, runtime, Vec::new())[path].center();
        let button = |pressed| egui::Event::PointerButton {
            pos: position,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::default(),
        };
        pass(ctx, runtime, vec![egui::Event::PointerMoved(position)]);
        pass(ctx, runtime, vec![button(true)]);
        pass(ctx, runtime, vec![button(false)]);
    }

    #[test]
    fn drawing_without_input_clicks_nothing() {
        let ctx = egui::Context::default();
        let mut runtime = runtime();
        let rects = pass(&ctx, &mut runtime, Vec::new());
        assert!(rects.contains_key("root/controls/arm"));
        assert!(rects.contains_key("root/controls/add"));
        assert!(runtime.trace().steps.is_empty());
    }

    #[test]
    fn clicking_a_block_in_a_scene_sends_its_message() {
        let ctx = egui::Context::default();
        let mut runtime = runtime();
        click_at(&ctx, &mut runtime, "root/space/cube");
        assert!(runtime.app().armed);
        assert_eq!(runtime.trace().clicks(), ["root/space/cube"]);
        // Empty space beside the block is not a click on it.
        let corner = pass(&ctx, &mut runtime, Vec::new())["root/space/cube"].center()
            + egui::vec2(-150.0, -120.0);
        let button = |pressed| egui::Event::PointerButton {
            pos: corner,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::default(),
        };
        pass(&ctx, &mut runtime, vec![egui::Event::PointerMoved(corner)]);
        pass(&ctx, &mut runtime, vec![button(true)]);
        pass(&ctx, &mut runtime, vec![button(false)]);
        assert_eq!(runtime.trace().steps.len(), 1);
    }

    #[test]
    fn pointer_clicks_reach_the_app_as_messages() {
        let ctx = egui::Context::default();
        let mut runtime = runtime();
        // The button is disabled until the toggle is on, so this click does nothing.
        click_at(&ctx, &mut runtime, "root/controls/add");
        assert_eq!(runtime.app().count, 0);

        click_at(&ctx, &mut runtime, "root/controls/arm");
        assert!(runtime.app().armed);
        click_at(&ctx, &mut runtime, "root/controls/add");
        assert_eq!(runtime.app().count, 1);
        assert_eq!(runtime.frame().text("root/count"), Some("Clicked 1 times"));
        assert_eq!(
            runtime.trace().clicks(),
            ["root/controls/arm", "root/controls/add"]
        );
    }
}
