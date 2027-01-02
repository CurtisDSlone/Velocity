//! One parse of each source file for every scan that reads it.
//!
//! The scans for effects, for module dependencies and for what test code reads each want a
//! file's syntax, and parsing is most of what any of them costs. A file is parsed the first
//! time one of them asks and the same syntax is handed to the rest. The syntax of a text
//! depends on nothing but the text, so the text is the whole key.
//!
//! What is parsed is kept until the process ends and never freed: a check reads a package's
//! files once, and taking the syntax apart again costs time for nothing.
// file-kw: syntax tree ast syn parser cache
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::time::{Duration, Instant};

thread_local! {
    static FILES: RefCell<HashMap<String, &'static Option<syn::File>>> =
        RefCell::new(HashMap::new());
    static SPENT: Cell<Duration> = const { Cell::new(Duration::ZERO) };
}

/// The syntax of a source text, or nothing when it does not parse: the compiler reports that
/// better.
pub fn file(text: &str) -> &'static Option<syn::File> {
    if let Some(known) = FILES.with_borrow(|files| files.get(text).copied()) {
        return known;
    }
    let started = Instant::now();
    let parsed: &'static Option<syn::File> = Box::leak(Box::new(syn::parse_file(text).ok()));
    SPENT.set(SPENT.get() + started.elapsed());
    FILES.with_borrow_mut(|files| files.insert(text.to_owned(), parsed));
    parsed
}

/// How long this thread has spent parsing so far, which a scan's own time leaves out.
pub fn spent() -> Duration {
    SPENT.get()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_is_parsed_once_and_the_same_syntax_is_handed_to_everyone() {
        let text = "fn parsed_once_for_this_test() { let _ = 1; }\n";
        let first = file(text);
        let before = spent();
        // The same text held somewhere else is still the same text.
        let elsewhere = String::from(text);
        let second = file(&elsewhere);
        assert!(std::ptr::eq(first, second));
        assert_eq!(spent(), before);
        assert!(first.is_some());
        // Another text is another parse, and one that does not parse is remembered as that.
        assert!(!std::ptr::eq(first, file("fn other() {}\n")));
        assert!(file("fn (").is_none());
        assert!(std::ptr::eq(file("fn ("), file("fn (")));
    }
}
