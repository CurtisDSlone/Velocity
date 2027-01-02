//! What a map says of small projects in several languages.

use velocity_search::map::{At, Map, Outline, Sure};

fn map(files: &[(&str, &str)]) -> Map {
    let outlines = files
        .iter()
        .filter_map(|(path, text)| Outline::of(path, text));
    Map::new(outlines.collect())
}

fn one(map: &Map, name: &str) -> At {
    let found = map.named(name);
    assert_eq!(found.len(), 1, "{name}");
    found[0]
}

/// Who uses a name: `caller` when likely, `caller?` when only possible.
fn callers(map: &Map, name: &str) -> Vec<String> {
    let links = map.callers(one(map, name)).into_iter();
    let shown = links.map(|link| {
        let mark = if link.sure == Sure::Likely { "" } else { "?" };
        format!("{}{mark}", map.place(link.at).name)
    });
    shown.collect()
}

const STORE: &str = "pub struct Store;\nimpl Store {\n    pub fn open() -> Self {\n        Self::ready()\n    }\n    fn ready() -> Self {\n        Store\n    }\n    pub fn get(&self) {}\n}\n";

#[test]
fn rust_follows_types_modules_and_self() {
    let app = "use crate::store::Store;\nfn start() {\n    let store = Store::open();\n    store.get();\n}\nfn other(list: Vec<u8>) {\n    list.get(0);\n    // Store::open()\n}\n";
    let map = map(&[("src/store.rs", STORE), ("src/app.rs", app)]);
    assert_eq!(callers(&map, "Store::open"), ["start"]);
    assert_eq!(callers(&map, "Store::ready"), ["open"]);
    // `list` may be anything, so that link is not more than possible.
    assert_eq!(callers(&map, "Store::get"), ["start", "other?"]);
}

#[test]
fn a_helper_in_a_test_module_is_called_by_its_name_alone() {
    let text = "fn a_thing() {}\n#[cfg(test)]\nmod tests {\n    use super::*;\n    fn scratch() {\n        a_thing();\n    }\n    #[test]\n    fn it_works() {\n        scratch();\n    }\n}\n";
    let map = map(&[
        ("src/a.rs", text),
        ("src/b.rs", &text.replace("a_thing", "b_thing")),
    ]);
    assert_eq!(callers(&map, "src/a.rs:scratch"), ["it_works"]);
    let impact = map.impact(one(&map, "a_thing"), 3);
    let reached = impact.reached.iter();
    let reached: Vec<_> = reached
        .map(|(at, step)| (map.place(*at).name.as_str(), *step))
        .collect();
    assert_eq!(reached, [("scratch", 1), ("it_works", 2)]);
    assert!(map.place(impact.reached[1].0).test);
}

#[test]
fn names_shared_by_two_types_are_told_apart_or_said_to_be_possible() {
    let text = "package a\n\ntype Cat struct{}\n\nfunc (c *Cat) Speak() {}\n\ntype Dog struct{}\n\nfunc (d *Dog) Speak() {}\n\nfunc Both(x Animal) {\n\tx.Speak()\n}\n";
    let map = map(&[("a/a.go", text)]);
    assert_eq!(map.named("Speak").len(), 2);
    assert_eq!(callers(&map, "Cat.Speak"), ["Both?"]);
    assert_eq!(map.callers(one(&map, "Cat.Speak"))[0].among, 2);
}

#[test]
fn a_ring_of_calls_ends() {
    let map = map(&[(
        "a.py",
        "def ping_it():\n    pong_it()\n\ndef pong_it():\n    ping_it()\n",
    )]);
    let impact = map.impact(one(&map, "ping_it"), 9);
    assert_eq!(impact.reached.len(), 1);
}

#[test]
fn other_languages() {
    let python = [
        (
            "mail.py",
            "class Mail:\n    def send_now(self):\n        self.check()\n\n    def check(self):\n        pass\n",
        ),
        (
            "run.py",
            "from mail import Mail\n\ndef main():\n    Mail().send_now()\n",
        ),
    ];
    let map_py = map(&python);
    assert_eq!(callers(&map_py, "Mail.check"), ["send_now"]);
    assert_eq!(callers(&map_py, "Mail.send_now"), ["main"]);
    let script = [
        (
            "src/cart.ts",
            "export function total(items: Item[]) {\n  return items.length;\n}\n",
        ),
        (
            "src/page.ts",
            "import { total } from './cart';\n\nexport function render() {\n  return total([]);\n}\n",
        ),
        ("src/else.py", "def other():\n    total()\n"),
    ];
    assert_eq!(callers(&map(&script), "total"), ["render"]);
    let sharp = [
        (
            "A/Clock.cs",
            "public class Clock\n{\n    public static int ReadTime()\n    {\n        return 1;\n    }\n}\n",
        ),
        (
            "B/Page.cs",
            "public class Page\n{\n    public void Draw()\n    {\n        var now = Clock.ReadTime();\n    }\n}\n",
        ),
    ];
    assert_eq!(callers(&map(&sharp), "Clock.ReadTime"), ["Draw"]);
}
