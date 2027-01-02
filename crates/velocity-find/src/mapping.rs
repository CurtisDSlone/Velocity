//! The map of a directory, and what is asked of it: who uses a thing, what it uses, what a change
//! to it can reach, and how the code that answers a question hangs together.
// file-kw: call graph callers callees references impact blast radius explain how does it work

use crate::{kept, kept::Known, kept::Stamp, text, walked};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::Path;
use velocity_search::map::{At, Link, Map, Outline, Sure};
use velocity_search::told::{self, Ask};
use velocity_search::{Found, Names};

/// The map of the code under `root`. What was kept of files that have not changed is used again.
pub fn map(root: &Path) -> Result<Map, String> {
    let at = kept::place(root);
    let before = at.as_deref().map(kept::read).unwrap_or_default();
    let found = walked(
        root,
        Default::default,
        |(found, names): &mut (Vec<_>, Names), entry| {
            let path = entry.path().strip_prefix(root).unwrap_or(entry.path());
            let path = match path.as_os_str().is_empty() {
                true => entry.file_name().to_string_lossy().into_owned(),
                false => path.to_string_lossy().replace('\\', "/"),
            };
            let stamp = entry.metadata().ok().and_then(|about| Stamp::of(&about));
            if let (Some(stamp), Some(known)) = (stamp, before.get(&path))
                && known.stamp == stamp
            {
                found.push((path, None));
                return;
            }
            let outline = text(entry).and_then(|text| Outline::with(&path, &text, names));
            found.push((path, Some((stamp, outline))));
        },
    )?;
    let mut before = before;
    let (mut now, mut outlines) = (HashMap::new(), Vec::new());
    let mut changed = false;
    for (path, read) in found.into_iter().flat_map(|(found, _)| found) {
        match read {
            None => {
                if let Some(known) = before.remove(&path) {
                    now.insert(path, known);
                }
            }
            Some((Some(stamp), outline)) => {
                changed = true;
                now.insert(path, Known { stamp, outline });
            }
            Some((None, outline)) => outlines.extend(outline),
        }
    }
    // What is left was there before and is gone, or has just been written.
    if let Some(at) = at.filter(|_| changed || !before.is_empty()) {
        let _ = kept::write(&at, &now);
    }
    outlines.extend(now.into_values().filter_map(|known| known.outline));
    Ok(Map::new(outlines))
}

/// A path below the directory searched, as it is from where the program was started.
pub(crate) fn shown(root: &str, path: &str) -> String {
    let root = root.trim_start_matches("./").trim_end_matches('/');
    let file = Path::new(root).is_file();
    match root {
        "" | "." => path.to_string(),
        _ if file => root.to_string(),
        root => format!("{root}/{path}"),
    }
}

fn object(map: &Map, root: &str, at: At) -> Value {
    let place = map.place(at);
    json!({
        "path": shown(root, map.path(at)),
        "first": place.first,
        "last": place.last,
        "what": place.what,
        "name": place.name,
        "within": place.within,
        "about": place.about,
        "test": place.test,
    })
}

fn linked(map: &Map, root: &str, link: &Link) -> Value {
    let mut one = object(map, root, link.at);
    one["line"] = link.line.into();
    one["sure"] = (link.sure == Sure::Likely).into();
    one["among"] = link.among.into();
    one
}

/// What [`told::about`] says, for a program.
pub fn about(map: &Map, root: &str, ask: Ask, name: &str, limit: usize, depth: usize) -> Value {
    let places = map.named(name);
    let mut all = Vec::new();
    for at in places.iter().copied().take(limit) {
        let mut one = object(map, root, at);
        let (key, links) = match ask {
            Ask::Callers => ("callers", map.callers(at)),
            Ask::Uses => ("uses", map.uses(at)),
            Ask::Impact => {
                let impact = map.impact(at, depth);
                let tests = impact.reached.iter().filter(|(at, _)| map.place(*at).test);
                one["total"] = impact.reached.len().into();
                one["tests"] = tests.count().into();
                one["possible"] = impact.possible.len().into();
                let reached = impact.reached.iter().take(limit).map(|(at, step)| {
                    let mut one = object(map, root, *at);
                    one["step"] = (*step).into();
                    one
                });
                one["reached"] = reached.collect();
                all.push(one);
                continue;
            }
        };
        one["total"] = links.len().into();
        one[key] = some(map, root, &links, limit);
        all.push(one);
    }
    json!({"name": name, "matched": places.len(), "places": all})
}

fn some(map: &Map, root: &str, links: &[Link], limit: usize) -> Value {
    let links = links.iter().take(limit);
    links.map(|link| linked(map, root, link)).collect()
}

/// The best answers to a question, each with its code, what uses it and what it uses: in words, and
/// for a program.
pub fn explained(map: &Map, root: &str, found: &Found) -> (String, Value) {
    let (mut out, mut all) = (String::new(), Vec::new());
    let under = root.trim_start_matches("./").trim_end_matches('/');
    for hit in &found.hits {
        let text = std::fs::read_to_string(&hit.path).unwrap_or_default();
        let code = told::excerpt(&text, hit);
        let path = match under {
            "" | "." => hit.path.as_str(),
            under => {
                let path = hit.path.strip_prefix(under).unwrap_or(&hit.path);
                path.trim_start_matches('/')
            }
        };
        let at = told::placed(map, hit, path);
        out.push_str(&told::explained(
            map,
            &|path| shown(root, path),
            hit,
            at,
            &code,
        ));
        out.push('\n');
        let mut one = json!({
            "path": hit.path, "first": hit.first, "last": hit.last, "what": hit.what,
            "name": hit.name, "within": hit.within, "about": hit.about, "code": code,
        });
        if let Some(at) = at {
            one["callers"] = some(map, root, &map.callers(at), told::LINKS);
            one["uses"] = some(map, root, &map.uses(at), told::LINKS);
        }
        all.push(one);
    }
    (out, json!({"matched": found.matched, "places": all}))
}
