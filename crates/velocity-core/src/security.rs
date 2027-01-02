//! The objects the security gate keeps in a store, so that every reader has one shape.
//!
//! `cargo velocity secure` writes a [`Run`] under [`RUN_REF`] and `cargo velocity waive` a
//! [`Waiver`] under [`WAIVER_REFS`]. Both are stored as manifests that say what they are in
//! `kind`, so a store that holds them still opens with a Velocity that has never heard of them.
//! Nothing here runs anything or decides anything: these are the records.
// file-kw: finding vulnerability scan result schema
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The latest gate run. Its history is every earlier one.
pub const RUN_REF: &str = "security/run";
/// The `[secure]` table a person accepted at a terminal.
pub const ACCEPTED_REF: &str = "security/accepted";
/// One ref for each waived finding: `security/waiver/<finding id>`.
pub const WAIVER_REFS: &str = "security/waiver/";
/// What a stored run says it is.
pub const RUN_KIND: &str = "security-run";
/// What a stored waiver says it is.
pub const WAIVER_KIND: &str = "security-waiver";
/// What the accepted table says it is.
pub const ACCEPTED_KIND: &str = "security-accepted";

/// How much a finding matters. The order is the order of the words.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Info,
    Low,
    #[default]
    Medium,
    High,
    Critical,
}

impl Severity {
    pub const ALL: [Self; 5] = [
        Self::Critical,
        Self::High,
        Self::Medium,
        Self::Low,
        Self::Info,
    ];

    pub fn word(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Critical => "critical",
        }
    }

    pub fn parse(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|level| level.word() == word)
    }
}

/// What a finding concerns, so a view can show it beside the right row. `kind` is
/// `transition`, `policy`, `binding`, `component`, `dependency`, `file`, `trace`, `profile` or
/// `project`.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct Subject {
    pub kind: String,
    pub id: String,
}

/// How a finding stands in one run.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FindingState {
    #[default]
    Open,
    Waived,
    WaiverExpired,
}

/// One thing a scanner reported.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct Finding {
    /// The same from run to run while the thing found stays where it is.
    pub id: String,
    pub scanner: String,
    pub rule: String,
    pub severity: Severity,
    pub title: String,
    pub message: String,
    pub subject: Subject,
    /// `file:line` when there is one.
    pub at: Option<String>,
    /// For a dependency, the version found. A waiver remembers it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// The SSDF tasks it is evidence about.
    pub ssdf: Vec<String>,
    /// When a run first reported it, in seconds since the Unix epoch.
    pub first_seen: u64,
    pub state: FindingState,
    /// The waiver object that covers it, when one does.
    pub waiver: Option<String>,
    pub repair: String,
}

/// How one scanner fared in a run. `status` is `clean`, `findings`, `not_run` or `error`.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct Scanner {
    pub id: String,
    /// `builtin` or `tool`.
    pub kind: String,
    pub status: String,
    /// Why it did not run: `not_installed`, `not_accepted`, `skipped`, `offline`, `timeout`
    /// or `not_applicable`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// The program that did the work and its version, when it said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    pub ssdf: Vec<String>,
    /// The command line of a declared tool, as it would be started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<Vec<String>>,
    /// Something a person should know about the result, in a sentence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// One SSDF practice against a run. `status` is `evidence`, `gap` (a scanner mapped to it did
/// not run) or `organisational` (no tool can show it).
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct Practice {
    pub id: String,
    pub title: String,
    /// The tasks the run has evidence about.
    pub tasks: Vec<String>,
    /// The practice's other tasks, which nothing here covers.
    pub not_covered: Vec<String>,
    pub status: String,
    pub from: Vec<String>,
}

/// A binary the gate was pointed at.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct Binary {
    pub path: String,
    pub sha256: Option<String>,
    /// Whether it carries the dependency list `cargo auditable` embeds.
    pub auditable: bool,
}

/// What a run stored beside its findings.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct Evidence {
    /// The object holding the bill of materials.
    pub sbom: Option<String>,
    /// The composition the run saw, which is the list of ports, bindings and their crates.
    pub surface: Option<String>,
    pub binaries: Vec<Binary>,
    /// `unsafe` outside test code, by file.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub unsafe_code: BTreeMap<String, u64>,
    /// Bindings whose crate does cryptography, as `Component.port: crate version`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub crypto: Vec<String>,
}

/// What the run was made from, so a later check can say the run is stale.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct Inputs {
    pub cargo_lock: Option<String>,
    pub policies: Option<String>,
    pub secure: String,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct WaiverCounts {
    pub standing: u64,
    pub expired: u64,
    pub void: u64,
    pub revoked: u64,
    pub orphaned: u64,
    /// Findings whose waiver ends within seven days.
    pub expiring_soon: Vec<String>,
}

/// One gate run as it is stored. It holds no time of its own and no durations, so a run over
/// the same inputs is the same object and the ref does not move: the ref's history gives the
/// times.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct Run {
    pub kind: String,
    /// No unwaived finding at or above `fail_on`.
    pub ok: bool,
    /// Every configured scanner ran.
    pub complete: bool,
    /// The version of the SSDF table `practices` was read from.
    pub ssdf: String,
    pub fail_on: Severity,
    /// Whether `[secure]` is what a person accepted.
    pub accepted: bool,
    pub secure_change: Vec<String>,
    pub scanners: Vec<Scanner>,
    pub findings: Vec<Finding>,
    /// Open findings by severity, and `waived`.
    pub counts: BTreeMap<String, u64>,
    pub waivers: WaiverCounts,
    /// Results a tool suppressed by its own means: an ignore list, a comment in the source.
    pub tool_suppressed: Vec<String>,
    pub evidence: Evidence,
    pub practices: Vec<Practice>,
    pub inputs: Inputs,
    /// The check revision at the time, which ties the run to the sources it saw.
    pub check: Option<String>,
}

/// What a waiver remembers of the finding it covers.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct Snapshot {
    pub id: String,
    pub scanner: String,
    pub rule: String,
    pub severity: Severity,
    pub title: String,
    pub subject: Subject,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

impl Snapshot {
    pub fn of(finding: &Finding) -> Self {
        Self {
            id: finding.id.clone(),
            scanner: finding.scanner.clone(),
            rule: finding.rule.clone(),
            severity: finding.severity,
            title: finding.title.clone(),
            subject: finding.subject.clone(),
            version: finding.version.clone(),
        }
    }
}

/// A person's word that a finding is known and acceptable until a time. A ref is never
/// deleted: extending and revoking are new values, and each names the one it replaces.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct Waiver {
    pub kind: String,
    pub finding: Snapshot,
    pub by: String,
    pub reason: String,
    /// Seconds since the Unix epoch after which it no longer counts. Absent is no end, which
    /// only a finding of `medium` or lower may have.
    pub valid_thru: Option<u64>,
    pub recorded: u64,
    pub previous: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub revoked: bool,
}

/// How a waiver stands against the finding a run reported, or against none.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum WaiverState {
    Standing,
    Expired,
    Revoked,
    /// The finding is no longer the one that was waived: it is more severe, or the
    /// dependency is another version.
    Void,
    /// The latest run did not report its finding. Kept, not deleted.
    Orphaned,
}

impl WaiverState {
    pub fn word(self) -> &'static str {
        match self {
            Self::Standing => "standing",
            Self::Expired => "expired",
            Self::Revoked => "revoked",
            Self::Void => "void",
            Self::Orphaned => "orphaned",
        }
    }
}

impl Waiver {
    /// How it stands at `now` against the finding the latest run reported under its id.
    pub fn state(&self, finding: Option<&Finding>, now: u64) -> WaiverState {
        if self.revoked {
            return WaiverState::Revoked;
        }
        let Some(finding) = finding else {
            return WaiverState::Orphaned;
        };
        let moved = finding.subject.kind == "dependency" && finding.version != self.finding.version;
        if finding.severity > self.finding.severity || moved {
            return WaiverState::Void;
        }
        match self.valid_thru {
            Some(end) if end <= now => WaiverState::Expired,
            _ => WaiverState::Standing,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finding(severity: Severity, version: Option<&str>) -> Finding {
        Finding {
            id: "f1".into(),
            severity,
            subject: Subject {
                kind: if version.is_some() {
                    "dependency"
                } else {
                    "file"
                }
                .into(),
                id: "thing".into(),
            },
            version: version.map(str::to_owned),
            ..Finding::default()
        }
    }

    #[test]
    fn a_waiver_stands_until_its_time_and_goes_void_when_the_finding_is_no_longer_the_same() {
        let waived = finding(Severity::Medium, Some("1.2.3"));
        let waiver = Waiver {
            kind: WAIVER_KIND.into(),
            finding: Snapshot::of(&waived),
            valid_thru: Some(100),
            ..Waiver::default()
        };
        assert_eq!(waiver.state(Some(&waived), 99), WaiverState::Standing);
        assert_eq!(waiver.state(Some(&waived), 100), WaiverState::Expired);
        assert_eq!(waiver.state(None, 0), WaiverState::Orphaned);
        // More severe than what was accepted, or another version of the dependency.
        let worse = finding(Severity::High, Some("1.2.3"));
        assert_eq!(waiver.state(Some(&worse), 0), WaiverState::Void);
        let moved = finding(Severity::Medium, Some("1.2.4"));
        assert_eq!(waiver.state(Some(&moved), 0), WaiverState::Void);
        // Less severe is still covered, and no end means it stands.
        let milder = finding(Severity::Low, Some("1.2.3"));
        assert_eq!(waiver.state(Some(&milder), 0), WaiverState::Standing);
        let endless = Waiver {
            valid_thru: None,
            ..waiver.clone()
        };
        assert_eq!(
            endless.state(Some(&waived), u64::MAX),
            WaiverState::Standing
        );
        let revoked = Waiver {
            revoked: true,
            ..waiver
        };
        assert_eq!(revoked.state(Some(&waived), 0), WaiverState::Revoked);
    }

    #[test]
    fn severities_are_ordered_and_written_as_their_words() {
        assert!(Severity::Critical > Severity::High && Severity::Low > Severity::Info);
        assert_eq!(serde_json::to_string(&Severity::High).unwrap(), "\"high\"");
        assert_eq!(Severity::parse("critical"), Some(Severity::Critical));
        assert_eq!(Severity::parse("severe"), None);
        assert_eq!(
            serde_json::to_string(&FindingState::WaiverExpired).unwrap(),
            "\"waiver_expired\""
        );
    }
}
