//! Finds code that reaches the outside world with no port: a direct use of the file system,
//! the network, a child process or the clock.
//!
//! The port guard catches a port used around the monitor. It cannot see an effect that never
//! went near a port. This reads the source for the standard ways of making one and reports
//! each as a line for a person to look at. It is a reader of text, not a proof: an effect made
//! through another crate, or through a value whose type is not named where it is used, is not
//! seen.
//!
//! A binding is where effects belong, so three things are left alone: an impl block marked
//! `#[binding]`, any impl of a struct marked `#[binding(...)]`, and a free function those call,
//! in the same file or as `module::function` in the file of that name.
//!
//! An application can also forbid direct effects with Clippy's `disallowed-methods`,
//! `disallowed-types` and `disallowed-macros` lists, which see through other crates as this
//! cannot. Those lists only hold while nothing switches them off, so every `allow` or `expect`
//! of them written outside a binding and outside test code is reported here too, as a use whose
//! path is the attribute: `#[allow(clippy::disallowed_methods)]`, or `#![allow(..)]` for one
//! that covers the whole file.

use std::collections::{BTreeMap, BTreeSet};
use syn::punctuated::Punctuated;
use syn::visit::Visit;

/// Paths whose use is an effect. A path is reported when it starts with one of these.
const EFFECTS: [&str; 11] = [
    "std::fs",
    "std::net",
    "std::process::Command",
    "std::os::unix::net",
    "tokio::fs",
    "tokio::net",
    "tokio::process",
    "std::time::Instant::now",
    "std::time::SystemTime::now",
    "tokio::time::Instant::now",
    "std::time::UNIX_EPOCH",
];

/// Lints whose exemption is reported: the three lists, and the groups that contain them.
const EXEMPTIONS: [&str; 6] = [
    "clippy::disallowed_methods",
    "clippy::disallowed_types",
    "clippy::disallowed_macros",
    "clippy::style",
    "clippy::all",
    "warnings",
];

/// One use of an effect: the line it is on and the full path that was used.
#[derive(Debug, Eq, PartialEq)]
pub struct Use {
    pub line: usize,
    pub path: String,
}

/// Every effect a source file makes outside its test code and its bindings.
#[cfg(test)]
pub fn scan(source: &str) -> Vec<Use> {
    scan_package(&[("crate".to_owned(), source.to_owned())]).remove(0)
}

/// The same for a package: one list per file, in the order given. Each file comes with the
/// name of the module it is, so a helper called as `module::function` from a binding in
/// another file is recognised. A file that does not parse yields nothing: the compiler reports
/// that better.
pub fn scan_package(files: &[(String, String)]) -> Vec<Vec<Use>> {
    let parsed: Vec<Option<(syn::File, Names)>> = files
        .iter()
        .map(|(_, source)| {
            let file = syn::parse_file(source).ok()?;
            let mut names = Names::default();
            names.visit_file(&file);
            Some((file, names))
        })
        .collect();
    let helpers = helpers(files, &parsed);
    parsed
        .into_iter()
        .enumerate()
        .map(|(index, parsed)| {
            let Some((file, names)) = parsed else {
                return Vec::new();
            };
            let mut scan = Scan {
                names,
                helpers: helpers
                    .iter()
                    .filter(|(file, _)| *file == index)
                    .map(|(_, function)| function.clone())
                    .collect(),
                uses: Vec::new(),
            };
            scan.visit_file(&file);
            scan.uses
                .sort_by(|a, b| (a.line, &a.path).cmp(&(b.line, &b.path)));
            scan.uses.dedup();
            scan.uses
        })
        .collect()
}

/// Whether an impl block belongs to a binding: marked `#[binding]`, or an impl of a struct
/// that is.
fn of_binding(block: &syn::ItemImpl, names: &Names) -> bool {
    let binding_type = match &*block.self_ty {
        syn::Type::Path(ty) => ty
            .path
            .segments
            .last()
            .is_some_and(|last| names.bindings.contains(&last.ident.to_string())),
        _ => false,
    };
    binding_type || block.attrs.iter().any(|a| is_named(a, "binding"))
}

/// The free functions a file declares outside test code, by name.
fn functions(file: &syn::File) -> BTreeMap<String, &syn::ItemFn> {
    file.items
        .iter()
        .filter_map(|item| match item {
            syn::Item::Fn(function) if !test_only(&function.attrs) => {
                Some((function.sig.ident.to_string(), function))
            }
            _ => None,
        })
        .collect()
}

/// The functions called in some code, as `(module, function)`. A call with no module is in
/// the file it was made from.
#[derive(Default)]
struct Calls(Vec<(Option<String>, String)>);

impl<'ast> Visit<'ast> for Calls {
    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        if let syn::Expr::Path(function) = &*call.func {
            let mut segments = function.path.segments.iter().rev();
            if let Some(name) = segments.next() {
                self.0.push((
                    segments.next().map(|module| module.ident.to_string()),
                    name.ident.to_string(),
                ));
            }
        }
        syn::visit::visit_expr_call(self, call);
    }

    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        if let Ok(arguments) =
            mac.parse_body_with(Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated)
        {
            for argument in &arguments {
                self.visit_expr(argument);
            }
        }
    }
}

/// The free functions bindings reach, as `(file, function)`: called from a binding's impl, or
/// from a function that is.
fn helpers(
    files: &[(String, String)],
    parsed: &[Option<(syn::File, Names)>],
) -> BTreeSet<(usize, String)> {
    let declared: Vec<BTreeMap<String, &syn::ItemFn>> = parsed
        .iter()
        .map(|parsed| {
            parsed
                .as_ref()
                .map(|(file, _)| functions(file))
                .unwrap_or_default()
        })
        .collect();
    let mut reached = BTreeSet::new();
    let mut waiting: Vec<(usize, Calls)> = Vec::new();
    for (index, parsed) in parsed.iter().enumerate() {
        let Some((file, names)) = parsed else {
            continue;
        };
        let mut calls = Calls::default();
        for item in &file.items {
            if let syn::Item::Impl(block) = item
                && !test_only(&block.attrs)
                && of_binding(block, names)
            {
                calls.visit_item_impl(block);
            }
        }
        waiting.push((index, calls));
    }
    while let Some((from, calls)) = waiting.pop() {
        for (module, function) in calls.0 {
            let aliased = parsed[from]
                .as_ref()
                .and_then(|(_, names)| names.aliases.get(&function))
                .and_then(|full| full.rsplit("::").nth(1).map(str::to_owned));
            let targets: Vec<usize> = match module.or(aliased) {
                None => vec![from],
                Some(module) if matches!(module.as_str(), "self" | "Self") => vec![from],
                Some(module) => (0..files.len())
                    .filter(|index| files[*index].0 == module)
                    .collect(),
            };
            for target in targets {
                if let Some(body) = declared[target].get(&function)
                    && reached.insert((target, function.clone()))
                {
                    let mut calls = Calls::default();
                    calls.visit_item_fn(body);
                    waiting.push((target, calls));
                }
            }
        }
    }
    reached
}

fn effect(path: &str) -> bool {
    EFFECTS.iter().any(|effect| {
        path == *effect
            || path
                .strip_prefix(effect)
                .is_some_and(|rest| rest.starts_with("::"))
    })
}

fn is_named(attribute: &syn::Attribute, name: &str) -> bool {
    attribute
        .path()
        .segments
        .last()
        .is_some_and(|segment| segment.ident == name)
}

/// `#[cfg(test)]`, or any `cfg` that mentions `test` and never `not`: `cfg(not(test))` is the
/// code that ships.
pub(crate) fn test_only(attributes: &[syn::Attribute]) -> bool {
    attributes.iter().any(|attribute| {
        is_named(attribute, "cfg")
            && attribute.meta.require_list().is_ok_and(|list| {
                let tokens = list.tokens.to_string();
                let mut words = tokens.split(|c: char| !c.is_alphanumeric());
                words.clone().any(|word| word == "test") && !words.any(|word| word == "not")
            })
    }) || attributes
        .iter()
        .any(|attribute| is_named(attribute, "test"))
}

/// The lints of [`EXEMPTIONS`] an attribute switches off, as written. `cfg_attr(test, allow(..))`
/// switches nothing off in the code that ships, so it counts for nothing; under any other
/// condition what it carries counts.
fn exempted(meta: &syn::Meta) -> Vec<String> {
    let Ok(list) = meta.require_list() else {
        return Vec::new();
    };
    let name = list.path.segments.last().map(|last| last.ident.to_string());
    match name.as_deref() {
        Some("allow" | "expect") => {
            let tokens: String = list.tokens.to_string().split_whitespace().collect();
            tokens
                .split(',')
                .filter(|lint| EXEMPTIONS.contains(lint))
                .map(str::to_owned)
                .collect()
        }
        Some("cfg_attr") => {
            let Ok(parts) =
                list.parse_args_with(Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated)
            else {
                return Vec::new();
            };
            let mut parts = parts.iter();
            match parts.next() {
                Some(syn::Meta::Path(condition)) if condition.is_ident("test") => Vec::new(),
                _ => parts.flat_map(exempted).collect(),
            }
        }
        _ => Vec::new(),
    }
}

fn attributes(item: &syn::Item) -> &[syn::Attribute] {
    match item {
        syn::Item::Const(item) => &item.attrs,
        syn::Item::Fn(item) => &item.attrs,
        syn::Item::Impl(item) => &item.attrs,
        syn::Item::Mod(item) => &item.attrs,
        syn::Item::Static(item) => &item.attrs,
        syn::Item::Struct(item) => &item.attrs,
        syn::Item::Trait(item) => &item.attrs,
        syn::Item::Use(item) => &item.attrs,
        syn::Item::Macro(item) => &item.attrs,
        _ => &[],
    }
}

/// What the file's `use` lines call things, and which of its types are bindings.
#[derive(Default)]
struct Names {
    /// A local name and the full path it stands for.
    aliases: BTreeMap<String, String>,
    /// Structs marked `#[binding(...)]`. Their impl blocks are where effects belong.
    bindings: BTreeSet<String>,
    /// Glob imports of an effect module, by line.
    globs: Vec<Use>,
}

impl Names {
    fn tree(&mut self, prefix: &str, tree: &syn::UseTree) {
        let join = |name: &dyn std::fmt::Display| {
            if prefix.is_empty() {
                name.to_string()
            } else {
                format!("{prefix}::{name}")
            }
        };
        match tree {
            syn::UseTree::Path(path) => self.tree(&join(&path.ident), &path.tree),
            syn::UseTree::Name(name) if name.ident == "self" => {
                let last = prefix.rsplit("::").next().unwrap_or(prefix);
                self.aliases.insert(last.to_owned(), prefix.to_owned());
            }
            syn::UseTree::Name(name) => {
                self.aliases
                    .insert(name.ident.to_string(), join(&name.ident));
            }
            syn::UseTree::Rename(rename) => {
                self.aliases
                    .insert(rename.rename.to_string(), join(&rename.ident));
            }
            syn::UseTree::Glob(glob) => {
                if effect(prefix) {
                    self.globs.push(Use {
                        line: glob.star_token.spans[0].start().line,
                        path: format!("{prefix}::*"),
                    });
                }
            }
            syn::UseTree::Group(group) => {
                for tree in &group.items {
                    self.tree(prefix, tree);
                }
            }
        }
    }
}

impl<'ast> Visit<'ast> for Names {
    fn visit_item(&mut self, item: &'ast syn::Item) {
        if test_only(attributes(item)) {
            return;
        }
        syn::visit::visit_item(self, item);
    }

    fn visit_item_use(&mut self, item: &'ast syn::ItemUse) {
        self.tree("", &item.tree);
    }

    fn visit_item_struct(&mut self, item: &'ast syn::ItemStruct) {
        if item.attrs.iter().any(|a| is_named(a, "binding")) {
            self.bindings.insert(item.ident.to_string());
        }
    }
}

struct Scan {
    names: Names,
    /// Free functions in this file that a binding calls.
    helpers: BTreeSet<String>,
    uses: Vec<Use>,
}

impl Scan {
    /// The path as written, with its first segment replaced by what a `use` says it stands for.
    fn resolved(&self, path: &syn::Path) -> String {
        let mut segments = path
            .segments
            .iter()
            .map(|segment| segment.ident.to_string());
        let first = segments.next().unwrap_or_default();
        let rest: Vec<String> = segments.collect();
        let head = match self.names.aliases.get(&first) {
            Some(full) if path.leading_colon.is_none() => full.clone(),
            _ => first,
        };
        std::iter::once(head)
            .chain(rest)
            .collect::<Vec<_>>()
            .join("::")
    }
}

impl<'ast> Visit<'ast> for Scan {
    fn visit_file(&mut self, file: &'ast syn::File) {
        self.uses.append(&mut self.names.globs);
        for attribute in &file.attrs {
            for lint in exempted(&attribute.meta) {
                self.uses.push(Use {
                    line: attribute.pound_token.span.start().line,
                    path: format!("#![allow({lint})]"),
                });
            }
        }
        for item in &file.items {
            self.visit_item(item);
        }
    }

    // Reached only outside test code, bindings and the functions bindings call, which
    // `visit_item` does not enter.
    fn visit_attribute(&mut self, attribute: &'ast syn::Attribute) {
        for lint in exempted(&attribute.meta) {
            self.uses.push(Use {
                line: attribute.pound_token.span.start().line,
                path: format!("#[allow({lint})]"),
            });
        }
    }

    fn visit_item(&mut self, item: &'ast syn::Item) {
        if test_only(attributes(item)) {
            return;
        }
        match item {
            syn::Item::Impl(block) if of_binding(block, &self.names) => return,
            syn::Item::Fn(function) if self.helpers.contains(&function.sig.ident.to_string()) => {
                return;
            }
            _ => {}
        }
        syn::visit::visit_item(self, item);
    }

    // A `use` names a thing without using it.
    fn visit_item_use(&mut self, _: &'ast syn::ItemUse) {}

    fn visit_expr_path(&mut self, expression: &'ast syn::ExprPath) {
        let path = self.resolved(&expression.path);
        if effect(&path) {
            self.uses.push(Use {
                line: expression
                    .path
                    .segments
                    .first()
                    .map_or(0, |segment| segment.ident.span().start().line),
                path,
            });
        }
        syn::visit::visit_expr_path(self, expression);
    }

    // `println!("{}", fs::read(..))`: the arguments of most macros are expressions.
    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        if let Ok(arguments) =
            mac.parse_body_with(Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated)
        {
            for argument in &arguments {
                self.visit_expr(argument);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(source: &str) -> Vec<(usize, String)> {
        scan(source)
            .into_iter()
            .map(|found| (found.line, found.path))
            .collect()
    }

    #[test]
    fn a_direct_use_is_found_whatever_it_is_called() {
        let source = "\
use std::fs;
use std::fs::File as F;
use std::{net::TcpStream, process::Command, time::{Instant, SystemTime}};
fn run() {
    let _ = fs::read_to_string(\"a\");
    let _ = F::open(\"a\");
    let _ = TcpStream::connect(\"a:1\");
    let _ = Command::new(\"ls\");
    let _ = std::fs::remove_file(\"a\");
    let _ = (Instant::now(), SystemTime::now());
    let _ = tokio::fs::read(\"a\");
}
";
        assert_eq!(
            found(source),
            [
                (5, "std::fs::read_to_string".to_owned()),
                (6, "std::fs::File::open".to_owned()),
                (7, "std::net::TcpStream::connect".to_owned()),
                (8, "std::process::Command::new".to_owned()),
                (9, "std::fs::remove_file".to_owned()),
                (10, "std::time::Instant::now".to_owned()),
                (10, "std::time::SystemTime::now".to_owned()),
                (11, "tokio::fs::read".to_owned()),
            ]
        );
    }

    #[test]
    fn tests_bindings_types_and_lookalikes_are_left_alone() {
        let source = "\
use std::fs;
use std::time::{Duration, Instant};
mod own { pub mod fs { pub fn read() {} } }
#[binding(port = PORT, mode = \"production\")]
pub struct Disk;
impl Disk {
    fn open(&self) { let _ = fs::read(\"a\"); }
}
#[binding]
impl Files for Disk {
    fn read(&self) { let _ = fs::read(\"a\"); }
}
fn wait(_started: Instant, _for: Duration) -> Option<std::fs::File> {
    own::fs::read();
    crate::fs::read();
    std::process::exit(0)
}
#[cfg(test)]
mod tests {
    #[test]
    fn t() { let _ = std::fs::read(\"a\"); }
}
#[test]
fn loose() { let _ = fs::read(\"a\"); }
";
        assert_eq!(found(source), []);
    }

    #[test]
    fn a_use_inside_a_macro_or_a_transition_is_found_and_a_glob_is_reported_once() {
        let source = "\
use std::fs::*;
#[component]
impl<F: Files> Desk<F> {
    #[transition(id = \"desk.read.v1\", port = PORT)]
    fn read(&self) -> Result<String, String> {
        println!(\"{:?}\", std::fs::read(\"a\"));
        Ok(String::new())
    }
}
";
        assert_eq!(
            found(source),
            [
                (1, "std::fs::*".to_owned()),
                (6, "std::fs::read".to_owned())
            ]
        );
    }

    #[test]
    fn a_function_a_binding_calls_is_part_of_the_binding() {
        let binding = "\
use crate::shell;
use crate::disk::wipe;
#[binding(port = PORT, mode = \"production\")]
pub struct Builder;
#[binding]
impl Build for Builder {
    fn build(&self) { fill(); shell::run(\"make\"); wipe(); }
}
fn fill() { deeper(); }
fn deeper() { let _ = std::fs::write(\"a\", \"b\"); }
fn stray() { let _ = std::fs::write(\"a\", \"b\"); }
";
        let shell = "\
use std::process::Command;
pub fn run(command: &str) { let _ = Command::new(command); }
pub fn other() { let _ = Command::new(\"ls\"); }
";
        let disk = "pub fn wipe() { let _ = std::fs::remove_dir_all(\"a\"); }\n";
        let found: Vec<Vec<(usize, String)>> = scan_package(&[
            ("builder".to_owned(), binding.to_owned()),
            ("shell".to_owned(), shell.to_owned()),
            ("disk".to_owned(), disk.to_owned()),
        ])
        .into_iter()
        .map(|file| file.into_iter().map(|u| (u.line, u.path)).collect())
        .collect();
        assert_eq!(found[0], [(11, "std::fs::write".to_owned())]);
        assert_eq!(found[1], [(3, "std::process::Command::new".to_owned())]);
        assert_eq!(found[2], []);
    }

    #[test]
    fn switching_the_lists_off_is_reported_outside_bindings_and_tests() {
        let source = "\
#![cfg_attr(test, allow(clippy::disallowed_methods, clippy::disallowed_types))]
#![cfg_attr(not(test), allow(clippy::disallowed_types))]
#![allow(clippy::all, dead_code)]
#[binding(port = PORT, mode = \"production\")]
pub struct Disk;
#[allow(clippy::disallowed_methods)]
impl Disk {
    fn open(&self) {}
}
#[allow(clippy::too_many_arguments)]
fn fine() {}
#[expect(clippy::disallowed_methods)]
fn quiet() {
    #[allow(warnings)]
    let _ = 1;
}
#[cfg(not(test))]
fn ships() { let _ = std::fs::read(\"a\"); }
#[cfg(test)]
mod tests {
    #![allow(clippy::disallowed_methods)]
}
";
        assert_eq!(
            found(source),
            [
                (2, "#![allow(clippy::disallowed_types)]".to_owned()),
                (3, "#![allow(clippy::all)]".to_owned()),
                (12, "#[allow(clippy::disallowed_methods)]".to_owned()),
                (14, "#[allow(warnings)]".to_owned()),
                (18, "std::fs::read".to_owned()),
            ]
        );
    }

    #[test]
    fn a_file_that_does_not_parse_reports_nothing() {
        assert_eq!(found("fn broken( {"), []);
    }
}
