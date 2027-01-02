//! Questions about this repository whose answers are known. A change to the ranking that loses
//! good answers fails here, whatever it does for the one question it was made for.

use std::path::Path;
use velocity_search::{Scope, Search};

/// A question, then the places that answer it: the end of a path, and the start of a name.
const KNOWN: &[(&str, &[(&str, &str)])] = &[
    (
        "reuse a stored pass when inputs are unchanged",
        &[
            ("main.rs", "reuse"),
            ("main.rs", "start_checks"),
            ("planning.rs", ""),
        ],
    ),
    (
        "continue a ledger after the rules changed",
        &[
            ("", "carry_forward"),
            ("", "accept_change"),
            ("", "pending_change"),
            ("", "extend_stateless"),
        ],
    ),
    ("find direct effects with no port", &[("effects.rs", "")]),
    (
        "shortest counterexample for an invariant",
        &[("explore.rs", ""), ("guard.rs", ""), ("exploration.rs", "")],
    ),
    ("retire a baseline", &[("approval.rs", "retire")]),
    ("parse source once for every scan", &[("parsed.rs", "")]),
    (
        "which modules may name which other modules",
        &[("modules.rs", "")],
    ),
    (
        "move a ref back in history",
        &[("history.rs", ""), ("approval.rs", "moved_back")],
    ),
    (
        "create a new project from templates",
        &[("scaffold.rs", "")],
    ),
    (
        "waive a security finding until a date",
        &[("waiver.rs", "")],
    ),
    (
        "atomically change a ref only if it has the expected value",
        &[("velocity-store/src/lib.rs", "")],
    ),
    (
        "sign the head of a ledger",
        &[("velocity-core/src/lib.rs", "")],
    ),
    (
        "load policies from yaml files",
        &[
            ("", "load_policies"),
            ("", "compile_policy_yaml"),
            ("", "policies"),
        ],
    ),
    (
        "search workspace files by glob",
        &[("terminal-velocity/src/search.rs", "")],
    ),
    (
        "seal the secrets file with a passphrase",
        &[("vault.rs", ""), ("secrets.rs", "")],
    ),
];

/// Questions that only Terminal Velocity answers, which is not in the public repository.
const ITS_OWN: &[&str] = &[
    "search workspace files by glob",
    "seal the secrets file with a passphrase",
];

/// Adds the path and the text of each Rust file under `at`.
fn read(at: &Path, root: &Path, texts: &mut Vec<(String, String)>) {
    for entry in std::fs::read_dir(at).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy();
        // This file holds the questions word for word.
        if name.starts_with('.') || ["target", "velocity-search"].contains(&&*name) {
            continue;
        }
        if path.is_dir() {
            read(&path, root, texts);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            let text = std::fs::read_to_string(&path).unwrap();
            let shown = path.strip_prefix(root).unwrap().to_string_lossy();
            let shown = shown.replace('\\', "/");
            texts.push((shown, text));
        }
    }
}

#[test]
fn known_questions_keep_their_answers_near_the_top() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut texts = Vec::new();
    for part in ["crates", "examples"] {
        read(&root.join(part), &root, &mut texts);
    }
    let whole = root.join("examples/terminal-velocity").exists();
    let known: Vec<_> = KNOWN
        .iter()
        .filter(|(question, _)| whole || !ITS_OWN.contains(question))
        .collect();
    let found = |question: &str| {
        let mut search = Search::new(question, Scope::Code);
        texts.iter().for_each(|(path, text)| search.add(path, text));
        search.finish(3).hits
    };
    // Each question reads everything again, so they are asked side by side.
    let answered: Vec<_> = std::thread::scope(|scope| {
        let asked = known
            .iter()
            .map(|(question, _)| scope.spawn(|| found(question)));
        let asked: Vec<_> = asked.collect();
        asked.into_iter().map(|one| one.join().unwrap()).collect()
    });
    let mut missed = Vec::new();
    for ((question, answers), hits) in known.iter().zip(answered) {
        let right = hits.iter().any(|hit| {
            let mut answers = answers.iter();
            answers.any(|(path, name)| hit.path.ends_with(path) && hit.name.starts_with(name))
        });
        if !right {
            let hits: Vec<String> = hits.iter().map(ToString::to_string).collect();
            missed.push(format!("{question}\n{}", hits.join("\n")));
        }
    }
    // One or two may be lost to code that is added later, and the rest may not.
    assert!(
        missed.len() <= 2,
        "{} missed:\n\n{}",
        missed.len(),
        missed.join("\n\n")
    );
}
