use super::html::esc;
use super::*;
use serde_json::json;
use velocity_store::{Object, ObjectKind};

/// A store in a temporary directory, built object by object.
struct Made {
    dir: tempfile::TempDir,
    store: Store,
}

impl Made {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("store")).unwrap();
        Self { dir, store }
    }

    fn put(&self, kind: ObjectKind, value: &Value) -> String {
        let object = Object {
            kind,
            payload: serde_json::to_vec(value).unwrap(),
        };
        self.store.put(&object).unwrap().as_str().to_owned()
    }

    fn point(&self, name: &str, id: &str) {
        let held = self.store.read_ref(name).unwrap();
        let id = ObjectId::from_hex(id).unwrap();
        self.store
            .compare_and_swap_ref(name, held.as_ref(), &id)
            .unwrap();
    }

    fn path(&self) -> String {
        self.dir.path().join("store").display().to_string()
    }

    fn report(&self, limit: usize) -> Report {
        build(&Options {
            store: self.path(),
            config: None,
            limit,
            generated: None,
        })
        .unwrap()
    }

    /// A composition with one stateful component, `Door`, and one that keeps no state.
    fn composition(&self, state: &str) -> String {
        let binding = |component: &str, port: &str| {
            json!({"component": component, "port": port, "implementation": "Real",
                "crate_name": "app", "crate_version": "1.0.0", "feature_hash": "",
                "mode": "Replay", "dispatch": "Static", "lifecycle": "Transient",
                "thread_safety": "SendSync"})
        };
        let port = |id: &str| {
            json!({"id": id, "contract": id, "dispatch": "Static", "lifecycle": "Transient",
                "thread_safety": "SendSync"})
        };
        let id = self.put(
            ObjectKind::Composition,
            &json!({
                "id": "app",
                "components": [
                    {"id": "Door", "required_ports": ["lock"],
                     "transitions": ["door.open.v1", "door.close.v1", "door.peek.v1"],
                     "reads": ["door.peek.v1"],
                     "contract": {"states": [state, "Open"], "initial": state, "terminal": [],
                        "rules": [
                            {"transition": "door.open.v1", "from": [state], "to": "Open"},
                            {"transition": "door.close.v1", "from": ["Open"], "to": state}]}},
                    {"id": "Vault", "required_ports": ["keys"], "transitions": ["vault.read.v1"]}],
                "ports": [port("lock"), port("keys")],
                "bindings": [binding("Door", "lock"), binding("Vault", "keys")],
                "policy_hash": "p",
            }),
        );
        self.point("composition/current", &id);
        id
    }

    /// One test, `door`, with one monitor trace under `name`, as a check would leave it.
    fn result(&self, name: &str, outline: &str, passed: bool) -> (String, String) {
        let trace = self.put(
            ObjectKind::Trace,
            &json!({"kind": "monitor", "transitions": ["door.open.v1"], "outline": outline}),
        );
        let result = self.put(
            ObjectKind::VerificationResult,
            &json!({"id": "door", "transition": "door.open.v1", "binding": "Door.lock",
                "fixture": "none", "fixture_kind": null, "composition": "c",
                "build_provenance": "b", "inputs_key": "k", "inputs": [], "reusable": true,
                "traces": {name: trace}, "passed": passed}),
        );
        self.point("verification/door", &result);
        (result, trace)
    }

    fn revision(&self, name: &str, result: &str, trace: &str, passed: bool) -> String {
        let parent = self
            .store
            .read_ref(crate::checkpoint::HEAD)
            .unwrap()
            .map(|id| id.as_str().to_owned());
        let id = self.put(
            ObjectKind::Checkpoint,
            &json!({"parent": parent, "passed": passed, "review": "available",
                "policies": [["door.open", "door.open.v1", "h1"]],
                "results": {"door": result}, "traces": {"door": {name: trace}},
                "evidence_gaps": {"transitions": ["door.close.v1"], "tests": []}}),
        );
        self.point(crate::checkpoint::HEAD, &id);
        id
    }
}

const OPENED: &str = "#1 door.open.v1 on Door.lock [Real Replay] capability=door.open approval=none -> applied\n    state Shut -> Open\n    in  {\"who\":\"ada\"}\n    out \"opened\"\n";

#[test]
fn an_outline_is_read_back_into_its_transitions() {
    let read = steps(&format!(
        "{OPENED}#2 door.open.v1 on Door.lock [unbound] capability=door.open approval=owner -> denied: InvalidState {{ current: \"Open\" }}\n    state Open -> Open\n    in  sha256:0123456789ab\n#3 vault.read.v1 -> rejected: no key: a -> b\nsomething else\n"
    ));
    assert_eq!(read.len(), 3);
    let first = &read[0];
    assert_eq!(
        (first.sequence, first.transition.as_str(), first.outcome),
        (Some(1), "door.open.v1", "applied")
    );
    assert_eq!(
        (first.component.as_deref(), first.port.as_deref()),
        (Some("Door"), Some("lock"))
    );
    assert_eq!(
        (first.implementation.as_deref(), first.mode.as_deref()),
        (Some("Real"), Some("Replay"))
    );
    assert_eq!(first.approval, None);
    assert_eq!(
        (first.from.as_deref(), first.to.as_deref()),
        (Some("Shut"), Some("Open"))
    );
    assert_eq!(first.input.as_ref().unwrap().text, "{\"who\":\"ada\"}");
    assert!(!first.input.as_ref().unwrap().hashed);
    assert_eq!(first.output.as_ref().unwrap().text, "\"opened\"");
    let second = &read[1];
    assert_eq!(second.outcome, "denied");
    assert_eq!(
        second.detail.as_deref(),
        Some("InvalidState { current: \"Open\" }")
    );
    assert_eq!(second.approval.as_deref(), Some("owner"));
    assert_eq!(second.implementation.as_deref(), Some("unbound"));
    assert!(second.input.as_ref().unwrap().hashed);
    assert!(second.output.is_none());
    let third = &read[2];
    assert_eq!(
        (third.outcome, third.detail.as_deref()),
        ("rejected", Some("no key: a -> b"))
    );
    assert_eq!(third.other, ["something else"]);
}

#[test]
fn a_check_store_shows_which_edges_its_traces_travelled_and_which_never() {
    let made = Made::new();
    made.composition("Shut");
    let (result, trace) = made.result("opens", OPENED, true);
    made.revision("opens", &result, &trace, true);
    let report = made.report(DEFAULT_LIMIT);
    assert_eq!(report.header.kind, "check");
    assert_eq!(report.header.application.as_deref(), Some("app"));
    let graph = &report.graphs[0];
    assert_eq!((graph.component.as_str(), &graph.current), ("Door", &None));
    let travelled: Vec<(&str, u64)> = graph
        .edges
        .iter()
        .map(|edge| (edge.transition.as_str(), edge.travelled))
        .collect();
    assert_eq!(travelled, [("door.open.v1", 1), ("door.close.v1", 0)]);
    let page = html::page(&report);
    assert!(page.contains("class=\"edge gone\""), "the travelled edge");
    assert!(
        page.contains("class=\"edge never\""),
        "the one never travelled"
    );
    assert!(page.contains("door.open.v1 \u{d7}1"));
    assert!(page.contains("door.close.v1 (never)"));
    assert!(
        !page.contains("CURRENT"),
        "a check store has no current state"
    );

    // The board: the one with a test and a policy is plain; the others stand out.
    let row = |transition: &str| {
        report
            .policies
            .iter()
            .find(|row| row.transition == transition)
            .unwrap()
    };
    let open = row("door.open.v1");
    assert_eq!(
        (open.applied, open.tests.as_slice()),
        (1, &["door".to_owned()][..])
    );
    assert_eq!(open.policy.as_deref(), Some("door.open"));
    assert_eq!(open.terms, "none", "a check store holds no policy terms");
    assert!(open.flags.is_empty());
    assert_eq!(row("door.close.v1").flags, ["no policy", "no evidence"]);
    assert!(row("door.peek.v1").read);
    // And the map counts the call on the port it went through.
    let map = report.composition.as_ref().unwrap();
    assert_eq!(map.acceptance, "not accepted");
    assert_eq!(map.components[0].ports[0].applied, 1);
    assert_eq!(map.components[1].ports[0].applied, 0);
    assert_eq!(
        map.components[0].ports[0].crate_version.as_deref(),
        Some("1.0.0")
    );
}

#[test]
fn history_shows_a_trace_that_changed_with_its_diff_and_one_that_went_missing() {
    let made = Made::new();
    made.composition("Shut");
    let (result, trace) = made.result("opens", OPENED, true);
    made.revision("opens", &result, &trace, true);
    let (result, trace) = made.result("opens", &OPENED.replace("opened", "jammed"), false);
    made.revision("opens", &result, &trace, false);
    let (result, trace) = made.result("other", OPENED, true);
    made.revision("other", &result, &trace, true);
    let report = made.report(DEFAULT_LIMIT);
    let verdicts: Vec<(usize, bool, usize)> = report
        .history
        .revisions
        .iter()
        .map(|revision| (revision.number, revision.passed, revision.changes))
        .collect();
    assert_eq!(verdicts, [(1, true, 0), (2, false, 2), (3, true, 3)]);
    let test = &report.history.tests[0];
    let what: Vec<(usize, &str, Option<&str>)> = test
        .changes
        .iter()
        .map(|change| (change.revision, change.what, change.trace.as_deref()))
        .collect();
    assert_eq!(
        what,
        [
            (1, "first recorded", None),
            (2, "changed", Some("opens")),
            (2, "failed", None),
            (3, "added", Some("other")),
            (3, "missing", Some("opens")),
            (3, "passed again", None),
        ]
    );
    assert_eq!(
        test.changes[1].diff,
        [
            "  ...",
            "      state Shut -> Open",
            "      in  {\"who\":\"ada\"}",
            "-     out \"opened\"",
            "+     out \"jammed\"",
        ][1..]
    );
    assert_eq!(report.header.latest.as_ref().unwrap().number, 3);
    assert_eq!(report.header.approval.mode.as_deref(), Some("manual"));
    let page = html::page(&report);
    assert!(page.contains("+     out &quot;jammed&quot;"));

    // With room for one revision, the older two are left out, and the page says so.
    let report = made.report(1);
    assert_eq!(report.history.revisions.len(), 1);
    assert_eq!(report.history.revisions[0].number, 3);
    assert!(
        report.cuts.iter().any(|cut| cut.contains("oldest 2 of 3")),
        "{:?}",
        report.cuts
    );
    assert!(html::page(&report).contains("oldest 2 of 3"));
}

#[test]
fn what_components_need_is_shown_and_a_gained_port_stands_above_everything_that_changed() {
    let made = Made::new();
    let accepted = made.composition("Shut");
    made.point(crate::ACCEPTED_REF, &accepted);
    // The store keeps the accepted one selected while a check runs with what the code says.
    let held = made.store.get(&ObjectId::from_hex(&accepted).unwrap());
    let mut ahead: Value = serde_json::from_slice(&held.unwrap().payload).unwrap();
    ahead["components"][1]["required_ports"] = json!(["keys", "files<in>"]);
    let ahead = made.put(ObjectKind::Composition, &ahead);
    let (result, trace) = made.result("opens", OPENED, true);
    for composition in [&accepted, &ahead] {
        let id = made.revision("opens", &result, &trace, true);
        let held = made.store.get(&ObjectId::from_hex(&id).unwrap());
        let mut revision: Value = serde_json::from_slice(&held.unwrap().payload).unwrap();
        revision["composition"] = json!(composition);
        let id = made.put(ObjectKind::Checkpoint, &revision);
        made.point(crate::checkpoint::HEAD, &id);
    }
    let report = made.report(DEFAULT_LIMIT);
    let gained = ["Vault now needs files<in>"];
    let map = report.composition.as_ref().unwrap();
    assert_eq!(map.needs, ["Door needs lock", "Vault needs keys"]);
    assert_eq!(map.needs_change, gained);
    let revisions = &report.history.revisions;
    assert!(revisions[0].needs_change.is_empty());
    assert_eq!(revisions.last().unwrap().needs_change, gained);

    let page = html::page(&report);
    let said = "Vault now needs files&lt;in&gt;";
    let at = |text: &str| page.find(text).unwrap_or_else(|| panic!("no {text}"));
    assert!(at(said) < at("Policy board</h2>"), "it is in the summary");
    assert_eq!(page.matches(said).count(), 3);
    assert!(at("<h3>Changes to what components need</h3>") < at("<h3>Check revisions</h3>"));
    assert!(page.contains("<li>Vault needs keys</li>"));

    // With nothing changed nothing is said.
    made.point(crate::ACCEPTED_REF, &ahead);
    let map = made.report(DEFAULT_LIMIT).composition.unwrap();
    assert!(map.needs_change.is_empty());
}

#[test]
fn an_approval_shows_with_who_gave_it_and_whether_the_latest_trace_still_matches() {
    let made = Made::new();
    made.composition("Shut");
    made.result("opens", OPENED, true);
    crate::approve(&made.store, "door", "ada", &[]).unwrap();
    let report = made.report(DEFAULT_LIMIT);
    let baseline = &report.history.tests[0].baselines[0];
    assert_eq!(
        (baseline.trace.as_str(), baseline.state),
        ("opens", "matches")
    );
    assert_eq!(baseline.log.len(), 1);
    assert_eq!(baseline.log[0].approver.as_deref(), Some("ada"));
    assert!(!baseline.log[0].automatic && !baseline.log[0].rollback);
    assert_eq!(
        report.tests[0].traces[0].baseline,
        "matches the baseline set by ada"
    );
    assert_eq!(report.header.counts.baselines, 1);

    // The behavior moves on, and a check sets a baseline itself; then the ref goes back.
    let name = crate::approval_ref("door", "opens");
    let first = made.store.read_ref(&name).unwrap().unwrap();
    let (_, trace) = made.result("opens", &OPENED.replace("opened", "jammed"), true);
    assert_eq!(
        made.report(DEFAULT_LIMIT).history.tests[0].baselines[0].state,
        "differs"
    );
    let automatic = made.put(
        ObjectKind::TraceApproval,
        &json!({"test": "door", "name": "opens", "trace": trace, "approver": "auto",
            "previous": first.as_str(), "automatic": true, "check": "c1"}),
    );
    made.point(&name, &automatic);
    made.point(&name, first.as_str());
    let report = made.report(DEFAULT_LIMIT);
    let log: Vec<(bool, bool)> = report.history.tests[0].baselines[0]
        .log
        .iter()
        .map(|entry| (entry.automatic, entry.rollback))
        .collect();
    assert_eq!(log, [(false, false), (true, false), (false, true)]);
    let page = html::page(&report);
    assert!(page.contains("approved by ada"));
    assert!(page.contains("set automatically by a passing check (auto)"));
    assert!(page.contains("rolled back to this"));
    assert!(page.contains("DIFFERS"));
}

#[test]
fn text_from_the_store_is_escaped_wherever_it_lands() {
    let hostile = "<script>alert(\"x\")</script> & 'q' <img src=x onerror=y>";
    let made = Made::new();
    // In a state's name, which is drawn; in a trace's values, its name and the test's.
    made.composition(hostile);
    let outline = format!(
        "#1 door.open.v1 on Door.lock [Real Replay] capability={hostile} approval={hostile} -> rejected: {hostile}\n    in  {hostile}\n{hostile}\n"
    );
    let trace = made.put(
        ObjectKind::Trace,
        &json!({"kind": "monitor", "transitions": [hostile], "outline": outline}),
    );
    let other = made.put(
        ObjectKind::Trace,
        &json!({"kind": hostile, "steps": hostile}),
    );
    let result = made.put(
        ObjectKind::VerificationResult,
        &json!({"id": hostile, "transition": hostile, "binding": hostile, "passed": true,
            "traces": {hostile: trace, "other": other, "broken": hostile}}),
    );
    made.point("verification/door", &result);
    let revision = made.put(
        ObjectKind::Checkpoint,
        &json!({"parent": null, "passed": true, "review": hostile, "reason": hostile,
            "policies": [[hostile, hostile, hostile]], "results": {hostile: result},
            "traces": {hostile: {hostile: trace}},
            "evidence_gaps": {"transitions": [hostile], "tests": []}}),
    );
    made.point(crate::checkpoint::HEAD, &revision);
    // In everything the security gate stored: a finding, a scanner, a practice, a tool a
    // person accepted, and a waiver's name and reason.
    let finding = hostile_finding(hostile);
    gate_run(&made, vec![finding.clone()], hostile);
    crate::secure::waiver::record(&made.store, &finding.id, hostile, hostile, "30d", 1_000)
        .unwrap();
    let before_gate = {
        let bare = Made::new();
        bare.composition(hostile);
        html::page(&bare.report(DEFAULT_LIMIT))
            .matches("&lt;script&gt;")
            .count()
    };
    let page = html::page(&made.report(DEFAULT_LIMIT));
    let escaped = "&lt;script&gt;alert(&quot;x&quot;)&lt;/script&gt; &amp; &#39;q&#39; &lt;img src=x onerror=y&gt;";
    assert!(
        page.matches(escaped).count() >= 8,
        "{}",
        page.matches(escaped).count()
    );
    assert!(!page.contains("<script>alert"));
    assert!(!page.contains("<img"));
    assert!(!page.contains("'q'"));
    // The page's own script is the only one, and no tag is opened by anything stored.
    assert_eq!(page.matches("<script").count(), 1);
    assert_eq!(esc("a\u{1b}[31m\u{0}b\tc\n"), "a\u{fffd}[31m\u{fffd}b\tc\n"); // The gate's section alone lands the text in at least fifteen places, each escaped.
    let section = &page[page.find("<section id=\"security\">").unwrap()..];
    let section = &section[..section.find("</section>").unwrap()];
    assert!(
        section.matches(escaped).count() >= 15,
        "{}",
        section.matches(escaped).count()
    );
    assert!(page.matches("&lt;script&gt;").count() > before_gate);
    assert!(!section.contains("<script") && !section.contains("<img"));
}

fn hostile_finding(text: &str) -> velocity_core::security::Finding {
    velocity_core::security::Finding {
        id: "00000000000000aa".into(),
        scanner: text.into(),
        rule: text.into(),
        severity: velocity_core::security::Severity::High,
        title: text.into(),
        message: text.into(),
        subject: velocity_core::security::Subject {
            kind: "dependency".into(),
            id: text.into(),
        },
        at: Some(text.into()),
        version: Some(text.into()),
        ssdf: vec![text.into()],
        first_seen: 900,
        repair: text.into(),
        ..Default::default()
    }
}

/// A gate run as `cargo velocity secure` stores one, with these findings, and a `[secure]`
/// table a person accepted. `text` is put wherever a tool or a file could put text.
fn gate_run(made: &Made, findings: Vec<velocity_core::security::Finding>, text: &str) -> String {
    use velocity_core::security::{
        ACCEPTED_KIND, ACCEPTED_REF, Binary, Evidence, Practice, RUN_KIND, RUN_REF, Run, Scanner,
    };
    let mut practices = crate::secure::ssdf::table("1.1").unwrap().practices(&[
        (
            "advisories".into(),
            vec!["RV.1.1".into(), "PW.4.4".into()],
            true,
        ),
        ("binaries".into(), vec!["PS.2.1".into()], false),
    ]);
    practices.push(Practice {
        id: text.into(),
        title: text.into(),
        tasks: vec![text.into()],
        not_covered: vec![text.into()],
        status: text.into(),
        from: vec![text.into()],
    });
    let run = Run {
        kind: RUN_KIND.into(),
        ok: !findings.iter().any(|finding| {
            finding.severity >= velocity_core::security::Severity::High
                && finding.state != velocity_core::security::FindingState::Waived
        }),
        complete: false,
        ssdf: "1.1".into(),
        fail_on: velocity_core::security::Severity::High,
        accepted: false,
        secure_change: vec![format!("added tool {text}")],
        scanners: vec![
            Scanner {
                id: "advisories".into(),
                kind: "builtin".into(),
                status: "findings".into(),
                tool: Some(text.into()),
                ssdf: vec!["RV.1.1".into()],
                note: Some(text.into()),
                ..Default::default()
            },
            Scanner {
                id: text.into(),
                kind: text.into(),
                status: text.into(),
                why: Some(text.into()),
                ..Default::default()
            },
            Scanner {
                id: "vet".into(),
                kind: "builtin".into(),
                status: "not_run".into(),
                why: Some("not_installed".into()),
                ..Default::default()
            },
        ],
        findings,
        tool_suppressed: vec![text.into()],
        evidence: Evidence {
            binaries: vec![Binary {
                path: text.into(),
                sha256: None,
                auditable: false,
            }],
            unsafe_code: [(text.to_owned(), 2)].into(),
            crypto: vec![text.into()],
            ..Default::default()
        },
        practices,
        ..Default::default()
    };
    let id = made.put(ObjectKind::Manifest, &serde_json::to_value(&run).unwrap());
    made.point(RUN_REF, &id);
    let accepted = made.put(
        ObjectKind::Manifest,
        &json!({"kind": ACCEPTED_KIND, "fail_on": "high", "severity": {},
            "tools": [{"id": "lint", "command": [text, text], "format": "sarif"}]}),
    );
    made.point(ACCEPTED_REF, &accepted);
    id
}

#[test]
fn the_gate_s_findings_and_waivers_are_shown_beside_what_they_concern() {
    use velocity_core::security::{Finding, FindingState, Severity, Subject};
    let made = Made::new();
    made.composition("Shut");
    let (result, trace) = made.result("opens", OPENED, true);
    made.revision("opens", &result, &trace, true);
    // No gate has run: the report is what it was, with no section and no field.
    let before = made.report(DEFAULT_LIMIT);
    assert!(before.security.is_none());
    assert_eq!(before.model, 1);
    let json = serde_json::to_value(&before).unwrap();
    assert!(json.get("security").is_none());
    assert!(json["policies"][0].get("findings").is_none());
    let page = html::page(&before);
    assert!(!page.contains("SSDF") && !page.contains("id=\"security\""));

    let on = |id: &str, kind: &str, subject: &str, severity, version: Option<&str>| Finding {
        id: id.into(),
        scanner: "posture".into(),
        rule: "open-write".into(),
        severity,
        title: "A write that nothing limits".into(),
        message: "said".into(),
        subject: Subject {
            kind: kind.into(),
            id: subject.into(),
        },
        version: version.map(str::to_owned),
        first_seen: 500,
        repair: "fix".into(),
        ..Default::default()
    };
    let run = gate_run(
        &made,
        vec![
            on(
                "00000000000000a1",
                "transition",
                "door.open.v1",
                Severity::High,
                None,
            ),
            on(
                "00000000000000a2",
                "transition",
                "door.open.v1",
                Severity::Medium,
                None,
            ),
            on(
                "00000000000000a3",
                "dependency",
                "sample@1.0.0",
                Severity::Medium,
                Some("1.0.0"),
            ),
            on(
                "00000000000000a4",
                "binding",
                "Door.lock",
                Severity::Low,
                None,
            ),
            on(
                "00000000000000a5",
                "component",
                "Vault",
                Severity::Info,
                None,
            ),
        ],
        "plain",
    );
    // A person waives two of them, extends one and revokes it.
    use crate::secure::waiver;
    // The store stamps each move of a ref with the clock, so the waivers are given from now.
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    waiver::record(
        &made.store,
        "00000000000000a2",
        "curtis",
        "meant to be open",
        "30d",
        now,
    )
    .unwrap();
    waiver::record(
        &made.store,
        "00000000000000a3",
        "curtis",
        "replay only",
        "7d",
        now,
    )
    .unwrap();
    waiver::record(
        &made.store,
        "00000000000000a3",
        "dana",
        "still replay only",
        "60d",
        now + 1,
    )
    .unwrap();
    waiver::revoke(
        &made.store,
        "00000000000000a3",
        "dana",
        Some("fixed upstream"),
        now + 2,
    )
    .unwrap();

    let report = made.report(DEFAULT_LIMIT);
    assert_eq!(
        report.model, 1,
        "a field that is only added leaves the model number"
    );
    let security = report.security.as_ref().expect("section");
    assert_eq!(security.run.revision, run);
    assert!(!security.run.ok && !security.run.complete && !security.run.accepted);
    assert_eq!(security.run.stale, None);
    assert_eq!(
        security.accepted_tools,
        Some(vec!["lint: plain plain".to_owned()])
    );
    // Each finding hangs on the row it is about.
    let row = report
        .policies
        .iter()
        .find(|row| row.transition == "door.open.v1")
        .unwrap();
    assert_eq!(row.findings, ["00000000000000a1", "00000000000000a2"]);
    let other = report
        .policies
        .iter()
        .find(|row| row.transition == "door.close.v1")
        .unwrap();
    assert!(other.findings.is_empty());
    let map = report.composition.as_ref().unwrap();
    assert_eq!(map.components[0].ports[0].findings, ["00000000000000a4"]);
    assert_eq!(map.components[1].findings, ["00000000000000a5"]);
    assert_eq!(security.dependencies.len(), 1);
    assert_eq!(
        (
            security.dependencies[0].name.as_str(),
            security.dependencies[0].version.as_deref()
        ),
        ("sample", Some("1.0.0"))
    );
    // States are those the waivers give, and each waiver has every value it held.
    let state = |id: &str| security.findings.iter().find(|f| f.id == id).unwrap().state;
    assert_eq!(state("00000000000000a1"), FindingState::Open);
    assert_eq!(state("00000000000000a2"), FindingState::Waived);
    assert_eq!(state("00000000000000a3"), FindingState::Open);
    let waivers: Vec<(&str, &str, usize)> = security
        .waivers
        .iter()
        .map(|waiver| (waiver.finding.as_str(), waiver.state, waiver.history.len()))
        .collect();
    assert_eq!(
        waivers,
        [
            ("00000000000000a2", "standing", 1),
            ("00000000000000a3", "revoked", 3)
        ]
    );
    let told: Vec<(&str, &str)> = security.waivers[1]
        .history
        .iter()
        .map(|event| (event.action, event.by.as_str()))
        .collect();
    assert_eq!(
        told,
        [
            ("recorded", "curtis"),
            ("extended", "dana"),
            ("revoked", "dana")
        ]
    );
    assert_eq!(security.runs.len(), 1);
    assert_eq!((security.runs[0].open, security.runs_total), (1, 1));

    let page = html::page(&report);
    assert!(page.contains("<li><a href=\"#security\">SSDF evidence</a></li>"));
    assert!(page.contains("<section id=\"security\"><h2>SSDF evidence</h2>"));
    // The rows say it in words, and link to the section.
    assert!(page.contains("<a class=\"tag\" href=\"#security\">1 finding open</a> <a class=\"tag\" href=\"#security\">1 finding waived</a>"));
    let section = &page[page.find("<section id=\"security\">").unwrap()..];
    let section = &section[..section.find("</section>").unwrap()];
    for said in [
        "It is not a statement that anything meets the framework.",
        "organisational: not covered",
        "<span class=\"tag\">gap</span> a mapped scanner did not run",
        "evidence for some tasks",
        "<span class=\"tag\">DID NOT RUN</span> (not installed)",
        "<span class=\"bad\">DOES NOT STAND</span>",
        "meant to be open",
        "<span class=\"tag\">REVOKED</span>",
        "<td>extended</td><td>dana</td><td>still replay only</td>",
        "Of the 20 practices",
    ] {
        assert!(section.contains(said), "{said}");
    }
    // What the section must never say, whatever a run holds.
    let lower = section.to_lowercase();
    for never in ["compliant", "score", "certif", "%"] {
        assert!(!lower.contains(never), "the section says {never}");
    }
    // NIST's own titles of three practices have the word "Compliance" in them. Nothing else
    // in the section does.
    let titled = security
        .practices
        .iter()
        .filter(|practice| practice.title.contains("Compliance"))
        .count();
    assert_eq!((titled, lower.matches("complian").count()), (3, 3));
    // The same store gives the same bytes, with the gate's part in it.
    assert_eq!(page, html::page(&made.report(DEFAULT_LIMIT)));
    assert_eq!(
        serde_json::to_string(&report).unwrap(),
        serde_json::to_string(&made.report(DEFAULT_LIMIT)).unwrap()
    );
    // It fetches nothing and every heading cell says what it heads.
    for fetched in ["http", "src=", "url(", "<link", "<img"] {
        assert!(!section.contains(fetched), "{fetched}");
    }
    assert!(!section.contains("<th>"));
}

/// A ledger of `count` records: the door opens, then is asked to open again and is denied,
/// and the vault is read, in turn.
fn ledger(made: &Made, count: u64) {
    made.composition("Shut");
    let policies = json!({
        "door.open.v1": {"id": "door.open", "transition": "door.open.v1",
            "capability": "door.open", "required_approval": "owner", "request_limit": 9},
        "vault.read.v1": {"id": "vault.read", "transition": "vault.read.v1",
            "capability": "vault.read", "required_approval": null, "request_limit": null,
            "hashes_only": true},
    });
    let policy = made.put(ObjectKind::Policy, &policies);
    made.point("active-policy", &policy);
    let mut parent: Option<String> = None;
    let mut used = BTreeMap::new();
    for sequence in 1..=count {
        let (transition, component, port, outcome) = match sequence % 3 {
            1 => (
                "door.open.v1",
                "Door",
                "lock",
                json!({"Applied": {"output": "\"opened\""}}),
            ),
            2 => (
                "door.open.v1",
                "Door",
                "lock",
                json!({"Denied": {"reason": {"InvalidState": {"current": "Open"}}}}),
            ),
            _ => (
                "vault.read.v1",
                "Vault",
                "keys",
                json!({"Applied": {"output": "\"the secret word\""}}),
            ),
        };
        *used.entry(transition).or_insert(0u64) += 1;
        let state = made.put(
            ObjectKind::State,
            &json!({"states": {"Door": "Open"}, "used": used, "state_version": sequence}),
        );
        let request = made.put(
            ObjectKind::Request,
            &json!({"transition": transition, "component": component, "port": port,
                "capability": transition, "input_hash": "aa11", "approval": "owner",
                "request_id": format!("r{sequence}")}),
        );
        let outcome = made.put(ObjectKind::Outcome, &outcome);
        let receipt = made.put(
            ObjectKind::Receipt,
            &json!({"sequence": sequence, "event_hash": "e", "chain_head": "e",
                "state_version": sequence}),
        );
        let commit = made.put(
            ObjectKind::TransitionCommit,
            &json!({"parent": parent, "policy": policy, "state": state, "request": request,
                "outcome": outcome, "receipt": receipt, "pipeline_version": 4}),
        );
        made.point("monitor-head", &commit);
        made.point("state-head", &state);
        parent = Some(commit);
    }
}

#[test]
fn an_error_is_shown_as_its_hash_where_the_policy_keeps_values_out() {
    for (key, hides) in [
        ("Rejected", true),
        ("Unknown", true),
        ("Denied", false),
        ("Interrupted", false),
    ] {
        let outcome = json!({key: {"reason": "no such key: the secret"}});
        let (_, detail, _) = settled(&outcome, true);
        let detail = detail.unwrap();
        assert_eq!(detail.starts_with("sha256:"), hides, "{key}: {detail}");
        assert_eq!(detail.contains("the secret"), !hides, "{key}: {detail}");
        let (_, detail, _) = settled(&outcome, false);
        assert_eq!(detail.as_deref(), Some("no such key: the secret"), "{key}");
    }
}

#[test]
fn a_ledger_shows_its_records_its_budgets_and_where_each_component_stands() {
    let made = Made::new();
    ledger(&made, 6);
    let report = made.report(DEFAULT_LIMIT);
    assert_eq!(report.header.kind, "ledger");
    assert_eq!(report.header.counts.records, 6);
    assert_eq!(report.header.ledger.as_ref().unwrap().sequence, Some(6));
    assert!(report.tests.is_empty() && report.history.revisions.is_empty());
    let shown = &report.ledger.as_ref().unwrap().shown;
    let order: Vec<(u64, &str, &str)> = shown
        .iter()
        .map(|step| {
            (
                step.sequence.unwrap(),
                step.transition.as_str(),
                step.outcome,
            )
        })
        .collect();
    assert_eq!(order[0], (1, "door.open.v1", "applied"));
    assert_eq!(order[1], (2, "door.open.v1", "denied"));
    assert_eq!(order[5], (6, "vault.read.v1", "applied"));
    // The first record leaves the contract's first state; later ones leave where it stood.
    assert_eq!(
        (shown[0].from.as_deref(), shown[0].to.as_deref()),
        (Some("Shut"), Some("Open"))
    );
    assert_eq!(shown[3].from.as_deref(), Some("Open"));
    assert_eq!(
        shown[1].detail.as_deref(),
        Some("{\"InvalidState\":{\"current\":\"Open\"}}")
    );
    assert!(
        shown[0].input.as_ref().unwrap().hashed,
        "a ledger keeps input hashes"
    );
    assert_eq!(shown[0].implementation.as_deref(), Some("Real"));

    let row = |transition: &str| {
        report
            .policies
            .iter()
            .find(|row| row.transition == transition)
            .unwrap()
    };
    let open = row("door.open.v1");
    assert_eq!(
        (open.terms, open.limit, open.used),
        ("ledger", Some(9), Some(4))
    );
    assert_eq!((open.applied, open.denied), (2, 2));
    assert_eq!(open.required_approval.as_deref(), Some("owner"));
    assert_eq!(row("vault.read.v1").trace, Some("hashes"));
    assert_eq!(row("door.close.v1").flags, ["no policy"]);

    let graph = &report.graphs[0];
    assert_eq!(graph.current.as_deref(), Some("Open"));
    // Shut to Open once; the second applied open started from Open, which no rule allows,
    // so it is counted on no edge.
    assert_eq!(graph.edges[0].travelled, 1);
    assert_eq!(graph.edges[1].travelled, 0);
    let page = html::page(&report);
    assert!(page.contains("CURRENT"));
    assert!(page.contains("DENIED"));
}

#[test]
fn an_interrupted_call_is_named_and_counts_as_one_whose_effect_is_not_known() {
    let traced = steps(
        "#1 door.open.v1 on Door.lock [Real Production] capability=door.open approval=none \
         -> interrupted: the call panicked\n",
    );
    assert_eq!(traced[0].outcome, "interrupted");
    assert_eq!(traced[0].detail.as_deref(), Some("the call panicked"));
    let reason = "the program ended before the call did";
    let (word, detail, output) = settled(&json!({"Interrupted": {"reason": reason}}), false);
    assert_eq!((word, detail.as_deref()), ("interrupted", Some(reason)));
    assert!(output.is_none());
    let mut tally = Tally::default();
    tally.add(word);
    assert_eq!((tally.unknown, tally.rejected), (1, 0));
}

#[test]
fn a_value_the_policy_keeps_out_of_traces_is_shown_as_its_hash_and_never_as_itself() {
    let made = Made::new();
    ledger(&made, 3);
    let report = made.report(DEFAULT_LIMIT);
    let read = &report.ledger.as_ref().unwrap().shown[2];
    let output = read.output.as_ref().unwrap();
    assert!(output.hashed);
    assert!(output.text.starts_with("sha256:"), "{}", output.text);
    let whole = format!(
        "{}{}",
        serde_json::to_string(&report).unwrap(),
        html::page(&report)
    );
    assert!(!whole.contains("the secret word"));
    assert!(
        whole.contains("opened"),
        "a value the policy does not hide is shown"
    );
    assert!(html::page(&report).contains("hash only"));
}

#[test]
fn a_long_ledger_lists_its_newest_records_counts_them_all_and_says_what_it_left_out() {
    let made = Made::new();
    ledger(&made, 30);
    let report = made.report(4);
    let ledger = report.ledger.as_ref().unwrap();
    assert_eq!(
        (ledger.records, ledger.cut, ledger.shown.len()),
        (30, 26, 4)
    );
    assert_eq!(ledger.shown[0].sequence, Some(27));
    assert_eq!(ledger.shown[3].sequence, Some(30));
    let open = report
        .policies
        .iter()
        .find(|row| row.transition == "door.open.v1")
        .unwrap();
    assert_eq!(
        (open.applied, open.denied),
        (10, 10),
        "the counts cover every record"
    );
    assert!(
        report
            .cuts
            .iter()
            .any(|cut| cut.contains("oldest 26 of 30"))
    );
    assert!(html::page(&report).contains("Cut: the oldest 26 records"));

    // A value longer than the page allows is cut, and marked where it is.
    let long = "x".repeat(VALUE_CHARS + 50);
    let made = Made::new();
    made.composition("Shut");
    made.result(
        "opens",
        &format!("#1 door.open.v1 -> applied\n    out {long}\n"),
        true,
    );
    let report = made.report(DEFAULT_LIMIT);
    let output = report.tests[0].traces[0].steps[0].output.as_ref().unwrap();
    assert_eq!((output.text.len(), output.cut), (VALUE_CHARS, 50));
    assert!(html::page(&report).contains("cut: 50 more characters"));
}

#[test]
fn the_page_fetches_nothing_and_has_one_outline() {
    let made = Made::new();
    ledger(&made, 3);
    let (result, trace) = made.result("opens", OPENED, true);
    made.revision("opens", &result, &trace, true);
    let report = made.report(DEFAULT_LIMIT);
    assert_eq!(report.header.kind, "check and ledger");
    let page = html::page(&report);
    assert!(page.starts_with(&format!("<!DOCTYPE html> {MARK}\n")));
    for fetched in [
        "http", "src=", "url(", "@import", "<link", "<img", "<iframe",
    ] {
        assert!(!page.contains(fetched), "{fetched}");
    }
    // Every link stays on the page.
    assert_eq!(
        page.matches("href=\"").count(),
        page.matches("href=\"#").count()
    );
    assert_eq!(page.matches("<h1").count(), 1);
    for section in [
        "summary",
        "policies",
        "history",
        "graphs",
        "composition",
        "traces",
        "limits",
    ] {
        assert!(
            page.contains(&format!("<section id=\"{section}\"><h2>")),
            "{section}"
        );
    }
    assert!(page.contains("prefers-color-scheme: dark"));
    assert!(page.contains("@media print"));
    assert!(
        !page.contains("<th>"),
        "every heading cell says what it heads"
    );
}

#[test]
fn the_same_store_gives_the_same_bytes() {
    let made = Made::new();
    ledger(&made, 5);
    let (result, trace) = made.result("opens", OPENED, true);
    made.revision("opens", &result, &trace, true);
    let once = html::page(&made.report(DEFAULT_LIMIT));
    assert_eq!(once, html::page(&made.report(DEFAULT_LIMIT)));
    assert_eq!(
        serde_json::to_string(&made.report(3)).unwrap(),
        serde_json::to_string(&made.report(3)).unwrap()
    );
}

#[test]
fn an_empty_store_and_a_broken_object_are_reported_and_stop_nothing() {
    let made = Made::new();
    let report = made.report(DEFAULT_LIMIT);
    assert_eq!(report.header.kind, "neither");
    assert!(report.composition.is_none() && report.graphs.is_empty());
    assert!(
        report
            .missing
            .iter()
            .any(|line| line.contains("no composition/current"))
    );
    assert!(html::page(&report).contains("The store has no composition."));

    // A result that names a trace the store does not hold.
    let gone = "0".repeat(64);
    let result = made.put(
        ObjectKind::VerificationResult,
        &json!({"id": "door", "passed": true, "traces": {"opens": gone}}),
    );
    made.point("verification/door", &result);
    let report = made.report(DEFAULT_LIMIT);
    assert!(
        report
            .missing
            .iter()
            .any(|line| line.contains("000000000000 could not be read")),
        "{:?}",
        report.missing
    );
    assert_eq!(report.tests[0].traces[0].kind, "other");
}

#[test]
fn a_report_is_written_beside_a_store_and_over_nothing_but_an_earlier_report() {
    let made = Made::new();
    let store = made.path();
    let beside = |name: &str| made.dir.path().join(name).display().to_string();
    assert!(destination(&store, Some(&beside("new.html"))).is_ok());
    let inside = format!("{store}/objects/report.html");
    let refused = destination(&store, Some(&inside)).unwrap_err();
    assert!(refused.contains("inside the store"), "{refused}");
    fs::write(beside("notes.html"), "<!DOCTYPE html>\nmine\n").unwrap();
    let refused = destination(&store, Some(&beside("notes.html"))).unwrap_err();
    assert!(
        refused.contains("not a report this command wrote"),
        "{refused}"
    );
    fs::write(beside("old.html"), html::page(&made.report(DEFAULT_LIMIT))).unwrap();
    assert!(destination(&store, Some(&beside("old.html"))).is_ok());
    let refused = destination(&store, Some(&beside("nowhere/r.html"))).unwrap_err();
    assert!(
        refused.contains("its directory cannot be read"),
        "{refused}"
    );
}
