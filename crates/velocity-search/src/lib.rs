//! Finds the code that does a thing, in any language.
//!
//! A search for a word finds where it is written. This finds where a thing is done: it ranks
//! the declarations of a project, and the files themselves, by what their names, their comments
//! and their lines say, with BM25. An answer is a place to read, such as `src/fit.rs:50-92`.
//!
//! Where the words people would ask with are not in the code, an author can add them in a
//! comment, in whatever form the language has: `kw:` above a declaration, `file-kw:` near the top
//! of a file.
//!
//! ```text
//! // file-kw: fit window budget squeeze
//! // kw: truncate shorten
//! ```
//!
//! [`map`] says what uses what: the callers of a thing, what it uses, and what a change can reach.
//!
//! A search stores nothing, so no answer is out of date. Each search reads the texts it is given, and
//! counts only the words that were asked for. This crate opens no file and depends on nothing: whoever
//! calls it decides what may be read. `velocity-find` is the program that searches a directory.
// file-kw: bm25 code search index ranking query relevance

pub mod changed;
pub mod map;
mod mentions;
mod pieces;
pub mod told;
mod words;

pub use mentions::{Mention, Names, Shape};
pub use pieces::Kind;
use pieces::Piece;

/// Which files may answer.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Scope {
    #[default]
    Code,
    Docs,
    /// Everything, data files too.
    All,
}

impl Scope {
    /// The scope of this name: `code`, `docs` or `all`.
    pub fn named(name: &str) -> Option<Self> {
        match name {
            "code" => Some(Self::Code),
            "docs" => Some(Self::Docs),
            "all" => Some(Self::All),
            _ => None,
        }
    }

    fn takes(self, kind: Kind) -> bool {
        match self {
            Self::Code => kind == Kind::Code,
            Self::Docs => kind == Kind::Docs,
            Self::All => true,
        }
    }
}

/// One answer.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub path: String,
    /// The first and last line to read, counted from 1.
    pub first: usize,
    pub last: usize,
    /// The word that declares it in its language, `file`, `section`, or nothing for a stretch of
    /// lines or a function its language declares with no word.
    pub what: String,
    /// Its name, or nothing for a stretch of lines.
    pub name: String,
    /// What it is declared in, such as the class of a method.
    pub within: String,
    /// The first sentence of its comment, or its first line.
    pub about: String,
    pub score: f64,
}

/// What a search found, best first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found {
    pub hits: Vec<Hit>,
    /// How many places matched, the ones left out among them.
    pub matched: usize,
}

const K1: f64 = 1.2;
const B: f64 = 0.5;
// How much a word counts for, by where it is.
const MARKED: f64 = 5.0;
const NAME: f64 = 4.0;
const SAID: f64 = 2.0;
const HEAD: f64 = 1.5;
const PATH: f64 = 1.0;
const WITHIN: f64 = 1.0;
const BODY: f64 = 0.4;
/// A stretch of lines nothing names is worth less than a declaration.
const UNNAMED: f64 = 0.6;
/// For a piece, what the introduction of its file says.
const AROUND: f64 = 0.4;
/// What a test is worth beside what it tests, unless tests were asked for.
const TEST: f64 = 0.5;

/// Words of a question that say how it is asked and not what about.
const FILLER: &[&str] = &[
    "the", "an", "and", "or", "of", "to", "in", "on", "at", "by", "for", "from", "with", "is",
    "are", "was", "be", "been", "it", "its", "this", "that", "these", "those", "do", "does", "did",
    "how", "what", "when", "where", "which", "who", "why", "can", "could", "should", "would",
    "will", "we", "you", "my", "me", "there", "if", "as", "has", "have", "had", "other", "may",
    "than", "then", "into", "only", "every", "any", "some", "about", "because",
];

/// The words of a question, each once.
struct Asked(Vec<String>);

impl Asked {
    fn of(question: &str) -> Self {
        let mut asked: Vec<String> = Vec::new();
        words::each(question, |word| {
            if !asked.iter().any(|known| known == word) {
                asked.push(word.to_string());
            }
        });
        // A question of nothing else is still a question.
        let filler = |word: &String| FILLER.contains(&word.as_str());
        if !asked.iter().all(filler) {
            asked.retain(|word| !filler(word));
        }
        Self(asked)
    }

    /// Adds what a text is worth for each word. Returns how many words the text has.
    fn count(&self, text: &str, worth: f64, into: &mut [f64]) -> usize {
        let mut length = 0;
        words::each(text, |word| {
            length += 1;
            if let Some(at) = self.0.iter().position(|asked| asked == word) {
                into[at] += worth;
            }
        });
        length
    }
}

/// A piece that holds at least one of the words, before it is scored.
struct Candidate {
    hit: Hit,
    counts: Vec<f64>,
    length: f64,
    worth: f64,
}

/// A search under way. Files are added one at a time and none is kept, so a tree of any size can
/// be searched, and by several threads: each has a search of its own, and they are joined.
pub struct Search {
    asked: Asked,
    /// Whether the question is about tests.
    tests: bool,
    scope: Scope,
    candidates: Vec<Candidate>,
    files: usize,
    pieces: usize,
    length: f64,
}

impl Search {
    /// A search for the places that answer a question in plain words.
    pub fn new(question: &str, scope: Scope) -> Self {
        let asked = Asked::of(question);
        Self {
            tests: asked.0.iter().any(|word| word == "test"),
            asked,
            scope,
            candidates: Vec::new(),
            files: 0,
            pieces: 0,
            length: 0.0,
        }
    }

    /// How many files have been searched: the ones the scope takes.
    pub fn files(&self) -> usize {
        self.files
    }

    /// Searches one file. `path` is what an answer shows, with `/` between its parts.
    pub fn add(&mut self, path: &str, text: &str) {
        let kind = pieces::kind(path, text);
        if self.asked.0.is_empty() || !self.scope.takes(kind) {
            return;
        }
        self.files += 1;
        let pieces = pieces::pieces(path, text, kind);
        let zero = vec![0.0; self.asked.0.len()];
        let mut placed = zero.clone();
        self.asked.count(path, PATH, &mut placed);
        let mut around = zero.clone();
        for text in pieces[0].said.iter().chain(&pieces[0].marked) {
            self.asked.count(text, AROUND, &mut around);
        }
        for (at, piece) in pieces.iter().enumerate() {
            let mut own = zero.clone();
            let mut length = self.asked.count(&piece.name, NAME, &mut own);
            length += self.asked.count(&piece.within, WITHIN, &mut own);
            for (texts, worth) in [
                (&piece.marked, MARKED),
                (&piece.said, SAID),
                (&piece.head, HEAD),
                (&piece.body, BODY),
            ] {
                for text in texts {
                    length += self.asked.count(text, worth, &mut own);
                }
            }
            self.pieces += 1;
            self.length += length as f64;
            // Its surroundings add to what a piece says, and are no answer alone.
            if own.iter().all(|count| *count == 0.0) {
                continue;
            }
            for (own, (placed, around)) in own.iter_mut().zip(placed.iter().zip(&around)) {
                *own += placed + if at > 0 { *around } else { 0.0 };
            }
            let tested = if piece.test && !self.tests { TEST } else { 1.0 };
            let named = if piece.name.is_empty() { UNNAMED } else { 1.0 };
            self.candidates.push(Candidate {
                hit: Hit {
                    path: path.to_string(),
                    first: piece.first,
                    last: piece.last,
                    what: piece.what.clone(),
                    name: piece.name.clone(),
                    within: piece.within.clone(),
                    about: about(piece, &pieces[1..]),
                    score: 0.0,
                },
                counts: own,
                length: length as f64,
                worth: tested * named,
            });
        }
    }

    /// Takes in what another search for the same question found in other files.
    pub fn join(&mut self, other: Self) {
        self.candidates.extend(other.candidates);
        self.files += other.files;
        self.pieces += other.pieces;
        self.length += other.length;
    }

    /// Ranks what was found and gives the best `most`. The order does not depend on the order
    /// the files came in.
    pub fn finish(self, most: usize) -> Found {
        rank(self, most)
    }
}

fn rank(search: Search, most: usize) -> Found {
    let Search {
        asked,
        mut candidates,
        pieces,
        length,
        ..
    } = search;
    let average = (length / pieces.max(1) as f64).max(1.0);
    let held: Vec<usize> = (0..asked.0.len())
        .map(|word| {
            candidates
                .iter()
                .filter(|one| one.counts[word] > 0.0)
                .count()
        })
        .collect();
    let using = held.iter().filter(|held| **held > 0).count().max(1);
    for one in &mut candidates {
        let (mut score, mut met) = (0.0, 0);
        for (word, count) in one.counts.iter().enumerate() {
            if *count == 0.0 {
                continue;
            }
            let (all, held) = (pieces as f64, held[word] as f64);
            let rarity = (1.0 + (all - held + 0.5) / (held + 0.5)).ln();
            let long = 1.0 - B + B * one.length / average;
            score += rarity * count * (K1 + 1.0) / (count + K1 * long);
            met += 1;
        }
        // Two of the words asked for beat one of them said often.
        one.hit.score = score * one.worth * (0.5 + 0.5 * met as f64 / using as f64);
    }
    candidates.retain(|one| one.hit.score > 0.0);
    candidates.sort_by(|one, other| {
        let place = |one: &Candidate| (one.hit.path.clone(), one.hit.first, one.hit.last);
        other
            .hit
            .score
            .total_cmp(&one.hit.score)
            .then_with(|| place(one).cmp(&place(other)))
    });
    let matched = candidates.len();
    let hits = candidates
        .into_iter()
        .take(most)
        .map(|one| one.hit)
        .collect();
    Found { hits, matched }
}

/// How long the line about an answer may be, in characters.
const ABOUT: usize = 160;

/// The first sentence of a piece's comment. Without one, the line that declares it, and for a
/// file the names of what is in it.
fn about(piece: &Piece<'_>, rest: &[Piece<'_>]) -> String {
    let said = piece.said.iter().copied();
    let said = said.skip_while(|said| said.is_empty());
    let said: Vec<&str> = said.take_while(|said| !said.is_empty()).collect();
    let mut text = if !said.is_empty() {
        untagged(&said.join(" "))
    } else if piece.what == "file" {
        let named = rest.iter().filter(|piece| !piece.name.is_empty());
        let names: Vec<&str> = named.take(12).map(|piece| piece.name.as_str()).collect();
        names.join(", ")
    } else {
        let line = piece.head.last().or(piece.body.first());
        line.map_or("", |line| line.trim()).to_string()
    };
    if !said.is_empty()
        && let Some(end) = text.find(". ")
    {
        text.truncate(end + 1);
    }
    match text.char_indices().nth(ABOUT) {
        Some((cut, _)) => format!("{}…", text[..cut].trim_end()),
        None => text,
    }
}

/// A comment without the tags C# and Java write in theirs.
fn untagged(text: &str) -> String {
    let (mut clean, mut rest) = (String::new(), text);
    while let Some(open) = rest.find('<') {
        let tag = rest[open + 1..].starts_with(|c: char| c == '/' || c.is_ascii_lowercase());
        let close = rest[open..].find('>').filter(|_| tag);
        let to = close.map_or(open + 1, |_| open);
        clean.push_str(&rest[..to]);
        rest = &rest[close.map_or(open + 1, |close| open + close + 1)..];
    }
    clean.push_str(rest);
    clean.trim().to_string()
}

/// An answer as a person or a model reads it: a place, what is there, and what it is for.
impl std::fmt::Display for Hit {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(to, "{}:{}-{}", self.path, self.first, self.last)?;
        if self.what == "file" {
            write!(to, "  the file")?;
        } else if !self.name.is_empty() {
            let space = if self.what.is_empty() { "" } else { " " };
            write!(to, "  {}{space}{}", self.what, self.name)?;
        }
        if !self.within.is_empty() {
            write!(to, "  in {}", self.within)?;
        }
        match self.about.is_empty() {
            true => Ok(()),
            false => write!(to, "\n    {}", self.about),
        }
    }
}
