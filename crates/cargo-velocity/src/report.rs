//! `cargo velocity report <store>`: what a store records, as one page a person can read.
//!
//! The command only reads. It opens no ref for writing, takes no lock, and decides nothing:
//! it is not `approve`. Everything it shows is already in the store, and nothing is shown
//! that the store keeps as a hash. The same store gives the same bytes, so two reports can
//! be compared.
//!
//! [`Report`] is the model. `--json` prints it; the page in `html.rs` is drawn from it and
//! from nothing else.
// file-kw: dashboard html page summary export overview
mod html;
mod security;

use crate::VelocityConfig;
use serde::Serialize;
use serde_json::Value;
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};
use velocity_core::{CompositionDescriptor, Policy, compile_policy_yaml};
use velocity_store::{ObjectId, Store};

/// The number in [`Report::model`]. It goes up when a field is renamed, removed or changes
/// meaning. A field that is only added leaves it as it is.
pub const MODEL: u32 = 1;
/// The most entries of one sequence that are put on the page, unless `--limit` says another.
pub const DEFAULT_LIMIT: usize = 200;
/// The most characters of one recorded value that are put on the page.
const VALUE_CHARS: usize = 2_000;
/// The most characters of a trace that is not a monitor's, which is shown as its text.
const TEXT_CHARS: usize = 20_000;
/// The most lines of one diff.
const DIFF_LINES: usize = 120;
/// How far back a chain is followed, for the counts. Past this the report says it stopped.
const WALK: usize = 50_000;
/// What the first line of a page written here ends with. `--out` replaces a file only when
/// it starts this way, so a report never lands on something else.
pub const MARK: &str = "<!-- written by cargo velocity report -->";
const DEFAULT_OUT: &str = "velocity-report.html";

/// Everything the page shows. Lists are in a fixed order, so the same store gives the same
/// model.
#[derive(Serialize)]
pub struct Report {
    pub model: u32,
    pub header: Header,
    /// One row for each transition the store names anywhere.
    pub policies: Vec<PolicyRow>,
    pub history: History,
    /// One graph for each component the composition gives a state contract.
    pub graphs: Vec<Graph>,
    pub composition: Option<Map>,
    /// A check store's traces, by test. Empty for a ledger.
    pub tests: Vec<TestTraces>,
    /// A runtime ledger's records in order. Absent when the store has no `monitor-head`.
    pub ledger: Option<Ledger>,
    /// What the security gate stored: its latest run, its findings, the waivers with their
    /// history, and the SSDF practices with what the run gives for each. Absent until
    /// `cargo velocity secure` has run on this store.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub security: Option<security::Security>,
    /// Each thing that was left off the page to bound its size, as a sentence.
    pub cuts: Vec<String>,
    /// Each thing a section wanted and this store does not hold, as a sentence.
    pub missing: Vec<String>,
}

#[derive(Serialize)]
pub struct Header {
    /// The store as it was named on the command line.
    pub store: String,
    /// `check`, `ledger`, `check and ledger`, or `neither`.
    pub kind: &'static str,
    /// The application the selected composition names.
    pub application: Option<String>,
    /// The object `composition/current` holds.
    pub composition: Option<String>,
    pub policy_hash: Option<String>,
    pub latest: Option<Latest>,
    pub approval: ApprovalMode,
    pub ledger: Option<LedgerHead>,
    pub counts: Counts,
    /// The `Velocity.toml` given with `--config`, which policies were read from.
    pub config: Option<String>,
    /// Set only by `--stamp`, which is what makes two reports of one store differ.
    pub generated: Option<String>,
}

/// The newest check revision.
#[derive(Serialize)]
pub struct Latest {
    pub revision: String,
    pub number: usize,
    pub passed: bool,
    pub at: Option<u64>,
    pub review: Option<String>,
}

#[derive(Serialize)]
pub struct ApprovalMode {
    /// The mode the newest check ran under: `manual` or `auto`.
    pub mode: Option<String>,
    /// Whether a person has turned automatic approval on for this store.
    pub enabled: Option<bool>,
    pub by: Option<String>,
    pub at: Option<u64>,
}

#[derive(Serialize)]
pub struct LedgerHead {
    pub sequence: Option<u64>,
    pub state_version: Option<u64>,
    pub chain_head: Option<String>,
}

#[derive(Default, Serialize)]
pub struct Counts {
    pub objects: u64,
    pub refs: u64,
    pub revisions: u64,
    pub tests: u64,
    pub traces: u64,
    pub baselines: u64,
    pub records: u64,
}

#[derive(Default, Serialize)]
pub struct PolicyRow {
    pub transition: String,
    pub component: Option<String>,
    /// The component declares it as a read: it leaves the state as it was.
    pub read: bool,
    pub policy: Option<String>,
    pub policy_hash: Option<String>,
    /// Where the terms came from: `ledger` (the policy object the ledger holds), `config`
    /// (the files named by `--config`), or `none` when the store has only the policy's name.
    pub terms: &'static str,
    pub capability: Option<String>,
    pub required_approval: Option<String>,
    /// Conditions on the input, as the policy states them.
    pub conditions: Vec<String>,
    /// How many requests one ledger lets through. Absent is no limit, when `terms` is known.
    pub limit: Option<u64>,
    /// How many the ledger has counted. A check store counts none.
    pub used: Option<u64>,
    /// `values` or `hashes`, when `terms` is known.
    pub trace: Option<&'static str>,
    pub applied: u64,
    pub denied: u64,
    pub rejected: u64,
    pub unknown: u64,
    /// The tests whose traces cross it.
    pub tests: Vec<String>,
    /// The ids of the security gate's findings about this transition or its policy. The
    /// detail of each is under `security`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<String>,
    /// What makes the row stand out: `no policy`, `no evidence`, `policy file differs from
    /// the one checked`.
    pub flags: Vec<&'static str>,
}

#[derive(Default, Serialize)]
pub struct History {
    /// Check revisions, oldest first. `number` counts from 1 at the oldest one reached.
    pub revisions: Vec<Revision>,
    pub tests: Vec<TestHistory>,
    /// Times a ref went back to a value it held before, which is what `rollback` does.
    pub returns: Vec<Return>,
}

#[derive(Serialize)]
pub struct Revision {
    pub id: String,
    pub number: usize,
    pub at: Option<u64>,
    pub passed: bool,
    pub review: Option<String>,
    pub objective: Option<String>,
    pub reason: Option<String>,
    pub recovery: bool,
    pub approval_mode: Option<String>,
    pub composition: Option<String>,
    pub ran: Option<u64>,
    pub reused: Option<u64>,
    pub failed: Option<u64>,
    pub without_evidence: Vec<String>,
    /// How many behavior changes this revision brought, over every test.
    pub changes: usize,
    /// How what the components need differs from the revision before, in words.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub needs_change: Vec<String>,
}

#[derive(Serialize)]
pub struct TestHistory {
    pub test: String,
    pub transition: Option<String>,
    pub binding: Option<String>,
    pub passed: Option<bool>,
    pub changes: Vec<Change>,
    pub baselines: Vec<Baseline>,
}

/// One thing that changed for a test at one revision.
#[derive(Serialize)]
pub struct Change {
    pub revision: usize,
    /// `first recorded`, `added`, `changed`, `missing`, `failed`, `passed again`, `test gone`.
    pub what: &'static str,
    pub trace: Option<String>,
    pub from: Option<String>,
    pub to: Option<String>,
    /// For `changed`: the lines that differ, `-` before and `+` after.
    pub diff: Vec<String>,
    pub diff_cut: u64,
}

/// What a scenario's trace is compared against, and how it got there.
#[derive(Serialize)]
pub struct Baseline {
    pub trace: String,
    /// `matches`, `differs`, `retired`, `no trace in the latest result`.
    pub state: &'static str,
    pub log: Vec<Approval>,
}

#[derive(Serialize)]
pub struct Approval {
    pub at: Option<u64>,
    pub approver: Option<String>,
    /// Set by a passing check, not by a person.
    pub automatic: bool,
    pub retired: bool,
    pub trace: Option<String>,
    pub check: Option<String>,
    /// The ref went back to this value, having held it before.
    pub rollback: bool,
}

#[derive(Serialize)]
pub struct Return {
    pub reference: String,
    pub at: u64,
    pub to: String,
}

#[derive(Serialize)]
pub struct Graph {
    pub component: String,
    pub states: Vec<String>,
    pub initial: String,
    pub terminal: Vec<String>,
    /// Where the ledger says the component is now. A check store has no such place.
    pub current: Option<String>,
    pub edges: Vec<Edge>,
    pub unreachable: Vec<String>,
    pub dead_ends: Vec<String>,
    pub cannot_finish: Vec<String>,
}

#[derive(Serialize)]
pub struct Edge {
    pub transition: String,
    pub from: String,
    pub to: String,
    /// How many recorded, applied transitions went this way.
    pub travelled: u64,
}

#[derive(Serialize)]
pub struct Map {
    pub application: String,
    pub id: Option<String>,
    /// `accepted`, `differs from the accepted one`, or `not accepted`.
    pub acceptance: &'static str,
    pub accepted: Option<String>,
    pub accepted_at: Option<u64>,
    /// What each component needs, one line for each: `Mailer needs mail.out`.
    pub needs: Vec<String>,
    /// How what they need in the latest check differs from what a person accepted, in words.
    /// Empty when nothing does and when nobody has accepted.
    pub needs_change: Vec<String>,
    pub components: Vec<Component>,
    pub guards: Vec<String>,
    /// The places a person accepted as reaching outside with no port.
    pub outside_accepted: Option<Vec<Outside>>,
    /// The same as `Velocity.toml` declares them, with `--config`.
    pub outside_declared: Option<Vec<Outside>>,
}

#[derive(Serialize)]
pub struct Component {
    pub id: String,
    pub stateful: bool,
    pub transitions: Vec<String>,
    pub ports: Vec<Port>,
    /// The ids of the security gate's findings about this component.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<String>,
}

#[derive(Default, Serialize)]
pub struct Port {
    pub port: String,
    pub contract: Option<String>,
    pub implementation: Option<String>,
    pub crate_name: Option<String>,
    pub crate_version: Option<String>,
    pub mode: Option<String>,
    pub dispatch: Option<String>,
    pub lifecycle: Option<String>,
    pub thread_safety: Option<String>,
    pub applied: u64,
    pub denied: u64,
    pub rejected: u64,
    pub unknown: u64,
    /// The ids of the security gate's findings about this binding.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<String>,
}

#[derive(Serialize)]
pub struct Outside {
    pub path: String,
    pub reason: String,
}

#[derive(Serialize)]
pub struct TestTraces {
    pub test: String,
    pub passed: Option<bool>,
    pub result: String,
    pub traces: Vec<Trace>,
}

#[derive(Serialize)]
pub struct Trace {
    pub name: String,
    pub id: String,
    /// `monitor` for a monitor's record, or the kind the trace names, or `other`.
    pub kind: String,
    /// How it stands against its baseline, in words.
    pub baseline: String,
    pub steps: Vec<Step>,
    pub steps_cut: u64,
    /// A trace that is not a monitor's, as text.
    pub text: Option<Shown>,
}

/// One transition as it was recorded.
#[derive(Default, Serialize)]
pub struct Step {
    pub sequence: Option<u64>,
    pub at: Option<u64>,
    pub transition: String,
    pub component: Option<String>,
    pub port: Option<String>,
    pub implementation: Option<String>,
    pub mode: Option<String>,
    pub capability: Option<String>,
    pub approval: Option<String>,
    /// `applied`, `denied`, `rejected`, `unknown`, `interrupted`, or `unread` for a line this
    /// could not read.
    pub outcome: &'static str,
    pub detail: Option<String>,
    pub from: Option<String>,
    pub to: Option<String>,
    pub input: Option<Shown>,
    pub output: Option<Shown>,
    /// Lines under it that are none of the above.
    pub other: Vec<String>,
}

/// A recorded value as far as it is shown.
#[derive(Serialize)]
pub struct Shown {
    pub text: String,
    /// The store has only its hash, or the policy keeps its value out of traces.
    pub hashed: bool,
    /// Characters left off the end.
    pub cut: u64,
}

#[derive(Serialize)]
pub struct Ledger {
    pub records: u64,
    /// The newest records, oldest first.
    pub shown: Vec<Step>,
    /// Older records that are counted above and not listed.
    pub cut: u64,
    /// Changes of composition or policy a person accepted between two records.
    pub carried: Vec<Carried>,
    pub states: BTreeMap<String, Option<String>>,
}

#[derive(Serialize)]
pub struct Carried {
    pub after: Option<u64>,
    pub accepted_by: Option<String>,
    pub reason: Option<String>,
}

/// Reads objects as JSON and remembers each one it could not read.
struct Reader<'a> {
    store: &'a Store,
    missing: RefCell<BTreeSet<String>>,
    cache: RefCell<BTreeMap<String, Option<Value>>>,
}

impl Reader<'_> {
    fn get(&self, id: &str) -> Option<Value> {
        if let Some(held) = self.cache.borrow().get(id) {
            return held.clone();
        }
        let read = self.read(id);
        self.cache.borrow_mut().insert(id.to_owned(), read.clone());
        read
    }

    /// The same without keeping it, for the many objects that are read once.
    fn read(&self, id: &str) -> Option<Value> {
        let read = ObjectId::from_hex(id)
            .map_err(|error| error.to_string())
            .and_then(|id| self.store.get(&id).map_err(|error| error.to_string()))
            .and_then(|object| {
                serde_json::from_slice::<Value>(&object.payload).map_err(|error| error.to_string())
            });
        match read {
            Ok(value) => Some(value),
            Err(error) => {
                self.missing
                    .borrow_mut()
                    .insert(format!("object {} could not be read: {error}", short(id)));
                None
            }
        }
    }

    /// How what the components need differs between two compositions, by their ids.
    fn needs_changed(&self, old: Option<&str>, new: Option<&str>) -> Vec<String> {
        let (Some(old), Some(new)) = (old, new) else {
            return Vec::new();
        };
        if old == new {
            return Vec::new();
        }
        let read = |id: &str| -> Option<CompositionDescriptor> {
            serde_json::from_value(self.get(id)?).ok()
        };
        match (read(old), read(new)) {
            (Some(old), Some(new)) => crate::needs::changes(&old, &new),
            _ => Vec::new(),
        }
    }

    fn at_ref(&self, name: &str) -> Option<(String, Value)> {
        let id = self.store.read_ref(name).ok().flatten()?;
        let value = self.get(id.as_str())?;
        Some((id.as_str().to_owned(), value))
    }

    /// When each value of a ref was set, by the value.
    fn times(&self, name: &str) -> BTreeMap<String, u64> {
        self.store
            .history(name)
            .unwrap_or_default()
            .into_iter()
            .map(|change| (change.next.as_str().to_owned(), change.at))
            .collect()
    }
}

pub(crate) fn short(id: &str) -> String {
    id.chars().take(12).collect()
}

fn text(value: &Value) -> Option<String> {
    value.as_str().map(str::to_owned)
}

fn shown(value: &str, limit: usize) -> Shown {
    let hashed = value
        .strip_prefix("sha256:")
        .is_some_and(|hash| !hash.is_empty() && hash.chars().all(|c| c.is_ascii_hexdigit()));
    let total = value.chars().count();
    Shown {
        text: value.chars().take(limit).collect(),
        hashed,
        cut: total.saturating_sub(limit) as u64,
    }
}

/// Reads a monitor's outline back into its transitions. A line it does not know is kept as
/// it is, under the transition it follows, so nothing recorded goes unshown.
pub(crate) fn steps(outline: &str) -> Vec<Step> {
    let mut steps: Vec<Step> = Vec::new();
    for line in outline.lines() {
        if let Some(head) = line.strip_prefix('#') {
            steps.push(head_line(head));
            continue;
        }
        let Some(step) = steps.last_mut() else {
            if !line.trim().is_empty() {
                steps.push(Step {
                    outcome: "unread",
                    detail: Some(line.to_owned()),
                    ..Step::default()
                });
            }
            continue;
        };
        if let Some(value) = line.strip_prefix("    in  ") {
            step.input = Some(shown(value, VALUE_CHARS));
        } else if let Some(value) = line.strip_prefix("    out ") {
            step.output = Some(shown(value, VALUE_CHARS));
        } else if let Some((from, to)) = line
            .strip_prefix("    state ")
            .and_then(|states| states.split_once(" -> "))
        {
            step.from = Some(from.to_owned());
            step.to = Some(to.to_owned());
        } else if !line.trim().is_empty() {
            step.other.push(shown(line, VALUE_CHARS).text);
        }
    }
    steps
}

fn head_line(head: &str) -> Step {
    let (asked, settled) = head.split_once(" -> ").unwrap_or((head, ""));
    let mut words = asked.split(' ');
    let mut step = Step {
        sequence: words.next().and_then(|word| word.parse().ok()),
        transition: words.next().unwrap_or_default().to_owned(),
        ..Step::default()
    };
    while let Some(word) = words.next() {
        if word == "on" {
            if let Some((component, port)) = words.next().and_then(|place| place.split_once('.')) {
                step.component = Some(component.to_owned());
                step.port = Some(port.to_owned());
            }
        } else if let Some(binding) = word.strip_prefix('[') {
            if let Some(alone) = binding.strip_suffix(']') {
                // `[unbound]`: the composition selects no binding here.
                step.implementation = Some(alone.to_owned());
            } else {
                step.implementation = Some(binding.to_owned());
                step.mode = words
                    .next()
                    .map(|mode| mode.trim_end_matches(']').to_owned());
            }
        } else if let Some(capability) = word.strip_prefix("capability=") {
            step.capability = Some(capability.to_owned());
        } else if let Some(approval) = word.strip_prefix("approval=") {
            step.approval = Some(approval.to_owned()).filter(|approval| approval != "none");
        }
    }
    let (outcome, detail) = settled.split_once(": ").unwrap_or((settled, ""));
    step.outcome = match outcome {
        "applied" => "applied",
        "denied" => "denied",
        "rejected" => "rejected",
        "unknown" => "unknown",
        "interrupted" => "interrupted",
        _ => "unread",
    };
    step.detail = match step.outcome {
        "unread" => Some(head.to_owned()),
        _ => Some(shown(detail, VALUE_CHARS).text).filter(|detail| !detail.is_empty()),
    };
    step
}

/// The lines that differ between two texts, with two lines around each run of them.
fn line_diff(old: &str, new: &str) -> (Vec<String>, u64) {
    let (left, right): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    if left.len().saturating_mul(right.len()) > 4_000_000 {
        return (
            vec!["the two traces are too long to compare line by line here".into()],
            0,
        );
    }
    // The longest common run of lines, from the end, so the walk below goes forward.
    let width = right.len() + 1;
    let mut table = vec![0u32; (left.len() + 1) * width];
    for i in (0..left.len()).rev() {
        for j in (0..right.len()).rev() {
            table[i * width + j] = if left[i] == right[j] {
                table[(i + 1) * width + j + 1] + 1
            } else {
                table[(i + 1) * width + j].max(table[i * width + j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut lines: Vec<(char, &str)> = Vec::new();
    while i < left.len() || j < right.len() {
        if i < left.len() && j < right.len() && left[i] == right[j] {
            lines.push((' ', left[i]));
            (i, j) = (i + 1, j + 1);
        } else if j < right.len()
            && (i == left.len() || table[i * width + j + 1] > table[(i + 1) * width + j])
        {
            lines.push(('+', right[j]));
            j += 1;
        } else {
            lines.push(('-', left[i]));
            i += 1;
        }
    }
    let near = |at: usize| {
        let from = at.saturating_sub(2);
        let to = (at + 3).min(lines.len());
        lines[from..to].iter().any(|(mark, _)| *mark != ' ')
    };
    let mut out = Vec::new();
    let mut skipped = false;
    for (at, (mark, line)) in lines.iter().enumerate() {
        if near(at) {
            if skipped && !out.is_empty() {
                out.push("  ...".to_owned());
            }
            skipped = false;
            out.push(format!("{mark} {}", shown(line, VALUE_CHARS).text));
        } else {
            skipped = true;
        }
    }
    let cut = out.len().saturating_sub(DIFF_LINES) as u64;
    out.truncate(DIFF_LINES);
    (out, cut)
}

/// What the command line asked for.
pub struct Options {
    pub store: String,
    pub config: Option<String>,
    pub limit: usize,
    pub generated: Option<String>,
}

/// The policies a `Velocity.toml` names, by the transition each governs, with each file's
/// hash. This reads the files and builds nothing.
pub(crate) fn config_policies(
    config: &VelocityConfig,
) -> Result<BTreeMap<String, (Policy, String)>, String> {
    let mut files: Vec<PathBuf> = crate::discovered_policies(&config.directory)?;
    files.extend(config.policies.iter().map(|file| PathBuf::from(&file.path)));
    let mut policies = BTreeMap::new();
    for path in files {
        let shown = path.display();
        let source = fs::read_to_string(&path).map_err(|error| format!("{shown}: {error}"))?;
        let compiled = compile_policy_yaml(&source).map_err(|error| format!("{shown}: {error}"))?;
        policies.insert(
            compiled.policy.transition.clone(),
            (compiled.policy, compiled.hash),
        );
    }
    Ok(policies)
}

fn objects(store: &Path) -> u64 {
    let Ok(shelves) = fs::read_dir(store.join("objects")) else {
        return 0;
    };
    shelves
        .flatten()
        .filter_map(|shelf| fs::read_dir(shelf.path()).ok())
        .map(|shelf| shelf.flatten().count() as u64)
        .sum()
}

/// A count of outcomes, by what settled.
#[derive(Clone, Copy, Default)]
struct Tally {
    applied: u64,
    denied: u64,
    rejected: u64,
    unknown: u64,
}

impl Tally {
    fn add(&mut self, outcome: &str) {
        match outcome {
            "applied" => self.applied += 1,
            "denied" => self.denied += 1,
            "rejected" => self.rejected += 1,
            // Of neither is it known whether the effect happened.
            "unknown" | "interrupted" => self.unknown += 1,
            _ => {}
        }
    }
}

/// What the recorded transitions add up to, whichever kind of store they came from.
#[derive(Default)]
struct Seen {
    transitions: BTreeMap<String, Tally>,
    ports: BTreeMap<(String, String), Tally>,
    /// Component, transition, from, to.
    edges: BTreeMap<(String, String, String, String), u64>,
    tests: BTreeMap<String, BTreeSet<String>>,
}

impl Seen {
    fn step(&mut self, step: &Step, reads: &BTreeSet<String>) {
        if step.outcome == "unread" {
            return;
        }
        self.transitions
            .entry(step.transition.clone())
            .or_default()
            .add(step.outcome);
        let Some(component) = &step.component else {
            return;
        };
        if let Some(port) = &step.port {
            self.ports
                .entry((component.clone(), port.clone()))
                .or_default()
                .add(step.outcome);
        }
        if let (Some(from), Some(to)) = (&step.from, &step.to)
            && step.outcome == "applied"
            && !reads.contains(&step.transition)
        {
            *self
                .edges
                .entry((
                    component.clone(),
                    step.transition.clone(),
                    from.clone(),
                    to.clone(),
                ))
                .or_default() += 1;
        }
    }
}

/// Builds the model. Nothing here writes: the store is opened by path and only read.
pub fn build(options: &Options) -> Result<Report, String> {
    let root = Path::new(&options.store);
    let store = Store::open(root).map_err(|error| error.to_string())?;
    let reader = Reader {
        store: &store,
        missing: RefCell::default(),
        cache: RefCell::default(),
    };
    let refs: Vec<(String, String)> = store
        .refs()
        .map_err(|error| error.to_string())?
        .into_iter()
        .map(|(name, id)| (name, id.as_str().to_owned()))
        .collect();
    let limit = options.limit.max(1);
    let mut cuts = Vec::new();
    let mut missing = Vec::new();

    let config = options.config.as_deref().map(crate::load_config);
    let from_config = config.as_ref().map(config_policies).transpose()?;

    // The composition, typed for its contracts and bindings.
    let current = reader.at_ref(crate::CURRENT_REF);
    let composition: Option<CompositionDescriptor> = current.as_ref().and_then(|(id, value)| {
        serde_json::from_value(value.clone())
            .map_err(|error| {
                missing.push(format!(
                    "composition {} is not in a form this version reads: {error}",
                    short(id)
                ));
            })
            .ok()
    });
    let reads: BTreeSet<String> = composition
        .iter()
        .flat_map(|composition| &composition.components)
        .flat_map(|component| component.reads.iter().cloned())
        .collect();

    let mut seen = Seen::default();

    // The check side: revisions, results, traces and baselines.
    let checked = refs
        .iter()
        .any(|(name, _)| name == crate::checkpoint::HEAD || name.starts_with("verification/"));
    let mut revisions: Vec<(String, Value)> = Vec::new();
    let mut walked = reader.at_ref(crate::checkpoint::HEAD);
    while let Some((id, value)) = walked.take() {
        let parent = text(&value["parent"]);
        revisions.push((id, value));
        if revisions.len() == WALK {
            cuts.push(format!(
                "Check revisions older than the newest {WALK} were not read."
            ));
            break;
        }
        walked = parent.and_then(|parent| reader.read(&parent).map(|value| (parent, value)));
    }
    revisions.reverse();
    let latest_checkpoint = revisions.last().map(|(_, value)| value.clone());

    let results: BTreeMap<String, (String, Value)> = refs
        .iter()
        .filter_map(|(name, id)| {
            let test = name.strip_prefix("verification/")?;
            Some((test.to_owned(), (id.clone(), reader.get(id)?)))
        })
        .collect();

    // Baselines, by test and then by scenario. A test's name may hold a slash, so a ref is
    // given to the longest test it starts with before it is split at the first one.
    let mut baselines: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    for (name, _) in &refs {
        let Some(rest) = name.strip_prefix("approved-trace/") else {
            continue;
        };
        let owner = results
            .keys()
            .filter(|test| {
                rest.strip_prefix(test.as_str())
                    .is_some_and(|after| after.starts_with('/'))
            })
            .max_by_key(|test| test.len());
        let (test, scenario) = match owner {
            Some(test) => (test.as_str(), &rest[test.len() + 1..]),
            None => rest.split_once('/').unwrap_or((rest, "")),
        };
        baselines
            .entry(test.to_owned())
            .or_default()
            .insert(scenario.to_owned(), name.clone());
    }

    let mut tests = Vec::new();
    let mut trace_count = 0;
    for (test, (result_id, result)) in &results {
        let held = baselines.get(test);
        let mut traces = Vec::new();
        for (name, id) in result["traces"].as_object().into_iter().flatten() {
            let Some(id) = id.as_str() else { continue };
            trace_count += 1;
            let value = reader.read(id).unwrap_or(Value::Null);
            let monitor = value["outline"].is_string();
            let mut all = match value["outline"].as_str() {
                Some(outline) => steps(outline),
                None => Vec::new(),
            };
            for step in &all {
                seen.step(step, &reads);
            }
            let crossed = all
                .iter()
                .map(|step| step.transition.clone())
                .chain(
                    value["transitions"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(text),
                )
                .collect::<BTreeSet<_>>();
            for transition in crossed {
                seen.tests
                    .entry(transition)
                    .or_default()
                    .insert(test.clone());
            }
            let steps_cut = all.len().saturating_sub(limit) as u64;
            all.truncate(limit);
            if steps_cut > 0 {
                cuts.push(format!(
                    "Trace {name} of test {test}: its last {steps_cut} transitions are not listed."
                ));
            }
            let other = (!monitor && !value.is_null())
                .then(|| shown(&crate::trace_text(&value), TEXT_CHARS));
            if let Some(cut) = other.as_ref().map(|text| text.cut).filter(|cut| *cut > 0) {
                cuts.push(format!(
                    "Trace {name} of test {test}: the last {cut} characters of its text are not shown."
                ));
            }
            let approval = held
                .and_then(|held| held.get(name))
                .and_then(|name| reader.at_ref(name));
            let baseline = match &approval {
                None => "no baseline".to_owned(),
                Some((_, approval)) => {
                    let by = match (
                        approval["automatic"].as_bool().unwrap_or(false),
                        approval["approver"].as_str(),
                    ) {
                        (true, _) => "a passing check (auto)".to_owned(),
                        (false, Some(approver)) => approver.to_owned(),
                        (false, None) => "nobody named".to_owned(),
                    };
                    if approval["retired"].as_bool().unwrap_or(false) {
                        format!("baseline retired by {by}")
                    } else if approval["trace"].as_str() == Some(id) {
                        format!("matches the baseline set by {by}")
                    } else {
                        format!("differs from the baseline set by {by}")
                    }
                }
            };
            traces.push(Trace {
                name: name.clone(),
                id: id.to_owned(),
                kind: if monitor {
                    "monitor".to_owned()
                } else {
                    value["kind"].as_str().unwrap_or("other").to_owned()
                },
                baseline,
                steps: all,
                steps_cut,
                text: other,
            });
        }
        if let Some(transition) = result["transition"].as_str() {
            seen.tests
                .entry(transition.to_owned())
                .or_default()
                .insert(test.clone());
        }
        tests.push(TestTraces {
            test: test.clone(),
            passed: result["passed"].as_bool(),
            result: result_id.clone(),
            traces,
        });
    }

    // The ledger side: the chain from `monitor-head`, newest first, and the state at its end.
    let ledger_policy = reader.at_ref("active-policy").map(|(_, value)| value);
    let head_state = reader.at_ref("state-head").map(|(_, value)| value);
    let mut ledger = None;
    let mut ledger_head = None;
    if let Some((head, value)) = reader.at_ref("monitor-head") {
        let times = reader.times("monitor-head");
        let contracts: BTreeMap<&str, &str> = composition
            .iter()
            .flat_map(|composition| &composition.components)
            .filter_map(|component| {
                Some((
                    component.id.as_str(),
                    component.contract.as_ref()?.initial.as_str(),
                ))
            })
            .collect();
        let mut records = 0u64;
        let mut kept: Vec<Step> = Vec::new();
        let mut carried = Vec::new();
        // The states after the record that follows the one in hand, which is where the one in
        // hand left them once it is the parent.
        let mut next = Some((head, value));
        let mut pending: Option<usize> = None;
        while let Some((id, commit)) = next.take() {
            let states = commit["state"]
                .as_str()
                .and_then(|state| reader.read(state))
                .map(|state| state["states"].clone());
            if let Some(at) = pending.take()
                && let Some(states) = &states
            {
                let step = &mut kept[at];
                step.from = step
                    .component
                    .as_ref()
                    .and_then(|component| text(&states[component.as_str()]));
            }
            if commit["request"].is_string() {
                records += 1;
                let request = commit["request"].as_str().and_then(|id| reader.read(id));
                let receipt = commit["receipt"].as_str().and_then(|id| reader.read(id));
                let request = request.unwrap_or(Value::Null);
                let receipt = receipt.unwrap_or(Value::Null);
                if ledger_head.is_none() {
                    ledger_head = Some(LedgerHead {
                        sequence: receipt["sequence"].as_u64(),
                        state_version: receipt["state_version"].as_u64(),
                        chain_head: text(&receipt["chain_head"]),
                    });
                }
                let transition = request["transition"].as_str().unwrap_or_default();
                let component = text(&request["component"]);
                let port = text(&request["port"]);
                let hidden = |policies: Option<&Value>| {
                    policies.is_some_and(|policies| {
                        policies[transition]["hashes_only"].as_bool() == Some(true)
                    })
                };
                let policy = commit["policy"].as_str().and_then(|id| reader.get(id));
                let hidden = hidden(policy.as_ref()) || hidden(ledger_policy.as_ref());
                let outcome = commit["outcome"]
                    .as_str()
                    .and_then(|id| reader.read(id))
                    .unwrap_or(Value::Null);
                let (word, detail, output) = settled(&outcome, hidden);
                let binding = composition.as_ref().and_then(|composition| {
                    composition.bindings.iter().find(|binding| {
                        Some(&binding.component) == component.as_ref()
                            && Some(&binding.port) == port.as_ref()
                    })
                });
                let stateful = component
                    .as_deref()
                    .is_some_and(|component| contracts.contains_key(component));
                let mut step = Step {
                    sequence: receipt["sequence"].as_u64(),
                    at: times.get(&id).copied(),
                    transition: transition.to_owned(),
                    implementation: binding.map(|binding| binding.implementation.clone()),
                    mode: binding.map(|binding| format!("{:?}", binding.mode)),
                    capability: text(&request["capability"]),
                    approval: text(&request["approval"]),
                    outcome: word,
                    detail,
                    to: component
                        .as_ref()
                        .filter(|_| stateful)
                        .and_then(|component| states.as_ref().map(|s| &s[component.as_str()]))
                        .and_then(text),
                    input: request["input_hash"]
                        .as_str()
                        .map(|hash| shown(&format!("sha256:{hash}"), VALUE_CHARS)),
                    output,
                    component,
                    port,
                    ..Step::default()
                };
                if stateful {
                    // Until the parent is read, the place it started is the contract's first.
                    step.from = step
                        .component
                        .as_deref()
                        .and_then(|component| contracts.get(component))
                        .map(|initial| (*initial).to_owned());
                }
                // An accepted change sits after the record that was newest when it was made.
                for carry in carried.iter_mut().rev() {
                    let carry: &mut Carried = carry;
                    if carry.after.is_some() {
                        break;
                    }
                    carry.after = step.sequence;
                }
                pending = stateful.then_some(kept.len());
                kept.push(step);
            } else {
                carried.push(Carried {
                    after: None,
                    accepted_by: text(&commit["accepted_by"]),
                    reason: text(&commit["reason"]),
                });
            }
            if records as usize == WALK {
                cuts.push(format!(
                    "Ledger records older than the newest {WALK} were not read, so the counts leave them out."
                ));
                break;
            }
            next = text(&commit["parent"])
                .and_then(|parent| reader.read(&parent).map(|value| (parent, value)));
        }
        for step in &kept {
            seen.step(step, &reads);
        }
        let cut = kept.len().saturating_sub(limit) as u64;
        if cut > 0 {
            cuts.push(format!(
                "Ledger: the oldest {cut} of {records} records are counted in the tables and not listed; the newest {limit} are."
            ));
        }
        let mut shown_steps: Vec<Step> = kept.into_iter().take(limit).collect();
        shown_steps.reverse();
        for step in &shown_steps {
            if let Some(cut) = step
                .output
                .as_ref()
                .map(|output| output.cut)
                .filter(|cut| *cut > 0)
            {
                cuts.push(format!(
                    "Ledger record #{}: the last {cut} characters of its output are not shown.",
                    step.sequence.unwrap_or_default()
                ));
            }
        }
        carried.reverse();
        ledger = Some(Ledger {
            records,
            shown: shown_steps,
            cut,
            carried,
            states: head_state
                .as_ref()
                .and_then(|state| state["states"].as_object())
                .into_iter()
                .flatten()
                .map(|(component, state)| (component.clone(), text(state)))
                .collect(),
        });
    }

    // Behavior history: what each revision changed for each test.
    let mut history = History::default();
    let revision_times = reader.times(crate::checkpoint::HEAD);
    let mut changes: BTreeMap<String, Vec<Change>> = BTreeMap::new();
    let mut before: BTreeMap<String, (BTreeMap<String, String>, Option<bool>)> = BTreeMap::new();
    // The composition the revision before ran with.
    let mut wired: Option<String> = None;
    for (index, (id, revision)) in revisions.iter().enumerate() {
        let number = index + 1;
        let mut count = 0;
        let mut now = BTreeMap::new();
        for (test, result) in revision["results"].as_object().into_iter().flatten() {
            let traces: BTreeMap<String, String> = revision["traces"][test.as_str()]
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(name, id)| Some((name.clone(), text(id)?)))
                .collect();
            let earlier = before.get(test);
            // A result is read only when it is not the one the revision before had.
            let passed = match earlier {
                Some((_, passed))
                    if index > 0 && revisions[index - 1].1["results"][test.as_str()] == *result =>
                {
                    *passed
                }
                _ => result
                    .as_str()
                    .and_then(|id| reader.get(id))
                    .and_then(|result| result["passed"].as_bool()),
            };
            let list = changes.entry(test.clone()).or_default();
            let change = |what, trace: Option<&String>, from: Option<&String>, to| Change {
                revision: number,
                what,
                trace: trace.cloned(),
                from: from.cloned(),
                to,
                diff: Vec::new(),
                diff_cut: 0,
            };
            match earlier {
                None => list.push(change("first recorded", None, None, None)),
                Some((old, was)) => {
                    for (name, trace) in &traces {
                        match old.get(name) {
                            None => {
                                list.push(change("added", Some(name), None, Some(trace.clone())))
                            }
                            Some(held) if held != trace => {
                                let mut changed =
                                    change("changed", Some(name), Some(held), Some(trace.clone()));
                                if let (Some(left), Some(right)) =
                                    (reader.read(held), reader.read(trace))
                                {
                                    (changed.diff, changed.diff_cut) = line_diff(
                                        &crate::trace_text(&left),
                                        &crate::trace_text(&right),
                                    );
                                }
                                list.push(changed);
                            }
                            Some(_) => {}
                        }
                    }
                    for (name, held) in old {
                        if !traces.contains_key(name) {
                            list.push(change("missing", Some(name), Some(held), None));
                        }
                    }
                    match (was, passed) {
                        (Some(true), Some(false)) => list.push(change("failed", None, None, None)),
                        (Some(false), Some(true)) => {
                            list.push(change("passed again", None, None, None))
                        }
                        _ => {}
                    }
                }
            }
            count += list
                .iter()
                .filter(|change| change.revision == number && change.what != "first recorded")
                .count();
            now.insert(test.clone(), (traces, passed));
        }
        for test in before.keys() {
            if !now.contains_key(test) {
                changes.entry(test.clone()).or_default().push(Change {
                    revision: number,
                    what: "test gone",
                    trace: None,
                    from: None,
                    to: None,
                    diff: Vec::new(),
                    diff_cut: 0,
                });
                count += 1;
            }
        }
        before = now;
        let parts = text(&revision["composition"]);
        let needs_change = reader.needs_changed(wired.as_deref(), parts.as_deref());
        wired = parts.or(wired);
        let metrics = &revision["metrics"];
        history.revisions.push(Revision {
            id: id.clone(),
            number,
            at: revision_times.get(id).copied().or(metrics["at"].as_u64()),
            passed: revision["passed"].as_bool().unwrap_or(false),
            review: text(&revision["review"]),
            objective: text(&revision["objective"]),
            reason: text(&revision["reason"]),
            recovery: !revision["recovery"].is_null(),
            // A revision names its mode only when it is not the default.
            approval_mode: text(&revision["approval_mode"]).or(Some("manual".into())),
            composition: text(&revision["composition"]),
            ran: metrics["ran"].as_u64(),
            reused: metrics["reused"].as_u64(),
            failed: metrics["failed"].as_u64(),
            without_evidence: revision["evidence_gaps"]["transitions"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(text)
                .collect(),
            changes: count,
            needs_change,
        });
    }
    let total_revisions = history.revisions.len();
    if total_revisions > limit {
        let cut = total_revisions - limit;
        cuts.push(format!(
            "History: the oldest {cut} of {total_revisions} check revisions are not listed, and neither are the changes they brought."
        ));
        history.revisions.drain(..cut);
        for list in changes.values_mut() {
            list.retain(|change| change.revision > cut);
        }
    }
    let mut baseline_count = 0;
    let mut names: BTreeSet<String> = results.keys().cloned().collect();
    names.extend(changes.keys().cloned());
    names.extend(baselines.keys().cloned());
    for test in &names {
        let result = results.get(test).map(|(_, result)| result);
        let mut lines = Vec::new();
        for (scenario, name) in baselines.get(test).into_iter().flatten() {
            baseline_count += 1;
            let mut log = Vec::new();
            let mut held = BTreeSet::new();
            for change in store.history(name).unwrap_or_default() {
                let id = change.next.as_str().to_owned();
                let approval = reader.read(&id).unwrap_or(Value::Null);
                log.push(Approval {
                    at: Some(change.at),
                    approver: text(&approval["approver"]),
                    automatic: approval["automatic"].as_bool().unwrap_or(false),
                    retired: approval["retired"].as_bool().unwrap_or(false),
                    trace: text(&approval["trace"]),
                    check: text(&approval["check"]),
                    rollback: !held.insert(id),
                });
            }
            let now = reader.at_ref(name).map(|(_, approval)| approval);
            let trace = result.and_then(|result| result["traces"][scenario.as_str()].as_str());
            let state = match (&now, trace) {
                (Some(approval), _) if approval["retired"].as_bool() == Some(true) => "retired",
                (_, None) => "no trace in the latest result",
                (Some(approval), Some(trace)) if approval["trace"].as_str() == Some(trace) => {
                    "matches"
                }
                _ => "differs",
            };
            if log.is_empty()
                && let Some(approval) = &now
            {
                // A store written before ref logs were kept: what it holds, with no time.
                log.push(Approval {
                    at: None,
                    approver: text(&approval["approver"]),
                    automatic: approval["automatic"].as_bool().unwrap_or(false),
                    retired: approval["retired"].as_bool().unwrap_or(false),
                    trace: text(&approval["trace"]),
                    check: text(&approval["check"]),
                    rollback: false,
                });
            }
            lines.push(Baseline {
                trace: scenario.clone(),
                state,
                log,
            });
        }
        history.tests.push(TestHistory {
            test: test.clone(),
            transition: result.and_then(|result| text(&result["transition"])),
            binding: result.and_then(|result| text(&result["binding"])),
            passed: result.and_then(|result| result["passed"].as_bool()),
            changes: changes.remove(test).unwrap_or_default(),
            baselines: lines,
        });
    }
    for (name, _) in &refs {
        if name.starts_with("approved-trace/") || name.starts_with("cache/") {
            continue;
        }
        let mut held = BTreeSet::new();
        for change in store.history(name).unwrap_or_default() {
            if !held.insert(change.next.as_str().to_owned()) {
                history.returns.push(Return {
                    reference: name.clone(),
                    at: change.at,
                    to: change.next.as_str().to_owned(),
                });
            }
        }
    }

    // The policy board: every transition anything names.
    let checked_policies: BTreeMap<String, (String, String)> = latest_checkpoint
        .iter()
        .flat_map(|revision| revision["policies"].as_array().into_iter().flatten())
        .filter_map(|entry| {
            Some((
                text(&entry[1])?,
                (text(&entry[0])?, text(&entry[2]).unwrap_or_default()),
            ))
        })
        .collect();
    let used = head_state.as_ref().map(|state| &state["used"]);
    let owners: BTreeMap<&str, &str> = composition
        .iter()
        .flat_map(|composition| &composition.components)
        .flat_map(|component| {
            component
                .transitions
                .iter()
                .map(|transition| (transition.as_str(), component.id.as_str()))
        })
        .collect();
    let mut transitions: BTreeSet<String> = owners.keys().map(|t| (*t).to_owned()).collect();
    transitions.extend(seen.transitions.keys().cloned());
    transitions.extend(checked_policies.keys().cloned());
    transitions.extend(from_config.iter().flatten().map(|(t, _)| t.clone()));
    transitions.extend(
        ledger_policy
            .iter()
            .filter_map(Value::as_object)
            .flat_map(|policies| policies.keys().cloned()),
    );
    transitions.remove("");
    let without_evidence: BTreeSet<String> = latest_checkpoint
        .iter()
        .flat_map(|revision| {
            revision["evidence_gaps"]["transitions"]
                .as_array()
                .into_iter()
                .flatten()
        })
        .filter_map(text)
        .collect();
    let mut policies = Vec::new();
    for transition in transitions {
        let tally = seen
            .transitions
            .get(&transition)
            .copied()
            .unwrap_or_default();
        let mut row = PolicyRow {
            component: owners.get(transition.as_str()).map(|c| (*c).to_owned()),
            read: reads.contains(&transition),
            terms: "none",
            applied: tally.applied,
            denied: tally.denied,
            rejected: tally.rejected,
            unknown: tally.unknown,
            tests: seen
                .tests
                .get(&transition)
                .into_iter()
                .flatten()
                .cloned()
                .collect(),
            used: used.and_then(|used| used[transition.as_str()].as_u64()),
            ..PolicyRow::default()
        };
        if let Some((id, hash)) = checked_policies.get(&transition) {
            row.policy = Some(id.clone());
            row.policy_hash = Some(hash.clone()).filter(|hash| !hash.is_empty());
        }
        let in_ledger = ledger_policy
            .as_ref()
            .map(|policies| &policies[transition.as_str()])
            .filter(|policy| policy.is_object())
            .and_then(|policy| serde_json::from_value::<Policy>(policy.clone()).ok());
        let terms = match (
            in_ledger,
            from_config.as_ref().and_then(|p| p.get(&transition)),
        ) {
            (Some(policy), _) => Some((policy, "ledger", None)),
            (None, Some((policy, hash))) => Some((policy.clone(), "config", Some(hash))),
            (None, None) => None,
        };
        if let Some((policy, origin, hash)) = terms {
            if let (Some(hash), Some(checked)) = (hash, &row.policy_hash)
                && hash != checked
            {
                row.flags.push("policy file differs from the one checked");
            }
            row.terms = origin;
            row.policy = Some(policy.id);
            row.capability = Some(policy.capability);
            row.required_approval = policy.required_approval;
            row.limit = policy.request_limit;
            row.trace = Some(if policy.hashes_only {
                "hashes"
            } else {
                "values"
            });
            let stated = |condition| serde_json::to_string(condition).unwrap_or_default();
            row.conditions = policy
                .approval_unless
                .iter()
                .map(|condition| format!("no approval needed when {}", stated(condition)))
                .chain(
                    policy
                        .denied_when
                        .iter()
                        .map(|condition| format!("denied when {}", stated(condition))),
                )
                .collect();
            if ledger.is_some() && origin == "ledger" && row.used.is_none() {
                row.used = Some(0);
            }
        }
        if row.policy.is_none() {
            row.flags.push("no policy");
        }
        if checked && (row.tests.is_empty() || without_evidence.contains(&transition)) {
            row.flags.push("no evidence");
        }
        row.transition = transition;
        policies.push(row);
    }
    if checked && from_config.is_none() && ledger_policy.is_none() {
        missing.push(
            "Policy terms (capability, required approval, limit, trace mode): a check store keeps each policy's name and hash, not its terms. Give --config=<Velocity.toml> to read them from the policy files.".into(),
        );
    }
    if checked && ledger.is_none() {
        missing.push(
            "Budget used and the current state of each component: only a runtime ledger counts requests and holds a state.".into(),
        );
    }
    if ledger.is_some() {
        missing.push(
            "Inputs of ledger records: a ledger keeps the hash of each input, not the input."
                .into(),
        );
        if !checked {
            missing.push(
                "Tests, traces by test, baselines and check revisions: a runtime ledger has none, so the behavior history is empty and no transition is marked as lacking evidence.".into(),
            );
        }
    }

    // State graphs.
    let mut graphs = Vec::new();
    for component in composition.iter().flat_map(|c| &c.components) {
        let Some(contract) = &component.contract else {
            continue;
        };
        let analysis = contract.analyze();
        let mut edges = Vec::new();
        for rule in &contract.rules {
            for from in &rule.from {
                edges.push(Edge {
                    transition: rule.transition.clone(),
                    from: from.clone(),
                    to: rule.to.clone(),
                    travelled: seen
                        .edges
                        .get(&(
                            component.id.clone(),
                            rule.transition.clone(),
                            from.clone(),
                            rule.to.clone(),
                        ))
                        .copied()
                        .unwrap_or(0),
                });
            }
        }
        graphs.push(Graph {
            component: component.id.clone(),
            states: contract.states.clone(),
            initial: contract.initial.clone(),
            terminal: contract.terminal.clone(),
            current: ledger
                .as_ref()
                .and_then(|ledger| ledger.states.get(&component.id).cloned().flatten()),
            edges,
            unreachable: analysis.unreachable,
            dead_ends: analysis.dead_ends,
            cannot_finish: analysis.cannot_finish,
        });
    }

    // The composition map.
    let accepted = store.read_ref(crate::ACCEPTED_REF).ok().flatten();
    let map = composition.as_ref().map(|composition| {
        let id = current.as_ref().map(|(id, _)| id.clone());
        let accepted_id = accepted.as_ref().map(|id| id.as_str().to_owned());
        let places = |places: Vec<crate::outside::Place>| {
            places
                .into_iter()
                .map(|place| Outside {
                    path: place.path,
                    reason: place.reason,
                })
                .collect::<Vec<_>>()
        };
        Map {
            application: composition.id.clone(),
            acceptance: match (&accepted_id, &id) {
                (None, _) => "not accepted",
                (accepted, current) if accepted == current => "accepted",
                _ => "differs from the accepted one",
            },
            accepted_at: accepted_id
                .as_ref()
                .and_then(|id| reader.times(crate::ACCEPTED_REF).get(id).copied()),
            accepted: accepted_id,
            id,
            needs: crate::needs::lines(&crate::needs::of(composition)),
            needs_change: reader.needs_changed(
                accepted.as_ref().map(velocity_store::ObjectId::as_str),
                history
                    .revisions
                    .last()
                    .and_then(|r| r.composition.as_deref()),
            ),
            components: composition
                .components
                .iter()
                .map(|component| Component {
                    id: component.id.clone(),
                    stateful: component.contract.is_some(),
                    transitions: component.transitions.clone(),
                    ports: component
                        .required_ports
                        .iter()
                        .map(|port| {
                            let tally = seen
                                .ports
                                .get(&(component.id.clone(), port.clone()))
                                .copied()
                                .unwrap_or_default();
                            let binding = composition.bindings.iter().find(|binding| {
                                binding.component == component.id && binding.port == *port
                            });
                            let declared = composition.ports.iter().find(|p| p.id == *port);
                            Port {
                                port: port.clone(),
                                contract: declared.map(|port| port.contract.clone()),
                                implementation: binding.map(|b| b.implementation.clone()),
                                crate_name: binding.map(|b| b.crate_name.clone()),
                                crate_version: binding.map(|b| b.crate_version.clone()),
                                mode: binding.map(|b| format!("{:?}", b.mode)),
                                dispatch: binding.map(|b| format!("{:?}", b.dispatch)),
                                lifecycle: binding.map(|b| format!("{:?}", b.lifecycle)),
                                thread_safety: binding.map(|b| format!("{:?}", b.thread_safety)),
                                applied: tally.applied,
                                denied: tally.denied,
                                rejected: tally.rejected,
                                unknown: tally.unknown,
                                findings: Vec::new(),
                            }
                        })
                        .collect(),
                    findings: Vec::new(),
                })
                .collect(),
            guards: composition
                .guards
                .iter()
                .map(|guard| serde_json::to_string(guard).unwrap_or_default())
                .collect(),
            outside_accepted: crate::outside::accepted(&store).ok().flatten().map(places),
            outside_declared: config
                .as_ref()
                .map(|config| places(crate::outside::declared(config))),
        }
    });
    if map.is_some() {
        missing.push(
            "Who accepted the composition: the store records that it was accepted and when, and no name.".into(),
        );
    }
    if current.is_none() {
        missing.push(
            "The composition: the store has no composition/current, so there is no map and no state graph.".into(),
        );
    }
    if config.is_none() && map.is_some() {
        missing.push(
            "The [[outside]] places Velocity.toml declares: the store holds only the ones a person accepted. Give --config=<Velocity.toml> to list the declared ones beside them.".into(),
        );
    }

    let marker = reader.at_ref(crate::approval::MARKER_REF);
    let latest = history.revisions.last().map(|revision| Latest {
        revision: revision.id.clone(),
        number: revision.number,
        passed: revision.passed,
        at: revision.at,
        review: revision.review.clone(),
    });
    let header = Header {
        store: options.store.clone(),
        kind: match (checked, ledger.is_some()) {
            (true, true) => "check and ledger",
            (true, false) => "check",
            (false, true) => "ledger",
            (false, false) => "neither",
        },
        application: composition.as_ref().map(|c| c.id.clone()),
        composition: current.as_ref().map(|(id, _)| id.clone()),
        policy_hash: composition.as_ref().map(|c| c.policy_hash.clone()),
        approval: ApprovalMode {
            mode: history
                .revisions
                .last()
                .and_then(|revision| revision.approval_mode.clone()),
            enabled: marker.as_ref().and_then(|(_, m)| m["auto"].as_bool()),
            by: marker.as_ref().and_then(|(_, m)| text(&m["by"])),
            at: marker
                .as_ref()
                .and_then(|(id, _)| reader.times(crate::approval::MARKER_REF).get(id).copied()),
        },
        latest,
        ledger: ledger_head,
        counts: Counts {
            objects: objects(root),
            refs: refs.len() as u64,
            revisions: total_revisions as u64,
            tests: results.len() as u64,
            traces: trace_count,
            baselines: baseline_count,
            records: ledger.as_ref().map_or(0, |ledger| ledger.records),
        },
        config: options.config.clone(),
        generated: options.generated.clone(),
    };
    missing.extend(reader.missing.take());
    // The security gate's part, and its findings beside the rows they concern.
    let security = security::build(&store, config.as_ref(), limit, &mut cuts, &mut missing);
    let mut map = map;
    if let Some(security) = &security {
        for row in &mut policies {
            row.findings = security.about("transition", &row.transition);
            if let Some(policy) = &row.policy {
                row.findings.extend(security.about("policy", policy));
            }
        }
        for component in map.iter_mut().flat_map(|map| &mut map.components) {
            component.findings = security.about("component", &component.id);
            for port in &mut component.ports {
                port.findings =
                    security.about("binding", &format!("{}.{}", component.id, port.port));
            }
        }
    }
    Ok(Report {
        model: MODEL,
        header,
        policies,
        history,
        graphs,
        composition: map,
        tests,
        ledger,
        security,
        cuts,
        missing,
    })
}

/// A stored outcome as its word, its reason and its output. The output of a transition whose
/// policy keeps values out of traces is shown as its hash, and so is the text of an error, as a
/// trace would show them.
fn settled(outcome: &Value, hidden: bool) -> (&'static str, Option<String>, Option<Shown>) {
    let hash = |value: &str| format!("sha256:{}", short(&crate::hash_bytes(value.as_bytes())));
    if let Some(output) = outcome["Applied"]["output"].as_str() {
        let output = if hidden {
            shown(&hash(output), VALUE_CHARS)
        } else {
            shown(output, VALUE_CHARS)
        };
        return ("applied", None, Some(output));
    }
    let reason = |value: &Value| match value {
        Value::String(reason) => reason.clone(),
        other => other.to_string(),
    };
    for (key, word) in [
        ("Rejected", "rejected"),
        ("Denied", "denied"),
        ("Unknown", "unknown"),
        ("Interrupted", "interrupted"),
    ] {
        if let Some(held) = outcome.get(key) {
            let reason = match (word, reason(&held["reason"])) {
                // The binding's own text. The other two reasons are the monitor's.
                ("rejected" | "unknown", reason) if hidden => hash(&reason),
                (_, reason) => reason,
            };
            let detail = shown(&reason, VALUE_CHARS).text;
            return (word, Some(detail), None);
        }
    }
    ("unread", Some(shown(&outcome.to_string(), 200).text), None)
}

/// Where the page goes, and whether it may. A report never lands inside the store, and it
/// replaces a file only when that file is an earlier report.
fn destination(store: &str, out: Option<&str>) -> Result<PathBuf, String> {
    let path = PathBuf::from(out.unwrap_or(DEFAULT_OUT));
    let whole = |path: &Path| {
        let parent = match path.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent,
            _ => Path::new("."),
        };
        fs::canonicalize(parent).map(|parent| parent.join(path.file_name().unwrap_or_default()))
    };
    let target = whole(&path)
        .map_err(|error| format!("{}: its directory cannot be read: {error}", path.display()))?;
    if let Ok(store) = fs::canonicalize(store)
        && target.starts_with(&store)
    {
        return Err(format!(
            "{} is inside the store; a report is written beside a store, never into it",
            path.display()
        ));
    }
    match fs::read(&path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(path),
        Err(error) => Err(format!("{}: {error}", path.display())),
        Ok(held) => {
            let first = held.split(|byte| *byte == b'\n').next().unwrap_or_default();
            if first.ends_with(MARK.as_bytes()) {
                Ok(path)
            } else {
                Err(format!(
                    "{} already exists and is not a report this command wrote; not overwriting it",
                    path.display()
                ))
            }
        }
    }
}

/// The command. Prints the model with `--json`; otherwise writes the page and says where.
pub fn run(args: &[String]) -> Result<(), String> {
    let store = args
        .first()
        .ok_or("report takes a store directory")?
        .clone();
    let json = args.iter().any(|arg| arg == "--json");
    let out = crate::option(args, "out");
    if json && out.is_some() {
        return Err(
            "--json prints the model to standard output; give it or --out, not both".into(),
        );
    }
    let limit = match crate::option(args, "limit") {
        None => DEFAULT_LIMIT,
        Some(limit) => limit
            .parse()
            .ok()
            .filter(|limit| *limit > 0)
            .ok_or_else(|| format!("--limit={limit} is not a count above zero"))?,
    };
    let generated = args.iter().any(|arg| arg == "--stamp").then(|| {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_secs());
        crate::history::when(Some(now))
    });
    // The destination is settled first, so nothing is read for a page that cannot be written.
    let path = match json {
        true => None,
        false => Some(destination(&store, out)?),
    };
    let report = build(&Options {
        store,
        config: crate::option(args, "config").map(str::to_owned),
        limit,
        generated,
    })?;
    match path {
        None => println!(
            "{}",
            serde_json::to_string_pretty(&report).map_err(|error| error.to_string())?
        ),
        Some(path) => {
            let page = html::page(&report);
            fs::write(&path, &page).map_err(|error| format!("{}: {error}", path.display()))?;
            println!("wrote {} ({} bytes)", path.display(), page.len());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
