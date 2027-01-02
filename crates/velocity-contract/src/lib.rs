//! Deterministic finite state contracts shared by the monitor and graph tooling, and the policy
//! files the monitor and the macros both read.
// file-kw: state machine fsm transition table reachability
mod explore;
mod guard;
pub mod policy;
pub use explore::{Assertion, Exploration, Step, Verdict};
pub use guard::{Guard, GuardOn, Machine, Product, WhileIn, groups, validate as validate_guards};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

pub trait State: Sized {
    fn name(&self) -> &'static str;
    fn contract(rules: Vec<Rule>) -> Contract;
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub transition: String,
    pub from: Vec<String>,
    pub to: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Contract {
    pub states: Vec<String>,
    pub initial: String,
    #[serde(default)]
    pub terminal: Vec<String>,
    pub rules: Vec<Rule>,
}

#[derive(Debug, Serialize)]
pub struct Analysis {
    /// One shortest sequence of applied transitions to each reachable state.
    pub paths: BTreeMap<String, Vec<String>>,
    pub unreachable: Vec<String>,
    pub dead_ends: Vec<String>,
    /// Empty when no terminal states were specified.
    pub cannot_finish: Vec<String>,
}

fn unique(values: &[String], label: &str) -> Result<(), String> {
    let mut seen = BTreeSet::new();
    for value in values {
        if value.trim().is_empty() || !seen.insert(value) {
            return Err(format!("empty or duplicate {label} {value:?}"));
        }
    }
    Ok(())
}

impl Contract {
    pub fn validate(&self, transitions: &[String]) -> Result<(), String> {
        unique(&self.states, "state")?;
        unique(&self.terminal, "terminal")?;
        unique(transitions, "transition")?;
        let known = |s: &String| {
            if self.states.contains(s) {
                Ok(())
            } else {
                Err(format!("unknown state {s}"))
            }
        };
        known(&self.initial)?;
        for t in &self.terminal {
            known(t)?
        }
        let mut remaining: BTreeSet<_> = transitions.iter().collect();
        for rule in &self.rules {
            if !remaining.remove(&rule.transition) {
                return Err(format!(
                    "unknown or duplicate transition {}",
                    rule.transition
                ));
            }
            if rule.from.is_empty() {
                return Err(format!("{} has no source state", rule.transition));
            }
            unique(&rule.from, "source state")?;
            known(&rule.to)?;
            for from in &rule.from {
                known(from)?;
                if self.terminal.contains(from) {
                    return Err(format!("{} leaves terminal state {from}", rule.transition));
                }
            }
        }
        if !remaining.is_empty() {
            return Err(format!("missing state rules for {remaining:?}"));
        }
        Ok(())
    }

    pub fn target(&self, state: &str, transition: &str) -> Option<&str> {
        self.rules
            .iter()
            .find(|r| r.transition == transition && r.from.iter().any(|s| s == state))
            .map(|r| r.to.as_str())
    }

    /// The rules that leave each state, in the order declared. A joint graph has thousands of
    /// states and a rule for most of them, too many to read them all at each.
    pub(crate) fn leaving(&self) -> BTreeMap<&str, Vec<&Rule>> {
        let mut leaving: BTreeMap<&str, Vec<&Rule>> = BTreeMap::new();
        for rule in &self.rules {
            for from in BTreeSet::from_iter(&rule.from) {
                leaving.entry(from).or_default().push(rule);
            }
        }
        leaving
    }

    /// Reachability in the declared graph, independent of policy and effect outcomes.
    pub fn analyze(&self) -> Analysis {
        let mut paths = BTreeMap::from([(self.initial.clone(), Vec::new())]);
        let mut queue = VecDeque::from([self.initial.clone()]);
        let mut dead_ends = Vec::new();
        let leaving = self.leaving();
        while let Some(state) = queue.pop_front() {
            let mut outgoing = false;
            for rule in leaving.get(state.as_str()).into_iter().flatten() {
                outgoing = true;
                if !paths.contains_key(&rule.to) {
                    let mut path = paths[&state].clone();
                    path.push(rule.transition.clone());
                    paths.insert(rule.to.clone(), path);
                    queue.push_back(rule.to.clone());
                }
            }
            if !outgoing && !self.terminal.contains(&state) {
                dead_ends.push(state)
            }
        }
        let mut arriving: BTreeMap<&str, Vec<&Rule>> = BTreeMap::new();
        for rule in &self.rules {
            arriving.entry(&rule.to).or_default().push(rule);
        }
        let mut finish: BTreeSet<_> = self.terminal.iter().collect();
        let mut queue: VecDeque<_> = finish.iter().copied().collect();
        while let Some(to) = queue.pop_front() {
            for r in arriving.get(to.as_str()).into_iter().flatten() {
                for from in &r.from {
                    if finish.insert(from) {
                        queue.push_back(from)
                    }
                }
            }
        }
        let cannot_finish = paths
            .keys()
            .filter(|s| !self.terminal.is_empty() && !finish.contains(*s))
            .cloned()
            .collect();
        let unreachable = self
            .states
            .iter()
            .filter(|s| !paths.contains_key(*s))
            .cloned()
            .collect();
        Analysis {
            paths,
            unreachable,
            dead_ends,
            cannot_finish,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn model() -> Contract {
        let edge = |id: &str, a: &str, b: &str| Rule {
            transition: id.into(),
            from: vec![a.into()],
            to: b.into(),
        };
        Contract {
            states: ["A", "B", "C", "D", "E"].map(String::from).into(),
            initial: "A".into(),
            terminal: vec!["C".into()],
            rules: vec![
                edge("go", "A", "B"),
                edge("done", "B", "C"),
                edge("fail", "A", "D"),
            ],
        }
    }
    #[test]
    fn shortest_paths_and_stuck_states() {
        let mut c = model();
        let graph = c.analyze();
        assert_eq!(graph.paths["C"], ["go", "done"]);
        assert_eq!(graph.unreachable, ["E"]);
        assert_eq!(graph.dead_ends, ["D"]);
        assert_eq!(graph.cannot_finish, ["D"]);
        c.rules[2].from.push("D".into());
        assert_eq!(c.analyze().cannot_finish, ["D"]);
        assert!(c.analyze().dead_ends.is_empty());
    }
    #[test]
    fn reject_incomplete_ambiguous_and_invalid_rules() {
        let mut c = model();
        let ids = ["go", "done", "fail"].map(String::from);
        c.validate(&ids).unwrap();
        assert!(c.validate(&ids[..2]).is_err());
        c.rules[0].from.push("C".into());
        assert!(c.validate(&ids).is_err());
        c.rules[0].from = vec!["A".into(), "A".into()];
        assert!(c.validate(&ids).is_err());
        c.rules[0].from = vec!["unknown".into()];
        assert!(c.validate(&ids).is_err());
        c.rules.remove(0);
        assert!(c.validate(&ids).is_err());
    }
}
