//! What a change to a file does to the things it declares, and who uses them: for whoever is about
//! to make the change, and for whoever has to follow it up.
//!
//! It compares the text before and after. It says what it knows by name, like the map, and
//! decides nothing.
// file-kw: edit diff rename removed signature blast radius callers left behind

use crate::map::{At, Link, Map, Sure, kind_of, simple};
use crate::mentions;
use crate::pieces::{self, Kind, Piece};
use crate::told::{Shown, list};
use std::collections::{BTreeMap, BTreeSet};

/// What became of a declaration.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum How {
    /// It is no longer there: removed, or called something else now.
    Gone,
    /// The part that others see is different: how it is called, or what a type holds.
    Declared,
    /// Only what is inside a function is different.
    Inside,
}

/// A declaration that a change to its file touches.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Changed {
    pub how: How,
    pub name: String,
    /// The type or module it is declared in.
    pub within: String,
    /// Its first line before the change.
    pub line: usize,
    /// Whether the file still uses the name after the change.
    pub stays: bool,
}

/// Whether a file with this path is read as code. One whose name has no ending may be anything, so
/// it is not.
pub fn is_code(path: &str) -> bool {
    !mentions::extension(path).is_empty() && pieces::kind(path, "") == Kind::Code
}

/// The declarations of a file that are not as they were. New ones are not among them: nothing uses
/// them yet.
pub fn changed(path: &str, before: &str, after: &str) -> Vec<Changed> {
    if !is_code(path) || before == after {
        return Vec::new();
    }
    let (was, will) = (declarations(path, before), declarations(path, after));
    let bare = mentions::bare(after, &mentions::extension(path));
    let (used, _) = mentions::mentions(&bare, &mut mentions::Names::default());
    let mut found = Vec::new();
    for ((within, name), all) in &was {
        let now = will.get(&(within.clone(), name.clone()));
        let now = now.map(Vec::as_slice).unwrap_or_default();
        for (at, one) in all.iter().enumerate() {
            let how = match now.get(at) {
                // Of several with one name, such as a function written for each system, the name
                // stands while one of them does.
                None if now.is_empty() => How::Gone,
                None => continue,
                Some(next) if next.declared != one.declared => How::Declared,
                Some(next) if next.inside != one.inside => How::Inside,
                Some(_) => continue,
            };
            found.push(Changed {
                how,
                name: name.clone(),
                within: within.clone(),
                line: one.line,
                stays: used.iter().any(|used| *used.name == **name),
            });
        }
    }
    found.sort_by_key(|one| (one.how, one.line));
    found
}

/// A declaration as two texts, without its comment and with each space made one.
struct Declaration {
    line: usize,
    declared: String,
    inside: String,
}

/// The declarations of a file by what they are in and their name, each in the order of the file.
fn declarations(path: &str, text: &str) -> BTreeMap<(String, String), Vec<Declaration>> {
    let mut found: BTreeMap<_, Vec<_>> = BTreeMap::new();
    let pieces = pieces::pieces(path, text, Kind::Code);
    for piece in pieces[1..].iter().filter(|piece| !piece.name.is_empty()) {
        // These hold what others declare and have no name of their own that is used.
        let holders = [
            "impl",
            "extension",
            "instance",
            "mod",
            "module",
            "namespace",
        ];
        if holders.contains(&piece.what.as_str()) {
            continue;
        }
        let key = (kind_of(&piece.within), simple(&piece.name).to_string());
        found.entry(key).or_default().push(parted(piece));
    }
    found
}

/// Parts a function where what others see of it ends. All of a type or a value is seen.
fn parted(piece: &Piece<'_>) -> Declaration {
    let lines = || piece.head.iter().chain(&piece.body).copied();
    let ends = |line: &str| {
        let line = line.trim_end();
        line.ends_with(['{', ':', ';', '=']) || line.contains(" {") || line.contains("=>")
    };
    let does = crate::map::does(&piece.what);
    let seen = match does {
        true => {
            let after = piece.head.len().saturating_sub(1);
            let end = lines().skip(after).take(15).position(ends);
            end.map_or(piece.head.len(), |end| after + end + 1)
        }
        false => usize::MAX,
    };
    let mut declared = lines().take(seen).collect::<Vec<_>>().join(" ");
    let mut inside = lines().skip(seen).collect::<Vec<_>>().join(" ");
    // `fn open() { shut() }` has both on one line.
    if does && let Some((before, after)) = declared.clone().split_once(" {") {
        declared = before.to_string();
        inside = format!("{after} {inside}");
    }
    let even = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    Declaration {
        line: piece.first,
        declared: even(&declared),
        inside: even(&inside),
    }
}

/// What a change reaches, in words.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Reach {
    /// A line for each thing it touches that matters to others: for who decides about it.
    pub rows: Vec<String>,
    /// The same with the places to look at next and the tests that lead there: for who made it.
    /// Empty when there is nothing to say.
    pub told: String,
}

/// How many of the things a change touches are told of.
const TOUCHED: usize = 4;
/// How many places are listed below them, over all.
const PLACES: usize = 10;
/// How many tests are named, and how many steps they may be away.
const TESTS: usize = 5;
const STEPS: usize = 3;

/// What a change to the file at `path` reaches. The map is of the project before the change.
pub fn reach(map: &Map, shown: Shown, path: &str, changed: &[Changed]) -> Reach {
    let (mut rows, mut told) = (Vec::new(), String::new());
    let (mut room, mut left) = (PLACES, 0);
    let (mut tests, mut unused) = (BTreeSet::new(), Vec::new());
    for one in changed {
        let Some(at) = place(map, path, one) else {
            continue;
        };
        let mut links = map.callers(at);
        // What else in the file used it was changed along with it.
        if one.how == How::Gone && !one.stays {
            links.retain(|link| link.at.file != at.file);
        }
        if links.is_empty() {
            if one.how == How::Gone {
                unused.push(full(one));
            }
            continue;
        }
        if rows.len() == TOUCHED {
            left += 1;
            continue;
        }
        let row = worded(map, one, &links);
        told.push_str(&format!("{row}\n"));
        rows.push(row);
        if one.how != How::Inside {
            let most = room.min(links.len());
            list(&mut told, map, shown, &links, most, true);
            room -= most;
        }
        let reached = map.impact(at, STEPS).reached.into_iter();
        tests.extend(reached.map(|(at, _)| at).filter(|at| map.place(*at).test));
    }
    if left > 0 {
        let row = format!("and {left} more that are used elsewhere");
        told.push_str(&format!("{row}\n"));
        rows.push(row);
    }
    if !unused.is_empty() {
        // One row for all: tidying up a file can take many away.
        let (names, them) = match unused.len() {
            1 => (unused[0].clone(), "it"),
            2..=TOUCHED => (unused.join(", "), "them"),
            all => {
                let more = all - TOUCHED;
                (
                    format!("{} and {more} more", unused[..TOUCHED].join(", ")),
                    "them",
                )
            }
        };
        let row = format!("removes {names}: nothing else uses {them}, as far as names show");
        told.push_str(&format!("{row}\n"));
        rows.push(row);
    }
    // A file of tests is a place too, and names none to run.
    let tests: Vec<At> = tests.into_iter().filter(|at| at.place > 0).collect();
    if !tests.is_empty() {
        let named = tests.iter().take(TESTS).map(|at| {
            let path = shown(map.path(*at));
            format!("{} in {path}", map.place(*at).name)
        });
        let named = named.collect::<Vec<_>>().join(", ");
        let more = match tests.len().saturating_sub(TESTS) {
            0 => String::new(),
            more => format!(", and {more} more"),
        };
        told.push_str(&format!("tests that lead here: {named}{more}\n"));
    }
    Reach {
        rows,
        told: told.trim_end().to_string(),
    }
}

/// Where the map has what was changed.
fn place(map: &Map, path: &str, one: &Changed) -> Option<At> {
    let places = map.named(&format!("{path}:{}", one.name)).into_iter();
    let places = places.filter(|at| map.path(*at) == path);
    let places = places.filter(|at| map.place(*at).within == one.within);
    places.min_by_key(|at| map.place(*at).first.abs_diff(one.line))
}

fn full(one: &Changed) -> String {
    match one.within.is_empty() {
        true => one.name.clone(),
        false => format!("{}.{}", one.within, one.name),
    }
}

/// A change to something with at least one link, in a line.
fn worded(map: &Map, one: &Changed, links: &[Link]) -> String {
    let name = full(one);
    let sure = links.iter().filter(|link| link.sure == Sure::Likely);
    let (sure, tests) = sure.fold((0, 0), |(sure, tests), link| {
        (sure + 1, tests + usize::from(map.place(link.at).test))
    });
    let still = if one.how == How::Gone { "still " } else { "" };
    let used = match sure {
        0 => format!("no use of it is certain, and {} possible", links.len()),
        1 => format!("1 place {still}uses it"),
        sure => format!("{sure} places {still}use it"),
    };
    let of_tests = match (sure, tests) {
        (_, 0) => String::new(),
        (1, _) => ", a test".into(),
        (_, tests) => format!(", {tests} of them tests"),
    };
    let more = match links.len() - sure {
        more if more > 0 && sure > 0 => format!(", and possibly {more} more"),
        _ => String::new(),
    };
    let what = match one.how {
        How::Gone => format!("removes {name}"),
        How::Declared => format!("changes how {name} is declared"),
        How::Inside => format!("changes what {name} does"),
    };
    format!("{what}: {used}{of_tests}{more}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::Outline;

    const DOOR: &str = "/// Opens it.\npub fn open_door(wide: bool) {\n    lift_latch();\n}\nfn lift_latch() {}\nfn shut_door() {\n    lift_latch();\n}\n";
    const HOUSE: &str = "use crate::door::open_door;\nfn visit() {\n    open_door(true);\n}\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn it_opens() {\n        visit();\n    }\n}\n";

    fn hows(path: &str, before: &str, after: &str) -> Vec<(How, String)> {
        let found = changed(path, before, after).into_iter();
        found.map(|one| (one.how, one.name)).collect()
    }

    fn reached(after: &str) -> Reach {
        let files = [("src/door.rs", DOOR), ("src/house.rs", HOUSE)];
        let files = files
            .iter()
            .filter_map(|(path, text)| Outline::of(path, text));
        let map = Map::new(files.collect());
        let found = changed("src/door.rs", DOOR, after);
        reach(&map, &str::to_string, "src/door.rs", &found)
    }

    #[test]
    fn a_change_is_told_by_what_others_see_of_it() {
        let door = |from: &str, to: &str| hows("src/door.rs", DOOR, &DOOR.replace(from, to));
        let one = |how, name: &str| vec![(how, name.to_string())];
        assert_eq!(
            door("wide: bool", "wide: u8"),
            one(How::Declared, "open_door")
        );
        assert_eq!(
            door("fn open_door", "fn open_gate"),
            one(How::Gone, "open_door")
        );
        assert_eq!(
            door(
                "{\n    lift_latch();\n}\nfn lift",
                "{\n    lift_latch(); wait();\n}\nfn lift"
            ),
            one(How::Inside, "open_door")
        );
        // A comment, the spacing and a new function change nothing for others.
        assert_eq!(door("Opens it", "Opens the door"), []);
        assert_eq!(door("(wide: bool) {", "(wide:  bool)  {"), []);
        assert_eq!(
            hows("src/door.rs", DOOR, &format!("{DOOR}fn more() {{}}\n")),
            []
        );
        assert_eq!(hows("notes.md", "# A\n", "# B\n"), []);
    }

    #[test]
    fn other_languages_part_the_same_way() {
        let python = "class Mail:\n    def send(self, to):\n        post(to)\n";
        assert_eq!(
            hows("a.py", python, &python.replace("self, to", "self, to, by")),
            [(How::Declared, "send".into())]
        );
        assert_eq!(
            hows("a.py", python, &python.replace("post(to)", "post(to, 1)")),
            [(How::Inside, "send".into())]
        );
        let go = "package a\n\ntype Cat struct {\n\tname string\n}\n\nfunc (c *Cat) Speak(\n\tloud bool,\n) string {\n\treturn c.name\n}\n";
        assert_eq!(
            hows("a.go", go, &go.replace("loud bool", "loud int")),
            [(How::Declared, "Speak".into())]
        );
        assert_eq!(
            hows("a.go", go, &go.replace("name string", "title string")),
            [(How::Declared, "Cat".into())]
        );
        let script = "export const total = (items) => {\n  return 1;\n};\n";
        assert_eq!(
            hows("a.ts", script, &script.replace("total", "sum")),
            [(How::Gone, "total".into())]
        );
    }

    #[test]
    fn what_is_left_behind_is_named_with_the_tests_that_lead_there() {
        let gone = reached(&DOOR.replace("open_door", "open_gate"));
        assert_eq!(gone.rows, ["removes open_door: 1 place still uses it"]);
        assert_eq!(
            gone.told,
            "removes open_door: 1 place still uses it\n    src/house.rs:2-4  fn visit  at line 3\ntests that lead here: it_opens in src/house.rs"
        );
        let inside = reached(&DOOR.replace("lift_latch() {}", "lift_latch() { wait() }"));
        assert_eq!(
            inside.rows,
            ["changes what lift_latch does: 2 places use it"]
        );
        assert!(!inside.told.contains("    src/"), "{}", inside.told);
    }

    #[test]
    fn a_rename_that_takes_its_own_file_along_leaves_nothing() {
        let all = reached(&DOOR.replace("lift_latch", "raise_latch"));
        let rows = all.rows.iter().filter(|row| row.contains("removes"));
        let rows: Vec<&String> = rows.collect();
        assert_eq!(
            rows,
            ["removes lift_latch: nothing else uses it, as far as names show"]
        );
        // Many that nothing uses are one row, after what matters more.
        let many =
            "fn a() {}\nfn b() {}\nfn c() {}\nfn d() {}\nfn e() {}\nfn f() {}\nfn used() {}\n";
        let files = [("a.rs", many), ("b.rs", "fn go() { crate::a::used(); }\n")];
        let files = files
            .iter()
            .filter_map(|(path, text)| Outline::of(path, text));
        let map = Map::new(files.collect());
        let all = reach(
            &map,
            &str::to_string,
            "a.rs",
            &changed("a.rs", many, "// Empty.\n"),
        );
        assert_eq!(
            all.rows,
            [
                "removes used: 1 place still uses it",
                "removes a, b, c, d and 2 more: nothing else uses them, as far as names show"
            ]
        );
        // One use in the file was forgotten.
        let some = reached(&DOOR.replacen("lift_latch() {}", "raise_latch() {}", 1));
        assert_eq!(some.rows, ["removes lift_latch: 2 places still use it"]);
        assert_eq!(reached(DOOR), Reach::default());
    }
}
