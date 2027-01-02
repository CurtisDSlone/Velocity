//! What uses what: a map of the names a project declares and where each is used, in any language.
//!
//! No compiler is asked. A use is matched to a declaration by its name, and by what is written
//! around it: the type or module it is joined to, the imports of the file, and how near the two
//! are. So every link says how sure it is. [`Sure::Likely`] is one declaration that fits better
//! than any other. [`Sure::Possible`] is one of several, or a name too common to tell.
// file-kw: call graph code map callers callees references dependencies impact blast radius

use crate::mentions::{self, Mention, Names, Shape, telling};
use crate::pieces::{self, Kind};
use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::Arc;

/// Something a file declares. The first of a file is the file itself, for what is in no other.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Place {
    pub first: usize,
    pub last: usize,
    /// The word that declares it, or nothing where its language has none.
    pub what: String,
    pub name: String,
    /// The type or module it is declared in.
    pub within: String,
    /// Whether that is a type, so that it is reached through one.
    pub member: bool,
    /// The first sentence of its comment, or the line that declares it.
    pub about: String,
    pub test: bool,
}

/// What one file declares and mentions: all a map needs of it.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Outline {
    pub path: String,
    pub places: Vec<Place>,
    /// Each with the place it is in, as a position in `places`.
    pub mentions: Vec<(u32, Mention)>,
    /// The words of its imports.
    pub imported: Vec<String>,
}

impl Outline {
    /// Reads one file. Nothing when it is not code.
    pub fn of(path: &str, text: &str) -> Option<Self> {
        Self::with(path, text, &mut Names::default())
    }

    /// The same, for one of many: what they have in common is held once.
    pub fn with(path: &str, text: &str, names: &mut Names) -> Option<Self> {
        if pieces::kind(path, text) != Kind::Code {
            return None;
        }
        let pieces = pieces::pieces(path, text, Kind::Code);
        let mut places = vec![Place {
            first: 1,
            last: text.lines().count().max(1),
            what: "file".into(),
            name: pieces[0].name.clone(),
            about: crate::about(&pieces[0], &pieces[1..]),
            test: pieces[0].test,
            ..Place::default()
        }];
        let mut owner = vec![0; text.lines().count() + 1];
        let modules = ["mod", "module", "namespace", "package"];
        let modules = pieces
            .iter()
            .filter(|piece| modules.contains(&piece.what.as_str()));
        let modules: HashSet<&str> = modules.map(|piece| piece.name.as_str()).collect();
        for piece in pieces[1..].iter().filter(|piece| !piece.name.is_empty()) {
            // An outer one comes before what is in it, so the inner one has the last word.
            owner[piece.first..=piece.last].fill(places.len());
            places.push(Place {
                first: piece.first,
                last: piece.last,
                what: piece.what.clone(),
                name: piece.name.clone(),
                within: kind_of(&piece.within),
                member: !piece.within.is_empty() && !modules.contains(piece.within.as_str()),
                about: crate::about(piece, &[]),
                test: piece.test,
            });
        }
        for (line, what, name) in grouped(path, text) {
            if owner[line] == 0 {
                owner[line] = places.len();
                places.push(Place {
                    first: line,
                    last: line,
                    what,
                    about: text.lines().nth(line - 1).unwrap_or("").trim().into(),
                    name,
                    test: places[0].test,
                    ..Place::default()
                });
            }
        }
        let bare = mentions::bare(text, &mentions::extension(path));
        let (found, imported) = mentions::mentions(&bare, names);
        let mut mentions: Vec<(u32, Mention)> = Vec::new();
        let mut seen = HashSet::new();
        let mut declared = HashSet::new();
        for one in found {
            let at = owner[one.line as usize];
            // The first time a declaration's own name is in it, it is being declared.
            if simple(&places[at].name) == &*one.name && declared.insert(at) {
                continue;
            }
            if seen.insert((at, one.name.clone(), one.on.clone(), one.shape)) {
                mentions.push((at as u32, one));
            }
        }
        Some(Self {
            path: path.to_string(),
            places,
            mentions,
            imported,
        })
    }
}

/// What Go declares a line at a time between `const (` or `var (` and `)`.
fn grouped(path: &str, text: &str) -> Vec<(usize, String, String)> {
    let mut found = Vec::new();
    let mut group = None;
    for (at, line) in text.lines().enumerate() {
        match line {
            _ if !path.ends_with(".go") => break,
            "const (" => group = Some("const"),
            "var (" => group = Some("var"),
            ")" => group = None,
            _ => {
                let inside = group.zip(line.strip_prefix('\t'));
                let Some((what, line)) = inside else { continue };
                let end = line.find(|c: char| !(c.is_alphanumeric() || c == '_'));
                let name = &line[..end.unwrap_or(line.len())];
                if !name.is_empty() {
                    found.push((at + 1, what.to_string(), name.to_string()));
                }
            }
        }
    }
    found
}

/// The type a block such as `impl<T> Search for Disk<T>` is about.
pub(crate) fn kind_of(within: &str) -> String {
    let named = within.rsplit(" for ").next().unwrap_or(within);
    let named = named.split(['<', ' ', ':', '(']).next().unwrap_or(named);
    simple(named).to_string()
}

/// A name without what is before it: `add` in `Buffer::add` or `Buffer.prototype.add`.
pub(crate) fn simple(name: &str) -> &str {
    let last = name.rsplit([':', '.', '$', '#']).next();
    last.unwrap_or(name).trim_end_matches(['!', '?'])
}

/// A place in a map.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct At {
    pub file: usize,
    pub place: usize,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Sure {
    Likely,
    Possible,
}

/// One use of a place by another.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Link {
    pub at: At,
    /// The line of the use.
    pub line: usize,
    pub sure: Sure,
    /// How many declarations it could be as well as this one, itself among them.
    pub among: usize,
}

/// What a change to a place can reach.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Impact {
    /// Each place that leads there by likely links, with how many steps away it is, nearest first.
    pub reached: Vec<(At, usize)>,
    /// Places that use it or one of those, but by a link that is only possible.
    pub possible: Vec<At>,
}

/// More declarations than this fit a use equally well: it says nothing about any of them.
const CROWD: usize = 8;

/// Methods of more than one word that come with a language, so that one of a project's own is
/// seldom what is meant.
const COMMON: &[&str] = &[
    "as_str",
    "as_ref",
    "as_mut",
    "as_bytes",
    "as_slice",
    "as_deref",
    "as_path",
    "to_string",
    "to_owned",
    "to_vec",
    "to_path_buf",
    "to_lowercase",
    "to_uppercase",
    "into_iter",
    "into_inner",
    "is_empty",
    "is_some",
    "is_none",
    "is_ok",
    "is_err",
    "is_file",
    "is_dir",
    "get_mut",
    "push_str",
    "push_back",
    "pop_front",
    "unwrap_or",
    "unwrap_or_default",
    "unwrap_or_else",
    "map_err",
    "and_then",
    "or_else",
    "or_insert",
    "or_default",
    "starts_with",
    "ends_with",
    "strip_prefix",
    "split_once",
    "sort_by",
    "sort_by_key",
    "toString",
    "hashCode",
    "indexOf",
    "forEach",
    "toLowerCase",
    "toUpperCase",
    "startsWith",
    "endsWith",
    "addEventListener",
    "getElementById",
    "querySelector",
    "setItem",
    "getItem",
    "setTimeout",
    "ToString",
    "GetHashCode",
    "ToList",
    "ToArray",
    "FirstOrDefault",
    "ContainsKey",
    "TryGetValue",
    "isEmpty",
    "containsKey",
    "println",
    "get_or_insert_with",
    "contains_key",
    "is_alphanumeric",
    "file_name",
    "file_type",
];

/// The files of a project, and what links them. Links are worked out as they are asked for.
#[derive(Clone, Debug, Default)]
pub struct Map {
    files: Vec<Outline>,
    /// The places of each name.
    declared: HashMap<String, Vec<At>>,
    /// The mentions of each name that is declared somewhere.
    mentioned: HashMap<Arc<str>, Vec<(u32, u32)>>,
    languages: Vec<&'static str>,
    imported: Vec<HashSet<String>>,
}

impl Map {
    /// The map of these files. Their order does not matter.
    pub fn new(mut files: Vec<Outline>) -> Self {
        files.sort_by(|one, other| one.path.cmp(&other.path));
        let mut declared: HashMap<String, Vec<At>> = HashMap::new();
        for (file, outline) in files.iter().enumerate() {
            for (place, one) in outline.places.iter().enumerate().skip(1) {
                if !["impl", "extension", "instance"].contains(&one.what.as_str()) {
                    let name = simple(&one.name).to_string();
                    declared.entry(name).or_default().push(At { file, place });
                }
            }
        }
        let mut mentioned: HashMap<Arc<str>, Vec<(u32, u32)>> = HashMap::new();
        for (file, outline) in files.iter().enumerate() {
            for (at, (_, one)) in outline.mentions.iter().enumerate() {
                if let Some(held) = mentioned.get_mut(&one.name) {
                    held.push((file as u32, at as u32));
                } else if declared.contains_key(&*one.name) {
                    mentioned.insert(one.name.clone(), vec![(file as u32, at as u32)]);
                }
            }
        }
        let languages = files.iter().map(|file| language(&file.path)).collect();
        let imported = files.iter_mut();
        let imported =
            imported.map(|file| std::mem::take(&mut file.imported).into_iter().collect());
        Self {
            imported: imported.collect(),
            declared,
            mentioned,
            languages,
            files,
        }
    }

    /// The outlines it was made of, to make the next one of when some have changed.
    pub fn into_outlines(self) -> Vec<Outline> {
        let (mut files, imported) = (self.files, self.imported);
        for (file, words) in files.iter_mut().zip(imported) {
            file.imported = words.into_iter().collect();
        }
        files
    }

    pub fn files(&self) -> usize {
        self.files.len()
    }

    /// Every place of every file, the files themselves among them.
    pub fn all(&self) -> impl Iterator<Item = At> + '_ {
        let files = self.files.iter().enumerate();
        files.flat_map(|(file, one)| (0..one.places.len()).map(move |place| At { file, place }))
    }

    pub fn path(&self, at: At) -> &str {
        &self.files[at.file].path
    }

    pub fn place(&self, at: At) -> &Place {
        &self.files[at.file].places[at.place]
    }

    /// The places a person means by `name`, `Type.name`, `Type::name` or `path/to/file.rs:name`.
    pub fn named(&self, asked: &str) -> Vec<At> {
        let (path, asked) = match asked.rsplit_once(':') {
            Some((path, name)) if path.contains('.') && !path.ends_with(':') => (path, name),
            _ => ("", asked),
        };
        let name = simple(asked);
        let within = asked[..asked.len() - name.len()].trim_end_matches([':', '.', '#', '$']);
        let within = simple(within);
        let all = self.declared.get(name).into_iter().flatten().copied();
        all.filter(|at| {
            let file = self.path(*at);
            let fits = self.place(*at).within == within || stem(file) == within;
            file.ends_with(path) && (within.is_empty() || fits)
        })
        .collect()
    }

    /// The place at a line of a file, when something is declared there.
    pub fn at(&self, path: &str, line: usize) -> Option<At> {
        let by_path = |file: &Outline| file.path.as_str().cmp(path);
        let file = self.files.binary_search_by(by_path).ok()?;
        let places = self.files[file].places.iter().enumerate().skip(1);
        let holds = places.filter(|(_, place)| (place.first..=place.last).contains(&line));
        let place = holds.min_by_key(|(_, place)| place.last - place.first)?.0;
        Some(At { file, place })
    }

    /// What uses a place, the surest first. A place that uses it twice is there once.
    pub fn callers(&self, of: At) -> Vec<Link> {
        let name = simple(&self.place(of).name);
        let mut found: BTreeMap<At, Link> = BTreeMap::new();
        for (file, mention) in self.mentioned.get(name).into_iter().flatten() {
            let file = *file as usize;
            let (place, one) = &self.files[file].mentions[*mention as usize];
            let by = At {
                file,
                place: *place as usize,
            };
            if by == of {
                continue;
            }
            let (best, sure) = self.resolve(by, one);
            if best.contains(&of) {
                add(&mut found, by, one.line as usize, sure, best.len());
            }
        }
        ordered(found)
    }

    /// What a place uses, the surest first.
    pub fn uses(&self, by: At) -> Vec<Link> {
        let mut found: BTreeMap<At, Link> = BTreeMap::new();
        let mentions = self.files[by.file].mentions.iter();
        for (_, one) in mentions.filter(|(place, _)| *place as usize == by.place) {
            let (best, sure) = self.resolve(by, one);
            for of in best.iter().filter(|of| **of != by) {
                add(&mut found, *of, one.line as usize, sure, best.len());
            }
        }
        ordered(found)
    }

    /// Everything a change to a place can reach in at most `depth` steps.
    pub fn impact(&self, of: At, depth: usize) -> Impact {
        let mut steps = HashMap::from([(of, 0)]);
        let mut possible = HashSet::new();
        let mut next = VecDeque::from([of]);
        let mut reached = Vec::new();
        while let Some(at) = next.pop_front() {
            let step = steps[&at];
            if step == depth || at.place == 0 {
                continue;
            }
            for link in self.callers(at) {
                if link.sure == Sure::Possible {
                    possible.insert(link.at);
                } else if let Entry::Vacant(free) = steps.entry(link.at) {
                    free.insert(step + 1);
                    reached.push((link.at, step + 1));
                    next.push_back(link.at);
                }
            }
        }
        possible.retain(|at| !steps.contains_key(at));
        let mut possible: Vec<At> = possible.into_iter().collect();
        possible.sort();
        reached.sort_by_key(|(at, step)| (*step, *at));
        Impact { reached, possible }
    }

    /// The declarations a mention fits best, and how sure that is.
    fn resolve(&self, by: At, one: &Mention) -> (Vec<At>, Sure) {
        let Some(all) = self.declared.get(&*one.name) else {
            return (Vec::new(), Sure::Possible);
        };
        let holder = &self.place(by).within;
        // `super::shut()` says where it is, and not what it belongs to.
        let itself = one.on.as_ref() != "super" || one.dotted;
        let itself = itself && ["self", "this", "Self", "cls", "super", "base"].contains(&&*one.on);
        let mut best: Vec<At> = Vec::new();
        let mut most = 0;
        for at in all.iter().copied() {
            if self.languages[at.file] != self.languages[by.file] {
                continue;
            }
            let place = self.place(at);
            // A name that is only mentioned is a function's when it is no plain word.
            let does = !self.holds(place);
            if does && one.shape == Shape::Named && (one.dotted || !telling(&one.name)) {
                continue;
            }
            let fit = self.fit(by, holder, one, itself, at, place);
            if fit > most {
                most = fit;
                best.clear();
            }
            if fit == most && fit > 0 {
                best.push(at);
            }
        }
        let sure = match best.len() {
            1 if most >= 4 => Sure::Likely,
            1 if all.len() == 1 && self.alone(by, one, best[0]) => Sure::Likely,
            _ => Sure::Possible,
        };
        if best.len() > CROWD {
            best.clear();
        }
        (best, sure)
    }

    /// Whether the only declaration of a name is what a mention of it means. It may also be
    /// something from outside the project, or a local thing.
    fn alone(&self, by: At, one: &Mention, at: At) -> bool {
        let strict = ["rust", "python", "js"].contains(&self.languages[by.file]);
        let brought = |name: &str| self.imported[by.file].contains(name);
        let same = by.file == at.file;
        match one.on.is_empty() {
            // These languages say where a name comes from.
            true => same || !strict || brought(&one.name),
            false => {
                let within = self.place(at).within.as_str();
                telling(&one.name)
                    && !COMMON.contains(&&*one.name)
                    && (same || one.name.len() >= 10 || brought(within))
            }
        }
    }

    /// Whether a place is a type or a value, and not something that is called.
    fn holds(&self, place: &Place) -> bool {
        !does(&place.what)
    }

    /// How well a declaration fits a mention: 0 not at all, 4 and more when what is around the
    /// mention says it is that one.
    fn fit(&self, by: At, holder: &str, one: &Mention, itself: bool, at: At, place: &Place) -> u8 {
        let (here, there) = (self.path(by), self.path(at));
        let same = by.file == at.file;
        let near = folder(here) == folder(there);
        let module = [stem(there), folder(there).rsplit('/').next().unwrap_or("")];
        let brought = |name: &str| !name.is_empty() && self.imported[by.file].contains(name);
        if itself {
            return match !holder.is_empty() && place.within == holder {
                true => 5 + u8::from(same),
                // It may come from what the type is built on.
                false => u8::from(place.member),
            };
        }
        let path = !one.dotted && ["super", "crate"].contains(&&*one.on);
        if !one.on.is_empty() && !path {
            if *place.within == *one.on {
                return 6 + u8::from(same);
            }
            if module.contains(&&*one.on) && !place.member {
                return 5;
            }
            // `store.get()`, where `store` is a `Store`.
            let alike = one.on.replace('_', "").to_lowercase();
            if one.dotted && place.member && place.within.to_lowercase() == alike {
                return 4;
            }
            // Joined to a type or a module that is not this one.
            let known =
                one.on.starts_with(char::is_uppercase) && self.declared.contains_key(&*one.on);
            if !one.dotted || known {
                return u8::from(!known && &*one.on != "?" && !place.member);
            }
            return match place.member {
                // A free function is not called on a value.
                false => 0,
                true => 1 + u8::from(near || brought(&place.within)) + u8::from(same),
            };
        }
        if place.member && !self.holds(place) {
            // A method called with nothing before it: its own class's, where a language allows it.
            let bare = ["rust", "go", "python", "js"].contains(&self.languages[by.file]);
            return match place.within == holder && !bare {
                true => 5,
                false => 0,
            };
        }
        match () {
            () if same => 6,
            // What is inside a module of another file has to be brought here.
            () if !place.member && !place.within.is_empty() && !brought(&one.name) => 0,
            () if brought(&one.name) && module.iter().any(|name| brought(name)) => 5,
            () if near && ["go", "jvm", "c#", "c"].contains(&self.languages[by.file]) => 5,
            () if brought(&one.name) => 4,
            () if module.iter().any(|name| brought(name)) => 3,
            () if near => 2,
            () => 1,
        }
    }
}

fn add(found: &mut BTreeMap<At, Link>, at: At, line: usize, sure: Sure, among: usize) {
    let link = Link {
        at,
        line,
        sure,
        among,
    };
    let held = found.entry(at).or_insert_with(|| link.clone());
    if (sure, among) < (held.sure, held.among) {
        *held = link;
    }
}

fn ordered(found: BTreeMap<At, Link>) -> Vec<Link> {
    let mut links: Vec<Link> = found.into_values().collect();
    links.sort_by_key(|link| (link.sure, link.among, link.at));
    links
}

/// Whether what this word declares is called, and is not a type or a value.
pub(crate) fn does(what: &str) -> bool {
    let words = [
        "",
        "fn",
        "func",
        "function",
        "fun",
        "def",
        "defp",
        "sub",
        "proc",
        "procedure",
        "method",
    ];
    words.contains(&what)
}

fn folder(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(folder, _)| folder)
}

/// What a file is called by those who import it.
fn stem(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    let stem = name.split('.').next().unwrap_or(name);
    match stem {
        // These go by the name of their directory, and a crate's root by the crate's.
        "mod" | "index" | "__init__" => folder(path).rsplit('/').next().unwrap_or(stem),
        "lib" | "main" => "crate",
        _ => stem,
    }
}

/// Files that can use each other's names are of one language.
fn language(path: &str) -> &'static str {
    match mentions::extension(path).as_str() {
        "rs" => "rust",
        "go" => "go",
        "py" | "pyi" => "python",
        "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" | "mts" | "vue" | "svelte" => "js",
        "java" | "kt" | "kts" | "scala" | "groovy" => "jvm",
        "cs" | "razor" | "cshtml" => "c#",
        "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "hh" | "m" | "mm" | "cu" => "c",
        "rb" | "erb" | "rake" => "ruby",
        "sh" | "bash" | "zsh" | "" => "shell",
        "php" => "php",
        "swift" => "swift",
        "ps1" | "psm1" => "powershell",
        "ex" | "exs" => "elixir",
        "lua" => "lua",
        "sql" => "sql",
        "toml" | "yaml" | "yml" => "settings",
        _ => "other",
    }
}
