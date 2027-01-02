//! `cargo velocity secure`: the security gate.
//!
//! A separate command from `check`, run before a push or a release and not after every edit.
//! It runs a set of scanners and writes one report. A scanner is built in, or it is a tool
//! `[[secure.tools]]` declares: an external command whose output is SARIF or JSON lines.
//!
//! Three things here are a person's and not an agent's. Which commands the gate runs and what
//! it fails on: a `[secure]` table counts for what a person accepted at a terminal with
//! `bootstrap`, kept under `security/accepted`, and a tool that is not in that list is not
//! started. Whether a finding is acceptable: only `waive`, at a terminal, records that. And a
//! scanner that did not run is reported as not run, never as a pass.
//!
//! What the gate gives is evidence for some technical tasks of the SSDF. It does not say an
//! organisation follows the framework, and nothing it prints may.
// file-kw: security gate audit vulnerability scan sast release
pub mod scanners;
pub mod secrets;
pub mod source;
pub mod ssdf;
pub mod tools;
pub mod waiver;

#[cfg(test)]
mod tests;

use crate::VelocityConfig;
use scanners::{Context, Found, Scanned};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;
use velocity_core::security::{
    ACCEPTED_KIND, ACCEPTED_REF, Finding, FindingState, Inputs, RUN_KIND, RUN_REF, Run, Severity,
    WaiverCounts, WaiverState,
};
use velocity_store::{Object, ObjectId, ObjectKind, Store};

/// How long a declared tool may take unless its entry says.
const TOOL_TIMEOUT_SECS: u64 = 300;

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

/// The `[secure]` table of `Velocity.toml`.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// The lowest severity that fails the gate: `critical`, `high`, `medium` or `low`.
    /// `high` when absent.
    fail_on: Option<Severity>,
    /// The SSDF version the report is laid against.
    ssdf: Option<String>,
    /// Built binaries to hash, relative to `Velocity.toml`. The gate builds nothing.
    #[serde(default)]
    binaries: Vec<String>,
    /// A severity for one rule, by `<scanner>/<rule>`.
    #[serde(default)]
    severity: BTreeMap<String, Severity>,
    #[serde(default)]
    tools: Vec<Tool>,
}

/// One `[[secure.tools]]` entry: an external command that reports findings.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Tool {
    pub id: String,
    /// An argument vector. It is started directly, with no shell, in the directory of
    /// `Velocity.toml`, with standard input closed. `{out}` in an argument is replaced with a
    /// file in a fresh temporary directory.
    pub command: Vec<String>,
    /// `sarif` or `jsonl`.
    pub format: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ssdf: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub severity: Option<ToolSeverity>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_secs: Option<u64>,
    /// Exit codes that mean the tool ran. `[0, 1]` when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ran_exit: Option<Vec<i32>>,
    /// Read and kept, and not used yet: a tool runs on every gate run.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inputs: Vec<String>,
    /// Arguments to add under `--offline`. Without them the tool does not run offline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offline: Option<Vec<String>>,
}

/// One severity for everything a tool reports, or one for each of its rules.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(untagged)]
pub enum ToolSeverity {
    All(Severity),
    ByRule(BTreeMap<String, Severity>),
}

/// What of `[secure]` a person accepts: everything that decides what runs and what fails.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Accepted {
    kind: String,
    pub fail_on: Severity,
    pub severity: BTreeMap<String, Severity>,
    pub tools: Vec<Tool>,
}

impl Accepted {
    /// What a project that declares nothing has: no tools, no overrides, and `high`. A store
    /// in which nobody accepted anything holds exactly this.
    fn nothing() -> Self {
        Self {
            kind: ACCEPTED_KIND.to_owned(),
            fail_on: Severity::High,
            severity: BTreeMap::new(),
            tools: Vec::new(),
        }
    }
}

impl Config {
    /// What the file declares, with the tools in id order.
    pub fn declared(&self) -> Accepted {
        let mut tools = self.tools.clone();
        tools.sort_by(|left, right| left.id.cmp(&right.id));
        Accepted {
            kind: ACCEPTED_KIND.to_owned(),
            fail_on: self.fail_on.unwrap_or(Severity::High),
            severity: self.severity.clone(),
            tools,
        }
    }

    /// Whether the table is one the gate can follow. An entry that cannot be read stops the
    /// gate: a scanner list nobody can read has not been checked.
    pub fn validate(&self) -> Result<ssdf::Table, String> {
        let table = ssdf::table(self.ssdf.as_deref().unwrap_or(ssdf::DEFAULT))?;
        if self.fail_on == Some(Severity::Info) {
            return Err(
                "[secure] fail_on = \"info\": expected critical, high, medium or low".into(),
            );
        }
        let mut seen = BTreeSet::new();
        for tool in &self.tools {
            let id = &tool.id;
            let plain = !id.is_empty()
                && id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'));
            if !plain {
                return Err(format!(
                    "[[secure.tools]] id = {id:?}: an id is letters, digits, - and _"
                ));
            }
            if scanners::BUILT_IN.iter().any(|(known, _)| known == id) || id == ssdf::GATE.0 {
                return Err(format!(
                    "[[secure.tools]] id = {id:?} is the name of a built-in scanner"
                ));
            }
            if !seen.insert(id) {
                return Err(format!("[[secure.tools]] id = {id:?} is declared twice"));
            }
            if tool.command.first().is_none_or(String::is_empty) {
                return Err(format!("[[secure.tools]] {id}: `command` names no program"));
            }
            if !matches!(tool.format.as_str(), "sarif" | "jsonl") {
                return Err(format!(
                    "[[secure.tools]] {id}: format = {:?}: expected sarif or jsonl",
                    tool.format
                ));
            }
            if let Some(unknown) = tool.ssdf.iter().find(|task| !table.knows(task)) {
                return Err(format!(
                    "[[secure.tools]] {id}: ssdf names {unknown:?}, which is not a task of SSDF {}",
                    table.version
                ));
            }
            if tool.timeout_secs == Some(0) {
                return Err(format!(
                    "[[secure.tools]] {id}: timeout_secs must be above 0"
                ));
            }
        }
        for key in self.severity.keys() {
            if !key.contains('/') {
                return Err(format!(
                    "[secure.severity] {key:?}: a rule is written <scanner>/<rule>"
                ));
            }
        }
        Ok(table)
    }
}

/// The `[secure]` table a person accepted for this store, or nothing when nobody has.
pub fn accepted(store: &Store) -> Result<Option<Accepted>, String> {
    let Some(id) = store.read_ref(ACCEPTED_REF).map_err(text)? else {
        return Ok(None);
    };
    let object = store.get(&id).map_err(text)?;
    let held: Accepted = serde_json::from_slice(&object.payload).map_err(text)?;
    if object.kind != ObjectKind::Manifest || held.kind != ACCEPTED_KIND {
        return Err(format!("{ACCEPTED_REF} does not hold a [secure] table"));
    }
    Ok(Some(held))
}

/// Records the table as accepted. Only `bootstrap` calls this, and only for a person at a
/// terminal.
pub fn accept(store: &Store, table: &Accepted) -> Result<ObjectId, String> {
    let id = store
        .put(&Object {
            kind: ObjectKind::Manifest,
            payload: serde_json::to_vec(table).map_err(text)?,
        })
        .map_err(text)?;
    let before = store.read_ref(ACCEPTED_REF).map_err(text)?;
    if before.as_ref() != Some(&id) {
        store
            .compare_and_swap_ref(ACCEPTED_REF, before.as_ref(), &id)
            .map_err(text)?;
    }
    Ok(id)
}

/// How the declared table differs from the accepted one, one line for each difference.
pub fn change(held: &Accepted, declared: &Accepted) -> Vec<String> {
    let mut lines = Vec::new();
    if held.fail_on != declared.fail_on {
        lines.push(format!(
            "changed fail_on: it was {} and is {}",
            held.fail_on.word(),
            declared.fail_on.word()
        ));
    }
    for (rule, severity) in &declared.severity {
        match held.severity.get(rule) {
            None => lines.push(format!("added severity {rule} = {}", severity.word())),
            Some(was) if was != severity => lines.push(format!(
                "changed severity {rule}: it was {} and is {}",
                was.word(),
                severity.word()
            )),
            Some(_) => {}
        }
    }
    for (rule, severity) in &held.severity {
        if !declared.severity.contains_key(rule) {
            lines.push(format!("removed severity {rule} = {}", severity.word()));
        }
    }
    let find = |tools: &[Tool], id: &str| tools.iter().find(|tool| tool.id == id).cloned();
    for tool in &declared.tools {
        match find(&held.tools, &tool.id) {
            None => lines.push(format!(
                "added tool {}: {}",
                tool.id,
                tool.command.join(" ")
            )),
            Some(was) if was.command != tool.command => lines.push(format!(
                "changed tool {}: its command was `{}` and is `{}`",
                tool.id,
                was.command.join(" "),
                tool.command.join(" ")
            )),
            Some(was) if was != *tool => lines.push(format!(
                "changed tool {}: its command is the same and its other settings are not",
                tool.id
            )),
            Some(_) => {}
        }
    }
    for tool in &held.tools {
        if find(&declared.tools, &tool.id).is_none() {
            lines.push(format!(
                "removed tool {}: {}",
                tool.id,
                tool.command.join(" ")
            ));
        }
    }
    lines
}

/// The step put first when the file is not what a person accepted.
pub fn changed_step(lines: &[String], store_dir: &str, config_path: &str) -> String {
    format!(
        "[secure] in Velocity.toml is not what a person accepted ({}). Which commands the gate runs and what it fails on is a person's decision: a tool that was added or changed is not started, and a looser threshold or severity is not followed. Tell the person, who accepts it at a terminal with `cargo velocity bootstrap {store_dir} {config_path}`. Do not run it",
        lines.join("; ")
    )
}

/// What the gate was asked to do.
pub struct Options {
    /// The scanners to run, when not all of them.
    pub only: Option<Vec<String>>,
    pub offline: bool,
    pub strict: bool,
    /// Seconds since the epoch.
    pub now: u64,
    pub store_dir: String,
    pub config_path: String,
}

/// What one gate run came to.
pub struct Gate {
    pub run: Run,
    pub revision: String,
    /// The run before this one, when this one differs from it.
    pub previous: Option<String>,
    pub next: Vec<String>,
    /// How long each scanner took.
    pub elapsed_ms: BTreeMap<String, u64>,
    /// Whether the command succeeds: `run.ok`, and under `--strict` also complete and
    /// accepted.
    pub passed: bool,
}

/// The first 16 hex characters of a hash over the scanner, the rule and the anchor.
fn identity(scanner: &str, rule: &str, anchor: &str) -> String {
    let mut id = crate::hash_bytes(format!("{scanner}\0{rule}\0{anchor}").as_bytes());
    id.truncate(16);
    id
}

/// A hash of the policies as compiled, for telling whether one changed since a run.
pub fn policies_hash(config: &VelocityConfig) -> Option<String> {
    let mut compiled = crate::compiled_policies(config).ok()?;
    compiled.sort();
    let joined: Vec<String> = compiled
        .into_iter()
        .map(|(id, transition, hash)| format!("{id} {transition} {hash}"))
        .collect();
    Some(crate::hash_bytes(joined.join("\n").as_bytes()))
}

/// What a run depended on that `check` can compare cheaply.
pub fn inputs(config: &VelocityConfig) -> Inputs {
    let declared = serde_json::json!({
        "accepted": config.secure.declared(),
        "binaries": config.secure.binaries,
        "ssdf": config.secure.ssdf,
    });
    Inputs {
        cargo_lock: scanners::upward(&config.directory, "Cargo.lock")
            .and_then(|path| std::fs::read(path).ok())
            .map(|bytes| crate::hash_bytes(&bytes)),
        policies: policies_hash(config),
        secure: crate::hash_bytes(declared.to_string().as_bytes()),
    }
}

fn policies(config: &VelocityConfig) -> Result<Vec<velocity_core::Policy>, String> {
    let mut paths = crate::discovered_policies(&config.directory)?;
    paths.extend(config.policies.iter().map(|file| file.path.clone().into()));
    paths
        .iter()
        .map(|path| {
            let source = std::fs::read_to_string(path)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            velocity_core::compile_policy_yaml(&source)
                .map(|compiled| compiled.policy)
                .map_err(|error| format!("{}: {error}", path.display()))
        })
        .collect()
}

/// The traces of every test's latest result, as text.
fn stored_traces(store: &Store) -> Vec<scanners::Trace> {
    let mut traces = Vec::new();
    for (name, id) in store.refs().unwrap_or_default() {
        let Some(test) = name.strip_prefix("verification/") else {
            continue;
        };
        let Some(result) = store
            .get(&id)
            .ok()
            .and_then(|object| serde_json::from_slice::<crate::StoredResult>(&object.payload).ok())
        else {
            continue;
        };
        for (name, trace) in &result.traces {
            if let Ok(value) = crate::trace_json(store, trace) {
                traces.push(scanners::Trace {
                    test: test.to_owned(),
                    name: name.clone(),
                    text: crate::trace_text(&value),
                });
            }
        }
    }
    traces
}

fn context<'a>(
    config: &'a VelocityConfig,
    store: &Store,
    options: &Options,
    wanted: &dyn Fn(&str) -> bool,
) -> Result<Context<'a>, String> {
    let current = store.read_ref(crate::CURRENT_REF).map_err(text)?;
    let composition = current.as_ref().and_then(|id| {
        let object = store.get(id).ok()?;
        (object.kind == ObjectKind::Composition).then_some(())?;
        Some((
            id.as_str().to_owned(),
            serde_json::from_slice(&object.payload).ok()?,
        ))
    });
    let places = crate::outside::declared(config);
    let outside_accepted = match crate::outside::accepted(store)? {
        Some(held) => crate::outside::change(&held, &places).is_empty(),
        None => places.is_empty(),
    };
    let mut commands: Vec<(String, Vec<String>)> = config
        .checks
        .iter()
        .map(|check| (format!("check:{}", check.id), check.command.clone()))
        .collect();
    commands.extend(
        config
            .tests
            .iter()
            .filter(|test| !test.command.is_empty())
            .map(|test| (format!("test:{}", test.id), test.command.clone())),
    );
    let reads_source = ["secrets-source", "crypto", "unsafe"]
        .iter()
        .any(|id| wanted(id));
    Ok(Context {
        directory: if config.directory.as_os_str().is_empty() {
            ".".into()
        } else {
            config.directory.clone()
        },
        offline: options.offline,
        binaries: &config.secure.binaries,
        outside: places.into_iter().map(|place| place.path).collect(),
        commands,
        files: if reads_source {
            scanners::files(&config.directory)
        } else {
            Vec::new()
        },
        traces: if wanted("secrets-traces") {
            stored_traces(store)
        } else {
            Vec::new()
        },
        composition_accepted: current.is_some()
            && store.read_ref(crate::ACCEPTED_REF).map_err(text)? == current,
        composition,
        outside_accepted,
        policies: policies(config),
    })
}

/// Runs one declared tool. Only called for an entry that is what a person accepted.
fn run_tool(tool: &Tool, context: &Context) -> Scanned {
    let started = std::time::Instant::now();
    let mut scanned = Scanned::new(&tool.id, "tool", tool.ssdf.clone());
    scanned.scanner.command = Some(tool.command.clone());
    let mut command = tool.command.clone();
    if context.offline {
        match &tool.offline {
            Some(arguments) => command.extend(arguments.iter().cloned()),
            None => return scanned.not_run("offline", None),
        }
    }
    let Ok(temporary) = tempfile::tempdir() else {
        return scanned.error("no temporary directory could be made".into());
    };
    let report = temporary.path().join("report");
    let writes_file = command.iter().any(|argument| argument.contains("{out}"));
    for argument in &mut command {
        *argument = argument.replace("{out}", &report.to_string_lossy());
    }
    if !tools::installed(&command, &context.directory) {
        return scanned.not_run("not_installed", None);
    }
    let timeout = Duration::from_secs(tool.timeout_secs.unwrap_or(TOOL_TIMEOUT_SECS));
    let scanned = match tools::run(&command, &context.directory, timeout) {
        tools::Outcome::NotInstalled => scanned.not_run("not_installed", None),
        tools::Outcome::Timeout => scanned.not_run(
            "timeout",
            Some(format!(
                "it was stopped after {} seconds",
                timeout.as_secs()
            )),
        ),
        tools::Outcome::Failed(error) => scanned.error(error),
        tools::Outcome::Ran { code, stdout, .. } => {
            let ran = tool.ran_exit.as_deref().unwrap_or(&[0, 1]);
            let output = if writes_file {
                std::fs::read(&report)
                    .map_err(|error| format!("it wrote no report where {{out}} was: {error}"))
            } else {
                Ok(stdout)
            };
            match (code, output) {
                (Some(code), _) if !ran.contains(&code) => scanned.error(format!(
                    "it exited with {code}, which is not among the codes that mean it ran ({ran:?})"
                )),
                (None, _) => scanned.error("it was stopped by a signal".into()),
                (_, Err(error)) => scanned.error(error),
                (_, Ok(bytes)) => {
                    let read = if tool.format == "sarif" {
                        tools::sarif(&bytes, &context.directory)
                    } else {
                        tools::jsonl(&bytes)
                    };
                    match read {
                        Err(error) => scanned.error(error),
                        Ok(read) => {
                            let (fixed, by_rule) = match &tool.severity {
                                Some(ToolSeverity::All(severity)) => {
                                    (Some(*severity), BTreeMap::new())
                                }
                                Some(ToolSeverity::ByRule(rules)) => (None, rules.clone()),
                                None => (None, BTreeMap::new()),
                            };
                            scanned.scanner.tool = read.tool;
                            scanned.suppressed = read.suppressed;
                            if read.dropped > 0 {
                                scanned.scanner.note =
                                    Some(format!("{} further results were not read", read.dropped));
                            }
                            scanned.found = read
                                .results
                                .into_iter()
                                .map(|raw| {
                                    scanners::of_raw(raw, &context.directory, fixed, &by_rule)
                                })
                                .collect();
                            scanned
                        }
                    }
                }
            }
        }
    };
    let mut scanned = scanned.settled();
    scanned.elapsed_ms = started.elapsed().as_millis() as u64;
    scanned
}

/// Takes the refused licences out of `failing` when no `deny.toml` says which are allowed, and
/// says so once. cargo-deny then refuses every licence there is, so they are one open question
/// and not that many things to repair.
fn licences_undecided<'a>(
    failing: Vec<&'a Finding>,
    directory: &std::path::Path,
) -> (Option<String>, Vec<&'a Finding>) {
    if scanners::deny_config(directory).is_some() {
        return (None, failing);
    }
    let (licences, rest): (Vec<_>, Vec<_>) = failing
        .into_iter()
        .partition(|finding| finding.scanner == "supply-chain" && finding.rule == "l:rejected");
    let step = (!licences.is_empty()).then(|| {
        format!(
            "repair: there is no deny.toml, so cargo-deny accepts no licence, and {} of the open findings are l:rejected. Which licences are allowed is a person's decision: ask which, and list them under [licenses] in a deny.toml beside Cargo.toml. A crate of your own that is not published is left out with `publish = false` in its Cargo.toml and `ignore = true` under [licenses.private]",
            licences.len()
        )
    });
    (step, rest)
}

/// How to get a tool the gate knows the name of.
fn install_line(scanner: &str) -> Option<&'static str> {
    Some(match scanner {
        "advisories" | "supply-chain" => "cargo install cargo-deny",
        "sbom" => "cargo install cargo-cyclonedx",
        "vet" => "cargo install cargo-vet",
        _ => return None,
    })
}

/// Runs the gate and stores the run.
pub fn gate(config: &VelocityConfig, store: &Store, options: &Options) -> Result<Gate, String> {
    let table = config.secure.validate()?;
    let declared = config.secure.declared();
    let held = accepted(store)?.unwrap_or_else(Accepted::nothing);
    let secure_change = change(&held, &declared);
    if let Some(only) = &options.only {
        let known = |id: &String| {
            scanners::BUILT_IN.iter().any(|(known, _)| known == id)
                || declared.tools.iter().any(|tool| tool.id == *id)
        };
        if let Some(unknown) = only.iter().find(|id| !known(id)) {
            return Err(format!(
                "--only names {unknown}, which is neither a built-in scanner ({}) nor a tool [[secure.tools]] declares",
                scanners::BUILT_IN.map(|(id, _)| id).join(", ")
            ));
        }
    }
    let wanted = |id: &str| {
        options
            .only
            .as_ref()
            .is_none_or(|only| only.iter().any(|named| named == id))
    };
    let previous = waiver::latest_run(store).ok().flatten();
    let context = context(config, store, options, &wanted)?;

    // The scanners that start a command run beside each other and beside the ones that read
    // what is already here.
    let mut scanned: Vec<Scanned> = std::thread::scope(|scope| {
        let context = &context;
        let commands: Vec<_> = scanners::COMMANDS
            .iter()
            .filter(|id| wanted(id))
            .map(|id| (*id, scope.spawn(move || scanners::command(id, context))))
            .collect();
        let tools: Vec<_> = declared
            .tools
            .iter()
            .filter(|tool| wanted(&tool.id) && held.tools.contains(tool))
            .map(|tool| {
                (
                    tool.id.as_str(),
                    scope.spawn(move || run_tool(tool, context)),
                )
            })
            .collect();
        let mut done: BTreeMap<String, Scanned> = BTreeMap::new();
        for (id, _) in scanners::BUILT_IN {
            if !wanted(id) {
                done.insert(id.to_owned(), scanners::skipped(id));
            } else if !scanners::COMMANDS.contains(&id) {
                done.insert(id.to_owned(), scanners::in_process(id, context));
            }
        }
        for (id, handle) in commands.into_iter().chain(tools) {
            let scanned = handle.join().unwrap_or_else(|_| {
                Scanned::new(id, "builtin", Vec::new())
                    .error("the scanner stopped unexpectedly".into())
            });
            done.insert(id.to_owned(), scanned);
        }
        let mut ordered: Vec<Scanned> = scanners::BUILT_IN
            .iter()
            .filter_map(|(id, _)| done.remove(*id))
            .collect();
        for tool in &declared.tools {
            ordered.push(done.remove(&tool.id).unwrap_or_else(|| {
                let unstarted = Scanned::new(&tool.id, "tool", tool.ssdf.clone());
                let mut unstarted = if wanted(&tool.id) {
                    unstarted.not_run("not_accepted", None)
                } else {
                    unstarted.not_run("skipped", None)
                };
                unstarted.scanner.command = Some(tool.command.clone());
                unstarted
            }));
        }
        ordered
    });

    // Findings, each with its identity.
    let mut findings: Vec<Finding> = Vec::new();
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    let mut elapsed_ms = BTreeMap::new();
    let mut evidence = velocity_core::security::Evidence::default();
    let mut tool_suppressed = Vec::new();
    let earlier: BTreeMap<&str, u64> = previous
        .iter()
        .flat_map(|(_, run)| &run.findings)
        .map(|finding| (finding.id.as_str(), finding.first_seen))
        .collect();
    for one in &mut scanned {
        elapsed_ms.insert(one.scanner.id.clone(), one.elapsed_ms);
        tool_suppressed.extend(one.suppressed.drain(..).map(|line| {
            if line.starts_with(&format!("{}: ", one.scanner.id)) {
                line
            } else {
                format!("{}: {line}", one.scanner.id)
            }
        }));
        let from = std::mem::take(&mut one.evidence);
        if let Some(sbom) = from.sbom {
            // The scanner hands over the document; what the run names is the stored object.
            let id = store
                .put(&Object {
                    kind: ObjectKind::Manifest,
                    payload: sbom.into_bytes(),
                })
                .map_err(text)?;
            evidence.sbom = Some(id.as_str().to_owned());
        }
        evidence.surface = evidence.surface.or(from.surface);
        evidence.binaries.extend(from.binaries);
        evidence.unsafe_code.extend(from.unsafe_code);
        evidence.crypto.extend(from.crypto);
        for Found {
            rule,
            severity,
            title,
            message,
            subject,
            at,
            version,
            anchor,
            repair,
        } in std::mem::take(&mut one.found)
        {
            let base = identity(&one.scanner.id, &rule, &anchor);
            let count = seen.entry(base.clone()).or_default();
            *count += 1;
            let id = if *count == 1 {
                base
            } else {
                format!("{base}-{count}")
            };
            // A person may move one rule up or down; it counts where it was accepted.
            let key = format!("{}/{rule}", one.scanner.id);
            let severity = match (declared.severity.get(&key), held.severity.get(&key)) {
                (Some(now), Some(was)) if now == was => *now,
                _ => severity,
            };
            findings.push(Finding {
                first_seen: earlier.get(id.as_str()).copied().unwrap_or(options.now),
                id,
                scanner: one.scanner.id.clone(),
                rule,
                severity,
                title,
                message,
                subject,
                at,
                version,
                ssdf: one.scanner.ssdf.clone(),
                state: FindingState::Open,
                waiver: None,
                repair,
            });
        }
    }
    tool_suppressed.sort();
    tool_suppressed.dedup();
    findings.sort_by(|left, right| {
        right
            .severity
            .cmp(&left.severity)
            .then_with(|| left.scanner.cmp(&right.scanner))
            .then_with(|| left.id.cmp(&right.id))
    });

    // Waivers. One that no longer covers its finding is said, not followed.
    let mut waivers = WaiverCounts::default();
    let mut lapsed = Vec::new();
    for (id, object, held) in waiver::all(store)? {
        let finding = findings.iter_mut().find(|finding| finding.id == id);
        let (state, why) = waiver::standing(&held, finding.as_deref(), options.now);
        match state {
            WaiverState::Standing => {
                waivers.standing += 1;
                if held
                    .valid_thru
                    .is_some_and(|end| end <= options.now + waiver::SOON)
                {
                    waivers.expiring_soon.push(id.clone());
                }
            }
            WaiverState::Expired => waivers.expired += 1,
            WaiverState::Void => waivers.void += 1,
            WaiverState::Revoked => waivers.revoked += 1,
            WaiverState::Orphaned => waivers.orphaned += 1,
        }
        if let Some(finding) = finding {
            match state {
                WaiverState::Standing => {
                    finding.state = FindingState::Waived;
                    finding.waiver = Some(object.as_str().to_owned());
                }
                WaiverState::Expired => {
                    finding.state = FindingState::WaiverExpired;
                    finding.waiver = Some(object.as_str().to_owned());
                }
                _ => {}
            }
            if let Some(why) = why {
                lapsed.push(format!("the waiver of {id} no longer covers it: {why}"));
            }
        }
    }

    // The threshold is the stricter of what the file says and what a person accepted.
    let fail_on = declared.fail_on.min(held.fail_on);
    let failing: Vec<&Finding> = findings
        .iter()
        .filter(|finding| finding.state != FindingState::Waived && finding.severity >= fail_on)
        .collect();
    let ok = failing.is_empty();
    let unrun: Vec<&velocity_core::security::Scanner> = scanned
        .iter()
        .map(|one| &one.scanner)
        .filter(|scanner| {
            scanner.status == "error"
                || (scanner.status == "not_run" && scanner.why.as_deref() != Some("not_applicable"))
        })
        .collect();
    let complete = unrun.is_empty();
    let mut counts: BTreeMap<String, u64> = Severity::ALL
        .iter()
        .map(|severity| (severity.word().to_owned(), 0))
        .collect();
    counts.insert("waived".to_owned(), 0);
    for finding in &findings {
        let key = if finding.state == FindingState::Waived {
            "waived"
        } else {
            finding.severity.word()
        };
        *counts.entry(key.to_owned()).or_default() += 1;
    }
    let mut mapped: Vec<(String, Vec<String>, bool)> = scanned
        .iter()
        .map(|one| {
            let ran = matches!(one.scanner.status.as_str(), "clean" | "findings");
            (one.scanner.id.clone(), one.scanner.ssdf.clone(), ran)
        })
        .collect();
    mapped.push((
        ssdf::GATE.0.to_owned(),
        ssdf::GATE.1.iter().map(|task| (*task).to_owned()).collect(),
        true,
    ));

    // What to do about it, most pressing first.
    let mut next = Vec::new();
    if !secure_change.is_empty() {
        next.push(changed_step(
            &secure_change,
            &options.store_dir,
            &options.config_path,
        ));
    }
    let (undecided, failing) = licences_undecided(failing, &config.directory);
    next.extend(undecided);
    if !failing.is_empty() {
        let named: Vec<String> = failing
            .iter()
            .take(8)
            .map(|finding| {
                format!(
                    "{} ({} {}: {})",
                    finding.id,
                    finding.severity.word(),
                    finding.scanner,
                    finding.rule
                )
            })
            .collect();
        let more = failing.len().saturating_sub(named.len());
        next.push(format!(
            "repair: {} finding{} at or above {} {} open: {}{}. Fix each in the code or the dependency; `cargo velocity findings {}` gives the place and the repair for each. Never fix one by editing [secure], an ignore comment or an ignore file. One that cannot be fixed in this change is the person's to waive with `cargo velocity waive`: report its id and why, and do not run it",
            failing.len(),
            if failing.len() == 1 { "" } else { "s" },
            fail_on.word(),
            if failing.len() == 1 { "is" } else { "are" },
            named.join(", "),
            if more > 0 { format!(" and {more} more") } else { String::new() },
            options.store_dir,
        ));
    }
    next.extend(lapsed);
    let unaccepted = |scanner: &&&velocity_core::security::Scanner| {
        scanner.why.as_deref() == Some("not_accepted")
    };
    let missing: Vec<String> = unrun
        .iter()
        .filter(|scanner| !unaccepted(scanner))
        .map(|scanner| {
            let why = match (scanner.status.as_str(), scanner.why.as_deref()) {
                ("error", _) => format!("error: {}", scanner.note.as_deref().unwrap_or("?")),
                (_, Some("not_installed")) => match install_line(&scanner.id) {
                    Some(line) => format!("not installed; a person installs it with `{line}`"),
                    None => "not installed".to_owned(),
                },
                (_, why) => why.unwrap_or("?").to_owned(),
            };
            format!("{} ({why})", scanner.id)
        })
        .collect();
    if !missing.is_empty() {
        next.push(format!(
            "this run is incomplete, so it passes over less than was asked: {} did not run. Do not install a tool yourself unless asked; tell the person",
            missing.join("; ")
        ));
    }
    let before_suppressed: BTreeSet<&String> = previous
        .iter()
        .flat_map(|(_, run)| &run.tool_suppressed)
        .collect();
    let newly: Vec<&str> = tool_suppressed
        .iter()
        .filter(|line| previous.is_some() && !before_suppressed.contains(line))
        .map(String::as_str)
        .collect();
    if !newly.is_empty() {
        next.push(format!(
            "a tool was told to ignore something it did not ignore at the last run ({}). An ignore comment or an ignore entry is not a waiver: if you added it, take it out and tell the person",
            newly.join("; ")
        ));
    }
    if !waivers.expiring_soon.is_empty() {
        next.push(format!(
            "waivers end within 7 days: {}. Tell the person, who extends one at a terminal with `cargo velocity waive`",
            waivers.expiring_soon.join(", ")
        ));
    }
    if next.is_empty() {
        next.push("continue".into());
    } else if ok && secure_change.is_empty() && complete {
        next.insert(0, "continue".into());
    }

    let run = Run {
        kind: RUN_KIND.to_owned(),
        ok,
        complete,
        ssdf: table.version.clone(),
        fail_on,
        accepted: secure_change.is_empty(),
        secure_change,
        scanners: scanned.into_iter().map(|one| one.scanner).collect(),
        findings,
        counts,
        waivers,
        tool_suppressed,
        evidence,
        practices: table.practices(&mapped),
        inputs: inputs(config),
        check: store
            .read_ref(crate::checkpoint::HEAD)
            .map_err(text)?
            .map(|id| id.as_str().to_owned()),
    };
    // Nothing in the stored run is a time of this run, so a run that found what the last one
    // found is the same object and the ref does not move.
    let id = store
        .put(&Object {
            kind: ObjectKind::Manifest,
            payload: serde_json::to_vec(&run).map_err(text)?,
        })
        .map_err(text)?;
    let before = previous.map(|(id, _)| id);
    let moved = before.as_ref() != Some(&id);
    if moved {
        store
            .compare_and_swap_ref(RUN_REF, before.as_ref(), &id)
            .map_err(text)?;
    }
    let passed = run.ok && (!options.strict || (run.complete && run.accepted));
    if options.strict && run.ok && !passed {
        next.insert(
            0,
            "repair: under --strict the gate stands only when every scanner ran and [secure] is what a person accepted".into(),
        );
    }
    Ok(Gate {
        run,
        revision: id.as_str().to_owned(),
        previous: before.filter(|_| moved).map(|id| id.as_str().to_owned()),
        next,
        elapsed_ms,
        passed,
    })
}

/// The report `secure --json` prints: the stored run, and what belongs to this invocation.
pub fn printed(gate: &Gate, total_ms: u64) -> serde_json::Value {
    let mut report = serde_json::to_value(&gate.run).unwrap_or_default();
    if let Some(fields) = report.as_object_mut() {
        fields.remove("kind");
        fields.insert("ok".into(), gate.passed.into());
        fields.insert("next".into(), gate.next.clone().into());
        fields.insert("revision".into(), gate.revision.clone().into());
        fields.insert("previous".into(), gate.previous.clone().into());
        fields.insert("elapsed_ms".into(), total_ms.into());
    }
    for scanner in report["scanners"].as_array_mut().into_iter().flatten() {
        let elapsed = scanner["id"]
            .as_str()
            .and_then(|id| gate.elapsed_ms.get(id))
            .copied();
        if let (Some(fields), Some(elapsed)) = (scanner.as_object_mut(), elapsed) {
            fields.insert("elapsed_ms".into(), elapsed.into());
        }
    }
    report
}

fn shown_subject(finding: &Finding) -> String {
    match (finding.subject.id.is_empty(), &finding.at) {
        (_, Some(at)) => at.clone(),
        (true, None) => finding.subject.kind.clone(),
        (false, None) => format!("{}:{}", finding.subject.kind, finding.subject.id),
    }
}

/// The findings of a run as one SARIF 2.1.0 log, for systems that read it.
pub fn sarif(run: &Run) -> serde_json::Value {
    let results: Vec<serde_json::Value> = run
        .findings
        .iter()
        .map(|finding| {
            let level = match finding.severity {
                Severity::Critical | Severity::High => "error",
                Severity::Medium => "warning",
                Severity::Low => "note",
                Severity::Info => "none",
            };
            let mut result = serde_json::json!({
                "ruleId": format!("{}/{}", finding.scanner, finding.rule),
                "level": level,
                "message": {"text": format!("{}: {}", finding.title, finding.message)},
                "partialFingerprints": {"velocity/finding": finding.id},
                "properties": {
                    "severity": finding.severity.word(),
                    "state": finding.state,
                    "subject": finding.subject,
                    "ssdf": finding.ssdf,
                },
            });
            if let Some(at) = &finding.at {
                let (file, line) = match at.rsplit_once(':') {
                    Some((file, line)) if line.parse::<u64>().is_ok() => {
                        (file, line.parse::<u64>().ok())
                    }
                    _ => (at.as_str(), None),
                };
                let mut place = serde_json::json!({"artifactLocation": {"uri": file}});
                if let Some(line) = line {
                    place["region"] = serde_json::json!({"startLine": line});
                }
                result["locations"] = serde_json::json!([{"physicalLocation": place}]);
            }
            if finding.state == FindingState::Waived {
                result["suppressions"] =
                    serde_json::json!([{"kind": "external", "status": "accepted"}]);
            }
            result
        })
        .collect();
    serde_json::json!({
        "version": "2.1.0",
        "$schema": "https://docs.oasis-open.org/sarif/sarif/v2.1.0/errata01/os/schemas/sarif-schema-2.1.0.json",
        "runs": [{
            "tool": {"driver": {
                "name": "cargo-velocity secure",
                "version": env!("CARGO_PKG_VERSION"),
                "informationUri": env!("CARGO_PKG_REPOSITORY"),
            }},
            "results": results,
        }],
    })
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

fn finding_line(finding: &Finding) -> String {
    let state = match finding.state {
        FindingState::Open => "open",
        FindingState::Waived => "waived",
        FindingState::WaiverExpired => "waiver expired",
    };
    format!(
        "finding {} {} {} {} at {}: {} [{state}]",
        finding.id,
        finding.severity.word(),
        finding.scanner,
        finding.rule,
        shown_subject(finding),
        finding.title
    )
}

/// `cargo velocity secure`.
pub fn command(args: &[String]) -> ! {
    let started = std::time::Instant::now();
    let json = args.iter().any(|arg| arg == "--json");
    crate::REPORT_ERRORS_AS_JSON.store(json, std::sync::atomic::Ordering::Relaxed);
    let config_path = crate::option(args, "config").unwrap_or(crate::DEFAULT_CONFIG);
    let config = crate::load_config(config_path);
    let store_dir = crate::option(args, "store").map_or_else(
        || {
            config
                .directory
                .join(crate::DEFAULT_STORE)
                .display()
                .to_string()
        },
        str::to_owned,
    );
    let options = Options {
        only: crate::option(args, "only").map(|only| {
            only.split(',')
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .map(str::to_owned)
                .collect()
        }),
        offline: args.iter().any(|arg| arg == "--offline"),
        strict: args.iter().any(|arg| arg == "--strict"),
        now: now(),
        store_dir: store_dir.clone(),
        config_path: config_path.to_owned(),
    };
    let store = Store::open(&store_dir).unwrap_or_else(|error| crate::die(error));
    let gate = gate(&config, &store, &options).unwrap_or_else(|error| crate::die(error));
    if let Some(path) = crate::option(args, "sarif") {
        let log = serde_json::to_string_pretty(&sarif(&gate.run))
            .unwrap_or_else(|error| crate::die(error));
        std::fs::write(path, log).unwrap_or_else(|error| crate::die(format!("{path}: {error}")));
    }
    if json {
        let report = printed(&gate, started.elapsed().as_millis() as u64);
        println!(
            "{}",
            serde_json::to_string_pretty(&report).unwrap_or_else(|error| crate::die(error))
        );
    } else {
        let yes = |value: bool| if value { "yes" } else { "no" };
        println!(
            "security={} complete={} accepted={} fail_on={} ssdf={}",
            crate::outcome_word(gate.passed),
            yes(gate.run.complete),
            yes(gate.run.accepted),
            gate.run.fail_on.word(),
            gate.run.ssdf
        );
        for scanner in &gate.run.scanners {
            let mut line = format!("scanner {}: {}", scanner.id, scanner.status);
            if let Some(why) = &scanner.why {
                line.push_str(&format!(" ({why})"));
            }
            if let Some(tool) = &scanner.tool {
                line.push_str(&format!(" [{tool}]"));
            }
            if let Some(note) = &scanner.note {
                line.push_str(&format!(": {note}"));
            }
            println!("{line}");
        }
        for finding in gate
            .run
            .findings
            .iter()
            .filter(|finding| finding.severity > Severity::Info)
        {
            println!("{}", finding_line(finding));
        }
        let quiet = gate
            .run
            .findings
            .iter()
            .filter(|finding| finding.severity == Severity::Info)
            .count();
        if quiet > 0 {
            println!(
                "{quiet} info findings: `cargo velocity findings {store_dir} --all` lists them"
            );
        }
        println!("revision={}", gate.revision);
        for step in &gate.next {
            println!("next: {step}");
        }
    }
    std::process::exit(if gate.passed { 0 } else { 1 })
}

/// One waiver as `findings` lists it.
#[derive(Serialize)]
pub struct Listed {
    pub finding: String,
    pub state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    pub by: String,
    pub reason: String,
    pub recorded: u64,
    pub valid_thru: Option<u64>,
    pub severity: Severity,
    pub scanner: String,
    pub rule: String,
    pub title: String,
}

/// The findings of the latest run with their waivers as they stand at `now`, which may be
/// later than the run: a waiver recorded or ended since then shows.
pub fn listing(store: &Store, now: u64) -> Result<Option<(String, Run, Vec<Listed>)>, String> {
    let Some((id, mut run)) = waiver::latest_run(store)? else {
        return Ok(None);
    };
    let mut listed = Vec::new();
    for finding in &mut run.findings {
        finding.state = FindingState::Open;
        finding.waiver = None;
    }
    for (finding_id, object, held) in waiver::all(store)? {
        let finding = run
            .findings
            .iter_mut()
            .find(|finding| finding.id == finding_id);
        let (state, why) = waiver::standing(&held, finding.as_deref(), now);
        if let Some(finding) = finding {
            match state {
                WaiverState::Standing => {
                    finding.state = FindingState::Waived;
                    finding.waiver = Some(object.as_str().to_owned());
                }
                WaiverState::Expired => {
                    finding.state = FindingState::WaiverExpired;
                    finding.waiver = Some(object.as_str().to_owned());
                }
                _ => {}
            }
        }
        listed.push(Listed {
            finding: finding_id,
            state: state.word(),
            why,
            by: held.by,
            reason: held.reason,
            recorded: held.recorded,
            valid_thru: held.valid_thru,
            severity: held.finding.severity,
            scanner: held.finding.scanner,
            rule: held.finding.rule,
            title: held.finding.title,
        });
    }
    let order = |state: &str| {
        ["standing", "expired", "revoked", "void", "orphaned"]
            .iter()
            .position(|known| *known == state)
    };
    listed.sort_by(|left, right| {
        order(left.state)
            .cmp(&order(right.state))
            .then_with(|| left.finding.cmp(&right.finding))
    });
    Ok(Some((id.as_str().to_owned(), run, listed)))
}

/// `cargo velocity findings <store>`: reads the last run and runs nothing.
pub fn findings(store: &Store, store_dir: &str, args: &[String]) -> Result<(), String> {
    let json = args.iter().any(|arg| arg == "--json");
    let all = args.iter().any(|arg| arg == "--all");
    let Some((revision, run, waivers)) = listing(store, now())? else {
        if json {
            println!(
                "{}",
                serde_json::json!({"run": null, "findings": [], "waivers": [], "next": ["run `cargo velocity secure` first: this store holds no gate run"]})
            );
        } else {
            println!("this store holds no gate run: `cargo velocity secure` makes one");
        }
        return Ok(());
    };
    // Open findings first. Without --all, the ones a waiver covers and the ones of `info`
    // severity are counted and not listed.
    let shown: Vec<&Finding> = run
        .findings
        .iter()
        .filter(|finding| {
            all || (finding.state != FindingState::Waived && finding.severity > Severity::Info)
        })
        .collect();
    let hidden = run.findings.len() - shown.len();
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "run": revision,
                "fail_on": run.fail_on,
                "findings": shown,
                "not_listed": hidden,
                "waivers": waivers,
            }))
            .map_err(text)?
        );
        return Ok(());
    }
    println!("run {revision} fail_on={}", run.fail_on.word());
    for finding in &shown {
        println!("{}", finding_line(finding));
        println!("    {}", finding.message);
        println!("    repair: {}", finding.repair);
    }
    if hidden > 0 {
        println!("{hidden} more are waived or of info severity: --all lists them");
    }
    for listed in &waivers {
        println!(
            "waiver {} {}: {} {} {} by {} until {}{}{}",
            listed.finding,
            listed.state,
            listed.severity.word(),
            listed.scanner,
            listed.rule,
            listed.by,
            listed.valid_thru.map_or_else(
                || "it is revoked".to_owned(),
                |end| crate::history::when(Some(end))
            ),
            if listed.reason.is_empty() {
                String::new()
            } else {
                format!(": {:?}", listed.reason)
            },
            listed
                .why
                .as_ref()
                .map_or_else(String::new, |why| format!(" ({why})")),
        );
    }
    if shown.is_empty() && waivers.is_empty() {
        println!("no open findings and no waivers");
    }
    println!(
        "a waiver's history: cargo velocity log {store_dir} {}<finding>",
        velocity_core::security::WAIVER_REFS
    );
    Ok(())
}

/// What `check` says of the gate: a pointer to the last run. It runs nothing.
#[derive(Serialize)]
pub struct Pointer {
    pub revision: String,
    pub ok: bool,
    pub complete: bool,
    /// Findings at or above the threshold that no standing waiver covers, now.
    pub open: usize,
    /// `Cargo.lock`, a policy or `[secure]` changed since the run.
    pub stale: bool,
    /// Standing waivers that end within 7 days.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub expiring_soon: Vec<String>,
}

/// The pointer `check` reports, or nothing when no gate has run on this store.
pub fn pointer(config: &VelocityConfig, store: &Store) -> Option<Pointer> {
    let now = now();
    let (revision, run, waivers) = listing(store, now).ok()??;
    let open = run
        .findings
        .iter()
        .filter(|finding| finding.state != FindingState::Waived && finding.severity >= run.fail_on)
        .count();
    Some(Pointer {
        revision,
        ok: open == 0,
        complete: run.complete,
        open,
        stale: run.inputs != inputs(config),
        expiring_soon: waivers
            .iter()
            .filter(|listed| {
                listed.state == "standing"
                    && listed
                        .valid_thru
                        .is_some_and(|end| end <= now + waiver::SOON)
            })
            .map(|listed| listed.finding.clone())
            .collect(),
    })
}

/// The steps a pointer adds to `check`'s `next`. None of them changes its verdict.
pub fn pointer_steps(pointer: &Pointer, store_dir: &str) -> Vec<String> {
    let mut steps = Vec::new();
    if pointer.stale {
        steps.push("the security gate last ran before Cargo.lock, a policy or [secure] changed: run `cargo velocity secure --json` before you finish".into());
    }
    if !pointer.expiring_soon.is_empty() {
        steps.push(format!(
            "security waivers end within 7 days: {}. Tell the person, who extends one at a terminal with `cargo velocity waive {store_dir} <finding> ...`",
            pointer.expiring_soon.join(", ")
        ));
    }
    steps
}
