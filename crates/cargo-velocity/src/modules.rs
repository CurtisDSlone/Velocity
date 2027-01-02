//! Holds a package's modules to the dependencies `Velocity.toml` declares for them.
//!
//! ```toml
//! [[modules]]
//! name = "*"                 # what every module may name
//! crates = ["serde"]
//!
//! [[modules]]
//! name = "inference"
//! uses = ["types"]           # modules of this crate
//! crates = ["reqwest"]       # crates from Cargo.toml
//! ```
//!
//! With no `[[modules]]` nothing is checked. With any, every module of the package must have an
//! entry, and a module that names another module or a crate it does not list fails the check.
//! `std`, `core`, `alloc` and `velocity` need no listing.
//!
//! A module is a file or directory directly under `src/`; everything inside a directory is the
//! one module. The crate root (`main.rs` or `lib.rs`) is the module `crate`. Test code is not
//! held to the lists: what is checked is the shape of the code that ships.
//!
//! This is a reader of text, not a proof. It sees paths as they are written: `use` items,
//! paths in code and attributes, and `name::` inside a macro's arguments. It does not see a
//! name brought in by a glob import from another module, or one a macro of another crate
//! writes out.
// file-kw: architecture layering imports dependency rules boundaries lint

use crate::effects::test_only;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use syn::visit::Visit;

/// The name every module's allowances are added to.
const EVERY: &str = "*";
/// The crate root's module name.
pub const ROOT: &str = "crate";
/// Crates no module has to list.
const ALWAYS: [&str; 4] = ["std", "core", "alloc", "velocity"];

/// One `[[modules]]` entry.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Declared {
    pub name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub uses: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub crates: Vec<String>,
}

/// What a module names.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Named {
    Module(String),
    Crate(String),
}

/// One source file of a package: where it is under `src/`, and its text.
pub struct Source {
    pub relative: std::path::PathBuf,
    pub text: String,
}

impl Source {
    /// The module the file belongs to, and how many modules deep the file itself is.
    fn place(&self) -> (String, usize) {
        let mut parts: Vec<String> = self
            .relative
            .with_extension("")
            .components()
            .filter_map(|part| part.as_os_str().to_str().map(str::to_owned))
            .collect();
        if parts.last().is_some_and(|last| last == "mod") {
            parts.pop();
        }
        match parts.as_slice() {
            [only] if only == "main" || only == "lib" => (ROOT.to_owned(), 0),
            [] => (ROOT.to_owned(), 0),
            [first, ..] => (first.clone(), parts.len()),
        }
    }
}

/// What the check found.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct Findings {
    /// A module names something its entry does not list, as `file:line message`.
    pub violations: Vec<String>,
    /// Modules of the package with no entry.
    pub undeclared: Vec<String>,
    /// Entries, and names inside them, that match nothing in the package.
    pub unknown: Vec<String>,
    /// Allowances nothing uses, as `module: name`. Not a failure: a list may run ahead of
    /// the code.
    pub unused: Vec<String>,
}

impl Findings {
    pub fn ok(&self) -> bool {
        self.violations.is_empty() && self.undeclared.is_empty() && self.unknown.is_empty()
    }
}

/// The crates a package's manifest lets its shipped code name, as Rust writes them.
pub fn dependencies(manifest: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let Ok(table) = manifest.parse::<toml::Table>() else {
        return names;
    };
    let mut take = |table: Option<&toml::Value>| {
        for name in table.and_then(|t| t.as_table()).into_iter().flatten() {
            names.insert(name.0.replace('-', "_"));
        }
    };
    take(table.get("dependencies"));
    for target in table
        .get("target")
        .and_then(|targets| targets.as_table())
        .into_iter()
        .flat_map(|targets| targets.values())
    {
        take(target.get("dependencies"));
    }
    names
}

/// Everything each module names outside itself, with the file and line of each naming.
pub fn graph(
    sources: &[Source],
    crates: &BTreeSet<String>,
) -> BTreeMap<String, Vec<(String, usize, Named)>> {
    let parsed: Vec<&Option<syn::File>> = sources
        .iter()
        .map(|source| crate::parsed::file(&source.text))
        .collect();
    // A file its parent declares with `#[cfg(test)] mod name;` is test code, which is not held
    // to the lists and is no module of the code that ships.
    let placed: Vec<(&Path, Option<&syn::File>)> = sources
        .iter()
        .zip(&parsed)
        .map(|(source, file)| (source.relative.as_path(), file.as_ref()))
        .collect();
    let tests = crate::effects::test_files(&placed);
    let shipped = || {
        sources
            .iter()
            .zip(&parsed)
            .zip(&tests)
            .filter(|(_, test)| !**test)
            .map(|(source, _)| source)
    };
    let modules: BTreeSet<String> = shipped().map(|(source, _)| source.place().0).collect();
    let mut graph: BTreeMap<String, Vec<(String, usize, Named)>> = BTreeMap::new();
    for (source, file) in shipped() {
        let (module, depth) = source.place();
        let found = graph.entry(module.clone()).or_default();
        let Some(file) = file else {
            continue;
        };
        let mut scan = Scan {
            depth,
            root: depth == 0,
            modules: &modules,
            crates,
            found: Vec::new(),
        };
        scan.visit_file(file);
        scan.found.sort();
        scan.found.dedup();
        let place = source.relative.display().to_string();
        for (line, named) in scan.found {
            if named != Named::Module(module.clone()) {
                found.push((place.clone(), line, named));
            }
        }
    }
    graph
}

/// The graph as `[[modules]]` entries, for a package that has none yet.
pub fn declarations(graph: &BTreeMap<String, Vec<(String, usize, Named)>>) -> Vec<Declared> {
    graph
        .iter()
        .map(|(module, found)| {
            let mut declared = Declared {
                name: module.clone(),
                ..Declared::default()
            };
            for (_, _, named) in found {
                let (list, name) = match named {
                    Named::Module(name) => (&mut declared.uses, name),
                    Named::Crate(name) => (&mut declared.crates, name),
                };
                if !list.contains(name) && !ALWAYS.contains(&name.as_str()) {
                    list.push(name.clone());
                }
            }
            declared.uses.sort();
            declared.crates.sort();
            declared
        })
        .collect()
}

/// Holds the graph to the entries. `package` is put in front of each file in a message.
pub fn check(
    package: &str,
    declared: &[Declared],
    graph: &BTreeMap<String, Vec<(String, usize, Named)>>,
    crates: &BTreeSet<String>,
) -> Findings {
    let mut findings = Findings::default();
    let every = declared.iter().find(|entry| entry.name == EVERY);
    for entry in declared {
        if entry.name != EVERY && !graph.contains_key(&entry.name) {
            let name = &entry.name;
            findings.unknown.push(format!(
                "[[modules]] {name}: the package has no module {name}"
            ));
        }
        for used in &entry.uses {
            if !graph.contains_key(used) {
                let name = &entry.name;
                findings.unknown.push(format!(
                    "[[modules]] {name} uses {used}, which is not a module"
                ));
            }
        }
        for named in &entry.crates {
            if !crates.contains(named) && !ALWAYS.contains(&named.as_str()) {
                findings.unknown.push(format!(
                    "[[modules]] {} lists the crate {named}, which Cargo.toml does not depend on",
                    entry.name
                ));
            }
        }
    }
    let mut used_by_any: BTreeSet<&Named> = BTreeSet::new();
    for (module, found) in graph {
        let Some(entry) = declared.iter().find(|entry| entry.name == *module) else {
            findings.undeclared.push(module.clone());
            continue;
        };
        let allowed = |named: &Named| {
            let listed = |entry: &Declared| match named {
                Named::Module(name) => entry.uses.contains(name),
                Named::Crate(name) => entry.crates.contains(name),
            };
            let always = matches!(named, Named::Crate(name) if ALWAYS.contains(&name.as_str()));
            always || listed(entry) || every.is_some_and(listed)
        };
        let mut used: BTreeSet<&Named> = BTreeSet::new();
        for (file, line, named) in found {
            used.insert(named);
            used_by_any.insert(named);
            if allowed(named) {
                continue;
            }
            let (what, list) = match named {
                Named::Module(name) => (format!("the module {name}"), "uses"),
                Named::Crate(name) => (format!("the crate {name}"), "crates"),
            };
            findings.violations.push(format!(
                "{package}/src/{file}:{line} {module} names {what}, which its `{list}` does not list"
            ));
        }
        let unused_modules = entry.uses.iter().cloned().map(Named::Module);
        let unused_crates = entry.crates.iter().cloned().map(Named::Crate);
        for named in unused_modules.chain(unused_crates) {
            if !used.contains(&named) {
                let (Named::Module(name) | Named::Crate(name)) = named;
                findings.unused.push(format!("{module}: {name}"));
            }
        }
    }
    if let Some(every) = every {
        let modules = every.uses.iter().cloned().map(Named::Module);
        let crates = every.crates.iter().cloned().map(Named::Crate);
        for named in modules.chain(crates) {
            if !used_by_any.contains(&named) {
                let (Named::Module(name) | Named::Crate(name)) = named;
                findings.unused.push(format!("{EVERY}: {name}"));
            }
        }
    }
    findings
}

/// Reads a package's shipped source files under `src/`. `src/bin` holds other crates and is
/// left out.
pub fn sources(directory: &Path) -> Result<Vec<Source>, String> {
    fn walk(at: &Path, src: &Path, found: &mut Vec<Source>) -> Result<(), String> {
        let entries = std::fs::read_dir(at).map_err(|e| format!("{}: {e}", at.display()))?;
        for entry in entries {
            let path = entry.map_err(|error| error.to_string())?.path();
            if path.is_dir() {
                if path != src.join("bin") {
                    walk(&path, src, found)?;
                }
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                let text = std::fs::read_to_string(&path)
                    .map_err(|e| format!("{}: {e}", path.display()))?;
                let relative = path.strip_prefix(src).unwrap_or(&path).to_path_buf();
                found.push(Source { relative, text });
            }
        }
        Ok(())
    }
    let src = directory.join("src");
    let mut found = Vec::new();
    walk(&src, &src, &mut found)?;
    found.sort_by(|a, b| a.relative.cmp(&b.relative));
    Ok(found)
}

struct Scan<'a> {
    /// How many modules deep the file is: 0 for the crate root.
    depth: usize,
    root: bool,
    modules: &'a BTreeSet<String>,
    crates: &'a BTreeSet<String>,
    found: Vec<(usize, Named)>,
}

impl Scan<'_> {
    /// What a path written as these segments names, if it reaches outside the file's own
    /// module. A single word is not a path to anything, except in a `use`.
    fn named(&self, segments: &[String], in_use: bool) -> Option<Named> {
        let supers = segments.iter().take_while(|s| *s == "super").count();
        let rest = &segments[supers..];
        let first = rest.first()?;
        let module = |name: &String| match self.modules.contains(name) {
            true => Named::Module(name.clone()),
            // Something the crate root itself declares.
            false => Named::Module(ROOT.to_owned()),
        };
        if supers > 0 {
            // Fewer `super`s than the file is deep stays inside its own module.
            return (supers == self.depth).then(|| module(first));
        }
        if first == "crate" {
            return rest.get(1).map(module);
        }
        if first == "self" || (rest.len() < 2 && !in_use) {
            return None;
        }
        if self.crates.contains(first) || ALWAYS.contains(&first.as_str()) {
            return Some(Named::Crate(first.clone()));
        }
        // The root declares the modules, so there they are named without `crate::`.
        (self.root && self.modules.contains(first)).then(|| Named::Module(first.clone()))
    }

    fn note(&mut self, line: usize, segments: &[String], in_use: bool) {
        if let Some(named) = self.named(segments, in_use) {
            self.found.push((line, named));
        }
    }

    fn tree(&mut self, tree: &syn::UseTree, mut prefix: Vec<String>, line: usize) {
        match tree {
            syn::UseTree::Path(path) => {
                prefix.push(path.ident.to_string());
                self.tree(&path.tree, prefix, line);
            }
            syn::UseTree::Name(name) => {
                prefix.push(name.ident.to_string());
                self.note(line, &prefix, true);
            }
            syn::UseTree::Rename(rename) => {
                prefix.push(rename.ident.to_string());
                self.note(line, &prefix, true);
            }
            syn::UseTree::Glob(_) => self.note(line, &prefix, true),
            syn::UseTree::Group(group) => {
                for tree in &group.items {
                    self.tree(tree, prefix.clone(), line);
                }
            }
        }
    }

    /// Paths inside a macro's arguments, which are not parsed: every `a::b::c` run of words
    /// that does not follow a `.` or another `::`.
    fn tokens(&mut self, tokens: proc_macro2::TokenStream) {
        use proc_macro2::TokenTree;
        let tokens: Vec<TokenTree> = tokens.into_iter().collect();
        let colon =
            |at: usize| matches!(tokens.get(at), Some(TokenTree::Punct(p)) if p.as_char() == ':');
        let mut at = 0;
        while at < tokens.len() {
            match &tokens[at] {
                TokenTree::Group(group) => self.tokens(group.stream()),
                TokenTree::Ident(word) => {
                    let follows = at > 0
                        && matches!(&tokens[at - 1], TokenTree::Punct(p) if matches!(p.as_char(), '.' | ':'));
                    let mut run = vec![word.to_string()];
                    while colon(at + 1) && colon(at + 2) {
                        let Some(TokenTree::Ident(next)) = tokens.get(at + 3) else {
                            break;
                        };
                        run.push(next.to_string());
                        at += 3;
                    }
                    if !follows && run.len() > 1 {
                        self.note(word.span().start().line, &run, false);
                    }
                }
                _ => (),
            }
            at += 1;
        }
    }
}

impl<'ast> Visit<'ast> for Scan<'_> {
    fn visit_item(&mut self, item: &'ast syn::Item) {
        let attributes: &[syn::Attribute] = match item {
            syn::Item::Mod(item) => &item.attrs,
            syn::Item::Fn(item) => &item.attrs,
            syn::Item::Impl(item) => &item.attrs,
            syn::Item::Use(item) => &item.attrs,
            syn::Item::Struct(item) => &item.attrs,
            syn::Item::Enum(item) => &item.attrs,
            syn::Item::Const(item) => &item.attrs,
            syn::Item::Static(item) => &item.attrs,
            syn::Item::Trait(item) => &item.attrs,
            syn::Item::Type(item) => &item.attrs,
            syn::Item::Macro(item) => &item.attrs,
            _ => &[],
        };
        if !test_only(attributes) {
            syn::visit::visit_item(self, item);
        }
    }

    fn visit_impl_item_fn(&mut self, item: &'ast syn::ImplItemFn) {
        if !test_only(&item.attrs) {
            syn::visit::visit_impl_item_fn(self, item);
        }
    }

    fn visit_item_use(&mut self, item: &'ast syn::ItemUse) {
        use syn::spanned::Spanned;
        self.tree(&item.tree, Vec::new(), item.span().start().line);
    }

    fn visit_item_extern_crate(&mut self, item: &'ast syn::ItemExternCrate) {
        self.note(
            item.ident.span().start().line,
            &[item.ident.to_string()],
            true,
        );
    }

    fn visit_path(&mut self, path: &'ast syn::Path) {
        let segments: Vec<String> = path
            .segments
            .iter()
            .map(|segment| segment.ident.to_string())
            .collect();
        if let Some(first) = path.segments.first() {
            self.note(first.ident.span().start().line, &segments, false);
        }
        syn::visit::visit_path(self, path);
    }

    fn visit_attribute(&mut self, attribute: &'ast syn::Attribute) {
        self.visit_path(attribute.path());
        if let syn::Meta::List(list) = &attribute.meta {
            self.tokens(list.tokens.clone());
        }
    }

    fn visit_macro(&mut self, invoked: &'ast syn::Macro) {
        self.visit_path(&invoked.path);
        self.tokens(invoked.tokens.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(relative: &str, text: &str) -> Source {
        Source {
            relative: relative.into(),
            text: text.into(),
        }
    }

    fn crates() -> BTreeSet<String> {
        dependencies(
            "[dependencies]\nserde = \"1\"\nreqwest = \"0.13\"\nfutures-util = \"0.3\"\n\n\
             [target.'cfg(unix)'.dependencies]\nrustix = \"1\"\n\n[dev-dependencies]\ntempfile = \"3\"\n",
        )
    }

    fn package() -> Vec<Source> {
        vec![
            source(
                "main.rs",
                "mod app;\nmod net;\nmod types;\nmod deep;\nconst CLIENT: &str = \"x\";\n\
                 fn main() { app::run(); let _ = types::Entry::default(); }\n",
            ),
            source(
                "app.rs",
                "use crate::types::{Entry, Reply};\nuse crate::net;\nuse serde::Serialize;\n\
                 pub fn run() {\n    let _ = crate::CLIENT;\n    let local = 1;\n    let _ = local;\n\
                     println!(\"{}\", futures_util::future::ready(1), value.rustix::x);\n}\n\
                 #[cfg(test)]\nmod tests { use crate::deep::inner; use tempfile::tempdir; }\n",
            ),
            source(
                "net.rs",
                "#[derive(serde::Deserialize)]\npub struct Wire;\n\
                 pub fn get() { let _ = reqwest::Client::new(); let _ = std::fs::read(\"x\"); }\n\
                 #[velocity::binding]\nimpl Wire {}\n",
            ),
            source("types.rs", "pub struct Entry;\npub struct Reply;\n"),
            source("deep/mod.rs", "pub mod inner;\nuse self::inner::Thing;\n"),
            source(
                "deep/inner.rs",
                "use super::Sibling;\nuse super::super::types::Entry;\nuse crate::deep::other;\n",
            ),
        ]
    }

    fn names(graph: &BTreeMap<String, Vec<(String, usize, Named)>>, module: &str) -> Vec<String> {
        let mut names: Vec<String> = graph[module]
            .iter()
            .map(|(_, _, named)| match named {
                Named::Module(name) => format!("mod {name}"),
                Named::Crate(name) => format!("crate {name}"),
            })
            .collect();
        names.sort();
        names.dedup();
        names
    }

    #[test]
    fn a_file_declared_as_a_test_module_is_not_a_module_and_is_not_held_to_the_lists() {
        let mut sources = package();
        sources[0]
            .text
            .insert_str(0, "#[cfg(test)]\nmod support;\n");
        sources[1].text.push_str("#[cfg(test)]\nmod testing;\n");
        sources.push(source(
            "support.rs",
            "use tempfile::tempdir;\nuse crate::net;\n",
        ));
        sources.push(source("support/more.rs", "use crate::types::Entry;\n"));
        sources.push(source("app/testing.rs", "use crate::deep::inner;\n"));
        let with = graph(&sources, &crates());
        assert_eq!(with, graph(&package_with_declarations(), &crates()));
        assert!(!with.contains_key("support"));
    }

    /// The package with the two `mod` lines the test above adds and none of their files.
    fn package_with_declarations() -> Vec<Source> {
        let mut sources = package();
        sources[0]
            .text
            .insert_str(0, "#[cfg(test)]\nmod support;\n");
        sources[1].text.push_str("#[cfg(test)]\nmod testing;\n");
        sources
    }

    #[test]
    fn a_module_names_what_its_paths_reach_outside_it() {
        let graph = graph(&package(), &crates());
        // The root names its modules bare. Declaring one with `mod` is not naming it.
        assert_eq!(names(&graph, "crate"), ["mod app", "mod types"]);
        // Test code is left out, a field is not a path, and a macro's arguments are read.
        assert_eq!(
            names(&graph, "app"),
            [
                "crate futures_util",
                "crate serde",
                "mod crate",
                "mod net",
                "mod types"
            ]
        );
        assert_eq!(
            names(&graph, "net"),
            [
                "crate reqwest",
                "crate serde",
                "crate std",
                "crate velocity"
            ]
        );
        assert!(graph["types"].is_empty());
        // Inside a directory, `self` and one `super` stay in the module; two leave it.
        assert_eq!(names(&graph, "deep"), ["mod types"]);
        let place = &graph["app"][0];
        assert_eq!((place.0.as_str(), place.1), ("app.rs", 1));
    }

    #[test]
    fn the_entries_generated_from_a_package_pass_and_a_new_dependency_fails() {
        let (sources, crates) = (package(), crates());
        let found = graph(&sources, &crates);
        let mut declared = declarations(&found);
        let app = declared.iter().find(|entry| entry.name == "app").unwrap();
        assert_eq!(app.uses, ["crate", "net", "types"]);
        assert_eq!(app.crates, ["futures_util", "serde"]);
        assert_eq!(
            check("pkg", &declared, &found, &crates),
            Findings::default()
        );

        // What `*` lists, every module may name.
        for entry in &mut declared {
            entry.crates.retain(|name| name != "serde");
        }
        let every = Declared {
            name: "*".into(),
            uses: vec![],
            crates: vec!["serde".into()],
        };
        declared.push(every);
        assert!(check("pkg", &declared, &found, &crates).ok());

        declared.retain(|entry| entry.name != "deep");
        let net = declared.iter_mut().find(|e| e.name == "net").unwrap();
        net.crates = vec!["rustix".into(), "tempfile".into()];
        net.uses = vec!["nowhere".into()];
        declared.push(Declared {
            name: "gone".into(),
            ..Declared::default()
        });
        let app = declared.iter_mut().find(|e| e.name == "app").unwrap();
        app.uses.retain(|name| name != "net");
        let findings = check("pkg", &declared, &found, &crates);
        assert!(!findings.ok());
        assert_eq!(
            findings.violations,
            [
                "pkg/src/app.rs:2 app names the module net, which its `uses` does not list",
                "pkg/src/net.rs:3 net names the crate reqwest, which its `crates` does not list",
            ]
        );
        assert_eq!(findings.undeclared, ["deep"]);
        assert_eq!(
            findings.unknown,
            [
                "[[modules]] net uses nowhere, which is not a module",
                "[[modules]] net lists the crate tempfile, which Cargo.toml does not depend on",
                "[[modules]] gone: the package has no module gone",
            ]
        );
        assert_eq!(
            findings.unused,
            ["net: nowhere", "net: rustix", "net: tempfile"]
        );
    }
}
