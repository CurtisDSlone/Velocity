//! Which of the crates an application depends on are named outside its bindings.
//!
//! The scan for effects knows the standard library and tokio. Any other crate may reach the
//! outside world, and its source does not say so to a reader of this application's. So nothing
//! is guessed: each direct dependency is one of three things.
//!
//! - **Used only in bindings.** Read from the source, by the same rules for what is a binding
//!   and what is test code as the scan for effects.
//! - **Declared free of effects**, under `[[effect_free]]` in `Velocity.toml`, with a reason.
//!   An agent may propose an entry. What counts is the list a person accepted, as for
//!   `[[outside]]`.
//! - **Unclassified.** Reported, with every place outside a binding that names it. It fails the
//!   run once a person has accepted a list, an empty one too: from then on there is an answer
//!   to compare with, and a crate that is not in it is one nobody has been asked about.
//!
//! A crate is named by a path that starts with it, by a name a `use` takes from it, in code, in
//! a type, in an attribute such as `derive`, or in a macro's arguments. Each name is looked up
//! where it is written, so a type of the application's own that shares a name with an import
//! elsewhere in the file is left alone.
//!
//! This says where a crate is used and nothing about what it does inside itself.
// file-kw: dependency dependencies third party silent pure effect free classify

use crate::effects::{self, test_only};
use crate::outside::{self, Place};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use syn::visit::Visit;

/// The `[[effect_free]]` entries a person accepted at a terminal.
pub const ACCEPTED: outside::List = outside::List {
    reference: "effect_free/accepted",
    kind: "effect_free",
    subject: "crate",
};

/// One `[[effect_free]]` entry.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    /// The crate's own name, as its registry has it: what it is renamed to here is not a fact
    /// about it.
    #[serde(rename = "crate")]
    pub name: String,
    pub reason: String,
}

/// A direct dependency of a package.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Dependency {
    /// What code calls it.
    pub name: String,
    /// The crate it is.
    pub package: String,
    /// Where it is, when it is a package on this machine and not one from a registry or git.
    pub directory: Option<PathBuf>,
}

/// One place that names a crate.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Use {
    pub line: usize,
    /// The whole path, with names taken by a `use` written out.
    pub path: String,
    pub package: String,
    pub in_binding: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Unclassified {
    #[serde(rename = "crate")]
    pub name: String,
    /// Every place outside tests and bindings that names it, as `file:line path`.
    pub uses: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Declared {
    #[serde(rename = "crate")]
    pub name: String,
    pub reason: String,
    /// Whether a person accepted the entry as it is written.
    pub accepted: bool,
    /// How many places outside tests and bindings name it.
    pub uses: usize,
}

/// How the application's direct dependencies stand.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Findings {
    pub unclassified: Vec<Unclassified>,
    pub effect_free: Vec<Declared>,
    /// Named in bindings and nowhere else.
    pub only_in_bindings: Vec<String>,
    /// Named nowhere in the code that ships.
    pub not_named: Vec<String>,
    /// How `[[effect_free]]` differs from what a person accepted, one line for each entry.
    pub effect_free_change: Vec<String>,
    /// Whether a person has accepted this store's `[[effect_free]]` entries.
    pub effect_free_accepted: bool,
}

/// What the file declares free of effects, in name order.
pub fn declared(entries: &[Entry]) -> Result<Vec<Place>, String> {
    let mut places = Vec::new();
    for entry in entries {
        if entry.reason.trim().is_empty() {
            return Err(format!(
                "[[effect_free]] {} needs a reason a person can read",
                entry.name
            ));
        }
        places.push(Place {
            path: entry.name.clone(),
            reason: entry.reason.trim().to_owned(),
        });
    }
    places.sort();
    places.dedup();
    Ok(places)
}

fn same(one: &str, other: &str) -> bool {
    one.replace('-', "_") == other.replace('-', "_")
}

/// Sorts every direct dependency into what it is. `found` is each use as `(place, use)`, and
/// `held` is what a person accepted, or nothing when nobody has.
pub fn classified(
    dependencies: &BTreeSet<String>,
    found: &[(String, Use)],
    declared: &[Place],
    held: Option<&[Place]>,
) -> Findings {
    let mut findings = Findings {
        effect_free_accepted: held.is_some(),
        effect_free_change: held
            .map(|held| outside::change(held, declared))
            .unwrap_or_default(),
        ..Findings::default()
    };
    let outside_of = |package: &str| -> Vec<String> {
        found
            .iter()
            .filter(|(_, used)| !used.in_binding && same(&used.package, package))
            .map(|(place, used)| format!("{place}:{} {}", used.line, used.path))
            .collect()
    };
    for place in declared {
        findings.effect_free.push(Declared {
            name: place.path.clone(),
            reason: place.reason.clone(),
            accepted: held.is_some_and(|held| held.contains(place)),
            uses: outside_of(&place.path).len(),
        });
    }
    for package in dependencies {
        if declared.iter().any(|place| same(&place.path, package)) {
            continue;
        }
        let uses = outside_of(package);
        if !uses.is_empty() {
            findings.unclassified.push(Unclassified {
                name: package.clone(),
                uses,
            });
        } else if found.iter().any(|(_, used)| same(&used.package, package)) {
            findings.only_in_bindings.push(package.clone());
        } else {
            findings.not_named.push(package.clone());
        }
    }
    findings
}

impl Findings {
    /// Whether a crate nobody has classified fails the run: it does once a person has accepted
    /// this store's `[[effect_free]]` entries, and is only reported before that.
    pub fn fails(&self) -> bool {
        self.effect_free_accepted && !self.unclassified.is_empty()
    }

    /// Whether there is something here for a person to look at.
    pub fn review(&self) -> bool {
        !self.unclassified.is_empty()
            || !self.effect_free_change.is_empty()
            || self.effect_free.iter().any(|entry| !entry.accepted)
    }

    /// The findings as lines for a person.
    pub fn lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        for found in &self.unclassified {
            lines.push(format!(
                "unclassified crate: {} is used outside a binding at {}",
                found.name,
                some(&found.uses)
            ));
        }
        for entry in &self.effect_free {
            lines.push(format!(
                "declared free of effects{}: {} ({} uses outside bindings): {}",
                if entry.accepted {
                    ""
                } else {
                    ", not accepted by a person"
                },
                entry.name,
                entry.uses,
                entry.reason
            ));
        }
        if !self.effect_free_change.is_empty() {
            lines.push("[[effect_free]] changed, not accepted by a person:".into());
        }
        for line in &self.effect_free_change {
            lines.push(format!("  {line}"));
        }
        lines
    }

    /// What to do about them: what goes first, which is a changed list and then a crate that
    /// fails the run, and the rest.
    pub fn steps(
        &self,
        dependencies: &BTreeSet<String>,
        store_dir: &str,
        config_path: &str,
    ) -> (Vec<String>, Vec<String>) {
        let bootstrap = format!("`cargo velocity bootstrap {store_dir} {config_path}`");
        let (mut first, mut steps) = (Vec::new(), Vec::new());
        if !self.effect_free_change.is_empty() {
            first.push(format!(
                "[[effect_free]] in Velocity.toml is not what a person accepted ({}). Which crates may be used outside a binding is a person's decision: if you changed it without being asked, put it back. Otherwise name each crate to the person and say why it has no effects. Nothing an agent runs clears this; a person accepts the change at a terminal with {bootstrap}",
                self.effect_free_change.join("; ")
            ));
        }
        if !self.unclassified.is_empty() {
            let named: Vec<String> = self
                .unclassified
                .iter()
                .map(|found| format!("{} at {}", found.name, some(&found.uses)))
                .collect();
            let (list, verdict) = if self.fails() {
                (
                    &mut first,
                    "This fails the check, because a person has accepted this project's list of crates with no effects and the crate is not in it".to_owned(),
                )
            } else {
                (
                    &mut steps,
                    format!(
                        "This does not fail the check until a person accepts the list, an empty one too, with {bootstrap}"
                    ),
                )
            };
            list.push(format!(
                "a crate is used outside a binding and nobody has said whether it reaches the outside world: {}. If it does (a network client, a database, random numbers), put the use behind a port, in a binding, and call it from a transition. If it only computes, propose an entry in Velocity.toml, [[effect_free]] with `crate` and `reason`, and name it to the person, who accepts it at a terminal with {bootstrap}. {verdict}",
                named.join("; ")
            ));
        }
        if !self.effect_free_accepted && !self.effect_free.is_empty() {
            let names: Vec<&str> = self.effect_free.iter().map(|e| e.name.as_str()).collect();
            steps.push(format!(
                "[[effect_free]] in Velocity.toml declares {} and no person has accepted that yet, so this check follows the file. Name each to the person, with the reason, who accepts them at a terminal with {bootstrap}. After that every change to them is reported",
                names.join(", ")
            ));
        }
        for entry in &self.effect_free {
            if !dependencies
                .iter()
                .any(|package| same(package, &entry.name))
            {
                steps.push(format!(
                    "[[effect_free]] {} in Velocity.toml is no direct dependency: use the crate's own name, not what it is renamed to, or remove the entry and name the removal to the person",
                    entry.name
                ));
            }
        }
        (first, steps)
    }
}

/// The first few of some places, and how many more there are.
fn some(uses: &[String]) -> String {
    const SHOWN: usize = 3;
    let shown = uses[..uses.len().min(SHOWN)].join(", ");
    match uses.len().saturating_sub(SHOWN) {
        0 => shown,
        more => format!("{shown} and {more} more"),
    }
}

/// Every place the code of a package that ships names one of `crates`, file by file. `crates`
/// gives the crate behind each name, and `files` and `places` are as the scan for effects takes
/// them.
pub fn scan(
    files: &[(String, String)],
    places: &[PathBuf],
    crates: &BTreeMap<String, String>,
) -> Vec<Vec<Use>> {
    let read = effects::read(files, places);
    read.parsed
        .iter()
        .enumerate()
        .map(|(index, parsed)| {
            let Some((file, names)) = parsed else {
                return Vec::new();
            };
            let helpers = read.helpers_in(index);
            let mut scan = Scan {
                crates,
                names,
                holds_binding: !helpers.is_empty() || effects::holds_binding(file, names),
                helpers,
                scopes: Vec::new(),
                imports: Vec::new(),
                in_binding: false,
                uses: BTreeSet::new(),
            };
            scan.visit_file(file);
            scan.uses.into_iter().collect()
        })
        .collect()
}

/// A name a `use` brings in.
struct Import {
    path: Vec<String>,
    line: usize,
    /// Written `use ::name`, which starts at the crates whatever is called `name` here.
    from_root: bool,
    in_binding: bool,
    /// Whether anything in the file uses the name.
    used: bool,
}

enum Meaning {
    Import(usize),
    /// An item of the application's own.
    Own,
}

#[derive(Default)]
struct Scope {
    names: HashMap<String, Meaning>,
    /// A module, which sees nothing of what is around it.
    module: bool,
}

struct Scan<'a> {
    crates: &'a BTreeMap<String, String>,
    names: &'a effects::Names,
    /// Free functions in this file that a binding calls.
    helpers: BTreeSet<String>,
    /// Whether the file holds any of a binding's code.
    holds_binding: bool,
    scopes: Vec<Scope>,
    imports: Vec<Import>,
    in_binding: bool,
    uses: BTreeSet<Use>,
}

impl Scan<'_> {
    fn record(&mut self, line: usize, path: &[String], in_binding: bool) {
        if let Some(package) = self.crates.get(&path[0]) {
            self.uses.insert(Use {
                line,
                path: path.join("::"),
                package: package.clone(),
                in_binding,
            });
        }
    }

    /// What a name means where the scan now is.
    fn meaning(&self, name: &str) -> Option<&Meaning> {
        for scope in self.scopes.iter().rev() {
            if let Some(meaning) = scope.names.get(name) {
                return Some(meaning);
            }
            if scope.module {
                break;
            }
        }
        None
    }

    /// The path with every name a `use` brought in written out, when it leads to a crate. A
    /// crate's name alone leads to nothing unless a `use` gave it.
    fn resolved(&mut self, written: &[String], mut from_root: bool) -> Option<Vec<String>> {
        let mut path = written.to_vec();
        let mut followed = Vec::new();
        if path.len() > 1 && path[0] == "self" {
            path.remove(0);
        }
        while !from_root {
            match self.meaning(&path[0]) {
                Some(Meaning::Own) => return None,
                // `use log::log` gives a name that is also the crate's: followed once.
                Some(Meaning::Import(index)) if !followed.contains(index) => {
                    let index = *index;
                    followed.push(index);
                    self.imports[index].used = true;
                    from_root = self.imports[index].from_root;
                    path.splice(..1, self.imports[index].path.iter().cloned());
                }
                _ => break,
            }
        }
        (self.crates.contains_key(&path[0]) && (path.len() > 1 || !followed.is_empty()))
            .then_some(path)
    }

    fn note(&mut self, line: usize, written: &[String], from_root: bool) {
        if let Some(path) = self.resolved(written, from_root) {
            self.record(line, &path, self.in_binding);
        }
    }

    /// Takes in the names a list of items gives the code beside them.
    fn enter<'i>(&mut self, items: impl Iterator<Item = &'i syn::Item>, module: bool) {
        let mut scope = Scope {
            module,
            ..Scope::default()
        };
        // Uses a `use` line makes by itself, recorded once the names around it are known.
        let mut at_once = Vec::new();
        for item in items.filter(|item| !test_only(attributes(item))) {
            let own = match item {
                syn::Item::Use(item) => {
                    let from_root = item.leading_colon.is_some();
                    let public = !matches!(item.vis, syn::Visibility::Inherited);
                    let mut leaves = Vec::new();
                    self::leaves(&item.tree, Vec::new(), &mut leaves);
                    for leaf in leaves {
                        // What a glob brings in cannot be read here, and a name handed on may
                        // be used anywhere, so for both the line is the use. A glob of the
                        // module around this one brings in what that module sees.
                        if leaf.called.is_none() && leaf.path[0] == "super" {
                            scope.module = false;
                        }
                        if leaf.called.is_none() || public {
                            at_once.push((leaf.line, leaf.path.clone(), from_root));
                        }
                        if let Some(called) = leaf.called {
                            let index = self.imports.len();
                            self.imports.push(Import {
                                path: leaf.path,
                                line: leaf.line,
                                from_root,
                                in_binding: self.in_binding,
                                used: public,
                            });
                            // `as _` can be written more than once.
                            let called = match called.as_str() {
                                "_" => format!("_ {index}"),
                                _ => called,
                            };
                            scope.names.insert(called, Meaning::Import(index));
                        }
                    }
                    continue;
                }
                syn::Item::ExternCrate(item) => {
                    let name = item.ident.to_string();
                    let line = item.ident.span().start().line;
                    if item.attrs.iter().any(|a| a.path().is_ident("macro_use")) {
                        at_once.push((line, vec![name.clone(), "*".into()], true));
                    }
                    let called = match &item.rename {
                        Some((_, rename)) => rename.to_string(),
                        None => name.clone(),
                    };
                    scope
                        .names
                        .insert(called, Meaning::Import(self.imports.len()));
                    self.imports.push(Import {
                        path: vec![name],
                        line,
                        from_root: true,
                        in_binding: self.in_binding,
                        used: false,
                    });
                    continue;
                }
                syn::Item::Const(item) => &item.ident,
                syn::Item::Enum(item) => &item.ident,
                syn::Item::Fn(item) => &item.sig.ident,
                syn::Item::Mod(item) => &item.ident,
                syn::Item::Static(item) => &item.ident,
                syn::Item::Struct(item) => &item.ident,
                syn::Item::Trait(item) => &item.ident,
                syn::Item::Type(item) => &item.ident,
                syn::Item::Union(item) => &item.ident,
                _ => continue,
            };
            scope.names.insert(own.to_string(), Meaning::Own);
        }
        self.scopes.push(scope);
        for (line, path, from_root) in at_once {
            self.note(line, &path, from_root);
        }
    }

    /// Leaves the names of the innermost list. One nothing used is most often a trait brought
    /// in for its methods. Which code calls those cannot be read here: in a file that holds a
    /// binding it is taken to be the binding, and in any other the `use` is the use.
    fn leave(&mut self) {
        let mut unused: Vec<usize> = self
            .scopes
            .last()
            .into_iter()
            .flat_map(|scope| scope.names.values())
            .filter_map(|meaning| match meaning {
                Meaning::Import(index) if !self.imports[*index].used => Some(*index),
                _ => None,
            })
            .collect();
        unused.sort_unstable();
        for index in unused {
            let import = &self.imports[index];
            let (line, path, from_root) = (import.line, import.path.clone(), import.from_root);
            let in_binding = import.in_binding || self.holds_binding;
            // `use name;` is a path of one word that does lead to the crate.
            let path = match path.as_slice() {
                [only] if self.crates.contains_key(only) => Some(path),
                _ => self.resolved(&path, from_root),
            };
            if let Some(path) = path {
                self.record(line, &path, in_binding);
            }
        }
        self.scopes.pop();
    }

    /// Names in a macro's arguments, which are not parsed: every `a::b::c` run of words that
    /// does not follow a `.` or another `::`, and a single word a `use` brought in.
    fn tokens(&mut self, tokens: proc_macro2::TokenStream) {
        use proc_macro2::TokenTree;
        let tokens: Vec<TokenTree> = tokens.into_iter().collect();
        let mark = |at: usize, mark: char| matches!(tokens.get(at), Some(TokenTree::Punct(p)) if p.as_char() == mark);
        let mut at = 0;
        while at < tokens.len() {
            match &tokens[at] {
                TokenTree::Group(group) => self.tokens(group.stream()),
                TokenTree::Ident(word) => {
                    let after_dot = at > 0 && mark(at - 1, '.') && !(at > 1 && mark(at - 2, '.'));
                    let after_colons = at > 1 && mark(at - 1, ':') && mark(at - 2, ':');
                    // `::name` with no word before it starts at the crates.
                    let from_root = after_colons
                        && !matches!(
                            at.checked_sub(3).map(|before| &tokens[before]),
                            Some(TokenTree::Ident(_))
                        )
                        && !(at > 2 && mark(at - 3, '>'));
                    let mut run = vec![word.to_string()];
                    while mark(at + 1, ':') && mark(at + 2, ':') {
                        let Some(TokenTree::Ident(next)) = tokens.get(at + 3) else {
                            break;
                        };
                        run.push(next.to_string());
                        at += 3;
                    }
                    if !after_dot && (!after_colons || from_root) {
                        self.note(word.span().start().line, &run, from_root);
                    }
                }
                _ => (),
            }
            at += 1;
        }
    }
}

/// One name of a `use`: its whole path, what it is called here, or nothing for a glob.
struct Leaf {
    path: Vec<String>,
    called: Option<String>,
    line: usize,
}

fn leaves(tree: &syn::UseTree, mut prefix: Vec<String>, found: &mut Vec<Leaf>) {
    let (name, called) = match tree {
        syn::UseTree::Path(path) => {
            prefix.push(path.ident.to_string());
            return leaves(&path.tree, prefix, found);
        }
        syn::UseTree::Group(group) => {
            for tree in &group.items {
                leaves(tree, prefix.clone(), found);
            }
            return;
        }
        syn::UseTree::Glob(glob) => {
            prefix.push("*".into());
            found.push(Leaf {
                path: prefix,
                called: None,
                line: glob.star_token.spans[0].start().line,
            });
            return;
        }
        syn::UseTree::Name(name) => (&name.ident, None),
        syn::UseTree::Rename(rename) => (&rename.ident, Some(rename.rename.to_string())),
    };
    if name != "self" || prefix.is_empty() {
        prefix.push(name.to_string());
    }
    found.push(Leaf {
        called: called.or_else(|| prefix.last().cloned()),
        path: prefix,
        line: name.span().start().line,
    });
}

fn attributes(item: &syn::Item) -> &[syn::Attribute] {
    match item {
        syn::Item::Enum(item) => &item.attrs,
        syn::Item::ExternCrate(item) => &item.attrs,
        syn::Item::Type(item) => &item.attrs,
        syn::Item::Union(item) => &item.attrs,
        item => effects::attributes(item),
    }
}

impl<'ast> Visit<'ast> for Scan<'_> {
    fn visit_file(&mut self, file: &'ast syn::File) {
        self.enter(file.items.iter(), true);
        syn::visit::visit_file(self, file);
        self.leave();
    }

    fn visit_item(&mut self, item: &'ast syn::Item) {
        if test_only(attributes(item)) {
            return;
        }
        let before = self.in_binding;
        self.in_binding |= match item {
            syn::Item::Impl(block) => effects::of_binding(block, self.names),
            syn::Item::Struct(item) => self.names.is_binding(&item.ident.to_string()),
            syn::Item::Fn(function) => self.helpers.contains(&function.sig.ident.to_string()),
            _ => false,
        };
        syn::visit::visit_item(self, item);
        self.in_binding = before;
    }

    fn visit_item_mod(&mut self, module: &'ast syn::ItemMod) {
        if let Some((_, items)) = &module.content {
            self.enter(items.iter(), true);
            syn::visit::visit_item_mod(self, module);
            self.leave();
        }
    }

    fn visit_block(&mut self, block: &'ast syn::Block) {
        let items = block.stmts.iter().filter_map(|statement| match statement {
            syn::Stmt::Item(item) => Some(item),
            _ => None,
        });
        self.enter(items, false);
        syn::visit::visit_block(self, block);
        self.leave();
    }

    fn visit_impl_item_fn(&mut self, item: &'ast syn::ImplItemFn) {
        if !test_only(&item.attrs) {
            syn::visit::visit_impl_item_fn(self, item);
        }
    }

    // `enter` has read these.
    fn visit_item_use(&mut self, _: &'ast syn::ItemUse) {}
    fn visit_item_extern_crate(&mut self, _: &'ast syn::ItemExternCrate) {}

    fn visit_path(&mut self, path: &'ast syn::Path) {
        let written: Vec<String> = path
            .segments
            .iter()
            .map(|segment| segment.ident.to_string())
            .collect();
        if let Some(first) = path.segments.first() {
            let line = first.ident.span().start().line;
            self.note(line, &written, path.leading_colon.is_some());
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

    /// Every use in one file, as `(line, path, in a binding)`.
    fn found(source: &str) -> Vec<(usize, String, bool)> {
        let crates = ["reqwest", "serde", "rand", "regex", "log"]
            .map(|name| (name.to_owned(), name.to_owned()))
            .into();
        scan(
            &[("crate".to_owned(), source.to_owned())],
            &["src/main.rs".into()],
            &crates,
        )
        .remove(0)
        .into_iter()
        .map(|used| (used.line, used.path, used.in_binding))
        .collect()
    }

    fn outside(line: usize, path: &str) -> (usize, String, bool) {
        (line, path.to_owned(), false)
    }

    #[test]
    fn a_crate_is_found_however_it_is_named() {
        let source = "\
use reqwest::{self, blocking as b, Client as C};
use log::log;
type Http = reqwest::Client;
#[derive(Clone, serde::Serialize)]
struct Desk { client: Option<C> }
fn run<T: serde::Serialize>() {
    b::get(\"a\");
    ::rand::random();
    log(\"a\");
    println!(\"{}\", rand::random::<u8>());
    select! { got = C::new() => got, }
    let all = items.collect::<Vec<regex::Regex>>();
}
mod inner {
    use rand::{Rng, rng as source};
    fn go() { source(); }
}
";
        assert_eq!(
            found(source),
            [
                outside(3, "reqwest::Client"),
                outside(4, "serde::Serialize"),
                outside(5, "reqwest::Client"),
                outside(6, "serde::Serialize"),
                outside(7, "reqwest::blocking::get"),
                outside(8, "rand::random"),
                outside(9, "log::log"),
                outside(10, "rand::random"),
                outside(11, "reqwest::Client::new"),
                outside(12, "regex::Regex"),
                // A trait brought in for its methods, in a file with no binding.
                outside(15, "rand::Rng"),
                outside(16, "rand::rng"),
            ]
        );
    }

    #[test]
    fn a_glob_and_a_name_handed_on_are_uses_where_they_are_written() {
        let source = "\
use reqwest::blocking::*;
pub(crate) use rand::random;
#[macro_use]
extern crate log;
mod inner {
    use super::*;
    fn go() { random(); }
}
";
        assert_eq!(
            found(source),
            [
                outside(1, "reqwest::blocking::*"),
                outside(2, "rand::random"),
                outside(4, "log"),
                outside(4, "log::*"),
                outside(7, "rand::random"),
            ]
        );
    }

    #[test]
    fn a_binding_and_what_it_calls_may_use_any_crate() {
        let source = "\
use rand::Rng;
use reqwest::Client;
#[binding(port = PORT, mode = \"production\")]
pub struct Live { client: Client }
impl Live {
    fn new() -> Self { Self { client: Client::new() } }
}
#[binding]
impl Web for Live {
    fn get(&self) { use regex::Regex; Regex::new(\"a\"); help(); }
}
fn help() { reqwest::get(\"a\"); }
";
        let found = found(source);
        assert!(found.iter().all(|(_, _, bound)| *bound), "{found:?}");
        let crates: BTreeSet<&str> = found
            .iter()
            .filter_map(|(_, path, _)| path.split("::").next())
            .collect();
        assert_eq!(crates, ["rand", "regex", "reqwest"].into());
    }

    #[test]
    fn ordinary_code_tests_and_lookalikes_are_left_alone() {
        let source = "\
use crate::rand::random;
use self::own::Client;
mod regex { pub fn escape() {} }
mod own { pub struct Client; }
fn run(reqwest: Reqwest, log: u8) {
    random();
    Client::new();
    regex::escape();
    reqwest.get(log);
    println!(\"{log} {}\", reqwest.serde::<u8>());
    crate::log::write();
}
mod elsewhere {
    struct Regex;
    fn go() { Regex::new(); let serde = 1; serde + 1; }
}
#[serde(rename_all = \"camelCase\")]
struct Shape { reqwest: u8 }
#[cfg(test)]
mod tests {
    use reqwest::Client;
    fn t() { Client::new(); rand::random(); }
}
#[cfg(test)]
type Fake = reqwest::Client;
#[test]
fn loose() { rand::random(); }
impl Shape {
    #[cfg(test)]
    fn fake() { rand::random(); }
}
";
        assert_eq!(found(source), []);
    }

    #[test]
    fn a_name_means_what_it_does_where_it_is_written() {
        // The binding's import is not the component's, though both say `Client`.
        let source = "\
#[binding]
impl Web for Live {
    fn get(&self) { use reqwest::Client; Client::new(); }
}
struct Client;
fn run() {
    Client::new();
    { use rand::random; random(); }
    random();
}
";
        assert_eq!(
            found(source),
            [
                (3, "reqwest::Client::new".to_owned(), true),
                outside(8, "rand::random"),
            ]
        );
    }

    #[test]
    fn long_lists_of_places_are_cut_and_counted() {
        let uses = |count: usize| -> Vec<String> { (0..count).map(|n| n.to_string()).collect() };
        assert_eq!(some(&uses(3)), "0, 1, 2");
        assert_eq!(some(&uses(5)), "0, 1, 2 and 2 more");
    }
}
