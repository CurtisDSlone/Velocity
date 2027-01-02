//! What was read of each file, kept between runs so that only a changed file is read again.
//!
//! It is a copy of what the files say and never the only one: it lives in the user's cache
//! directory, one file for each directory searched, and one that is missing, damaged or of another
//! version is made again. A file counts as changed when its size or the time it was written differs.
// file-kw: cache incremental index persistence serialize stale mtime

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use velocity_search::map::{Outline, Place};
use velocity_search::{Mention, Names, Shape};

/// Changes with what is kept and with how a file is read, so that an old one is not believed.
const VERSION: &str = concat!("velocity-find map 2 ", env!("CARGO_PKG_VERSION"), "\n");

/// The size of a file and when it was written.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Stamp {
    size: u64,
    written: u64,
}

impl Stamp {
    /// Nothing when the file was written just now: another write in the same instant would not
    /// show, so it is read again next time.
    pub fn of(about: &std::fs::Metadata) -> Option<Self> {
        let written = about.modified().ok()?;
        let age = SystemTime::now().duration_since(written).ok()?;
        let written = written.duration_since(UNIX_EPOCH).ok()?.as_nanos();
        (age > Duration::from_secs(2)).then_some(Self {
            size: about.len(),
            written: written as u64,
        })
    }
}

/// What is known of a file. One that is not code has no outline.
#[derive(Clone, Debug, PartialEq)]
pub struct Known {
    pub stamp: Stamp,
    pub outline: Option<Outline>,
}

/// Where the map of a directory is kept, when there is anywhere.
pub fn place(root: &Path) -> Option<PathBuf> {
    let set = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
    let base = set("VELOCITY_FIND_CACHE").map(PathBuf::from).or_else(|| {
        let cache = set("XDG_CACHE_HOME").or_else(|| set("LOCALAPPDATA"));
        let cache = cache.map(PathBuf::from);
        let cache = cache.or_else(|| Some(PathBuf::from(set("HOME")?).join(".cache")))?;
        Some(cache.join("velocity-find"))
    })?;
    let root = root.canonicalize().ok()?;
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    root.hash(&mut hash);
    Some(base.join(format!("{:016x}.map", hash.finish())))
}

/// Reads what was kept: nothing when there is none that can be believed.
pub fn read(from: &Path) -> HashMap<String, Known> {
    let bytes = std::fs::read(from).unwrap_or_default();
    decode(&bytes).unwrap_or_default()
}

/// Keeps what is known, in one step, so that two runs at once cannot leave half of it. A cache that
/// cannot be written only makes the next run slower.
pub fn write(to: &Path, known: &HashMap<String, Known>) -> std::io::Result<()> {
    if let Some(folder) = to.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let beside = to.with_extension(format!("{}.new", std::process::id()));
    std::fs::write(&beside, encode(known))?;
    std::fs::rename(&beside, to).inspect_err(|_| {
        let _ = std::fs::remove_file(&beside);
    })
}

fn encode(known: &HashMap<String, Known>) -> Vec<u8> {
    let mut to = Writer::default();
    to.number(known.len() as u64);
    for (path, one) in known {
        to.text(path);
        to.number(one.stamp.size);
        to.number(one.stamp.written);
        to.number(u64::from(one.outline.is_some()));
        let Some(outline) = &one.outline else {
            continue;
        };
        to.number(outline.places.len() as u64);
        for place in &outline.places {
            to.number(place.first as u64);
            to.number(place.last as u64);
            for text in [&place.what, &place.name, &place.within, &place.about] {
                to.text(text);
            }
            to.number(u64::from(place.test) + 2 * u64::from(place.member));
        }
        to.number(outline.mentions.len() as u64);
        for (at, one) in &outline.mentions {
            to.number(u64::from(*at));
            to.shared(&one.name);
            to.shared(&one.on);
            to.number(u64::from(one.dotted) + 2 * u64::from(one.shape == Shape::Called));
            to.number(u64::from(one.line));
        }
        to.number(outline.imported.len() as u64);
        outline.imported.iter().for_each(|word| to.text(word));
    }
    // The texts that are shared come first, for what follows to point at.
    let mut all = Writer {
        bytes: VERSION.as_bytes().to_vec(),
        ..Writer::default()
    };
    all.number(to.order.len() as u64);
    to.order.iter().for_each(|text| all.text(text));
    all.bytes.extend_from_slice(&to.bytes);
    all.bytes
}

fn decode(bytes: &[u8]) -> Option<HashMap<String, Known>> {
    let mut from = Reader(bytes.strip_prefix(VERSION.as_bytes())?);
    let (mut names, mut shared) = (Names::default(), Vec::new());
    for _ in 0..from.number()? {
        shared.push(names.one(&from.text()?));
    }
    let mut known = HashMap::new();
    for _ in 0..from.number()? {
        let path = from.text()?;
        let stamp = Stamp {
            size: from.number()?,
            written: from.number()?,
        };
        let mut outline = None;
        if from.number()? == 1 {
            let mut one = Outline {
                path: path.clone(),
                ..Outline::default()
            };
            for _ in 0..from.number()? {
                let mut place = Place {
                    first: from.number()? as usize,
                    last: from.number()? as usize,
                    what: from.text()?,
                    name: from.text()?,
                    within: from.text()?,
                    about: from.text()?,
                    ..Place::default()
                };
                let how = from.number()?;
                (place.test, place.member) = (how & 1 == 1, how & 2 == 2);
                one.places.push(place);
            }
            for _ in 0..from.number()? {
                let at = from.number()? as u32;
                let name = shared.get(from.number()? as usize)?.clone();
                let on = shared.get(from.number()? as usize)?.clone();
                let how = from.number()?;
                let mention = Mention {
                    name,
                    on,
                    dotted: how & 1 == 1,
                    shape: if how & 2 == 2 {
                        Shape::Called
                    } else {
                        Shape::Named
                    },
                    line: from.number()? as u32,
                };
                // A damaged file must not lead out of what it describes.
                one.places.get(at as usize)?;
                one.mentions.push((at, mention));
            }
            for _ in 0..from.number()? {
                one.imported.push(from.text()?);
            }
            one.mentions.shrink_to_fit();
            one.places.shrink_to_fit();
            outline = Some(one);
        }
        known.insert(path, Known { stamp, outline });
    }
    from.0.is_empty().then_some(known)
}

/// Numbers seven bits at a time, and texts after their length.
#[derive(Default)]
struct Writer<'a> {
    bytes: Vec<u8>,
    /// Where each shared text is in `order`.
    shared: HashMap<&'a str, u64>,
    order: Vec<&'a str>,
}

impl<'a> Writer<'a> {
    fn shared(&mut self, text: &'a Arc<str>) {
        let next = self.order.len() as u64;
        let at = *self.shared.entry(text).or_insert(next);
        if at == next {
            self.order.push(text);
        }
        self.number(at);
    }

    fn number(&mut self, mut number: u64) {
        while number >= 0x80 {
            self.bytes.push(number as u8 | 0x80);
            number >>= 7;
        }
        self.bytes.push(number as u8);
    }

    fn text(&mut self, text: &str) {
        self.number(text.len() as u64);
        self.bytes.extend_from_slice(text.as_bytes());
    }
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn number(&mut self) -> Option<u64> {
        let mut number = 0;
        for shift in (0..64).step_by(7) {
            let (byte, rest) = self.0.split_first()?;
            self.0 = rest;
            number |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Some(number);
            }
        }
        None
    }

    fn text(&mut self) -> Option<String> {
        let length = self.number()? as usize;
        let (text, rest) = self.0.split_at_checked(length)?;
        self.0 = rest;
        std::str::from_utf8(text).ok().map(str::to_string)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_kept_is_read_back_and_a_damaged_one_is_not_believed() {
        let text = "use a::b;\n/// Opens.\nfn open_it() { b::shut(1); }\n";
        let stamp = Stamp {
            size: 300,
            written: u64::MAX,
        };
        let known = HashMap::from([
            (
                "src/a.rs".to_string(),
                Known {
                    stamp,
                    outline: Outline::of("src/a.rs", text),
                },
            ),
            (
                "a.md".to_string(),
                Known {
                    stamp,
                    outline: None,
                },
            ),
        ]);
        let bytes = encode(&known);
        assert_eq!(decode(&bytes), Some(known));
        for cut in 0..bytes.len() {
            assert_eq!(decode(&bytes[..cut]), None, "{cut}");
        }
        let mut other = bytes.clone();
        other[18] ^= 1;
        assert_eq!(decode(&other), None);
    }
}
