//! What the gate reads out of Rust source: `unsafe`, random numbers taken with no port, and
//! a key written into the code.
//!
//! Like the effects scan this reads syntax, not types, and is a reader of text, not a proof.
//! Test code is left alone: an item under `#[cfg(test)]` or `#[test]`. A binding is where an
//! effect belongs, so what is found inside one is marked as such and judged more gently.
// file-kw: unsafe code randomness hardcoded key static analysis
use std::collections::BTreeSet;
use syn::spanned::Spanned;
use syn::visit::Visit;

/// Crates that hand out random numbers. Reaching one outside a binding is an effect no port
/// stands in front of.
const RANDOM: [&str; 3] = ["rand", "fastrand", "getrandom"];
/// Functions that make a key from bytes. A literal handed straight to one is a key in the
/// source.
const KEY_MAKERS: [&str; 4] = ["from_bytes", "from_slice", "new_from_slice", "from_seed"];
/// The lengths, in bytes, that keys and seeds have.
const KEY_BYTES: [usize; 4] = [16, 24, 32, 64];

/// One thing found. `rule` is `unsafe`, `randomness` or `hard-coded-key`.
#[derive(Debug, Eq, PartialEq)]
pub struct Found {
    pub rule: &'static str,
    pub line: usize,
    /// The item it is in, as `module::Type::function`.
    pub item: String,
    pub what: String,
    pub in_binding: bool,
}

#[derive(Debug, Default)]
pub struct Scanned {
    pub found: Vec<Found>,
    /// The file says `#![forbid(unsafe_code)]`.
    pub forbids_unsafe: bool,
}

fn named(attribute: &syn::Attribute, name: &str) -> bool {
    attribute
        .path()
        .segments
        .last()
        .is_some_and(|segment| segment.ident == name)
}

struct Scan {
    path: Vec<String>,
    bindings: BTreeSet<String>,
    in_binding: bool,
    found: Vec<Found>,
}

impl Scan {
    fn push(&mut self, rule: &'static str, span: proc_macro2::Span, what: String) {
        let line = span.start().line;
        // One line names a crate several times; it is one use.
        if self
            .found
            .iter()
            .any(|known| known.rule == rule && known.line == line && rule == "randomness")
        {
            return;
        }
        self.found.push(Found {
            rule,
            line,
            item: self.path.join("::"),
            what,
            in_binding: self.in_binding,
        });
    }

    fn within<T>(&mut self, name: String, visit: impl FnOnce(&mut Self) -> T) -> T {
        self.path.push(name);
        let out = visit(self);
        self.path.pop();
        out
    }
}

/// How many bytes a literal is, when it is a byte string or an array of fixed length.
fn literal_bytes(expression: &syn::Expr) -> Option<usize> {
    match expression {
        syn::Expr::Reference(reference) => literal_bytes(&reference.expr),
        syn::Expr::Group(group) => literal_bytes(&group.expr),
        syn::Expr::Paren(paren) => literal_bytes(&paren.expr),
        syn::Expr::Lit(syn::ExprLit {
            lit: syn::Lit::ByteStr(bytes),
            ..
        }) => Some(bytes.value().len()),
        syn::Expr::Array(array) => array
            .elems
            .iter()
            .all(|element| matches!(element, syn::Expr::Lit(_)))
            .then_some(array.elems.len()),
        syn::Expr::Repeat(repeat) => match (&*repeat.expr, &*repeat.len) {
            (
                syn::Expr::Lit(_),
                syn::Expr::Lit(syn::ExprLit {
                    lit: syn::Lit::Int(length),
                    ..
                }),
            ) => length.base10_parse().ok(),
            _ => None,
        },
        _ => None,
    }
}

impl<'ast> Visit<'ast> for Scan {
    fn visit_item(&mut self, item: &'ast syn::Item) {
        let attributes: &[syn::Attribute] = match item {
            syn::Item::Fn(item) => &item.attrs,
            syn::Item::Mod(item) => &item.attrs,
            syn::Item::Impl(item) => &item.attrs,
            syn::Item::Trait(item) => &item.attrs,
            syn::Item::Const(item) => &item.attrs,
            syn::Item::Static(item) => &item.attrs,
            syn::Item::Use(item) => &item.attrs,
            syn::Item::Struct(item) => &item.attrs,
            syn::Item::Enum(item) => &item.attrs,
            syn::Item::Macro(item) => &item.attrs,
            _ => &[],
        };
        if crate::effects::test_only(attributes) {
            return;
        }
        syn::visit::visit_item(self, item);
    }

    fn visit_item_mod(&mut self, module: &'ast syn::ItemMod) {
        self.within(module.ident.to_string(), |scan| {
            syn::visit::visit_item_mod(scan, module);
        });
    }

    fn visit_item_fn(&mut self, function: &'ast syn::ItemFn) {
        self.within(function.sig.ident.to_string(), |scan| {
            if function.sig.unsafety.is_some() {
                scan.push("unsafe", function.sig.span(), "an unsafe function".into());
            }
            syn::visit::visit_item_fn(scan, function);
        });
    }

    fn visit_item_trait(&mut self, item: &'ast syn::ItemTrait) {
        self.within(item.ident.to_string(), |scan| {
            if item.unsafety.is_some() {
                scan.push("unsafe", item.ident.span(), "an unsafe trait".into());
            }
            syn::visit::visit_item_trait(scan, item);
        });
    }

    fn visit_item_impl(&mut self, block: &'ast syn::ItemImpl) {
        let name = match &*block.self_ty {
            syn::Type::Path(path) => path
                .path
                .segments
                .last()
                .map(|segment| segment.ident.to_string())
                .unwrap_or_default(),
            _ => String::new(),
        };
        let binding =
            block.attrs.iter().any(|a| named(a, "binding")) || self.bindings.contains(&name);
        let before = self.in_binding;
        self.in_binding = before || binding;
        self.within(name, |scan| {
            if block.unsafety.is_some() {
                scan.push("unsafe", block.impl_token.span(), "an unsafe impl".into());
            }
            syn::visit::visit_item_impl(scan, block);
        });
        self.in_binding = before;
    }

    fn visit_impl_item_fn(&mut self, function: &'ast syn::ImplItemFn) {
        if crate::effects::test_only(&function.attrs) {
            return;
        }
        self.within(function.sig.ident.to_string(), |scan| {
            if function.sig.unsafety.is_some() {
                scan.push("unsafe", function.sig.span(), "an unsafe function".into());
            }
            syn::visit::visit_impl_item_fn(scan, function);
        });
    }

    fn visit_expr_unsafe(&mut self, block: &'ast syn::ExprUnsafe) {
        self.push(
            "unsafe",
            block.unsafe_token.span(),
            "an unsafe block".into(),
        );
        syn::visit::visit_expr_unsafe(self, block);
    }

    fn visit_path(&mut self, path: &'ast syn::Path) {
        if let Some(first) = path.segments.first()
            && path.segments.len() > 1
            && RANDOM.iter().any(|name| first.ident == name)
        {
            let written: Vec<String> = path
                .segments
                .iter()
                .map(|segment| segment.ident.to_string())
                .collect();
            self.push("randomness", first.ident.span(), written.join("::"));
        }
        syn::visit::visit_path(self, path);
    }

    fn visit_item_use(&mut self, item: &'ast syn::ItemUse) {
        let mut tree = &item.tree;
        // `use ::rand::..` and `use rand::..` both start with the crate.
        if let syn::UseTree::Path(path) = tree
            && RANDOM.iter().any(|name| path.ident == name)
        {
            self.push(
                "randomness",
                path.ident.span(),
                format!("use {}", path.ident),
            );
        }
        while let syn::UseTree::Group(group) = tree {
            let Some(first) = group.items.first() else {
                break;
            };
            tree = first;
        }
    }

    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        if let syn::Expr::Path(function) = &*call.func
            && let Some(last) = function.path.segments.last()
            && KEY_MAKERS.iter().any(|name| last.ident == name)
            && let Some(bytes) = call.args.first().and_then(literal_bytes)
            && KEY_BYTES.contains(&bytes)
        {
            self.push(
                "hard-coded-key",
                last.ident.span(),
                format!("{bytes} literal bytes handed to {}", last.ident),
            );
        }
        syn::visit::visit_expr_call(self, call);
    }
}

/// Everything the three rules find in one parsed file.
pub fn scan(file: &syn::File) -> Scanned {
    let bindings = file
        .items
        .iter()
        .filter_map(|item| match item {
            syn::Item::Struct(item) if item.attrs.iter().any(|a| named(a, "binding")) => {
                Some(item.ident.to_string())
            }
            _ => None,
        })
        .collect();
    let mut scan = Scan {
        path: Vec::new(),
        bindings,
        in_binding: false,
        found: Vec::new(),
    };
    scan.visit_file(file);
    let forbids_unsafe = file.attrs.iter().any(|attribute| {
        named(attribute, "forbid")
            && attribute
                .meta
                .require_list()
                .is_ok_and(|list| list.tokens.to_string().contains("unsafe_code"))
    });
    Scanned {
        found: scan.found,
        forbids_unsafe,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(source: &str) -> Vec<(&'static str, usize, String, bool)> {
        let file = syn::parse_file(source).unwrap();
        scan(&file)
            .found
            .into_iter()
            .map(|found| (found.rule, found.line, found.item, found.in_binding))
            .collect()
    }

    #[test]
    fn unsafe_is_counted_outside_test_code_and_marked_inside_a_binding() {
        let source = r#"#![forbid(unsafe_code)]
fn plain() { let _ = unsafe { read() }; }
unsafe fn raw() {}
unsafe impl Send for Thing {}
unsafe trait Mark {}
#[binding]
impl Port for Disk { fn read(&self) { unsafe { go() } } }
#[binding(port = "files")]
struct Vault;
impl Vault { fn open(&self) { unsafe { go() } } }
mod inner { pub fn deep() { unsafe { go() } } }
#[cfg(test)]
mod tests { fn t() { unsafe { go() } } }
#[test]
fn checked() { unsafe { go() } }
"#;
        assert_eq!(
            found(source),
            [
                ("unsafe", 2, "plain".to_owned(), false),
                ("unsafe", 3, "raw".to_owned(), false),
                ("unsafe", 4, "Thing".to_owned(), false),
                ("unsafe", 5, "Mark".to_owned(), false),
                ("unsafe", 7, "Disk::read".to_owned(), true),
                ("unsafe", 10, "Vault::open".to_owned(), true),
                ("unsafe", 11, "inner::deep".to_owned(), false),
            ]
        );
        assert!(scan(&syn::parse_file(source).unwrap()).forbids_unsafe);
        assert!(!scan(&syn::parse_file("fn a() {}").unwrap()).forbids_unsafe);
    }

    #[test]
    fn a_random_number_taken_with_no_port_is_found_once_a_line() {
        let source = r#"use rand::Rng;
fn roll() -> u8 { rand::random::<u8>() + rand::random::<u8>() }
fn quick() -> u32 { fastrand::u32(..) }
fn brand() { let rand = 1; let _ = operand::thing(rand); }
#[binding]
impl Dice for Real { fn roll(&self) -> u8 { rand::random() } }
#[cfg(test)]
mod tests { fn t() { let _ = rand::random::<u8>(); } }
"#;
        assert_eq!(
            found(source),
            [
                ("randomness", 1, String::new(), false),
                ("randomness", 2, "roll".to_owned(), false),
                ("randomness", 3, "quick".to_owned(), false),
                ("randomness", 6, "Real::roll".to_owned(), true),
            ]
        );
    }

    #[test]
    fn literal_bytes_of_a_key_s_length_handed_to_a_key_constructor_are_found() {
        let source = r#"fn keys() {
    let a = Key::from_bytes(b"0123456789abcdef0123456789abcdef");
    let b = SigningKey::from_bytes(&[7u8; 32]);
    let c = Cipher::new_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]);
    let d = Key::from_bytes(&loaded);
    let e = Name::from_bytes(b"short");
    let f = other(b"0123456789abcdef0123456789abcdef");
}
"#;
        let rules: Vec<(&str, usize)> = found(source)
            .into_iter()
            .map(|(rule, line, _, _)| (rule, line))
            .collect();
        assert_eq!(
            rules,
            [
                ("hard-coded-key", 2),
                ("hard-coded-key", 3),
                ("hard-coded-key", 4)
            ]
        );
    }
}
