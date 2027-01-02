//! The page, drawn from the model with `std::fmt` and nothing else.
//!
//! Every string that came from the store goes through [`esc`], which is safe in text and in
//! a double-quoted attribute. The page fetches nothing: its style, its drawings and its few
//! lines of script are inside it, and it reads the same with scripts off. It is also
//! well-formed XML, so any XML parser can check it.
// file-kw: template render markup escape page css
use super::{Baseline, Change, Graph, Report, Shown, Step};
use std::{
    collections::{BTreeMap, VecDeque},
    fmt::Write,
};
use velocity_core::security::FindingState;

/// Text from the store, made safe for element content and for a quoted attribute. A control
/// character other than a tab or a line end becomes the replacement character, since neither
/// HTML nor XML allows it.
pub(crate) fn esc(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            '\n' | '\t' => out.push(c),
            c if c.is_control() || matches!(c, '\u{fffe}' | '\u{ffff}') => out.push('\u{fffd}'),
            c => out.push(c),
        }
    }
    out
}

fn when(at: Option<u64>) -> String {
    at.map_or_else(
        || "no time recorded".into(),
        |at| crate::history::when(Some(at)),
    )
}

fn id(id: &str) -> String {
    format!(
        "<code title=\"{}\">{}</code>",
        esc(id),
        esc(&super::short(id))
    )
}

fn or_dash(value: Option<&str>) -> String {
    value.map_or_else(|| "<span class=\"none\">none</span>".into(), esc)
}

/// A cell for something only another kind of store holds.
const ABSENT: &str = "<span class=\"none\">not in this store</span>";

const STYLE: &str = r#"
:root { color-scheme: light dark; --bg: #ffffff; --fg: #16181d; --soft: #4a5160; --line: #c5cad3; --band: #f1f3f6; --mark: #fff1c2; --markfg: #3d2c00; --bad: #8f1d1d; --good: #14592c; }
@media (prefers-color-scheme: dark) { :root { --bg: #14161a; --fg: #e8eaee; --soft: #b3bac6; --line: #4a505c; --band: #1e2127; --mark: #4a3b00; --markfg: #ffe9a6; --bad: #ffb0b0; --good: #9fe3b4; } }
* { box-sizing: border-box; }
body { margin: 0 auto; padding: 1.5rem; max-width: 86rem; background: var(--bg); color: var(--fg); font: 15px/1.5 system-ui, sans-serif; }
h1 { font-size: 1.6rem; margin: 0 0 .25rem; } h2 { font-size: 1.25rem; margin: 2.5rem 0 .5rem; padding-top: .75rem; border-top: 2px solid var(--line); } h3 { font-size: 1.05rem; margin: 1.5rem 0 .4rem; } h4 { font-size: .95rem; margin: 1rem 0 .3rem; }
p { margin: .4rem 0; max-width: 60rem; } .soft, .none { color: var(--soft); } .none { font-style: italic; }
code, pre, .mono { font: 13px/1.45 ui-monospace, SFMono-Regular, Menlo, Consolas, monospace; }
pre { margin: .3rem 0; padding: .5rem .6rem; background: var(--band); border: 1px solid var(--line); border-radius: 4px; white-space: pre-wrap; overflow-wrap: anywhere; }
table { border-collapse: collapse; margin: .5rem 0 1rem; width: 100%; } caption { text-align: left; color: var(--soft); padding-bottom: .25rem; }
th, td { border: 1px solid var(--line); padding: .3rem .5rem; text-align: left; vertical-align: top; overflow-wrap: break-word; }
thead th { background: var(--band); } th.sortable { cursor: pointer; } td.n { text-align: right; font-variant-numeric: tabular-nums; }
tr.flag td, tr.flag th { background: var(--mark); color: var(--markfg); } .tag { display: inline-block; border: 1px solid currentColor; border-radius: 3px; padding: 0 .35rem; font-size: .8rem; font-weight: 600; white-space: nowrap; }
.bad { color: var(--bad); font-weight: 600; } .good { color: var(--good); font-weight: 600; } tr.flag .bad, tr.flag .good { color: inherit; }
details { margin: .35rem 0; border: 1px solid var(--line); border-radius: 4px; padding: .3rem .6rem; } details details { margin-left: .4rem; } summary { cursor: pointer; font-weight: 600; } summary .soft { font-weight: 400; }
dl.facts { display: grid; grid-template-columns: max-content 1fr; gap: .15rem 1rem; margin: .5rem 0; } dl.facts dt { color: var(--soft); } dl.facts dd { margin: 0; overflow-wrap: anywhere; }
nav ul { display: flex; flex-wrap: wrap; gap: .25rem 1.25rem; padding: 0; list-style: none; } a { color: inherit; }
.scroll { overflow-x: auto; } svg { max-width: 100%; height: auto; color: var(--fg); }
svg text { font: 12px system-ui, sans-serif; fill: currentColor; } svg .node { fill: var(--band); stroke: currentColor; stroke-width: 1.3; } svg .now { fill: none; stroke: currentColor; stroke-width: 1.3; } svg .off { stroke-dasharray: 3 3; }
svg .edge { fill: none; stroke: currentColor; } svg .gone { stroke-width: 2.4; } svg .never { stroke-width: 1.1; stroke-dasharray: 6 4; } svg .head { fill: currentColor; } svg .label { paint-order: stroke; stroke: var(--bg); stroke-width: 4px; } svg .small { font-size: 10.5px; }
.cut { border-left: 4px solid currentColor; padding-left: .6rem; } button { font: inherit; margin-right: .5rem; }
@media print { body { max-width: none; padding: 0; font-size: 11px; } nav, button { display: none; } details { border: 0; padding: 0; } h2 { break-after: avoid; } tr, pre { break-inside: avoid; } }
"#;

/// Opens every fold or closes it, opens them all for printing, and sorts a table by the
/// column whose heading is pressed. The page loses nothing without it. It is written without
/// the two characters XML would need escaped.
const SCRIPT: &str = r#"
(function () {
  function all(open) { document.querySelectorAll('details').forEach(function (d) { d.open = open; }); }
  var nav = document.querySelector('nav');
  [['Open every fold', true], ['Close every fold', false]].forEach(function (pair) {
    var b = document.createElement('button'); b.type = 'button'; b.textContent = pair[0];
    b.addEventListener('click', function () { all(pair[1]); }); nav.appendChild(b);
  });
  window.addEventListener('beforeprint', function () { all(true); });
  document.querySelectorAll('table.sort').forEach(function (table) {
    table.querySelectorAll('thead th').forEach(function (th, column) {
      th.classList.add('sortable'); th.tabIndex = 0; th.title = 'Sort by this column';
      function sort() {
        var down = th.getAttribute('aria-sort') === 'ascending';
        table.querySelectorAll('thead th').forEach(function (o) { o.removeAttribute('aria-sort'); });
        th.setAttribute('aria-sort', down ? 'descending' : 'ascending');
        var body = table.tBodies[0];
        var rows = Array.prototype.slice.call(body.rows);
        rows.sort(function (a, b) {
          var x = a.cells[column].textContent.trim(), y = b.cells[column].textContent.trim();
          var m = parseFloat(x), n = parseFloat(y);
          var r = (isNaN(m) || isNaN(n)) ? x.localeCompare(y) : m - n;
          return down ? -r : r;
        });
        rows.forEach(function (row) { body.appendChild(row); });
      }
      th.addEventListener('click', sort);
      th.addEventListener('keydown', function (e) { if (e.key === 'Enter') { sort(); } });
    });
  });
})();
"#;

pub fn page(report: &Report) -> String {
    let mut out = String::new();
    let header = &report.header;
    let title = format!(
        "Velocity report: {}",
        header.application.as_deref().unwrap_or(&header.store)
    );
    let _ = writeln!(
        out,
        "<!DOCTYPE html> {}\n<html lang=\"en\"><head><meta charset=\"utf-8\" /><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\" /><title>{}</title><style>{STYLE}</style></head><body>",
        super::MARK,
        esc(&title)
    );
    let _ = writeln!(
        out,
        "<header><h1>{}</h1><p class=\"soft\">What the store at <code>{}</code> records. This page repeats inputs and outputs the store holds, so it is as sensitive as the store. It decides nothing and approves nothing.</p></header>",
        esc(&title),
        esc(&header.store)
    );
    out.push_str("<nav aria-label=\"Sections\"><ul>");
    for (anchor, name) in [
        ("summary", "Summary"),
        ("policies", "Policy board"),
        ("history", "Behavior history"),
        ("graphs", "State graphs"),
        ("composition", "Composition map"),
        ("traces", "Traces"),
        ("security", "SSDF evidence"),
        ("limits", "Left out and not held"),
    ] {
        // The gate's section is there only when the gate has run on this store.
        if anchor == "security" && report.security.is_none() {
            continue;
        }
        let _ = write!(out, "<li><a href=\"#{anchor}\">{name}</a></li>");
    }
    out.push_str("</ul></nav>\n<main>\n");
    summary(&mut out, report);
    policies(&mut out, report);
    history(&mut out, report);
    graphs(&mut out, report);
    composition(&mut out, report);
    traces(&mut out, report);
    security(&mut out, report);
    limits(&mut out, report);
    let _ = writeln!(out, "</main>\n<script>{SCRIPT}</script>\n</body></html>");
    out
}

fn verdict(passed: bool) -> &'static str {
    if passed {
        "<span class=\"good\">passed</span>"
    } else {
        "<span class=\"bad\">FAILED</span>"
    }
}

fn summary(out: &mut String, report: &Report) {
    let header = &report.header;
    out.push_str("<section id=\"summary\"><h2>Summary</h2><dl class=\"facts\">");
    let mut fact = |name: &str, value: String| {
        let _ = write!(out, "<dt>{name}</dt><dd>{value}</dd>");
    };
    fact("Store", format!("<code>{}</code>", esc(&header.store)));
    fact(
        "Kind of store",
        match header.kind {
            "check" => "check store: tests, their traces and what was approved".into(),
            "ledger" => "runtime ledger: the transitions an application ran, in order".into(),
            "check and ledger" => "check store and runtime ledger in one".into(),
            _ => "neither a check store nor a ledger: it has no check and no monitor head".into(),
        },
    );
    fact(
        "Composition",
        match (&header.application, &header.composition) {
            (Some(application), Some(composition)) => {
                format!("{} {}", esc(application), id(composition))
            }
            _ => ABSENT.into(),
        },
    );
    fact(
        "Policy hash",
        header
            .policy_hash
            .as_deref()
            .map_or_else(|| ABSENT.into(), id),
    );
    fact(
        "Latest check",
        header.latest.as_ref().map_or_else(
            || ABSENT.into(),
            |latest| {
                format!(
                    "revision {} {}: {}, {}{}",
                    latest.number,
                    id(&latest.revision),
                    verdict(latest.passed),
                    esc(&when(latest.at)),
                    latest
                        .review
                        .as_deref()
                        .map(|review| format!(", review {}", esc(review)))
                        .unwrap_or_default()
                )
            },
        ),
    );
    let needs_change = report.composition.iter().flat_map(|map| &map.needs_change);
    let needs_change: Vec<String> = needs_change.map(|line| esc(line)).collect();
    if !needs_change.is_empty() {
        fact(
            "Needs, not accepted yet",
            format!("<strong>{}</strong>", needs_change.join("<br />")),
        );
    }
    let approval = &header.approval;
    fact(
        "Approval mode",
        format!(
            "{}; {}",
            approval.mode.as_deref().map_or_else(
                || "no check recorded a mode".into(),
                |mode| format!("the latest check ran under <strong>{}</strong>", esc(mode))
            ),
            match (approval.enabled, &approval.by) {
                (Some(on), by) => format!(
                    "automatic approval was turned {} by {} ({})",
                    if on { "on" } else { "off" },
                    or_dash(by.as_deref()),
                    esc(&when(approval.at))
                ),
                (None, _) => "nobody has turned automatic approval on for this store".into(),
            }
        ),
    );
    if let Some(ledger) = &header.ledger {
        fact(
            "Ledger head",
            format!(
                "record #{}, state version {}, chain head {}",
                ledger.sequence.unwrap_or_default(),
                ledger.state_version.unwrap_or_default(),
                ledger.chain_head.as_deref().map(id).unwrap_or_default()
            ),
        );
    }
    let counts = &header.counts;
    fact(
        "Counts",
        format!(
            "{} objects, {} refs, {} check revisions, {} tests, {} traces, {} baselines, {} ledger records",
            counts.objects,
            counts.refs,
            counts.revisions,
            counts.tests,
            counts.traces,
            counts.baselines,
            counts.records
        ),
    );
    if let Some(config) = &header.config {
        fact(
            "Policies read from",
            format!("<code>{}</code>", esc(config)),
        );
    }
    fact(
        "Generated",
        header.generated.as_deref().map_or_else(
            || "no time is written unless <code>--stamp</code> is given, so the same store gives the same page".into(),
            esc,
        ),
    );
    out.push_str("</dl></section>\n");
}

fn policies(out: &mut String, report: &Report) {
    out.push_str("<section id=\"policies\"><h2>Policy board</h2>");
    let flagged = report
        .policies
        .iter()
        .filter(|row| !row.flags.is_empty())
        .count();
    let _ = write!(
        out,
        "<p>One row for each transition. {} of {} rows are marked: a marked row has a <span class=\"tag\">tag</span> in its last column saying why. Counts are of recorded transitions: {}.</p>",
        flagged,
        report.policies.len(),
        if report.ledger.is_some() {
            "every record of the ledger"
        } else {
            "the traces of each test's latest result"
        }
    );
    if report.policies.is_empty() {
        out.push_str("<p class=\"none\">The store names no transition.</p></section>\n");
        return;
    }
    out.push_str("<div class=\"scroll\"><table class=\"sort\"><caption>Transitions, their policies and what was recorded</caption><thead><tr>");
    for heading in [
        "Transition",
        "Component",
        "Policy",
        "Capability",
        "Required approval",
        "Limit per ledger",
        "Used",
        "Trace",
        "Applied",
        "Denied",
        "Rejected",
        "Unknown",
        "Tests that cross it",
        "Marked",
    ] {
        let _ = write!(out, "<th scope=\"col\">{heading}</th>");
    }
    out.push_str("</tr></thead><tbody>");
    for row in &report.policies {
        let known = row.terms != "none";
        let term = |value: String| if known { value } else { ABSENT.to_owned() };
        let _ = write!(
            out,
            "<tr{}><th scope=\"row\"><code>{}</code>{}</th><td>{}</td><td>{}{}</td>",
            if row.flags.is_empty() {
                ""
            } else {
                " class=\"flag\""
            },
            esc(&row.transition),
            if row.read {
                " <span class=\"soft\">read</span>"
            } else {
                ""
            },
            or_dash(row.component.as_deref()),
            or_dash(row.policy.as_deref()),
            row.policy_hash
                .as_deref()
                .map(|hash| format!(" {}", id(hash)))
                .unwrap_or_default(),
        );
        let conditions: String = row
            .conditions
            .iter()
            .map(|condition| format!("<br /><span class=\"soft\">{}</span>", esc(condition)))
            .collect();
        let _ = write!(
            out,
            "<td>{}</td><td>{}{conditions}</td><td class=\"n\">{}</td><td class=\"n\">{}</td><td>{}</td>",
            term(or_dash(row.capability.as_deref())),
            term(or_dash(row.required_approval.as_deref())),
            term(
                row.limit
                    .map_or_else(|| "no limit".into(), |n| n.to_string())
            ),
            row.used
                .map_or_else(|| ABSENT.to_owned(), |n| n.to_string()),
            term(row.trace.unwrap_or_default().to_owned()),
        );
        for count in [row.applied, row.denied, row.rejected, row.unknown] {
            let _ = write!(out, "<td class=\"n\">{count}</td>");
        }
        let _ = write!(
            out,
            "<td>{}</td><td>{}</td></tr>",
            if row.tests.is_empty() {
                "<span class=\"none\">none</span>".to_owned()
            } else {
                esc(&row.tests.join(", "))
            },
            row.flags
                .iter()
                .map(|flag| format!("<span class=\"tag\">{flag}</span>"))
                .chain(badge(report, &row.findings))
                .collect::<Vec<_>>()
                .join(" ")
        );
    }
    out.push_str("</tbody></table></div><p class=\"soft\">A limit counts requests in one ledger, which is one run; there is no other window.</p></section>\n");
}

fn diff_block(out: &mut String, change: &Change) {
    if change.diff.is_empty() {
        return;
    }
    let _ = write!(
        out,
        "<details><summary>What changed <span class=\"soft\">(lines starting - were there before, + are there now)</span></summary><pre>{}</pre>",
        esc(&change.diff.join("\n"))
    );
    if change.diff_cut > 0 {
        let _ = write!(
            out,
            "<p class=\"cut\">Cut: {} more lines of this diff are not shown.</p>",
            change.diff_cut
        );
    }
    out.push_str("</details>");
}

fn baseline(out: &mut String, baseline: &Baseline) {
    let _ = write!(
        out,
        "<tr><th scope=\"row\"><code>{}</code></th><td>{}</td><td>",
        esc(&baseline.trace),
        match baseline.state {
            "matches" => "the latest trace matches it",
            "differs" => "<span class=\"bad\">the latest trace DIFFERS from it</span>",
            "retired" => "retired: the scenario has no baseline",
            other => other,
        }
    );
    out.push_str("<ol>");
    for entry in &baseline.log {
        let who = match (entry.automatic, entry.approver.as_deref()) {
            (true, _) => "set automatically by a passing check (auto)".to_owned(),
            (false, Some(approver)) if entry.retired => format!("retired by {}", esc(approver)),
            (false, Some(approver)) => format!("approved by {}", esc(approver)),
            (false, None) => "an entry this version cannot read".to_owned(),
        };
        let _ = write!(
            out,
            "<li>{}: {who}{}{}{}</li>",
            esc(&when(entry.at)),
            entry
                .trace
                .as_deref()
                .map(|trace| format!(", trace {}", id(trace)))
                .unwrap_or_default(),
            entry
                .check
                .as_deref()
                .map(|check| format!(", from check {}", id(check)))
                .unwrap_or_default(),
            if entry.rollback {
                " <span class=\"tag\">rolled back to this</span>"
            } else {
                ""
            }
        );
    }
    out.push_str("</ol></td></tr>");
}

fn history(out: &mut String, report: &Report) {
    let history = &report.history;
    out.push_str("<section id=\"history\"><h2>Behavior history</h2>");
    if history.revisions.is_empty() && history.tests.is_empty() {
        out.push_str("<p class=\"none\">This store has no check revisions and no tests, so there is no behavior history. A runtime ledger never has one.</p></section>\n");
        return;
    }
    // What the components need is said before how they behave: it is what a change reaches.
    let needed: Vec<_> = history
        .revisions
        .iter()
        .flat_map(|revision| {
            let lines = revision.needs_change.iter();
            lines.map(move |line| (revision.number, line))
        })
        .collect();
    if !needed.is_empty() {
        out.push_str("<h3>Changes to what components need</h3><ul>");
        for (number, line) in needed {
            let _ = write!(
                out,
                "<li><a href=\"#rev-{number}\">revision {number}</a>: {}</li>",
                esc(line)
            );
        }
        out.push_str("</ul>");
    }
    out.push_str("<h3>Check revisions</h3><div class=\"scroll\"><table><caption>Each check that was recorded, oldest first</caption><thead><tr>");
    for heading in [
        "Revision",
        "When",
        "Verdict",
        "Approval mode",
        "Ran / reused / failed",
        "Behavior changes",
        "Transitions without evidence",
        "Reason",
    ] {
        let _ = write!(out, "<th scope=\"col\">{heading}</th>");
    }
    out.push_str("</tr></thead><tbody>");
    for revision in &history.revisions {
        let count = |n: Option<u64>| n.map_or_else(|| "?".to_owned(), |n| n.to_string());
        let _ = write!(
            out,
            "<tr{}><th scope=\"row\" id=\"rev-{}\">{} {}</th><td>{}</td><td>{}{}</td><td>{}</td><td>{} / {} / {}</td><td class=\"n\">{}</td><td>{}</td><td>{}</td></tr>",
            if revision.passed {
                ""
            } else {
                " class=\"flag\""
            },
            revision.number,
            revision.number,
            id(&revision.id),
            esc(&when(revision.at)),
            verdict(revision.passed),
            if revision.recovery {
                " (a recovery)"
            } else {
                ""
            },
            or_dash(revision.approval_mode.as_deref()),
            count(revision.ran),
            count(revision.reused),
            count(revision.failed),
            revision.changes,
            if revision.without_evidence.is_empty() {
                "<span class=\"none\">none</span>".to_owned()
            } else {
                esc(&revision.without_evidence.join(", "))
            },
            or_dash(revision.reason.as_deref().or(revision.objective.as_deref())),
        );
    }
    out.push_str("</tbody></table></div><h3>By test</h3>");
    for test in &history.tests {
        let changed = test
            .changes
            .iter()
            .filter(|change| change.what != "first recorded")
            .count();
        let differs = test
            .baselines
            .iter()
            .filter(|baseline| baseline.state == "differs")
            .count();
        let _ = write!(
            out,
            "<details><summary><code>{}</code> <span class=\"soft\">{}; {} behavior changes; {} baselines{}</span></summary>",
            esc(&test.test),
            match test.passed {
                Some(true) => "latest result passed",
                Some(false) => "latest result FAILED",
                None => "no latest result",
            },
            changed,
            test.baselines.len(),
            if differs > 0 {
                format!(", {differs} DIFFER from the latest trace")
            } else {
                String::new()
            }
        );
        if let Some(transition) = &test.transition {
            let _ = write!(
                out,
                "<p class=\"soft\">Declared for <code>{}</code> through <code>{}</code>.</p>",
                esc(transition),
                esc(test.binding.as_deref().unwrap_or_default())
            );
        }
        if test.changes.is_empty() {
            out.push_str("<p class=\"none\">No listed revision holds this test.</p>");
        } else {
            out.push_str("<h4>Across revisions</h4><ul>");
            for change in &test.changes {
                let trace = change
                    .trace
                    .as_deref()
                    .map(|trace| format!(" trace <code>{}</code>", esc(trace)))
                    .unwrap_or_default();
                let ids = match (&change.from, &change.to) {
                    (Some(from), Some(to)) => format!(" ({} to {})", id(from), id(to)),
                    (Some(one), None) | (None, Some(one)) => format!(" ({})", id(one)),
                    (None, None) => String::new(),
                };
                let _ = write!(
                    out,
                    "<li>Revision <a href=\"#rev-{}\">{}</a>: <strong>{}</strong>{trace}{ids}",
                    change.revision, change.revision, change.what
                );
                diff_block(out, change);
                out.push_str("</li>");
            }
            out.push_str("</ul>");
        }
        if test.baselines.is_empty() {
            out.push_str("<p class=\"none\">No baseline: nobody has approved a trace of this test and no check has set one.</p>");
        } else {
            out.push_str("<h4>Baselines</h4><table><caption>What each scenario is compared against, and every time that was set</caption><thead><tr><th scope=\"col\">Scenario</th><th scope=\"col\">Now</th><th scope=\"col\">Set, oldest first</th></tr></thead><tbody>");
            for line in &test.baselines {
                baseline(out, line);
            }
            out.push_str("</tbody></table>");
        }
        out.push_str("</details>");
    }
    if !history.returns.is_empty() {
        out.push_str("<h3>Refs that went back</h3><p>Each time a ref was set to a value it held before, which is what a rollback does.</p><ul>");
        for back in &history.returns {
            let _ = write!(
                out,
                "<li><code>{}</code> went back to {} at {}</li>",
                esc(&back.reference),
                id(&back.to),
                esc(&when(Some(back.at)))
            );
        }
        out.push_str("</ul>");
    }
    out.push_str("</section>\n");
}

const NODE_H: f64 = 34.0;

/// Where a line from the middle of a box toward a point leaves the box.
fn border(center: (f64, f64), toward: (f64, f64), half: (f64, f64)) -> (f64, f64) {
    let (dx, dy) = (toward.0 - center.0, toward.1 - center.1);
    if dx == 0.0 && dy == 0.0 {
        return center;
    }
    let scale = (half.0 / dx.abs()).min(half.1 / dy.abs());
    (center.0 + dx * scale, center.1 + dy * scale)
}

fn arrow(out: &mut String, tip: (f64, f64), from: (f64, f64)) {
    let (dx, dy) = (tip.0 - from.0, tip.1 - from.1);
    let length = (dx * dx + dy * dy).sqrt().max(0.001);
    let (ux, uy) = (dx / length, dy / length);
    let back = (tip.0 - ux * 9.0, tip.1 - uy * 9.0);
    let _ = write!(
        out,
        "<polygon class=\"head\" points=\"{:.1},{:.1} {:.1},{:.1} {:.1},{:.1}\" />",
        tip.0,
        tip.1,
        back.0 - uy * 4.0,
        back.1 + ux * 4.0,
        back.0 + uy * 4.0,
        back.1 - ux * 4.0
    );
}

/// A state graph as a drawing. States stand in columns by how many transitions they are from
/// the first one. An edge that was travelled is a heavy solid line whose label gives the
/// count; one that never was is a thin dashed line whose label says `never`.
fn drawing(graph: &Graph, number: usize) -> String {
    // Columns: the fewest transitions from the initial state, then anything unreachable.
    let mut rank: BTreeMap<&str, usize> = BTreeMap::from([(graph.initial.as_str(), 0)]);
    let mut queue = VecDeque::from([graph.initial.as_str()]);
    while let Some(state) = queue.pop_front() {
        for edge in graph.edges.iter().filter(|edge| edge.from == state) {
            if !rank.contains_key(edge.to.as_str()) {
                rank.insert(&edge.to, rank[state] + 1);
                queue.push_back(&edge.to);
            }
        }
    }
    let last = rank.values().max().copied().unwrap_or(0) + 1;
    let mut columns: BTreeMap<usize, Vec<&str>> = BTreeMap::new();
    for state in &graph.states {
        let column = rank.get(state.as_str()).copied().unwrap_or(last);
        columns.entry(column).or_default().push(state);
    }
    let tallest = columns.values().map(Vec::len).max().unwrap_or(1);
    let chars = |text: &str| text.chars().count() as f64;
    let node_w = graph
        .states
        .iter()
        .map(|state| chars(state) * 7.6 + 28.0)
        .fold(96.0, f64::max);
    // Edges between the same two states share one line, with a label line for each.
    let mut lines: BTreeMap<(&str, &str), Vec<String>> = BTreeMap::new();
    let mut gone: BTreeMap<(&str, &str), bool> = BTreeMap::new();
    for edge in &graph.edges {
        let key = (edge.from.as_str(), edge.to.as_str());
        lines.entry(key).or_default().push(if edge.travelled > 0 {
            format!("{} \u{d7}{}", edge.transition, edge.travelled)
        } else {
            format!("{} (never)", edge.transition)
        });
        *gone.entry(key).or_default() |= edge.travelled > 0;
    }
    let widest = lines
        .values()
        .flatten()
        .map(|label| chars(label) * 6.4)
        .fold(0.0, f64::max);
    let pitch_x = node_w + (widest + 28.0).clamp(120.0, 300.0);
    let most = lines.values().map(Vec::len).max().unwrap_or(1) as f64;
    let pitch_y = NODE_H + 96.0 + most * 14.0;
    let mut place: BTreeMap<&str, (f64, f64)> = BTreeMap::new();
    for (column, states) in &columns {
        for (row, state) in states.iter().enumerate() {
            let offset = (tallest - states.len()) as f64 / 2.0;
            place.insert(
                state,
                (*column as f64 * pitch_x, (row as f64 + offset) * pitch_y),
            );
        }
    }
    let half = (node_w / 2.0, NODE_H / 2.0);
    let mut body = String::new();
    let (mut left, mut top, mut right, mut bottom) =
        (-half.0, -half.1 - 8.0, half.0, half.1 + 22.0);
    let mut reach = |x: f64, y: f64| {
        left = left.min(x);
        right = right.max(x);
        top = top.min(y);
        bottom = bottom.max(y);
    };
    // The labels are drawn after every line, so no line runs over one.
    let mut names = String::new();
    let mut taken: Vec<(f64, f64, f64, f64)> = place
        .values()
        .map(|(x, y)| {
            (
                x - half.0 - 4.0,
                y - half.1 - 4.0,
                x + half.0 + 4.0,
                y + half.1 + 18.0,
            )
        })
        .collect();
    for ((from, to), labels) in &lines {
        let (Some(a), Some(b)) = (place.get(from), place.get(to)) else {
            continue;
        };
        let class = if gone[&(*from, *to)] { "gone" } else { "never" };
        let width = labels
            .iter()
            .map(|label| chars(label) * 6.4)
            .fold(0.0, f64::max)
            / 2.0;
        let tall = 14.0 * labels.len() as f64;
        // Where the labels may go: places along the line, on either side of it. The first
        // that lies on no state and on no label already placed is taken.
        let mut spots: Vec<(f64, f64)> = Vec::new();
        if from == to {
            let (x, y) = (a.0, a.1 - half.1);
            let _ = write!(
                body,
                "<path class=\"edge {class}\" d=\"M{:.1},{:.1} C{:.1},{:.1} {:.1},{:.1} {:.1},{:.1}\" />",
                x - 14.0,
                y,
                x - 38.0,
                y - 46.0,
                x + 38.0,
                y - 46.0,
                x + 14.0,
                y
            );
            arrow(&mut body, (x + 14.0, y), (x + 38.0, y - 46.0));
            spots.push((x, y - 40.0 - tall));
        } else {
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let length = (dx * dx + dy * dy).sqrt();
            // To the left of the way it goes: forward edges bend up and back edges down, so
            // the two between one pair of states never lie on each other.
            let normal = (dy / length, -dx / length);
            let columns_apart = (dx.abs() / pitch_x).round();
            let rows_apart = (dy.abs() / pitch_y).round();
            let bend = if rows_apart == 0.0 {
                26.0 + 40.0 * (columns_apart - 1.0)
            } else if columns_apart == 0.0 {
                26.0 + 40.0 * (rows_apart - 1.0)
            } else {
                18.0
            };
            let middle = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
            let control = (
                middle.0 + normal.0 * bend * 2.0,
                middle.1 + normal.1 * bend * 2.0,
            );
            let start = border(*a, control, half);
            let end = border(*b, control, half);
            let _ = write!(
                body,
                "<path class=\"edge {class}\" d=\"M{:.1},{:.1} Q{:.1},{:.1} {:.1},{:.1}\" />",
                start.0, start.1, control.0, control.1, end.0, end.1
            );
            arrow(&mut body, end, control);
            reach(control.0, control.1);
            let up = normal.1 <= 0.0;
            for along in [0.5, 0.38, 0.62, 0.27, 0.73, 0.17, 0.83] {
                let rest = 1.0 - along;
                let on = (
                    rest * rest * start.0 + 2.0 * along * rest * control.0 + along * along * end.0,
                    rest * rest * start.1 + 2.0 * along * rest * control.1 + along * along * end.1,
                );
                for above in [up, !up] {
                    spots.push((on.0, if above { on.1 - 6.0 - tall } else { on.1 + 6.0 }));
                }
            }
        }
        let boxed = |spot: &(f64, f64)| {
            (
                spot.0 - width - 4.0,
                spot.1,
                spot.0 + width + 4.0,
                spot.1 + tall,
            )
        };
        let free = |spot: &&(f64, f64)| {
            let (x0, y0, x1, y1) = boxed(spot);
            taken.iter().all(|held: &(f64, f64, f64, f64)| {
                x1 < held.0 || x0 > held.2 || y1 < held.1 || y0 > held.3
            })
        };
        let spot = spots
            .iter()
            .find(free)
            .or(spots.first())
            .copied()
            .unwrap_or(*a);
        taken.push(boxed(&spot));
        for (index, label) in labels.iter().enumerate() {
            let y = spot.1 + 11.0 + 14.0 * index as f64;
            let _ = write!(
                names,
                "<text class=\"label\" text-anchor=\"middle\" x=\"{:.1}\" y=\"{:.1}\">{}</text>",
                spot.0,
                y,
                esc(label)
            );
        }
        reach(spot.0 - width - 8.0, spot.1 - 4.0);
        reach(spot.0 + width + 8.0, spot.1 + tall + 6.0);
    }
    body.push_str(&names);
    for state in &graph.states {
        let Some((x, y)) = place.get(state.as_str()).copied() else {
            continue;
        };
        let now = graph.current.as_deref() == Some(state.as_str());
        let off = graph.unreachable.contains(state);
        if now {
            let _ = write!(
                body,
                "<rect class=\"now\" x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{:.1}\" rx=\"11\" />",
                x - half.0 - 4.0,
                y - half.1 - 4.0,
                node_w + 8.0,
                NODE_H + 8.0
            );
        }
        let _ = write!(
            body,
            "<rect class=\"node{}\" x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{:.1}\" rx=\"8\" /><text text-anchor=\"middle\" x=\"{:.1}\" y=\"{:.1}\"{}>{}</text>",
            if off { " off" } else { "" },
            x - half.0,
            y - half.1,
            node_w,
            NODE_H,
            x,
            y + 4.0,
            if now { " font-weight=\"700\"" } else { "" },
            esc(state)
        );
        let mut notes = Vec::new();
        if *state == graph.initial {
            notes.push("initial");
        }
        if graph.terminal.contains(state) {
            notes.push("terminal");
        }
        if off {
            notes.push("unreachable");
        }
        if now {
            notes.push("CURRENT");
        }
        if !notes.is_empty() {
            let _ = write!(
                body,
                "<text class=\"small\" text-anchor=\"middle\" x=\"{:.1}\" y=\"{:.1}\">{}</text>",
                x,
                y + half.1 + 14.0,
                notes.join(", ")
            );
        }
        reach(x - half.0 - 6.0, y - half.1 - 8.0);
        reach(x + half.0 + 6.0, y + half.1 + 22.0);
    }
    let (width, height) = (right - left + 24.0, bottom - top + 24.0);
    format!(
        "<svg role=\"img\" aria-labelledby=\"graph-{number}-title graph-{number}-desc\" viewBox=\"{:.1} {:.1} {:.1} {:.1}\" width=\"{:.0}\" height=\"{:.0}\"><title id=\"graph-{number}-title\">State graph of {}</title><desc id=\"graph-{number}-desc\">{} states and {} edges. Heavy solid lines were travelled by a recorded transition, with the count after the name. Thin dashed lines never were. The table after the drawing lists every edge.</desc>{body}</svg>",
        left - 12.0,
        top - 12.0,
        width,
        height,
        width,
        height,
        esc(&graph.component),
        graph.states.len(),
        graph.edges.len()
    )
}

fn graphs(out: &mut String, report: &Report) {
    out.push_str("<section id=\"graphs\"><h2>State graphs</h2>");
    if report.graphs.is_empty() {
        out.push_str("<p class=\"none\">No component of the composition has a state contract, or the store has no composition.</p></section>\n");
        return;
    }
    let _ = write!(
        out,
        "<p>Each component that has a state contract. A <strong>heavy solid</strong> edge was travelled by a recorded, applied transition and its label ends with the count; a thin dashed edge labelled <em>never</em> was not. {}</p>",
        if report.ledger.is_some() {
            "The state the ledger is in now has a double border and the word CURRENT."
        } else {
            "A check store has no current state: only a runtime ledger does."
        }
    );
    for (index, graph) in report.graphs.iter().enumerate() {
        let never = graph
            .edges
            .iter()
            .filter(|edge| edge.travelled == 0)
            .count();
        let _ = write!(
            out,
            "<h3><code>{}</code></h3><p>{} states, {} edges, {} never travelled.{}</p><div class=\"scroll\">{}</div>",
            esc(&graph.component),
            graph.states.len(),
            graph.edges.len(),
            never,
            graph
                .current
                .as_deref()
                .map(|state| format!(" Now in <strong>{}</strong>.", esc(state)))
                .unwrap_or_default(),
            drawing(graph, index + 1)
        );
        for (what, states) in [
            ("Unreachable states", &graph.unreachable),
            ("Dead ends", &graph.dead_ends),
            (
                "States that cannot reach a terminal state",
                &graph.cannot_finish,
            ),
        ] {
            if !states.is_empty() {
                let _ = write!(out, "<p>{what}: {}.</p>", esc(&states.join(", ")));
            }
        }
        out.push_str("<details><summary>Every edge as a table</summary><table class=\"sort\"><thead><tr><th scope=\"col\">Transition</th><th scope=\"col\">From</th><th scope=\"col\">To</th><th scope=\"col\">Times travelled</th></tr></thead><tbody>");
        for edge in &graph.edges {
            let _ = write!(
                out,
                "<tr{}><th scope=\"row\"><code>{}</code></th><td>{}</td><td>{}</td><td class=\"n\">{}{}</td></tr>",
                if edge.travelled == 0 {
                    " class=\"flag\""
                } else {
                    ""
                },
                esc(&edge.transition),
                esc(&edge.from),
                esc(&edge.to),
                edge.travelled,
                if edge.travelled == 0 { " (never)" } else { "" }
            );
        }
        out.push_str("</tbody></table></details>");
    }
    out.push_str("</section>\n");
}

fn composition(out: &mut String, report: &Report) {
    out.push_str("<section id=\"composition\"><h2>Composition map</h2>");
    let Some(map) = &report.composition else {
        out.push_str("<p class=\"none\">The store has no composition.</p></section>\n");
        return;
    };
    let _ = write!(
        out,
        "<p>Application <strong>{}</strong>, composition {}. {}</p>",
        esc(&map.application),
        map.id.as_deref().map(id).unwrap_or_default(),
        match map.acceptance {
            "accepted" => format!(
                "<span class=\"good\">Accepted</span> by a person at a terminal ({}); the store records no name.",
                esc(&when(map.accepted_at))
            ),
            "not accepted" => "<span class=\"bad\">NOT ACCEPTED</span>: nobody has accepted a composition in this store.".to_owned(),
            _ => format!(
                "<span class=\"bad\">DIFFERS from the accepted one</span>, which is {}.",
                map.accepted.as_deref().map(id).unwrap_or_default()
            ),
        }
    );
    if !map.needs_change.is_empty() {
        out.push_str("<p><span class=\"bad\">The latest check ran with other needs</span> than a person accepted:</p><ul>");
        for line in &map.needs_change {
            let _ = write!(out, "<li>{}</li>", esc(line));
        }
        out.push_str("</ul>");
    }
    out.push_str("<h3>What each component needs</h3><ul>");
    for line in &map.needs {
        let _ = write!(out, "<li>{}</li>", esc(line));
    }
    out.push_str("</ul><h3>What is bound to each port</h3>");
    out.push_str("<div class=\"scroll\"><table><caption>Each component, the ports it requires, what is bound to each, and the recorded calls through it</caption><thead><tr>");
    for heading in [
        "Component",
        "Port",
        "Bound to",
        "Crate",
        "Mode",
        "Dispatch, lifecycle, threads",
        "Applied",
        "Denied",
        "Rejected",
        "Unknown",
    ] {
        let _ = write!(out, "<th scope=\"col\">{heading}</th>");
    }
    out.push_str("</tr></thead><tbody>");
    for component in &map.components {
        let name = format!(
            "<th scope=\"row\"{}><code>{}</code>{}<br /><span class=\"soft\">{} transitions</span></th>",
            if component.ports.len() > 1 {
                format!(" rowspan=\"{}\"", component.ports.len())
            } else {
                String::new()
            },
            esc(&component.id),
            if component.stateful {
                " <span class=\"soft\">stateful</span>"
            } else {
                ""
            },
            component.transitions.len()
        );
        if component.ports.is_empty() {
            let _ = write!(
                out,
                "<tr>{name}<td colspan=\"9\" class=\"none\">requires no port</td></tr>"
            );
        }
        for (index, port) in component.ports.iter().enumerate() {
            let unbound = port.implementation.is_none();
            let _ = write!(
                out,
                "<tr{}>{}<td><code>{}</code></td><td>{}</td><td>{}</td><td>{}</td><td>{}</td>",
                if unbound { " class=\"flag\"" } else { "" },
                if index == 0 { name.as_str() } else { "" },
                esc(&port.port),
                port.implementation.as_deref().map_or_else(
                    || "<span class=\"tag\">unbound</span>".to_owned(),
                    |implementation| format!("<code>{}</code>", esc(implementation))
                ),
                match (&port.crate_name, &port.crate_version) {
                    (Some(name), Some(version)) => format!(
                        "{} {} {}",
                        esc(name),
                        esc(version),
                        badge(report, &port.findings)
                            .chain(badge(
                                report,
                                if index == 0 { &component.findings } else { &[] }
                            ))
                            .collect::<Vec<_>>()
                            .join(" ")
                    ),
                    _ => String::new(),
                },
                esc(port.mode.as_deref().unwrap_or_default()),
                esc(&[&port.dispatch, &port.lifecycle, &port.thread_safety]
                    .into_iter()
                    .flatten()
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")),
            );
            for count in [port.applied, port.denied, port.rejected, port.unknown] {
                let _ = write!(out, "<td class=\"n\">{count}</td>");
            }
            out.push_str("</tr>");
        }
    }
    out.push_str("</tbody></table></div>");
    if !map.guards.is_empty() {
        out.push_str("<details><summary>Guards</summary><p>A guarded transition runs only while another component is in certain states.</p><ul>");
        for guard in &map.guards {
            let _ = write!(out, "<li><code>{}</code></li>", esc(guard));
        }
        out.push_str("</ul></details>");
    }
    out.push_str("<h3>Outside the monitor</h3>");
    for (what, places) in [
        ("Accepted by a person", &map.outside_accepted),
        ("Declared in Velocity.toml", &map.outside_declared),
    ] {
        match places {
            None => {
                let _ = write!(out, "<p>{what}: {ABSENT}.</p>");
            }
            Some(places) if places.is_empty() => {
                let _ = write!(out, "<p>{what}: no place.</p>");
            }
            Some(places) => {
                let _ = write!(out, "<p>{what}:</p><ul>");
                for place in places {
                    let _ = write!(
                        out,
                        "<li><code>{}</code>: {}</li>",
                        esc(&place.path),
                        esc(&place.reason)
                    );
                }
                out.push_str("</ul>");
            }
        }
    }
    out.push_str("</section>\n");
}

fn value(value: Option<&Shown>) -> String {
    let Some(value) = value else {
        return String::new();
    };
    let cut = if value.cut > 0 {
        format!(
            " <span class=\"tag\">cut: {} more characters</span>",
            value.cut
        )
    } else {
        String::new()
    };
    if value.hashed {
        format!(
            "<span class=\"tag\">hash only</span> <code>{}</code>",
            esc(&value.text)
        )
    } else if value.text.chars().count() > 160 {
        format!(
            "<details><summary>{} characters{cut}</summary><pre>{}</pre></details>",
            value.text.chars().count(),
            esc(&value.text)
        )
    } else {
        format!("<code>{}</code>{cut}", esc(&value.text))
    }
}

fn step_table(out: &mut String, steps: &[Step], timed: bool) {
    out.push_str("<div class=\"scroll\"><table><thead><tr><th scope=\"col\">#</th>");
    if timed {
        out.push_str("<th scope=\"col\">When</th>");
    }
    for heading in [
        "Transition",
        "On",
        "Approval",
        "Outcome",
        "State",
        "In",
        "Out",
    ] {
        let _ = write!(out, "<th scope=\"col\">{heading}</th>");
    }
    out.push_str("</tr></thead><tbody>");
    for step in steps {
        let _ = write!(
            out,
            "<tr{}><td class=\"n\">{}</td>",
            if step.outcome == "applied" {
                ""
            } else {
                " class=\"flag\""
            },
            step.sequence.map(|n| n.to_string()).unwrap_or_default()
        );
        if timed {
            let _ = write!(out, "<td>{}</td>", esc(&when(step.at)));
        }
        let on = match (&step.component, &step.port) {
            (Some(component), Some(port)) => format!(
                "<code>{}.{}</code>{}",
                esc(component),
                esc(port),
                match (&step.implementation, &step.mode) {
                    (Some(implementation), Some(mode)) => format!(
                        "<br /><span class=\"soft\">{} {}</span>",
                        esc(implementation),
                        esc(mode)
                    ),
                    (Some(implementation), None) =>
                        format!("<br /><span class=\"soft\">{}</span>", esc(implementation)),
                    _ => String::new(),
                }
            ),
            _ => String::new(),
        };
        let others: String = step
            .other
            .iter()
            .map(|line| format!("<br /><code>{}</code>", esc(line)))
            .collect();
        let _ = write!(
            out,
            "<th scope=\"row\"><code>{}</code>{}</th><td>{on}</td><td>{}</td><td><strong>{}</strong>{}{others}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
            esc(&step.transition),
            step.capability
                .as_deref()
                .map(|capability| format!(
                    "<br /><span class=\"soft\">capability {}</span>",
                    esc(capability)
                ))
                .unwrap_or_default(),
            or_dash(step.approval.as_deref()),
            match step.outcome {
                "applied" => "applied",
                "denied" => "DENIED",
                "rejected" => "REJECTED",
                "unknown" => "UNKNOWN",
                "interrupted" => "INTERRUPTED",
                _ => "not read",
            },
            step.detail
                .as_deref()
                .map(|detail| format!(": {}", esc(detail)))
                .unwrap_or_default(),
            match (&step.from, &step.to) {
                (Some(from), Some(to)) => format!("{} to {}", esc(from), esc(to)),
                _ => String::new(),
            },
            value(step.input.as_ref()),
            value(step.output.as_ref()),
        );
    }
    out.push_str("</tbody></table></div>");
}

fn tally(steps: &[Step]) -> String {
    let count = |word: &str| steps.iter().filter(|step| step.outcome == word).count();
    let mut parts = vec![format!("{} applied", count("applied"))];
    for word in ["denied", "rejected", "unknown", "interrupted"] {
        if count(word) > 0 {
            parts.push(format!("{} {word}", count(word)));
        }
    }
    parts.join(", ")
}

fn traces(out: &mut String, report: &Report) {
    out.push_str("<section id=\"traces\"><h2>Traces</h2>");
    if report.tests.is_empty() && report.ledger.is_none() {
        out.push_str(
            "<p class=\"none\">The store has no test result and no ledger.</p></section>\n",
        );
        return;
    }
    out.push_str("<p>Transitions in the order they were recorded. A row that did not settle as applied is marked and its outcome is in capitals. A value the store keeps only as a hash is tagged <span class=\"tag\">hash only</span> and stays one.</p>");
    if !report.tests.is_empty() {
        out.push_str("<h3>By test</h3>");
    }
    for test in &report.tests {
        let _ = write!(
            out,
            "<details><summary><code>{}</code> <span class=\"soft\">{}, {} traces, result {}</span></summary>",
            esc(&test.test),
            match test.passed {
                Some(true) => "passed",
                Some(false) => "FAILED",
                None => "no verdict",
            },
            test.traces.len(),
            esc(&super::short(&test.result))
        );
        for trace in &test.traces {
            let _ = write!(
                out,
                "<details><summary><code>{}</code> <span class=\"soft\">{}; {}; {}</span></summary><p class=\"soft\">Trace {}.</p>",
                esc(&trace.name),
                esc(&trace.kind),
                if trace.text.is_some() {
                    "shown as text".to_owned()
                } else {
                    tally(&trace.steps)
                },
                esc(&trace.baseline),
                id(&trace.id)
            );
            if !trace.steps.is_empty() {
                step_table(out, &trace.steps, false);
            }
            if trace.steps_cut > 0 {
                let _ = write!(
                    out,
                    "<p class=\"cut\">Cut: {} more transitions of this trace are not listed.</p>",
                    trace.steps_cut
                );
            }
            if let Some(text) = &trace.text {
                let _ = write!(out, "<pre>{}</pre>", esc(&text.text));
                if text.cut > 0 {
                    let _ = write!(
                        out,
                        "<p class=\"cut\">Cut: {} more characters of this trace are not shown.</p>",
                        text.cut
                    );
                }
            }
            out.push_str("</details>");
        }
        out.push_str("</details>");
    }
    if let Some(ledger) = &report.ledger {
        let _ = write!(
            out,
            "<h3>The ledger</h3><p>{} records in all. A ledger has no tests, so they are grouped by their order, 25 to a fold, oldest first.</p>",
            ledger.records
        );
        if ledger.cut > 0 {
            let _ = write!(
                out,
                "<p class=\"cut\">Cut: the oldest {} records are counted in the tables above and not listed here. <code>--limit</code> sets how many are.</p>",
                ledger.cut
            );
        }
        for carried in &ledger.carried {
            let _ = write!(
                out,
                "<p>A change of composition or policy was accepted by {} after record #{}: {}</p>",
                or_dash(carried.accepted_by.as_deref()),
                carried.after.unwrap_or_default(),
                or_dash(carried.reason.as_deref())
            );
        }
        for group in ledger.shown.chunks(25) {
            let number = |step: Option<&Step>| step.and_then(|s| s.sequence).unwrap_or_default();
            let _ = write!(
                out,
                "<details><summary>Records #{} to #{} <span class=\"soft\">{}; {} to {}</span></summary>",
                number(group.first()),
                number(group.last()),
                tally(group),
                esc(&when(group.first().and_then(|step| step.at))),
                esc(&when(group.last().and_then(|step| step.at)))
            );
            step_table(out, group, true);
            out.push_str("</details>");
        }
    }
    out.push_str("</section>\n");
}

fn limits(out: &mut String, report: &Report) {
    out.push_str(
        "<section id=\"limits\"><h2>Left out and not held</h2><h3>Left out to bound the page</h3>",
    );
    if report.cuts.is_empty() {
        out.push_str("<p>Nothing: everything the sections read is on the page.</p>");
    } else {
        out.push_str("<p>Each of these is also marked with the word <em>Cut</em> where it would have been.</p><ul>");
        for cut in &report.cuts {
            let _ = write!(out, "<li>{}</li>", esc(cut));
        }
        out.push_str("</ul>");
    }
    out.push_str("<h3>Not in this store</h3>");
    if report.missing.is_empty() {
        out.push_str("<p>Nothing a section asked for was absent.</p>");
    } else {
        out.push_str("<ul>");
        for missing in &report.missing {
            let _ = write!(out, "<li>{}</li>", esc(missing));
        }
        out.push_str("</ul>");
    }
    out.push_str("</section>\n");
}

/// The security gate's findings about one row, in words: how many are open and how many a
/// waiver covers. Each links to the section that has them.
fn badge(report: &Report, ids: &[String]) -> impl Iterator<Item = String> {
    let state = |id: &String| {
        report
            .security
            .iter()
            .flat_map(|security| &security.findings)
            .find(|finding| finding.id == *id)
            .map(|finding| finding.state)
    };
    let waived = ids
        .iter()
        .filter(|id| state(id) == Some(FindingState::Waived))
        .count();
    let open = ids.len() - waived;
    let words = |count: usize, what: &str| {
        (count > 0).then(|| {
            format!(
                "<a class=\"tag\" href=\"#security\">{count} finding{} {what}</a>",
                if count == 1 { "" } else { "s" }
            )
        })
    };
    words(open, "open")
        .into_iter()
        .chain(words(waived, "waived"))
}

fn state_words(state: FindingState) -> &'static str {
    match state {
        FindingState::Open => "<span class=\"bad\">open</span>",
        FindingState::Waived => "waived",
        FindingState::WaiverExpired => "<span class=\"bad\">open: its waiver expired</span>",
    }
}

/// What the security gate stored. Evidence for some technical tasks of the SSDF, and no
/// more: the section says so before it says anything else.
fn security(out: &mut String, report: &Report) {
    let Some(security) = &report.security else {
        return;
    };
    let run = &security.run;
    let yes = |value: bool| {
        if value {
            "yes"
        } else {
            "<span class=\"bad\">NO</span>"
        }
    };
    let _ = write!(
        out,
        "<section id=\"security\"><h2>SSDF evidence</h2><p>What <code>cargo velocity secure</code> stored at its latest run, laid against the practices of NIST SP 800-218, the Secure Software Development Framework, version {}. The framework describes what an organisation does, and much of it is about people, roles and process. This section shows which technical tasks a scanner that ran gives evidence for, and names the practices no tool shows. It is not a statement that anything meets the framework.</p>",
        esc(&run.ssdf)
    );
    out.push_str("<dl class=\"facts\">");
    let mut fact = |name: &str, value: String| {
        let _ = write!(out, "<dt>{name}</dt><dd>{value}</dd>");
    };
    fact(
        "Gate run",
        format!("{} ({})", id(&run.revision), esc(&when(run.at))),
    );
    fact(
        "The gate",
        if run.ok {
            format!(
                "<span class=\"good\">stands</span>: no finding at or above {} is open",
                run.fail_on.word()
            )
        } else {
            format!(
                "<span class=\"bad\">DOES NOT STAND</span>: a finding at or above {} is open",
                run.fail_on.word()
            )
        },
    );
    fact(
        "Every scanner ran",
        if run.complete {
            "yes".into()
        } else {
            "<span class=\"bad\">NO</span>: the run covers less than was asked; the scanners below say which did not run".into()
        },
    );
    fact(
        "[secure] is what a person accepted",
        if run.accepted {
            "yes".into()
        } else {
            format!(
                "{}: {}",
                yes(false),
                esc(&security.secure_change.join("; "))
            )
        },
    );
    fact(
        "Changed since the run",
        match run.stale {
            Some(true) => "<span class=\"bad\">YES</span>: Cargo.lock, a policy or [secure] is not what the run saw".into(),
            Some(false) => "no".into(),
            None => ABSENT.to_owned(),
        },
    );
    if let Some(check) = &run.check {
        fact("Check revision at the run", id(check));
    }
    fact(
        "Accepted tools",
        match &security.accepted_tools {
            None => {
                "nobody has accepted a [secure] table, so only the built-in scanners run".into()
            }
            Some(tools) if tools.is_empty() => "none: only the built-in scanners run".into(),
            Some(tools) => tools
                .iter()
                .map(|tool| format!("<code>{}</code>", esc(tool)))
                .collect::<Vec<_>>()
                .join("<br />"),
        },
    );
    out.push_str("</dl>");

    // The practices.
    let count = |status: &str| {
        security
            .practices
            .iter()
            .filter(|practice| practice.status == status)
            .count()
    };
    let _ = write!(
        out,
        "<h3>Practices</h3><p>Of the {} practices, a scanner that ran gives evidence for tasks of {}; for {} a mapped scanner did not run; {} are organisational: not covered by this or any tool.</p>",
        security.practices.len(),
        count("evidence"),
        count("gap"),
        count("organisational"),
    );
    out.push_str("<div class=\"scroll\"><table><caption>Each practice of the framework and what the run gives for it</caption><thead><tr><th scope=\"col\">Practice</th><th scope=\"col\">Status</th><th scope=\"col\">Tasks with evidence</th><th scope=\"col\">Tasks without</th><th scope=\"col\">From</th></tr></thead><tbody>");
    for practice in &security.practices {
        let _ = write!(
            out,
            "<tr><th scope=\"row\">{} <span class=\"soft\">{}</span></th><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
            esc(&practice.id),
            esc(&practice.title),
            match practice.status.as_str() {
                "evidence" => "evidence for some tasks".to_owned(),
                "gap" => "<span class=\"tag\">gap</span> a mapped scanner did not run".to_owned(),
                "organisational" => "organisational: not covered".to_owned(),
                other => esc(other),
            },
            esc(&practice.tasks.join(", ")),
            esc(&practice.not_covered.join(", ")),
            esc(&practice.from.join(", ")),
        );
    }
    out.push_str("</tbody></table></div>");

    // The scanners.
    out.push_str("<h3>Scanners</h3><div class=\"scroll\"><table><caption>Each scanner of the run. One that did not run shows nothing and is never a pass</caption><thead><tr><th scope=\"col\">Scanner</th><th scope=\"col\">Kind</th><th scope=\"col\">Status</th><th scope=\"col\">Tool</th><th scope=\"col\">SSDF tasks</th><th scope=\"col\">Note</th></tr></thead><tbody>");
    for scanner in &security.scanners {
        let ran = matches!(scanner.status.as_str(), "clean" | "findings");
        let _ = write!(
            out,
            "<tr{}><th scope=\"row\">{}</th><td>{}</td><td>{}{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
            if ran || scanner.why.as_deref() == Some("not_applicable") {
                ""
            } else {
                " class=\"flag\""
            },
            esc(&scanner.id),
            esc(&scanner.kind),
            match scanner.status.as_str() {
                "clean" => "ran: nothing found".to_owned(),
                "findings" => "ran: findings".to_owned(),
                "not_run" => "<span class=\"tag\">DID NOT RUN</span>".to_owned(),
                "error" => "<span class=\"tag\">ERROR</span>".to_owned(),
                other => esc(other),
            },
            scanner
                .why
                .as_deref()
                .map(|why| format!(" ({})", esc(&why.replace('_', " "))))
                .unwrap_or_default(),
            or_dash(scanner.tool.as_deref()),
            esc(&scanner.ssdf.join(", ")),
            esc(scanner.note.as_deref().unwrap_or_default()),
        );
    }
    out.push_str("</tbody></table></div>");

    // The findings.
    let _ = write!(out, "<h3>Findings</h3>");
    if security.findings.is_empty() {
        out.push_str("<p class=\"none\">The run reported no finding.</p>");
    } else {
        let open = security
            .findings
            .iter()
            .filter(|finding| {
                finding.state != FindingState::Waived && finding.severity >= run.fail_on
            })
            .count();
        let _ = write!(
            out,
            "<p>{} findings, most severe first; {} at or above {} and not waived. A finding's id stays the same while lines move and a dependency's version changes.</p>",
            security.findings.len(),
            open,
            run.fail_on.word()
        );
        out.push_str("<div class=\"scroll\"><table class=\"sort\"><caption>Each finding of the latest run</caption><thead><tr><th scope=\"col\">Severity</th><th scope=\"col\">State</th><th scope=\"col\">Scanner and rule</th><th scope=\"col\">About</th><th scope=\"col\">What</th><th scope=\"col\">First seen</th><th scope=\"col\">Id</th></tr></thead><tbody>");
        for finding in &security.findings {
            let failing = finding.state != FindingState::Waived && finding.severity >= run.fail_on;
            let about = match (&finding.at, finding.subject.id.is_empty()) {
                (Some(at), _) => format!("{} <code>{}</code>", esc(&finding.subject.kind), esc(at)),
                (None, true) => esc(&finding.subject.kind),
                (None, false) => format!(
                    "{} <code>{}</code>",
                    esc(&finding.subject.kind),
                    esc(&finding.subject.id)
                ),
            };
            let _ = write!(
                out,
                "<tr{}><td>{}</td><td>{}</td><td>{} <code>{}</code></td><td>{}</td><td><strong>{}</strong><br />{}<br /><span class=\"soft\">Repair: {}</span></td><td>{}</td><td><code>{}</code></td></tr>",
                if failing { " class=\"flag\"" } else { "" },
                finding.severity.word(),
                state_words(finding.state),
                esc(&finding.scanner),
                esc(&finding.rule),
                about,
                esc(&finding.title),
                esc(&finding.message),
                esc(&finding.repair),
                esc(&when(Some(finding.first_seen))),
                esc(&finding.id),
            );
        }
        out.push_str("</tbody></table></div>");
    }

    // The waivers, each with every value its ref held.
    out.push_str("<h3>Waivers</h3>");
    if security.waivers.is_empty() {
        out.push_str("<p class=\"none\">The store holds no waiver.</p>");
    } else {
        let _ = write!(
            out,
            "<p>A waiver is a person's recorded decision that a finding is acceptable, for a reason, until a time. It is recorded with <code>cargo velocity waive</code> at a terminal and nowhere else. States are told as of {}.</p>",
            esc(&when(Some(run.as_of)))
        );
        for waiver in &security.waivers {
            let _ = write!(
                out,
                "<details open=\"open\"><summary><code>{}</code> {}: {} {} <code>{}</code> <span class=\"soft\">{}</span></summary><dl class=\"facts\"><dt>By</dt><dd>{}</dd><dt>Reason</dt><dd>{}</dd><dt>Until</dt><dd>{}</dd><dt>About</dt><dd>{} <code>{}</code>{}</dd>{}</dl>",
                esc(&waiver.finding),
                match waiver.state {
                    "standing" => "standing".to_owned(),
                    other => format!("<span class=\"tag\">{}</span>", esc(&other.to_uppercase())),
                },
                waiver.snapshot.severity.word(),
                esc(&waiver.snapshot.scanner),
                esc(&waiver.snapshot.rule),
                esc(&waiver.snapshot.title),
                esc(&waiver.by),
                if waiver.reason.is_empty() {
                    "<span class=\"none\">none given</span>".to_owned()
                } else {
                    esc(&waiver.reason)
                },
                waiver
                    .valid_thru
                    .map_or_else(|| "it is revoked".to_owned(), |end| esc(&when(Some(end)))),
                esc(&waiver.snapshot.subject.kind),
                esc(&waiver.snapshot.subject.id),
                waiver
                    .snapshot
                    .version
                    .as_deref()
                    .map(|version| format!(" at version {}", esc(version)))
                    .unwrap_or_default(),
                waiver
                    .why
                    .as_deref()
                    .map(|why| format!("<dt>No longer covers it</dt><dd>{}</dd>", esc(why)))
                    .unwrap_or_default(),
            );
            out.push_str("<table><caption>Every value this waiver has held, oldest first</caption><thead><tr><th scope=\"col\">When</th><th scope=\"col\">What</th><th scope=\"col\">By</th><th scope=\"col\">Reason</th><th scope=\"col\">Until</th><th scope=\"col\">Object</th></tr></thead><tbody>");
            for event in &waiver.history {
                let _ = write!(
                    out,
                    "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                    esc(&when(Some(event.at))),
                    event.action.replace('_', " "),
                    esc(&event.by),
                    esc(&event.reason),
                    event
                        .valid_thru
                        .map_or_else(|| "no end".to_owned(), |end| esc(&when(Some(end)))),
                    id(&event.object),
                );
            }
            out.push_str("</tbody></table></details>");
        }
    }

    if !security.dependencies.is_empty() {
        out.push_str("<h3>Dependencies with a finding or a waiver</h3><ul>");
        for dependency in &security.dependencies {
            let _ = write!(
                out,
                "<li><code>{}</code>{}: {}</li>",
                esc(&dependency.name),
                dependency
                    .version
                    .as_deref()
                    .map(|version| format!(" {}", esc(version)))
                    .unwrap_or_default(),
                dependency
                    .findings
                    .iter()
                    .map(|finding| format!("<code>{}</code>", esc(finding)))
                    .collect::<Vec<_>>()
                    .join(", "),
            );
        }
        out.push_str("</ul>");
    }

    // What the run kept.
    out.push_str("<h3>Kept with the run</h3><dl class=\"facts\">");
    let evidence = &security.evidence;
    let mut fact = |name: &str, value: String| {
        let _ = write!(out, "<dt>{name}</dt><dd>{value}</dd>");
    };
    fact(
        "Bill of materials",
        evidence.sbom.as_deref().map_or_else(
            || "<span class=\"none\">none: the sbom scanner did not run</span>".to_owned(),
            id,
        ),
    );
    fact(
        "Surface inventory",
        evidence.surface.as_deref().map_or_else(
            || "<span class=\"none\">none: no composition was selected</span>".to_owned(),
            |surface| format!("the composition {}", id(surface)),
        ),
    );
    fact(
        "Binaries",
        if evidence.binaries.is_empty() {
            "<span class=\"none\">none named</span>".to_owned()
        } else {
            evidence
                .binaries
                .iter()
                .map(|binary| {
                    format!(
                        "<code>{}</code> {} {}",
                        esc(&binary.path),
                        binary
                            .sha256
                            .as_deref()
                            .map_or_else(|| "<span class=\"tag\">MISSING</span>".to_owned(), id),
                        if binary.auditable {
                            "carries its dependency list"
                        } else {
                            "carries no dependency list"
                        }
                    )
                })
                .collect::<Vec<_>>()
                .join("<br />")
        },
    );
    fact(
        "Files using unsafe",
        if evidence.unsafe_code.is_empty() {
            "none outside test code, among the files the scanner read".to_owned()
        } else {
            format!(
                "{} <span class=\"soft\">(a count of uses, not a measure of safety)</span>",
                evidence
                    .unsafe_code
                    .iter()
                    .map(|(file, uses)| format!("<code>{}</code> {uses}", esc(file)))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        },
    );
    fact(
        "Bindings that do cryptography",
        if evidence.crypto.is_empty() {
            "<span class=\"none\">none named by a binding</span>".to_owned()
        } else {
            evidence
                .crypto
                .iter()
                .map(|line| esc(line))
                .collect::<Vec<_>>()
                .join("<br />")
        },
    );
    if !security.tool_suppressed.is_empty() {
        fact(
            "Silenced in a tool's own way",
            format!(
                "{} <span class=\"soft\">(an ignore comment or entry is not a waiver)</span>",
                security
                    .tool_suppressed
                    .iter()
                    .map(|line| esc(line))
                    .collect::<Vec<_>>()
                    .join("<br />")
            ),
        );
    }
    out.push_str("</dl>");

    // The runs.
    let _ = write!(
        out,
        "<h3>Gate runs</h3><p>{} of {} stored runs, oldest first. A run that found what the one before it found is the same object and is not a new entry.</p><div class=\"scroll\"><table><caption>Each stored run of the gate</caption><thead><tr><th scope=\"col\">When</th><th scope=\"col\">Run</th><th scope=\"col\">Stands</th><th scope=\"col\">Every scanner ran</th><th scope=\"col\">Open at the threshold</th><th scope=\"col\">Waived</th></tr></thead><tbody>",
        security.runs.len(),
        security.runs_total
    );
    for row in &security.runs {
        let _ = write!(
            out,
            "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td class=\"n\">{}</td><td class=\"n\">{}</td></tr>",
            esc(&when(Some(row.at))),
            id(&row.revision),
            yes(row.ok),
            yes(row.complete),
            row.open,
            row.waived
        );
    }
    out.push_str("</tbody></table></div></section>\n");
}
