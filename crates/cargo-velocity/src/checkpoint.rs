//! The feedback ref publishes one immutable record per development check.
//! Source trees and blobs share the same Velocity object store as verification evidence.
// file-kw: snapshot history feedback record revision restore last good
use super::{Report, VelocityConfig, compiled_policies, hash_bytes, put_json};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};
use velocity_store::{ObjectId, ObjectKind, Store};

pub const HEAD: &str = "feedback/latest";
type Result<T> = std::result::Result<T, String>;
fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

pub mod recovery;
mod source;
use source::{Source, Trees};

#[derive(Serialize, Deserialize)]
struct Revision {
    parent: Option<ObjectId>,
    config: PathBuf,
    source: Option<Source>,
    objective: Option<String>,
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    cwd: Option<PathBuf>,
    #[serde(default)]
    scopes: BTreeMap<String, Vec<PathBuf>>,
    #[serde(default)]
    recovery: Option<recovery::Repair>,
    passed: bool,
    composition: String,
    contract: String,
    #[serde(default)]
    contracts: BTreeMap<String, String>,
    #[serde(default)]
    invariants: crate::exploration::Findings,
    policies: Vec<(String, String, String)>,
    results: BTreeMap<String, String>,
    traces: BTreeMap<String, BTreeMap<String, String>>,
    review: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    evidence_gaps: Option<Gaps>,
    /// Present when the check ran under `[approval] mode = "auto"`. Absent means manual.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    approval_mode: Option<crate::approval::Mode>,
    /// What the check cost. Absent on revisions recorded before checks were measured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    metrics: Option<crate::metrics::Metrics>,
}

#[derive(Serialize, Deserialize)]
struct Gaps {
    transitions: BTreeSet<String>,
    tests: BTreeSet<String>,
}

#[derive(Serialize)]
pub(super) struct GapDiff {
    added: Gaps,
    no_longer_listed: Gaps,
}

impl Gaps {
    fn difference(&self, old: &Self) -> Self {
        Self {
            transitions: &self.transitions - &old.transitions,
            tests: &self.tests - &old.tests,
        }
    }
    fn compare(&self, old: &Self) -> GapDiff {
        GapDiff {
            added: self.difference(old),
            no_longer_listed: old.difference(self),
        }
    }
}

fn read(store: &Store, id: &ObjectId) -> Result<Revision> {
    let obj = store.get(id).map_err(text)?;
    if obj.kind != ObjectKind::Checkpoint {
        return Err("expected a development checkpoint".into());
    }
    serde_json::from_slice(&obj.payload).map_err(text)
}

/// The latest check: its revision, whether it passed, and the traces each test produced in it.
pub(crate) struct LatestCheck {
    pub id: ObjectId,
    pub passed: bool,
    pub traces: BTreeMap<String, BTreeMap<String, String>>,
}

pub(crate) fn latest(store: &Store) -> Result<Option<LatestCheck>> {
    let Some(id) = store.read_ref(HEAD).map_err(text)? else {
        return Ok(None);
    };
    let revision = read(store, &id)?;
    Ok(Some(LatestCheck {
        id,
        passed: revision.passed,
        traces: revision.traces,
    }))
}

pub struct Capture {
    trees: Trees,
    before: Source,
}
impl Capture {
    pub fn begin(
        store: &Store,
        parent: Option<&ObjectId>,
        dir: &str,
        config: &str,
        explicit: bool,
    ) -> Result<Option<Self>> {
        let previous = parent.map(|id| read(store, id)).transpose()?;
        let config = Path::new(config).canonicalize().map_err(text)?;
        if previous.as_ref().is_some_and(|r| r.config != config) {
            return Err("use a separate development store for each Velocity.toml".into());
        }
        if !explicit && previous.as_ref().and_then(|r| r.source.as_ref()).is_none() {
            return Ok(None);
        }
        let trees = Trees::open(dir, config.parent().unwrap())?;
        let before = trees.snapshot(store)?;
        Ok(Some(Self { trees, before }))
    }
}

#[derive(Serialize)]
pub struct Difference {
    test: String,
    trace: String,
    before: Option<String>,
    after: Option<String>,
    diff: Vec<String>,
}

// Keep the rolling comparison independent of any human-selected reference.
fn differences(
    store: &Store,
    previous: Option<&Revision>,
    now: &BTreeMap<String, BTreeMap<String, String>>,
) -> Result<Vec<Difference>> {
    let empty = BTreeMap::new();
    let old = previous.map(|r| &r.traces).unwrap_or(&empty);
    let mut changes = Vec::new();
    for test in old.keys().chain(now.keys()).collect::<BTreeSet<_>>() {
        let empty = BTreeMap::new();
        let before = old.get(test).unwrap_or(&empty);
        let after = now.get(test).unwrap_or(&empty);
        for trace in before.keys().chain(after.keys()).collect::<BTreeSet<_>>() {
            let (a, b) = (before.get(trace), after.get(trace));
            if a == b {
                continue;
            }
            let load = |id: Option<&String>| {
                id.map(|id| super::trace_json(store, id))
                    .transpose()
                    .map(|o| o.unwrap_or_default())
            };
            changes.push(Difference {
                test: test.clone(),
                trace: trace.clone(),
                before: a.cloned(),
                after: b.cloned(),
                diff: super::diff_json("", &load(a)?, &load(b)?),
            });
        }
    }
    Ok(changes)
}

pub fn record(
    store: &Store,
    config: &VelocityConfig,
    config_path: &str,
    report: &mut Report,
    capture: Option<Capture>,
    objective: Option<&str>,
) -> Result<ObjectId> {
    let parent = report
        .previous
        .as_deref()
        .map(ObjectId::from_hex)
        .transpose()
        .map_err(text)?;
    let previous = parent.as_ref().map(|id| read(store, id)).transpose()?;
    let source = if let Some(c) = capture {
        if c.before != c.trees.snapshot(store)? {
            return Err("source changed during verification. Run check again before publishing a checkpoint".into());
        }
        Some(c.before)
    } else {
        None
    };
    let traces: BTreeMap<_, BTreeMap<_, _>> = report
        .tests
        .iter()
        .map(|test| {
            (
                test.id.clone(),
                test.traces
                    .iter()
                    .filter_map(|t| Some((t.name.clone(), t.trace.clone()?)))
                    .collect(),
            )
        })
        .collect();
    report.behavior_diff = differences(store, previous.as_ref(), &traces)?;
    report.behavioral_changes = report.behavior_diff.len();
    let contract = hash_bytes(&fs::read(config_path).map_err(text)?);
    let policies = compiled_policies(config)?;
    if !report.composition_change.is_empty()
        || previous.as_ref().is_none_or(|p| {
            p.composition != report.composition
                || p.traces != traces
                || p.policies != policies
                || p.contract != contract
        })
    {
        report.review = "available"
    }
    let config_path = Path::new(config_path).canonicalize().map_err(text)?;
    let gaps = Gaps {
        transitions: report
            .transitions_without_evidence
            .iter()
            .cloned()
            .collect(),
        tests: report.tests_without_evidence.iter().cloned().collect(),
    };
    report.evidence_gap_diff = previous
        .as_ref()
        .filter(|p| p.config == config_path)
        .and_then(|p| p.evidence_gaps.as_ref())
        .map(|old| gaps.compare(old));
    let revision = Revision {
        parent,
        config: config_path,
        evidence_gaps: Some(gaps),
        source,
        objective: objective.map(str::to_owned),
        cwd: Some(
            std::env::current_dir()
                .map_err(text)?
                .canonicalize()
                .map_err(text)?,
        ),
        scopes: std::mem::take(&mut report.scopes),
        reason: report.reason.clone(),
        recovery: report.recovery.clone(),
        passed: report.ok,
        composition: report.composition.clone(),
        contract,
        contracts: report.contracts.clone(),
        invariants: report.invariants.clone(),
        policies,
        results: report
            .tests
            .iter()
            .map(|t| (t.id.clone(), t.result.clone()))
            .collect(),
        traces,
        review: report.review.into(),
        approval_mode: Some(report.approval.mode())
            .filter(|mode| *mode == crate::approval::Mode::Auto),
        metrics: Some(report.metrics.clone()),
    };
    // Who may set a baseline is a person's decision, so a change in effect is never silent.
    let was = previous
        .as_ref()
        .map(|p| p.approval_mode.unwrap_or_default());
    if let Some(step) = crate::approval::mode_changed(was, report.approval.mode()) {
        report.next.insert(0, step);
    }
    let obligations_changed = previous.as_ref().is_some_and(|p| !p.compatible(&revision));
    if report.recovery.is_some() && obligations_changed {
        return Err("recovered files changed the declared obligations. Inspect the source and run check explicitly".into());
    }
    let id = put_json(store, ObjectKind::Checkpoint, &revision);
    if !revision.passed || obligations_changed || revision.recovery.is_some() {
        report.diagnosis = Some(recovery::diagnose(store, &id, &revision)?);
    }
    if revision.source.is_some() {
        report.checkpoint = Some(id.as_str().into());
        report.last_good = last_good(store, &id)?.map(|v| v.as_str().to_owned());
    }
    report
        .next
        .insert(0, if report.ok { "continue" } else { "repair" }.into());
    Ok(id)
}

impl Revision {
    fn compatible(&self, other: &Self) -> bool {
        self.config == other.config
            && self.contracts == other.contracts
            && self.contract == other.contract
            && self.policies == other.policies
            && self.composition == other.composition
    }
}

fn last_good(store: &Store, head: &ObjectId) -> Result<Option<ObjectId>> {
    let current = read(store, head)?;
    let mut cursor = Some(head.clone());
    while let Some(id) = cursor {
        let r = read(store, &id)?;
        if r.passed
            && r.source.as_ref().is_some_and(|source| source.native())
            && r.compatible(&current)
        {
            return Ok(Some(id));
        }
        cursor = r.parent;
    }
    Ok(None)
}

pub fn command(store: &Store, dir: &str, verb: &str, mut args: Vec<String>) -> Result<()> {
    let json = args.iter().any(|s| s == "--json");
    let apply = args.iter().any(|s| s == "--apply");
    let paths: Vec<_> = args
        .iter()
        .filter_map(|a| a.strip_prefix("--path=").map(str::to_owned))
        .collect();
    args.retain(|a| a != "--json" && a != "--apply" && !a.starts_with("--path="));
    if (verb != "restore" && (apply || !args.is_empty() || !paths.is_empty()))
        || (verb == "restore" && args.len() != 1)
    {
        return Err("expected history, last-good or restore <revision> [--apply]".into());
    }
    let head = store
        .read_ref(HEAD)
        .map_err(text)?
        .ok_or("no development history")?;
    let value = match verb {
        "history" => {
            let mut rows = Vec::new();
            let mut cursor = Some(head);
            while let Some(id) = cursor {
                let r = read(store, &id)?;
                rows.push(json!({"revision":id,"passed":r.passed,"review":r.review,"source":r.source,"objective":r.objective,"reason":r.reason,"recovery":r.recovery,"parent":r.parent}));
                cursor = r.parent;
            }
            serde_json::Value::Array(rows)
        }
        "metrics" => {
            let mut samples = Vec::new();
            let mut cursor = Some(head);
            while let Some(id) = cursor {
                let r = read(store, &id)?;
                samples.push(crate::metrics::Sample {
                    revision: id.as_str().to_owned(),
                    passed: r.passed,
                    metrics: r.metrics,
                });
                cursor = r.parent;
            }
            samples.reverse();
            if !json {
                print!("{}", crate::metrics::text(&samples));
                return Ok(());
            }
            json!({"summary":crate::metrics::summary(&samples),"checks":crate::metrics::rows(&samples)})
        }
        "last-good" => {
            json!({"revision":last_good(store,&head)?.ok_or("no compatible passing source checkpoint")?})
        }
        _ => {
            let target = super::history::resolve(store, &args[0])?;
            let mut cursor = Some(head.clone());
            while cursor.as_ref() != Some(&target) {
                cursor = read(store, &cursor.ok_or("revision is outside this history")?)?.parent;
            }
            let from = read(store, &head)?.source.ok_or("run checkpoint first")?;
            let to = read(store, &target)?
                .source
                .ok_or("target has no source snapshot")?;
            let latest = read(store, &head)?;
            let trees = Trees::open(dir, latest.config.parent().ok_or("invalid config path")?)?;
            if !std::env::current_dir()
                .map_err(text)?
                .canonicalize()
                .map_err(text)?
                .starts_with(&from.root)
            {
                return Err("run restore inside the original source root".into());
            }
            let paths = trees.restore(
                store,
                &from,
                &to,
                apply,
                &paths.iter().map(String::as_str).collect::<Vec<_>>(),
            )?;
            json!({"applied":apply,"from":head,"to":target,"paths":paths,"next":"check"})
        }
    };
    if json {
        println!("{value}")
    } else {
        println!("{}", serde_json::to_string_pretty(&value).map_err(text)?)
    }
    Ok(())
}

#[cfg(test)]
mod gap_tests {
    use super::*;
    #[test]
    fn reports_gap_changes_without_claiming_removed_tests_are_covered() {
        let before = Gaps {
            transitions: ["stale".into()].into(),
            tests: ["removed".into()].into(),
        };
        let after = Gaps {
            transitions: ["stale".into(), "added".into()].into(),
            tests: ["silent".into()].into(),
        };
        assert_eq!(
            json!(after.compare(&before)),
            json!({"added":{"transitions":["added"],"tests":["silent"]},"no_longer_listed":{"transitions":[],"tests":["removed"]}})
        );
    }
}
