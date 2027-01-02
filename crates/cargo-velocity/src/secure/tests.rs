//! The gate end to end, against temporary stores and tools that are scripts written here. No
//! test starts a real scanner or reaches the network: each names the scanners it runs.
#![cfg(unix)]
use super::*;
use std::fs;
use std::path::Path;
use velocity_core::security::WAIVER_REFS;

const DAY: u64 = 86_400;
/// 2027-01-01 00:00:00 UTC.
const NOW: u64 = 1_798_761_600;

struct Project {
    root: tempfile::TempDir,
}

impl Project {
    fn new(secure: &str) -> Self {
        let project = Self {
            root: tempfile::tempdir().expect("directory"),
        };
        project.write("Velocity.toml", secure);
        project
    }

    fn path(&self) -> &Path {
        self.root.path()
    }

    fn write(&self, name: &str, body: &str) {
        let path = self.path().join(name);
        fs::create_dir_all(path.parent().expect("parent")).expect("directory");
        fs::write(path, body).expect("write");
    }

    fn config(&self) -> VelocityConfig {
        crate::load_config(self.path().join("Velocity.toml").to_str().expect("path"))
    }

    fn store(&self) -> Store {
        Store::open(self.path().join("store")).expect("store")
    }

    fn options(&self, only: &[&str], now: u64) -> Options {
        Options {
            only: Some(only.iter().map(|id| (*id).to_owned()).collect()),
            offline: false,
            strict: false,
            now,
            store_dir: "store".into(),
            config_path: "Velocity.toml".into(),
        }
    }

    fn gate(&self, only: &[&str], now: u64) -> Gate {
        gate(&self.config(), &self.store(), &self.options(only, now)).expect("gate")
    }

    /// What `bootstrap` does for a person at a terminal.
    fn accept(&self) {
        accept(&self.store(), &self.config().secure.declared()).expect("accept");
    }
}

fn scanner<'a>(gate: &'a Gate, id: &str) -> &'a velocity_core::security::Scanner {
    gate.run
        .scanners
        .iter()
        .find(|scanner| scanner.id == id)
        .expect("scanner")
}

/// A tool entry whose command is a script in the project.
fn tool(id: &str, format: &str, more: &str) -> String {
    format!(
        "[[secure.tools]]\nid = \"{id}\"\ncommand = [\"sh\", \"{id}.sh\"]\nformat = \"{format}\"\nssdf = [\"PW.7.2\"]\n{more}\n"
    )
}

const LINES: &str = r#"touch started
echo '{"rule":"weak-hash","message":"md5 used for a session token","severity":"high","file":"src/session.rs","line":41}'
echo '{"rule":"style","message":"a note"}'
"#;

#[test]
fn a_tool_an_agent_adds_is_not_started_until_a_person_accepts_it() {
    let project = Project::new(&tool("lint", "jsonl", ""));
    project.write("lint.sh", LINES);
    let started = project.path().join("started");

    // Declared, and nobody accepted it: it is not started, and the run says who decides.
    let first = project.gate(&["lint"], NOW);
    assert!(!started.exists(), "an unaccepted tool was started");
    let lint = scanner(&first, "lint");
    assert_eq!(
        (lint.status.as_str(), lint.why.as_deref()),
        ("not_run", Some("not_accepted"))
    );
    assert!(!first.run.accepted && !first.run.complete);
    assert_eq!(first.run.secure_change, ["added tool lint: sh lint.sh"]);
    assert!(
        first.next[0].contains("added tool lint: sh lint.sh")
            && first.next[0].contains("a person's decision")
            && first.next[0].contains("cargo velocity bootstrap store Velocity.toml")
            && first.next[0].contains("Do not run it"),
        "{:?}",
        first.next
    );
    // Nothing was found, so the gate stands; that it stands over less is said, and --strict
    // does not let it pass.
    assert!(first.run.ok && first.passed);
    let strict = Options {
        strict: true,
        ..project.options(&["lint"], NOW)
    };
    let strict = gate(&project.config(), &project.store(), &strict).expect("gate");
    assert!(
        !strict.passed && strict.next[0].contains("--strict"),
        "{:?}",
        strict.next
    );
    assert!(!started.exists());

    // A person accepts the list. Now it runs, and its lines are findings.
    project.accept();
    let second = project.gate(&["lint"], NOW);
    assert!(started.exists());
    assert_eq!(scanner(&second, "lint").status, "findings");
    assert!(second.run.accepted && second.run.secure_change.is_empty());
    let found: Vec<(&str, Severity, Option<&str>)> = second
        .run
        .findings
        .iter()
        .map(|finding| {
            (
                finding.rule.as_str(),
                finding.severity,
                finding.at.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        found,
        [
            ("weak-hash", Severity::High, Some("src/session.rs:41")),
            ("style", Severity::Medium, None),
        ]
    );
    assert!(!second.run.ok && !second.passed);
    assert!(
        second.next[0].starts_with("repair: 1 finding at or above high is open"),
        "{:?}",
        second.next
    );
    assert_eq!(second.run.findings[0].ssdf, ["PW.7.2"]);

    // The entry is edited: neither its old form nor its new one runs until it is accepted
    // again.
    fs::remove_file(&started).expect("remove");
    project.write(
        "Velocity.toml",
        &tool("lint", "jsonl", "").replace("\"lint.sh\"]", "\"lint.sh\", \"--all\"]"),
    );
    let third = project.gate(&["lint"], NOW);
    assert!(!started.exists(), "a changed tool was started");
    assert_eq!(scanner(&third, "lint").why.as_deref(), Some("not_accepted"));
    assert_eq!(
        third.run.secure_change,
        ["changed tool lint: its command was `sh lint.sh` and is `sh lint.sh --all`"]
    );
    // A setting that is not the command counts as well.
    project.write(
        "Velocity.toml",
        &tool("lint", "jsonl", "ran_exit = [0, 1, 2]"),
    );
    let fourth = project.gate(&["lint"], NOW);
    assert!(!started.exists());
    assert_eq!(
        fourth.run.secure_change,
        ["changed tool lint: its command is the same and its other settings are not"]
    );
}

#[test]
fn a_looser_threshold_or_severity_counts_only_once_a_person_accepted_it() {
    let project = Project::new(&tool("lint", "jsonl", ""));
    project.write("lint.sh", LINES);
    project.accept();
    assert!(!project.gate(&["lint"], NOW).run.ok);

    // The file now asks for less: a higher threshold, and the rule moved down.
    let looser = format!(
        "[secure]\nfail_on = \"critical\"\n[secure.severity]\n\"lint/weak-hash\" = \"low\"\n{}",
        tool("lint", "jsonl", "")
    );
    project.write("Velocity.toml", &looser);
    let unaccepted = project.gate(&["lint"], NOW);
    assert_eq!(unaccepted.run.fail_on, Severity::High);
    assert_eq!(unaccepted.run.findings[0].severity, Severity::High);
    assert!(!unaccepted.run.ok && !unaccepted.run.accepted);
    assert_eq!(
        unaccepted.run.secure_change,
        [
            "changed fail_on: it was high and is critical",
            "added severity lint/weak-hash = low",
        ]
    );
    // Accepted, it is followed.
    project.accept();
    let accepted = project.gate(&["lint"], NOW);
    assert_eq!(accepted.run.fail_on, Severity::Critical);
    assert!(accepted.run.ok && accepted.run.accepted);
    assert!(
        accepted
            .run
            .findings
            .iter()
            .any(|f| f.rule == "weak-hash" && f.severity == Severity::Low)
    );
    // A stricter threshold in the file is followed at once: it only asks for more.
    project.write("Velocity.toml", &looser.replace("critical", "low"));
    let stricter = project.gate(&["lint"], NOW);
    assert_eq!(stricter.run.fail_on, Severity::Low);
    assert!(!stricter.run.ok);
}

#[test]
fn a_tool_that_did_not_show_anything_is_never_a_pass() {
    let entries = [
        tool("slow", "jsonl", "timeout_secs = 1"),
        tool("garbled", "jsonl", ""),
        tool("crashed", "jsonl", ""),
        tool("allowed", "jsonl", "ran_exit = [0, 3]"),
        tool("filed", "sarif", "").replace("\"filed.sh\"]", "\"filed.sh\", \"{out}\"]"),
        tool("silent", "sarif", "").replace("\"silent.sh\"]", "\"silent.sh\", \"{out}\"]"),
        tool("fixed", "jsonl", "severity = \"low\""),
        tool("ruled", "jsonl", "severity = { weak-hash = \"critical\" }"),
        "[[secure.tools]]\nid = \"absent\"\ncommand = [\"velocity-no-such-scanner\", \"--sarif\"]\nformat = \"sarif\"\n".to_owned(),
    ];
    let project = Project::new(&entries.concat());
    project.write("slow.sh", "sleep 30\n");
    project.write("garbled.sh", "echo 'not a finding'\n");
    project.write(
        "crashed.sh",
        "echo '{\"rule\":\"r\",\"message\":\"m\"}'\nexit 3\n",
    );
    project.write(
        "allowed.sh",
        "echo '{\"rule\":\"r\",\"message\":\"m\"}'\nexit 3\n",
    );
    project.write(
        "filed.sh",
        r#"printf '%s' '{"version":"2.1.0","runs":[{"tool":{"driver":{"name":"filer","version":"1.2"}},"results":[{"ruleId":"R1","level":"note","message":{"text":"noted"}}]}]}' > "$1"
"#,
    );
    project.write("silent.sh", "true\n");
    project.write("fixed.sh", LINES);
    project.write("ruled.sh", LINES);
    project.accept();
    let started = std::time::Instant::now();
    let all = [
        "slow", "garbled", "crashed", "allowed", "filed", "silent", "fixed", "ruled", "absent",
    ];
    let gate = project.gate(&all, NOW);
    assert!(
        started.elapsed() < std::time::Duration::from_secs(20),
        "the timeout did not hold"
    );
    let state = |id: &str| {
        let scanner = scanner(&gate, id);
        (scanner.status.clone(), scanner.why.clone())
    };
    assert_eq!(state("slow"), ("not_run".into(), Some("timeout".into())));
    assert_eq!(state("garbled").0, "error");
    assert_eq!(state("crashed").0, "error");
    assert!(
        scanner(&gate, "crashed")
            .note
            .as_deref()
            .unwrap()
            .contains("exited with 3")
    );
    assert_eq!(state("allowed").0, "findings");
    assert_eq!(state("filed").0, "findings");
    assert_eq!(scanner(&gate, "filed").tool.as_deref(), Some("filer 1.2"));
    assert_eq!(state("silent").0, "error");
    assert!(
        scanner(&gate, "silent")
            .note
            .as_deref()
            .unwrap()
            .contains("{out}")
    );
    assert_eq!(
        state("absent"),
        ("not_run".into(), Some("not_installed".into()))
    );
    assert!(!gate.run.complete);
    let incomplete = gate
        .next
        .iter()
        .find(|step| step.contains("incomplete"))
        .expect("said");
    for id in [
        "slow (timeout)",
        "garbled (error",
        "crashed (error",
        "silent (error",
        "absent (not installed",
    ] {
        assert!(incomplete.contains(id), "{id}: {incomplete}");
    }
    // What an entry says about severity is followed for that tool's results.
    let severities = |scanner: &str| -> Vec<Severity> {
        gate.run
            .findings
            .iter()
            .filter(|finding| finding.scanner == scanner)
            .map(|finding| finding.severity)
            .collect()
    };
    assert_eq!(severities("fixed"), [Severity::Low, Severity::Low]);
    assert_eq!(severities("ruled"), [Severity::Critical, Severity::Medium]);
    assert_eq!(severities("filed"), [Severity::Low]);
    // A practice a tool is mapped to is a gap while the tool did not run.
    assert!(scanner(&gate, "slow").ssdf.contains(&"PW.7.2".to_owned()));

    // Offline, a tool with no offline arguments does not run.
    let offline = Options {
        offline: true,
        ..project.options(&["fixed"], NOW)
    };
    let offline = super::gate(&project.config(), &project.store(), &offline).expect("gate");
    assert_eq!(scanner(&offline, "fixed").why.as_deref(), Some("offline"));
    // --only leaves the rest out, and says so.
    assert_eq!(scanner(&offline, "ruled").why.as_deref(), Some("skipped"));
    assert_eq!(
        scanner(&offline, "advisories").why.as_deref(),
        Some("skipped")
    );
}

#[test]
fn a_table_the_gate_cannot_read_stops_it() {
    let bad = [
        (
            "[secure]\nfail_on = \"info\"\n",
            "expected critical, high, medium or low",
        ),
        ("[secure]\nssdf = \"9.9\"\n", "1.1"),
        (&tool("advisories", "sarif", "")[..], "built-in scanner"),
        (&tool("a b", "sarif", "")[..], "letters, digits"),
        (&tool("x", "xml", "")[..], "expected sarif or jsonl"),
        (
            &tool("x", "sarif", "").replace("PW.7.2", "PW.3.1")[..],
            "not a task of SSDF 1.1",
        ),
        (
            &(tool("x", "sarif", "") + &tool("x", "sarif", ""))[..],
            "declared twice",
        ),
        ("[secure.severity]\nweak = \"low\"\n", "<scanner>/<rule>"),
        (
            "[[secure.tools]]\nid = \"x\"\ncommand = []\nformat = \"sarif\"\n",
            "names no program",
        ),
    ];
    for (secure, said) in bad {
        let project = Project::new(secure);
        let error = gate(
            &project.config(),
            &project.store(),
            &project.options(&[], NOW),
        )
        .err()
        .unwrap_or_else(|| panic!("{secure} was followed"));
        assert!(error.contains(said), "{secure}: {error}");
    }
    // A key the table does not have is not passed over: a mistyped `fail_on` would otherwise
    // leave the default in place without a word.
    assert!(toml::from_str::<Config>("failon = \"low\"\n").is_err());
    let project = Project::new("");
    let error = gate(
        &project.config(),
        &project.store(),
        &project.options(&["nope"], NOW),
    )
    .err()
    .expect("unknown scanner");
    assert!(error.contains("--only names nope"), "{error}");
}

#[test]
fn licences_nobody_has_decided_on_are_one_question_and_not_a_list_of_repairs() {
    let found = |scanner: &str, rule: &str| Finding {
        scanner: scanner.into(),
        rule: rule.into(),
        severity: Severity::High,
        ..Finding::default()
    };
    let findings = [
        found("supply-chain", "l:rejected"),
        found("advisories", "RUSTSEC-2099-0001"),
        found("supply-chain", "l:rejected"),
    ];
    let project = Project::new("");
    let (step, rest) = licences_undecided(findings.iter().collect(), project.path());
    let step = step.expect("said");
    assert!(step.contains("there is no deny.toml"), "{step}");
    assert!(step.contains("2 of the open findings"), "{step}");
    assert!(step.contains("a person's decision"), "{step}");
    assert_eq!(rest, [&findings[1]], "what is to repair is still named");

    // Nothing to ask where no licence was refused, or where the licences are decided on, under
    // any name cargo-deny reads, here or in the workspace above.
    let (step, rest) = licences_undecided(vec![&findings[1]], project.path());
    assert_eq!((step, rest.len()), (None, 1));
    for name in ["deny.toml", ".deny.toml", ".cargo/deny.toml"] {
        let project = Project::new("");
        project.write(name, "");
        project.write("member/Cargo.toml", "");
        let member = project.path().join("member");
        let (step, rest) = licences_undecided(findings.iter().collect(), &member);
        assert_eq!((step, rest.len()), (None, 3), "{name}");
    }
}

/// A tool that reports one advisory on a crate, as cargo-deny's SARIF does.
fn advisory(project: &Project, version: &str, level: &str) {
    project.write(
        "audit.sh",
        &format!(
            r#"echo '{{"version":"2.1.0","runs":[{{"tool":{{"driver":{{"name":"audit"}}}},"results":[{{"ruleId":"a:vulnerability","level":"{level}","message":{{"text":"RUSTSEC-2099-0001: made up"}},"partialFingerprints":{{"cargo-deny/krate":"registry+https://example.invalid/index#sample@{version}"}}}}]}}]}}'
"#
        ),
    );
}

#[test]
fn a_waiver_covers_its_finding_until_it_ends_or_the_finding_is_no_longer_the_one_waived() {
    let project = Project::new(&tool("audit", "sarif", ""));
    advisory(&project, "1.0.0", "warning");
    project.accept();
    let store = project.store();

    // Nothing to waive until a run reported it.
    let none =
        waiver::record(&store, "0000000000000000", "curtis", "fine", "30d", NOW).unwrap_err();
    assert!(none.contains("holds no gate run"), "{none}");
    let first = project.gate(&["audit"], NOW);
    let finding = first.run.findings[0].clone();
    assert_eq!(finding.rule, "RUSTSEC-2099-0001");
    assert_eq!(
        (finding.subject.kind.as_str(), finding.subject.id.as_str()),
        ("dependency", "sample@1.0.0")
    );
    assert_eq!(finding.version.as_deref(), Some("1.0.0"));
    assert_eq!(finding.severity, Severity::Medium);
    let id = finding.id.as_str();

    // What `waive` refuses, whoever runs it.
    let refused = |by: &str, reason: &str, until: &str, of: &str| {
        waiver::record(&store, of, by, reason, until, NOW).unwrap_err()
    };
    assert!(refused("auto", "fine", "30d", id).contains("waive under your own"));
    assert!(refused(" ", "fine", "30d", id).contains("--by"));
    assert!(refused("curtis", "  ", "30d", id).contains("--reason"));
    assert!(refused("curtis", "fine", "181d", id).contains("180 days"));
    assert!(refused("curtis", "fine", "soon", id).contains("expected a span"));
    assert!(refused("curtis", "fine", "30d", "ffffffffffffffff").contains("reported no finding"));
    assert!(
        store
            .read_ref(&waiver::reference(id))
            .expect("read")
            .is_none()
    );

    // Recorded: the finding is waived on the next run, and counted as that.
    let lines = waiver::record(&store, id, "curtis", "only reachable in replay", "30d", NOW)
        .expect("waive");
    assert!(
        lines[0].contains("by curtis until 2027-01-31 00:00:00Z"),
        "{lines:?}"
    );
    let waived = project.gate(&["audit"], NOW + DAY);
    assert_eq!(waived.run.findings[0].state, FindingState::Waived);
    assert!(waived.run.findings[0].waiver.is_some());
    assert_eq!(waived.run.counts["waived"], 1);
    assert_eq!(waived.run.counts["medium"], 0);
    assert_eq!(waived.run.waivers.standing, 1);
    assert!(waived.run.waivers.expiring_soon.is_empty());
    // Within a week of its end it is named, for the person to have lead time.
    let soon = project.gate(&["audit"], NOW + 25 * DAY);
    assert_eq!(soon.run.waivers.expiring_soon, [id]);
    assert!(
        soon.next
            .iter()
            .any(|step| step.contains("end within 7 days")),
        "{:?}",
        soon.next
    );

    // Past its end it stops counting, by itself.
    let expired = project.gate(&["audit"], NOW + 31 * DAY);
    assert_eq!(expired.run.findings[0].state, FindingState::WaiverExpired);
    assert_eq!(
        (expired.run.waivers.standing, expired.run.waivers.expired),
        (0, 1)
    );
    assert_eq!(expired.run.counts["medium"], 1);
    assert!(
        expired
            .next
            .iter()
            .any(|step| step.contains("no longer covers it: it ended 2027-01-31")),
        "{:?}",
        expired.next
    );

    // The dependency moves to another version the advisory still covers: the same finding,
    // and the waiver given for 1.0.0 does not cover it.
    advisory(&project, "1.0.1", "warning");
    let moved = project.gate(&["audit"], NOW + DAY);
    assert_eq!(
        moved.run.findings[0].id, id,
        "the id must not hold the version"
    );
    assert_eq!(moved.run.findings[0].state, FindingState::Open);
    assert_eq!(moved.run.waivers.void, 1);
    assert!(
        moved.next.iter().any(|step| step.contains("given for version 1.0.0 and the dependency is now at 1.0.1")),
        "{:?}",
        moved.next
    );
    // Back at the version it was given for, it covers it again.
    advisory(&project, "1.0.0", "warning");
    assert_eq!(
        project.gate(&["audit"], NOW + DAY).run.findings[0].state,
        FindingState::Waived
    );
    // The severity rises above what was waived: void, and now it fails the gate.
    advisory(&project, "1.0.0", "error");
    let risen = project.gate(&["audit"], NOW + DAY);
    assert_eq!(risen.run.findings[0].state, FindingState::Open);
    assert!(!risen.run.ok);
    assert!(
        risen
            .next
            .iter()
            .any(|step| step.contains("given at medium and the finding is now high")),
        "{:?}",
        risen.next
    );
    // `never` is not for a finding that fails the gate.
    assert!(
        waiver::record(&store, id, "curtis", "fine", "never", NOW)
            .unwrap_err()
            .contains("refused for a high")
    );

    // The finding goes away: the waiver is kept and listed as orphaned.
    project.write("audit.sh", "echo '{\"version\":\"2.1.0\",\"runs\":[{\"tool\":{\"driver\":{\"name\":\"audit\"}},\"results\":[]}]}'\n");
    let gone = project.gate(&["audit"], NOW + DAY);
    assert!(gone.run.findings.is_empty() && gone.run.ok);
    assert_eq!(gone.run.waivers.orphaned, 1);
    assert!(waiver::read(&store, id).expect("read").is_some());
}

#[test]
fn a_waiver_s_ref_keeps_every_value_it_held() {
    let project = Project::new(&tool("audit", "sarif", ""));
    advisory(&project, "1.0.0", "warning");
    project.accept();
    let store = project.store();
    let id = project.gate(&["audit"], NOW).run.findings[0].id.clone();
    waiver::record(&store, &id, "curtis", "first look", "7d", NOW).expect("waive");
    waiver::record(&store, &id, "dana", "still fine", "60d", NOW + DAY).expect("extend");
    // Revoking needs a name too, and there must be something to revoke.
    assert!(
        waiver::revoke(&store, &id, "auto", None, NOW)
            .unwrap_err()
            .contains("under your own")
    );
    assert!(
        waiver::revoke(&store, "ffffffffffffffff", "dana", None, NOW)
            .unwrap_err()
            .contains("no waiver")
    );
    waiver::revoke(&store, &id, "dana", Some("fixed upstream"), NOW + 2 * DAY).expect("revoke");
    assert!(
        waiver::revoke(&store, &id, "dana", None, NOW)
            .unwrap_err()
            .contains("already revoked")
    );

    let name = waiver::reference(&id);
    assert_eq!(name, format!("{WAIVER_REFS}{id}"));
    assert_eq!(store.history(&name).expect("history").len(), 3);
    let history = waiver::history(&store, &id).expect("history");
    let told: Vec<(&str, &str, &str, Option<u64>)> = history
        .iter()
        .map(|entry| {
            (
                entry.action,
                entry.waiver.by.as_str(),
                entry.waiver.reason.as_str(),
                entry.waiver.valid_thru,
            )
        })
        .collect();
    assert_eq!(
        told,
        [
            ("recorded", "curtis", "first look", Some(NOW + 7 * DAY)),
            ("extended", "dana", "still fine", Some(NOW + 61 * DAY)),
            ("revoked", "dana", "fixed upstream", Some(NOW + 61 * DAY)),
        ]
    );
    // Each value names the one it replaced, and `log` and `diff` read them like any ref.
    assert_eq!(
        history[1].waiver.previous.as_deref(),
        Some(history[0].object.as_str())
    );
    assert_eq!(
        crate::history::log(&store, Some(&name)).expect("log").len(),
        3
    );
    let diff = crate::history::diff(&store, &format!("{name}~1"), &name).expect("diff");
    assert!(diff.iter().any(|line| line.contains("revoked")), "{diff:?}");
    // Revoked, the finding counts again.
    let after = project.gate(&["audit"], NOW + 3 * DAY);
    assert_eq!(after.run.findings[0].state, FindingState::Open);
    assert_eq!(after.run.waivers.revoked, 1);
    // What `findings` lists is the waiver as it stands now.
    let (_, _, listed) = listing(&store, NOW + 3 * DAY)
        .expect("listing")
        .expect("run");
    assert_eq!(
        (listed[0].state, listed[0].by.as_str()),
        ("revoked", "dana")
    );
}

#[test]
fn a_run_that_found_what_the_last_one_found_is_the_same_stored_object() {
    let project = Project::new(&tool("lint", "jsonl", ""));
    project.write("lint.sh", LINES);
    project.write(
        "src/lib.rs",
        "pub fn read() -> u8 {\n    unsafe { *std::ptr::null() }\n}\n",
    );
    project.accept();
    let only = [
        "lint",
        "unsafe",
        "profile",
        "binaries",
        "posture",
        "crypto",
        "secrets-source",
        "secrets-traces",
    ];
    let first = project.gate(&only, NOW);
    assert!(first.previous.is_none());
    // Later, with nothing changed: the same object, and the ref did not move.
    let second = project.gate(&only, NOW + 5 * DAY);
    assert_eq!(first.revision, second.revision);
    assert!(second.previous.is_none());
    let store = project.store();
    assert_eq!(store.history(RUN_REF).expect("history").len(), 1);
    assert!(
        second
            .run
            .findings
            .iter()
            .all(|finding| finding.first_seen == NOW)
    );
    let stored = serde_json::to_string(&second.run).expect("json");
    assert!(
        !stored.contains("elapsed"),
        "a duration is in the stored run"
    );
    // What is printed has what belongs to the invocation, and the stored run does not.
    let printed = printed(&second, 12);
    assert_eq!(printed["elapsed_ms"], 12);
    assert_eq!(printed["revision"], second.revision.as_str());
    assert!(printed["scanners"][0]["id"].is_string());
    assert!(
        printed["scanners"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["elapsed_ms"].is_u64())
    );
    assert!(printed.get("kind").is_none());

    // Lines added above a finding do not change which finding it is. Its place is told anew.
    let unsafe_id = |gate: &Gate| {
        let finding = gate
            .run
            .findings
            .iter()
            .find(|f| f.scanner == "unsafe")
            .expect("unsafe");
        (finding.id.clone(), finding.at.clone(), finding.first_seen)
    };
    let before = unsafe_id(&second);
    assert_eq!(before.1.as_deref(), Some("src/lib.rs:2"));
    project.write(
        "src/lib.rs",
        "// a comment\n\npub fn read() -> u8 {\n    unsafe { *std::ptr::null() }\n}\n",
    );
    let third = project.gate(&only, NOW + 9 * DAY);
    let after = unsafe_id(&third);
    assert_eq!((after.0, after.2), (before.0, NOW));
    assert_eq!(after.1.as_deref(), Some("src/lib.rs:4"));
    assert_eq!(third.previous.as_deref(), Some(second.revision.as_str()));
    assert_eq!(store.history(RUN_REF).expect("history").len(), 2);

    // Two findings on one anchor are told apart in the order they come.
    project.write("lint.sh", &format!("{LINES}{LINES}"));
    let doubled = project.gate(&["lint"], NOW);
    let ids: Vec<&str> = doubled
        .run
        .findings
        .iter()
        .filter(|finding| finding.rule == "style")
        .map(|finding| finding.id.as_str())
        .collect();
    assert_eq!(ids.len(), 2);
    assert_eq!(ids[1], format!("{}-2", ids[0]));
}

#[test]
fn the_built_in_scanners_read_the_project_and_never_a_hidden_directory() {
    let token = secrets::tests::made_up("ghp_", 36);
    let project = Project::new("[[outside]]\npath = \"src/host.rs\"\nreason = \"the host\"\n");
    project.write(
        "Cargo.toml",
        "[package]\nname = \"sample\"\nversion = \"0.1.0\"\n[profile.release]\npanic = \"abort\"\n",
    );
    project.write("Cargo.lock", "version = 4\n[[package]]\nname = \"md-5\"\nversion = \"0.10.6\"\n[[package]]\nname = \"serde\"\nversion = \"1.0.0\"\n");
    project.write("src/lib.rs", "mod host;\npub fn roll() -> u8 { rand::random() }\npub fn raw() { unsafe { go() } }\n#[cfg(test)]\nmod tests { fn t() { unsafe { go() } } }\n");
    project.write("src/host.rs", "pub fn draw() { unsafe { go() } }\n");
    project.write("config/app.yaml", &format!("github: {token}\n"));
    project.write(".secret/keys.toml", &format!("token = \"{token}\"\n"));
    project.write(
        ".velocity-store/cache/x.json",
        &format!("{{\"token\":\"{token}\"}}"),
    );
    project.write(
        "target/debug/build.json",
        &format!("{{\"token\":\"{token}\"}}"),
    );
    project.write("tests/fixture.rs", "fn t() { unsafe { go() } }\n");
    let gate = project.gate(&["secrets-source", "crypto", "unsafe", "profile"], NOW);
    let found: Vec<(&str, &str, Severity, Option<&str>)> = gate
        .run
        .findings
        .iter()
        .map(|f| {
            (
                f.scanner.as_str(),
                f.rule.as_str(),
                f.severity,
                f.at.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        found,
        [
            (
                "secrets-source",
                "github-pat",
                Severity::High,
                Some("config/app.yaml:1")
            ),
            (
                "crypto",
                "randomness",
                Severity::Medium,
                Some("src/lib.rs:2")
            ),
            ("crypto", "weak-algorithm-crate", Severity::Medium, None),
            ("unsafe", "unsafe", Severity::Medium, Some("src/lib.rs:3")),
            ("profile", "overflow-checks", Severity::Low, None),
            ("profile", "panic-abort", Severity::Info, None),
            ("profile", "toolchain-file", Severity::Info, None),
        ],
        "{:#?}",
        gate.run.findings
    );
    // The inventory counts the declared place and leaves test code out; the rule leaves the
    // declared place alone.
    assert_eq!(
        gate.run.evidence.unsafe_code,
        [("src/host.rs".to_owned(), 1), ("src/lib.rs".to_owned(), 1)].into()
    );
    // A credential is never in the run: the rule, the place and a length are.
    let stored = serde_json::to_string(&gate.run).expect("json");
    assert!(
        !stored.contains(&token[4..]),
        "the value is in the stored run"
    );
    let secret = &gate.run.findings[0];
    assert_eq!(
        secret.message,
        "config/app.yaml:1: ghp_... (40 characters, not shown)"
    );
    assert!(
        !gate.run.ok,
        "a credential in the source fails the gate at its default threshold"
    );
    let weak = gate
        .run
        .findings
        .iter()
        .find(|f| f.rule == "weak-algorithm-crate")
        .unwrap();
    assert_eq!(
        (weak.subject.id.as_str(), weak.version.as_deref()),
        ("md-5@0.10.6", Some("0.10.6"))
    );

    // The practices: evidence where a scanner mapped to one ran, a gap where it was left
    // out, and the rest named as nobody's tool to show.
    let practice = |id: &str| {
        gate.run
            .practices
            .iter()
            .find(|p| p.id == id)
            .expect("practice")
    };
    assert_eq!(practice("PW.5").status, "evidence");
    assert_eq!(practice("PW.5").from, ["crypto", "unsafe"]);
    assert_eq!(practice("RV.1").status, "gap");
    assert_eq!(practice("PO.5").status, "organisational");
    assert_eq!(practice("PO.4").from, ["gate"]);
    assert_eq!(gate.run.practices.len(), 19);
    assert_eq!(gate.run.ssdf, "1.1");
}

#[test]
fn a_credential_in_a_recorded_trace_is_placed_by_transition_and_never_shown() {
    let token = secrets::tests::made_up("ghp_", 36);
    let random = secrets::tests::made_up("", 40);
    let outline = format!(
        "#1 mail.send.v1 on Mailer.mail [FakeMail Fake] capability=mail.send approval=none -> applied\n    state idle -> sent\n    in  {{\"to\":\"a@example.invalid\",\"api_token\":\"{random}\"}}\n    out \"{token}\"\n#2 mail.read.v1 on Mailer.mail [FakeMail Fake] capability=mail.read approval=none -> applied\n    in  sha256:0f0e0d\n    out sha256:a1b2c3\n"
    );
    let hits = scanners::trace_hits(&outline);
    let told: Vec<(Option<&str>, &str, &str, usize)> = hits
        .iter()
        .map(|hit| (hit.transition.as_deref(), hit.side, hit.rule, hit.line))
        .collect();
    assert_eq!(
        told,
        [
            (Some("mail.send.v1"), "in", "keyed-secret", 3),
            (Some("mail.send.v1"), "out", "github-pat", 4),
        ]
    );
    for hit in &hits {
        assert!(
            !hit.shown.contains(&token[4..]) && !hit.shown.contains(&random[..12]),
            "{}",
            hit.shown
        );
    }

    // In the gate: read from the store's traces, a finding on the transition.
    let project = Project::new("");
    let store = project.store();
    let trace = crate::put_json(
        &store,
        ObjectKind::Trace,
        &serde_json::json!({"kind": "monitor", "transitions": ["mail.send.v1"], "outline": outline}),
    );
    let result = serde_json::json!({
        "id": "mail", "transition": "mail.send.v1", "binding": "Mailer.mail", "fixture": "f",
        "fixture_kind": null, "composition": "c", "build_provenance": "b", "inputs_key": "k",
        "inputs": [], "reusable": true, "traces": {"sent": trace.as_str()}, "passed": true,
    });
    let result = crate::put_json(&store, ObjectKind::VerificationResult, &result);
    store
        .compare_and_swap_ref("verification/mail", None, &result)
        .expect("ref");
    let gate = project.gate(&["secrets-traces"], NOW);
    assert_eq!(gate.run.findings.len(), 2);
    for finding in &gate.run.findings {
        assert_eq!(finding.severity, Severity::High);
        assert_eq!(
            (finding.subject.kind.as_str(), finding.subject.id.as_str()),
            ("transition", "mail.send.v1")
        );
        assert!(
            finding.message.starts_with("trace sent of test mail, "),
            "{}",
            finding.message
        );
    }
    let stored = serde_json::to_string(&gate.run).expect("json");
    assert!(!stored.contains(&token[4..]) && !stored.contains(&random[..12]));
    assert!(!gate.run.ok);

    // What `check` says of the same thing is a review diagnostic that points at the place.
    let report = crate::Report {
        secrets_in_traces: vec![crate::TraceSecret {
            test: "mail".into(),
            trace: "sent".into(),
            transition: Some("mail.send.v1".into()),
            side: "out",
            rule: "github-pat",
            shown: hits[1].shown.clone(),
        }],
        ..Default::default()
    };
    let diagnostics = serde_json::to_value(crate::diagnostics::collect(&report)).expect("json");
    assert_eq!(diagnostics[0]["code"], "secret_in_trace");
    assert_eq!(diagnostics[0]["severity"], "review");
    assert_eq!(diagnostics[0]["subject"], "test:mail");
    assert_eq!(diagnostics[0]["evidence"], "/secrets_in_traces/0");
    assert!(
        crate::next_steps(&report, "store")
            .iter()
            .any(|step| step.contains("mail/sent (github-pat)"))
    );
}

#[test]
fn check_points_at_the_last_gate_run_and_says_when_it_is_stale() {
    let project = Project::new(&tool("lint", "jsonl", ""));
    project.write("lint.sh", LINES);
    project.write("Cargo.lock", "version = 4\n");
    let store = project.store();
    // No gate has run: there is nothing to point at.
    assert!(pointer(&project.config(), &store).is_none());
    project.accept();
    let run = project.gate(&["lint"], NOW);
    let fresh = pointer(&project.config(), &store).expect("pointer");
    assert_eq!(fresh.revision, run.revision);
    assert!(!fresh.ok && !fresh.complete && !fresh.stale);
    assert_eq!(fresh.open, 1);
    assert!(pointer_steps(&fresh, "store").is_empty());
    // The lock file, a policy or [secure] changed since.
    project.write("Cargo.lock", "version = 4\n# changed\n");
    let stale = pointer(&project.config(), &store).expect("pointer");
    assert!(stale.stale);
    assert!(pointer_steps(&stale, "store")[0].contains("cargo velocity secure --json"));
    project.write("Cargo.lock", "version = 4\n");
    assert!(!pointer(&project.config(), &store).expect("pointer").stale);
    project.write("Velocity.toml", &tool("lint", "jsonl", "timeout_secs = 5"));
    assert!(pointer(&project.config(), &store).expect("pointer").stale);
    project.write("Velocity.toml", &tool("lint", "jsonl", ""));
    project.write(
        "velocity/policies/send.yaml",
        include_str!("../../tests/fixtures/stream.yaml"),
    );
    assert!(pointer(&project.config(), &store).expect("pointer").stale);
}

#[test]
fn an_added_checks_line_is_reported_and_a_first_check_reports_none() {
    let project = Project::new("[[checks]]\nid = \"lint\"\ncommand = [\"true\"]\n");
    let store = project.path().join("store");
    fs::create_dir_all(&store).expect("store");
    let store = store.to_str().expect("path");
    assert_eq!(
        crate::rules_changed(&project.config(), store),
        (vec![], vec![])
    );
    project.write(
        "Velocity.toml",
        "[[checks]]\nid = \"lint\"\ncommand = [\"true\"]\n[[checks]]\nid = \"extra\"\ncommand = [\"sh\", \"anything.sh\"]\n",
    );
    let (gone, added) = crate::rules_changed(&project.config(), store);
    assert!(gone.is_empty());
    assert_eq!(added, ["extra: sh anything.sh"]);
    // Said once: the next check has it as it was.
    assert_eq!(
        crate::rules_changed(&project.config(), store),
        (vec![], vec![])
    );
    let report = crate::Report {
        checks_added: added,
        ..Default::default()
    };
    assert!(crate::next_steps(&report, "store").iter().any(|step| {
        step.contains("extra: sh anything.sh") && step.contains("name it to the person")
    }));
}

#[test]
fn the_findings_leave_as_a_sarif_log_the_gate_s_own_reader_takes_back() {
    let project = Project::new(&tool("lint", "jsonl", ""));
    project.write("lint.sh", LINES);
    project.accept();
    let gate = project.gate(&["lint"], NOW);
    let log = serde_json::to_vec(&sarif(&gate.run)).expect("json");
    let read = tools::sarif(&log, project.path()).expect("sarif");
    assert_eq!(
        read.tool
            .as_deref()
            .map(|tool| tool.starts_with("cargo-velocity secure")),
        Some(true)
    );
    let raw = &read.results[0];
    assert_eq!(
        (
            raw.rule.as_str(),
            raw.severity,
            raw.file.as_deref(),
            raw.line
        ),
        (
            "lint/weak-hash",
            Some(Severity::High),
            Some("src/session.rs"),
            Some(41)
        )
    );
    let raw = &read.results[1];
    assert_eq!(
        (
            raw.rule.as_str(),
            raw.severity,
            raw.file.as_deref(),
            raw.line
        ),
        ("lint/style", Some(Severity::Medium), None, None)
    );
    assert_eq!(read.results.len(), 2);
    assert_eq!(
        read.results[0].fingerprints["velocity/finding"],
        gate.run.findings[0].id
    );
}
