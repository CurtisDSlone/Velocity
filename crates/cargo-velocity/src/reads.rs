//! Finds the places where a package's test code names a file of the project to read while the
//! test runs.
//!
//! Where a stored pass depends on the files its test binary was built from, a file a test
//! opens while it runs is no part of that: the pass is reused after the file changes, unless
//! the `[[tests]]` entry lists it under `inputs`. This reads the test code for paths it can
//! work out, so that the check can say which of them nothing covers.
//!
//! Only a path that is written down is worked out, and there are two ways to write one that a
//! test can rely on:
//!
//! - from the package's own directory: `env!("CARGO_MANIFEST_DIR")`, alone or inside
//!   `concat!` or `format!("{}/..", ..)`, through `Path::new`, `PathBuf::from` and `.join`
//!   with a string. Where a `.join` takes something that is not a string, the path stops
//!   there and what was written before it is the directory the test reads under.
//! - as a string given straight to a function of `std::fs` or `tokio::fs` that reads, which
//!   is relative to the package's directory, where cargo runs its tests.
//!
//! Nothing else is guessed: a temporary directory, a variable, a path a function returns, a
//! read a binding makes with a path of its own. It is a reader of text, as the scan for
//! effects is.
// file-kw: test inputs fixtures files read undeclared dependency
use crate::effects::{test_files, test_only};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::visit::Visit;

/// The functions of `std::fs` and `tokio::fs` whose first argument is a path they read.
const READERS: [&str; 10] = [
    "read",
    "read_to_string",
    "read_dir",
    "read_link",
    "metadata",
    "symlink_metadata",
    "canonicalize",
    "exists",
    "copy",
    "File::open",
];

/// One path test code names: the line, and the path as it is written, which starts at the
/// package's directory either way.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Read {
    pub line: usize,
    pub written: String,
}

/// A path test code names that neither the build nor `inputs` covers.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize)]
pub struct Unlisted {
    /// The `[[tests]]` entry whose pass depends on it.
    pub test: String,
    /// Where it is named, as `file:line`.
    pub at: String,
    /// The path as the test writes it, from the package's directory.
    pub written: String,
    /// The same place as `inputs` would name it: from where `check` runs.
    pub path: String,
}

/// What covers a path: the files and directories a build read, and the `inputs` of the entry.
pub struct Covered {
    pub files: Vec<PathBuf>,
    pub directories: Vec<PathBuf>,
}

impl Covered {
    fn covers(&self, path: &Path) -> bool {
        self.files.iter().any(|file| file == path)
            || self
                .directories
                .iter()
                .any(|directory| path.starts_with(directory))
    }
}

/// The reads of a package that nothing covers. A path is left out when it cannot be a file
/// of the project that a later edit would change: one that is not there now, one outside the
/// workspace, and one in the build directory.
pub fn unlisted(
    test: &str,
    reads: &[(PathBuf, Read)],
    package: &Path,
    covered: &Covered,
    workspace: &Path,
    target: &Path,
) -> Vec<Unlisted> {
    let here = std::env::current_dir().unwrap_or_default();
    let shown = |path: &Path, from: &Path| {
        path.strip_prefix(from)
            .unwrap_or(path)
            .display()
            .to_string()
    };
    let mut found: Vec<Unlisted> = reads
        .iter()
        .filter_map(|(file, read)| {
            let path = crate::built::straightened(&package.join(&read.written));
            let ours = path.starts_with(workspace) && !path.starts_with(target);
            (ours && path.exists() && !covered.covers(&path)).then(|| Unlisted {
                test: test.to_owned(),
                at: format!("{}:{}", shown(&package.join(file), workspace), read.line),
                written: read.written.clone(),
                path: shown(&path, &here),
            })
        })
        .collect();
    found.dedup();
    found
}

/// Every path the test code of the package in `directory` names, with the file it is in. The
/// answer is kept in the store's cache while no source file changes.
///
/// `tests` are the directories of the package's integration tests, as paths in the package.
/// Everything in them is test code, with no `#[cfg(test)]` to say so.
pub fn in_package(directory: &Path, tests: &[PathBuf]) -> Result<Vec<(PathBuf, Read)>, String> {
    use sha2::{Digest, Sha256};
    let mut files = Vec::new();
    let mut places = vec![PathBuf::from("src")];
    places.extend(
        tests
            .iter()
            .filter(|place| !place.starts_with("src"))
            .cloned(),
    );
    places.sort();
    places.dedup();
    for place in &places {
        if directory.join(place).is_dir() {
            crate::collect_files(&directory.join(place), true, &mut files)?;
        }
    }
    files.sort();
    files.dedup();
    let mut hasher = Sha256::new();
    // What the scan looks for is part of the answer, and so is where it takes test code to be.
    hasher.update(b"paths test code names, 2\0");
    for place in tests {
        hasher.update(place.to_string_lossy().as_bytes());
        hasher.update([0]);
    }
    hasher.update([0]);
    let mut sources = Vec::new();
    for file in files {
        if file.extension().is_none_or(|extension| extension != "rs") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&file) else {
            continue;
        };
        let relative = file.strip_prefix(directory).unwrap_or(&file).to_owned();
        hasher.update(relative.to_string_lossy().as_bytes());
        hasher.update([0]);
        hasher.update(text.as_bytes());
        hasher.update([0]);
        sources.push((relative, text));
    }
    let key = format!("{:x}", hasher.finalize());
    let name = directory.display().to_string();
    let cache = crate::cache_file("reads.json");
    type Kept = BTreeMap<String, (String, Vec<Vec<(usize, String)>>)>;
    let mut kept: Kept = cache
        .as_ref()
        .and_then(|path| std::fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    let found = match kept.get(&name) {
        Some((stored, found)) if *stored == key && found.len() == sources.len() => found.clone(),
        _ => {
            let found: Vec<Vec<(usize, String)>> = scan_with(&sources, tests)
                .into_iter()
                .map(|file| file.into_iter().map(|r| (r.line, r.written)).collect())
                .collect();
            kept.insert(name, (key, found.clone()));
            if let Some(path) = &cache
                && let Ok(bytes) = serde_json::to_vec(&kept)
            {
                let _ = std::fs::write(path, bytes);
            }
            found
        }
    };
    Ok(sources
        .into_iter()
        .zip(found)
        .flat_map(|((file, _), reads)| {
            reads
                .into_iter()
                .map(move |(line, written)| (file.clone(), Read { line, written }))
        })
        .collect())
}

/// Every such path in a package's test code: one list per file, in the order given. Each file
/// comes with its path in the package, which is how a file declared `#[cfg(test)] mod name;`
/// is known to be test code throughout. A file that does not parse yields nothing.
#[cfg(test)]
pub fn scan(files: &[(PathBuf, String)]) -> Vec<Vec<Read>> {
    scan_with(files, &[])
}

/// The same, where every file under one of `whole` is test code whatever declares it: the
/// directories of integration tests.
pub fn scan_with(files: &[(PathBuf, String)], whole: &[PathBuf]) -> Vec<Vec<Read>> {
    let parsed: Vec<&Option<syn::File>> = files
        .iter()
        .map(|(_, source)| crate::parsed::file(source))
        .collect();
    let placed: Vec<(&Path, Option<&syn::File>)> = files
        .iter()
        .zip(&parsed)
        .map(|((place, _), parsed)| (place.as_path(), parsed.as_ref()))
        .collect();
    let tests = test_files(&placed);
    parsed
        .iter()
        .zip(tests)
        .zip(files)
        .map(|((parsed, test), (place, _))| {
            let test = test || whole.iter().any(|directory| place.starts_with(directory));
            let Some(file) = parsed else {
                return Vec::new();
            };
            let mut names = Names::default();
            names.visit_file(file);
            let mut found = Found {
                names: names.0,
                in_test: test,
                reads: Vec::new(),
            };
            found.visit_file(file);
            found
                .reads
                .sort_by(|a, b| (a.line, &a.written).cmp(&(b.line, &b.written)));
            found.reads.dedup();
            found.reads
        })
        .collect()
}

/// What every `use` in a file calls things, test code included.
#[derive(Default)]
struct Names(BTreeMap<String, String>);

impl Names {
    fn tree(&mut self, prefix: &str, tree: &syn::UseTree) {
        let join = |name: &syn::Ident| match prefix {
            "" => name.to_string(),
            prefix => format!("{prefix}::{name}"),
        };
        match tree {
            syn::UseTree::Path(path) => self.tree(&join(&path.ident), &path.tree),
            syn::UseTree::Name(name) if name.ident == "self" => {
                let last = prefix.rsplit("::").next().unwrap_or(prefix);
                self.0.insert(last.to_owned(), prefix.to_owned());
            }
            syn::UseTree::Name(name) => {
                self.0.insert(name.ident.to_string(), join(&name.ident));
            }
            syn::UseTree::Rename(rename) => {
                self.0
                    .insert(rename.rename.to_string(), join(&rename.ident));
            }
            syn::UseTree::Glob(_) => {}
            syn::UseTree::Group(group) => {
                for tree in &group.items {
                    self.tree(prefix, tree);
                }
            }
        }
    }
}

impl<'ast> Visit<'ast> for Names {
    fn visit_item_use(&mut self, item: &'ast syn::ItemUse) {
        self.tree("", &item.tree);
    }
}

/// Where a written path starts.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Root {
    /// `env!("CARGO_MANIFEST_DIR")`.
    Package,
    /// A relative path given to a function that reads: the directory the test runs in.
    Here,
}

fn string(expression: &syn::Expr) -> Option<String> {
    match expression {
        syn::Expr::Lit(syn::ExprLit {
            lit: syn::Lit::Str(text),
            ..
        }) => Some(text.value()),
        syn::Expr::Reference(reference) => string(&reference.expr),
        syn::Expr::Paren(inner) => string(&inner.expr),
        syn::Expr::Group(inner) => string(&inner.expr),
        _ => None,
    }
}

fn arguments(mac: &syn::Macro) -> Option<Vec<syn::Expr>> {
    mac.parse_body_with(Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated)
        .ok()
        .map(|arguments| arguments.into_iter().collect())
}

/// The path an expression writes down, as its root and the text after it. `literal` says a
/// bare string counts, which it does only where it is handed to a function that reads.
fn written(expression: &syn::Expr, literal: bool) -> Option<(Root, String)> {
    match expression {
        syn::Expr::Lit(_) if literal => Some((Root::Here, string(expression)?)),
        syn::Expr::Reference(reference) => written(&reference.expr, literal),
        syn::Expr::Paren(inner) => written(&inner.expr, literal),
        syn::Expr::Group(inner) => written(&inner.expr, literal),
        syn::Expr::Macro(call) => {
            let name = call.mac.path.segments.last()?.ident.to_string();
            let arguments = arguments(&call.mac)?;
            match (name.as_str(), arguments.as_slice()) {
                ("env", [name]) => {
                    (string(name)? == "CARGO_MANIFEST_DIR").then(|| (Root::Package, String::new()))
                }
                ("concat", [first, rest @ ..]) => {
                    let (root, mut text) = written(first, false)?;
                    for part in rest {
                        text.push_str(&string(part)?);
                    }
                    Some((root, text))
                }
                // `format!("{}/fixtures", env!("CARGO_MANIFEST_DIR"))` and nothing cleverer.
                ("format", [format, only]) => {
                    let format = string(format)?;
                    let rest = format.strip_prefix("{}")?;
                    let (root, text) = written(only, false)?;
                    (!rest.contains(['{', '}'])).then(|| (root, format!("{text}{rest}")))
                }
                _ => None,
            }
        }
        syn::Expr::Call(call) => {
            let syn::Expr::Path(function) = &*call.func else {
                return None;
            };
            let mut segments = function.path.segments.iter().rev();
            let (name, owner) = (segments.next()?, segments.next()?);
            let wraps = matches!(
                (
                    owner.ident.to_string().as_str(),
                    name.ident.to_string().as_str()
                ),
                ("Path", "new") | ("PathBuf", "from") | ("String", "from") | ("OsStr", "new")
            );
            match (wraps, call.args.len()) {
                (true, 1) => written(&call.args[0], literal),
                _ => None,
            }
        }
        syn::Expr::MethodCall(call) => {
            let name = call.method.to_string();
            match (name.as_str(), call.args.len()) {
                ("join", 1) => {
                    let part = string(&call.args[0])?;
                    let (root, text) = written(&call.receiver, literal)?;
                    // A part that starts at the root of the file system replaces what it joins.
                    (!part.starts_with('/')).then(|| (root, format!("{text}/{part}")))
                }
                (
                    "into" | "to_owned" | "to_string" | "to_path_buf" | "clone" | "as_ref"
                    | "as_path" | "as_str",
                    0,
                ) => written(&call.receiver, literal),
                _ => None,
            }
        }
        _ => None,
    }
}

struct Found {
    names: BTreeMap<String, String>,
    in_test: bool,
    reads: Vec<Read>,
}

impl Found {
    /// Whether a call is to a function that reads the path it is given first.
    fn reads_its_argument(&self, function: &syn::Path) -> bool {
        let mut segments: Vec<String> = function
            .segments
            .iter()
            .map(|segment| segment.ident.to_string())
            .collect();
        if function.leading_colon.is_none()
            && let Some(full) = segments.first().and_then(|first| self.names.get(first))
        {
            segments.splice(0..1, full.split("::").map(str::to_owned));
        }
        let path = segments.join("::");
        ["std::fs::", "tokio::fs::"].iter().any(|module| {
            path.strip_prefix(module)
                .is_some_and(|name| READERS.contains(&name))
        })
    }

    fn note(&mut self, expression: &syn::Expr, text: &str) {
        let written = text.trim_start_matches('/');
        // The package directory with nothing after it says where, not what.
        if !written.is_empty() {
            self.reads.push(Read {
                line: expression.span().start().line,
                written: written.to_owned(),
            });
        }
    }
}

impl<'ast> Visit<'ast> for Found {
    fn visit_item(&mut self, item: &'ast syn::Item) {
        let attributes: &[syn::Attribute] = match item {
            syn::Item::Const(item) => &item.attrs,
            syn::Item::Fn(item) => &item.attrs,
            syn::Item::Impl(item) => &item.attrs,
            syn::Item::Mod(item) => &item.attrs,
            syn::Item::Static(item) => &item.attrs,
            _ => &[],
        };
        let outside = self.in_test;
        self.in_test = outside || test_only(attributes);
        syn::visit::visit_item(self, item);
        self.in_test = outside;
    }

    fn visit_expr(&mut self, expression: &'ast syn::Expr) {
        if self.in_test {
            if let Some((Root::Package, text)) = written(expression, false) {
                // The whole of it is one path: its parts are not paths of their own.
                self.note(expression, &text);
                return;
            }
            if let syn::Expr::Call(call) = expression
                && let syn::Expr::Path(function) = &*call.func
                && self.reads_its_argument(&function.path)
                && let Some(first) = call.args.first()
                && let Some((Root::Here, text)) = written(first, true)
            {
                // A path from the root of the file system is not one of the project's.
                if !text.starts_with('/') {
                    self.note(first, &text);
                }
                return;
            }
        }
        syn::visit::visit_expr(self, expression);
    }

    // `assert!(fs::read("a").is_ok())`: the arguments of most macros are expressions.
    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        for argument in arguments(mac).unwrap_or_default() {
            self.visit_expr(&argument);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(source: &str) -> Vec<(usize, String)> {
        scan(&[(PathBuf::from("src/main.rs"), source.to_owned())])
            .remove(0)
            .into_iter()
            .map(|read| (read.line, read.written))
            .collect()
    }

    #[test]
    fn a_path_from_the_package_directory_is_worked_out_however_it_is_built() {
        let source = r#"
#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    #[test]
    fn t() {
        let mock = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Mock");
        let nested = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures/a.json");
        let joined = concat!(env!("CARGO_MANIFEST_DIR"), "/scenarios/one.yaml");
        let made = format!("{}/data", env!("CARGO_MANIFEST_DIR"));
        assert!(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("seen/in/a/macro").exists());
        let _ = (mock, nested, joined, made);
    }
}
"#;
        assert_eq!(
            found(source),
            [
                (7, "../../Mock".to_owned()),
                (8, "tests/fixtures/a.json".to_owned()),
                (9, "scenarios/one.yaml".to_owned()),
                (10, "data".to_owned()),
                (11, "seen/in/a/macro".to_owned()),
            ]
        );
    }

    #[test]
    fn a_path_stops_where_it_is_no_longer_written_down() {
        let source = r#"
#[cfg(test)]
mod tests {
    #[test]
    fn t() {
        let name = "a.json";
        // The directory is known, the file in it is not.
        let one = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures").join(name);
        // Nothing after the package directory: it says where, not what.
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let under = root.join("anything");
        let other = env!("OTHER_DIR");
        let temp = tempfile::tempdir().unwrap();
        let made = temp.path().join("made.txt");
        std::fs::write(&made, "x").unwrap();
        let _ = std::fs::read_to_string(&made);
        let _ = std::fs::read_to_string(format!("{}/{name}", env!("CARGO_MANIFEST_DIR")));
    }
}
"#;
        assert_eq!(found(source), [(8, "fixtures".to_owned())]);
    }

    #[test]
    fn a_string_handed_to_a_function_that_reads_is_a_path_from_where_the_test_runs() {
        let source = r#"
#[cfg(test)]
mod tests {
    use std::fs;
    use std::fs::File;
    use tokio::fs as disk;
    #[test]
    fn t() {
        let _ = fs::read_to_string("tests/fixtures/a.json");
        let _ = File::open(std::path::Path::new("data").join("b.bin"));
        let _ = disk::read("notes/c.txt");
        let _ = std::fs::read_dir("scenarios");
        // Not the project's, not a read, and not a path at all.
        let _ = fs::read("/etc/hostname");
        let _ = fs::write("out.txt", "x");
        let _ = fs::create_dir_all("made");
        let _ = other::read("d.txt");
        let label = "tests/fixtures/a.json";
        let _ = label;
    }
}
"#;
        assert_eq!(
            found(source),
            [
                (9, "tests/fixtures/a.json".to_owned()),
                (10, "data/b.bin".to_owned()),
                (11, "notes/c.txt".to_owned()),
                (12, "scenarios".to_owned()),
            ]
        );
    }

    #[test]
    fn only_test_code_is_read() {
        let shipped = r#"
fn ships() {
    let _ = std::fs::read("config.toml");
    let _ = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets");
}
#[test]
fn a_test_at_the_top() {
    let _ = std::fs::read("seen.toml");
}
"#;
        assert_eq!(found(shipped), [(8, "seen.toml".to_owned())]);

        // A file its parent declares under `#[cfg(test)]` is test code with no mark of its own.
        let files = [
            (
                PathBuf::from("src/main.rs"),
                "#[cfg(test)]\nmod checks;\nmod ships;\n".to_owned(),
            ),
            (
                PathBuf::from("src/checks.rs"),
                "fn helper() { let _ = std::fs::read(\"fixtures/x\"); }\n".to_owned(),
            ),
            (
                PathBuf::from("src/ships.rs"),
                "fn helper() { let _ = std::fs::read(\"fixtures/y\"); }\n".to_owned(),
            ),
            (PathBuf::from("src/broken.rs"), "fn (".to_owned()),
        ];
        let found = scan(&files);
        assert_eq!(found[1].len(), 1);
        assert_eq!(found[1][0].written, "fixtures/x");
        assert!(found[0].is_empty() && found[2].is_empty() && found[3].is_empty());
    }

    #[test]
    fn a_read_is_unlisted_only_when_it_is_there_and_nothing_covers_it() {
        let root = tempfile::tempdir().expect("a directory");
        let root = root.path().canonicalize().expect("a real path");
        let package = root.join("examples/app");
        for file in [
            "examples/app/src/main.rs",
            "examples/app/fixtures/a.json",
            "examples/app/fixtures/b.json",
            "examples/app/scenarios/one.yaml",
            "examples/app/notes.txt",
            "Mock/tools.yaml",
            "target/debug/made.txt",
        ] {
            std::fs::create_dir_all(root.join(file).parent().expect("a parent")).expect("create");
            std::fs::write(root.join(file), "").expect("write");
        }
        let read = |line: usize, written: &str| {
            (
                PathBuf::from("src/main.rs"),
                Read {
                    line,
                    written: written.to_owned(),
                },
            )
        };
        let reads = [
            read(1, "../../Mock"),
            read(2, "fixtures/a.json"),
            read(3, "fixtures/b.json"),
            read(4, "scenarios/one.yaml"),
            read(5, "notes.txt"),
            read(6, "not/there.txt"),
            read(7, "../../target/debug/made.txt"),
            read(8, "../../../outside"),
        ];
        let covered = Covered {
            // The build read one fixture, and the entry lists a directory.
            files: vec![package.join("fixtures/a.json")],
            directories: vec![package.join("scenarios")],
        };
        let found = unlisted(
            "app",
            &reads,
            &package,
            &covered,
            &root,
            &root.join("target"),
        );
        let places: Vec<(&str, &str)> = found
            .iter()
            .map(|read| (read.at.as_str(), read.written.as_str()))
            .collect();
        assert_eq!(
            places,
            [
                ("examples/app/src/main.rs:1", "../../Mock"),
                ("examples/app/src/main.rs:3", "fixtures/b.json"),
                ("examples/app/src/main.rs:5", "notes.txt"),
            ]
        );
        assert!(found.iter().all(|read| read.test == "app"));
        assert!(found[0].path.ends_with("Mock"), "{}", found[0].path);
    }
}
