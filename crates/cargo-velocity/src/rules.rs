//! The rules an application is held to beyond its policies, against what a person accepted.
//!
//! The lists of forbidden calls in `clippy.toml` and the commands under `[[checks]]` are files
//! anybody can edit, and the lists can also be switched off from elsewhere: a `.clippy.toml`
//! that Clippy reads in their place, `[lints]` in `Cargo.toml`, flags in `.cargo/config.toml`
//! or in the environment. So what counts is what a person accepted at a terminal with
//! `bootstrap`, kept in the store beside the accepted composition. A check names every rule
//! that is gone since, and every switch that was not there, each time until a person accepts
//! again. Where nobody has accepted, a rule that is gone is named by the first check after it
//! went, and a switch by every check. Neither fails the run.
//!
//! What this does not see: a program put in the compiler's place, and a change to cargo or
//! Clippy themselves. It keeps an honest agent honest.
// file-kw: clippy toml disallowed lints allow rustflags loosen bypass baseline accepted

use crate::outside::{List, Place};
use crate::{VelocityConfig, effects, scaffold, workspace};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::{env, fs};
use velocity_store::Store;

/// The rules a person accepted at a terminal.
const ACCEPTED: List = List {
    reference: "rules/accepted",
    kind: "rules",
    subject: "rule",
};
const HELD: &str = "in force";
const OFF: &str = "switches rules off";

/// How a `[[checks]]` line is named, before its `<id>: <command>`.
const CHECKS: &str = "Velocity.toml [[checks]]: ";
const LISTS: [&str; 3] = [
    "disallowed-methods",
    "disallowed-types",
    "disallowed-macros",
];

/// The rules as they stand, each as `<file>: <rule>`.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct Rules {
    /// What the application is held to.
    held: BTreeSet<String>,
    /// What switches the lists of forbidden calls off, or a part of them.
    off: BTreeSet<String>,
}

/// How the rules differ from the accepted ones, or from the last check's.
#[derive(Debug, Default)]
pub struct Change {
    /// Rules that are gone, and what switches the lists off.
    pub loosened: Vec<String>,
    /// `[[checks]]` lines the last check did not have, as `<id>: <command>`.
    pub added: Vec<String>,
}

/// Reads the rules of the application and of the packages it is made of.
pub fn read(config: &VelocityConfig) -> Rules {
    let base = resolved(&config.directory);
    let mut rules = Rules::default();
    for check in &config.checks {
        let command = check.command.join(" ");
        rules
            .held
            .insert(format!("{CHECKS}{}: {command}", check.id));
        for flag in allowed(check.command.iter().map(String::as_str), true) {
            rules
                .off
                .insert(format!("{CHECKS}{}: {flag} in its command", check.id));
        }
    }
    let mut directories = packages(config);
    directories.extend([base.clone(), resolved(Path::new("."))]);
    let mut above = BTreeSet::new();
    for directory in &directories {
        let root = scaffold::workspace_above(directory).unwrap_or_else(|| directory.clone());
        let way: Vec<&Path> = directory
            .ancestors()
            .take_while(|at| at.starts_with(&root))
            .collect();
        lists(&way, &base, &mut rules);
        manifest(directory, &root, &base, &mut rules);
        above.extend(way.into_iter().map(Path::to_path_buf));
    }
    // Cargo reads its configuration from where it is started and every directory above that,
    // and from the home directory.
    above.extend(resolved(Path::new(".")).ancestors().map(Path::to_path_buf));
    let home = env::var_os("CARGO_HOME").map(PathBuf::from).or_else(|| {
        let home = env::var_os("HOME")?;
        Some(Path::new(&home).join(".cargo"))
    });
    let places: BTreeSet<PathBuf> = above
        .iter()
        .map(|directory| directory.join(".cargo"))
        .chain(home)
        .collect();
    for place in places {
        cargo_configuration(&place, &base, &mut rules);
    }
    environment(&mut rules);
    // With no list there is nothing to switch off.
    let listed = |rule: &String| {
        LISTS
            .iter()
            .any(|list| rule.contains(&format!(": {list} ")))
    };
    if !rules.held.iter().any(listed) {
        rules.off.clear();
    }
    rules
}

/// What Clippy finds on the way up from a package: the first file counts, and in one
/// directory that is `.clippy.toml`.
fn lists(way: &[&Path], base: &Path, rules: &mut Rules) {
    let mut first: Option<(String, BTreeSet<String>)> = None;
    for directory in way {
        for name in [".clippy.toml", "clippy.toml"] {
            let path = directory.join(name);
            let Some(table) = table(&path) else { continue };
            let name = named(&path, base);
            let lines = lines(&table);
            rules
                .held
                .extend(lines.iter().map(|line| format!("{name}: {line}")));
            match &first {
                None => first = Some((name, lines)),
                Some((read, has)) => {
                    let forbids = |line: &&String| LISTS.iter().any(|list| line.starts_with(list));
                    if lines.iter().filter(forbids).any(|line| !has.contains(line)) {
                        rules.off.insert(format!(
                            "{read}: Clippy reads it in place of {name}, and it leaves out calls that one forbids"
                        ));
                    }
                }
            }
        }
    }
}

/// The settings of one `clippy.toml`: each forbidden path, without its reason, and every
/// other key with its value. So a reordered list or a better reason is no difference.
fn lines(table: &toml::Table) -> BTreeSet<String> {
    let mut lines = BTreeSet::new();
    for (key, value) in table {
        match value.as_array() {
            Some(entries) if LISTS.contains(&key.replace('_', "-").as_str()) => {
                for entry in entries {
                    let path = entry.as_str().or_else(|| entry.get("path")?.as_str());
                    lines.insert(format!("{} {}", key.replace('_', "-"), path.unwrap_or("?")));
                }
            }
            _ => {
                lines.insert(format!("{key} = {value}"));
            }
        }
    }
    lines
}

/// `[lints.clippy]` of a package, or of the workspace when the package takes its lints there.
fn manifest(directory: &Path, root: &Path, base: &Path, rules: &mut Rules) {
    let path = directory.join("Cargo.toml");
    let Some(package) = table(&path) else { return };
    let Some(lints) = package.get("lints") else {
        return;
    };
    let shared = lints.get("workspace").and_then(toml::Value::as_bool) == Some(true);
    let (path, lints, section) = if shared {
        let path = root.join("Cargo.toml");
        let lints = table(&path).and_then(|all| all.get("workspace")?.get("lints").cloned());
        (path, lints, "[workspace.lints.clippy]")
    } else {
        (path, Some(lints.clone()), "[lints.clippy]")
    };
    let clippy = lints
        .as_ref()
        .and_then(|lints| lints.get("clippy")?.as_table());
    for (lint, level) in clippy.into_iter().flatten() {
        let level = level.as_str().or_else(|| level.get("level")?.as_str());
        if level == Some("allow") && effects::switches_lists_off(&format!("clippy::{lint}")) {
            rules.off.insert(format!(
                "{}: {lint} = \"allow\" under {section}",
                named(&path, base)
            ));
        }
    }
}

/// What a `.cargo` directory says that keeps Clippy from the lists.
fn cargo_configuration(place: &Path, base: &Path, rules: &mut Rules) {
    // Cargo takes the old name first when both are there.
    let Some((path, table)) = ["config", "config.toml"]
        .iter()
        .find_map(|name| Some((place.join(name), table(&place.join(name))?)))
    else {
        return;
    };
    let mut off = |what: String| {
        rules.off.insert(format!("{}: {what}", named(&path, base)));
    };
    let build = table.get("build").map(|build| ("build".to_owned(), build));
    let targets = table.get("target").and_then(toml::Value::as_table);
    let targets = targets
        .into_iter()
        .flatten()
        .map(|(name, target)| (format!("target.{name}"), target));
    for (section, settings) in build.into_iter().chain(targets) {
        let flags: Vec<&str> = match settings.get("rustflags") {
            Some(toml::Value::String(flags)) => flags.split_whitespace().collect(),
            Some(toml::Value::Array(flags)) => flags.iter().filter_map(|f| f.as_str()).collect(),
            _ => continue,
        };
        for flag in allowed(flags.into_iter(), false) {
            off(format!("{flag} in rustflags under [{section}]"));
        }
    }
    for variable in ["CLIPPY_CONF_DIR", "CLIPPY_ARGS"] {
        if table
            .get("env")
            .is_some_and(|env| env.get(variable).is_some())
        {
            off(format!("{variable} under [env]"));
        }
    }
    if table
        .get("alias")
        .is_some_and(|alias| alias.get("clippy").is_some())
    {
        off("clippy under [alias], which runs in place of Clippy".into());
    }
}

/// The same from the environment the check was started in.
fn environment(rules: &mut Rules) {
    let mut off = |what: String| {
        rules.off.insert(format!("the environment: {what}"));
    };
    if env::var_os("CLIPPY_CONF_DIR").is_some() {
        off("CLIPPY_CONF_DIR".into());
    }
    for variable in [
        "RUSTFLAGS",
        "CARGO_BUILD_RUSTFLAGS",
        "CARGO_ENCODED_RUSTFLAGS",
    ] {
        let flags = env::var(variable).unwrap_or_default();
        let flags = flags.split(|c: char| c.is_whitespace() || c == '\u{1f}');
        for flag in allowed(flags.filter(|flag| !flag.is_empty()), false) {
            off(format!("{flag} in {variable}"));
        }
    }
}

/// The flags of a compiler command that allow a list of forbidden calls or a group it is in.
/// `warnings` counts only where it comes `after` the `-D warnings` of a `[[checks]]` command.
fn allowed<'a>(flags: impl Iterator<Item = &'a str>, after: bool) -> Vec<String> {
    let mut found = Vec::new();
    let mut flags = flags.peekable();
    while let Some(flag) = flags.next() {
        let (name, joined) = match flag.split_once('=') {
            Some((name, value)) => (name, Some(value)),
            None if flag.starts_with("-A") && flag.len() > 2 => ("-A", Some(&flag[2..])),
            None => (flag, None),
        };
        if !matches!(name, "-A" | "--allow" | "--cap-lints") {
            continue;
        }
        let Some(value) = joined.or_else(|| flags.peek().copied()) else {
            continue;
        };
        for lint in value.split(',') {
            let off = match name {
                "--cap-lints" => matches!(lint, "allow" | "warn"),
                _ => effects::switches_lists_off(lint) || (after && lint == "warnings"),
            };
            if off {
                found.push(format!("{name} {lint}"));
            }
        }
    }
    found
}

/// Where the packages the application's tests, composition and checks name are.
fn packages(config: &VelocityConfig) -> BTreeSet<PathBuf> {
    let tests = config.tests.iter().filter_map(|test| test.package.as_ref());
    let composition = config.composition.iter().filter_map(|c| c.package.as_ref());
    let names: BTreeSet<&str> = tests.chain(composition).map(String::as_str).collect();
    let here = resolved(Path::new("."));
    if names.is_empty() || !here.ancestors().any(|at| at.join("Cargo.toml").is_file()) {
        return BTreeSet::new();
    }
    workspace(false)["packages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|package| package["name"].as_str().is_some_and(|n| names.contains(n)))
        .filter_map(|package| Path::new(package["manifest_path"].as_str()?).parent())
        .map(resolved)
        .collect()
}

fn table(path: &Path) -> Option<toml::Table> {
    fs::read_to_string(path).ok()?.parse().ok()
}

/// The whole path. The directory of a bare `Velocity.toml` is empty, and is this one.
fn resolved(path: &Path) -> PathBuf {
    let path = match path.as_os_str().is_empty() {
        true => Path::new("."),
        false => path,
    };
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// A file as it is named from the directory of `Velocity.toml`, so that it has one name
/// wherever the check is started.
fn named(path: &Path, base: &Path) -> String {
    for (up, above) in base.ancestors().enumerate() {
        // Past the directories a project is in, a whole path says more than a row of dots.
        if up > 3 {
            break;
        }
        if let Ok(inside) = path.strip_prefix(above) {
            return format!("{}{}", "../".repeat(up), inside.display());
        }
    }
    path.display().to_string()
}

/// The rules a person accepted for this store, or nothing when nobody has yet.
pub fn accepted(store: &Store) -> Result<Option<Rules>, String> {
    let Some(places) = ACCEPTED.accepted(store)? else {
        return Ok(None);
    };
    let mut rules = Rules::default();
    for place in places {
        match place.reason == OFF {
            true => rules.off.insert(place.path),
            false => rules.held.insert(place.path),
        };
    }
    Ok(Some(rules))
}

/// Records the rules as accepted, and says what that lets go. Only `bootstrap` calls this, and
/// only for a person at a terminal.
pub fn accept(store: &Store, rules: &Rules) -> Result<Vec<String>, String> {
    let before = accepted(store)?;
    let place = |rule: &String, reason: &str| Place {
        path: rule.clone(),
        reason: reason.to_owned(),
    };
    let held = rules.held.iter().map(|rule| place(rule, HELD));
    let off = rules.off.iter().map(|rule| place(rule, OFF));
    ACCEPTED.accept(store, &held.chain(off).collect::<Vec<_>>())?;
    let mut said = vec![format!("accepted rules: {} in force", rules.held.len())];
    let let_go = before.map_or_else(
        || rules.off.iter().cloned().collect(),
        |before| loosened(&before, rules),
    );
    said.extend(
        let_go
            .iter()
            .map(|rule| format!("accepted without: {rule}")),
    );
    Ok(said)
}

/// What `now` no longer holds the application to, and what switches it off that did not before.
pub fn loosened(accepted: &Rules, now: &Rules) -> Vec<String> {
    let gone = accepted.held.difference(&now.held);
    gone.chain(now.off.difference(&accepted.off))
        .cloned()
        .collect()
}

/// How the rules changed: against the accepted ones on every check, and against the last
/// check's for what nobody has accepted. It leaves the rules in the store's directory for the
/// next check.
pub fn changed(now: &Rules, accepted: Option<&Rules>, store_dir: &str) -> Change {
    let path = Path::new(store_dir).join("rules.json");
    let last: Option<Rules> = fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok());
    let nothing = Rules::default();
    let mut gone: BTreeSet<String> = loosened(accepted.unwrap_or(&nothing), now)
        .into_iter()
        .collect();
    let mut added = Vec::new();
    if let Some(last) = &last {
        gone.extend(last.held.difference(&now.held).cloned());
        let new = now.held.difference(&last.held);
        added.extend(new.filter_map(|rule| Some(rule.strip_prefix(CHECKS)?.to_owned())));
    }
    if last.as_ref() != Some(now)
        && let Ok(bytes) = serde_json::to_vec(now)
    {
        // Failing to write it only means that the next check has less to compare with.
        let _ = fs::write(path, bytes);
    }
    Change {
        loosened: gone.into_iter().collect(),
        added,
    }
}

/// The step for what a check found loosened.
pub fn step(loosened: &[String], accepted: bool, store_dir: &str) -> String {
    let more = loosened.len().saturating_sub(4);
    let mut named = loosened[..loosened.len() - more].join("; ");
    if more > 0 {
        named.push_str(&format!("; and {more} more"));
    }
    let (what, rest) = match accepted {
        true => (
            "are less than a person accepted",
            "Nothing an agent runs clears this; a person accepts the change",
        ),
        false => (
            "are less than they were, or are switched off",
            "No person has accepted the rules yet, so a line that is gone is said once; a person accepts them",
        ),
    };
    format!(
        "the rules this application is held to {what} ({named}): put back what is gone and remove what switches them off, unless you were asked for it, and name it to the person either way. A pass says less until then. {rest} at a terminal with `cargo velocity bootstrap {store_dir} <Velocity.toml>`"
    )
}
