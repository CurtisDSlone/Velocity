//! The security gate's part of the report: what `cargo velocity secure` stored, and the
//! waivers with their history.
//!
//! It is read from `security/run`, `security/accepted` and `security/waiver/*` and shown.
//! Nothing here runs a scanner, and nothing records or changes a waiver: that is
//! `cargo velocity waive`, at a terminal. So that the same store gives the same page, a
//! waiver's state is told as of the moment the store last heard of the gate (its latest run,
//! or a waiver recorded after it) and not as of when the page is written.
// file-kw: vulnerability findings waivers report page
use crate::VelocityConfig;
use crate::secure::{self, waiver};
use serde::Serialize;
use velocity_core::security::{
    Evidence, Finding, Practice, RUN_REF, Run, Scanner, Severity, Snapshot,
};
use velocity_store::Store;

#[derive(Serialize)]
pub struct Security {
    pub run: Head,
    /// How `[secure]` in `Velocity.toml` differed from what a person accepted, at the run.
    pub secure_change: Vec<String>,
    /// The tools a person accepted for this store, as `id: command`. Absent when nobody has
    /// accepted a `[secure]` table.
    pub accepted_tools: Option<Vec<String>>,
    pub scanners: Vec<Scanner>,
    /// The findings of the latest run, most severe first, each with its state.
    pub findings: Vec<Finding>,
    pub waivers: Vec<WaiverRow>,
    /// The SSDF practices, each with what the run gives for it.
    pub practices: Vec<Practice>,
    /// Crates with a finding or a waiver.
    pub dependencies: Vec<Dependency>,
    pub tool_suppressed: Vec<String>,
    pub evidence: Evidence,
    /// The gate's runs, oldest first, the newest last.
    pub runs: Vec<RunRow>,
    pub runs_total: u64,
}

#[derive(Serialize)]
pub struct Head {
    pub revision: String,
    pub at: Option<u64>,
    pub ok: bool,
    pub complete: bool,
    pub accepted: bool,
    /// Whether `Cargo.lock`, a policy or `[secure]` changed since the run. Known only with
    /// `--config`.
    pub stale: Option<bool>,
    pub ssdf: String,
    pub fail_on: Severity,
    /// The check revision that was the latest when the gate ran.
    pub check: Option<String>,
    /// The moment waiver states on this page are told as of.
    pub as_of: u64,
}

#[derive(Serialize)]
pub struct WaiverRow {
    pub finding: String,
    pub snapshot: Snapshot,
    /// `standing`, `expired`, `revoked`, `void` or `orphaned`.
    pub state: &'static str,
    pub why: Option<String>,
    pub by: String,
    pub reason: String,
    pub recorded: u64,
    pub valid_thru: Option<u64>,
    /// Every value the waiver's ref has held, oldest first.
    pub history: Vec<Event>,
}

#[derive(Serialize)]
pub struct Event {
    pub at: u64,
    /// `recorded`, `extended`, `revoked` or `rolled_back`.
    pub action: &'static str,
    pub by: String,
    pub reason: String,
    pub valid_thru: Option<u64>,
    pub object: String,
}

#[derive(Serialize)]
pub struct Dependency {
    pub name: String,
    pub version: Option<String>,
    pub findings: Vec<String>,
}

#[derive(Serialize)]
pub struct RunRow {
    pub revision: String,
    pub at: u64,
    pub ok: bool,
    pub complete: bool,
    /// Findings at or above the run's threshold that no waiver covered.
    pub open: u64,
    pub waived: u64,
}

fn run_row(store: &Store, change: &velocity_store::RefChange) -> Option<RunRow> {
    let object = store.get(&change.next).ok()?;
    let run: Run = serde_json::from_slice(&object.payload).ok()?;
    Some(RunRow {
        revision: change.next.as_str().to_owned(),
        at: change.at,
        ok: run.ok,
        complete: run.complete,
        open: run
            .findings
            .iter()
            .filter(|finding| {
                finding.severity >= run.fail_on
                    && finding.state != velocity_core::security::FindingState::Waived
            })
            .count() as u64,
        waived: run.counts.get("waived").copied().unwrap_or(0),
    })
}

/// The section, or nothing when no gate has run on this store.
pub fn build(
    store: &Store,
    config: Option<&VelocityConfig>,
    limit: usize,
    cuts: &mut Vec<String>,
    missing: &mut Vec<String>,
) -> Option<Security> {
    let moves = store
        .history(RUN_REF)
        .ok()
        .filter(|moves| !moves.is_empty())?;
    let moved = moves.last().map(|change| change.at);
    let recorded = waiver::all(store)
        .ok()?
        .iter()
        .map(|(_, _, held)| held.recorded)
        .max();
    let as_of = moved.max(recorded).unwrap_or(0);
    let (revision, run, listed) = match secure::listing(store, as_of) {
        Ok(Some(listing)) => listing,
        Ok(None) => return None,
        Err(error) => {
            missing.push(format!("The security gate's run: {error}"));
            return None;
        }
    };
    let waivers: Vec<WaiverRow> = listed
        .into_iter()
        .filter_map(|listed| {
            let (_, held) = waiver::read(store, &listed.finding).ok()??;
            let history = waiver::history(store, &listed.finding)
                .unwrap_or_default()
                .into_iter()
                .map(|entry| Event {
                    at: entry.at,
                    action: entry.action,
                    by: entry.waiver.by,
                    reason: entry.waiver.reason,
                    valid_thru: entry.waiver.valid_thru,
                    object: entry.object,
                })
                .collect();
            Some(WaiverRow {
                finding: listed.finding,
                snapshot: held.finding,
                state: listed.state,
                why: listed.why,
                by: listed.by,
                reason: listed.reason,
                recorded: listed.recorded,
                valid_thru: listed.valid_thru,
                history,
            })
        })
        .collect();
    let mut dependencies: Vec<Dependency> = Vec::new();
    let mut crate_of = |id: &str, version: Option<&str>, finding: &str| {
        let name = id.split('@').next().unwrap_or(id);
        match dependencies.iter_mut().find(|known| known.name == name) {
            Some(known) => {
                if !known.findings.iter().any(|held| held == finding) {
                    known.findings.push(finding.to_owned());
                }
            }
            None => dependencies.push(Dependency {
                name: name.to_owned(),
                version: version.map(str::to_owned),
                findings: vec![finding.to_owned()],
            }),
        }
    };
    for finding in run
        .findings
        .iter()
        .filter(|f| f.subject.kind == "dependency")
    {
        crate_of(&finding.subject.id, finding.version.as_deref(), &finding.id);
    }
    for row in waivers
        .iter()
        .filter(|w| w.snapshot.subject.kind == "dependency")
    {
        crate_of(
            &row.snapshot.subject.id,
            row.snapshot.version.as_deref(),
            &row.finding,
        );
    }
    dependencies.sort_by(|left, right| left.name.cmp(&right.name));
    let total = moves.len();
    if total > limit {
        cuts.push(format!(
            "Security gate runs: the newest {limit} of {total} are listed."
        ));
    }
    let runs = moves[total.saturating_sub(limit)..]
        .iter()
        .filter_map(|change| run_row(store, change))
        .collect();
    if config.is_none() {
        missing.push(
            "Whether the security gate's run is stale: that compares Cargo.lock, the policies and [secure] with what the run saw. Give --config=<Velocity.toml> to tell.".into(),
        );
    }
    Some(Security {
        run: Head {
            revision,
            at: moved,
            ok: run.ok,
            complete: run.complete,
            accepted: run.accepted,
            stale: config.map(|config| secure::inputs(config) != run.inputs),
            ssdf: run.ssdf,
            fail_on: run.fail_on,
            check: run.check,
            as_of,
        },
        secure_change: run.secure_change,
        accepted_tools: secure::accepted(store).ok().flatten().map(|held| {
            held.tools
                .iter()
                .map(|tool| format!("{}: {}", tool.id, tool.command.join(" ")))
                .collect()
        }),
        scanners: run.scanners,
        findings: run.findings,
        waivers,
        practices: run.practices,
        dependencies,
        tool_suppressed: run.tool_suppressed,
        evidence: run.evidence,
        runs,
        runs_total: total as u64,
    })
}

impl Security {
    /// The ids of the findings about one subject.
    pub fn about(&self, kind: &str, id: &str) -> Vec<String> {
        self.findings
            .iter()
            .filter(|finding| finding.subject.kind == kind && finding.subject.id == id)
            .map(|finding| finding.id.clone())
            .collect()
    }
}
