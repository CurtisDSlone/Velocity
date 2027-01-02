//! A search over small projects, by what it answers first.

use velocity_search::{Found, Scope, Search};

fn find(held: &[(&str, &str)], question: &str, scope: Scope, most: usize) -> Found {
    let mut search = Search::new(question, scope);
    held.iter().for_each(|(path, text)| search.add(path, text));
    search.finish(most)
}

fn places(held: &[(&str, &str)], question: &str, scope: Scope) -> Vec<String> {
    let found = find(held, question, scope, 10);
    found
        .hits
        .iter()
        .map(|hit| format!("{}:{} {}", hit.path, hit.first, hit.name))
        .collect()
}

const MIXED: &[(&str, &str)] = &[
    (
        "src/ledger.rs",
        "//! What the monitor wrote down.\n\n/// Goes on with a ledger under new rules.\npub fn carry_forward(at: &str) {}\n\npub fn close() {}\n",
    ),
    (
        "web/cart.ts",
        "/** Adds up what is in the cart. */\nexport function total(cart: Cart): number {\n  return 1;\n}\n",
    ),
    (
        "jobs/mail.py",
        "def send_letter(to):\n    \"\"\"Posts one letter.\"\"\"\n    return to\n",
    ),
    (
        "docs/guide.md",
        "# Carry a ledger forward\nA person accepts the new rules.\n",
    ),
    ("data.json", "{\"ledger\": 1}\n"),
];

#[test]
fn a_question_finds_the_declaration_in_any_language() {
    assert_eq!(
        places(MIXED, "ledger new rules", Scope::Code)[0],
        "src/ledger.rs:3 carry_forward"
    );
    assert_eq!(
        places(MIXED, "add up cart", Scope::Code)[0],
        "web/cart.ts:1 total"
    );
    assert_eq!(
        places(MIXED, "post letters", Scope::Code)[0],
        "jobs/mail.py:1 send_letter"
    );
}

#[test]
fn the_scope_says_which_files_may_answer() {
    assert_eq!(
        places(MIXED, "ledger", Scope::Docs),
        ["docs/guide.md:1 Carry a ledger forward"]
    );
    let all = places(MIXED, "ledger", Scope::All);
    assert!(
        all.iter().any(|place| place.starts_with("data.json")),
        "{all:?}"
    );
    assert!(
        places(MIXED, "ledger", Scope::Code)
            .iter()
            .all(|place| place.starts_with("src/"))
    );
}

/// A marker answers a question whose words are nowhere in the code, in each language's comment.
#[test]
fn a_marker_adds_the_words_people_ask_with() {
    for (path, text) in [
        ("a.rs", "// kw: truncate shorten\nfn fit() {}\n"),
        ("a.py", "# kw: truncate shorten\ndef fit(): pass\n"),
        (
            "a.sql",
            "-- kw: truncate shorten\nCREATE TABLE fit (id int);\n",
        ),
        ("a.c", "/* kw: truncate shorten */\nint fit(void) {\n}\n"),
    ] {
        let held = [(path, text), ("b.rs", "fn other() {}\n")];
        let found = find(&held, "shorten", Scope::Code, 10);
        assert_eq!(found.hits.len(), 1, "{path}");
        assert_eq!(found.hits[0].name, "fit", "{path}");
        assert!(!found.hits[0].about.contains("kw:"), "{path}");
    }
    let held = [(
        "a.go",
        "package a\n\n// file-kw: squeeze\n\nfunc F() {\n}\n",
    )];
    assert_eq!(places(&held, "squeeze", Scope::Code), ["a.go:1 a.go"]);
}

#[test]
fn what_is_tested_comes_before_its_test_unless_tests_are_asked_for() {
    let held = [
        ("src/a.rs", "/// Parses a date.\nfn parse_date() {}\n"),
        (
            "tests/a.rs",
            "/// Parses a date, parses a date.\nfn parse_date_works() {}\n",
        ),
    ];
    assert!(places(&held, "parse date", Scope::Code)[0].starts_with("src/"));
    assert!(places(&held, "test parse date works", Scope::Code)[0].starts_with("tests/"));
}

#[test]
fn an_answer_reads_as_a_place_and_what_it_is_for() {
    let found = find(MIXED, "ledger rules", Scope::Code, 1);
    assert_eq!(
        found.hits[0].to_string(),
        "src/ledger.rs:3-4  fn carry_forward\n    Goes on with a ledger under new rules."
    );
    assert!(found.matched >= 1);
    assert_eq!(find(MIXED, " .,! ", Scope::All, 5), Default::default());
    assert_eq!(find(MIXED, "zebra", Scope::All, 5), Default::default());
}

/// Threads that share a tree finish in any order, and the answer is the same.
#[test]
fn joined_searches_answer_as_one_does() {
    let texts: Vec<(String, String)> = (0..300)
        .map(|n| {
            (
                format!("src/f{n:03}.rs"),
                format!("/// Opens door {}.\nfn open() {{}}\n", n % 7),
            )
        })
        .collect();
    let held: Vec<(&str, &str)> = texts
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    let one = find(&held, "open door", Scope::Code, 10);
    assert_eq!(one.hits[0].path, "src/f000.rs");
    let (front, back) = held.split_at(90);
    let mut joined = Search::new("open door", Scope::Code);
    for half in [back, front] {
        let mut search = Search::new("open door", Scope::Code);
        half.iter()
            .rev()
            .for_each(|(path, text)| search.add(path, text));
        joined.join(search);
    }
    assert_eq!(joined.files(), 300);
    assert_eq!(joined.finish(10), one);
}
