//! Searching a directory, and the command line that does it: `velocity-find <words>`, and
//! `cargo velocity find <words>`, which is the same.
//!
//! Once a name is known, `--callers`, `--uses` and `--impact` say what a change to it can reach.
//!
//! It needs no project file and no build. It reads the files that ignore files do not leave out.
// file-kw: code search index query bm25 grep locate

mod kept;
pub mod mapping;

use serde_json::json;
use std::path::Path;
use velocity_search::told::{self, Ask};
use velocity_search::{Found, Scope, Search};

/// How many answers are given when `--limit` does not say.
const USUAL: usize = 10;
/// A file larger than this is not read.
const LARGEST: u64 = 2_000_000;

/// Searches the text files under `root`.
pub fn search(root: &Path, question: &str, scope: Scope) -> Result<Search, String> {
    let new = || Search::new(question, scope);
    let parts = walked(root, new, |search, entry| {
        // What cannot be read is passed over: the rest is still an answer.
        if let Some(text) = text(entry) {
            let path = entry.path().to_string_lossy().replace('\\', "/");
            search.add(path.strip_prefix("./").unwrap_or(&path), &text);
        }
    })?;
    let mut all = new();
    parts.into_iter().for_each(|search| all.join(search));
    Ok(all)
}

/// Calls `each` with every file under `root`, on several threads, and gives what each thread made
/// of its share. Links are not followed, and what a name with a dot in front hides stays hidden, a
/// store among it.
fn walked<T: Send>(
    root: &Path,
    new: impl Fn() -> T + Sync,
    each: impl Fn(&mut T, &ignore::DirEntry) + Sync,
) -> Result<Vec<T>, String> {
    if !root.exists() {
        return Err(format!("there is nothing at {}", root.display()));
    }
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    let walk = ignore::WalkBuilder::new(root)
        .require_git(false)
        .threads(threads.min(8))
        .build_parallel();
    let (send, receive) = std::sync::mpsc::channel();
    walk.run(|| {
        let mut mine = Mine {
            held: Some(new()),
            done: send.clone(),
        };
        let each = &each;
        Box::new(move |entry| {
            if let (Ok(entry), Some(held)) = (entry, &mut mine.held)
                && entry.file_type().is_some_and(|kind| kind.is_file())
            {
                each(held, &entry);
            }
            ignore::WalkState::Continue
        })
    });
    drop(send);
    Ok(receive.into_iter().collect())
}

/// What one thread has, handed over when the walk lets go of it.
struct Mine<T> {
    held: Option<T>,
    done: std::sync::mpsc::Sender<T>,
}

impl<T> Drop for Mine<T> {
    fn drop(&mut self) {
        if let Some(held) = self.held.take() {
            let _ = self.done.send(held);
        }
    }
}

/// What a file says, when it is text and not too large.
fn text(entry: &ignore::DirEntry) -> Option<String> {
    if entry.metadata().ok()?.len() > LARGEST {
        return None;
    }
    let bytes = std::fs::read(entry.path()).ok()?;
    match bytes.contains(&0) {
        true => None,
        false => String::from_utf8(bytes).ok(),
    }
}

/// What the command takes.
pub const USAGE: &str = "<words...> [--explain] [--in=<path>] [--scope=code|docs|all] [--limit=<n>] [--json]
       --callers=<name> | --uses=<name> | --impact=<name> [--depth=<n>] [--in=<path>] [--limit=<n>] [--json]";

/// What an option was given, when it was: `--name=value`.
fn option<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    let named = |arg: &'a String| {
        arg.strip_prefix("--")?
            .strip_prefix(name)?
            .strip_prefix('=')
    };
    args.iter().find_map(named)
}

/// Why a command line is not one this takes.
fn refused(args: &[String]) -> Option<String> {
    let known = |arg: &&String| {
        let one = std::slice::from_ref(*arg);
        let mut names = ["in", "scope", "limit", "callers", "uses", "impact", "depth"].iter();
        *arg == "--json" || *arg == "--explain" || names.any(|name| option(one, name).is_some())
    };
    let options = args.iter().filter(|arg| arg.starts_with('-'));
    if let Some(unknown) = options.clone().find(|arg| !known(arg)) {
        return Some(format!("unknown option: {unknown}"));
    }
    let words = options.count() < args.len();
    match asked(args).len() {
        0 if !words => Some("say in a few words what the code does".into()),
        0 => option(args, "depth").map(|_| "--depth goes with --impact".into()),
        1 if words => Some("ask about a name or with words, not both".into()),
        1 => ["scope"]
            .iter()
            .find(|name| option(args, name).is_some())
            .map(|name| format!("--{name} goes with words")),
        _ => Some("ask one thing at a time".into()),
    }
}

/// What is asked about a name, and the name.
fn asked(args: &[String]) -> Vec<(Ask, &str)> {
    let all = [
        ("callers", Ask::Callers),
        ("uses", Ask::Uses),
        ("impact", Ask::Impact),
    ];
    let all = all.iter();
    all.filter_map(|(name, ask)| Some((*ask, option(args, name)?)))
        .collect()
}

/// Prints what was found. Returns the exit code: 1 when nothing was.
pub fn run(args: &[String]) -> Result<i32, String> {
    if let Some(why) = refused(args) {
        return Err(why);
    }
    let words: Vec<&str> = args
        .iter()
        .filter(|arg| !arg.starts_with('-'))
        .map(String::as_str)
        .collect();
    let question = words.join(" ");
    let root = option(args, "in").unwrap_or(".");
    let named = option(args, "scope").unwrap_or("code");
    let scope = Scope::named(named).ok_or("--scope is code, docs or all")?;
    let explain = args.iter().any(|arg| arg == "--explain");
    let json = args.iter().any(|arg| arg == "--json");
    let number = |name: &str, usual: usize| {
        let given = option(args, name).map_or(Ok(usual), str::parse);
        let given = given.ok().filter(|given| *given > 0);
        given.ok_or_else(|| format!("--{name} must be a whole number above 0"))
    };
    let limit = number("limit", if explain { told::EXPLAINED } else { USUAL })?;
    if let Some((ask, name)) = asked(args).first() {
        let depth = number("depth", told::STEPS)?;
        let map = mapping::map(Path::new(root))?;
        let shown = |path: &str| mapping::shown(root, path);
        let answer = told::about(&map, &shown, *ask, name, limit, depth);
        match &answer {
            _ if json => println!("{}", mapping::about(&map, root, *ask, name, limit, depth)),
            Some(text) => print!("{text}"),
            None => println!("nothing here is called {name}. Ask with words to find what is"),
        }
        return Ok(i32::from(answer.is_none()));
    }

    let search = search(Path::new(root), &question, scope)?;
    let files = search.files();
    let found = search.finish(limit);
    if explain && !found.hits.is_empty() {
        let map = mapping::map(Path::new(root))?;
        let (text, report) = mapping::explained(&map, root, &found);
        match json {
            true => println!("{report}"),
            false => print!("{text}"),
        }
    } else if json {
        println!("{}", report(&question, named, files, &found));
    } else if found.hits.is_empty() {
        println!("nothing found for {question:?} in {named}. Try other words, or --scope=all");
    } else {
        for hit in &found.hits {
            println!("{hit}");
        }
        if found.matched > found.hits.len() {
            println!("{} of {} places", found.hits.len(), found.matched);
        }
    }
    Ok(i32::from(found.hits.is_empty()))
}

fn report(question: &str, scope: &str, files: usize, found: &Found) -> serde_json::Value {
    let hits = found.hits.iter().map(|hit| {
        json!({
            "path": hit.path,
            "first": hit.first,
            "last": hit.last,
            "what": hit.what,
            "name": hit.name,
            "within": hit.within,
            "about": hit.about,
            "score": (hit.score * 100.0).round() / 100.0,
        })
    });
    json!({
        "question": question,
        "scope": scope,
        "files": files,
        "matched": found.matched,
        "hits": hits.collect::<Vec<_>>(),
    })
}
