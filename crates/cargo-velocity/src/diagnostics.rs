//! Repair guidance links back to evidence in the same JSON report.
//! The verdict and the existing recovery diagnosis remain authoritative.
// file-kw: error hints fix suggestions next steps repair
use super::{CheckReport, Report};
use serde::Serialize;

#[derive(Serialize)]
pub(super) struct Diagnostic {
    code: &'static str,
    severity: &'static str,
    subject: String,
    evidence: String,
    repair: &'static str,
}

fn finding(
    code: &'static str,
    subject: String,
    evidence: String,
    repair: &'static str,
) -> Diagnostic {
    Diagnostic {
        code,
        severity: "error",
        subject,
        evidence,
        repair,
    }
}

impl Diagnostic {
    fn review(mut self) -> Self {
        self.severity = "review";
        self
    }
}

pub(super) fn checks(checks: &[CheckReport]) -> Vec<Diagnostic> {
    checks
        .iter()
        .enumerate()
        .filter(|(_, c)| !c.ok)
        .map(|(i, c)| {
            finding(
                "failed_check",
                format!("check:{}", c.id),
                format!("/checks/{i}"),
                "Inspect the command output and fix the reported issue.",
            )
        })
        .collect()
}

pub(super) fn collect(r: &Report) -> Vec<Diagnostic> {
    let mut out = checks(&r.checks);
    for (i, rule) in r.rules_loosened.iter().enumerate() {
        out.push(
            finding(
                "rules_loosened",
                rule.clone(),
                format!("/rules_loosened/{i}"),
                "Put the rule back, or remove what switches it off. If it was asked for, name it to the person, who accepts it at a terminal with bootstrap.",
            )
            .review(),
        );
    }
    for (i, secret) in r.secrets_in_traces.iter().enumerate() {
        out.push(
            finding(
                "secret_in_trace",
                format!("test:{}", secret.test),
                format!("/secrets_in_traces/{i}"),
                "Use a fixed, plainly fake value in the test, or tell the person the transition needs `trace: hashes` in its policy.",
            )
            .review(),
        );
    }
    for (i, t) in r.tests.iter().enumerate() {
        if !t.ok {
            out.push(finding("failed_test", format!("test:{}",t.id), format!("/tests/{i}"),
                "Inspect changed inputs, command output and traces. Reproduce the failed expectation."));
        }
        for (j, trace) in t.traces.iter().enumerate() {
            if matches!(trace.verdict, "changed" | "missing") {
                out.push(
                    finding(
                        "trace_drift",
                        format!("test:{}", t.id),
                        format!("/tests/{i}/traces/{j}"),
                        "Compare the trace with the intended outcome before changing code.",
                    )
                    .review(),
                );
            }
        }
    }
    for (i, id) in r.transitions_without_policy.iter().enumerate() {
        out.push(finding(
            "missing_policy",
            format!("transition:{id}"),
            format!("/transitions_without_policy/{i}"),
            "Check the transition ID and declare its intended policy.",
        ));
    }
    for (ids, kind, code, field) in [
        (
            &r.transitions_without_evidence,
            "transition",
            "uncovered_transition",
            "transitions_without_evidence",
        ),
        (
            &r.tests_without_evidence,
            "test",
            "silent_test",
            "tests_without_evidence",
        ),
    ] {
        for (i, id) in ids.iter().enumerate() {
            out.push(
                finding(
                    code,
                    format!("{kind}:{id}"),
                    format!("/{field}/{i}"),
                    "Exercise the transition through the monitor and assert an observable outcome.",
                )
                .review(),
            );
        }
    }
    for (id, f) in &r.invariants {
        if f.result.verdict != velocity_core::Verdict::Verified {
            let key = id.replace('~', "~0").replace('/', "~1");
            out.push(finding("invariant_unverified",format!("invariant:{id}"),format!("/invariants/{key}"),
                "Inspect the verdict, exploration bounds and counterexample before changing the contract."));
        }
    }
    for (i, g) in r.guards.iter().enumerate().filter(|(_, g)| !g.ok()) {
        out.push(finding(
            "guard_conflict",
            g.components.join(","),
            format!("/guards/{i}"),
            "Inspect reachable states and blocked transitions in this guard group.",
        ));
    }
    if let Some(m) = &r.modules {
        for (items, code, field) in [
            (&m.violations, "module_dependency", "violations"),
            (&m.unknown, "unknown_module", "unknown"),
            (&m.undeclared, "undeclared_module", "undeclared"),
        ] {
            for (i, item) in items.iter().enumerate() {
                out.push(finding(code,item.clone(),format!("/modules/{field}/{i}"),
                    "Inspect the owning module and relocate misplaced dependencies before changing module rules."));
            }
        }
    }
    for (i, item) in r.exemptions_outside_bindings.iter().enumerate() {
        out.push(finding(
            "misplaced_exemption",
            item.clone(),
            format!("/exemptions_outside_bindings/{i}"),
            "Move the capability into its binding and remove the misplaced exemption.",
        ));
    }
    for (i, item) in r.effects_without_port.iter().enumerate() {
        out.push(finding(
            "effects_without_port",
            item.clone(),
            format!("/effects_without_port/{i}"),
            "Put the effect behind a port, in a binding, and call it from a transition. Declaring the place under [[outside]] is a person's decision.",
        ));
    }
    for (i, item) in r.crates.unclassified.iter().enumerate() {
        let found = finding(
            "unclassified_crate",
            format!("crate:{}", item.name),
            format!("/crates/unclassified/{i}"),
            "Put the use behind a port, in a binding, or propose an [[effect_free]] entry with a reason to the person, who alone can accept it.",
        );
        out.push(if r.crates.fails() {
            found
        } else {
            found.review()
        });
    }
    for (i, line) in r.crates.effect_free_change.iter().enumerate() {
        out.push(
            finding(
                "effect_free_change",
                line.clone(),
                format!("/crates/effect_free_change/{i}"),
                "Put [[effect_free]] back as a person accepted it, or name the change to the person, who accepts it at a terminal with bootstrap.",
            )
            .review(),
        );
    }
    for (i, item) in r.outside_monitor.iter().enumerate() {
        out.push(
            finding(
                "outside_monitor",
                item.clone(),
                format!("/outside_monitor/{i}"),
                "Check the call site and route application effects through a monitored binding.",
            )
            .review(),
        );
    }
    out
}

/// One finding for each difference between `[[outside]]` and what a person accepted. A check
/// learns of these after its other findings, so they are added to the report on their own.
pub(super) fn outside_change(lines: &[String]) -> Vec<Diagnostic> {
    lines
        .iter()
        .enumerate()
        .map(|(i, line)| {
            finding(
                "outside_change",
                line.clone(),
                format!("/outside_change/{i}"),
                "Put [[outside]] back as a person accepted it, or name the change to the person, who accepts it at a terminal with bootstrap.",
            )
            .review()
        })
        .collect()
}
