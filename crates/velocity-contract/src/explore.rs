//! Universal safety checks over the finite graph of applied transitions.
//! The product of a state and one history bit suffices for each prerequisite.
// file-kw: model checker reachability breadth first safety property invariant
use crate::Contract;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, VecDeque};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Assertion {
    /// Before each use, a prerequisite must have occurred since the last invalidation.
    Requires {
        transition: String,
        prerequisite: String,
        #[serde(default)]
        invalidated_by: Vec<String>,
    },
    ForbidState {
        state: String,
    },
    NoDeadEnds,
    /// Every reachable state has some path to a declared terminal.
    CanFinish,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Step {
    pub from: String,
    pub transition: String,
    pub to: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Verified,
    Violated,
    Bounded,
    Vacuous,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Exploration {
    pub verdict: Verdict,
    pub depth_limit: Option<usize>,
    pub visited: usize,
    pub edges_checked: usize,
    pub max_depth: usize,
    /// Empty witness means the initial state itself violates the assertion.
    pub counterexample: Option<Vec<Step>>,
    pub reason: Option<String>,
}

impl Assertion {
    pub fn validate(&self, c: &Contract) -> Result<(), String> {
        match self {
            Self::Requires {
                transition,
                prerequisite,
                invalidated_by,
            } => {
                for name in [transition, prerequisite].into_iter().chain(invalidated_by) {
                    if !c.rules.iter().any(|r| r.transition == *name) {
                        return Err(format!("unknown transition {name}"));
                    }
                }
                if invalidated_by.contains(prerequisite) {
                    return Err("a prerequisite cannot invalidate itself".into());
                }
                if invalidated_by.iter().collect::<BTreeSet<_>>().len() != invalidated_by.len() {
                    return Err("duplicate invalidator".into());
                }
            }
            Self::ForbidState { state } if !c.states.contains(state) => {
                return Err(format!("unknown state {state}"));
            }
            Self::CanFinish if c.terminal.is_empty() => {
                return Err("can_finish requires a terminal state".into());
            }
            _ => (),
        }
        Ok(())
    }
}

struct Node<'a> {
    state: &'a str,
    valid: bool,
    depth: usize,
    parent: Option<(usize, &'a str)>,
}

fn witness(nodes: &[Node<'_>], mut i: usize) -> Vec<Step> {
    let mut path = Vec::new();
    while let Some((parent, transition)) = nodes[i].parent {
        path.push(Step {
            from: nodes[parent].state.into(),
            transition: transition.into(),
            to: nodes[i].state.into(),
        });
        i = parent;
    }
    path.reverse();
    path
}

impl Contract {
    /// Breadth-first search with predecessor links. The first violation of a
    /// given assertion has minimum applied-transition length, including loops.
    pub fn explore(
        &self,
        assertion: &Assertion,
        limit: Option<usize>,
    ) -> Result<Exploration, String> {
        self.validate(
            &self
                .rules
                .iter()
                .map(|r| r.transition.clone())
                .collect::<Vec<_>>(),
        )?;
        self.explore_graph(assertion, limit)
    }

    /// The search itself, over a graph that may give one transition several targets, as the
    /// joint graph of several components does.
    pub(crate) fn explore_graph(
        &self,
        assertion: &Assertion,
        limit: Option<usize>,
    ) -> Result<Exploration, String> {
        assertion.validate(self)?;
        let cannot_finish = if matches!(assertion, Assertion::CanFinish) {
            self.analyze().cannot_finish
        } else {
            vec![]
        };
        let mut nodes = vec![Node {
            state: self.initial.as_str(),
            valid: false,
            depth: 0,
            parent: None,
        }];
        let mut seen = BTreeSet::from([(self.initial.as_str(), false)]);
        let mut queue = VecDeque::from([0]);
        let mut result = Exploration {
            verdict: Verdict::Verified,
            depth_limit: limit,
            visited: 0,
            edges_checked: 0,
            max_depth: 0,
            counterexample: None,
            reason: None,
        };
        let leaving = self.leaving();
        let mut truncated = false;
        let mut exercised = !matches!(assertion, Assertion::Requires { .. });
        'search: while let Some(i) = queue.pop_front() {
            let Node {
                state,
                valid,
                depth,
                ..
            } = nodes[i];
            result.visited += 1;
            result.max_depth = depth;
            let mut outgoing = leaving.get(state).into_iter().flatten().peekable();
            let violation = match assertion {
                Assertion::ForbidState { state: forbidden } if state == forbidden => {
                    Some(format!("forbidden state {state} is reachable"))
                }
                Assertion::NoDeadEnds
                    if outgoing.peek().is_none() && !self.terminal.iter().any(|s| s == state) =>
                {
                    Some(format!(
                        "{state} has no outgoing transition and is not terminal"
                    ))
                }
                Assertion::CanFinish if cannot_finish.iter().any(|s| s == state) => {
                    Some(format!("{state} has no path to a terminal"))
                }
                _ => None,
            };
            if let Some(reason) = violation {
                result.reason = Some(reason);
                result.counterexample = Some(witness(&nodes, i));
                break;
            }
            for edge in outgoing {
                let mut next_valid = valid;
                let mut violation = None;
                if let Assertion::Requires {
                    transition,
                    prerequisite,
                    invalidated_by,
                } = assertion
                {
                    // Check the obligation before applying this edge's effects.
                    if edge.transition == *transition && !valid {
                        violation = Some(format!("{transition} requires a current {prerequisite}"));
                    }
                    if edge.transition == *prerequisite {
                        next_valid = true
                    }
                    if invalidated_by.contains(&edge.transition) {
                        next_valid = false
                    }
                }
                let key = (edge.to.as_str(), next_valid);
                if limit == Some(depth) {
                    // Even an edge to an already visited state may violate a prerequisite.
                    truncated |= violation.is_some()
                        || !seen.contains(&key)
                        || matches!(assertion,Assertion::Requires{transition,..} if *transition==edge.transition && !exercised);
                    continue;
                }
                result.edges_checked += 1;
                if matches!(assertion,Assertion::Requires{transition,..} if *transition==edge.transition)
                {
                    exercised = true
                }
                if let Some(reason) = violation {
                    let mut steps = witness(&nodes, i);
                    steps.push(Step {
                        from: state.into(),
                        transition: edge.transition.clone(),
                        to: edge.to.clone(),
                    });
                    result.reason = Some(reason);
                    result.counterexample = Some(steps);
                    result.max_depth = depth + 1;
                    break 'search;
                }
                if seen.insert(key) {
                    queue.push_back(nodes.len());
                    nodes.push(Node {
                        state: key.0,
                        valid: next_valid,
                        depth: depth + 1,
                        parent: Some((i, &edge.transition)),
                    });
                }
            }
        }
        result.verdict = if result.counterexample.is_some() {
            Verdict::Violated
        } else if truncated {
            result.reason = Some("depth limit left obligations unexplored".into());
            Verdict::Bounded
        } else if !exercised {
            result.reason = Some("required transition is unreachable".into());
            Verdict::Vacuous
        } else {
            Verdict::Verified
        };
        Ok(result)
    }
}
