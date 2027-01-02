// file-kw: model checking explore states counterexample depth command

use crate::{CompositionDescriptor, DEFAULT_CONFIG, VelocityConfig, load_config, option};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use velocity_core::{Assertion, Exploration, Machine, Product, Verdict};

const SCOPE: &str = "Declared applied transitions per component, and across the components an invariant or a guard names together. Excludes policy, budgets, values and external effects.";

/// The most joint states walked for one group of components. Past it a finding is `Bounded`.
const JOINT_LIMIT: usize = 20_000;

/// An invariant names one component, or several to be checked together under the composition's
/// guards: `components = ["Turn", "Files"]`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Invariant {
    id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    component: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    components: Vec<String>,
    pub assertion: Assertion,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Finding {
    pub component: String,
    pub assertion: Assertion,
    #[serde(flatten)]
    pub result: Exploration,
}
pub type Findings = BTreeMap<String, Finding>;

/// What the guards of a composition do to one group of components they connect.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GuardFinding {
    pub components: Vec<String>,
    pub guards: Vec<String>,
    /// Whether the components can reach a joint state none of them can leave.
    pub stuck: Exploration,
    /// Guarded transitions that no reachable joint state allows.
    pub never_allowed: Vec<String>,
}

impl GuardFinding {
    pub fn ok(&self) -> bool {
        self.stuck.verdict != Verdict::Violated && self.never_allowed.is_empty()
    }
}

/// The joint graph of `named` and every component guards connect them to, with its name.
fn joint(
    composition: &CompositionDescriptor,
    named: &[String],
) -> Result<(String, Product), String> {
    let machines = composition.machines();
    let mut members: Vec<&str> = Vec::new();
    for name in named {
        if !machines.iter().any(|machine| machine.id == *name) {
            return Err(format!("no component {name}"));
        }
        if members.contains(&name.as_str()) {
            return Err(format!("component {name} is named twice"));
        }
        members.push(name);
    }
    let groups = velocity_core::guard_groups(&composition.guards, &machines);
    for group in &groups {
        if group.iter().any(|id| members.contains(&id.as_str())) {
            for id in group {
                if !members.contains(&id.as_str()) {
                    members.push(id);
                }
            }
        }
    }
    let machines: Vec<Machine> = machines
        .iter()
        .filter(|machine| members.contains(&machine.id.as_str()))
        .cloned()
        .collect();
    let name = machines
        .iter()
        .map(|machine| machine.id.as_str())
        .collect::<Vec<_>>()
        .join(" + ");
    // A guard that touches none of these machines covers none of their transitions, so passing
    // every guard is the same as passing theirs.
    let product = Product::of(&machines, &composition.guards, JOINT_LIMIT);
    Ok((name, product))
}

pub fn evaluate(
    config: &VelocityConfig,
    composition: &CompositionDescriptor,
    depth: Option<usize>,
) -> Result<Findings, String> {
    let mut findings = Findings::new();
    for inv in &config.invariants {
        let id = &inv.id;
        if id.trim().is_empty() || findings.contains_key(id) {
            return Err(format!("empty or duplicate invariant id {id:?}"));
        }
        let (component, result) = match (inv.component.is_empty(), inv.components.is_empty()) {
            (false, true) => {
                let contract = composition
                    .components
                    .iter()
                    .find(|c| c.id == inv.component)
                    .and_then(|c| c.contract.as_ref())
                    .ok_or_else(|| {
                        format!("{id}: missing component contract for {}", inv.component)
                    })?;
                (
                    inv.component.clone(),
                    contract.explore(&inv.assertion, depth),
                )
            }
            (true, false) => {
                let (name, product) =
                    joint(composition, &inv.components).map_err(|e| format!("{id}: {e}"))?;
                (name, product.explore(&inv.assertion, depth))
            }
            _ => {
                return Err(format!(
                    "{id}: name one `component`, or several as `components = [..]`, not both"
                ));
            }
        };
        findings.insert(
            id.clone(),
            Finding {
                component,
                assertion: inv.assertion.clone(),
                result: result.map_err(|e| format!("{id}: {e}"))?,
            },
        );
    }
    Ok(findings)
}

/// Checks each group of components the guards connect, whether or not an invariant names it:
/// a guard that can never be met, or two that wait on each other, is a mistake in the wiring.
pub fn guards(composition: &CompositionDescriptor) -> Result<Vec<GuardFinding>, String> {
    let machines = composition.machines();
    velocity_core::guard_groups(&composition.guards, &machines)
        .into_iter()
        .map(|components| {
            let (_, product) = joint(composition, &components)?;
            Ok(GuardFinding {
                guards: composition
                    .guards
                    .iter()
                    .filter(|guard| {
                        machines.iter().any(|machine| {
                            components.contains(&machine.id)
                                && machine
                                    .transitions
                                    .iter()
                                    .any(|id| guard.covers(id, &machine.id))
                        })
                    })
                    .map(ToString::to_string)
                    .collect(),
                stuck: product.explore(&Assertion::NoDeadEnds, None)?,
                never_allowed: product.never_allowed,
                components,
            })
        })
        .collect()
}

pub fn describe_guards(finding: &GuardFinding) -> Vec<String> {
    let group = finding.components.join(" + ");
    let mut lines = Vec::new();
    if finding.stuck.verdict == Verdict::Violated {
        let mut line = format!("{group}: the guards leave a joint state nothing can leave");
        if let Some(path) = &finding.stuck.counterexample {
            match path.first() {
                Some(first) => line.push_str(&format!(" — {}", first.from)),
                None => line.push_str(" — the initial state"),
            }
            for step in path {
                line.push_str(&format!(" --{}--> {}", step.transition, step.to))
            }
        }
        lines.push(line);
    }
    if !finding.never_allowed.is_empty() {
        lines.push(format!(
            "{group}: no reachable state allows {} under {}",
            finding.never_allowed.join(", "),
            finding.guards.join("; ")
        ));
    }
    if finding.stuck.verdict == Verdict::Bounded {
        lines.push(format!(
            "{group}: these guards join more joint states than are walked, and the first {} have no mistake. Whether one further on is stuck is not known, and this fails nothing. To have it settled, join fewer components with guards, or give them fewer states",
            finding.stuck.visited
        ));
    }
    lines
}

pub fn verified(results: &Findings) -> bool {
    results
        .values()
        .all(|f| f.result.verdict == Verdict::Verified)
}

pub fn describe(id: &str, f: &Finding) -> String {
    let mut line = format!(
        "{} / {id} {:?} ({} visited, {} edges, depth {})",
        f.component, f.result.verdict, f.result.visited, f.result.edges_checked, f.result.max_depth
    );
    if let Some(reason) = &f.result.reason {
        line.push_str(&format!(" — {reason}"))
    }
    if let Some(path) = &f.result.counterexample {
        if let Some(first) = path.first() {
            line.push_str(&format!(" — {}", first.from))
        } else {
            line.push_str(" — initial state")
        }
        for step in path {
            line.push_str(&format!(" --{}--> {}", step.transition, step.to))
        }
    }
    line
}

pub fn run(command: &str, args: &[String]) -> Result<i32, String> {
    if args.iter().any(|a| {
        a != "--json"
            && !a.starts_with("--config=")
            && !(command != "invariants" && a.starts_with("--depth="))
    }) {
        return Err("expected --config=<file>, --json or exploration --depth=N".into());
    }
    let depth = option(args, "depth")
        .map(str::parse::<usize>)
        .transpose()
        .map_err(|e| e.to_string())?;
    let config = load_config(option(args, "config").unwrap_or(DEFAULT_CONFIG));
    let composition = config.composition()?;
    composition.validate()?;
    let mut results = evaluate(&config, &composition, depth)?;
    let guards = guards(&composition)?;
    let json = args.iter().any(|a| a == "--json");
    if command == "invariants" {
        if json {
            println!("{}", serde_json::to_string(&config.invariants).unwrap())
        } else {
            for inv in config.invariants {
                let component = match inv.components.is_empty() {
                    true => inv.component,
                    false => inv.components.join(" + "),
                };
                println!("{} / {} {:?}", component, inv.id, inv.assertion)
            }
        }
        return Ok(0);
    }
    let (status, code) = if results.is_empty() && guards.is_empty() {
        ("no_invariants", 2)
    } else if results
        .values()
        .any(|f| f.result.verdict == Verdict::Violated)
        || guards.iter().any(|finding| !finding.ok())
    {
        ("violated", 1)
    } else if verified(&results)
        && guards
            .iter()
            .all(|finding| finding.stuck.verdict == Verdict::Verified)
    {
        ("verified", 0)
    } else {
        ("inconclusive", 2)
    };
    if command == "counterexample" {
        results.retain(|_, f| f.result.verdict != Verdict::Verified)
    }
    if json {
        println!(
            "{}",
            serde_json::json!({"scope":SCOPE,"status":status,"ok":code==0,"results":results,"guards":guards})
        )
    } else {
        println!("{status} — {SCOPE}");
        for (id, f) in results {
            println!("{}", describe(&id, &f))
        }
        for finding in &guards {
            let lines = describe_guards(finding);
            if lines.is_empty() && command != "counterexample" {
                println!(
                    "{} guards hold ({} joint states visited)",
                    finding.components.join(" + "),
                    finding.stuck.visited
                )
            }
            for line in lines {
                println!("{line}")
            }
        }
    }
    Ok(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_walk_cut_short_fails_nothing_and_says_what_it_leaves_open() {
        let finding = |verdict: &str| -> GuardFinding {
            serde_json::from_value(serde_json::json!({
                "components": ["A", "B"],
                "guards": ["go while A in [Ready]"],
                "stuck": {
                    "verdict": verdict, "depth_limit": null, "visited": 20000,
                    "edges_checked": 1, "max_depth": 1, "counterexample": null, "reason": null
                },
                "never_allowed": []
            }))
            .unwrap()
        };
        let cut = finding("bounded");
        assert!(cut.ok());
        let said = describe_guards(&cut).join("\n");
        assert!(said.contains("the first 20000 have no mistake"), "{said}");
        assert!(said.contains("is not known"), "{said}");
        assert_eq!(describe_guards(&finding("verified")), Vec::<String>::new());
        assert!(!finding("violated").ok());
    }
}
