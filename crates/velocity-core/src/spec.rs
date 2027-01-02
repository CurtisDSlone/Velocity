//! Specs: what a component is meant to do, written down before its code or beside it.
//!
//! A spec is a YAML file, one per component, and `app.yaml` for the rules between them. It is
//! optional, and `check` never reads one. What it says about states, order, guards, approvals
//! and limits uses the same contract types the application declares, so a spec can be explored
//! before any code exists and compared with the composition once it does. `intent` and `does`
//! are words for whoever writes the code; nothing compares them.
// file-kw: specification design requirements yaml simulation
use crate::{
    Assertion, CompositionDescriptor, Contract, Guard, GuardOn, Machine, Policy, Product, Rule,
    Verdict, WhileIn,
};
use serde::de::{DeserializeOwned, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// The file that holds the rules between components, without its extension.
pub const APP: &str = "app";

/// The most joint states walked for a set of specs. Past it a finding is about part of them.
const JOINT_LIMIT: usize = 20_000;

/// A YAML mapping in the order written. A key given twice is an error, not the last one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entries<T>(pub Vec<(String, T)>);

impl<T> Default for Entries<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Entries<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Walk<T>(std::marker::PhantomData<T>);
        impl<'de, T: Deserialize<'de>> Visitor<'de> for Walk<T> {
            type Value = Entries<T>;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a mapping")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut entries: Vec<(String, T)> = Vec::new();
                while let Some(key) = map.next_key::<String>()? {
                    if entries.iter().any(|(known, _)| *known == key) {
                        return Err(serde::de::Error::custom(format!("{key} is given twice")));
                    }
                    entries.push((key, map.next_value()?));
                }
                Ok(Entries(entries))
            }
        }
        deserializer.deserialize_map(Walk(std::marker::PhantomData))
    }
}

/// One component's spec: `velocity/specs/<name>.yaml`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComponentSpec {
    pub name: String,
    /// What the component is for. Compared with nothing.
    pub intent: String,
    #[serde(default)]
    pub ports: Vec<String>,
    /// Absent for a component that keeps no state.
    pub states: Option<States>,
    pub transitions: Entries<TransitionSpec>,
    #[serde(default)]
    pub always: Vec<Assertion>,
    #[serde(default)]
    pub examples: Vec<Example>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct States {
    pub initial: String,
    #[serde(default)]
    pub terminal: Vec<String>,
    #[serde(default)]
    pub others: Vec<String>,
}

impl States {
    fn all(&self) -> Vec<String> {
        let mut all = vec![self.initial.clone()];
        for state in self.others.iter().chain(&self.terminal) {
            // A component may start in a state it also ends in. Any other repeat is a mistake,
            // which the contract finds.
            if *state != self.initial || self.others.contains(state) {
                all.push(state.clone());
            }
        }
        all
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TransitionSpec {
    #[serde(default)]
    pub from: Vec<String>,
    pub to: Option<String>,
    /// It only reads: it runs in any state and changes none.
    #[serde(default)]
    pub reads: bool,
    /// What it does and when it refuses. Compared with nothing.
    pub does: Option<String>,
    /// The approval its policy must ask for; `none` for a policy that must ask for none.
    /// Left out, the policy's approval is not compared.
    pub approval: Option<String>,
    /// The call limit its policy must set. Left out, it is not compared.
    pub limit: Option<u64>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Applied,
    Denied,
    Rejected,
}

impl Outcome {
    pub fn word(self) -> &'static str {
        match self {
            Self::Applied => "applied",
            Self::Denied => "denied",
            Self::Rejected => "rejected",
        }
    }
}

/// A series of calls from a fresh start, and how the monitor settles each.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Example {
    pub name: String,
    pub steps: Vec<Entries<Outcome>>,
}

impl Example {
    /// The steps as pairs. A spec that loaded has one call in each.
    pub fn calls(&self) -> impl Iterator<Item = (&str, Outcome)> {
        self.steps
            .iter()
            .flat_map(|step| step.0.iter().map(|(id, outcome)| (id.as_str(), *outcome)))
    }
}

/// The rules between components: `velocity/specs/app.yaml`.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppSpec {
    pub intent: Option<String>,
    #[serde(default)]
    pub guards: Vec<GuardSpec>,
    /// Rules over several components: a `requires` whose transitions belong to different ones, or
    /// a `forbid_state` of states that must never hold together.
    #[serde(default)]
    pub always: Vec<Assertion>,
    #[serde(default)]
    pub examples: Vec<Example>,
}

/// `{on: mail.send.v1, while: {Task: [Verified]}}`. `on_component` guards every transition of
/// a component; each entry of `or_while` is another way to meet the guard.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GuardSpec {
    pub on: Option<String>,
    pub on_component: Option<String>,
    #[serde(rename = "while")]
    pub while_in: Entries<Vec<String>>,
    #[serde(default)]
    pub or_while: Vec<Entries<Vec<String>>>,
}

impl GuardSpec {
    fn guard(&self) -> Result<Guard, String> {
        let on = match (&self.on, &self.on_component) {
            (Some(id), None) => GuardOn::Transition(id.clone()),
            (None, Some(id)) => GuardOn::Component(id.clone()),
            _ => return Err("a guard has either `on` or `on_component`".into()),
        };
        let mut alternatives = Vec::new();
        for way in std::iter::once(&self.while_in).chain(&self.or_while) {
            let [(component, states)] = way.0.as_slice() else {
                return Err(
                    "a guard's `while` names one component. Another way to meet it goes under \
                     `or_while`; a second condition that must hold too is a second guard"
                        .into(),
                );
            };
            alternatives.push(WhileIn {
                component: component.clone(),
                states: states.clone(),
            });
        }
        Ok(Guard { on, alternatives })
    }
}

fn parse<T: DeserializeOwned>(source: &str) -> Result<T, String> {
    serde_yaml::from_str(source).map_err(|error| error.to_string())
}

/// Something wrong with a spec, or a way the application differs from it.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct Finding {
    /// The spec it is about: a component's name, or `app`.
    pub spec: String,
    pub text: String,
}

/// Every spec of an application, read together.
#[derive(Clone, Debug, Default)]
pub struct Specs {
    pub components: Vec<ComponentSpec>,
    pub app: Option<AppSpec>,
}

/// What reading the specs by themselves shows.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Design {
    /// What must be fixed. Empty for specs that hold together.
    pub problems: Vec<Finding>,
    /// What may be meant and is worth a look.
    pub notes: Vec<Finding>,
    /// Each rule under `always`, each guarded group and each example that was found to hold.
    pub holds: Vec<Finding>,
}

fn sorted(values: &[String]) -> Vec<&str> {
    let mut values: Vec<&str> = values.iter().map(String::as_str).collect();
    values.sort_unstable();
    values.dedup();
    values
}

fn listed(values: &[&str]) -> String {
    match values.is_empty() {
        true => "none".into(),
        false => values.join(", "),
    }
}

fn rule_text(assertion: &Assertion) -> String {
    match assertion {
        Assertion::Requires {
            transition,
            prerequisite,
            invalidated_by,
        } if invalidated_by.is_empty() => format!("{transition} needs {prerequisite} before it"),
        Assertion::Requires {
            transition,
            prerequisite,
            invalidated_by,
        } => format!(
            "{transition} needs {prerequisite} since the last {}",
            invalidated_by.join(" or ")
        ),
        Assertion::ForbidState { state } => format!("{state} is never reached"),
        Assertion::NoDeadEnds => "no dead ends".into(),
        Assertion::CanFinish => "every state can reach an end".into(),
    }
}

fn path_text(path: &[crate::Step]) -> String {
    match path.first() {
        None => "in the first state".into(),
        Some(first) => path.iter().fold(first.from.clone(), |text, step| {
            format!("{text} --{}--> {}", step.transition, step.to)
        }),
    }
}

impl ComponentSpec {
    /// The state contract the spec describes, if it has states.
    pub fn contract(&self) -> Option<Contract> {
        let states = self.states.as_ref()?;
        Some(Contract {
            states: states.all(),
            initial: states.initial.clone(),
            terminal: states.terminal.clone(),
            rules: self
                .transitions
                .0
                .iter()
                .filter(|(_, transition)| !transition.reads)
                .map(|(id, transition)| Rule {
                    transition: id.clone(),
                    from: transition.from.clone(),
                    to: transition.to.clone().unwrap_or_default(),
                })
                .collect(),
        })
    }

    fn ids(&self) -> Vec<String> {
        self.transitions
            .0
            .iter()
            .map(|(id, _)| id.clone())
            .collect()
    }

    fn reads(&self) -> Vec<String> {
        self.transitions
            .0
            .iter()
            .filter(|(_, transition)| transition.reads)
            .map(|(id, _)| id.clone())
            .collect()
    }

    fn machine(&self) -> Machine {
        Machine {
            id: self.name.clone(),
            contract: self.contract(),
            transitions: self.ids(),
            reads: self.reads(),
        }
    }

    /// What is wrong with the shape of the spec. Nothing else can be worked out until it is right.
    fn faults(&self) -> Vec<String> {
        let mut faults = Vec::new();
        if self.transitions.0.is_empty() {
            faults.push("it has no transitions".into());
        }
        if sorted(&self.ports).len() != self.ports.len() {
            faults.push("a port is listed twice".into());
        }
        for (id, transition) in &self.transitions.0 {
            let moves = !transition.from.is_empty() || transition.to.is_some();
            if transition.reads && moves {
                faults.push(format!("{id} reads, so it has no `from` or `to`"));
            } else if self.states.is_none() && moves {
                faults.push(format!(
                    "{id} has `from` or `to`, and the spec has no `states`"
                ));
            } else if self.states.is_some()
                && !transition.reads
                && (transition.from.is_empty() || transition.to.is_none())
            {
                faults.push(format!(
                    "{id} needs `from` and `to`, or `reads: true` when it changes no state"
                ));
            }
            if transition.limit == Some(0) {
                faults.push(format!("{id} has a limit of 0, so it could never run"));
            }
        }
        if faults.is_empty()
            && let Some(contract) = self.contract()
        {
            let moving: Vec<String> = contract
                .rules
                .iter()
                .map(|r| r.transition.clone())
                .collect();
            faults.extend(contract.validate(&moving).err());
        }
        faults
    }
}

impl Specs {
    /// Adds one file, `name` being its file name without the extension. A component's spec
    /// says the same name inside, so a file cannot quietly be about another component.
    pub fn add(&mut self, name: &str, source: &str) -> Result<(), String> {
        if name == APP {
            self.app = Some(parse(source)?);
            return Ok(());
        }
        let spec: ComponentSpec = parse(source)?;
        if spec.name != name {
            return Err(format!(
                "it is the spec of {}, in the file {name}",
                spec.name
            ));
        }
        self.components.push(spec);
        Ok(())
    }

    pub fn component(&self, name: &str) -> Option<&ComponentSpec> {
        self.components.iter().find(|spec| spec.name == name)
    }

    fn owner(&self, transition: &str) -> Option<&ComponentSpec> {
        self.components
            .iter()
            .find(|spec| spec.transitions.0.iter().any(|(id, _)| id == transition))
    }

    pub fn machines(&self) -> Vec<Machine> {
        self.components.iter().map(ComponentSpec::machine).collect()
    }

    /// The guards in `app.yaml`. An error names the first that is written wrong.
    pub fn guards(&self) -> Result<Vec<Guard>, String> {
        self.app
            .iter()
            .flat_map(|app| &app.guards)
            .map(GuardSpec::guard)
            .collect()
    }

    /// Every example, with the spec that gives it.
    pub fn examples(&self) -> impl Iterator<Item = (&str, &Example)> {
        self.components
            .iter()
            .flat_map(|spec| {
                spec.examples
                    .iter()
                    .map(|example| (spec.name.as_str(), example))
            })
            .chain(
                self.app
                    .iter()
                    .flat_map(|app| app.examples.iter().map(|example| (APP, example))),
            )
    }

    /// Reads the specs by themselves: whether they make sense, whether what must always hold
    /// does on every path, and whether each example is what the monitor would do.
    pub fn design(&self) -> Design {
        let mut design = Design::default();
        let find = |list: &mut Vec<Finding>, spec: &str, text: String| {
            list.push(Finding {
                spec: spec.to_owned(),
                text,
            })
        };
        let mut owners: BTreeMap<&str, &str> = BTreeMap::new();
        for spec in &self.components {
            for fault in spec.faults() {
                find(&mut design.problems, &spec.name, fault);
            }
            for (id, _) in &spec.transitions.0 {
                if let Some(other) = owners.insert(id, &spec.name) {
                    find(
                        &mut design.problems,
                        &spec.name,
                        format!("{id} is also a transition of {other}"),
                    );
                }
            }
        }
        let guards = self.guards().unwrap_or_else(|error| {
            find(&mut design.problems, APP, error);
            Vec::new()
        });
        if !design.problems.is_empty() {
            return design;
        }
        let machines = self.machines();
        if let Err(error) = velocity_contract::validate_guards(&guards, &machines) {
            find(
                &mut design.problems,
                APP,
                format!("{error}. Every component a guard names needs a spec"),
            );
            return design;
        }
        for spec in &self.components {
            let Some(contract) = spec.contract() else {
                if !spec.always.is_empty() {
                    find(
                        &mut design.problems,
                        &spec.name,
                        "`always` needs `states`".into(),
                    );
                }
                continue;
            };
            let found = contract.analyze();
            if !found.unreachable.is_empty() {
                find(
                    &mut design.problems,
                    &spec.name,
                    format!("nothing leads to {}", found.unreachable.join(", ")),
                );
            }
            if !found.dead_ends.is_empty() {
                find(
                    &mut design.notes,
                    &spec.name,
                    format!(
                        "nothing leaves {}. If that is an end, list it under `terminal`",
                        found.dead_ends.join(", ")
                    ),
                );
            }
            if !found.cannot_finish.is_empty() {
                find(
                    &mut design.notes,
                    &spec.name,
                    format!(
                        "no end can be reached from {}",
                        found.cannot_finish.join(", ")
                    ),
                );
            }
            for rule in &spec.always {
                let result = contract.explore(rule, None).map_err(|error| {
                    format!("{error}. A rule over several components goes in app.yaml")
                });
                judge(&mut design, &spec.name, rule, result);
            }
        }
        self.joint(&guards, &machines, &mut design);
        self.walk_examples(&guards, &mut design);
        design
    }

    /// What the guards do to the components they connect, and the rules between components.
    fn joint(&self, guards: &[Guard], machines: &[Machine], design: &mut Design) {
        for group in velocity_contract::groups(guards, machines) {
            let members: Vec<Machine> = machines
                .iter()
                .filter(|machine| group.contains(&machine.id))
                .cloned()
                .collect();
            let product = Product::of(&members, guards, JOINT_LIMIT);
            let name = group.join(" + ");
            let stuck = product.explore(&Assertion::NoDeadEnds, None);
            let text = match &stuck {
                Err(error) => Some(error.clone()),
                Ok(found) if found.verdict == Verdict::Violated => Some(format!(
                    "the guards leave {name} where nothing can move: {}",
                    path_text(found.counterexample.as_deref().unwrap_or_default())
                )),
                _ if !product.never_allowed.is_empty() => Some(format!(
                    "no reachable state of {name} allows {}",
                    product.never_allowed.join(", ")
                )),
                _ => None,
            };
            let spec = APP.to_owned();
            match text {
                Some(text) => design.problems.push(Finding { spec, text }),
                None => design.holds.push(Finding {
                    spec,
                    text: match product.cut_off {
                        false => format!("the guards between {name} can all be met"),
                        true => format!(
                            "the guards between {name} leave nothing stuck in the first {JOINT_LIMIT} joint states; there are more, and those were not walked"
                        ),
                    },
                }),
            }
        }
        for rule in self.app.iter().flat_map(|app| &app.always) {
            let mut named = BTreeSet::new();
            let mut unknown = None;
            match rule {
                Assertion::Requires {
                    transition,
                    prerequisite,
                    invalidated_by,
                } => {
                    for id in [transition, prerequisite].into_iter().chain(invalidated_by) {
                        match self.owner(id) {
                            Some(owner) => {
                                named.insert(owner.name.clone());
                            }
                            None => unknown = Some(format!("no spec has the transition {id}")),
                        }
                    }
                }
                // `Turn=Cleared, Recipe=Ready`: states that must never hold together.
                Assertion::ForbidState { state } => {
                    for part in state.split(',') {
                        let name = part.split('=').next().unwrap_or_default().trim();
                        match self.component(name) {
                            Some(_) => {
                                named.insert(name.to_owned());
                            }
                            None => {
                                unknown = Some(format!(
                                    "{} names no component with a spec. Write it as `Task=Ready, Mailer=Sent`",
                                    part.trim()
                                ))
                            }
                        }
                    }
                }
                Assertion::NoDeadEnds | Assertion::CanFinish => {
                    unknown = Some(
                        "it is about one component, so it goes in that component's spec".into(),
                    )
                }
            }
            let result = match unknown {
                Some(error) => Err(error),
                None => {
                    for group in velocity_contract::groups(guards, machines) {
                        if group.iter().any(|id| named.contains(id)) {
                            named.extend(group);
                        }
                    }
                    let members: Vec<Machine> = machines
                        .iter()
                        .filter(|machine| named.contains(&machine.id))
                        .cloned()
                        .collect();
                    Product::of(&members, guards, JOINT_LIMIT).explore(rule, None)
                }
            };
            judge(design, APP, rule, result);
        }
    }

    /// Walks each example from the first state of every component. `applied` and `rejected`
    /// must be allowed where they happen. `denied` must be refused there, by a state or a
    /// guard, or by the approval or limit the spec gives the transition.
    fn walk_examples(&self, guards: &[Guard], design: &mut Design) {
        for (spec, example) in self.examples() {
            let text = match self.walk(example, guards) {
                Ok(()) => {
                    design.holds.push(Finding {
                        spec: spec.to_owned(),
                        text: format!("example \"{}\"", example.name),
                    });
                    continue;
                }
                Err(error) => format!("example \"{}\": {error}", example.name),
            };
            design.problems.push(Finding {
                spec: spec.to_owned(),
                text,
            });
        }
    }

    fn walk(&self, example: &Example, guards: &[Guard]) -> Result<(), String> {
        if example.steps.is_empty() {
            return Err("it has no steps".into());
        }
        let contracts: BTreeMap<&str, Contract> = self
            .components
            .iter()
            .filter_map(|spec| Some((spec.name.as_str(), spec.contract()?)))
            .collect();
        let mut states: BTreeMap<&str, String> = contracts
            .iter()
            .map(|(name, contract)| (*name, contract.initial.clone()))
            .collect();
        let mut used: BTreeMap<&str, u64> = BTreeMap::new();
        for (index, step) in example.steps.iter().enumerate() {
            let at = index + 1;
            let [(id, outcome)] = step.0.as_slice() else {
                return Err(format!("step {at} is one transition and its outcome"));
            };
            let owner = self
                .owner(id)
                .ok_or_else(|| format!("step {at}: no spec has the transition {id}"))?;
            let name = owner.name.as_str();
            let transition = &owner
                .transitions
                .0
                .iter()
                .find(|(known, _)| known == id)
                .expect("its owner has it")
                .1;
            let count = used.entry(id).or_default();
            let mut target = None;
            let mut refused = None;
            if let Some(contract) = contracts.get(name)
                && !transition.reads
            {
                let now = &states[name];
                target = contract.target(now, id).map(str::to_owned);
                if target.is_none() {
                    refused = Some(format!("{name} is {now}"));
                }
            }
            if let Some(guard) = guards.iter().find(|guard| {
                guard.covers(id, name) && !guard.met(|other| states.get(other).map(String::as_str))
            }) {
                refused = Some(guard.found(|other| states.get(other).map(String::as_str)));
            }
            if transition.limit.is_some_and(|limit| *count >= limit) {
                refused = Some(format!("its limit of {count} is used up"));
            }
            match (outcome, refused) {
                (Outcome::Denied, None) => {
                    // A call with no approval is denied in any state.
                    if transition.approval.as_deref().unwrap_or("none") == "none" {
                        return Err(format!(
                            "step {at}: {id} would not be denied here, because nothing in the specs refuses it"
                        ));
                    }
                }
                (Outcome::Denied, Some(_)) => {}
                (outcome, Some(why)) => {
                    return Err(format!(
                        "step {at}: {id} would be denied, not {}, because {why}",
                        outcome.word()
                    ));
                }
                (outcome, None) => {
                    *count += 1;
                    if let (Outcome::Applied, Some(target)) = (outcome, target) {
                        states.insert(name, target);
                    }
                }
            }
        }
        Ok(())
    }

    /// How the application differs from its specs. Components with no spec are not compared,
    /// and neither are the guards when there is no `app.yaml`.
    pub fn compare(
        &self,
        composition: &CompositionDescriptor,
        policies: &[Policy],
    ) -> Result<Vec<Finding>, String> {
        let mut differences = Vec::new();
        for spec in &self.components {
            let mut differ = |text: String| {
                differences.push(Finding {
                    spec: spec.name.clone(),
                    text,
                })
            };
            let Some(built) = composition.components.iter().find(|c| c.id == spec.name) else {
                differ("it is not in the composition yet".into());
                continue;
            };
            let sets = |what: &str, wanted: &[String], found: &[String]| {
                let (wanted, found) = (sorted(wanted), sorted(found));
                (wanted != found).then(|| {
                    format!(
                        "{what}: the spec has {}, the app has {}",
                        listed(&wanted),
                        listed(&found)
                    )
                })
            };
            sets("ports", &spec.ports, &built.required_ports)
                .into_iter()
                .for_each(&mut differ);
            for (id, _) in &spec.transitions.0 {
                if !built.transitions.contains(id) {
                    differ(format!("{id} is not in the app"));
                }
            }
            for id in &built.transitions {
                if spec.transitions.0.iter().all(|(known, _)| known != id) {
                    differ(format!("{id} is in the app and not in the spec"));
                }
            }
            match (spec.contract(), &built.contract) {
                (None, None) => {}
                (Some(_), None) => {
                    differ("the spec has states and the app's component has none".into())
                }
                (None, Some(_)) => {
                    differ("the app's component has states and the spec has none".into())
                }
                (Some(wanted), Some(found)) => {
                    sets("states", &wanted.states, &found.states)
                        .into_iter()
                        .chain(sets("terminal states", &wanted.terminal, &found.terminal))
                        .for_each(&mut differ);
                    if wanted.initial != found.initial {
                        differ(format!(
                            "first state: the spec has {}, the app has {}",
                            wanted.initial, found.initial
                        ));
                    }
                    for rule in &wanted.rules {
                        let Some(other) =
                            found.rules.iter().find(|r| r.transition == rule.transition)
                        else {
                            if built.reads.contains(&rule.transition) {
                                differ(format!(
                                    "{} changes state in the spec and only reads in the app",
                                    rule.transition
                                ));
                            }
                            continue;
                        };
                        sets(
                            &format!("{} from", rule.transition),
                            &rule.from,
                            &other.from,
                        )
                        .into_iter()
                        .for_each(&mut differ);
                        if rule.to != other.to {
                            differ(format!(
                                "{} to: the spec has {}, the app has {}",
                                rule.transition, rule.to, other.to
                            ));
                        }
                    }
                }
            }
            for (id, transition) in &spec.transitions.0 {
                if !built.transitions.contains(id) {
                    continue;
                }
                if transition.reads && !built.reads.contains(id) {
                    differ(format!("{id} only reads in the spec and not in the app"));
                }
                if spec.states.is_none() && !transition.reads && built.reads.contains(id) {
                    differ(format!("{id} only reads in the app and not in the spec"));
                }
                let policy = policies.iter().find(|policy| policy.transition == *id);
                if let Some(wanted) = &transition.approval {
                    let found = match policy {
                        Some(policy) => policy.required_approval.as_deref().unwrap_or("none"),
                        None => "no policy",
                    };
                    if wanted != found {
                        differ(format!(
                            "{id} approval: the spec has {wanted}, the app has {found}"
                        ));
                    }
                }
                if let Some(wanted) = transition.limit {
                    let found = policy.and_then(|policy| policy.request_limit);
                    if found != Some(wanted) {
                        differ(format!(
                            "{id} limit: the spec has {wanted}, the app has {}",
                            found.map_or("none".into(), |limit| limit.to_string())
                        ));
                    }
                }
            }
        }
        if self.app.is_some() {
            let normal = |guard: &Guard| {
                let mut ways: Vec<String> = guard
                    .alternatives
                    .iter()
                    .map(|way| format!("{} in [{}]", way.component, listed(&sorted(&way.states))))
                    .collect();
                ways.sort();
                let on = match &guard.on {
                    GuardOn::Transition(id) => id.clone(),
                    GuardOn::Component(id) => format!("every transition of {id}"),
                };
                format!("{on} while {}", ways.join(" or "))
            };
            let wanted: BTreeSet<String> = self.guards()?.iter().map(normal).collect();
            let found: BTreeSet<String> = composition.guards.iter().map(normal).collect();
            let mut differ = |text: String| {
                differences.push(Finding {
                    spec: APP.to_owned(),
                    text,
                })
            };
            for guard in wanted.difference(&found) {
                differ(format!("the app has no guard `{guard}`"));
            }
            for guard in found.difference(&wanted) {
                differ(format!(
                    "the guard `{guard}` is in the app and not in the spec"
                ));
            }
        }
        Ok(differences)
    }
}

/// Files the verdict on one rule.
fn judge(
    design: &mut Design,
    spec: &str,
    rule: &Assertion,
    result: Result<crate::Exploration, String>,
) {
    let rule = rule_text(rule);
    let (list, text) = match result {
        Err(error) => (&mut design.problems, format!("\"{rule}\": {error}")),
        Ok(found) => match found.verdict {
            Verdict::Verified => (&mut design.holds, rule),
            Verdict::Violated => (
                &mut design.problems,
                format!(
                    "\"{rule}\" does not hold: {}",
                    path_text(found.counterexample.as_deref().unwrap_or_default())
                ),
            ),
            Verdict::Vacuous | Verdict::Bounded => (
                &mut design.problems,
                format!(
                    "\"{rule}\" was not shown: {}",
                    found.reason.unwrap_or_default()
                ),
            ),
        },
    };
    list.push(Finding {
        spec: spec.to_owned(),
        text,
    });
}
