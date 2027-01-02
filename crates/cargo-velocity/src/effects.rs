//! Finds code that reaches the outside world with no port: a direct use of the file system,
//! the network, a child process, the clock, random numbers, the environment's variables or
//! standard input.
//!
//! The last two are what a program is started with, so the file it starts in may read them and
//! hand on what they say: `src/main.rs`, and what cargo takes for a program under `src/bin`.
//! Anywhere else they are an input that nothing shows.
//!
//! The port guard catches a port used around the monitor. It cannot see an effect that never
//! went near a port. This reads the source for the standard ways of making one and reports
//! each as a line. One in a place nobody declared under `[[outside]]` fails the check. It is a
//! reader of text, not a proof: an effect made through another crate, or through a value whose
//! type is not named where it is used, is not seen.
//!
//! Test code is left alone: `#[cfg(test)]` and `#[test]` items, and a file its parent declares
//! with `#[cfg(test)] mod name;`, with everything under it.
//!
//! A binding is where effects belong, so three things are left alone: an impl block marked
//! `#[binding]`, any impl of a struct marked `#[binding(...)]`, and a free function those call,
//! in the same file or as `module::function` in the file of that name.
//!
//! Nothing else a binding reaches is followed: not a method, since this reads syntax and does
//! not know the type one is called on, and not a function handed on as a value. An effect in
//! either is reported like any other, with a [`Use::hint`] that says what to write.
//!
//! An application can also forbid direct effects with Clippy's `disallowed-methods`,
//! `disallowed-types` and `disallowed-macros` lists, which see through other crates as this
//! cannot. Those lists only hold while nothing switches them off, so every `allow` or `expect`
//! of them written outside a binding and outside test code is reported here too, as a use whose
//! path is the attribute: `#[allow(clippy::disallowed_methods)]`, or `#![allow(..)]` for one
//! that covers the whole file.
// file-kw: side effect io filesystem network clock purity lint hexagonal

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use syn::punctuated::Punctuated;
use syn::visit::Visit;

/// Paths whose use is an effect. A path is reported when it starts with one of these.
const EFFECTS: [&str; 13] = [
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
    // The one source of random numbers in the standard library: each has keys of its own.
    "std::hash::RandomState",
    "std::collections::hash_map::RandomState",
];

/// What a program is started with. Reading it is an effect anywhere but in the file it starts
/// in. So is setting a variable, which changes what every reader after it is told.
const GIVEN: [&str; 8] = [
    "std::env::var",
    "std::env::var_os",
    "std::env::vars",
    "std::env::vars_os",
    "std::env::set_var",
    "std::env::remove_var",
    "std::io::stdin",
    "tokio::io::stdin",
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

/// Whether allowing this lint or group by its name switches off one of the three lists.
pub fn switches_lists_off(lint: &str) -> bool {
    let lint = lint.replace('-', "_");
    lint.starts_with("clippy::") && EXEMPTIONS.contains(&lint.as_str())
}

/// One use of an effect: the line it is on and the full path that was used.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Use {
    pub line: usize,
    pub path: String,
    /// What to write instead, where the code names it from a binding in a way that is not
    /// followed.
    pub hint: Option<String>,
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
#[cfg(test)]
pub fn scan_package(files: &[(String, String)]) -> Vec<Vec<Use>> {
    scan_placed(files, &[])
}

/// The same, knowing where each file is in the package. A file its parent declares with
/// `#[cfg(test)] mod name;` is test code, with every file under it, and yields nothing.
/// `places` is empty, or holds one path for each file.
pub fn scan_placed(files: &[(String, String)], places: &[PathBuf]) -> Vec<Vec<Use>> {
    let read = read(files, places);
    let found: Vec<Vec<(Use, Option<Within>)>> = read
        .parsed
        .iter()
        .enumerate()
        .map(|(at, parsed)| {
            let Some((file, names)) = parsed else {
                return Vec::new();
            };
            let mut scan = Scan {
                names,
                helpers: read.helpers_in(at),
                starts: places.get(at).is_some_and(|place| starts_a_program(place)),
                within: None,
                uses: Vec::new(),
            };
            scan.visit_file(file);
            scan.uses
                .sort_by(|(a, _), (b, _)| (a.line, &a.path).cmp(&(b.line, &b.path)));
            scan.uses.dedup_by(|(a, _), (b, _)| a == b);
            scan.uses
        })
        .collect();
    // Most code has nothing to report, and then nobody needs to know what bindings name.
    let near = match found.iter().flatten().any(|(_, within)| within.is_some()) {
        true => named_by_bindings(&read.parsed),
        false => BTreeSet::new(),
    };
    found
        .into_iter()
        .map(|uses| {
            uses.into_iter()
                .map(|(mut used, within)| {
                    used.hint = within.and_then(|within| within.hint(&near));
                    used
                })
                .collect()
        })
        .collect()
}

/// The item of the application's own that a use is in.
#[derive(Clone)]
enum Within {
    Function(syn::Ident),
    /// The type, and the method, or nothing for the `impl` block itself.
    Method(syn::Ident, Option<syn::Ident>),
    Type(syn::Ident),
}

impl Within {
    /// What to write instead, when the item is one that bindings name.
    fn hint(self, near: &BTreeSet<String>) -> Option<String> {
        let (Self::Function(item) | Self::Method(item, _) | Self::Type(item)) = &self;
        if !near.contains(&item.to_string()) {
            return None;
        }
        Some(match self {
            Self::Function(name) => format!(
                "The check does not see a binding call `{name}`: it follows `{name}(..)` written out in a binding, or in a free function one calls, and not a function handed on as a value or called from a method of another type. If only a binding uses it, call it there, and keep it at the top level of its file"
            ),
            Self::Method(of, method) => {
                let what = match method {
                    Some(method) => format!("`{of}::{method}` is a method"),
                    None => format!("`impl {of}` holds methods"),
                };
                format!(
                    "{what} of a type that is not a binding, and the check follows a binding only to the free functions it calls. If only a binding uses it, make it a free function at the top level of the binding's file, with its own `allow`, and call that from the binding"
                )
            }
            Self::Type(name) => format!(
                "`{name}` is not a binding, so it may not carry the `allow`. If only a binding uses it, have it hold a type `clippy.toml` does not forbid, such as `std::os::fd::OwnedFd` or `Box<dyn std::io::Read>` for a file, and make that from the real one in a free function the binding calls"
            ),
        })
    }
}

/// The names bindings lead to: every name written in a binding, and in each item of the package
/// that has one of those names. It is a match by name, good enough to word a hint and not to
/// excuse an effect.
fn named_by_bindings(parsed: &[Option<(&'static syn::File, Names)>]) -> BTreeSet<String> {
    #[derive(Default)]
    struct Written(Vec<String>);
    impl<'ast> Visit<'ast> for Written {
        fn visit_path(&mut self, path: &'ast syn::Path) {
            let names = path
                .segments
                .iter()
                .map(|segment| segment.ident.to_string());
            self.0.extend(names);
            syn::visit::visit_path(self, path);
        }

        fn visit_macro(&mut self, mac: &'ast syn::Macro) {
            in_arguments(mac, |argument| self.visit_expr(argument));
        }
    }
    let mut items: BTreeMap<String, Vec<&syn::Item>> = BTreeMap::new();
    let mut written = Written::default();
    for (file, names) in parsed.iter().flatten() {
        for item in &file.items {
            if test_only(attributes(item)) {
                continue;
            }
            let (name, binding) = match item {
                syn::Item::Fn(function) => (Some(&function.sig.ident), false),
                syn::Item::Struct(item) => {
                    let binding = names.is_binding(&item.ident.to_string());
                    (Some(&item.ident), binding)
                }
                syn::Item::Enum(item) => (Some(&item.ident), false),
                syn::Item::Impl(block) => (type_of(block), of_binding(block, names)),
                _ => continue,
            };
            if binding {
                written.visit_item(item);
            } else if let Some(name) = name {
                items.entry(name.to_string()).or_default().push(item);
            }
        }
    }
    let mut near = BTreeSet::new();
    while let Some(name) = written.0.pop() {
        for item in items.remove(&name).unwrap_or_default() {
            written.visit_item(item);
            near.insert(name.clone());
        }
    }
    near
}

/// Visits the arguments of a macro, where they are expressions, as those of most macros are.
fn in_arguments(mac: &syn::Macro, mut visit: impl FnMut(&syn::Expr)) {
    if let Ok(arguments) =
        mac.parse_body_with(Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated)
    {
        arguments.iter().for_each(&mut visit);
    }
}

/// The name of the type an impl block is of.
fn type_of(block: &syn::ItemImpl) -> Option<&syn::Ident> {
    match &*block.self_ty {
        syn::Type::Path(ty) => ty.path.segments.last().map(|last| &last.ident),
        _ => None,
    }
}

/// A package's files as a scan of the code that ships sees them.
pub(crate) struct Read {
    /// The syntax of each file with what its names stand for, in the order given. Nothing for
    /// a file of test code and for one that does not parse.
    pub parsed: Vec<Option<(&'static syn::File, Names)>>,
    /// The free functions bindings reach, as `(file, function)`.
    helpers: BTreeSet<(usize, String)>,
}

impl Read {
    /// The free functions of one file that a binding reaches.
    pub fn helpers_in(&self, index: usize) -> BTreeSet<String> {
        self.helpers
            .iter()
            .filter(|(file, _)| *file == index)
            .map(|(_, function)| function.clone())
            .collect()
    }
}

pub(crate) fn read(files: &[(String, String)], places: &[PathBuf]) -> Read {
    let mut parsed: Vec<Option<(&'static syn::File, Names)>> = files
        .iter()
        .map(|(_, source)| {
            let file = crate::parsed::file(source).as_ref()?;
            let mut names = Names::default();
            names.visit_file(file);
            Some((file, names))
        })
        .collect();
    let placed: Vec<(&Path, Option<&syn::File>)> = places
        .iter()
        .zip(&parsed)
        .map(|(place, parsed)| (place.as_path(), parsed.as_ref().map(|(file, _)| *file)))
        .collect();
    let tests = test_files(&placed);
    for (index, test) in tests.into_iter().enumerate() {
        if test {
            parsed[index] = None;
        }
    }
    let helpers = helpers(files, &parsed);
    Read { parsed, helpers }
}

/// Whether a file holds a binding's struct or one of its impl blocks.
pub(crate) fn holds_binding(file: &syn::File, names: &Names) -> bool {
    !names.bindings.is_empty()
        || file
            .items
            .iter()
            .any(|item| matches!(item, syn::Item::Impl(block) if of_binding(block, names)))
}

/// Whether an impl block belongs to a binding: marked `#[binding]`, or an impl of a struct
/// that is.
pub(crate) fn of_binding(block: &syn::ItemImpl, names: &Names) -> bool {
    let binding_type = type_of(block).is_some_and(|name| names.is_binding(&name.to_string()));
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
        in_arguments(mac, |argument| self.visit_expr(argument));
    }
}

/// The free functions bindings reach, as `(file, function)`: called from a binding's impl, or
/// from a function that is.
fn helpers(
    files: &[(String, String)],
    parsed: &[Option<(&'static syn::File, Names)>],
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

/// Whether a path is one of what a program is started with.
pub fn given(path: &str) -> bool {
    GIVEN.contains(&path)
}

/// Whether a file, by its path in the package, is one cargo starts a program in when the
/// manifest says nothing else.
fn starts_a_program(place: &Path) -> bool {
    match place.strip_prefix("src") {
        Ok(under) if under == Path::new("main.rs") => true,
        Ok(under) => under.strip_prefix("bin").is_ok_and(|program| {
            let depth = program.components().count();
            depth == 1 || depth == 2 && program.ends_with("main.rs")
        }),
        Err(_) => false,
    }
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

/// Which files of a package are test code because of how they are declared: the file of a
/// `mod name;` under `#[cfg(test)]`, and everything in that module's directory. Each file comes
/// with its path, and with its syntax when it parses. A file read on its own cannot know this:
/// the attribute is in its parent.
///
/// A module some other file declares without the attribute ships, so it is not test code. A
/// `#[path = ".."]` on the declaration is followed for the file it names, and for the
/// directory when that file is a `mod.rs`.
pub(crate) fn test_files(files: &[(&Path, Option<&syn::File>)]) -> Vec<bool> {
    /// The `mod name;` items of some items, as `(where the module's file is looked for,
    /// whether it is test code)`.
    fn declared(
        items: &[syn::Item],
        directory: &Path,
        file_directory: &Path,
        in_test: bool,
        found: &mut Vec<(Vec<PathBuf>, bool)>,
    ) {
        for item in items {
            let syn::Item::Mod(module) = item else {
                continue;
            };
            let test = in_test || test_only(&module.attrs);
            let name = syn::ext::IdentExt::unraw(&module.ident).to_string();
            let written = module.attrs.iter().find_map(|attribute| {
                let named = attribute.meta.require_name_value().ok()?;
                let syn::Expr::Lit(syn::ExprLit {
                    lit: syn::Lit::Str(path),
                    ..
                }) = &named.value
                else {
                    return None;
                };
                named.path.is_ident("path").then(|| path.value())
            });
            match (&module.content, written) {
                (Some((_, items)), _) => {
                    declared(items, &directory.join(&name), file_directory, test, found);
                }
                (None, Some(written)) => {
                    let file = file_directory.join(written);
                    let mut places = vec![file.clone()];
                    if file.file_stem().is_some_and(|stem| stem == "mod")
                        && let Some(parent) = file.parent()
                    {
                        places.push(parent.to_path_buf());
                    }
                    found.push((places, test));
                }
                (None, None) => found.push((
                    vec![directory.join(format!("{name}.rs")), directory.join(&name)],
                    test,
                )),
            }
        }
    }
    let mut found = Vec::new();
    for (place, file) in files {
        let Some(file) = file else { continue };
        let beside = place.parent().unwrap_or(Path::new(""));
        let stem = place.file_stem().and_then(|stem| stem.to_str());
        // `main.rs`, `lib.rs` and `mod.rs` keep their modules beside them; any other file
        // keeps them in the directory of its own name.
        let directory = match stem {
            Some("main" | "lib" | "mod") | None => beside.to_path_buf(),
            Some(stem) => beside.join(stem),
        };
        declared(&file.items, &directory, beside, false, &mut found);
    }
    let shipped: Vec<&PathBuf> = found
        .iter()
        .filter(|(_, test)| !test)
        .flat_map(|(places, _)| places)
        .collect();
    let tests: Vec<&PathBuf> = found
        .iter()
        .filter(|(_, test)| *test)
        .flat_map(|(places, _)| places)
        .filter(|place| !shipped.contains(place))
        .collect();
    files
        .iter()
        .map(|(place, _)| tests.iter().any(|test| place.starts_with(test)))
        .collect()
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

pub(crate) fn attributes(item: &syn::Item) -> &[syn::Attribute] {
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
pub(crate) struct Names {
    /// A local name and the full path it stands for.
    aliases: BTreeMap<String, String>,
    /// Structs marked `#[binding(...)]`. Their impl blocks are where effects belong.
    bindings: BTreeSet<String>,
    /// Glob imports of an effect module, by line.
    globs: Vec<Use>,
}

impl Names {
    pub(crate) fn is_binding(&self, name: &str) -> bool {
        self.bindings.contains(name)
    }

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
                        hint: None,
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

struct Scan<'a> {
    names: &'a Names,
    /// Free functions in this file that a binding calls.
    helpers: BTreeSet<String>,
    /// Whether this is the file a program starts in, which may read what it is given.
    starts: bool,
    /// The item being read.
    within: Option<Within>,
    uses: Vec<(Use, Option<Within>)>,
}

impl Scan<'_> {
    fn found(&mut self, line: usize, path: String) {
        let used = Use {
            line,
            path,
            hint: None,
        };
        self.uses.push((used, self.within.clone()));
    }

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

impl<'ast> Visit<'ast> for Scan<'_> {
    fn visit_file(&mut self, file: &'ast syn::File) {
        for glob in &self.names.globs {
            self.uses.push((glob.clone(), None));
        }
        for attribute in &file.attrs {
            for lint in exempted(&attribute.meta) {
                let line = attribute.pound_token.span.start().line;
                self.found(line, format!("#![allow({lint})]"));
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
            let line = attribute.pound_token.span.start().line;
            self.found(line, format!("#[allow({lint})]"));
        }
    }

    fn visit_item(&mut self, item: &'ast syn::Item) {
        if test_only(attributes(item)) {
            return;
        }
        let within = match item {
            syn::Item::Impl(block) if of_binding(block, self.names) => return,
            syn::Item::Fn(function) if self.helpers.contains(&function.sig.ident.to_string()) => {
                return;
            }
            syn::Item::Fn(function) => Some(Within::Function(function.sig.ident.clone())),
            syn::Item::Impl(block) => type_of(block).map(|of| Within::Method(of.clone(), None)),
            syn::Item::Struct(item) => Some(Within::Type(item.ident.clone())),
            syn::Item::Enum(item) => Some(Within::Type(item.ident.clone())),
            _ => None,
        };
        let around = std::mem::replace(&mut self.within, within);
        syn::visit::visit_item(self, item);
        self.within = around;
    }

    fn visit_impl_item_fn(&mut self, method: &'ast syn::ImplItemFn) {
        let around = self.within.clone();
        if let Some(Within::Method(_, name)) = &mut self.within {
            *name = Some(method.sig.ident.clone());
        }
        syn::visit::visit_impl_item_fn(self, method);
        self.within = around;
    }

    // A `use` names a thing without using it.
    fn visit_item_use(&mut self, _: &'ast syn::ItemUse) {}

    fn visit_expr_path(&mut self, expression: &'ast syn::ExprPath) {
        let path = self.resolved(&expression.path);
        if effect(&path) || !self.starts && given(&path) {
            let first = expression.path.segments.first();
            let line = first.map_or(0, |segment| segment.ident.span().start().line);
            self.found(line, path);
        }
        syn::visit::visit_expr_path(self, expression);
    }

    // `println!("{}", fs::read(..))`: the arguments of most macros are expressions.
    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        in_arguments(mac, |argument| self.visit_expr(argument));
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
    fn what_a_program_is_given_is_read_where_it_starts_and_nowhere_else() {
        let source = "\
use std::env;
use std::io;
fn setting(name: &str) -> Option<String> { env::var(name).ok() }
fn all() { for _ in std::env::vars_os() {} }
fn typed() { io::stdin().read_line(&mut String::new()); tokio::io::stdin(); }
fn handed_on(names: &[&str]) { names.iter().map(std::env::var).count(); }
fn change() { unsafe { env::set_var(\"A\", \"b\") } }
";
        let everywhere = [
            (3, "std::env::var"),
            (4, "std::env::vars_os"),
            (5, "std::io::stdin"),
            (5, "tokio::io::stdin"),
            (6, "std::env::var"),
            (7, "std::env::set_var"),
        ]
        .map(|(line, path)| (line, path.to_owned()));
        let at = |place: &str| -> Vec<(usize, String)> {
            let file = ("any".to_owned(), source.to_owned());
            let uses = scan_placed(&[file], &[PathBuf::from(place)]).remove(0);
            uses.into_iter().map(|u| (u.line, u.path)).collect()
        };
        for place in ["src/main.rs", "src/bin/tool.rs", "src/bin/tool/main.rs"] {
            assert_eq!(at(place), [], "{place}");
        }
        for place in [
            "src/lib.rs",
            "src/pricing.rs",
            "src/app/main.rs",
            "src/bin/tool/pricing.rs",
        ] {
            assert_eq!(at(place), everywhere, "{place}");
        }
        // Everything else is an effect there as well.
        let file = (
            "main".to_owned(),
            "fn main() { std::fs::read(\"a\"); }".to_owned(),
        );
        let uses = scan_placed(&[file], &[PathBuf::from("src/main.rs")]);
        assert_eq!(uses[0].len(), 1);
    }

    #[test]
    fn what_is_near_the_environment_and_standard_input_is_left_alone() {
        let source = "\
use std::env;
fn given() { let _ = (env::args(), env::current_dir(), env::temp_dir(), env!(\"HOME\")); }
fn said() { println!(\"a\"); eprintln!(\"b\"); let _ = std::io::stdout(); }
fn beside() { std::thread::spawn(|| 1); std::thread::scope(|_| ()); }
fn own() { let _ = (config::var(\"A\"), env::VarError::NotPresent, var(\"A\"), stdin()); }
fn held(map: &std::collections::HashMap<u8, u8, std::hash::RandomState>) { map.len(); }
#[binding(port = P, mode = \"production\")]
pub struct Web { address: String }
impl Web { pub fn from_environment() -> Self { Self { address: env::var(\"URL\").unwrap() } } }
#[cfg(test)]
mod tests { fn t() { let _ = std::env::var(\"A\"); } }
";
        assert_eq!(found(source), []);
    }

    #[test]
    fn a_random_number_from_the_standard_library_is_found() {
        let source = "\
use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, DefaultHasher};
fn random() -> u64 { RandomState::new().hash_one(0) }
fn same_every_time() { let _ = DefaultHasher::new(); }
fn other() { let _ = std::hash::RandomState::default(); }
";
        assert_eq!(
            found(source),
            [
                (3, "std::collections::hash_map::RandomState::new".to_owned()),
                (5, "std::hash::RandomState::default".to_owned()),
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
    fn a_file_declared_as_a_test_module_is_test_code_with_what_is_under_it() {
        let effect = "pub fn go() { let _ = std::fs::read(\"a\"); }\n";
        let root = "\
mod ships;
#[cfg(test)]
mod testing;
#[cfg(test)]
mod fixtures;
#[cfg(test)]
#[path = \"elsewhere/support.rs\"]
mod support;
#[cfg(not(test))]
mod real;
mod both;
mod inline {
    #[cfg(test)]
    mod checks;
    mod kept;
}
";
        // `app.rs` declares one of its own under the attribute, and one the root also declares
        // without it.
        let app =
            "#[cfg(test)]\nmod testing;\n#[cfg(test)]\n#[path = \"../both.rs\"]\nmod again;\n";
        let files = [
            ("src/main.rs", root),
            ("src/ships.rs", effect),
            (
                "src/testing.rs",
                "mod deeper;\npub fn go() { let _ = std::fs::read(\"a\"); }\n",
            ),
            ("src/testing/deeper.rs", effect),
            ("src/fixtures/mod.rs", effect),
            ("src/fixtures/data.rs", effect),
            ("src/elsewhere/support.rs", effect),
            ("src/elsewhere/other.rs", effect),
            ("src/real.rs", effect),
            ("src/both.rs", effect),
            ("src/inline/checks.rs", effect),
            ("src/inline/kept.rs", effect),
            ("src/app/mod.rs", app),
            ("src/app/testing.rs", effect),
            ("src/app/live.rs", effect),
            // A file of the same name in another directory is another module.
            ("src/other/testing.rs", effect),
        ];
        let sources: Vec<(String, String)> = files
            .iter()
            .map(|(_, text)| ("m".to_owned(), (*text).to_owned()))
            .collect();
        let places: Vec<PathBuf> = files
            .iter()
            .map(|(place, _)| PathBuf::from(place))
            .collect();
        let found = scan_placed(&sources, &places);
        let with_effects: Vec<&str> = files
            .iter()
            .zip(&found)
            .filter(|(_, found)| !found.is_empty())
            .map(|((place, _), _)| *place)
            .collect();
        assert_eq!(
            with_effects,
            [
                "src/ships.rs",
                "src/elsewhere/other.rs",
                "src/real.rs",
                "src/both.rs",
                "src/inline/kept.rs",
                "src/app/live.rs",
                "src/other/testing.rs",
            ]
        );
        // Without the places every file is read on its own, as before.
        let alone = scan_package(&sources);
        assert_eq!(
            alone.iter().filter(|found| !found.is_empty()).count(),
            files.len() - 2
        );
    }

    #[test]
    fn a_file_that_does_not_parse_reports_nothing() {
        assert_eq!(found("fn broken( {"), []);
    }
}
