//! `cargo velocity spec <component> --build`: takes source files on standard input, puts them
//! in place, and keeps them only if the check passes and the component is what its spec says.
//! Otherwise every file is as it was.
//!
//! The files come from whoever writes the code, which is often a model, so what they may be is
//! narrow: Rust under `src/` and `tests/`, and policies for transitions that have none. A
//! policy that exists, `Velocity.toml`, `Cargo.toml` and the specs are not this command's to
//! change, and a test that was there has to be there still.
// file-kw: code generation generate implement apply write source agent
use super::{SPEC_DIR, is_name};
use crate::{DEFAULT_CONFIG, load_config, option};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

const MARK: &str = "=== ";

/// A change kept on disk while it is tried, so one that was cut off can be undone by the next.
#[derive(Serialize, Deserialize)]
struct Journal(BTreeMap<String, Tried>);

#[derive(Serialize, Deserialize)]
struct Tried {
    before: Option<String>,
    after: String,
}

/// Writes all of a file or none of it.
pub(super) fn replace(path: &Path, text: &str) -> Result<(), String> {
    let shown = |error: std::io::Error| format!("{}: {error}", path.display());
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
    let mut file =
        tempfile::NamedTempFile::new_in(parent.unwrap_or(Path::new("."))).map_err(shown)?;
    file.write_all(text.as_bytes()).map_err(shown)?;
    // A temporary file is private to its owner; the file it replaces may not be.
    let mode = fs::metadata(path).map(|known| known.permissions());
    #[cfg(unix)]
    let mode = mode.or_else(|_| {
        use std::os::unix::fs::PermissionsExt;
        Ok::<_, std::io::Error>(fs::Permissions::from_mode(0o644))
    });
    if let Ok(mode) = mode {
        file.as_file().set_permissions(mode).map_err(shown)?;
    }
    file.persist(path).map_err(|error| shown(error.error))?;
    Ok(())
}

/// The files in a reply: `=== src/task.rs`, then the whole file, in a code fence or not. Text
/// before the first mark is a remark and is passed over.
fn files(reply: &str) -> Result<BTreeMap<String, String>, String> {
    let mut found: BTreeMap<String, String> = BTreeMap::new();
    let mut current: Option<(String, Vec<&str>)> = None;
    let mut keep = |file: Option<(String, Vec<&str>)>| -> Result<(), String> {
        let Some((path, lines)) = file else {
            return Ok(());
        };
        let is_blank = |line: &&&str| line.trim().is_empty();
        let mut lines = &lines[lines.iter().take_while(is_blank).count()..];
        if lines.first().is_some_and(|line| line.starts_with("```")) {
            let end = lines
                .iter()
                .rposition(|line| line.trim() == "```")
                .filter(|end| *end > 0)
                .ok_or_else(|| format!("{path}: its code fence is not closed"))?;
            lines = &lines[1..end];
        }
        let text = format!("{}\n", lines.join("\n").trim_end());
        if text.trim().is_empty() {
            return Err(format!("{path} is empty"));
        }
        match found.insert(path.clone(), text) {
            Some(_) => Err(format!("{path} is given twice")),
            None => Ok(()),
        }
    };
    for line in reply.lines() {
        match line.strip_prefix(MARK) {
            Some(path) => {
                let path = path.trim().trim_matches(['`', '=', ' ']).to_owned();
                keep(current.replace((path, Vec::new())))?;
            }
            None => {
                if let Some((_, lines)) = &mut current {
                    lines.push(line);
                }
            }
        }
    }
    keep(current)?;
    match found.is_empty() {
        true => Err(format!(
            "no files. Each starts with a line `{MARK}src/name.rs`, and the whole file follows"
        )),
        false => Ok(found),
    }
}

/// Where a file may go. The error names what may be written.
fn place(directory: &Path, path: &str) -> Result<PathBuf, String> {
    let parts: Vec<Component> = Path::new(path).components().collect();
    let plain = parts.iter().all(
        |part| matches!(part, Component::Normal(name) if !name.to_string_lossy().starts_with('.')),
    );
    let first = path.split('/').next().unwrap_or_default();
    let fits = plain
        && parts.len() > 1
        && (matches!(first, "src" | "tests") && path.ends_with(".rs")
            || Path::new(path).parent() == Some(Path::new(crate::POLICY_DIR))
                && path.ends_with(".yaml"));
    if !fits {
        return Err(format!(
            "{path} is not a file this may write: src/**.rs, tests/**.rs and {}/*.yaml are",
            crate::POLICY_DIR
        ));
    }
    let mut at = directory.to_path_buf();
    for part in &parts {
        at.push(part);
        if fs::symlink_metadata(&at).is_ok_and(|known| known.is_symlink()) {
            return Err(format!("{path} is reached through a link"));
        }
    }
    Ok(at)
}

/// The names of the test functions in a source text.
fn tests(text: &str) -> BTreeSet<String> {
    fn walk(items: &[syn::Item], found: &mut BTreeSet<String>) {
        for item in items {
            match item {
                syn::Item::Fn(function) => {
                    let named = |attribute: &syn::Attribute| {
                        let path = attribute.path();
                        path.segments
                            .last()
                            .is_some_and(|last| last.ident == "test")
                    };
                    let skipped = function.attrs.iter().any(|a| a.path().is_ident("ignore"));
                    if function.attrs.iter().any(named) && !skipped {
                        found.insert(function.sig.ident.to_string());
                    }
                }
                syn::Item::Mod(module) => {
                    if let Some((_, items)) = &module.content {
                        walk(items, found);
                    }
                }
                _ => (),
            }
        }
    }
    let mut found = BTreeSet::new();
    if let Some(file) = crate::parsed::file(text) {
        walk(&file.items, &mut found);
    }
    found
}

/// What is wrong with a source file before anything is run.
fn refused(path: &str, before: Option<&str>, after: &str) -> Option<String> {
    if let Err(error) = syn::parse_file(after) {
        let at = error.span().start();
        return Some(format!("{path}:{}: {error}", at.line));
    }
    for mark in ["todo!(", "unimplemented!(", "TODO", "FIXME"] {
        if after.contains(mark) {
            return Some(format!("{path} holds `{mark}`: write what belongs there"));
        }
    }
    let count = |text: &str, what: &str| text.matches(what).count();
    for what in ["outside_monitor", "disallowed_methods"] {
        if count(after, what) > before.map_or(0, |before| count(before, what)) {
            return Some(format!(
                "{path} adds `{what}`. Whatever reaches outside goes through a port, in a transition"
            ));
        }
    }
    let effects = |text: &str| {
        let found = crate::effects::scan_placed(&[(path.to_owned(), text.to_owned())], &[]);
        found.iter().map(Vec::len).sum::<usize>()
    };
    if effects(after) > before.map_or(0, effects) {
        return Some(format!(
            "{path} reaches outside with no port. Put that in a method of a binding and call it from a transition"
        ));
    }
    let gone: Vec<String> = before
        .map(tests)
        .unwrap_or_default()
        .difference(&tests(after))
        .cloned()
        .collect();
    (!gone.is_empty()).then(|| {
        format!(
            "{path} no longer has the test {}. Send the whole file with every test it had",
            gone.join(", ")
        )
    })
}

/// The edition of the package, which decides how its code is laid out.
fn edition(directory: &Path) -> String {
    let directory = fs::canonicalize(directory).unwrap_or_else(|_| directory.to_path_buf());
    directory
        .ancestors()
        .filter_map(|at| fs::read_to_string(at.join("Cargo.toml")).ok())
        .filter_map(|text| toml::from_str::<toml::Value>(&text).ok())
        .find_map(|manifest| {
            let package = manifest.get("package").and_then(|p| p.get("edition"));
            let shared = || manifest.get("workspace")?.get("package")?.get("edition");
            let edition = package
                .and_then(|e| e.as_str())
                .or_else(|| shared()?.as_str());
            edition.map(str::to_owned)
        })
        .unwrap_or_else(|| "2021".into())
}

/// The text as rustfmt lays it out, or as it came when there is no rustfmt or it cannot.
fn laid_out(text: String, edition: &str) -> String {
    let started = Command::new("rustfmt")
        .args(["--edition", edition])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = started else {
        return text;
    };
    let mut input = child.stdin.take().expect("it was piped");
    let given = text.clone();
    let writing = std::thread::spawn(move || input.write_all(given.as_bytes()));
    let output = child.wait_with_output();
    let _ = writing.join();
    match output {
        Ok(output) if output.status.success() && !output.stdout.is_empty() => {
            String::from_utf8(output.stdout).unwrap_or(text)
        }
        _ => text,
    }
}

/// Puts back every file that still holds what was tried.
fn undo(directory: &Path, journal: &Journal) -> Result<Vec<String>, String> {
    let mut undone = Vec::new();
    for (path, tried) in &journal.0 {
        let at = directory.join(path);
        if fs::read_to_string(&at).ok().as_ref() != Some(&tried.after) {
            continue;
        }
        match &tried.before {
            Some(before) => replace(&at, before)?,
            None => {
                fs::remove_file(&at).map_err(|error| format!("{path}: {error}"))?;
                // And the directory it was alone in. One that holds anything stays.
                let _ = at.parent().map(fs::remove_dir);
            }
        }
        undone.push(path.clone());
    }
    Ok(undone)
}

/// Runs this program again and reads the report it prints.
fn report(command: &str, args: &[String]) -> Result<Value, String> {
    let program = std::env::current_exe().map_err(|error| error.to_string())?;
    let output = Command::new(program)
        .arg(command)
        .args(args)
        .arg("--json")
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|error| error.to_string())?;
    serde_json::from_slice(&output.stdout).map_err(|_| {
        let said = String::from_utf8_lossy(&output.stderr);
        format!("{command} printed no report: {}", said.trim())
    })
}

fn texts(value: &Value) -> Vec<String> {
    let list = value.as_array().into_iter().flatten();
    list.filter_map(|item| item.as_str().map(str::to_owned))
        .collect()
}

/// The end of a test's output is where it says what failed.
fn end(text: &str, lines: usize) -> String {
    let all: Vec<&str> = text.lines().collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}

/// Why a check did not pass, as much as whoever mends it needs.
fn why(check: &Value) -> String {
    let mut lines: Vec<String> = Vec::new();
    // Where it stopped before any test this says why, and what the compiler said with it.
    lines.extend(check["error"].as_str().map(str::to_owned));
    for kind in ["tests", "checks"] {
        for one in check[kind].as_array().into_iter().flatten() {
            if one["status"] == "failed" {
                let said = end(one["output"].as_str().unwrap_or_default(), 60);
                lines.push(format!(
                    "{} failed:\n{said}",
                    one["id"].as_str().unwrap_or(kind)
                ));
            }
        }
    }
    lines.extend(texts(&check["next"]));
    lines.join("\n")
}

/// How the component differs from its spec, or nothing.
fn apart(compared: &Value) -> Option<String> {
    if compared["ok"] == true {
        return None;
    }
    let mut lines: Vec<String> = compared["error"]
        .as_str()
        .map(str::to_owned)
        .into_iter()
        .collect();
    for kind in ["problems", "differences"] {
        for finding in compared[kind].as_array().into_iter().flatten() {
            lines.extend(finding["text"].as_str().map(str::to_owned));
        }
    }
    for example in compared["examples"].as_array().into_iter().flatten() {
        if example["shown_by"].as_array().is_some_and(Vec::is_empty) {
            lines.push(format!(
                "no test makes exactly the calls of the example {}, from a fresh start and in its order",
                example["name"]
            ));
        }
    }
    Some(lines.join("\n"))
}

pub fn run(component: &str, args: &[String]) -> Result<i32, String> {
    let config = load_config(option(args, "config").unwrap_or(DEFAULT_CONFIG));
    let directory = config.directory.clone();
    let specs = super::read(&directory, None)?;
    let spec = specs
        .component(component)
        .filter(|_| is_name(component))
        .ok_or_else(|| {
            format!("no spec of {component}. Write {SPEC_DIR}/{component}.yaml first")
        })?;
    if let Some(problem) = specs.design().problems.first() {
        return Err(format!(
            "the spec is wrong: {}: {}",
            problem.spec, problem.text
        ));
    }
    let given = ["config", "store"]
        .iter()
        .filter_map(|name| Some(format!("--{name}={}", option(args, name)?)))
        .collect::<Vec<_>>();
    let journal_at = directory.join("target/velocity-spec-build.json");
    if let Ok(text) = fs::read_to_string(&journal_at) {
        let journal = serde_json::from_str(&text)
            .map_err(|error| format!("{}: {error}", journal_at.display()))?;
        let undone = undo(&directory, &journal)?;
        fs::remove_file(&journal_at).map_err(|error| error.to_string())?;
        if !undone.is_empty() {
            eprintln!(
                "put back what a build that was cut off left: {}",
                undone.join(", ")
            );
        }
    }

    let mut reply = String::new();
    std::io::stdin()
        .read_to_string(&mut reply)
        .map_err(|error| format!("standard input: {error}"))?;
    let edition = edition(&directory);
    let mut journal = Journal(BTreeMap::new());
    let mut wrong = Vec::new();
    for (path, text) in files(&reply)? {
        let at = place(&directory, &path)?;
        let before = fs::read_to_string(&at).ok();
        if path.ends_with(".rs") {
            let text = laid_out(text, &edition);
            wrong.extend(refused(&path, before.as_deref(), &text));
            journal.0.insert(
                path,
                Tried {
                    before,
                    after: text,
                },
            );
            continue;
        }
        // Policies. One that is there already is a decision somebody made.
        match (&before, velocity_core::compile_policy_yaml(&text)) {
            (Some(before), _) if before.trim() == text.trim() => continue,
            (Some(_), _) => wrong.push(format!(
                "{path} is there already, and this changes no policy. Leave it out. If the spec \
                 asks for another approval or limit, a person changes the policy"
            )),
            (None, Err(error)) => wrong.push(format!("{path}: {error}")),
            (None, Ok(compiled)) => {
                let id = &compiled.policy.transition;
                if spec.transitions.0.iter().all(|(known, _)| known != id) {
                    wrong.push(format!("{path} governs {id}, which is not in the spec"));
                }
            }
        }
        journal.0.insert(
            path,
            Tried {
                before,
                after: text,
            },
        );
    }
    journal
        .0
        .retain(|_, tried| tried.before.as_ref() != Some(&tried.after));
    if journal.0.is_empty() && wrong.is_empty() {
        wrong.push("nothing in it differs from the files that are there".into());
    }
    if !wrong.is_empty() {
        println!("nothing was written.\n{}", wrong.join("\n"));
        return Ok(1);
    }

    let forget = || {
        // The directory goes too when this made it: a workspace member has no `target` of its own.
        let removed = fs::remove_file(&journal_at).map_err(|error| error.to_string());
        let _ = fs::remove_dir(directory.join("target"));
        removed
    };
    let keep = serde_json::to_string(&journal).map_err(|error| error.to_string())?;
    fs::create_dir_all(directory.join("target")).map_err(|error| error.to_string())?;
    replace(&journal_at, &keep)?;
    let tried = (|| -> Result<(Value, Option<String>), String> {
        for (path, tried) in &journal.0 {
            let at = directory.join(path);
            if let Some(parent) = at.parent() {
                fs::create_dir_all(parent).map_err(|error| format!("{path}: {error}"))?;
            }
            replace(&at, &tried.after)?;
        }
        let check = report("check", &given)?;
        if check["ok"] != true {
            return Ok((
                Value::Null,
                Some(format!("the check failed.\n{}", why(&check))),
            ));
        }
        let mut asked = vec![component.to_owned()];
        asked.extend(given.iter().cloned());
        let differs = apart(&report("spec", &asked)?);
        let differs = differs.map(|text| format!("it is not what the spec says.\n{text}"));
        Ok((check, differs))
    })();
    let (check, failed) = tried.unwrap_or_else(|error| (Value::Null, Some(error)));
    if let Some(failed) = failed {
        undo(&directory, &journal)?;
        forget()?;
        println!("every file was put back. {failed}");
        return Ok(1);
    }
    forget()?;
    println!("{component} is built, the check passes and it is what its spec says.");
    for (path, tried) in &journal.0 {
        let word = if tried.before.is_some() {
            "changed"
        } else {
            "new"
        };
        println!("  {word}  {path}");
    }
    for test in check["tests"].as_array().into_iter().flatten() {
        for trace in test["traces"].as_array().into_iter().flatten() {
            let verdict = trace["verdict"].as_str().unwrap_or_default();
            if verdict != "unchanged" {
                println!(
                    "  trace {} {verdict}",
                    trace["name"].as_str().unwrap_or_default()
                );
            }
        }
    }
    let gaps = texts(&check["transitions_without_evidence"]);
    if !gaps.is_empty() {
        println!("  no test makes: {}", gaps.join(", "));
    }
    println!("Not shown: that a production binding works, or anything no test or example covers.");
    Ok(0)
}
