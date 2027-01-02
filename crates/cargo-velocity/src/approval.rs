//! Baselines a passing check sets itself, when `Velocity.toml` asks for it and a person has
//! turned it on for the store.
//!
//! By default a trace becomes the expected behavior of its test only when a person runs
//! `approve`. `[approval] mode = "auto"` asks for a passing check to do it, and the request
//! takes effect only while the store holds a marker a person set at a terminal with
//! `approvals <store> --auto=on --by=<name>`. Then a trace with no baseline gets one, and a
//! baseline a check set moves to what the latest passing check recorded. A baseline a person
//! set or moved back is never touched. Every automatic approval
//! is an object in the store that names the check it came from, so `log` and `diff` show it and
//! `approvals` lists what no person has confirmed.
// file-kw: snapshot golden baseline auto accept retire expected output

use crate::{Report, TestReport, TraceApproval, approval_ref, approvals, history, put_json};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use velocity_store::{ObjectId, ObjectKind, Store};

/// The approver an automatic approval carries. `approve` refuses it, so no person holds it.
pub const AUTO: &str = "auto";

/// Every baseline's ref starts with this, as `approval_ref` writes it.
const BASELINES: &str = "approved-trace/";

/// Who sets a trace's baseline.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// Only a person, with `approve`.
    #[default]
    Manual,
    /// A passing check, for every trace no person has approved.
    Auto,
}

impl Mode {
    fn word(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Auto => "auto",
        }
    }
}

/// The ref that holds the store's marker. Like any ref it keeps every value it has held.
pub const MARKER_REF: &str = "approval/auto";

/// A person's word, given at a terminal, on whether checks may set baselines in this store.
/// It is stored under the kind approvals have, and no baseline's ref ever points at one.
#[derive(Deserialize, Serialize)]
struct Marker {
    auto: bool,
    by: String,
    previous: Option<String>,
}

fn marker(store: &Store) -> Result<Option<(ObjectId, Marker)>, String> {
    let Some(id) = store.read_ref(MARKER_REF).map_err(|e| e.to_string())? else {
        return Ok(None);
    };
    let object = store.get(&id).map_err(|error| error.to_string())?;
    let marker = serde_json::from_slice(&object.payload)
        .map_err(|error| format!("ref {MARKER_REF} does not hold a marker: {error}"))?;
    Ok(Some((id, marker)))
}

/// Turns automatic approval on or off for this store. The caller has made sure a person at a
/// terminal is asking: nothing else in this tool calls it.
pub fn set_auto(store: &Store, on: bool, by: &str) -> Result<String, String> {
    if by == AUTO {
        return Err(format!(
            "`{AUTO}` is the name automatic approvals carry; give your own"
        ));
    }
    let current = marker(store)?;
    let word = if on { "on" } else { "off" };
    match &current {
        Some((_, held)) if held.auto == on => {
            return Ok(format!(
                "automatic approval is already {word} for this store (set by {})",
                held.by
            ));
        }
        None if !on => return Ok("automatic approval was never on for this store".to_owned()),
        _ => {}
    }
    let next = Marker {
        auto: on,
        by: by.to_owned(),
        previous: current.as_ref().map(|(id, _)| id.as_str().to_owned()),
    };
    let id = put_json(store, ObjectKind::TraceApproval, &next);
    store
        .compare_and_swap_ref(MARKER_REF, current.as_ref().map(|(id, _)| id), &id)
        .map_err(|error| error.to_string())?;
    Ok(format!(
        "automatic approval is {word} for this store, set by {by} ({MARKER_REF}={})",
        id.as_str()
    ))
}

/// The command a person runs to turn it on.
fn enable_command(store_dir: &str) -> String {
    format!("cargo velocity approvals {store_dir} --auto=on --by=<name>")
}

/// `[approval]` in `Velocity.toml`. The file states what the project asks for; the store's
/// marker decides whether it is in effect.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default)]
    pub mode: Mode,
}

/// What a check reports about approval.
#[derive(Default, Serialize)]
pub struct Summary {
    /// The mode in effect for this check. `auto` only when the file asks for it and a person
    /// has turned it on for this store.
    mode: Mode,
    /// What `[approval]` in `Velocity.toml` asks for.
    requested: Mode,
    /// Who turned automatic approval on for this store, while it is on.
    enabled_by: Option<String>,
    /// The baselines this check set. Empty in manual mode and after a failed check.
    approved: Vec<Pinned>,
    /// Traces that differ from a baseline this check may not move.
    held: Vec<Held>,
    /// Automatic baselines in the store that no person has confirmed.
    unreviewed: usize,
}

#[derive(Serialize)]
struct Pinned {
    test: String,
    trace: String,
    /// The trace that is now the baseline.
    id: String,
    /// The trace that was the baseline before. Absent for a trace that had none.
    replaces: Option<String>,
    /// The approval object, which `log` and `diff` read.
    approval: String,
}

#[derive(Serialize)]
struct Held {
    test: String,
    trace: String,
    /// `person`: a person approved the baseline. `rollback`: a person moved it back.
    /// `missing`: the run produced no trace to move it to.
    why: &'static str,
}

/// Whether a ref holds a value it was moved back to. An automatic approval names its check, so
/// a check never writes the same one twice: a second appearance is a person's `rollback`.
fn moved_back(store: &Store, name: &str, current: &ObjectId) -> Result<bool, String> {
    let history = store.history(name).map_err(|error| error.to_string())?;
    Ok(history
        .iter()
        .filter(|change| change.next == *current)
        .count()
        > 1)
}

/// Sets the baselines a passing check may set, and says which differing traces it left alone.
fn pin(
    store: &Store,
    tests: &[TestReport],
    check: &ObjectId,
) -> Result<(Vec<Pinned>, Vec<Held>), String> {
    let (mut pinned, mut held) = (Vec::new(), Vec::new());
    for test in tests {
        let current = approvals(store, &test.id)?;
        for trace in &test.traces {
            let name = approval_ref(&test.id, &trace.name);
            let previous = current.get(&trace.name);
            let hold = |why| Held {
                test: test.id.clone(),
                trace: trace.name.clone(),
                why,
            };
            let why = match (trace.verdict, previous) {
                ("unapproved", None) => None,
                ("changed", Some((_, approval))) if !approval.automatic => Some("person"),
                ("changed", Some((id, _))) if moved_back(store, &name, id)? => Some("rollback"),
                ("changed", Some(_)) => None,
                ("missing", Some(_)) => Some("missing"),
                _ => continue,
            };
            if let Some(why) = why {
                held.push(hold(why));
                continue;
            }
            let Some(id) = &trace.trace else { continue };
            let replaces = crate::replaced(store, &name, previous)?;
            let approval = TraceApproval {
                test: test.id.clone(),
                name: trace.name.clone(),
                trace: id.clone(),
                approver: AUTO.to_owned(),
                previous: replaces.as_ref().map(|id| id.as_str().to_owned()),
                automatic: true,
                check: Some(check.as_str().to_owned()),
                retired: false,
            };
            let approval_id = put_json(store, ObjectKind::TraceApproval, &approval);
            store
                .compare_and_swap_ref(&name, replaces.as_ref(), &approval_id)
                .map_err(|error| error.to_string())?;
            pinned.push(Pinned {
                test: test.id.clone(),
                trace: trace.name.clone(),
                id: id.clone(),
                replaces: previous.map(|(_, approval)| approval.trace.clone()),
                approval: approval_id.as_str().to_owned(),
            });
        }
    }
    Ok((pinned, held))
}

/// Every baseline's ref in the store with the approval it holds and that approval's id. One
/// that a person retired is among them, marked `retired`.
fn baselines(store: &Store) -> Result<Vec<(String, ObjectId, TraceApproval)>, String> {
    let mut found = Vec::new();
    for (name, id) in store.refs().map_err(|error| error.to_string())? {
        if !name.starts_with(BASELINES) {
            continue;
        }
        let object = store.get(&id).map_err(|error| error.to_string())?;
        if object.kind != ObjectKind::TraceApproval {
            return Err(format!("ref {name} does not point at a trace approval"));
        }
        let approval = serde_json::from_slice(&object.payload).map_err(|e| e.to_string())?;
        found.push((name, id, approval));
    }
    Ok(found)
}

/// The command a person runs to retire one baseline.
pub fn retire_command(store_dir: &str, test: &str, trace: &str) -> String {
    format!("cargo velocity approvals {store_dir} --retire={test}/{trace} --by=<name>")
}

/// What the latest check says about which baselines were produced. A baseline is missing when
/// that check passed and its revision records no trace of that name for the test: the test
/// did not produce it, or `Velocity.toml` no longer lists the test. Nothing is run to find out.
struct Latest {
    check: ObjectId,
    passed: bool,
    traces: BTreeMap<String, BTreeMap<String, String>>,
}

impl Latest {
    fn read(store: &Store) -> Result<Option<Self>, String> {
        Ok(crate::checkpoint::latest(store)?.map(|latest| Self {
            check: latest.id,
            passed: latest.passed,
            traces: latest.traces,
        }))
    }

    fn produced(&self, approval: &TraceApproval) -> bool {
        self.traces
            .get(&approval.test)
            .is_some_and(|traces| traces.contains_key(&approval.name))
    }

    /// Whether the latest check shows this baseline missing. A failed check shows nothing: a
    /// test that fails may not get as far as its traces.
    fn missing(&self, approval: &TraceApproval) -> bool {
        self.passed && !self.produced(approval)
    }
}

/// Retires the baselines `named` picks out, `<test>/<trace>` for one or `<test>` for every
/// missing one of a test. The caller has made sure a person at a terminal is asking. Only a
/// baseline the latest check shows missing is retired, and nothing is written unless all of
/// what was asked for can be.
pub fn retire(
    store: &Store,
    store_dir: &str,
    named: &str,
    by: &str,
) -> Result<Vec<String>, String> {
    if by == AUTO {
        return Err(format!(
            "`{AUTO}` is the name automatic approvals carry; give your own"
        ));
    }
    let live: Vec<_> = baselines(store)?
        .into_iter()
        .filter(|(_, _, approval)| !approval.retired)
        .collect();
    let one: Vec<_> = live
        .iter()
        .filter(|(_, _, approval)| format!("{}/{}", approval.test, approval.name) == named)
        .collect();
    let whole = one.is_empty();
    let chosen: Vec<_> = if whole {
        live.iter()
            .filter(|(_, _, approval)| approval.test == named)
            .collect()
    } else {
        one
    };
    if chosen.is_empty() {
        return Err(format!(
            "{named} names no baseline in this store; `cargo velocity approvals {store_dir}` lists them"
        ));
    }
    let Some(latest) = Latest::read(store)? else {
        return Err(
            "this store holds no check, so nothing is known to be missing: run `cargo velocity check` first"
                .into(),
        );
    };
    if !latest.passed {
        return Err(format!(
            "the latest check ({}) failed, and a failing test may not record its traces: nothing is retired until a check passes",
            latest.check.as_str()
        ));
    }
    let kept = |approval: &TraceApproval| {
        format!(
            "{}/{} is not missing: the latest check ({}) produced it. A baseline of a test that still runs is not retired; `cargo velocity approve` accepts its new behavior and `cargo velocity rollback` moves its baseline back",
            approval.test,
            approval.name,
            latest.check.as_str()
        )
    };
    let missing: Vec<_> = chosen
        .iter()
        .filter(|(_, _, approval)| latest.missing(approval))
        .collect();
    if missing.is_empty() || !whole && missing.len() != chosen.len() {
        let (_, _, produced) = chosen
            .iter()
            .find(|(_, _, approval)| !latest.missing(approval))
            .expect("one that is not missing");
        return Err(kept(produced));
    }
    let mut lines = Vec::new();
    for (name, id, approval) in missing {
        let retirement = TraceApproval {
            test: approval.test.clone(),
            name: approval.name.clone(),
            trace: approval.trace.clone(),
            approver: by.to_owned(),
            previous: Some(id.as_str().to_owned()),
            automatic: false,
            check: Some(latest.check.as_str().to_owned()),
            retired: true,
        };
        let retired = put_json(store, ObjectKind::TraceApproval, &retirement);
        store
            .compare_and_swap_ref(name, Some(id), &retired)
            .map_err(|error| error.to_string())?;
        lines.push(format!(
            "{}/{}: retired by {by}; it held {} ({}). `cargo velocity rollback {store_dir} {name}` brings it back",
            approval.test,
            approval.name,
            approval.trace,
            if approval.automatic {
                "approved automatically".to_owned()
            } else {
                format!("approved by {}", approval.approver)
            }
        ));
    }
    if whole && lines.len() != chosen.len() {
        lines.push(format!(
            "{} other baseline(s) of {named} are not missing and were left as they are",
            chosen.len() - lines.len()
        ));
    }
    Ok(lines)
}

/// Finishes a check's report: under auto mode a run that stands sets baselines, named by the
/// check's revision. A run that does not stand sets none.
pub fn settle(
    store: &Store,
    store_dir: &str,
    check: &ObjectId,
    report: &mut Report,
) -> Result<(), String> {
    let mode = report.approval.mode;
    if mode == Mode::Auto {
        // The check sets the baselines itself, so there is no approval to speak of.
        report
            .next
            .retain(|step| !step.ends_with(crate::NO_APPROVAL_NEEDED));
    } else if report.approval.requested == Mode::Auto {
        let at = report.next.len().min(1);
        report.next.insert(at, format!(
            "Velocity.toml asks for `[approval] mode = \"auto\"`, but no person has turned automatic approval on for this store, so this check ran in manual mode and set no baseline. Tell the person the command, which only they can run, at a terminal: `{}`. Do not run it, and do not look for another way to turn it on",
            enable_command(store_dir)
        ));
    }
    if mode == Mode::Auto && report.ok {
        (report.approval.approved, report.approval.held) = pin(store, &report.tests, check)?;
    }
    report.approval.unreviewed = baselines(store)?
        .iter()
        .filter(|(_, _, approval)| approval.automatic)
        .count();
    let steps = report.approval.steps(store_dir);
    report.next.extend(steps);
    Ok(())
}

/// The step that says the mode in effect is not the one the previous check ran under. With
/// no marker a change to the file changes nothing and is not announced here.
pub fn mode_changed(was: Option<Mode>, now: Mode) -> Option<String> {
    let was = was?;
    (was != now).then(|| {
        format!(
            "the approval mode in effect changed from {} to {} since the last check. Who may set a baseline is a person's decision: if you changed `[approval]` in Velocity.toml, put it back and tell the person",
            was.word(),
            now.word()
        )
    })
}

impl Summary {
    /// What a check knows before it runs: what the file asks for and what the store permits.
    pub fn begin(store: &Store, requested: Mode) -> Result<Self, String> {
        let enabled_by = marker(store)?
            .filter(|(_, marker)| marker.auto)
            .map(|(_, marker)| marker.by);
        Ok(Self {
            mode: if enabled_by.is_some() {
                requested
            } else {
                Mode::Manual
            },
            requested,
            enabled_by,
            ..Self::default()
        })
    }

    /// The mode in effect.
    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// How many traces of each test this check gave a first baseline, and how many it moved.
    fn counts(&self) -> BTreeMap<&str, (usize, usize)> {
        let mut counts: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
        for pinned in &self.approved {
            let entry = counts.entry(pinned.test.as_str()).or_default();
            if pinned.replaces.is_some() {
                entry.1 += 1;
            } else {
                entry.0 += 1;
            }
        }
        counts
    }

    /// What to do about what this check approved or left alone.
    fn steps(&self, store_dir: &str) -> Vec<String> {
        let mut steps = Vec::new();
        let named = |moved: bool| -> Vec<String> {
            self.counts()
                .into_iter()
                .map(|(test, (new, changed))| (test, if moved { changed } else { new }))
                .filter(|(_, count)| *count > 0)
                .map(|(test, count)| format!("{test} ({count})"))
                .collect()
        };
        let (new, moved) = (named(false), named(true));
        if !moved.is_empty() {
            steps.push(format!(
                "auto approval: this check passed, so the baseline moved to the changed behavior of {}. The diff is in this report and the next check will not repeat it: if any line of it is not what you meant, fix the code now and check again. Summarize the difference for the person",
                moved.join(", ")
            ));
        }
        if !new.is_empty() {
            steps.push(format!(
                "auto approval: new traces of {} became baselines from this check, and a later difference is reported as `changed`. Read their `content` and tell the person what they show",
                new.join(", ")
            ));
        }
        for held in &self.held {
            let Held { test, trace, why } = held;
            // A missing trace has its own step in every mode, which names the person's command.
            if *why == "missing" {
                continue;
            }
            steps.push(format!(
                "{test}/{trace} differs from a baseline a person {}, which auto approval never moves: repair the difference, or report the diff and `cargo velocity approve {store_dir} {test} --by <name> {trace}` to the person",
                if *why == "rollback" { "moved back" } else { "approved" }
            ));
        }
        if self.mode == Mode::Auto && self.unreviewed > 0 {
            steps.push(format!(
                "{} automatic baseline(s) await a person: `cargo velocity approvals {store_dir}` lists them",
                self.unreviewed
            ));
        }
        steps
    }

    /// What the plain summary prints.
    pub fn lines(&self) -> Vec<String> {
        if self.requested == Mode::Manual && self.unreviewed == 0 {
            return Vec::new();
        }
        let mut lines = vec![format!(
            "approval={} requested={} auto-approved={} unreviewed={}",
            self.mode.word(),
            self.requested.word(),
            self.approved.len(),
            self.unreviewed
        )];
        for (test, (new, moved)) in self.counts() {
            lines.push(format!(
                "auto-approved: {test}: {new} new, {moved} moved to changed behavior"
            ));
        }
        lines
    }
}

/// `approvals`: every baseline and who set it, the automatic ones no person has confirmed
/// first, each with the commands that show what it accepted and that confirm it.
pub fn listed(store: &Store, store_dir: &str, json: bool) -> Result<Vec<String>, String> {
    let (mut automatic, mut by_person, mut retired) = (Vec::new(), Vec::new(), Vec::new());
    let latest = Latest::read(store)?;
    for (name, id, approval) in baselines(store)? {
        let at = store
            .history(&name)
            .map_err(|error| error.to_string())?
            .last()
            .map(|change| change.at);
        if approval.retired {
            retired.push(serde_json::json!({
                "test": approval.test,
                "trace": approval.name,
                "ref": name,
                "retirement": id,
                "baseline": approval.trace,
                "by": approval.approver,
                "check": approval.check,
                "at": at,
                "restore": format!("cargo velocity rollback {store_dir} {name}"),
            }));
            continue;
        }
        let missing = latest
            .as_ref()
            .is_some_and(|latest| latest.missing(&approval));
        let retire = missing.then(|| retire_command(store_dir, &approval.test, &approval.name));
        if !approval.automatic {
            by_person.push(serde_json::json!({
                "test": approval.test,
                "trace": approval.name,
                "ref": name,
                "approval": id,
                "baseline": approval.trace,
                "approver": approval.approver,
                "at": at,
                "missing": missing,
                "retire": retire,
            }));
            continue;
        }
        // Back through the automatic approvals to the one a person made, if there is one.
        let (mut moves, mut first, mut cursor) = (1usize, id.clone(), approval.previous.clone());
        let mut confirmed = None;
        while let Some(earlier) = cursor {
            let earlier_id = ObjectId::from_hex(&earlier).map_err(|error| error.to_string())?;
            let object = store.get(&earlier_id).map_err(|error| error.to_string())?;
            let earlier: TraceApproval =
                serde_json::from_slice(&object.payload).map_err(|error| error.to_string())?;
            // A baseline set again after a retirement starts from nothing.
            if earlier.retired {
                break;
            }
            if !earlier.automatic {
                confirmed = Some((earlier_id, earlier));
                break;
            }
            moves += 1;
            first = earlier_id;
            cursor = earlier.previous;
        }
        let since = confirmed.as_ref().map_or(&first, |(id, _)| id);
        let read = if *since == id {
            format!(
                "cargo velocity show {store_dir} {} {}",
                approval.test, approval.name
            )
        } else {
            format!("cargo velocity diff {store_dir} {} {name}", since.as_str())
        };
        automatic.push(serde_json::json!({
            "test": approval.test,
            "trace": approval.name,
            "ref": name,
            "approval": id,
            "baseline": approval.trace,
            "check": approval.check,
            "at": at,
            "moves": moves,
            "moved_back": moved_back(store, &name, &id)?,
            "missing": missing,
            "retire": retire,
            "confirmed": confirmed.map(|(id, person)| serde_json::json!({
                "approver": person.approver,
                "approval": id,
                "baseline": person.trace,
            })),
            "read": read,
            "confirm": format!(
                "cargo velocity approve {store_dir} {} --by <name> {}",
                approval.test, approval.name
            ),
        }));
    }
    let held = marker(store)?;
    let set_at = store
        .history(MARKER_REF)
        .map_err(|error| error.to_string())?
        .last()
        .map(|change| change.at);
    let on = held.as_ref().is_some_and(|(_, marker)| marker.auto);
    if json {
        return Ok(vec![
            serde_json::json!({
                "auto": {
                    "on": on,
                    "by": held.as_ref().map(|(_, marker)| marker.by.as_str()),
                    "at": set_at,
                    "ref": MARKER_REF,
                    "enable": enable_command(store_dir),
                },
                "automatic": automatic,
                "by_person": by_person,
                "retired": retired,
            })
            .to_string(),
        ]);
    }
    let word = |value: &serde_json::Value| value.as_str().unwrap_or("?").to_owned();
    // The line under a baseline the latest check did not produce.
    let gone = |entry: &serde_json::Value| {
        entry["retire"].as_str().map(|command| {
            format!("    missing from the latest check; a person retires it with: {command}")
        })
    };
    let mut lines = vec![match &held {
        Some((_, marker)) => format!(
            "automatic approval: {} for this store, set by {} {}",
            if on { "on" } else { "off" },
            marker.by,
            history::when(set_at)
        ),
        None => format!(
            "automatic approval: off for this store; a person turns it on at a terminal with `{}`",
            enable_command(store_dir)
        ),
    }];
    lines.push(format!(
        "approved automatically, not confirmed by a person: {}",
        automatic.len()
    ));
    for entry in &automatic {
        lines.push(format!(
            "  {}/{}  {}  from check {}  {} automatic approval(s) since {}{}",
            word(&entry["test"]),
            word(&entry["trace"]),
            history::when(entry["at"].as_u64()),
            word(&entry["check"]),
            entry["moves"],
            match entry["confirmed"]["approver"].as_str() {
                Some(person) => format!("{person} approved"),
                None => "it had none".to_owned(),
            },
            if entry["moved_back"] == true {
                "  (moved back by a person; a check does not move it)"
            } else {
                ""
            }
        ));
        lines.push(format!("    read:    {}", word(&entry["read"])));
        lines.push(format!("    confirm: {}", word(&entry["confirm"])));
        lines.extend(gone(entry));
    }
    lines.push(format!("approved by a person: {}", by_person.len()));
    for entry in &by_person {
        lines.push(format!(
            "  {}/{}  {}  by {}",
            word(&entry["test"]),
            word(&entry["trace"]),
            history::when(entry["at"].as_u64()),
            word(&entry["approver"])
        ));
        lines.extend(gone(entry));
    }
    if !retired.is_empty() {
        lines.push(format!("retired by a person: {}", retired.len()));
    }
    for entry in &retired {
        lines.push(format!(
            "  {}/{}  {}  by {}",
            word(&entry["test"]),
            word(&entry["trace"]),
            history::when(entry["at"].as_u64()),
            word(&entry["by"])
        ));
        lines.push(format!("    restore: {}", word(&entry["restore"])));
    }
    Ok(lines)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{StoredResult, VelocityConfig, approve, judge_traces, result_ref};

    /// A store and the checks run against it, each one a trace per scenario as text.
    struct Bench {
        _root: tempfile::TempDir,
        store: Store,
        checks: u64,
    }

    impl Bench {
        /// A store in which a person has turned automatic approval on. A test stands in for
        /// that person by calling what the command calls once it has seen a terminal.
        fn new() -> Self {
            let bench = Self::unmarked();
            set_auto(&bench.store, true, "owner").expect("turn on");
            bench
        }

        /// A store as `check` first makes it: nobody has turned anything on.
        fn unmarked() -> Self {
            let root = tempfile::tempdir().expect("directory");
            let dir = root.path().join("store").display().to_string();
            let store = Store::open(&dir).expect("open");
            Self {
                _root: root,
                store,
                checks: 0,
            }
        }

        /// One check of the test `mail`: records its result, judges it and settles approval, as
        /// `check` does once the revision is published.
        fn check(&mut self, asked: Mode, passed: bool, traces: &[(&str, &str)]) -> Report {
            let traces: BTreeMap<String, String> = traces
                .iter()
                .map(|(name, outline)| {
                    let trace = serde_json::json!({ "kind": "monitor", "outline": outline });
                    let id = put_json(&self.store, ObjectKind::Trace, &trace);
                    ((*name).to_owned(), id.as_str().to_owned())
                })
                .collect();
            let result = StoredResult {
                id: "mail".into(),
                transition: "mail.send.v1".into(),
                binding: "Mailer.out".into(),
                fixture: "none".into(),
                fixture_kind: None,
                composition: "c".into(),
                build_provenance: "b".into(),
                inputs_key: "k".into(),
                inputs: Vec::new(),
                reusable: true,
                traces,
                passed,
            };
            let id = put_json(&self.store, ObjectKind::VerificationResult, &result);
            let previous = self.store.read_ref(&result_ref("mail")).expect("read");
            self.store
                .compare_and_swap_ref(&result_ref("mail"), previous.as_ref(), &id)
                .expect("record");
            let (traces, _) = judge_traces(&self.store, "mail", &result.traces, false);
            let mut report = Report {
                ok: passed,
                tests: vec![TestReport {
                    id: "mail".into(),
                    status: if passed { "passed" } else { "failed" },
                    ok: passed,
                    result: id.as_str().into(),
                    command: vec!["true".into()],
                    changed_inputs: Vec::new(),
                    traces,
                    problem: None,
                    output: None,
                }],
                ..Report::default()
            };
            self.checks += 1;
            // A feedback revision as `check` publishes it, with what this run produced.
            let parent = self.store.read_ref(crate::checkpoint::HEAD).expect("read");
            let revision = put_json(
                &self.store,
                ObjectKind::Checkpoint,
                &serde_json::json!({
                    "parent": parent,
                    "config": "Velocity.toml",
                    "source": null,
                    "objective": format!("check {}", self.checks),
                    "passed": passed,
                    "composition": "c",
                    "contract": "k",
                    "policies": [],
                    "results": { "mail": id },
                    "traces": { "mail": result.traces },
                    "review": "clear",
                }),
            );
            self.store
                .compare_and_swap_ref(crate::checkpoint::HEAD, parent.as_ref(), &revision)
                .expect("publish");
            report.approval = Summary::begin(&self.store, asked).expect("begin");
            report.next = crate::next_steps(&report, "store");
            settle(&self.store, "store", &revision, &mut report).expect("settle");
            report.revision = Some(revision.as_str().to_owned());
            report
        }

        fn baseline(&self, trace: &str) -> Option<TraceApproval> {
            approvals(&self.store, "mail")
                .expect("approvals")
                .remove(trace)
                .map(|(_, approval)| approval)
        }
    }

    fn verdicts(report: &Report) -> Vec<(&str, &str)> {
        report.tests[0]
            .traces
            .iter()
            .map(|trace| (trace.name.as_str(), trace.verdict))
            .collect()
    }

    const SENT: &str = "#1 mail.send.v1 -> applied\n";
    const DENIED: &str = "#1 mail.send.v1 -> denied: Budget\n";

    #[test]
    fn the_mode_is_manual_unless_the_file_says_auto_and_anything_else_is_refused() {
        let mode = |source: &str| VelocityConfig::parse(source).map(|config| config.approval.mode);
        assert_eq!(mode(""), Ok(Mode::Manual));
        assert_eq!(mode("[approval]\n"), Ok(Mode::Manual));
        assert_eq!(mode("[approval]\nmode = \"manual\"\n"), Ok(Mode::Manual));
        assert_eq!(mode("[approval]\nmode = \"auto\"\n"), Ok(Mode::Auto));
        let error = mode("[approval]\nmode = \"always\"\n").expect_err("an unknown mode");
        assert!(
            error.contains("always") && error.contains("manual") && error.contains("auto"),
            "{error}"
        );
        // A misspelt key must not leave the mode silently manual, nor a capital turn it on.
        assert!(mode("[approval]\nauto = true\n").is_err());
        assert!(mode("[approval]\nmode = \"Auto\"\n").is_err());
        assert!(mode("[approval]\nmode = true\n").is_err());
    }

    #[test]
    fn manual_mode_sets_no_baseline_however_often_a_check_passes() {
        let mut bench = Bench::new();
        for _ in 0..2 {
            let report = bench.check(Mode::Manual, true, &[("send", SENT)]);
            assert_eq!(verdicts(&report), [("send", "unapproved")]);
            assert!(report.approval.approved.is_empty());
            assert_eq!(report.approval.unreviewed, 0);
            assert_eq!(
                report.next,
                [format!(
                    "Review new behavior with `cargo velocity show store mail`. {}",
                    crate::NO_APPROVAL_NEEDED
                )]
            );
            assert!(report.approval.lines().is_empty());
        }
        assert!(bench.baseline("send").is_none());
        assert_eq!(
            serde_json::json!(bench.check(Mode::Manual, true, &[("send", SENT)]).approval),
            serde_json::json!({
                "mode": "manual",
                "requested": "manual",
                "enabled_by": "owner",
                "approved": [],
                "held": [],
                "unreviewed": 0
            })
        );
    }

    #[test]
    fn a_passing_check_under_auto_gives_every_new_trace_a_baseline_that_names_the_check() {
        let mut bench = Bench::new();
        let first = bench.check(Mode::Auto, true, &[("send", SENT), ("deny", DENIED)]);
        // The check that sets a baseline still reports the trace as it found it.
        assert_eq!(
            verdicts(&first),
            [("deny", "unapproved"), ("send", "unapproved")]
        );
        assert_eq!(first.approval.approved.len(), 2);
        assert_eq!(first.approval.unreviewed, 2);
        assert!(
            first
                .next
                .iter()
                .any(|step| step.contains("new traces of mail (2) became baselines")),
            "{:?}",
            first.next
        );
        let baseline = bench.baseline("send").expect("pinned");
        assert!(baseline.automatic);
        assert_eq!(baseline.approver, AUTO);
        assert_eq!(baseline.check, first.revision);
        assert_eq!(baseline.previous, None);

        let second = bench.check(Mode::Auto, true, &[("send", SENT), ("deny", DENIED)]);
        assert_eq!(
            verdicts(&second),
            [("deny", "unchanged"), ("send", "unchanged")]
        );
        assert_eq!(second.tests[0].traces[0].baseline, Some("auto"));
        assert_eq!(second.tests[0].traces[0].approver.as_deref(), Some(AUTO));
        assert!(second.approval.approved.is_empty());
        // Nothing was written for a trace that did not change.
        assert_eq!(bench.baseline("send").expect("kept").check, first.revision);
    }

    #[test]
    fn a_failing_check_sets_and_moves_nothing() {
        let mut bench = Bench::new();
        let failed = bench.check(Mode::Auto, false, &[("send", SENT)]);
        assert!(failed.approval.approved.is_empty());
        assert!(bench.baseline("send").is_none());

        let passed = bench.check(Mode::Auto, true, &[("send", SENT)]);
        let broken = bench.check(Mode::Auto, false, &[("send", DENIED)]);
        assert_eq!(verdicts(&broken), [("send", "changed")]);
        assert!(broken.approval.approved.is_empty());
        let baseline = bench.baseline("send").expect("kept");
        assert_eq!(baseline.check, passed.revision);
        assert_eq!(
            Some(&baseline.trace),
            passed.tests[0].traces[0].trace.as_ref()
        );
    }

    #[test]
    fn a_changed_trace_is_reported_once_with_its_diff_and_then_the_baseline_moves() {
        let mut bench = Bench::new();
        let first = bench.check(Mode::Auto, true, &[("send", SENT)]);
        let changed = bench.check(Mode::Auto, true, &[("send", DENIED)]);
        let trace = &changed.tests[0].traces[0];
        assert_eq!(trace.verdict, "changed");
        assert_eq!(trace.baseline, Some("auto"));
        assert_eq!(
            trace.diff,
            [
                "outline:",
                "  - #1 mail.send.v1 -> applied",
                "  + #1 mail.send.v1 -> denied: Budget"
            ]
        );
        let moved = &changed.approval.approved;
        assert_eq!(moved.len(), 1);
        assert_eq!(moved[0].replaces, first.tests[0].traces[0].trace);
        assert_eq!(Some(&moved[0].id), trace.trace.as_ref());
        assert!(
            changed.next.iter().any(|step| step
                .contains("the baseline moved to the changed behavior of mail (1)")
                && step.contains("fix the code now")),
            "{:?}",
            changed.next
        );

        let after = bench.check(Mode::Auto, true, &[("send", DENIED)]);
        assert_eq!(verdicts(&after), [("send", "unchanged")]);
        assert!(after.tests[0].traces[0].diff.is_empty());

        // The history holds what a person needs to see afterwards: when, and from which check.
        let name = approval_ref("mail", "send");
        let log = history::log(&bench.store, Some(&name)).expect("log");
        assert_eq!(log.len(), 2, "{log:?}");
        assert!(
            log[0].contains(&format!(
                "approved automatically from check {}",
                changed.revision.as_deref().expect("revision")
            )),
            "{log:?}"
        );
        assert!(
            log[1].contains(first.revision.as_deref().expect("revision")),
            "{log:?}"
        );
        let diff = history::diff(&bench.store, &format!("{name}~1"), &name).expect("diff");
        assert!(
            diff.contains(&"  - #1 mail.send.v1 -> applied".to_owned())
                && diff.contains(&"  + #1 mail.send.v1 -> denied: Budget".to_owned()),
            "{diff:?}"
        );
        assert!(diff.iter().any(|line| line.starts_with("check: ")));
    }

    #[test]
    fn a_baseline_a_person_approved_is_never_moved_by_a_check() {
        let mut bench = Bench::new();
        bench.check(Mode::Manual, true, &[("send", SENT)]);
        approve(&bench.store, "mail", "ana", &[]).expect("approve");
        for _ in 0..2 {
            let report = bench.check(Mode::Auto, true, &[("send", DENIED), ("new", SENT)]);
            let send = &report.tests[0].traces[1];
            assert_eq!((send.name.as_str(), send.verdict), ("send", "changed"));
            assert_eq!(send.baseline, Some("person"));
            assert!(!send.diff.is_empty());
            assert!(report.approval.approved.iter().all(|p| p.trace == "new"));
            assert_eq!(
                serde_json::json!(report.approval.held),
                serde_json::json!([{ "test": "mail", "trace": "send", "why": "person" }])
            );
            assert!(
                report.next.iter().any(|step| step.contains(
                    "mail/send differs from a baseline a person approved, which auto approval never moves"
                )),
                "{:?}",
                report.next
            );
            let baseline = bench.baseline("send").expect("kept");
            assert_eq!(baseline.approver, "ana");
            assert!(!baseline.automatic);
        }
        // A person accepts the change; only then is it the baseline.
        approve(&bench.store, "mail", "ana", &["send".into()]).expect("approve the change");
        let report = bench.check(Mode::Auto, true, &[("send", DENIED), ("new", SENT)]);
        assert_eq!(
            verdicts(&report),
            [("new", "unchanged"), ("send", "unchanged")]
        );
    }

    #[test]
    fn a_trace_that_is_no_longer_produced_keeps_its_baseline() {
        let mut bench = Bench::new();
        bench.check(Mode::Auto, true, &[("send", SENT), ("deny", DENIED)]);
        let report = bench.check(Mode::Auto, true, &[("send", SENT)]);
        assert_eq!(
            verdicts(&report),
            [("deny", "missing"), ("send", "unchanged")]
        );
        assert!(report.approval.approved.is_empty());
        assert_eq!(report.approval.held[0].why, "missing");
        assert!(bench.baseline("deny").is_some());
    }

    #[test]
    fn a_person_confirms_an_automatic_baseline_and_no_person_is_named_auto() {
        let mut bench = Bench::new();
        bench.check(Mode::Auto, true, &[("send", SENT)]);
        let error = approve(&bench.store, "mail", AUTO, &[]).expect_err("a reserved name");
        assert!(error.contains("automatic approvals"), "{error}");
        assert!(bench.baseline("send").expect("kept").automatic);

        let automatic = approvals(&bench.store, "mail").expect("approvals");
        approve(&bench.store, "mail", "ana", &[]).expect("confirm");
        let confirmed = bench.baseline("send").expect("confirmed");
        assert!(!confirmed.automatic);
        assert_eq!(confirmed.approver, "ana");
        assert_eq!(confirmed.check, None);
        assert_eq!(confirmed.trace, automatic["send"].1.trace);
        assert_eq!(
            confirmed.previous.as_deref(),
            Some(automatic["send"].0.as_str())
        );
        let report = bench.check(Mode::Auto, true, &[("send", SENT)]);
        assert_eq!(report.approval.unreviewed, 0);
        assert_eq!(report.tests[0].traces[0].baseline, Some("person"));
    }

    #[test]
    fn automatic_baselines_are_listed_for_a_person_until_one_confirms_them() {
        let mut bench = Bench::new();
        bench.check(Mode::Manual, true, &[("send", SENT)]);
        approve(&bench.store, "mail", "ana", &["send".into()]).expect("approve");
        bench.check(Mode::Auto, true, &[("send", SENT), ("deny", SENT)]);
        let latest = bench.check(Mode::Auto, true, &[("send", SENT), ("deny", DENIED)]);
        assert_eq!(latest.approval.unreviewed, 1);
        assert!(
            latest
                .next
                .iter()
                .any(|step| step.contains("1 automatic baseline(s) await a person")),
            "{:?}",
            latest.next
        );

        let listed_json = |bench: &Bench| -> serde_json::Value {
            let lines = listed(&bench.store, "store", true).expect("list");
            serde_json::from_str(&lines[0]).expect("json")
        };
        let list = listed_json(&bench);
        let automatic = list["automatic"].as_array().expect("automatic");
        assert_eq!(automatic.len(), 1, "{list}");
        let deny = &automatic[0];
        assert_eq!(deny["test"], "mail");
        assert_eq!(deny["trace"], "deny");
        assert_eq!(deny["ref"], "approved-trace/mail/deny");
        assert_eq!(deny["check"].as_str(), latest.revision.as_deref());
        assert_eq!(deny["moves"], 2);
        assert_eq!(deny["moved_back"], false);
        assert_eq!(deny["confirmed"], serde_json::Value::Null);
        assert!(deny["at"].is_u64());
        // The command it gives shows everything accepted since the first automatic baseline.
        let read: Vec<&str> = deny["read"].as_str().expect("read").split(' ').collect();
        let shown = history::diff(&bench.store, read[4], read[5]).expect("diff");
        assert!(
            shown.iter().any(|line| line.contains("denied: Budget")),
            "{shown:?}"
        );
        assert_eq!(list["by_person"][0]["trace"], "send");
        assert_eq!(list["by_person"][0]["approver"], "ana");

        let text = listed(&bench.store, "store", false).expect("list");
        assert_eq!(
            text[1],
            "approved automatically, not confirmed by a person: 1"
        );
        assert!(
            text[2].contains("mail/deny") && text[2].contains("2 automatic approval(s)"),
            "{text:?}"
        );
        assert!(
            text[3].contains("cargo velocity diff") && text[4].contains("--by <name> deny"),
            "{text:?}"
        );

        approve(&bench.store, "mail", "ben", &["deny".into()]).expect("confirm");
        let list = listed_json(&bench);
        assert!(list["automatic"].as_array().expect("automatic").is_empty());
        assert_eq!(list["by_person"].as_array().expect("people").len(), 2);

        // A baseline a check sets over a person's names that person's approval as its start.
        let mut bench = Bench::new();
        bench.check(Mode::Auto, true, &[("send", SENT)]);
        approve(&bench.store, "mail", "ana", &[]).expect("confirm");
        // A person's baseline does not move, so nothing is automatic here.
        bench.check(Mode::Auto, true, &[("send", DENIED)]);
        assert!(
            listed_json(&bench)["automatic"]
                .as_array()
                .expect("automatic")
                .is_empty()
        );
    }

    #[test]
    fn a_baseline_a_person_moved_back_stays_where_they_put_it() {
        let mut bench = Bench::new();
        bench.check(Mode::Auto, true, &[("send", SENT)]);
        bench.check(Mode::Auto, true, &[("send", DENIED)]);
        let name = approval_ref("mail", "send");
        // What `rollback` does once a person runs it at a terminal.
        history::rollback(&bench.store, &name, None).expect("rollback");
        let rolled = bench.store.read_ref(&name).expect("read");

        for _ in 0..2 {
            let report = bench.check(Mode::Auto, true, &[("send", DENIED)]);
            assert_eq!(verdicts(&report), [("send", "changed")]);
            assert!(report.approval.approved.is_empty());
            assert_eq!(report.approval.held[0].why, "rollback");
            assert_eq!(bench.store.read_ref(&name).expect("read"), rolled);
        }
        let lines = listed(&bench.store, "store", true).expect("list");
        let list: serde_json::Value = serde_json::from_str(&lines[0]).expect("json");
        assert_eq!(list["automatic"][0]["moved_back"], true);
        // Behavior that returns to the baseline is unchanged, as with any baseline.
        let report = bench.check(Mode::Auto, true, &[("send", SENT)]);
        assert_eq!(verdicts(&report), [("send", "unchanged")]);
    }

    #[test]
    fn the_file_alone_turns_nothing_on_and_the_check_names_the_person_s_command() {
        let mut bench = Bench::unmarked();
        for _ in 0..2 {
            let report = bench.check(Mode::Auto, true, &[("send", SENT)]);
            assert_eq!(verdicts(&report), [("send", "unapproved")]);
            assert_eq!(
                serde_json::json!(report.approval),
                serde_json::json!({
                    "mode": "manual",
                    "requested": "auto",
                    "enabled_by": null,
                    "approved": [],
                    "held": [],
                    "unreviewed": 0
                })
            );
            assert_eq!(report.approval.mode(), Mode::Manual);
            let step = &report.next[1];
            assert!(
                step.contains("ran in manual mode and set no baseline")
                    && step.contains("`cargo velocity approvals store --auto=on --by=<name>`")
                    && step.contains("Do not run it"),
                "{:?}",
                report.next
            );
            // Nothing was approved, so the trace is still said to need none.
            assert!(report.next[0].ends_with(crate::NO_APPROVAL_NEEDED));
        }
        assert!(bench.baseline("send").is_none());
        assert_eq!(bench.store.read_ref(MARKER_REF).expect("read"), None);
    }

    #[test]
    fn a_person_turns_it_on_and_off_for_one_store_and_the_history_says_who() {
        let mut bench = Bench::unmarked();
        assert!(
            set_auto(&bench.store, true, AUTO)
                .expect_err("a reserved name")
                .contains("give your own")
        );
        // Off where it was never on writes nothing.
        set_auto(&bench.store, false, "ana").expect("off");
        assert_eq!(bench.store.read_ref(MARKER_REF).expect("read"), None);

        let said = set_auto(&bench.store, true, "ana").expect("on");
        assert!(said.contains("is on for this store, set by ana"), "{said}");
        let on = bench.store.read_ref(MARKER_REF).expect("read");
        assert!(
            set_auto(&bench.store, true, "ben")
                .expect("again")
                .contains("already on for this store (set by ana)")
        );
        assert_eq!(bench.store.read_ref(MARKER_REF).expect("read"), on);

        let first = bench.check(Mode::Auto, true, &[("send", SENT)]);
        assert_eq!(first.approval.mode(), Mode::Auto);
        assert_eq!(first.approval.enabled_by.as_deref(), Some("ana"));
        assert_eq!(first.approval.approved.len(), 1);
        // The check set the baseline, so it does not say that no approval is needed.
        assert!(
            first
                .next
                .iter()
                .all(|step| !step.contains(crate::NO_APPROVAL_NEEDED)),
            "{:?}",
            first.next
        );
        // The file asking for manual is stricter, and needs nobody.
        let manual = bench.check(Mode::Manual, true, &[("send", DENIED)]);
        assert_eq!(manual.approval.mode(), Mode::Manual);
        assert!(manual.approval.approved.is_empty());

        set_auto(&bench.store, false, "ben").expect("off");
        let off = bench.check(Mode::Auto, true, &[("send", DENIED)]);
        assert_eq!(verdicts(&off), [("send", "changed")]);
        assert_eq!(off.approval.mode(), Mode::Manual);
        assert_eq!(off.approval.enabled_by, None);
        assert!(off.approval.approved.is_empty());
        assert_eq!(off.approval.unreviewed, 1);
        assert_eq!(bench.baseline("send").expect("kept").check, first.revision);

        let log = history::log(&bench.store, Some(MARKER_REF)).expect("log");
        assert_eq!(log.len(), 2, "{log:?}");
        assert!(
            log[0].ends_with("automatic approval turned off by ben"),
            "{log:?}"
        );
        assert!(
            log[1].ends_with("automatic approval turned on by ana"),
            "{log:?}"
        );
        let list: serde_json::Value =
            serde_json::from_str(&listed(&bench.store, "store", true).expect("list")[0])
                .expect("json");
        assert_eq!(list["auto"]["on"], false);
        assert_eq!(list["auto"]["by"], "ben");
        assert_eq!(
            list["auto"]["enable"],
            "cargo velocity approvals store --auto=on --by=<name>"
        );
        // The marker is not a baseline, whatever kind it is stored under.
        assert_eq!(list["automatic"].as_array().expect("automatic").len(), 1);
        assert!(list["by_person"].as_array().expect("people").is_empty());
        let text = listed(&bench.store, "store", false).expect("list");
        assert!(
            text[0].starts_with("automatic approval: off for this store, set by ben"),
            "{text:?}"
        );
        let fresh = listed(&Bench::unmarked().store, "store", false).expect("list");
        assert!(fresh[0].contains("--auto=on --by=<name>"), "{fresh:?}");
    }

    #[test]
    fn a_change_of_the_mode_in_effect_is_said_and_a_first_check_or_no_change_is_not() {
        let step = mode_changed(Some(Mode::Manual), Mode::Auto).expect("a change");
        assert!(
            step.contains("from manual to auto") && step.contains("a person's decision"),
            "{step}"
        );
        assert!(mode_changed(Some(Mode::Auto), Mode::Manual).is_some());
        assert_eq!(mode_changed(Some(Mode::Auto), Mode::Auto), None);
        assert_eq!(mode_changed(Some(Mode::Manual), Mode::Manual), None);
        assert_eq!(mode_changed(None, Mode::Auto), None);
    }
    #[test]
    fn only_a_baseline_the_latest_passing_check_shows_missing_is_retired() {
        let mut bench = Bench::new();
        bench.check(Mode::Auto, true, &[("send", SENT), ("deny", DENIED)]);
        let name = approval_ref("mail", "deny");
        let held = bench.store.read_ref(&name).expect("read");

        // A test that still runs is not retired this way, whoever asks.
        for named in ["mail/deny", "mail"] {
            let error = retire(&bench.store, "store", named, "ana").expect_err("not missing");
            assert!(
                error.contains("is not missing")
                    && error.contains("cargo velocity approve")
                    && error.contains("cargo velocity rollback"),
                "{error}"
            );
        }
        let error = retire(&bench.store, "store", "mail/other", "ana").expect_err("unknown");
        assert!(error.contains("names no baseline"), "{error}");

        // A failing check shows nothing missing, even when it recorded no such trace.
        bench.check(Mode::Auto, false, &[("send", SENT)]);
        let error = retire(&bench.store, "store", "mail/deny", "ana").expect_err("failed check");
        assert!(error.contains("failed"), "{error}");

        // A passing check does, names the person's command, and retires nothing itself.
        let report = bench.check(Mode::Auto, true, &[("send", SENT)]);
        assert_eq!(
            verdicts(&report),
            [("deny", "missing"), ("send", "unchanged")]
        );
        let step = report
            .next
            .iter()
            .find(|step| step.contains("--retire="))
            .expect("a step for the missing trace");
        assert!(
            step.contains("`cargo velocity approvals store --retire=mail/deny --by=<name>`")
                && step.contains("tell the person")
                && step.contains("Do not run it yourself"),
            "{step}"
        );
        assert_eq!(bench.store.read_ref(&name).expect("read"), held);

        let error = retire(&bench.store, "store", "mail/deny", AUTO).expect_err("reserved");
        assert!(error.contains("give your own"), "{error}");
        // One that is asked for by name and is not missing stops the whole request.
        assert!(retire(&bench.store, "store", "mail/send", "ana").is_err());
        assert_eq!(bench.store.read_ref(&name).expect("read"), held);
        assert!(bench.baseline("deny").is_some());
    }

    #[test]
    fn a_person_retires_a_missing_baseline_and_the_history_keeps_and_restores_it() {
        let mut bench = Bench::new();
        bench.check(Mode::Manual, true, &[("send", SENT), ("old", SENT)]);
        approve(&bench.store, "mail", "ana", &["old".into()]).expect("approve");
        bench.check(
            Mode::Auto,
            true,
            &[("send", SENT), ("old", SENT), ("deny", DENIED)],
        );
        let before = approvals(&bench.store, "mail").expect("approvals");
        let gone = bench.check(Mode::Auto, true, &[("send", SENT)]);

        // Naming the test retires what is missing of it, a person's baseline and a check's
        // alike, and leaves the rest.
        let said = retire(&bench.store, "store", "mail", "ben").expect("retire");
        assert_eq!(said.len(), 3, "{said:?}");
        assert!(
            said[0].starts_with("mail/deny: retired by ben")
                && said[0].contains(&before["deny"].1.trace)
                && said[0].contains("approved automatically")
                && said[0].contains("cargo velocity rollback store approved-trace/mail/deny"),
            "{said:?}"
        );
        assert!(said[1].contains("approved by ana"), "{said:?}");
        assert!(
            said[2].contains("1 other baseline(s) of mail are not missing"),
            "{said:?}"
        );
        let after = approvals(&bench.store, "mail").expect("approvals");
        assert_eq!(after.keys().collect::<Vec<_>>(), ["send"]);
        assert_eq!(after["send"].0, before["send"].0);
        assert!(retire(&bench.store, "store", "mail/deny", "ben").is_err());

        // The store says who, when, from which check, and which baseline it was.
        let name = approval_ref("mail", "deny");
        let log = history::log(&bench.store, Some(&name)).expect("log");
        assert_eq!(log.len(), 2, "{log:?}");
        assert!(log[0].ends_with("baseline retired by ben"), "{log:?}");
        let diff = history::diff(&bench.store, &format!("{name}~1"), &name).expect("diff");
        assert!(diff.contains(&"+ retired: true".to_owned()), "{diff:?}");
        assert!(
            diff.contains(&"approver: \"auto\" -> \"ben\"".to_owned()),
            "{diff:?}"
        );
        assert!(
            diff.iter().any(|line| line.starts_with("check: ")
                && line.ends_with(&format!("\"{}\"", gone.revision.as_deref().unwrap()))),
            "{diff:?}"
        );
        assert!(
            diff.iter().all(|line| !line.starts_with("trace")),
            "the retired baseline's trace is kept: {diff:?}"
        );

        // The next check has nothing to miss, and the list shows what was retired.
        let quiet = bench.check(Mode::Auto, true, &[("send", SENT)]);
        assert_eq!(verdicts(&quiet), [("send", "unchanged")]);
        assert!(quiet.approval.held.is_empty());
        assert!(
            quiet.next.iter().all(|step| !step.contains("--retire=")),
            "{:?}",
            quiet.next
        );
        let listed_json = |bench: &Bench| -> serde_json::Value {
            serde_json::from_str(&listed(&bench.store, "store", true).expect("list")[0])
                .expect("json")
        };
        let list = listed_json(&bench);
        let retired = list["retired"].as_array().expect("retired");
        assert_eq!(retired.len(), 2, "{list}");
        assert_eq!(retired[0]["trace"], "deny");
        assert_eq!(retired[0]["by"], "ben");
        assert_eq!(retired[0]["baseline"], before["deny"].1.trace.as_str());
        assert_eq!(
            retired[0]["restore"],
            "cargo velocity rollback store approved-trace/mail/deny"
        );
        assert_eq!(list["automatic"].as_array().expect("automatic").len(), 1);
        assert!(list["by_person"].as_array().expect("people").is_empty());
        let text = listed(&bench.store, "store", false).expect("list");
        assert!(
            text.contains(&"retired by a person: 2".to_owned()),
            "{text:?}"
        );

        // What `rollback` does once a person runs it: the baseline is back, and missing again.
        history::rollback(&bench.store, &name, None).expect("rollback");
        assert_eq!(
            bench.store.read_ref(&name).expect("read").as_ref(),
            Some(&before["deny"].0)
        );
        let back = bench.check(Mode::Auto, true, &[("send", SENT)]);
        assert_eq!(
            verdicts(&back),
            [("deny", "missing"), ("send", "unchanged")]
        );
        let list = listed_json(&bench);
        let deny = list["automatic"]
            .as_array()
            .expect("automatic")
            .iter()
            .find(|entry| entry["trace"] == "deny")
            .expect("listed again");
        assert_eq!(deny["missing"], true);
        assert_eq!(
            deny["retire"],
            "cargo velocity approvals store --retire=mail/deny --by=<name>"
        );
        let text = listed(&bench.store, "store", false).expect("list");
        assert!(
            text.iter()
                .any(|line| line.contains("missing from the latest check")
                    && line.contains("--retire=mail/deny")),
            "{text:?}"
        );

        // A trace that comes back after its baseline was retired is new behavior again.
        let again = bench.check(Mode::Auto, true, &[("send", SENT), ("old", DENIED)]);
        let old = &again.tests[0].traces[1];
        assert_eq!((old.name.as_str(), old.verdict), ("old", "unapproved"));
        let pinned = bench.baseline("old").expect("a baseline again");
        assert!(pinned.automatic);
        let list = listed_json(&bench);
        let old = list["automatic"]
            .as_array()
            .expect("automatic")
            .iter()
            .find(|entry| entry["trace"] == "old")
            .expect("listed");
        assert_eq!(old["confirmed"], serde_json::Value::Null);
        assert_eq!(old["moves"], 1);
        // And a person can approve over a retirement as over nothing.
        retire(&bench.store, "store", "mail/deny", "ben").expect("retire again");
        bench.check(
            Mode::Manual,
            true,
            &[("send", SENT), ("old", DENIED), ("deny", SENT)],
        );
        approve(&bench.store, "mail", "ana", &["deny".into()]).expect("approve");
        assert_eq!(bench.baseline("deny").expect("approved").approver, "ana");
    }
}
