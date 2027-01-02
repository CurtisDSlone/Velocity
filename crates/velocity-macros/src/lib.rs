//! Velocity's compile-time weaving. The attributes here turn an ordinary Rust component into one
//! whose transitions run through a `TransitionMonitor`, and emit the descriptors that build
//! tooling and the composition root read. There is no reflection and no runtime container.
//!
//! ```ignore
//! #[velocity::component(id = "ReleaseService")]
//! struct ReleaseService<S> {
//!     #[port("crypto.signer")]
//!     signer: S,
//! }
//!
//! #[velocity::component]
//! impl<S: Signer> ReleaseService<S> {
//!     #[transition(
//!         id = "release.sign.v1",
//!         port = "crypto.signer",
//!         policy = "release.sign",
//!         capability = "crypto.sign"
//!     )]
//!     fn sign_release(&self, artifact: &str) -> Result<String, String> {
//!         self.signer.sign(artifact)
//!     }
//! }
//! ```
//!
//! The woven `sign_release` takes two extra leading arguments and returns the monitor's receipt:
//!
//! ```ignore
//! fn sign_release(
//!     &self,
//!     monitor: &mut impl velocity::TransitionMonitor,
//!     invocation: &velocity::Invocation,
//!     artifact: &str,
//! ) -> Result<velocity::TransitionReceipt<String>, velocity::TransitionError>
//! ```
//!
//! The original body becomes the join point. It does not run unless the monitor allows it.
//!
//! Generated code refers to the `velocity` crate by that name, so depend on it directly.
// file-kw: proc macro derive annotation aspect weaving code generation

use proc_macro::TokenStream;
use proc_macro2::{Span, TokenStream as TokenStream2};
use quote::{ToTokens, format_ident, quote};
use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};
use syn::parse::Parser;
use syn::punctuated::Punctuated;
use syn::{
    Attribute, Error, Expr, FnArg, GenericArgument, ImplItem, ImplItemFn, Item, ItemImpl,
    ItemStruct, ItemTrait, Lit, LitStr, MetaNameValue, Pat, PathArguments, ReturnType, Token,
    TraitItem, Type, parse_macro_input, parse_quote,
};

/// Declares a finite state enum. State names are checked as Rust unit variants.
#[proc_macro_attribute]
pub fn state(attribute: TokenStream, item: TokenStream) -> TokenStream {
    let item = parse_macro_input!(item as syn::ItemEnum);
    state_enum(attribute.into(), item)
        .unwrap_or_else(Error::into_compile_error)
        .into()
}

fn variant(expr: &Expr) -> syn::Result<&syn::Ident> {
    if let Expr::Path(path) = expr
        && let Some(id) = path.path.get_ident()
    {
        return Ok(id);
    }
    Err(Error::new_spanned(expr, "expected a bare state variant"))
}
fn variants(expr: &Expr) -> syn::Result<Vec<&syn::Ident>> {
    let Expr::Array(list) = expr else {
        return Err(Error::new_spanned(
            expr,
            "expected an array of state variants",
        ));
    };
    list.elems.iter().map(variant).collect()
}
fn state_enum(attribute: TokenStream2, item: syn::ItemEnum) -> syn::Result<TokenStream2> {
    let name = &item.ident;
    let args = Args::parse(
        attribute,
        "state",
        &["initial", "terminal"],
        &["initial", "terminal"],
    )?;
    let initial = variant(args.required("initial", "state", name.span())?)?;
    let terminal = args
        .optional("terminal")
        .map(variants)
        .transpose()?
        .unwrap_or_default();
    if !item.generics.params.is_empty()
        || item
            .variants
            .iter()
            .any(|v| !matches!(v.fields, syn::Fields::Unit))
    {
        return Err(Error::new_spanned(
            &item,
            "a state enum requires unit variants and no generics",
        ));
    }
    let states: Vec<_> = item.variants.iter().map(|v| &v.ident).collect();
    Ok(quote! {
        #item
        impl ::velocity::State for #name{
            fn name(&self)->&'static str{match self{#(Self::#states=>stringify!(#states)),*}}
            fn contract(rules:Vec<::velocity::Rule>)->::velocity::Contract{
                ::velocity::Contract{
                    states:vec![#(Self::#states.name().into()),*],
                    initial:Self::#initial.name().into(),
                    terminal:vec![#(Self::#terminal.name().into()),*],
                    rules,
                }
            }
        }
    })
}

/// Declares a component.
///
/// On a struct, `#[component(id = "...")]` records the component ID (the struct name when `id`
/// is omitted) and the ports named by `#[port("...")]` on its fields. It adds the associated
/// constants `VELOCITY_COMPONENT_ID` and `VELOCITY_PORTS`.
///
/// On the struct's inherent impl block, `#[component]` weaves every method marked
/// `#[transition(...)]` through the monitor and adds `VELOCITY_TRANSITIONS` and
/// `velocity_component()`. Use one such impl block per component.
#[proc_macro_attribute]
pub fn component(attribute: TokenStream, item: TokenStream) -> TokenStream {
    let item = parse_macro_input!(item as Item);
    let expanded = match item {
        Item::Struct(item) => component_struct(attribute.into(), item),
        Item::Impl(item) => component_impl(attribute.into(), item),
        other => Err(Error::new_spanned(
            other,
            "#[component] goes on a struct or on its inherent impl block",
        )),
    };
    expanded.unwrap_or_else(Error::into_compile_error).into()
}

/// Marks a method as a governed transition. It only has meaning inside an impl block marked
/// `#[component]`, which consumes it; see the crate documentation for the woven signature.
///
/// Required keys: `id` and `port`. `policy` and `capability` default to the ID without its
/// version. Each is a string literal or a constant of type `&'static str`, so a name is declared once. The method must return
/// `Result<Output, Error>` where `Output` is serializable and `Error` converts into
/// `velocity::PortFailure`. Its parameters are recorded by name as the transition input, so each
/// must be a plain `name: Type` whose type is serializable.
#[proc_macro_attribute]
pub fn transition(_attribute: TokenStream, item: TokenStream) -> TokenStream {
    let item = TokenStream2::from(item);
    Error::new_spanned(
        item,
        "#[transition] must be on a method inside an impl block marked #[velocity::component]",
    )
    .into_compile_error()
    .into()
}

/// Declares an implementation that can be bound to a component port. It goes in two places:
/// with arguments on the struct, and bare on the impl block of the port trait.
///
/// ```ignore
/// #[binding(port = "mail.out", mode = "production")]
/// struct SmtpMail;
///
/// #[binding]
/// impl Mail for SmtpMail {
///     fn send(&self, to: &str) -> Result<String, String> { ... }
/// }
/// ```
///
/// On the impl block it makes every method that takes `self` check that the monitor is running a transition on
/// this port, so the port cannot be used around the monitor. A struct whose impl block is not
/// marked does not compile.
///
/// `#[binding(port = "...", mode = "...")]` on a struct adds
/// `velocity_binding(component) -> BindingDescriptor`. `mode` is one of `production`, `fake`,
/// `known-vector`, `replay` or `fault-injecting`.
///
/// The descriptor records the crate that declares the struct. When the struct adapts a
/// third-party crate, name that crate with `crate_name` and `crate_version`. Optional keys:
/// `features` (default empty), `dispatch` (`static`), `lifecycle` (`transient`) and
/// `thread_safety` (`send-sync`).
#[proc_macro_attribute]
pub fn binding(attribute: TokenStream, item: TokenStream) -> TokenStream {
    let expanded = match parse_macro_input!(item as Item) {
        Item::Struct(item) => binding_struct(attribute.into(), item),
        Item::Impl(item) => binding_impl(attribute.into(), item),
        other => Err(Error::new_spanned(
            other,
            "#[binding] goes on a struct, and on the impl block of its port trait",
        )),
    };
    expanded.unwrap_or_else(Error::into_compile_error).into()
}

/// Generates a replay binding for a port trait.
///
/// ```ignore
/// #[velocity::replay(port = PORT)]
/// pub trait Web {
///     fn get(&self, url: &str) -> Result<String, String>;
/// }
///
/// let web = ReplayWeb::new()
///     .on_get("https://example.test/a", Ok("first".into()))
///     .on_get("https://example.test/b", Err("refused".into()));
/// ```
///
/// The trait is left as written. Beside it comes `Replay<Trait>`, a binding in `replay` mode with
/// one `on_<method>` per port method. Each records one expected call, in order: the arguments
/// the call must carry and the answer to hand back. A call that is not the next one recorded is
/// a divergence. A method that returns `Result<_, E>` then returns `Err`, which needs
/// `E: From<String>`; any other method panics.
///
/// Arguments are compared as JSON, so each must be serializable. Mark one that is not, or that a
/// test should not pin, with `#[replay(skip)]`. An answer must be `Send + 'static`. Give the
/// binding another name with `name = "..."`.
/// `mail.send.v1` without its version, as `velocity::transition_stem` gives it.
fn transition_stem(id: &str) -> String {
    match id.rsplit_once('.') {
        Some((stem, version))
            if version.len() > 1
                && version.starts_with('v')
                && version[1..].bytes().all(|byte| byte.is_ascii_digit()) =>
        {
            stem.to_owned()
        }
        _ => id.to_owned(),
    }
}

/// A test that is handed a monitor and a session. Write the parameters you want, in any order:
///
/// ```ignore
/// #[velocity::test]
/// fn a_letter_is_sent(monitor: &mut LocalTransitionMonitor, session: &mut Session) {
///     let invocation = session.invocation(monitor, "send");
///     ...
/// }
/// ```
///
/// The monitor is built from `crate::composition::composition()` and the policy files in
/// `velocity/policies/`; `composition = <expression>` and `policies = <expression>` name
/// others. The session
/// has the test's name as its fixed ID. An `async fn` keeps the runtime's own test attribute
/// below this one, for example `#[tokio::test]`.
#[proc_macro_attribute]
pub fn test(attribute: TokenStream, item: TokenStream) -> TokenStream {
    let function = parse_macro_input!(item as syn::ItemFn);
    injected_test(attribute.into(), function)
        .unwrap_or_else(Error::into_compile_error)
        .into()
}

fn injected_test(attribute: TokenStream2, mut function: syn::ItemFn) -> syn::Result<TokenStream2> {
    let args = Args::parse(
        attribute,
        "test",
        &["composition", "policies"],
        &["composition", "policies"],
    )?;
    let policies: Expr = match args.optional("policies") {
        Some(policies) => policies.clone(),
        None => syn::parse_quote!(::velocity::policies!()),
    };
    let composition: Expr = match args.optional("composition") {
        Some(composition) => composition.clone(),
        None => syn::parse_quote!(crate::composition::composition()),
    };
    let name = function.sig.ident.to_string();
    let (mut bindings, mut monitor, mut session) = (Vec::new(), false, false);
    for input in std::mem::take(&mut function.sig.inputs) {
        let FnArg::Typed(input) = &input else {
            return Err(Error::new_spanned(input, "a test has no `self`"));
        };
        // The type decides what is handed over, whether it is taken by reference or by value.
        let inner = match &*input.ty {
            Type::Reference(reference) => &*reference.elem,
            other => other,
        };
        let named = match inner {
            Type::Path(path) => path
                .path
                .segments
                .last()
                .map(|segment| segment.ident.to_string()),
            _ => None,
        };
        let (source, seen) = match named.as_deref() {
            Some("LocalTransitionMonitor") => (quote!(__velocity_monitor), &mut monitor),
            Some("Session") => (quote!(__velocity_session), &mut session),
            _ => {
                return Err(Error::new_spanned(
                    &input.ty,
                    "#[velocity::test] hands over a `LocalTransitionMonitor` and a `Session`; \
                     build anything else in the test",
                ));
            }
        };
        if std::mem::replace(seen, true) {
            return Err(Error::new_spanned(&input.ty, "this is handed over once"));
        }
        let (pattern, ty) = (&input.pat, &input.ty);
        bindings.push(match &*input.ty {
            Type::Reference(_) => quote!(let #pattern: #ty = &mut #source;),
            _ => quote!(let #pattern: #ty = #source;),
        });
    }
    let monitor = monitor.then(|| {
        quote! {
            #[allow(unused_mut)]
            let mut __velocity_monitor =
                ::velocity::LocalTransitionMonitor::new(&#composition, #policies)
                    .expect("valid composition and policies");
        }
    });
    let session = session.then(|| {
        quote! {
            #[allow(unused_mut)]
            let mut __velocity_session = ::velocity::Session::new(#name, "test");
        }
    });
    // A runtime's own attribute, such as `#[tokio::test]`, makes the function a test itself.
    let marked = function.attrs.iter().any(|attribute| {
        attribute
            .path()
            .segments
            .last()
            .is_some_and(|s| s.ident == "test")
    });
    if function.sig.asyncness.is_some() && !marked {
        return Err(Error::new_spanned(
            &function.sig,
            "an async test needs its runtime's test attribute below #[velocity::test], \
             for example #[tokio::test]",
        ));
    }
    let marker = (!marked).then(|| quote!(#[::core::prelude::v1::test]));
    let statements = &function.block.stmts;
    let (attributes, visibility, signature) = (&function.attrs, &function.vis, &function.sig);
    Ok(quote! {
        #marker
        #(#attributes)*
        #visibility #signature {
            #monitor
            #session
            #(#bindings)*
            #(#statements)*
        }
    })
}

/// Marks the function that builds the composition `cargo velocity check` tracks. The function
/// is left as written. Beside it goes a test named `velocity_composition`, which fails when
/// the composition is not valid and hands it to `cargo velocity` when asked, so the application
/// needs no `--composition` flag and `check` builds only the test binary. Name the package in
/// `Velocity.toml` with `[composition] package = "..."`.
#[proc_macro_attribute]
pub fn composition(attribute: TokenStream, item: TokenStream) -> TokenStream {
    let function = parse_macro_input!(item as syn::ItemFn);
    let attribute = TokenStream2::from(attribute);
    let problem = if !attribute.is_empty() {
        Some(Error::new_spanned(
            &attribute,
            "#[composition] takes no arguments",
        ))
    } else if !function.sig.inputs.is_empty() || !function.sig.generics.params.is_empty() {
        Some(Error::new_spanned(
            &function.sig,
            "#[composition] goes on a function with no parameters that returns the composition",
        ))
    } else {
        None
    };
    if let Some(problem) = problem {
        return problem.into_compile_error().into();
    }
    let name = &function.sig.ident;
    quote! {
        #function

        #[cfg(test)]
        #[test]
        fn velocity_composition() {
            ::velocity::describe_composition(&#name());
        }
    }
    .into()
}

#[proc_macro_attribute]
pub fn replay(attribute: TokenStream, item: TokenStream) -> TokenStream {
    let item = parse_macro_input!(item as ItemTrait);
    replay_binding(attribute.into(), item)
        .unwrap_or_else(Error::into_compile_error)
        .into()
}

fn replay_binding(attribute: TokenStream2, mut item: ItemTrait) -> syn::Result<TokenStream2> {
    let args = Args::parse(attribute, "replay", &["port", "name"], &["port"])?;
    let port = args.required("port", "replay", Span::call_site())?;
    let port_trait = item.ident.clone();
    let name = args.text("name").map_or_else(
        || format_ident!("Replay{}", port_trait),
        |name| format_ident!("{}", name.value()),
    );
    if !item.generics.params.is_empty() {
        return Err(Error::new_spanned(
            &item.generics,
            "#[replay] cannot generate a binding for a generic trait; write this one by hand",
        ));
    }
    let mut builders = Vec::new();
    let mut methods = Vec::new();
    for member in &mut item.items {
        let TraitItem::Fn(method) = member else {
            return Err(Error::new_spanned(
                member,
                "#[replay] generates port methods only; write this binding by hand",
            ));
        };
        // A provided method runs as written, on top of the recorded ones.
        if method.default.is_some() {
            continue;
        }
        if method.sig.receiver().is_none() {
            return Err(Error::new_spanned(
                &method.sig,
                "#[replay] needs every required method to take `self`",
            ));
        }
        if method.sig.generics.type_params().next().is_some() {
            return Err(Error::new_spanned(
                &method.sig.generics,
                "#[replay] cannot record a method with type parameters; write this binding by hand",
            ));
        }
        let mut recorded = Vec::new();
        let mut recorded_inputs = Vec::new();
        let mut skipped = Vec::new();
        for input in &mut method.sig.inputs {
            let FnArg::Typed(typed) = input else { continue };
            let before = typed.attrs.len();
            typed
                .attrs
                .retain(|attribute| !is_attribute(attribute, "replay"));
            let skip = typed.attrs.len() != before;
            let Pat::Ident(pattern) = &*typed.pat else {
                return Err(Error::new_spanned(
                    &typed.pat,
                    "#[replay] needs each parameter to be a plain `name: Type`",
                ));
            };
            if skip {
                skipped.push(pattern.ident.clone());
            } else {
                recorded.push(pattern.ident.clone());
                recorded_inputs.push(typed.clone());
            }
        }
        let ident = &method.sig.ident;
        let label = ident.to_string();
        let answer: Type = match &method.sig.output {
            ReturnType::Type(_, answer) => (**answer).clone(),
            ReturnType::Default => parse_quote!(()),
        };
        let diverged = if result_output(&answer).is_some() {
            quote!(::core::result::Result::Err(::core::convert::From::from(
                divergence
            )))
        } else {
            quote!(::core::panic!("{}", divergence))
        };
        let names = recorded.iter().map(ToString::to_string);
        let arguments = quote! {
            ::velocity::ReplayArguments::new()#(.with(#names, &#recorded))*.finish()
        };
        let builder = format_ident!("on_{}", ident);
        let builder_doc = format!(
            "Records the next expected call: `{label}` with these arguments, and its answer."
        );
        builders.push(quote! {
            #[doc = #builder_doc]
            #[must_use]
            #[allow(clippy::too_many_arguments)]
            pub fn #builder(self, #(#recorded_inputs,)* answer: #answer) -> Self {
                let arguments = #arguments;
                self.tape.record(#label, arguments, answer);
                self
            }
        });
        let signature = &method.sig;
        methods.push(quote! {
            #signature {
                #(let _ = &#skipped;)*
                let arguments = #arguments;
                match self.tape.play::<#answer>(#label, &arguments) {
                    ::core::result::Result::Ok(answer) => answer,
                    ::core::result::Result::Err(divergence) => #diverged,
                }
            }
        });
    }
    let visibility = &item.vis;
    let doc = format!(
        "The replay binding of [`{port_trait}`], generated by `#[velocity::replay]`: it hands back recorded answers in order and refuses any other call."
    );
    Ok(quote! {
        #item

        #[doc = #doc]
        #[::velocity::binding(port = #port, mode = "replay")]
        #[derive(Debug, Default)]
        #visibility struct #name {
            tape: ::velocity::Tape,
        }

        #[allow(dead_code)]
        impl #name {
            /// A replay with nothing recorded.
            pub fn new() -> Self {
                Self::default()
            }

            /// How many recorded calls have not been asked for yet.
            pub fn remaining(&self) -> usize {
                self.tape.remaining()
            }

            #(#builders)*
        }

        #[::velocity::binding]
        impl #port_trait for #name {
            #(#methods)*
        }
    })
}

/// Generates a fake binding from a port trait: `Fake<Trait>`, which answers each method with a
/// closure the test supplies.
///
/// ```ignore
/// #[velocity::fake(port = PORT)]
/// pub trait Clock {
///     fn now(&self) -> Result<u64, String>;
///     async fn sleep(&self, seconds: u64) -> Result<(), String>;
/// }
///
/// let clock = FakeClock::new()
///     .on_now(|| Ok(42))
///     .on_sleep(|_seconds| Box::pin(async { Ok(()) }));
/// ```
///
/// The trait is left as written. Each required method gets one `on_<method>` taking a closure
/// with the method's own parameters. For an `async` method the closure returns a boxed future,
/// so the answer can await and borrow the arguments while it does. A method with no answer set
/// returns `Err` when it returns `Result<_, E>` (so `E: From<String>`) and panics otherwise.
///
/// `name = "..."` names the struct and `mode = "..."` sets the binding mode (default `fake`).
/// The closures are not `Send`, so the fake is for single-threaded tests. Generic traits and
/// methods with generic parameters are not supported.
#[proc_macro_attribute]
pub fn fake(attribute: TokenStream, item: TokenStream) -> TokenStream {
    let item = parse_macro_input!(item as ItemTrait);
    fake_binding(attribute.into(), item)
        .unwrap_or_else(Error::into_compile_error)
        .into()
}

/// Gives every elided lifetime in a parameter type the one name `'velocity`, so the type can be
/// written in a closure signature whose future borrows the arguments.
struct Named;

impl syn::visit_mut::VisitMut for Named {
    fn visit_type_reference_mut(&mut self, reference: &mut syn::TypeReference) {
        if reference.lifetime.is_none() {
            reference.lifetime = Some(parse_quote!('velocity));
        }
        syn::visit_mut::visit_type_reference_mut(self, reference);
    }

    fn visit_lifetime_mut(&mut self, lifetime: &mut syn::Lifetime) {
        if lifetime.ident == "_" {
            *lifetime = parse_quote!('velocity);
        }
    }
}

fn fake_binding(attribute: TokenStream2, item: ItemTrait) -> syn::Result<TokenStream2> {
    let args = Args::parse(attribute, "fake", &["port", "name", "mode"], &["port"])?;
    let port = args.required("port", "fake", Span::call_site())?;
    let mode = args
        .text("mode")
        .cloned()
        .unwrap_or_else(|| LitStr::new("fake", Span::call_site()));
    let port_trait = item.ident.clone();
    let name = args.text("name").map_or_else(
        || format_ident!("Fake{}", port_trait),
        |name| format_ident!("{}", name.value()),
    );
    if !item.generics.params.is_empty() {
        return Err(Error::new_spanned(
            &item.generics,
            "#[fake] cannot generate a binding for a generic trait; write this one by hand",
        ));
    }
    let mut fields = Vec::new();
    let mut builders = Vec::new();
    let mut methods = Vec::new();
    for member in &item.items {
        let TraitItem::Fn(method) = member else {
            return Err(Error::new_spanned(
                member,
                "#[fake] generates port methods only; write this binding by hand",
            ));
        };
        // A provided method runs as written, on top of the answered ones.
        if method.default.is_some() {
            continue;
        }
        if method.sig.receiver().is_none() {
            return Err(Error::new_spanned(
                &method.sig,
                "#[fake] needs every required method to take `self`",
            ));
        }
        if !method.sig.generics.params.is_empty() {
            return Err(Error::new_spanned(
                &method.sig.generics,
                "#[fake] cannot answer a method with generic parameters; write this binding by hand",
            ));
        }
        let mut names = Vec::new();
        let mut types = Vec::new();
        for input in &method.sig.inputs {
            let FnArg::Typed(typed) = input else { continue };
            let Pat::Ident(pattern) = &*typed.pat else {
                return Err(Error::new_spanned(
                    &typed.pat,
                    "#[fake] needs each parameter to be a plain `name: Type`",
                ));
            };
            names.push(pattern.ident.clone());
            types.push((*typed.ty).clone());
        }
        let ident = &method.sig.ident;
        let answer: Type = match &method.sig.output {
            ReturnType::Type(_, answer) => (**answer).clone(),
            ReturnType::Default => parse_quote!(()),
        };
        let missing = format!(
            "{name}::{ident} was called but no answer was set; give it one with on_{ident}"
        );
        let unanswered = if result_output(&answer).is_some() {
            quote!(::core::result::Result::Err(::core::convert::From::from(
                ::std::string::String::from(#missing)
            )))
        } else {
            quote!(::core::panic!("{}", #missing))
        };
        let signature = &method.sig;
        let builder = format_ident!("on_{}", ident);
        let closure = if method.sig.asyncness.is_some() {
            for ty in &mut types {
                syn::visit_mut::VisitMut::visit_type_mut(&mut Named, ty);
            }
            quote! {
                for<'velocity> ::core::ops::FnMut(#(#types),*) -> ::core::pin::Pin<
                    ::std::boxed::Box<dyn ::core::future::Future<Output = #answer> + 'velocity>,
                >
            }
        } else {
            quote!(::core::ops::FnMut(#(#types),*) -> #answer)
        };
        let builder_doc = if method.sig.asyncness.is_some() {
            format!(
                "Sets how `{ident}` answers. The closure returns a boxed future: `Box::pin(async move {{ ... }})`."
            )
        } else {
            format!("Sets how `{ident}` answers.")
        };
        fields.push(quote! {
            #ident: ::core::cell::RefCell<
                ::core::option::Option<::std::boxed::Box<dyn #closure>>,
            >
        });
        builders.push(quote! {
            #[doc = #builder_doc]
            #[must_use]
            #[allow(clippy::type_complexity)]
            pub fn #builder(self, answer: impl #closure + 'static) -> Self {
                *self.#ident.borrow_mut() =
                    ::core::option::Option::Some(::std::boxed::Box::new(answer));
                self
            }
        });
        // The closure is borrowed only while it is called, so an answer that awaits does not
        // hold it.
        let asked = quote! {
            let asked = self
                .#ident
                .borrow_mut()
                .as_mut()
                .map(|answer| answer(#(#names),*));
        };
        methods.push(if method.sig.asyncness.is_some() {
            quote! {
                #signature {
                    #asked
                    match asked {
                        ::core::option::Option::Some(answer) => answer.await,
                        ::core::option::Option::None => #unanswered,
                    }
                }
            }
        } else {
            quote! {
                #signature {
                    #asked
                    match asked {
                        ::core::option::Option::Some(answer) => answer,
                        ::core::option::Option::None => #unanswered,
                    }
                }
            }
        });
    }
    let visibility = &item.vis;
    let label = name.to_string();
    let doc = format!(
        "The fake binding of [`{port_trait}`], generated by `#[velocity::fake]`: each method answers with the closure a test gave it."
    );
    Ok(quote! {
        #item

        #[doc = #doc]
        #[::velocity::binding(port = #port, mode = #mode, thread_safety = "local")]
        #[derive(Default)]
        #[allow(clippy::type_complexity)]
        #visibility struct #name {
            #(#fields,)*
        }

        impl ::core::fmt::Debug for #name {
            fn fmt(&self, formatter: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                formatter.write_str(#label)
            }
        }

        #[allow(dead_code)]
        impl #name {
            /// A fake with no answers set.
            pub fn new() -> Self {
                Self::default()
            }

            #(#builders)*
        }

        #[::velocity::binding]
        impl #port_trait for #name {
            #(#methods)*
        }
    })
}

/// `#[binding]` on `impl PortTrait for Implementation`: every method that takes `self` first
/// checks that the monitor opened the port.
/// A binding is where effects belong, so an application that forbids direct effects with
/// Clippy's `disallowed-*` lists does not have to exempt each binding by hand. An exemption
/// written by hand anywhere else is what `cargo velocity check` reports.
fn effects_belong_here() -> TokenStream2 {
    quote! {
        #[allow(clippy::disallowed_methods, clippy::disallowed_types, clippy::disallowed_macros)]
    }
}

fn binding_impl(attribute: TokenStream2, mut item: ItemImpl) -> syn::Result<TokenStream2> {
    if !attribute.is_empty() {
        return Err(Error::new_spanned(
            attribute,
            "#[binding] takes no arguments on an impl block; put them on the struct",
        ));
    }
    let self_ty = &item.self_ty;
    let plain = |tokens: TokenStream2| tokens.to_string().replace(' ', "");
    // Usually the impl of the port trait. An implementation used by its own methods, with no
    // trait between it and the component, marks its inherent impl block instead.
    let owner = match &item.trait_ {
        Some((_, port_trait, _)) => format!(
            "<{} as {}>",
            plain(self_ty.to_token_stream()),
            plain(port_trait.to_token_stream())
        ),
        None => plain(self_ty.to_token_stream()),
    };
    for member in &mut item.items {
        let ImplItem::Fn(method) = member else {
            continue;
        };
        // A function with no receiver, such as a constructor, has no implementation to use.
        if method.sig.receiver().is_none() {
            continue;
        }
        let name = format!("{owner}::{}", method.sig.ident);
        if method.sig.asyncness.is_some() {
            let body = &method.block;
            method.block = parse_quote!({
                ::velocity::guarded_binding::<Self, _>(#name, async move #body).await
            });
            continue;
        }
        method.block.stmts.insert(
            0,
            parse_quote! {
                ::velocity::binding_entered::<Self>(#name);
            },
        );
    }
    let (impl_generics, _, where_clause) = item.generics.split_for_impl();
    let exempt = effects_belong_here();
    Ok(quote! {
        #exempt
        #item

        impl #impl_generics ::velocity::Guarded for #self_ty #where_clause {}
    })
}

/// Every policy in the application's policy directory, as a `Vec<velocity::Policy>`.
///
/// `velocity::policies!()` reads `velocity/policies/` beside the crate's `Cargo.toml` when the
/// crate compiles and embeds each `.yaml` or `.yml` file, in name order. Pass another directory,
/// relative to the manifest, as a string literal. A file that is not a policy is a compile
/// error that names the file and says what is wrong with it.
///
/// Adding or removing a file does not by itself rebuild the crate. Give the crate a build
/// script that prints `cargo:rerun-if-changed=velocity/policies`.
#[proc_macro]
pub fn policies(input: TokenStream) -> TokenStream {
    policy_files(input.into())
        .unwrap_or_else(Error::into_compile_error)
        .into()
}

fn policy_files(input: TokenStream2) -> syn::Result<TokenStream2> {
    let relative = if input.is_empty() {
        "velocity/policies".to_owned()
    } else {
        syn::parse2::<LitStr>(input)?.value()
    };
    let manifest = std::env::var("CARGO_MANIFEST_DIR").map_err(|_| {
        Error::new(
            Span::call_site(),
            "policies! needs cargo: CARGO_MANIFEST_DIR is not set",
        )
    })?;
    policies_in(std::path::Path::new(&manifest), &relative)
}

/// The policy files of one directory, given relative to the manifest's, as the list they make.
fn policies_in(manifest: &std::path::Path, relative: &str) -> syn::Result<TokenStream2> {
    let fail = |message: String| Error::new(Span::call_site(), message);
    let directory = manifest.join(relative);
    let entries = std::fs::read_dir(&directory).map_err(|error| {
        fail(format!(
            "policies! cannot read {}: {error}",
            directory.display()
        ))
    })?;
    let mut files = Vec::new();
    for entry in entries {
        let path = entry.map_err(|error| fail(error.to_string()))?.path();
        let yaml = matches!(
            path.extension().and_then(|extension| extension.to_str()),
            Some("yaml" | "yml")
        );
        if yaml && path.is_file() {
            files.push(path);
        }
    }
    files.sort();
    let mut entries = Vec::new();
    let mut wrong: Option<Error> = None;
    for path in &files {
        let name = path
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        let absolute = path.to_string_lossy().into_owned();
        if let Some(error) = broken_policy(path) {
            let error = fail(format!(
                "policy file {relative}/{name} does not compile: {error}"
            ));
            match &mut wrong {
                Some(all) => all.combine(error),
                None => wrong = Some(error),
            }
        }
        // `include_str!` makes cargo rebuild the crate when a policy file's content changes.
        entries.push(quote!((#name, include_str!(#absolute))));
    }
    if let Some(wrong) = wrong {
        return Err(wrong);
    }
    Ok(quote!(::velocity::load_policies(&[#(#entries),*])))
}

/// What is wrong with a policy file, if something is, the first time it is asked about.
///
/// Every `#[velocity::test]` that names no policies expands `policies!()`, so one crate asks
/// about the same files many times. A file is parsed once for each content it has had, and its
/// error is given once: one mistake is one compile error, not one for each test.
fn broken_policy(path: &std::path::Path) -> Option<String> {
    static SEEN: Mutex<BTreeMap<std::path::PathBuf, String>> = Mutex::new(BTreeMap::new());
    let source = match std::fs::read_to_string(path) {
        Ok(source) => source,
        Err(error) => return Some(error.to_string()),
    };
    let mut seen = SEEN.lock().unwrap_or_else(PoisonError::into_inner);
    if seen.get(path) == Some(&source) {
        return None;
    }
    let error = velocity_contract::policy::compile_policy_yaml(&source).err();
    seen.insert(path.to_owned(), source);
    error
}

/// `key = value` attribute arguments, checked against the keys an attribute accepts. A value is
/// a string literal. For the keys listed as `names` it may instead be a constant expression of
/// type `&'static str`, such as `web::PORT`, so that a name is declared once and a misspelt one
/// is a compile error.
struct Args {
    values: BTreeMap<String, Expr>,
}

/// The string literal an expression is, if it is one.
fn literal(expr: &Expr) -> Option<&LitStr> {
    match expr {
        Expr::Lit(syn::ExprLit {
            lit: Lit::Str(value),
            ..
        }) => Some(value),
        _ => None,
    }
}

/// A value as text for messages and documentation: the string itself, or the expression.
fn shown(expr: &Expr) -> String {
    literal(expr).map_or_else(
        || expr.to_token_stream().to_string().replace(' ', ""),
        LitStr::value,
    )
}

impl Args {
    fn parse(
        tokens: TokenStream2,
        attribute: &str,
        allowed: &[&str],
        names: &[&str],
    ) -> syn::Result<Self> {
        let pairs = Punctuated::<MetaNameValue, Token![,]>::parse_terminated.parse2(tokens)?;
        let mut values = BTreeMap::new();
        for pair in pairs {
            let key = pair
                .path
                .get_ident()
                .map(ToString::to_string)
                .unwrap_or_default();
            if !allowed.contains(&key.as_str()) {
                return Err(Error::new_spanned(
                    &pair.path,
                    format!(
                        "unknown #[{attribute}] key; expected one of: {}",
                        allowed.join(", ")
                    ),
                ));
            }
            match literal(&pair.value) {
                Some(value) if value.value().is_empty() => {
                    return Err(Error::new_spanned(
                        value,
                        format!("`{key}` must not be empty"),
                    ));
                }
                Some(_) => (),
                None if names.contains(&key.as_str()) => (),
                None => {
                    return Err(Error::new_spanned(
                        &pair.value,
                        format!("`{key}` must be a string literal"),
                    ));
                }
            }
            if values.insert(key.clone(), pair.value.clone()).is_some() {
                return Err(Error::new_spanned(
                    &pair.path,
                    format!("`{key}` is given more than once"),
                ));
            }
        }
        Ok(Self { values })
    }

    fn optional(&self, key: &str) -> Option<&Expr> {
        self.values.get(key)
    }

    /// The value of a key that only takes a string literal.
    fn text(&self, key: &str) -> Option<&LitStr> {
        self.optional(key).and_then(literal)
    }

    fn required(&self, key: &str, attribute: &str, span: Span) -> syn::Result<&Expr> {
        self.optional(key)
            .ok_or_else(|| Error::new(span, format!("#[{attribute}] is missing `{key} = \"...\"`")))
    }

    /// Maps a string option onto an enum variant of the `velocity` crate.
    fn variant(
        &self,
        key: &str,
        default: &str,
        variants: &[(&str, &str)],
    ) -> syn::Result<proc_macro2::Ident> {
        let chosen = self.text(key);
        let text = chosen.map_or_else(|| default.to_owned(), LitStr::value);
        match variants.iter().find(|(name, _)| *name == text) {
            Some((_, variant)) => Ok(format_ident!("{variant}")),
            None => Err(Error::new(
                chosen.map_or_else(Span::call_site, LitStr::span),
                format!(
                    "`{key}` must be one of: {}",
                    variants
                        .iter()
                        .map(|(name, _)| *name)
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            )),
        }
    }
}

fn is_attribute(attribute: &Attribute, name: &str) -> bool {
    attribute
        .path()
        .segments
        .last()
        .is_some_and(|segment| segment.ident == name)
}

fn component_struct(attribute: TokenStream2, mut item: ItemStruct) -> syn::Result<TokenStream2> {
    let args = Args::parse(attribute, "component", &["id"], &[])?;
    let id = args
        .text("id")
        .cloned()
        .unwrap_or_else(|| LitStr::new(&item.ident.to_string(), item.ident.span()));
    let mut ports: Vec<Expr> = Vec::new();
    let mut port_types: Vec<Type> = Vec::new();
    for field in &mut item.fields {
        let mut kept = Vec::new();
        for attribute in field.attrs.drain(..) {
            if !is_attribute(&attribute, "port") {
                kept.push(attribute);
                continue;
            }
            let port: Expr = attribute.parse_args().map_err(|_| {
                Error::new_spanned(
                    &attribute,
                    "expected #[port(\"port.id\")] with one port ID, or a constant holding one",
                )
            })?;
            if literal(&port).is_some_and(|text| text.value().is_empty()) {
                return Err(Error::new_spanned(port, "a port ID must not be empty"));
            }
            if ports.iter().any(|known| shown(known) == shown(&port)) {
                return Err(Error::new_spanned(
                    port,
                    "this port is already declared on another field",
                ));
            }
            ports.push(port);
            port_types.push(field.ty.clone());
        }
        field.attrs = kept;
    }
    let name = &item.ident;
    // `Name<Binding, ...>` can describe itself to a composition when every port field is one of
    // the struct's type parameters. A concrete or `dyn` port type gives no binding to name.
    let parameters: Vec<String> = item
        .generics
        .type_params()
        .map(|parameter| parameter.ident.to_string())
        .collect();
    let by_type = port_types.iter().all(|ty| {
        matches!(ty, Type::Path(path) if path.qself.is_none()
            && path.path.get_ident().is_some_and(|ident| parameters.contains(&ident.to_string())))
    });
    let describes = by_type.then(|| {
        let mut generics = item.generics.clone();
        let clause = generics.make_where_clause();
        for ty in &port_types {
            clause
                .predicates
                .push(parse_quote!(#ty: ::velocity::Binding));
        }
        clause
            .predicates
            .push(parse_quote!(Self: ::velocity::Transitions));
        let (impl_generics, type_generics, where_clause) = generics.split_for_impl();
        quote! {
            impl #impl_generics ::velocity::Component for #name #type_generics #where_clause {
                fn velocity_component() -> ::velocity::ComponentDescriptor {
                    <Self as ::velocity::Transitions>::velocity_component()
                }
                fn velocity_bindings() -> ::std::vec::Vec<::velocity::BindingDescriptor> {
                    ::std::vec![#(<#port_types as ::velocity::Binding>::velocity_binding(#id)),*]
                }
            }
        }
    });
    let (impl_generics, type_generics, where_clause) = item.generics.split_for_impl();
    Ok(quote! {
        #item

        #describes

        #[allow(dead_code)]
        impl #impl_generics #name #type_generics #where_clause {
            /// The stable component ID recorded in compositions and evidence.
            pub const VELOCITY_COMPONENT_ID: &'static str = #id;
            /// The dependency ports this component declares with `#[port]`.
            pub const VELOCITY_PORTS: &'static [&'static str] = &[#(#ports),*];
        }
    })
}

fn component_impl(attribute: TokenStream2, item: ItemImpl) -> syn::Result<TokenStream2> {
    let options = Args::parse(attribute, "component", &["state", "call"], &["state"])?;
    let state = options.optional("state");
    let by_id = match options.text("call").map(LitStr::value).as_deref() {
        None => false,
        Some("json") => true,
        Some(_) => {
            return Err(Error::new_spanned(
                options.optional("call"),
                "`call` must be \"json\"",
            ));
        }
    };
    let mut callable: Vec<Callable> = Vec::new();
    let mut rules = Vec::new();
    if let Some((_, path, _)) = &item.trait_ {
        return Err(Error::new_spanned(
            path,
            "#[component] goes on the inherent impl block, not on a trait impl",
        ));
    }
    let ItemImpl {
        attrs,
        unsafety,
        generics,
        self_ty,
        items,
        ..
    } = item;
    let component = self_ty.to_token_stream().to_string().replace(' ', "");
    let mut woven = Vec::new();
    let mut constants = Vec::new();
    let mut ids: Vec<String> = Vec::new();
    let mut reads: Vec<Expr> = Vec::new();
    for item in items {
        let ImplItem::Fn(mut method) = item else {
            woven.push(item.into_token_stream());
            continue;
        };
        let Some(index) = method
            .attrs
            .iter()
            .position(|attribute| is_attribute(attribute, "transition"))
        else {
            woven.push(method.into_token_stream());
            continue;
        };
        let attribute = method.attrs.remove(index);
        let args = Args::parse(
            attribute.meta.require_list()?.tokens.clone(),
            "transition",
            &["id", "port", "policy", "capability", "from", "to", "kind"],
            &["id", "port", "policy", "capability", "from", "to"],
        )?;
        let span = attribute
            .path()
            .segments
            .last()
            .map_or_else(Span::call_site, |s| s.ident.span());
        let id = args.required("id", "transition", span)?;
        if ids.contains(&shown(id)) {
            return Err(Error::new_spanned(
                id,
                "this transition ID is already used in this impl block",
            ));
        }
        let read = match args.text("kind").map(LitStr::value).as_deref() {
            None | Some("change") => false,
            Some("read") => true,
            Some(_) => {
                return Err(Error::new_spanned(
                    args.optional("kind"),
                    "`kind` must be \"read\" or \"change\"",
                ));
            }
        };
        if read {
            // A read runs in any state and leaves it as it was, so it has no place in the graph.
            if args.optional("from").is_some() || args.optional("to").is_some() {
                return Err(Error::new_spanned(
                    attribute,
                    "a read runs in any state and changes none; remove `from` and `to`",
                ));
            }
            reads.push(id.clone());
        } else if let Some(state) = state {
            let from = variants(args.required("from", "transition", span)?)?;
            let to = variant(args.required("to", "transition", span)?)?;
            rules.push(quote!(::velocity::Rule{
                transition:(#id).to_owned(),
                from:vec![#(::velocity::State::name(&<#state>::#from).into()),*],
                to: ::velocity::State::name(&<#state>::#to).into(),
            }));
        } else if args.optional("from").is_some() || args.optional("to").is_some() {
            return Err(Error::new_spanned(
                attribute,
                "declare #[component(state = Phase)] on the impl block",
            ));
        }
        ids.push(shown(id));
        // A doc comment on a parameter describes it to a caller by ID. Rust does not allow
        // one there, so it is taken off before the compiler sees the method.
        let mut parameters = Vec::new();
        for input in &mut method.sig.inputs {
            let FnArg::Typed(typed) = input else { continue };
            let described = doc_text(&typed.attrs);
            typed
                .attrs
                .retain(|attribute| !attribute.path().is_ident("doc"));
            if let Pat::Ident(pattern) = &*typed.pat {
                parameters.push((pattern.ident.clone(), (*typed.ty).clone(), described));
            }
        }
        callable.push(Callable {
            id: id.clone(),
            method: method.sig.ident.clone(),
            description: doc_text(&method.attrs),
            parameters,
            is_async: method.sig.asyncness.is_some(),
            on_self: method.sig.receiver().is_some(),
            read,
        });
        let (constant, tokens) = weave(method, &args, span, &component)?;
        constants.push(constant);
        woven.push(tokens);
    }
    let contract = match state {
        Some(state) => quote!(Some(<#state as ::velocity::State>::contract(vec![#(#rules),*]))),
        None => quote!(None),
    };
    let by_id = match by_id {
        true => calls_by_id(&callable),
        false => TokenStream2::new(),
    };
    let (impl_generics, _, where_clause) = generics.split_for_impl();
    Ok(quote! {
        impl #impl_generics ::velocity::Transitions for #self_ty #where_clause {
            fn velocity_component() -> ::velocity::ComponentDescriptor {
                Self::velocity_component()
            }
        }

        #(#attrs)*
        #unsafety impl #impl_generics #self_ty #where_clause {
            #(#woven)*

            #by_id

            /// Every transition this component declares.
            #[allow(dead_code)]
            pub const VELOCITY_TRANSITIONS: &'static [::velocity::TransitionSpec] =
                &[#(Self::#constants),*];

            /// The component descriptor for a composition: its ID, ports and transitions.
            #[allow(dead_code)]
            pub fn velocity_component() -> ::velocity::ComponentDescriptor {
                ::velocity::ComponentDescriptor {
                    id: Self::VELOCITY_COMPONENT_ID.to_owned(),
                    contract: #contract,
                    required_ports: Self::VELOCITY_PORTS
                        .iter()
                        .map(|port| (*port).to_owned())
                        .collect(),
                    transitions: Self::VELOCITY_TRANSITIONS
                        .iter()
                        .map(|transition| transition.id.to_owned())
                        .collect(),
                    reads: ::std::vec![#((#reads).to_owned()),*],
                }
            }
        }
    })
}

/// One transition, as the code that calls it by ID needs to know it.
struct Callable {
    id: Expr,
    method: proc_macro2::Ident,
    description: String,
    /// Each parameter's name, type and doc comment.
    parameters: Vec<(proc_macro2::Ident, Type, String)>,
    is_async: bool,
    on_self: bool,
    read: bool,
}

/// The doc comments among these attributes, as one paragraph.
fn doc_text(attributes: &[Attribute]) -> String {
    let lines: Vec<String> = attributes
        .iter()
        .filter(|attribute| attribute.path().is_ident("doc"))
        .filter_map(|attribute| match &attribute.meta {
            syn::Meta::NameValue(pair) => literal(&pair.value).map(LitStr::value),
            _ => None,
        })
        .map(|line| line.trim().to_owned())
        .filter(|line| !line.is_empty())
        .collect();
    lines.join(" ")
}

/// A string as JSON text.
fn json_text(text: &str) -> String {
    let mut out = String::from("\"");
    for character in text.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The one type argument of a path's last segment, as in `Vec<T>`.
fn type_argument(segment: &syn::PathSegment) -> Option<&Type> {
    let PathArguments::AngleBracketed(arguments) = &segment.arguments else {
        return None;
    };
    arguments.args.iter().find_map(|argument| match argument {
        GenericArgument::Type(argument) => Some(argument),
        _ => None,
    })
}

/// The members of a JSON schema for a Rust type, read from how the type is written, and whether
/// a value must be given. A type this does not know is described as anything.
fn schema_members(written: &Type) -> (String, bool) {
    let anything = (String::new(), true);
    let segment = match written {
        Type::Reference(reference) => return schema_members(&reference.elem),
        Type::Slice(slice) => {
            let (items, _) = schema_members(&slice.elem);
            return (format!("\"type\":\"array\",\"items\":{{{items}}}"), true);
        }
        Type::Path(path) => match path.path.segments.last() {
            Some(segment) => segment,
            None => return anything,
        },
        _ => return anything,
    };
    let of = |kind: &str| (format!("\"type\":\"{kind}\""), true);
    match segment.ident.to_string().as_str() {
        "String" | "str" | "char" | "PathBuf" => of("string"),
        "bool" => of("boolean"),
        "u8" | "u16" | "u32" | "u64" | "u128" | "usize" => {
            ("\"type\":\"integer\",\"minimum\":0".to_owned(), true)
        }
        "i8" | "i16" | "i32" | "i64" | "i128" | "isize" => of("integer"),
        "f32" | "f64" => of("number"),
        "Option" => match type_argument(segment) {
            Some(inner) => (schema_members(inner).0, false),
            None => (String::new(), false),
        },
        "Vec" | "VecDeque" | "BTreeSet" | "HashSet" => match type_argument(segment) {
            Some(inner) => {
                let (items, _) = schema_members(inner);
                (format!("\"type\":\"array\",\"items\":{{{items}}}"), true)
            }
            None => of("array"),
        },
        _ => anything,
    }
}

/// `velocity_signatures`, `velocity_call` and, when a transition is async,
/// `velocity_call_async`: the component's transitions for a caller that has an ID and JSON.
fn calls_by_id(callable: &[Callable]) -> TokenStream2 {
    let mut signatures = Vec::new();
    let mut direct = Vec::new();
    let mut awaited = Vec::new();
    let mut fits = Vec::new();
    for transition in callable {
        let Callable {
            id,
            method,
            description,
            parameters,
            is_async,
            on_self,
            read,
        } = transition;
        let mut properties = Vec::new();
        let mut required = Vec::new();
        for (name, written, described) in parameters {
            let (mut members, needed) = schema_members(written);
            if !described.is_empty() {
                if !members.is_empty() {
                    members.push(',');
                }
                members.push_str(&format!("\"description\":{}", json_text(described)));
            }
            let name = json_text(&name.to_string());
            properties.push(format!("{name}:{{{members}}}"));
            if needed {
                required.push(name);
            }
        }
        let schema = format!(
            "{{\"type\":\"object\",\"properties\":{{{}}},\"required\":[{}],\"additionalProperties\":false}}",
            properties.join(","),
            required.join(",")
        );
        signatures
            .push(quote!(::velocity::signature(#id, #description, #schema, #is_async, #read)));

        let names: Vec<String> = parameters
            .iter()
            .map(|(name, ..)| name.to_string())
            .collect();
        let locals: Vec<proc_macro2::Ident> = parameters
            .iter()
            .map(|(name, ..)| format_ident!("velocity_argument_{}", name))
            .collect();
        let types = parameters.iter().map(|(_, written, _)| written);
        let receiver = match on_self {
            true => quote!(self.#method),
            false => quote!(Self::#method),
        };
        let read_input = quote! {
            let mut velocity_fields =
                ::velocity::call_input(#id, velocity_input, &[#(#names),*])?;
            #(let #locals: #types =
                ::velocity::call_argument(#id, &mut velocity_fields, #names)?;)*
        };
        let call = quote!(#receiver(&mut *monitor, invocation #(, #locals)*));
        fits.push(quote! {
            if velocity_transition == #id {
                let velocity_input = velocity_input.clone();
                #read_input
                #(drop(#locals);)*
                return Ok(());
            }
        });
        if *is_async {
            direct.push(quote! {
                if velocity_transition == #id {
                    return Err(::velocity::CallError::Asynchronous {
                        transition: velocity_transition.to_owned(),
                    });
                }
            });
            awaited.push(quote! {
                if velocity_transition == #id {
                    #read_input
                    return ::velocity::call_output(#call.await);
                }
            });
        } else {
            let arm = quote! {
                if velocity_transition == #id {
                    #read_input
                    return ::velocity::call_output(#call);
                }
            };
            direct.push(arm.clone());
            awaited.push(arm);
        }
    }
    let none = quote! {
        Err(::velocity::CallError::NoTransition {
            transition: velocity_transition.to_owned(),
        })
    };
    let asynchronous = callable
        .iter()
        .any(|transition| transition.is_async)
        .then(|| {
            quote! {
                /// Calls any transition of this component by its ID, with its input as a JSON
                /// object, and awaits it. The monitor governs and records it as it does a typed call.
                #[allow(dead_code)]
                pub async fn velocity_call_async(
                    &self,
                    monitor: &mut impl ::velocity::AsyncTransitionMonitor,
                    invocation: &::velocity::Invocation,
                    velocity_transition: &str,
                    velocity_input: ::velocity::CallInput,
                ) -> ::core::result::Result<
                    ::velocity::TransitionReceipt<::velocity::CallInput>,
                    ::velocity::CallError,
                > {
                    #(#awaited)*
                    #none
                }
            }
        });
    quote! {
        /// What each transition of this component takes, for a caller that has only JSON.
        #[allow(dead_code)]
        pub fn velocity_signatures() -> ::std::vec::Vec<::velocity::TransitionSignature> {
            ::std::vec![#(#signatures),*]
        }

        /// Whether this JSON fits a transition's parameters, without calling it. A caller that
        /// asks a person before it calls uses this to refuse a malformed request first.
        #[allow(dead_code)]
        pub fn velocity_fits(
            velocity_transition: &str,
            velocity_input: &::velocity::CallInput,
        ) -> ::core::result::Result<(), ::velocity::CallError> {
            #(#fits)*
            #none
        }

        /// Calls a transition of this component by its ID, with its input as a JSON object
        /// naming each parameter. The monitor governs and records it as it does a typed call.
        /// An input that does not fit is refused before the monitor is asked.
        #[allow(dead_code)]
        pub fn velocity_call(
            &self,
            monitor: &mut impl ::velocity::TransitionMonitor,
            invocation: &::velocity::Invocation,
            velocity_transition: &str,
            velocity_input: ::velocity::CallInput,
        ) -> ::core::result::Result<
            ::velocity::TransitionReceipt<::velocity::CallInput>,
            ::velocity::CallError,
        > {
            #(#direct)*
            #none
        }

        #asynchronous
    }
}

/// Rewrites one transition method so its body runs as the monitor's join point. Returns the name
/// of the generated `TransitionSpec` constant and the tokens that replace the method.
fn weave(
    mut method: ImplItemFn,
    args: &Args,
    span: Span,
    component: &str,
) -> syn::Result<(proc_macro2::Ident, TokenStream2)> {
    let id = args.required("id", "transition", span)?;
    let port = args.required("port", "transition", span)?;
    // Left out, the policy and the capability are named after the transition without its
    // version, which is also what a policy file calls them when it leaves them out.
    let stem: Expr = match literal(id) {
        Some(id) => {
            let stem = transition_stem(&id.value());
            syn::parse_quote!(#stem)
        }
        None => syn::parse_quote!(::velocity::transition_stem(#id)),
    };
    let policy = args.optional("policy").unwrap_or(&stem);
    let capability = args.optional("capability").unwrap_or(&stem);

    let is_async = method.sig.asyncness.is_some();
    if let Some(constness) = &method.sig.constness {
        return Err(Error::new_spanned(
            constness,
            "a const fn cannot be a transition",
        ));
    }
    let result_type = match &method.sig.output {
        ReturnType::Type(_, result_type) => (**result_type).clone(),
        ReturnType::Default => {
            return Err(Error::new_spanned(
                &method.sig,
                "a transition must return Result<Output, Error>",
            ));
        }
    };
    let output_type = result_output(&result_type).ok_or_else(|| {
        Error::new_spanned(
            &result_type,
            "a transition must return Result<Output, Error>, written with both type arguments",
        )
    })?;

    let mut names = Vec::new();
    for input in &method.sig.inputs {
        let FnArg::Typed(typed) = input else { continue };
        let name = match &*typed.pat {
            Pat::Ident(pattern) if pattern.by_ref.is_none() && pattern.subpat.is_none() => {
                pattern.ident.clone()
            }
            other => {
                return Err(Error::new_spanned(
                    other,
                    "a transition parameter must be a plain `name: Type`, because it is recorded by name as the transition input",
                ));
            }
        };
        if name == "monitor" || name == "invocation" {
            return Err(Error::new_spanned(
                &name,
                "`monitor` and `invocation` are added by #[transition]; rename this parameter",
            ));
        }
        names.push(name);
    }

    let constant = format_ident!(
        "VELOCITY_TRANSITION_{}",
        method.sig.ident.to_string().to_uppercase()
    );
    let undeclared = format!(
        "transition {} uses port {}, which {component} does not declare with #[port]",
        shown(id),
        shown(port)
    );
    let constant_doc = format!(
        "What `{}` declares to the monitor as transition `{}`.",
        method.sig.ident,
        shown(id)
    );
    let arguments: String = names.iter().map(|name| format!(", {name}")).collect();
    let method_doc = format!(
        "\n\nGoverned transition `{}`: the body runs as the monitor's join point, only after policy `{}` allows capability `{}` on port `{}`.\n\nThe signature written in the source is not the one callers use. Call it as `{}(&mut monitor, &invocation{arguments})`; it returns `Result<TransitionReceipt<{}>, TransitionError>`. Get each invocation from `velocity::Session::invocation`.",
        shown(id),
        shown(policy),
        shown(capability),
        shown(port),
        method.sig.ident,
        output_type.to_token_stream().to_string().replace(' ', "")
    );

    // The monitor and the invocation are this macro's two parameters, not the author's. A
    // signature within Clippy's limit as written must not trip it once woven; one over the
    // limit as written is still the author's to answer for.
    let widened =
        (method.sig.inputs.len() <= 7).then(|| quote!(#[allow(clippy::too_many_arguments)]));
    let position = usize::from(method.sig.receiver().is_some());
    method
        .sig
        .inputs
        .insert(position, parse_quote!(invocation: &::velocity::Invocation));
    method.sig.inputs.insert(
        position,
        if is_async {
            parse_quote!(monitor: &mut impl ::velocity::AsyncTransitionMonitor)
        } else {
            parse_quote!(monitor: &mut impl ::velocity::TransitionMonitor)
        },
    );
    method.sig.output = parse_quote!(
        -> ::core::result::Result<
            ::velocity::TransitionReceipt<#output_type>,
            ::velocity::TransitionError,
        >
    );
    let ImplItemFn {
        attrs,
        vis,
        defaultness,
        sig,
        block,
    } = method;
    let recorded = names.iter().map(|name| name.to_string());
    // A hand-built composition must not silently strip a component's state guard.
    let check_contract=args.optional("from").map(|_|quote!{
        if ::velocity::TransitionMonitor::component_contract(monitor,Self::VELOCITY_COMPONENT_ID)
            != Self::velocity_component().contract.as_ref(){
            return Err(::velocity::TransitionError::Monitor(format!("state contract mismatch for {}",Self::VELOCITY_COMPONENT_ID)));
        }
    });
    let call = if is_async {
        quote! {
            monitor.around_async(&Self::#constant, invocation, &velocity_input, async move {
                let result: #result_type = (async move #block).await;
                result
            }).await
        }
    } else {
        quote! {
                monitor.around(
                    &Self::#constant,
                    invocation,
                    &velocity_input,
                    || -> #result_type #block,
                )
        }
    };
    let tokens = quote! {
        #[doc = #constant_doc]
        #[allow(dead_code)]
        pub const #constant: ::velocity::TransitionSpec = {
            assert!(
                ::velocity::port_declared(Self::VELOCITY_PORTS, #port),
                #undeclared
            );
            ::velocity::TransitionSpec {
                id: #id,
                component: Self::VELOCITY_COMPONENT_ID,
                port: #port,
                policy: #policy,
                capability: #capability,
            }
        };

        #(#attrs)*
        #[doc = #method_doc]
        #widened
        #vis #defaultness #sig {
            #check_contract
            let velocity_input = ::velocity::TransitionInput::new()
                #(.with(#recorded, &#names)?)*;
            #call
        }
    };
    Ok((constant, tokens))
}

/// The `Output` of a return type written as `Result<Output, Error>`.
fn result_output(result_type: &Type) -> Option<Type> {
    let Type::Path(path) = result_type else {
        return None;
    };
    let segment = path.path.segments.last()?;
    if segment.ident != "Result" {
        return None;
    }
    let PathArguments::AngleBracketed(arguments) = &segment.arguments else {
        return None;
    };
    let mut types = arguments.args.iter().filter_map(|argument| match argument {
        GenericArgument::Type(argument) => Some(argument.clone()),
        _ => None,
    });
    let output = types.next()?;
    types.next()?;
    Some(output)
}

fn binding_struct(attribute: TokenStream2, item: ItemStruct) -> syn::Result<TokenStream2> {
    let args = Args::parse(
        attribute,
        "binding",
        &[
            "port",
            "mode",
            "features",
            "crate_name",
            "crate_version",
            "dispatch",
            "lifecycle",
            "thread_safety",
        ],
        &["port"],
    )?;
    let port = args.required("port", "binding", Span::call_site())?;
    args.required("mode", "binding", Span::call_site())?;
    let mode = args.variant(
        "mode",
        "",
        &[
            ("production", "Production"),
            ("fake", "Fake"),
            ("known-vector", "KnownVector"),
            ("replay", "Replay"),
            ("fault-injecting", "FaultInjecting"),
        ],
    )?;
    let dispatch = args.variant(
        "dispatch",
        "static",
        &[("static", "Static"), ("dynamic", "Dynamic")],
    )?;
    let lifecycle = args.variant(
        "lifecycle",
        "transient",
        &[("transient", "Transient"), ("singleton", "Singleton")],
    )?;
    let thread_safety = args.variant(
        "thread_safety",
        "send-sync",
        &[
            ("local", "Local"),
            ("send", "Send"),
            ("send-sync", "SendSync"),
        ],
    )?;
    if args.optional("crate_name").is_some() != args.optional("crate_version").is_some() {
        return Err(Error::new(
            Span::call_site(),
            "#[binding] needs `crate_name` and `crate_version` together",
        ));
    }
    let crate_name = args
        .optional("crate_name")
        .map_or_else(|| quote!(env!("CARGO_PKG_NAME")), ToTokens::to_token_stream);
    let crate_version = args.optional("crate_version").map_or_else(
        || quote!(env!("CARGO_PKG_VERSION")),
        ToTokens::to_token_stream,
    );
    let features = args
        .text("features")
        .map_or_else(String::new, LitStr::value);
    let name = &item.ident;
    let implementation = name.to_string();
    let (impl_generics, type_generics, where_clause) = item.generics.split_for_impl();
    let exempt = effects_belong_here();
    Ok(quote! {
        #exempt
        #item

        #[allow(dead_code)]
        impl #impl_generics #name #type_generics #where_clause {
            /// The binding descriptor for using this implementation on a component's port.
            pub fn velocity_binding(component: &str) -> ::velocity::BindingDescriptor {
                ::velocity::BindingDescriptor {
                    component: component.to_owned(),
                    port: #port.to_owned(),
                    implementation: #implementation.to_owned(),
                    crate_name: #crate_name.to_owned(),
                    crate_version: #crate_version.to_owned(),
                    feature_hash: #features.to_owned(),
                    mode: ::velocity::BindingMode::#mode,
                    dispatch: ::velocity::DispatchMode::#dispatch,
                    lifecycle: ::velocity::Lifecycle::#lifecycle,
                    thread_safety: ::velocity::ThreadSafety::#thread_safety,
                }
            }
        }

        impl #impl_generics ::velocity::Binding for #name #type_generics #where_clause {
            const PORT: &'static str = #port;
            fn velocity_binding(component: &str) -> ::velocity::BindingDescriptor {
                Self::velocity_binding(component)
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::policies_in;

    const GOOD: &str = "version: v1\npolicies:\n  - transition: mail.send.v1\n";

    /// Two files that are no policy are both named, each once however often the directory is
    /// read, and again when its content is another mistake. A good file beside them is not.
    #[test]
    fn a_policy_file_that_is_no_policy_is_a_compile_error_that_names_it_once() {
        let root = std::env::temp_dir().join(format!("velocity-macros-{}", std::process::id()));
        std::fs::create_dir_all(root.join("rules")).unwrap();
        let write = |name: &str, text: &str| {
            std::fs::write(root.join("rules").join(name), text).unwrap();
        };
        let errors = || match policies_in(&root, "rules") {
            Ok(_) => Vec::new(),
            Err(error) => error.into_iter().map(|one| one.to_string()).collect(),
        };
        write("good.yaml", GOOD);
        assert_eq!(errors(), [] as [String; 0]);

        write(
            "two.yaml",
            &format!("{GOOD}  - transition: mail.recall.v1\n"),
        );
        write("typo.yml", &GOOD.replace("transition", "transitoin"));
        let said = errors();
        assert_eq!(said.len(), 2, "{said:?}");
        assert_eq!(
            said[0],
            "policy file rules/two.yaml does not compile: a policy file holds exactly one policy entry, found 2"
        );
        assert!(
            said[1]
                .starts_with("policy file rules/typo.yml does not compile: invalid policy YAML: ")
                && said[1].contains("unknown field `transitoin`"),
            "{said:?}"
        );
        assert_eq!(errors(), [] as [String; 0]);

        write("two.yaml", &GOOD.replace("v1\n", "v2\n"));
        assert_eq!(errors().len(), 1);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
