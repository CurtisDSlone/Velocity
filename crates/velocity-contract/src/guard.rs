//! Guards between components, and the joint graph they make.
//!
//! A state contract belongs to one component. A guard says that a transition may run only
//! while another component is in one of the states it names. The monitor enforces it; the
//! product built here is what lets the combined behaviour be checked before anything runs.
// file-kw: model checker deadlock precondition product automaton cross component
use crate::{Assertion, Contract, Exploration, Rule, Step, Verdict};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// What a guard is on: one transition, or every transition of one component.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GuardOn {
    Transition(String),
    Component(String),
}

/// One way a guard is met: `component` is in one of `states`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WhileIn {
    pub component: String,
    pub states: Vec<String>,
}

/// A transition may run only while another component is in certain states. One alternative
/// holding is enough. A transition under several guards needs all of them.
///
/// ```ignore
/// Guard::on(files::READ)
///     .while_in("Turn", ["Cleared"])
///     .or_while_in("Recipe", ["Ready", "Attempted"])
/// ```
///
/// A guard only reads the other component's state. It does not move it, so it cannot count:
/// "once per clearance" is not something a guard says.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Guard {
    pub on: GuardOn,
    pub alternatives: Vec<WhileIn>,
}

impl Guard {
    /// A guard on one transition, by its ID.
    pub fn on(transition: &str) -> Self {
        Self {
            on: GuardOn::Transition(transition.to_owned()),
            alternatives: Vec::new(),
        }
    }

    /// A guard on every transition of a component, including ones added later.
    pub fn on_component(component: &str) -> Self {
        Self {
            on: GuardOn::Component(component.to_owned()),
            alternatives: Vec::new(),
        }
    }

    /// Met while `component` is in one of `states`.
    pub fn while_in<const N: usize>(mut self, component: &str, states: [&str; N]) -> Self {
        self.alternatives.push(WhileIn {
            component: component.to_owned(),
            states: states.iter().map(|state| state.to_string()).collect(),
        });
        self
    }

    /// Another way to meet it. The same as [`Guard::while_in`], named for how it reads.
    pub fn or_while_in<const N: usize>(self, component: &str, states: [&str; N]) -> Self {
        self.while_in(component, states)
    }

    /// Whether this guard is on `transition`, which `component` owns.
    pub fn covers(&self, transition: &str, component: &str) -> bool {
        match &self.on {
            GuardOn::Transition(id) => id == transition,
            GuardOn::Component(id) => id == component,
        }
    }

    /// Whether it is met when each component is in the state `state_of` gives. A component
    /// whose state is not known meets nothing.
    pub fn met<'a>(&self, state_of: impl Fn(&str) -> Option<&'a str>) -> bool {
        self.alternatives.iter().any(|way| {
            state_of(&way.component).is_some_and(|state| way.states.iter().any(|s| s == state))
        })
    }

    /// What the components a guard names are in, for a denial: `Turn is Stopped, Recipe is Idle`.
    pub fn found<'a>(&self, state_of: impl Fn(&str) -> Option<&'a str>) -> String {
        let mut named: Vec<&str> = Vec::new();
        for way in &self.alternatives {
            if !named.contains(&way.component.as_str()) {
                named.push(&way.component);
            }
        }
        let found: Vec<String> = named
            .into_iter()
            .map(|component| match state_of(component) {
                Some(state) => format!("{component} is {state}"),
                None => format!("{component} is not known"),
            })
            .collect();
        found.join(", ")
    }
}

impl std::fmt::Display for Guard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.on {
            GuardOn::Transition(id) => write!(f, "{id}")?,
            GuardOn::Component(id) => write!(f, "every transition of {id}")?,
        }
        for (index, way) in self.alternatives.iter().enumerate() {
            let word = if index == 0 { "while" } else { "or" };
            write!(
                f,
                " {word} {} in [{}]",
                way.component,
                way.states.join(", ")
            )?;
        }
        Ok(())
    }
}

/// One component, as much of it as a joint graph needs.
#[derive(Clone, Debug)]
pub struct Machine {
    pub id: String,
    /// Absent for a stateless component, which counts as a machine with one state.
    pub contract: Option<Contract>,
    pub transitions: Vec<String>,
    /// Transitions that run in any state and change none.
    pub reads: Vec<String>,
}

/// Checks guards against the components they connect. The error names the first thing wrong.
pub fn validate(guards: &[Guard], machines: &[Machine]) -> Result<(), String> {
    let machine = |id: &str| machines.iter().find(|machine| machine.id == id);
    for (index, guard) in guards.iter().enumerate() {
        let owners: Vec<&Machine> = match &guard.on {
            GuardOn::Component(id) => match machine(id) {
                Some(owner) => vec![owner],
                None => return Err(format!("guard on unknown component {id}")),
            },
            GuardOn::Transition(id) => {
                let owners: Vec<&Machine> = machines
                    .iter()
                    .filter(|machine| machine.transitions.contains(id))
                    .collect();
                if owners.is_empty() {
                    return Err(format!("guard on {id}, which no component declares"));
                }
                owners
            }
        };
        if guard.alternatives.is_empty() {
            return Err(format!(
                "guard `{guard}` names no state, so it is never met"
            ));
        }
        for (position, way) in guard.alternatives.iter().enumerate() {
            let Some(named) = machine(&way.component) else {
                return Err(format!(
                    "guard `{guard}` names unknown component {}",
                    way.component
                ));
            };
            let Some(contract) = &named.contract else {
                return Err(format!(
                    "guard `{guard}` names {}, which has no state contract",
                    way.component
                ));
            };
            if owners.iter().any(|owner| owner.id == way.component) {
                return Err(format!(
                    "guard `{guard}` names the component its transition belongs to: that is what `from` is for"
                ));
            }
            if way.states.is_empty() {
                return Err(format!(
                    "guard `{guard}` lists no state of {}",
                    way.component
                ));
            }
            let mut seen = BTreeSet::new();
            for state in &way.states {
                if !contract.states.contains(state) {
                    return Err(format!(
                        "guard `{guard}` names {state}, which is not a state of {}",
                        way.component
                    ));
                }
                if !seen.insert(state) {
                    return Err(format!("guard `{guard}` lists {state} twice"));
                }
            }
            if guard.alternatives[..position].contains(way) {
                return Err(format!("guard `{guard}` lists one alternative twice"));
            }
        }
        if guards[..index].contains(guard) {
            return Err(format!("guard `{guard}` is declared twice"));
        }
    }
    Ok(())
}

/// The components guards connect, as groups: each guarded component with those its guards name,
/// and any group that shares a member with it.
pub fn groups(guards: &[Guard], machines: &[Machine]) -> Vec<Vec<String>> {
    let mut groups: Vec<BTreeSet<String>> = Vec::new();
    for guard in guards {
        let mut linked: BTreeSet<String> = guard
            .alternatives
            .iter()
            .map(|way| way.component.clone())
            .collect();
        for machine in machines {
            if machine
                .transitions
                .iter()
                .any(|id| guard.covers(id, &machine.id))
                || guard.on == GuardOn::Component(machine.id.clone())
            {
                linked.insert(machine.id.clone());
            }
        }
        let (joined, apart): (Vec<_>, Vec<_>) = groups
            .into_iter()
            .partition(|group| !group.is_disjoint(&linked));
        for group in joined {
            linked.extend(group);
        }
        groups = apart;
        groups.push(linked);
    }
    let mut groups: Vec<Vec<String>> = groups
        .into_iter()
        .map(|group| group.into_iter().collect())
        .collect();
    groups.sort();
    groups
}

/// The joint graph of several components under their guards. A joint state is one state per
/// stateful component, and one step is one transition on one component, taken only if its own
/// contract and every guard on it allow. That is how the monitor works: one step at a time.
#[derive(Clone, Debug)]
pub struct Product {
    /// Every allowed step. A step that changes no state, such as a read or a transition of a
    /// stateless component, goes from a joint state to itself.
    pub graph: Contract,
    /// Guarded transitions that are allowed in no reachable joint state. Empty when the graph
    /// was cut off: one not seen yet may be allowed further on.
    pub never_allowed: Vec<String>,
    /// Set when the graph was cut off at the limit on joint states, so a finding about it is
    /// about part of it.
    pub cut_off: bool,
    pub edges: usize,
    /// Joint states with a step to one past the limit. Where that leads is not known.
    open: BTreeSet<String>,
    /// Transitions of these machines that no step walked takes, when the graph was cut off.
    unseen: Vec<String>,
}

/// A joint state's name: `Turn=Cleared, Recipe=Idle`, in the order the machines were given.
fn joint_name(stateful: &[(&Machine, &Contract)], state: &[usize]) -> String {
    let parts: Vec<String> = stateful
        .iter()
        .zip(state)
        .map(|((machine, contract), index)| format!("{}={}", machine.id, contract.states[*index]))
        .collect();
    match parts.is_empty() {
        true => "-".to_owned(),
        false => parts.join(", "),
    }
}

impl Product {
    /// Walks the joint graph of `machines` from their initial states, stopping at `limit` joint
    /// states.
    pub fn of(machines: &[Machine], guards: &[Guard], limit: usize) -> Self {
        let stateful: Vec<(&Machine, &Contract)> = machines
            .iter()
            .filter_map(|machine| Some((machine, machine.contract.as_ref()?)))
            .collect();
        let index_of = |contract: &Contract, state: &str| {
            contract
                .states
                .iter()
                .position(|s| s == state)
                .expect("a validated contract names its own states")
        };
        let initial: Vec<usize> = stateful
            .iter()
            .map(|(_, contract)| index_of(contract, &contract.initial))
            .collect();
        let mut names = BTreeMap::from([(initial.clone(), joint_name(&stateful, &initial))]);
        let mut queue = VecDeque::from([initial.clone()]);
        // (transition, target) to the joint states it is taken from.
        let mut steps: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
        let mut allowed: BTreeSet<&str> = BTreeSet::new();
        let mut edges = 0;
        let mut open: BTreeSet<String> = BTreeSet::new();
        while let Some(state) = queue.pop_front() {
            let state_of = |component: &str| {
                let position = stateful.iter().position(|(m, _)| m.id == component)?;
                Some(stateful[position].1.states[state[position]].as_str())
            };
            for machine in machines {
                let position = stateful.iter().position(|(m, _)| m.id == machine.id);
                for transition in &machine.transitions {
                    let mut target = state.clone();
                    if let Some(position) = position
                        && !machine.reads.contains(transition)
                    {
                        let contract = stateful[position].1;
                        let current = &contract.states[state[position]];
                        let Some(to) = contract.target(current, transition) else {
                            continue;
                        };
                        target[position] = index_of(contract, to);
                    }
                    if guards
                        .iter()
                        .any(|guard| guard.covers(transition, &machine.id) && !guard.met(state_of))
                    {
                        continue;
                    }
                    if !names.contains_key(&target) {
                        if names.len() >= limit {
                            open.insert(names[&state].clone());
                            continue;
                        }
                        names.insert(target.clone(), joint_name(&stateful, &target));
                        queue.push_back(target.clone());
                    }
                    edges += 1;
                    allowed.insert(transition);
                    steps
                        .entry((transition.clone(), names[&target].clone()))
                        .or_default()
                        .push(names[&state].clone());
                }
            }
        }
        let unseen: Vec<String> = machines
            .iter()
            .flat_map(|machine| &machine.transitions)
            .filter(|id| !open.is_empty() && !allowed.contains(id.as_str()))
            .cloned()
            .collect();
        // A joint state is terminal when every stateful component is in a terminal of its own.
        let terminal = names
            .iter()
            .filter(|(state, _)| {
                !stateful.is_empty()
                    && stateful
                        .iter()
                        .zip(state.iter())
                        .all(|((_, contract), index)| {
                            contract.terminal.contains(&contract.states[*index])
                        })
            })
            .map(|(_, name)| name.clone())
            .collect();
        let mut never_allowed: Vec<String> = machines
            .iter()
            .flat_map(|machine| {
                machine
                    .transitions
                    .iter()
                    .filter(|id| guards.iter().any(|guard| guard.covers(id, &machine.id)))
            })
            .filter(|id| !allowed.contains(id.as_str()))
            .filter(|_| open.is_empty())
            .cloned()
            .collect();
        never_allowed.sort();
        never_allowed.dedup();
        Self {
            graph: Contract {
                states: names.values().cloned().collect(),
                initial: names[&initial].clone(),
                terminal,
                rules: steps
                    .into_iter()
                    .map(|((transition, to), from)| Rule {
                        transition,
                        from,
                        to,
                    })
                    .collect(),
            },
            never_allowed,
            cut_off: !open.is_empty(),
            edges,
            open,
            unseen,
        }
    }

    /// The graph without the steps that change no state. A joint state with no way out of it
    /// here is stuck, even if a read could still run there. One with a step past the limit is
    /// not: it counts as an end, since nothing found here can speak against it.
    fn moves(&self) -> Contract {
        let mut moves = self.graph.clone();
        for state in &self.open {
            if !moves.terminal.contains(state) {
                moves.terminal.push(state.clone());
            }
        }
        for rule in &mut moves.rules {
            rule.from.retain(|from| *from != rule.to);
        }
        moves.rules.retain(|rule| !rule.from.is_empty());
        moves
    }

    /// Checks an assertion over the joint graph.
    ///
    /// `no_dead_ends` says no joint state is stuck: not terminal for every component, with no
    /// step that changes a state. `requires` may name transitions of different components.
    /// `forbid_state` takes states that must never hold together, as `Turn=Cleared, Recipe=Ready`,
    /// naming as many of the components as it cares about.
    pub fn explore(
        &self,
        assertion: &Assertion,
        depth: Option<usize>,
    ) -> Result<Exploration, String> {
        let mut result = match assertion {
            Assertion::NoDeadEnds | Assertion::CanFinish => {
                self.moves().explore_graph(assertion, depth)?
            }
            Assertion::Requires { .. } if self.unseen.is_empty() => {
                self.graph.explore_graph(assertion, depth)?
            }
            // One that may run past the limit is known, and taken from nowhere walked.
            Assertion::Requires { .. } => {
                let mut graph = self.graph.clone();
                graph.rules.extend(self.unseen.iter().map(|id| Rule {
                    transition: id.clone(),
                    from: Vec::new(),
                    to: graph.initial.clone(),
                }));
                graph.explore_graph(assertion, depth)?
            }
            Assertion::ForbidState { state } => self.together(state)?,
        };
        if self.cut_off && matches!(result.verdict, Verdict::Verified | Verdict::Vacuous) {
            result.verdict = Verdict::Bounded;
            result.reason = Some("the joint graph was cut off at its limit on states".into());
        }
        Ok(result)
    }

    // kw: mutual exclusion race reachable state pair
    /// Whether the states named ever hold together, with a shortest path to where they do.
    fn together(&self, wanted: &str) -> Result<Exploration, String> {
        let wanted: Vec<&str> = wanted.split(',').map(str::trim).collect();
        for part in &wanted {
            if !self
                .graph
                .states
                .iter()
                .chain([&self.graph.initial])
                .any(|joint| joint.split(", ").any(|held| held == *part))
            {
                let known = part.split_once('=').is_some_and(|(component, _)| {
                    self.graph.initial.split(", ").any(|held| {
                        held.split_once('=')
                            .is_some_and(|(name, _)| name == component)
                    })
                });
                if !known {
                    return Err(format!(
                        "{part} names no component of this group: write Component=State"
                    ));
                }
            }
        }
        let analysis = self.graph.analyze();
        let reached = analysis
            .paths
            .iter()
            .filter(|(joint, _)| {
                wanted
                    .iter()
                    .all(|part| joint.split(", ").any(|held| held == *part))
            })
            .min_by_key(|(joint, path)| (path.len(), joint.as_str()));
        let mut result = Exploration {
            verdict: Verdict::Verified,
            depth_limit: None,
            visited: analysis.paths.len(),
            edges_checked: self.edges,
            max_depth: analysis.paths.values().map(Vec::len).max().unwrap_or(0),
            counterexample: None,
            reason: None,
        };
        if let Some((joint, path)) = reached {
            let mut at = self.graph.initial.clone();
            let mut steps = Vec::new();
            for transition in path {
                let to = self
                    .graph
                    .target(&at, transition)
                    .expect("a path follows the graph")
                    .to_owned();
                steps.push(Step {
                    from: at,
                    transition: transition.clone(),
                    to: to.clone(),
                });
                at = to;
            }
            result.verdict = Verdict::Violated;
            result.reason = Some(format!("{joint} is reachable"));
            result.counterexample = Some(steps);
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn machine(id: &str, initial: &str, edges: &[(&str, &[&str], &str)]) -> Machine {
        let mut states: Vec<String> = vec![initial.to_owned()];
        for (_, from, to) in edges {
            for state in from.iter().chain([to]) {
                if !states.iter().any(|s| s == state) {
                    states.push(state.to_string());
                }
            }
        }
        Machine {
            id: id.to_owned(),
            transitions: edges.iter().map(|(id, ..)| id.to_string()).collect(),
            reads: Vec::new(),
            contract: Some(Contract {
                states,
                initial: initial.to_owned(),
                terminal: Vec::new(),
                rules: edges
                    .iter()
                    .map(|(id, from, to)| Rule {
                        transition: id.to_string(),
                        from: from.iter().map(|s| s.to_string()).collect(),
                        to: to.to_string(),
                    })
                    .collect(),
            }),
        }
    }

    fn turn() -> Machine {
        machine(
            "Turn",
            "Idle",
            &[
                ("submit", &["Idle", "Stopped"], "Prompted"),
                ("infer", &["Prompted"], "Replied"),
                ("finish", &["Replied"], "Idle"),
                ("clear", &["Replied"], "Cleared"),
                ("observe", &["Cleared"], "Prompted"),
                ("stop", &["Prompted", "Replied", "Cleared"], "Stopped"),
            ],
        )
    }

    fn recipe() -> Machine {
        machine(
            "Recipe",
            "Idle",
            &[("start", &["Idle"], "Ready"), ("end", &["Ready"], "Idle")],
        )
    }

    fn files() -> Machine {
        Machine {
            id: "Files".into(),
            contract: None,
            transitions: vec!["read".into(), "write".into()],
            reads: Vec::new(),
        }
    }

    fn requires(transition: &str, prerequisite: &str, invalidated_by: &[&str]) -> Assertion {
        Assertion::Requires {
            transition: transition.into(),
            prerequisite: prerequisite.into(),
            invalidated_by: invalidated_by.iter().map(|id| id.to_string()).collect(),
        }
    }

    fn path(found: &Exploration) -> Vec<String> {
        let steps = found.counterexample.as_ref().expect("a counterexample");
        steps.iter().map(|step| step.transition.clone()).collect()
    }

    #[test]
    fn a_guarded_tool_runs_only_after_a_clearance() {
        let machines = [turn(), files()];
        let fresh = requires("read", "clear", &["observe", "stop", "submit"]);

        // With no guard the tool can be the first thing that happens.
        let open = Product::of(&machines, &[], 1000);
        let found = open.explore(&fresh, None).unwrap();
        assert_eq!(found.verdict, Verdict::Violated);
        assert_eq!(path(&found), ["read"]);

        let guards = [Guard::on_component("Files").while_in("Turn", ["Cleared"])];
        validate(&guards, &machines).unwrap();
        assert_eq!(groups(&guards, &machines), [["Files", "Turn"]]);
        let guarded = Product::of(&machines, &guards, 1000);
        assert_eq!(
            guarded.explore(&fresh, None).unwrap().verdict,
            Verdict::Verified
        );
        assert_eq!(
            guarded
                .explore(&Assertion::NoDeadEnds, None)
                .unwrap()
                .verdict,
            Verdict::Verified
        );
        assert!(guarded.never_allowed.is_empty());
        assert_eq!(guarded.graph.states.len(), 5);

        // A guard reads and does not count: the tool may run twice on one clearance.
        let once = requires("read", "clear", &["read", "observe", "stop", "submit"]);
        let found = guarded.explore(&once, None).unwrap();
        assert_eq!(found.verdict, Verdict::Violated);
        assert_eq!(path(&found), ["submit", "infer", "clear", "read", "read"]);
    }

    #[test]
    fn two_guards_that_wait_on_each_other_leave_the_start_stuck() {
        let machines = [turn(), recipe()];
        let guards = [
            Guard::on("submit").while_in("Recipe", ["Ready"]),
            Guard::on("start").while_in("Turn", ["Prompted"]),
        ];
        validate(&guards, &machines).unwrap();
        let product = Product::of(&machines, &guards, 1000);
        let found = product.explore(&Assertion::NoDeadEnds, None).unwrap();
        assert_eq!(found.verdict, Verdict::Violated);
        assert_eq!(found.counterexample, Some(Vec::new()));
        assert_eq!(product.never_allowed, ["start", "submit"]);
        // Each machine alone has no dead end.
        for machine in &machines {
            let alone = machine.contract.as_ref().unwrap();
            let found = alone.explore(&Assertion::NoDeadEnds, None).unwrap();
            assert_eq!(found.verdict, Verdict::Verified);
        }
    }

    #[test]
    fn states_that_must_not_hold_together_are_found_or_ruled_out() {
        let machines = [turn(), recipe()];
        let both = Assertion::ForbidState {
            state: "Turn=Prompted, Recipe=Ready".into(),
        };
        let exclusive = [
            Guard::on("start").while_in("Turn", ["Idle", "Stopped"]),
            Guard::on("submit").while_in("Recipe", ["Idle"]),
        ];
        let product = Product::of(&machines, &exclusive, 1000);
        assert_eq!(
            product.explore(&both, None).unwrap().verdict,
            Verdict::Verified
        );

        // Without the guard on `submit`, a turn can start while a recipe runs.
        let product = Product::of(&machines, &exclusive[..1], 1000);
        let found = product.explore(&both, None).unwrap();
        assert_eq!(found.verdict, Verdict::Violated);
        assert_eq!(path(&found), ["start", "submit"]);
        assert_eq!(
            found.reason.as_deref(),
            Some("Turn=Prompted, Recipe=Ready is reachable")
        );

        let unknown = Assertion::ForbidState {
            state: "Nobody=Home".into(),
        };
        assert!(product.explore(&unknown, None).is_err());
        // A graph cut off at its limit verifies nothing outright.
        let small = Product::of(&machines, &exclusive, 2);
        assert!(small.cut_off);
        assert_eq!(
            small.explore(&both, None).unwrap().verdict,
            Verdict::Bounded
        );
    }

    /// Four machines of two states each, joined by a guard that always allows: 16 joint states,
    /// and one of them is final.
    fn apart() -> ([Machine; 4], [Guard; 3]) {
        let one = |id: &str, go: &str| {
            let mut machine = machine(id, "Ready", &[(go, &["Ready"], "Done")]);
            machine.contract.as_mut().unwrap().terminal = vec!["Done".into()];
            machine
        };
        let any = |go: &str| Guard::on(go).while_in("A", ["Ready", "Done"]);
        (
            [
                one("A", "go.a"),
                one("B", "go.b"),
                one("C", "go.c"),
                one("D", "go.d"),
            ],
            [any("go.b"), any("go.c"), any("go.d")],
        )
    }

    #[test]
    fn what_lies_past_the_limit_is_left_open_and_not_called_a_mistake() {
        let (machines, guards) = apart();
        validate(&guards, &machines).unwrap();
        let verdict = |limit: usize, assertion: &Assertion| {
            let product = Product::of(&machines, &guards, limit);
            assert_eq!(product.cut_off, limit < 16);
            assert!(product.never_allowed.is_empty(), "{limit}");
            product.explore(assertion, None).unwrap().verdict
        };
        let last = requires("go.d", "go.a", &[]);
        for whole in [Assertion::NoDeadEnds, Assertion::CanFinish] {
            assert_eq!(verdict(16, &whole), Verdict::Verified);
            // Wherever the walk stops, nothing here is stuck.
            for limit in 1..16 {
                assert_eq!(verdict(limit, &whole), Verdict::Bounded, "{limit}");
            }
        }
        // Not reached is not the same as cannot run.
        assert_eq!(verdict(1, &last), Verdict::Bounded);
    }

    #[test]
    fn a_mistake_the_walk_reaches_before_its_limit_is_still_one() {
        let (mut machines, guards) = apart();
        // `A` can also go where neither it nor any other can move.
        let contract = machines[0].contract.as_mut().unwrap();
        contract.states.push("Lost".into());
        contract.rules.push(Rule {
            transition: "lose".into(),
            from: vec!["Ready".into()],
            to: "Lost".into(),
        });
        machines[0].transitions.push("lose".into());
        let product = Product::of(&machines, &guards, 8);
        assert!(product.cut_off);
        let found = product.explore(&Assertion::NoDeadEnds, None).unwrap();
        assert_eq!(found.verdict, Verdict::Violated);
        assert_eq!(path(&found), ["lose"]);
    }

    #[test]
    fn a_guard_that_could_never_be_met_is_refused_when_it_is_declared() {
        let machines = [turn(), recipe(), files()];
        let refused = |guard: Guard, says: &str| {
            let error = validate(&[guard], &machines).unwrap_err();
            assert!(error.contains(says), "{error}");
        };
        refused(
            Guard::on("nope").while_in("Turn", ["Idle"]),
            "no component declares",
        );
        refused(
            Guard::on_component("Nope").while_in("Turn", ["Idle"]),
            "unknown component",
        );
        refused(Guard::on("read"), "names no state");
        refused(
            Guard::on("read").while_in("Nope", ["Idle"]),
            "unknown component Nope",
        );
        refused(
            Guard::on("start").while_in("Files", ["Idle"]),
            "no state contract",
        );
        refused(
            Guard::on("read").while_in("Turn", ["Cleard"]),
            "not a state of Turn",
        );
        refused(
            Guard::on("submit").while_in("Turn", ["Idle"]),
            "what `from` is for",
        );
        refused(
            Guard::on("read").while_in("Turn", ["Idle", "Idle"]),
            "twice",
        );
        refused(
            Guard::on("read")
                .while_in("Turn", ["Idle"])
                .or_while_in("Turn", ["Idle"]),
            "one alternative twice",
        );
        let same = Guard::on("read").while_in("Turn", ["Idle"]);
        assert!(
            validate(&[same.clone(), same], &machines)
                .unwrap_err()
                .contains("declared twice")
        );

        let guard = Guard::on("read")
            .while_in("Turn", ["Cleared"])
            .or_while_in("Recipe", ["Ready"]);
        assert_eq!(
            guard.to_string(),
            "read while Turn in [Cleared] or Recipe in [Ready]"
        );
        let state_of = |component: &str| (component == "Turn").then_some("Stopped");
        assert!(!guard.met(state_of));
        assert_eq!(
            guard.found(state_of),
            "Turn is Stopped, Recipe is not known"
        );
    }
}
