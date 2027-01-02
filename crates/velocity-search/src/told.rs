//! What a map says, in words: the same for everyone who asks, a person or a model.
// file-kw: format render text output callers uses impact explain

use crate::Hit;
use crate::map::{At, Link, Map, Sure};

/// How many lines of a place are shown when it is explained.
const SHOWN: usize = 40;
/// A line of code longer than this many characters is shown in part.
const WIDEST: usize = 400;
/// How many links are shown on each side of a place that is explained.
pub const LINKS: usize = 6;
/// How many places are explained when nobody says.
pub const EXPLAINED: usize = 3;
/// How many steps an impact follows when nobody says.
pub const STEPS: usize = 3;

/// What is asked about a name.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Ask {
    Callers,
    Uses,
    Impact,
}

impl Ask {
    pub fn named(name: &str) -> Option<Self> {
        match name {
            "callers" => Some(Self::Callers),
            "uses" => Some(Self::Uses),
            "impact" => Some(Self::Impact),
            _ => None,
        }
    }
}

/// How a path of the map is written.
pub type Shown<'a> = &'a dyn Fn(&str) -> String;

/// A place as a line: where, what, and in what.
fn line(map: &Map, shown: Shown, at: At) -> String {
    let place = map.place(at);
    let path = shown(map.path(at));
    if at.place == 0 {
        return format!("{path}  the file");
    }
    let space = if place.what.is_empty() { "" } else { " " };
    let within = match place.within.is_empty() {
        true => String::new(),
        false => format!("  in {}", place.within),
    };
    let (first, last) = (place.first, place.last);
    let test = if place.test { "  (test)" } else { "" };
    format!(
        "{path}:{first}-{last}  {}{space}{}{within}{test}",
        place.what, place.name
    )
}

/// Writes links below a heading, the likely ones first. `used` says that they are uses, which are
/// at a line.
pub(crate) fn list(
    out: &mut String,
    map: &Map,
    shown: Shown,
    links: &[Link],
    limit: usize,
    used: bool,
) {
    for link in links.iter().take(limit) {
        let mark = match link.sure {
            Sure::Likely => "",
            Sure::Possible => "? ",
        };
        let at = match used {
            true => format!("  at line {}", link.line),
            false => String::new(),
        };
        let one_of = match link.among {
            0 | 1 => String::new(),
            among => format!("  one of {among} of that name"),
        };
        let line = line(map, shown, link.at);
        out.push_str(&format!("    {mark}{line}{at}{one_of}\n"));
    }
    if links.len() > limit {
        let sure = links.iter().filter(|link| link.sure == Sure::Likely);
        let (more, sure, all) = (links.len() - limit, sure.count(), links.len());
        out.push_str(&format!(
            "    and {more} more, {sure} of all {all} likely\n"
        ));
    }
}

/// Answers about every place of a name. Nothing when there is none.
pub fn about(
    map: &Map,
    shown: Shown,
    ask: Ask,
    name: &str,
    limit: usize,
    depth: usize,
) -> Option<String> {
    let places = map.named(name);
    if places.is_empty() {
        return None;
    }
    let mut out = String::new();
    for at in places.iter().copied().take(limit) {
        out.push_str(&format!("{}\n", line(map, shown, at)));
        let (links, none) = match ask {
            Ask::Callers => (
                map.callers(at),
                "nothing here uses it, as far as names show",
            ),
            Ask::Uses => (map.uses(at), "it uses nothing declared here"),
            Ask::Impact => {
                reached(&mut out, map, shown, at, limit, depth);
                continue;
            }
        };
        match links.is_empty() {
            true => out.push_str(&format!("    {none}\n")),
            false => list(&mut out, map, shown, &links, limit, ask == Ask::Callers),
        }
    }
    if places.len() > limit {
        let more = places.len() - limit;
        out.push_str(&format!(
            "{more} more have that name: say Type.name or file:name\n"
        ));
    }
    Some(out)
}

fn reached(out: &mut String, map: &Map, shown: Shown, at: At, limit: usize, depth: usize) {
    let impact = map.impact(at, depth);
    let tests = impact.reached.iter().filter(|(at, _)| map.place(*at).test);
    out.push_str(&format!(
        "    within {depth} {} a change can reach {} places, {} of them tests, and possibly {} more\n",
        if depth == 1 { "step" } else { "steps" },
        impact.reached.len(),
        tests.count(),
        impact.possible.len()
    ));
    // What is not a test first at each step: it is what has to be looked at.
    let mut reached = impact.reached;
    reached.sort_by_key(|(at, step)| (*step, map.place(*at).test, *at));
    for (at, step) in reached.iter().take(limit) {
        out.push_str(&format!("    {step}  {}\n", line(map, shown, *at)));
    }
    if reached.len() > limit {
        let more = reached.len() - limit;
        out.push_str(&format!("    and {more} more: a higher limit shows them\n"));
    }
}

/// The lines of a place, each after its number, out of the text of its file.
pub fn excerpt(text: &str, hit: &Hit) -> String {
    let length = hit.last + 1 - hit.first;
    let lines = text.lines().skip(hit.first - 1).take(length.min(SHOWN));
    let mut code = String::new();
    for (at, line) in lines.enumerate() {
        let cut = line.char_indices().nth(WIDEST);
        let (line, more) = match cut {
            Some((cut, _)) => (&line[..cut], "…"),
            None => (line, ""),
        };
        code.push_str(&format!("{:>5}  {line}{more}\n", hit.first + at));
    }
    if length > SHOWN {
        code.push_str(&format!("       and {} more lines\n", length - SHOWN));
    }
    code
}

/// One answer to a question with its code, what uses it and what it uses. `at` is where the map has
/// it, when it does.
pub fn explained(map: &Map, shown: Shown, hit: &Hit, at: Option<At>, code: &str) -> String {
    let mut out = format!("{hit}\n\n{code}");
    let links = at.map(|at| (map.callers(at), map.uses(at)));
    let (callers, uses) = links.unwrap_or_default();
    for (title, links, used) in [("used by", &callers, true), ("uses", &uses, false)] {
        if !links.is_empty() {
            out.push_str(&format!("  {title}\n"));
            list(&mut out, map, shown, links, LINKS, used);
        }
    }
    out
}

/// Where the map has an answer, whose file it knows as `path`. A file as a whole has no links.
pub fn placed(map: &Map, hit: &Hit, path: &str) -> Option<At> {
    let declared = !hit.name.is_empty() && hit.what != "file";
    declared.then(|| map.at(path, hit.last)).flatten()
}
