//! A scene's blocks are ordinary nodes: they can be found, clicked and read without a window.

use example_ui::{App, BlockSpec, Runtime, Tone, UiError, View};
use serde::Serialize;
use velocity::{CompositionDescriptor, LocalTransitionMonitor, TransitionMonitor};

#[derive(Clone, Debug, PartialEq, Serialize)]
enum Msg {
    Pick(usize),
}

#[derive(Default)]
struct Shelf {
    picked: Option<usize>,
    /// Makes `draw` produce a scene that is not valid.
    broken: Option<&'static str>,
}

impl App for Shelf {
    type Msg = Msg;

    fn draw(&self, v: &mut View<Msg>) {
        v.col("root", |v| {
            v.heading("title", "Shelf");
            v.scene("boxes", |v| {
                for index in 0..3 {
                    v.block(
                        &format!("box-{index}"),
                        BlockSpec {
                            label: format!("Box {index}"),
                            center: [index as f32 * 1.5, 0.5, 0.0],
                            size: [1.0, 1.0, 1.0],
                            tone: if index == 2 { Tone::Bad } else { Tone::Good },
                            selected: self.picked == Some(index),
                            // The last box cannot be picked.
                            msg: (index < 2).then_some(Msg::Pick(index)),
                        },
                    );
                }
                v.link("box-0", "box-1");
                match self.broken {
                    Some("text") => v.text("stray", "not a block"),
                    Some("link") => v.link("box-0", "box-9"),
                    _ => (),
                }
            });
        });
    }

    fn on<M: TransitionMonitor>(&mut self, Msg::Pick(index): Msg, _monitor: &mut M) {
        self.picked = Some(index);
    }
}

fn monitor() -> LocalTransitionMonitor {
    let composition = CompositionDescriptor {
        id: "shelf".into(),
        components: Vec::new(),
        ports: Vec::new(),
        bindings: Vec::new(),
        policy_hash: "none".into(),
        guards: Vec::new(),
    };
    LocalTransitionMonitor::new(&composition, Vec::new()).expect("empty monitor")
}

#[test]
fn blocks_are_addressable_clickable_nodes() {
    let mut shelf = Runtime::new(Shelf::default(), monitor()).expect("first frame draws");
    assert_eq!(shelf.frame().text("root/boxes/box-1"), Some("Box 1"));
    assert_eq!(
        shelf.frame().clickable(),
        ["root/boxes/box-0", "root/boxes/box-1"]
    );
    shelf
        .click("root/boxes/box-1")
        .expect("box 1 can be picked");
    assert_eq!(shelf.app().picked, Some(1));
    assert_eq!(
        shelf.click("root/boxes/box-2"),
        Err(UiError::NotClickable("root/boxes/box-2".into()))
    );
    assert_eq!(
        shelf.frame().outline(),
        "col root\n  heading title \"Shelf\"\n  scene boxes (3 blocks, 1 links)\n    block box-0 Good \"Box 0\"\n    block box-1 Good (selected) \"Box 1\"\n    block box-2 Bad \"Box 2\"\n"
    );
}

#[test]
fn a_scene_can_be_pictured_without_a_window() {
    let mut shelf = Runtime::new(Shelf::default(), monitor()).expect("first frame draws");
    let before = shelf
        .frame()
        .scene_svg("root/boxes", [600.0, 300.0])
        .expect("a scene is drawn there");
    assert!(before.starts_with("<svg "));
    // Two or three sides of each of the three boxes face the camera, and one link joins two
    // of them.
    assert!((6..=9).contains(&before.matches("<polygon").count()));
    assert!(before.contains("stroke-width=\"1.6\""));
    assert!(!before.contains("<text"));
    assert_eq!(shelf.frame().scene_svg("root/title", [600.0, 300.0]), None);

    // Selecting a box labels it, so the picture changes with the state it shows.
    shelf
        .click("root/boxes/box-0")
        .expect("box 0 can be picked");
    let after = shelf
        .frame()
        .scene_svg("root/boxes", [600.0, 300.0])
        .expect("a scene is drawn there");
    assert!(after.contains(">Box 0</text>"));
}

#[test]
fn a_scene_may_hold_only_blocks_and_links_between_them() {
    for (broken, message) in [
        ("text", "root/boxes/stray is not a block"),
        (
            "link",
            "the link box-0 to box-9 names a block that scene boxes does not have",
        ),
    ] {
        let shelf = Shelf {
            broken: Some(broken),
            ..Shelf::default()
        };
        assert_eq!(
            Runtime::new(shelf, monitor()).err(),
            Some(UiError::InvalidScene(message.into()))
        );
    }
}
