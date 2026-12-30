//! Generic transition semantics for Velocity: policies, composition descriptors, the local
//! monitor pipeline, its store-backed host, and the verification graph. Nothing here is specific
//! to a protocol; operation details live in the typed input of each transition.

use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
pub use velocity_contract::{
    Assertion, Contract, Exploration, Guard, GuardOn, Machine, Product, Rule, State, Step, Verdict,
    WhileIn, groups as guard_groups,
};
use velocity_store::{Object, ObjectId, ObjectKind, Store, StoreError};

/// The operational conditions under which one transition may run. Code declares what it requests
/// in a `TransitionSpec`; the policy decides whether that request is allowed right now.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Policy {
    pub id: String,
    pub transition: String,
    pub capability: String,
    /// The approval an invocation must carry, if any.
    pub required_approval: Option<String>,
    /// How many requests the monitor lets through in one ledger. `None` is no limit.
    #[serde(default)]
    pub request_limit: Option<u64>,
    /// Keep this transition's input and output values out of behavior traces, which then show
    /// only their hashes. For a transition that handles secrets. Written `trace: hashes`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hashes_only: bool,
    /// The approval is not needed for a call whose input meets every one of these. Empty means
    /// it is always needed. Written `requires.unless`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub approval_unless: Vec<Condition>,
    /// A call whose input meets any one of these is denied, whatever approval it carries.
    /// Written `denies`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub denied_when: Vec<Condition>,
}

impl Policy {
    /// The approval a call with this input must carry, if any. A caller that asks a person
    /// before presenting an approval uses this to know whether to ask.
    pub fn approval_for(&self, input: &serde_json::Value) -> Option<&str> {
        let exempt =
            !self.approval_unless.is_empty() && self.approval_unless.iter().all(|c| c.holds(input));
        self.required_approval.as_deref().filter(|_| !exempt)
    }

    /// The condition that denies a call with this input, if one does.
    pub fn denying(&self, input: &serde_json::Value) -> Option<&Condition> {
        self.denied_when.iter().find(|c| c.denies(input))
    }
}

/// One test of a transition's input, in a policy. `input` is a path into the recorded input:
/// a parameter's name, then object keys and list positions separated by dots, as in
/// `command.0`. Exactly one of the tests is given.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Condition {
    pub input: String,
    /// The value is exactly this.
    #[serde(
        default,
        deserialize_with = "written",
        skip_serializing_if = "Option::is_none"
    )]
    pub equals: Option<serde_json::Value>,
    /// The value is one of these.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub one_of: Option<Vec<serde_json::Value>>,
    /// The value is a string that starts with this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub starts_with: Option<String>,
}

/// A value that was written, `null` included: `equals: null` is a test, not a missing one.
fn written<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<serde_json::Value>, D::Error> {
    serde_json::Value::deserialize(deserializer).map(Some)
}

impl Condition {
    /// The value the path leads to, when the input has one there.
    fn found<'a>(&self, input: &'a serde_json::Value) -> Option<&'a serde_json::Value> {
        self.input.split('.').try_fold(input, |at, part| match at {
            serde_json::Value::Array(items) => items.get(part.parse::<usize>().ok()?),
            other => other.get(part),
        })
    }

    fn matches(&self, found: &serde_json::Value) -> bool {
        if let Some(equals) = &self.equals {
            return found == equals;
        }
        if let Some(one_of) = &self.one_of {
            return one_of.contains(found);
        }
        match (&self.starts_with, found.as_str()) {
            (Some(start), Some(text)) => text.starts_with(start.as_str()),
            _ => false,
        }
    }

    /// Whether the input meets the condition. An input with nothing at the path does not.
    pub fn holds(&self, input: &serde_json::Value) -> bool {
        self.found(input).is_some_and(|found| self.matches(found))
    }

    /// Whether the condition denies the input. It also does when the path names no parameter
    /// of the transition: a rule that cannot be read is not a rule that was passed.
    fn denies(&self, input: &serde_json::Value) -> bool {
        let parameter = self.input.split('.').next().unwrap_or_default();
        input.get(parameter).is_none() || self.holds(input)
    }

    fn check(&self, policy: &str) -> Result<(), String> {
        let tests = usize::from(self.equals.is_some())
            + usize::from(self.one_of.is_some())
            + usize::from(self.starts_with.is_some());
        if self.input.is_empty() || self.input.split('.').any(str::is_empty) {
            return Err(format!(
                "policy {policy} has a condition with a malformed input path {:?}",
                self.input
            ));
        }
        if tests != 1 {
            return Err(format!(
                "policy {policy} condition on {} needs exactly one of equals, one_of, starts_with",
                self.input
            ));
        }
        Ok(())
    }
}

impl std::fmt::Display for Condition {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.input)?;
        if let Some(equals) = &self.equals {
            write!(f, " equals {equals}")?;
        }
        if let Some(one_of) = &self.one_of {
            write!(f, " one of {}", serde_json::Value::Array(one_of.clone()))?;
        }
        if let Some(start) = &self.starts_with {
            write!(f, " starts with {start:?}")?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CompiledPolicy {
    pub policy: Policy,
    pub hash: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PolicyFile {
    version: String,
    policies: Vec<PolicyEntry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PolicyEntry {
    /// Left out, the policy is named after its transition without the version.
    #[serde(default)]
    id: Option<String>,
    transition: String,
    /// Left out, the one capability has that same name.
    #[serde(default)]
    capabilities: Option<Vec<String>>,
    #[serde(default)]
    requires: Requirements,
    #[serde(default)]
    budgets: Budgets,
    #[serde(default)]
    trace: Option<String>,
    #[serde(default)]
    denies: Vec<Condition>,
}

/// A policy entry with the names it left out filled in.
struct NamedEntry {
    id: String,
    transition: String,
    capabilities: Vec<String>,
    requires: Requirements,
    budgets: Budgets,
    trace: Option<String>,
    denies: Vec<Condition>,
}

/// A transition ID without its version: `mail.send.v1` is `mail.send`. It is what a policy and
/// its capability are called when nothing names them, in `#[transition]` and in a policy file.
/// An ID that does not end in `.v` and digits is returned whole.
pub const fn transition_stem(id: &str) -> &str {
    let bytes = id.as_bytes();
    let mut dot = bytes.len();
    while dot > 0 && bytes[dot - 1] != b'.' {
        dot -= 1;
    }
    // `dot` is now just past the last '.', or 0 when there is none.
    if dot == 0 || dot + 1 >= bytes.len() || bytes[dot] != b'v' {
        return id;
    }
    let mut digit = dot + 1;
    while digit < bytes.len() {
        if !bytes[digit].is_ascii_digit() {
            return id;
        }
        digit += 1;
    }
    match std::str::from_utf8(bytes.split_at(dot - 1).0) {
        Ok(stem) => stem,
        Err(_) => id,
    }
}

/// Left out, a policy asks for no approval.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Requirements {
    #[serde(default)]
    approvals: Vec<String>,
    #[serde(default)]
    unless: Vec<Condition>,
}

/// Left out, a policy sets no limit on how often its transition runs.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Budgets {
    #[serde(default)]
    requests: Option<RequestBudget>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RequestBudget {
    limit: u64,
    window: String,
}

/// Compile one deliberately narrow v0.1 policy. The YAML authoring form is never hashed or used
/// by the monitor directly; only the validated typed policy and its canonical hash are used.
pub fn compile_policy_yaml(source: &str) -> Result<CompiledPolicy, String> {
    let file: PolicyFile =
        serde_yaml::from_str(source).map_err(|error| format!("invalid policy YAML: {error}"))?;
    if file.version != "v1" {
        return Err(format!("unsupported policy version {:?}", file.version));
    }
    let [entry]: [PolicyEntry; 1] =
        file.policies
            .try_into()
            .map_err(|entries: Vec<PolicyEntry>| {
                format!(
                    "v0.1 requires exactly one policy entry, found {}",
                    entries.len()
                )
            })?;
    let named = transition_stem(&entry.transition).to_owned();
    let entry = NamedEntry {
        id: entry.id.unwrap_or_else(|| named.clone()),
        transition: entry.transition,
        capabilities: entry.capabilities.unwrap_or_else(|| vec![named]),
        requires: entry.requires,
        budgets: entry.budgets,
        trace: entry.trace,
        denies: entry.denies,
    };
    let [capability]: [String; 1] =
        entry
            .capabilities
            .try_into()
            .map_err(|items: Vec<String>| {
                format!(
                    "policy {} requires exactly one capability, found {}",
                    entry.id,
                    items.len()
                )
            })?;
    let (unless, denies) = (entry.requires.unless, entry.denies);
    for condition in unless.iter().chain(&denies) {
        condition.check(&entry.id)?;
    }
    if !unless.is_empty() && entry.requires.approvals.is_empty() {
        return Err(format!(
            "policy {} has `unless` with no approval for it to waive",
            entry.id
        ));
    }
    // No approval means the transition may run on policy and budget alone.
    let approval = match <[String; 1]>::try_from(entry.requires.approvals) {
        Ok([approval]) => Some(approval),
        Err(items) if items.is_empty() => None,
        Err(items) => {
            return Err(format!(
                "policy {} allows at most one approval, found {}",
                entry.id,
                items.len()
            ));
        }
    };
    if let Some(requests) = &entry.budgets.requests {
        if requests.window != "run" {
            return Err(format!(
                "policy {} only supports a run request window in v0.1",
                entry.id
            ));
        }
        if requests.limit == 0 {
            return Err(format!(
                "policy {} request limit must be greater than zero",
                entry.id
            ));
        }
    }
    for (name, value) in [
        ("id", entry.id.as_str()),
        ("transition", entry.transition.as_str()),
        ("capability", capability.as_str()),
        ("approval", approval.as_deref().unwrap_or("none")),
    ] {
        if value.is_empty() {
            return Err(format!("policy {name} must not be empty"));
        }
    }
    let hashes_only = match entry.trace.as_deref() {
        None | Some("values") => false,
        Some("hashes") => true,
        Some(other) => {
            return Err(format!(
                "policy {} trace must be `values` or `hashes`, found {other:?}",
                entry.id
            ));
        }
    };
    let policy = Policy {
        id: entry.id,
        transition: entry.transition,
        capability,
        required_approval: approval,
        request_limit: entry.budgets.requests.map(|requests| requests.limit),
        hashes_only,
        approval_unless: unless,
        denied_when: denies,
    };
    Ok(CompiledPolicy {
        hash: policy_hash(&policy),
        policy,
    })
}

/// Compiles policy files given as `(file name, YAML)`. `velocity::policies!()` calls this with
/// every file in an application's `velocity/policies/` directory.
///
/// # Panics
/// If a file does not compile. The files are checked in beside the code, so a broken one is a
/// mistake to fix, not a condition to handle; the message names the file.
pub fn load_policies(files: &[(&str, &str)]) -> Vec<Policy> {
    files
        .iter()
        .map(|(name, source)| match compile_policy_yaml(source) {
            Ok(compiled) => compiled.policy,
            Err(error) => panic!("policy file {name} does not compile: {error}"),
        })
        .collect()
}

pub fn policy_hash(policy: &Policy) -> String {
    digest_json(&("velocity.policy.v1", policy))
}

/// Static composition metadata emitted by future Velocity macros. These descriptors are intentionally
/// independent of any particular crate or protocol.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ComponentDescriptor {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contract: Option<Contract>,
    pub id: String,
    pub required_ports: Vec<String>,
    pub transitions: Vec<String>,
    /// The transitions among `transitions` that only read. A read runs in any state, leaves the
    /// component's state as it was and does not advance the state version. It is still governed
    /// by its policy and recorded.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reads: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct PortDescriptor {
    pub id: String,
    pub contract: String,
    pub dispatch: DispatchMode,
    pub lifecycle: Lifecycle,
    pub thread_safety: ThreadSafety,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct BindingDescriptor {
    pub component: String,
    pub port: String,
    pub implementation: String,
    pub crate_name: String,
    pub crate_version: String,
    pub feature_hash: String,
    pub mode: BindingMode,
    pub dispatch: DispatchMode,
    pub lifecycle: Lifecycle,
    pub thread_safety: ThreadSafety,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct CompositionDescriptor {
    pub id: String,
    pub components: Vec<ComponentDescriptor>,
    pub ports: Vec<PortDescriptor>,
    pub bindings: Vec<BindingDescriptor>,
    pub policy_hash: String,
    /// Transitions that may run only while another component is in certain states. Left out of
    /// the stored form when there are none, so a composition with no guards is what it was.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub guards: Vec<Guard>,
}

/// An implementation that can be bound to a component port. `#[binding]` on the struct
/// implements it.
pub trait Binding: Guarded {
    /// The port this implementation is bound to.
    const PORT: &'static str;
    fn velocity_binding(component: &str) -> BindingDescriptor;
}

/// A binding whose port methods check that the monitor let the call through. `#[binding]` on
/// the impl block of its port trait implements it.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is bound to a port, but the impl of its port trait is not marked `#[binding]`",
    note = "put `#[velocity::binding]` on `impl <PortTrait> for {Self}`, so that a call to the port from outside a transition is caught"
)]
pub trait Guarded {}

thread_local! {
    /// The ports open on this thread, innermost last: one per running join point, and one per
    /// [`outside_monitor`] in progress.
    static OPEN_PORTS: std::cell::RefCell<Vec<&'static str>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// Marks a port as open on this thread until dropped.
struct OpenPort;

impl OpenPort {
    fn new(port: &'static str) -> Self {
        OPEN_PORTS.with(|open| open.borrow_mut().push(port));
        Self
    }
}

impl Drop for OpenPort {
    fn drop(&mut self) {
        OPEN_PORTS.with(|open| open.borrow_mut().pop());
    }
}

/// Called first by every port method of a binding, which `#[binding]` on the impl block
/// arranges. A port may be used only while the monitor is running a transition declared on
/// it, on the thread that transition runs on. Anything else is a call the monitor never
/// decided on and left no evidence of, so it stops here.
///
/// # Panics
///
/// When the port is not open on this thread.
pub fn port_entered(port: &'static str, method: &'static str) {
    let open = OPEN_PORTS.with(|open| open.borrow().last().is_some_and(|open| *open == port));
    assert!(
        open,
        "{method} was called outside the monitor: port {port} may only be used from a \
         #[transition] method declared on it, which runs it through the monitor. Call that \
         method instead. In a test of the binding itself, wrap the call in \
         velocity::outside_monitor(\"{port}\", ..)"
    );
}

/// Runs `direct` with one port open, for code that must use a binding with no monitor: a test
/// of the binding itself, a tool that records a tape, or a port that hosts the application and
/// is not an action to govern. Nothing `direct` does on that port is governed or leaves
/// evidence, so `cargo velocity check` lists each use outside test code for a person. Other
/// ports stay closed, and a transition run inside `direct` opens its own port as usual.
pub fn outside_monitor<T>(port: &'static str, direct: impl FnOnce() -> T) -> T {
    let _open = OpenPort::new(port);
    direct()
}

/// What a component's `#[component]` impl block declares. The macro implements it.
pub trait Transitions {
    fn velocity_component() -> ComponentDescriptor;
}

/// A component type together with the binding chosen for each of its ports, such as
/// `Mailer<SmtpMail>`. `#[component]` implements it for a struct whose port fields are type
/// parameters, so naming the type is enough to add it to a composition.
pub trait Component {
    fn velocity_component() -> ComponentDescriptor;
    fn velocity_bindings() -> Vec<BindingDescriptor>;
}

impl CompositionDescriptor {
    /// An empty composition governed by `policies`. A change to any policy changes the
    /// composition, so a person who accepted it sees a loosened policy as a composition change.
    pub fn new(id: &str, policies: &[Policy]) -> Self {
        let mut hashes: Vec<String> = policies.iter().map(policy_hash).collect();
        hashes.sort();
        Self {
            id: id.to_owned(),
            components: Vec::new(),
            ports: Vec::new(),
            bindings: Vec::new(),
            policy_hash: digest_json(&("velocity.policies.v1", hashes)),
            guards: Vec::new(),
        }
    }

    /// Adds a guard: a transition that may run only while another component is in certain
    /// states. The monitor denies it otherwise, as `GuardNotMet`.
    ///
    /// ```ignore
    /// .guard(Guard::on_component("Files").while_in("Turn", ["Cleared"]))
    /// ```
    ///
    /// A guard is wiring, so it is declared here and not on the transition: a component that
    /// named its neighbours could not be used in another application.
    pub fn guard(mut self, guard: Guard) -> Self {
        self.guards.push(guard);
        self
    }

    /// Each component as the joint graph sees it.
    pub fn machines(&self) -> Vec<Machine> {
        self.components
            .iter()
            .map(|component| Machine {
                id: component.id.clone(),
                contract: component.contract.clone(),
                transitions: component.transitions.clone(),
                reads: component.reads.clone(),
            })
            .collect()
    }

    /// Adds a component with the bindings its type names: `.with::<Mailer<SmtpMail>>()`.
    pub fn with<C: Component>(self) -> Self {
        self.with_parts(C::velocity_component(), C::velocity_bindings())
    }

    /// Adds a component and its bindings from descriptors, for a component whose port fields
    /// are not type parameters. A port is described by the first binding added for it.
    pub fn with_parts(
        mut self,
        component: ComponentDescriptor,
        bindings: Vec<BindingDescriptor>,
    ) -> Self {
        for binding in &bindings {
            if self.ports.iter().all(|port| port.id != binding.port) {
                self.ports.push(PortDescriptor {
                    id: binding.port.clone(),
                    contract: binding.port.clone(),
                    dispatch: binding.dispatch,
                    lifecycle: binding.lifecycle,
                    thread_safety: binding.thread_safety,
                });
            }
        }
        self.components.push(component);
        self.bindings.extend(bindings);
        self
    }

    /// The composition as JSON, for build tooling. An application prints this when it is asked
    /// to describe itself, so `Velocity.toml` does not repeat what the macros already record.
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("a composition is plain data")
    }

    pub fn validate(&self) -> Result<(), String> {
        let mut owners = BTreeSet::new();
        for component in &self.components {
            if !owners.insert(&component.id) {
                return Err(format!("duplicate component {}", component.id));
            }
            if let Some(id) = component
                .reads
                .iter()
                .find(|id| !component.transitions.contains(id))
            {
                return Err(format!(
                    "component {} marks {id} as a read but does not declare it",
                    component.id
                ));
            }
            if let Some(contract) = &component.contract {
                // A read is not part of the state graph, so it has no rule.
                let changing: Vec<String> = component
                    .transitions
                    .iter()
                    .filter(|id| !component.reads.contains(id))
                    .cloned()
                    .collect();
                contract
                    .validate(&changing)
                    .map_err(|e| format!("component {}: {e}", component.id))?;
                for id in &component.transitions {
                    if self
                        .components
                        .iter()
                        .any(|other| other.id != component.id && other.transitions.contains(id))
                    {
                        return Err(format!("stateful transition {id} has multiple owners"));
                    }
                }
            }
            for port in &component.required_ports {
                let Some(port_descriptor) =
                    self.ports.iter().find(|descriptor| descriptor.id == *port)
                else {
                    return Err(format!(
                        "component {} requires unknown port {port}",
                        component.id
                    ));
                };
                let Some(binding) = self
                    .bindings
                    .iter()
                    .find(|binding| binding.component == component.id && binding.port == *port)
                else {
                    return Err(format!(
                        "component {} has no binding for port {port}",
                        component.id
                    ));
                };
                if binding.dispatch != port_descriptor.dispatch {
                    return Err(format!(
                        "binding {}.{} dispatch does not satisfy port",
                        binding.component, binding.port
                    ));
                }
                if binding.thread_safety < port_descriptor.thread_safety {
                    return Err(format!(
                        "binding {}.{} thread safety does not satisfy port",
                        binding.component, binding.port
                    ));
                }
                if binding.lifecycle != port_descriptor.lifecycle {
                    return Err(format!(
                        "binding {}.{} lifecycle does not satisfy port",
                        binding.component, binding.port
                    ));
                }
            }
        }
        velocity_contract::validate_guards(&self.guards, &self.machines())
    }

    pub fn store(&self, store: &Store) -> Result<ObjectId, String> {
        self.validate()?;
        put_json(store, ObjectKind::Composition, self)
    }

    pub fn select(&self, store: &Store, expected: Option<&ObjectId>) -> Result<ObjectId, String> {
        let id = self.store(store)?;
        store
            .compare_and_swap_ref("composition/current", expected, &id)
            .map_err(store_error)?;
        Ok(id)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub enum DispatchMode {
    Static,
    Dynamic,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum Lifecycle {
    Transient,
    Singleton,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub enum ThreadSafety {
    Local,
    Send,
    SendSync,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum BindingMode {
    Production,
    Fake,
    KnownVector,
    Replay,
    FaultInjecting,
}

/// What the code declares about one transition: who runs it, through which port and binding, and
/// which policy and capability it requests. A declaration requests authority; it grants none.
///
/// A spec is static so that `#[transition]` can emit it as an associated constant. It names a
/// component port, not an implementation: the monitor resolves the binding from the composition.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct TransitionSpec {
    pub id: &'static str,
    pub component: &'static str,
    pub port: &'static str,
    pub policy: &'static str,
    pub capability: &'static str,
}

/// Whether a component declares a port. `#[transition]` uses this in a constant assertion, so a
/// transition that names an undeclared port fails to compile.
pub const fn port_declared(ports: &[&str], port: &str) -> bool {
    let port = port.as_bytes();
    let mut index = 0;
    while index < ports.len() {
        let candidate = ports[index].as_bytes();
        if candidate.len() == port.len() {
            let mut byte = 0;
            while byte < port.len() && candidate[byte] == port[byte] {
                byte += 1;
            }
            if byte == port.len() {
                return true;
            }
        }
        index += 1;
    }
    false
}

/// The arguments of a woven transition, recorded by name so their hash is bound into evidence.
/// Built before the join point runs, so the method body is free to consume its arguments.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize)]
#[serde(transparent)]
pub struct TransitionInput(BTreeMap<&'static str, serde_json::Value>);

impl TransitionInput {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with(
        mut self,
        name: &'static str,
        value: &impl Serialize,
    ) -> Result<Self, TransitionError> {
        let value = serde_json::to_value(value).map_err(|error| {
            TransitionError::Monitor(format!("encode transition input {name}: {error}"))
        })?;
        self.0.insert(name, sorted_keys(value));
        Ok(self)
    }
}

/// The same JSON with every object's keys in sorted order. Hashes and stored traces are taken
/// over JSON values, and `serde_json` keeps keys in insertion order when another crate in the
/// build turns on its `preserve_order` feature, so without this the same input could hash
/// differently depending on which features were compiled in.
pub fn sorted_keys(value: serde_json::Value) -> serde_json::Value {
    use serde_json::Value;
    match value {
        Value::Object(fields) => {
            let sorted: BTreeMap<String, Value> = fields
                .into_iter()
                .map(|(key, value)| (key, sorted_keys(value)))
                .collect();
            Value::Object(sorted.into_iter().collect())
        }
        Value::Array(items) => Value::Array(items.into_iter().map(sorted_keys).collect()),
        other => other,
    }
}

/// The per-call facts supplied by the caller. Protocol-specific data belongs in the typed input.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Invocation {
    pub request_id: String,
    pub idempotency_key: String,
    pub artifact: String,
    pub approval: Option<String>,
    pub expected_state_version: u64,
}

impl Invocation {
    /// The same request, presenting `approval` to the monitor.
    pub fn approved_by(mut self, approval: impl Into<String>) -> Self {
        self.approval = Some(approval.into());
        self
    }
}

/// Builds the `Invocation` for each governed call made in one sitting, so callers do not fill
/// one in by hand: a fresh request ID per call, the artifact that is running, the approval
/// presented, and the state version the monitor currently expects.
#[derive(Clone, Debug)]
pub struct Session {
    id: String,
    artifact: String,
    approval: Option<String>,
    requests: u64,
}

impl Session {
    /// `id` must differ between sittings that share a store, because request IDs are built from
    /// it and the monitor treats a repeated ID as a retry of the original request.
    pub fn new(id: impl Into<String>, artifact: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            artifact: artifact.into(),
            approval: None,
            requests: 0,
        }
    }

    /// The approval every invocation of this session presents to the monitor. To approve a
    /// single call instead, use `Invocation::approved_by` on what `invocation` returns.
    pub fn with_approval(mut self, approval: impl Into<String>) -> Self {
        self.approval = Some(approval.into());
        self
    }

    /// A new invocation for `action`, expecting the monitor's current state version.
    pub fn invocation(&mut self, monitor: &impl TransitionMonitor, action: &str) -> Invocation {
        self.requests += 1;
        let request = format!("{}/{action}-{}", self.id, self.requests);
        Invocation {
            request_id: request.clone(),
            idempotency_key: request,
            artifact: self.artifact.clone(),
            approval: self.approval.clone(),
            expected_state_version: monitor.state_version(),
        }
    }
}

/// The arguments of one call to a replay binding, by name, as the text a tape compares.
#[derive(Default)]
pub struct ReplayArguments(serde_json::Map<String, serde_json::Value>);

impl ReplayArguments {
    pub fn new() -> Self {
        Self::default()
    }

    /// # Panics
    /// If the value does not serialize. A replay runs in tests, where that is a mistake to fix.
    #[must_use]
    pub fn with<T: Serialize + ?Sized>(mut self, name: &str, value: &T) -> Self {
        let value = serde_json::to_value(value)
            .unwrap_or_else(|error| panic!("replay argument {name} does not serialize: {error}"));
        self.0.insert(name.to_owned(), sorted_keys(value));
        self
    }

    pub fn finish(self) -> String {
        serde_json::Value::Object(self.0).to_string()
    }
}

struct Recorded {
    method: &'static str,
    arguments: String,
    answer: Box<dyn std::any::Any + Send>,
}

/// The calls a replay binding expects, in order, each with the answer to hand back.
/// `#[velocity::replay]` generates a binding around one. A call that is not the next one
/// recorded is a divergence: it is refused and the tape stays where it was.
#[derive(Default)]
pub struct Tape {
    calls: std::sync::Mutex<std::collections::VecDeque<Recorded>>,
}

impl std::fmt::Debug for Tape {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Tape({} calls left)", self.remaining())
    }
}

impl Tape {
    fn calls(&self) -> std::sync::MutexGuard<'_, std::collections::VecDeque<Recorded>> {
        self.calls
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn record<T: Send + 'static>(&self, method: &'static str, arguments: String, answer: T) {
        self.calls().push_back(Recorded {
            method,
            arguments,
            answer: Box::new(answer),
        });
    }

    /// The answer recorded for the next call, if this is that call.
    pub fn play<T: 'static>(&self, method: &'static str, arguments: &str) -> Result<T, String> {
        let mut calls = self.calls();
        let Some(next) = calls.front() else {
            return Err(format!(
                "replay diverged: nothing more was recorded, but {method} {arguments} was asked"
            ));
        };
        if next.method != method || next.arguments != arguments {
            return Err(format!(
                "replay diverged: recorded {} {}, but {method} {arguments} was asked",
                next.method, next.arguments
            ));
        }
        let recorded = calls.pop_front().expect("the front was just read");
        recorded
            .answer
            .downcast::<T>()
            .map(|answer| *answer)
            .map_err(|_| format!("replay diverged: {method} was recorded with another answer type"))
    }

    /// How many recorded calls have not been asked for yet.
    pub fn remaining(&self) -> usize {
        self.calls().len()
    }
}

/// The canonical record of one requested transition, as bound into the evidence chain.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct TransitionRequest {
    pub transition: String,
    pub component: String,
    pub port: String,
    /// Hash of the binding the composition selected for this port; absent when there is none.
    pub binding_hash: Option<String>,
    pub policy: String,
    pub capability: String,
    pub input_hash: String,
    pub request_id: String,
    pub idempotency_key: String,
    pub artifact: String,
    pub approval: Option<String>,
    pub expected_state_version: u64,
}

/// How a transition settled. `Applied` keeps the canonical JSON output so that an idempotent
/// retry can return the original result without running the join point again.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum Outcome {
    Applied { output: String },
    Rejected { reason: String },
    Denied { reason: Denial },
    Unknown { reason: String },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum Denial {
    /// The composition selects no binding for the component port.
    Unbound,
    UnknownTransition,
    Policy,
    Capability,
    Approval,
    Budget,
    StateConflict,
    IdempotencyConflict,
    InvalidState {
        current: String,
    },
    ReconciliationRequired,
    /// A guard in the composition allows this transition only while another component is in
    /// certain states, and it is not. `guard` is the guard as written; `found` is where the
    /// components it names stand.
    GuardNotMet {
        guard: String,
        found: String,
    },
    /// The policy denies a call with this input. `condition` is the rule as written.
    InputDenied {
        condition: String,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Event {
    pub sequence: u64,
    pub previous_hash: String,
    pub request: TransitionRequest,
    pub outcome: Outcome,
    pub hash: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Checkpoint {
    pub sequence: u64,
    pub head: String,
}

/// Where a settled transition sits in the evidence chain.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Receipt {
    pub sequence: u64,
    pub event_hash: String,
    pub chain_head: String,
    pub state_version: u64,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct TransitionReceipt<T> {
    pub transition: String,
    pub binding: BindingDescriptor,
    pub input_hash: String,
    pub output: T,
    pub evidence: Receipt,
}

/// Why a transition did not return an output. Every variant except `Monitor` is recorded in the
/// evidence chain and carries its receipt.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TransitionError {
    /// Before advice refused the transition. The join point did not run.
    Denied { reason: Denial, evidence: Receipt },
    /// The join point ran and reported a definite failure.
    Rejected { reason: String, evidence: Receipt },
    /// The join point ran and its effect is not known. Never treat this as success or failure.
    Unknown { reason: String, evidence: Receipt },
    /// The monitor itself failed. If the message says evidence could not be committed, the join
    /// point may already have run.
    Monitor(String),
}

impl TransitionError {
    pub fn evidence(&self) -> Option<&Receipt> {
        match self {
            Self::Denied { evidence, .. }
            | Self::Rejected { evidence, .. }
            | Self::Unknown { evidence, .. } => Some(evidence),
            Self::Monitor(_) => None,
        }
    }
}

impl std::fmt::Display for TransitionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Denied { reason, .. } => write!(f, "transition denied: {reason:?}"),
            Self::Rejected { reason, .. } => write!(f, "join point rejected: {reason}"),
            Self::Unknown { reason, .. } => write!(f, "join point outcome unknown: {reason}"),
            Self::Monitor(message) => write!(f, "monitor failure: {message}"),
        }
    }
}

impl std::error::Error for TransitionError {}

/// What one transition takes, for a caller that holds only its ID and a JSON value: a model
/// asking for a tool, a command line, a request handler. `#[component(call = "json")]`
/// generates these from the methods as written.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct TransitionSignature {
    pub id: &'static str,
    /// The method's doc comment, as one paragraph.
    pub description: String,
    /// A JSON schema for the input: an object with one property per parameter. A parameter
    /// whose type is an `Option` is not required.
    pub input: serde_json::Value,
    pub asynchronous: bool,
    /// Whether it is a read, which changes nothing.
    pub read: bool,
}

/// What generated code calls to build a signature from the schema it wrote out as text.
#[doc(hidden)]
pub fn signature(
    id: &'static str,
    description: &str,
    schema: &str,
    asynchronous: bool,
    read: bool,
) -> TransitionSignature {
    TransitionSignature {
        id,
        description: description.to_owned(),
        input: serde_json::from_str(schema).unwrap_or_default(),
        asynchronous,
        read,
    }
}

/// The JSON a call by ID takes and returns. Named here so that generated code does not need
/// the application to depend on `serde_json`.
pub type CallInput = serde_json::Value;

/// Why a call made by ID did not return an output.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CallError {
    /// The component declares no transition with this ID. The monitor was not asked.
    NoTransition { transition: String },
    /// The JSON does not fit the transition's parameters. The monitor was not asked, so
    /// nothing is recorded. The reason is one line, worded for whoever wrote the JSON.
    Input { transition: String, reason: String },
    /// The transition is `async`. Call it with `velocity_call_async`.
    Asynchronous { transition: String },
    /// The monitor was asked, and this is what came of it.
    Transition(TransitionError),
}

impl From<TransitionError> for CallError {
    fn from(error: TransitionError) -> Self {
        Self::Transition(error)
    }
}

impl std::fmt::Display for CallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoTransition { transition } => write!(f, "there is no transition {transition}"),
            Self::Input { transition, reason } => write!(f, "{transition} {reason}"),
            Self::Asynchronous { transition } => {
                write!(f, "{transition} is async: call it with velocity_call_async")
            }
            Self::Transition(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for CallError {}

/// The fields of a call's input, once it is known to be an object naming only parameters.
#[doc(hidden)]
pub fn call_input(
    transition: &str,
    input: serde_json::Value,
    parameters: &[&str],
) -> Result<serde_json::Map<String, serde_json::Value>, CallError> {
    let wrong = |reason: String| CallError::Input {
        transition: transition.to_owned(),
        reason,
    };
    let fields = match input {
        serde_json::Value::Object(fields) => fields,
        // A transition that takes nothing may be given nothing.
        serde_json::Value::Null if parameters.is_empty() => serde_json::Map::new(),
        _ => return Err(wrong("takes a JSON object".into())),
    };
    if let Some(extra) = fields
        .keys()
        .find(|key| !parameters.contains(&key.as_str()))
    {
        return Err(wrong(match parameters {
            [] => format!("takes nothing, and was given `{extra}`"),
            _ => format!("has no `{extra}`. It takes {}", parameters.join(", ")),
        }));
    }
    Ok(fields)
}

/// One parameter out of a call's input. A field left out is read as `null`, which only an
/// `Option` accepts.
#[doc(hidden)]
pub fn call_argument<T: DeserializeOwned>(
    transition: &str,
    fields: &mut serde_json::Map<String, serde_json::Value>,
    name: &str,
) -> Result<T, CallError> {
    let given = fields.remove(name);
    let missing = given.is_none();
    serde_json::from_value(given.unwrap_or_default()).map_err(|error| CallError::Input {
        transition: transition.to_owned(),
        reason: match missing {
            true => format!("needs `{name}`"),
            false => format!("cannot read `{name}`: {error}"),
        },
    })
}

/// A typed result as the JSON a caller by ID is given.
#[doc(hidden)]
pub fn call_output<O: Serialize>(
    result: Result<TransitionReceipt<O>, TransitionError>,
) -> Result<TransitionReceipt<serde_json::Value>, CallError> {
    let receipt = result?;
    let output = serde_json::to_value(&receipt.output)
        .map_err(|error| TransitionError::Monitor(format!("encode transition output: {error}")))?;
    Ok(TransitionReceipt {
        transition: receipt.transition,
        binding: receipt.binding,
        input_hash: receipt.input_hash,
        output: sorted_keys(output),
        evidence: receipt.evidence,
    })
}

/// How an injected port reports failure to the monitor. A plain string error converts to
/// `Rejected`; an adapter must choose `Unknown` explicitly when the effect may have happened.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PortFailure {
    Rejected(String),
    Unknown(String),
}

impl From<String> for PortFailure {
    fn from(reason: String) -> Self {
        Self::Rejected(reason)
    }
}

impl From<&str> for PortFailure {
    fn from(reason: &str) -> Self {
        Self::Rejected(reason.to_owned())
    }
}

/// A typed dependency port. Applications own their port traits; this is the generic shape macros
/// weave around.
pub trait BoundPort<I, O, E> {
    fn execute(&self, input: &I) -> Result<O, E>;
}

/// The local AOP around-advice interface. Before advice checks idempotency, state version,
/// policy, approval and budget; the closure is the join point; after advice settles the outcome
/// and appends evidence.
pub trait TransitionMonitor {
    /// Stateful components require the monitor to expose the contract it enforces.
    fn component_contract(&self, _component: &str) -> Option<&Contract> {
        None
    }

    fn around<I, O, E, F>(
        &mut self,
        spec: &TransitionSpec,
        invocation: &Invocation,
        input: &I,
        join_point: F,
    ) -> Result<TransitionReceipt<O>, TransitionError>
    where
        I: Serialize,
        O: Serialize + DeserializeOwned,
        E: Into<PortFailure>,
        F: FnOnce() -> Result<O, E>;

    /// The version a caller must name as `expected_state_version` for its next transition.
    fn state_version(&self) -> u64;

    /// The current end of the evidence chain: how many events are recorded and the head hash.
    fn checkpoint(&self) -> Checkpoint;
}

#[derive(Clone, Deserialize, Serialize)]
struct IdempotencyRecord {
    fingerprint: String,
    outcome: Outcome,
    receipt: Receipt,
}

/// Set by `cargo-velocity` for each test command it runs: where behavior records are written.
pub const TRACE_DIR_VAR: &str = "VELOCITY_TRACE_DIR";

/// Where build tooling asks a test binary to write the application's composition.
pub const COMPOSITION_OUT_VAR: &str = "VELOCITY_COMPOSITION_OUT";

/// What the test generated by `#[velocity::composition]` does: it fails when the composition
/// is not valid, and writes it out when build tooling asked for it.
#[doc(hidden)]
pub fn describe_composition(composition: &CompositionDescriptor) {
    if let Err(error) = composition.validate() {
        panic!("the composition is not valid: {error}");
    }
    let Some(path) = std::env::var_os(COMPOSITION_OUT_VAR) else {
        return;
    };
    // Refusing to write twice catches two functions that both claim to be the composition.
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .and_then(|mut file| {
            std::io::Write::write_all(&mut file, composition.to_json().as_bytes())
        });
    if let Err(error) = written {
        panic!(
            "could not write the composition ({error}); only one function in a package may be \
             marked #[velocity::composition]"
        );
    }
}

thread_local! {
    /// How many monitors this thread has already exported, to keep their names apart.
    static EXPORTED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// Under `cargo-velocity`, a monitor that recorded anything leaves its trace behind when it goes
/// away, named after the test that owned it. A test therefore produces evidence by crossing a
/// transition, with nothing to write. Outside `cargo-velocity` this does nothing.
impl Drop for LocalTransitionMonitor {
    fn drop(&mut self) {
        // Inputs are process-local. Reopening a ledger for inspection or rejecting
        // it during validation must not export past decisions as a new test trace.
        if self.inputs.is_empty() {
            return;
        }
        let Some(directory) = std::env::var_os(TRACE_DIR_VAR) else {
            return;
        };
        let thread = std::thread::current();
        // A test runs on a thread named after it. Unnamed helper threads are skipped.
        let Some(owner) = thread.name() else { return };
        let Ok(count) = EXPORTED.try_with(|exported| {
            exported.set(exported.get() + 1);
            exported.get()
        }) else {
            return;
        };
        let plain = |c: char| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '.'
            }
        };
        let owner: String = owner.replace("::", ".").chars().map(plain).collect();
        let name = match count {
            1 => format!("monitor.{owner}"),
            count => format!("monitor.{owner}.{count}"),
        };
        // Evidence is best effort here: a failure to write must not turn into a panic in drop.
        let _ = self.export_trace_to(Path::new(&directory), &name);
    }
}

/// None is an unresolved external effect. Only components with a contract have entries.
type States = BTreeMap<String, Option<String>>;
type Contracts = BTreeMap<String, Contract>;
/// The IDs of the transitions that only read.
type Reads = BTreeSet<String>;

fn reads_of(composition: &CompositionDescriptor) -> Reads {
    composition
        .components
        .iter()
        .flat_map(|component| component.reads.iter().cloned())
        .collect()
}

fn initial_states(contracts: &Contracts) -> States {
    contracts
        .iter()
        .map(|(id, c)| (id.clone(), Some(c.initial.clone())))
        .collect()
}

fn advance(
    contracts: &Contracts,
    reads: &Reads,
    states: &mut States,
    request: &TransitionRequest,
    outcome: &Outcome,
) -> Result<(), String> {
    if reads.contains(&request.transition) {
        return Ok(());
    }
    let Some(contract) = contracts.get(&request.component) else {
        return Ok(());
    };
    if matches!(outcome, Outcome::Denied { .. }) {
        return Ok(());
    }
    let state = states
        .get_mut(&request.component)
        .ok_or("missing component state")?;
    let from = state.as_deref().ok_or("unresolved component state")?;
    let to = contract
        .target(from, &request.transition)
        .ok_or_else(|| format!("illegal transition {} from {from}", request.transition))?;
    match outcome {
        Outcome::Applied { .. } => *state = Some(to.to_owned()),
        Outcome::Unknown { .. } => *state = None,
        _ => (),
    }
    Ok(())
}

/// The in-memory monitor. It owns the fixed pipeline and the hash-linked event chain, and is the
/// default for tests and simulations. `StoreTransitionMonitor` hosts the same pipeline durably.
#[derive(Deserialize, Serialize)]
pub struct LocalTransitionMonitor {
    #[serde(skip)]
    contracts: Contracts,
    #[serde(skip)]
    reads: Reads,
    #[serde(skip)]
    guards: Vec<Guard>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    states: States,
    policies: BTreeMap<String, Policy>,
    #[serde(skip)]
    bindings: Vec<BindingDescriptor>,
    used: BTreeMap<String, u64>,
    head: String,
    events: Vec<Event>,
    state_version: u64,
    #[serde(skip)]
    idempotency: BTreeMap<String, IdempotencyRecord>,
    /// The input of each event this process recorded, by sequence, for traces only. Evidence
    /// binds the input hash; the value itself is never stored in the chain.
    #[serde(skip)]
    inputs: BTreeMap<u64, String>,
    #[serde(skip)]
    pending_input: Option<String>,
    /// Set when a person carried this ledger forward to changed contracts. Absent otherwise,
    /// so a ledger that was never carried forward is stored exactly as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    carried: Option<Carried>,
}

/// The point where a ledger was last carried forward. Events up to `after` were recorded under
/// earlier contracts: their chain is still checked, but they are not replayed against the
/// contracts in force now. Replay starts from `states`.
#[derive(Clone, Debug, Deserialize, Serialize)]
struct Carried {
    after: u64,
    states: States,
}

impl LocalTransitionMonitor {
    /// The states replay starts from, and the last event it leaves out.
    fn replay_start(&self) -> (States, u64) {
        match &self.carried {
            Some(carried) => (carried.states.clone(), carried.after),
            None => (initial_states(&self.contracts), 0),
        }
    }
}

impl LocalTransitionMonitor {
    pub const GENESIS: &'static str = "velocity-v0.1-genesis";

    /// Builds a monitor for one composition and its policies. The composition decides which
    /// binding each component port uses; the policies decide what may run.
    pub fn new(composition: &CompositionDescriptor, policies: Vec<Policy>) -> Result<Self, String> {
        composition.validate()?;
        let mut by_transition = BTreeMap::new();
        for policy in policies {
            let transition = policy.transition.clone();
            if by_transition.insert(transition.clone(), policy).is_some() {
                return Err(format!("more than one policy for transition {transition}"));
            }
        }
        let contracts: Contracts = composition
            .components
            .iter()
            .filter_map(|c| Some((c.id.clone(), c.contract.clone()?)))
            .collect();
        Ok(Self {
            states: initial_states(&contracts),
            contracts,
            reads: reads_of(composition),
            guards: composition.guards.clone(),
            policies: by_transition,
            bindings: composition.bindings.clone(),
            used: BTreeMap::new(),
            head: Self::GENESIS.to_owned(),
            events: Vec::new(),
            state_version: 0,
            idempotency: BTreeMap::new(),
            inputs: BTreeMap::new(),
            pending_input: None,
            carried: None,
        })
    }

    /// The last known state. An unresolved component refuses all further effects.
    pub fn component_state(&self, component: &str) -> Result<Option<&str>, Denial> {
        match self.states.get(component) {
            Some(Some(state)) => Ok(Some(state)),
            Some(None) => Err(Denial::ReconciliationRequired),
            None => Ok(None),
        }
    }

    pub fn events(&self) -> &[Event] {
        &self.events
    }

    /// What this monitor decided, in order, as a behavior record that can be approved and
    /// compared between runs. `outline` has one line per transition: what was asked, of which
    /// binding, with what approval, and how it settled, followed by the input and output values,
    /// or their hashes when the policy says `trace: hashes`. Request IDs are left out so that
    /// the record depends on behavior alone.
    pub fn trace(&self) -> serde_json::Value {
        let mut transitions = BTreeSet::new();
        let mut outline = String::new();
        let (mut states, carried_after) = self.replay_start();
        for event in &self.events {
            let request = &event.request;
            transitions.insert(request.transition.clone());
            let binding = self
                .bindings
                .iter()
                .find(|binding| {
                    binding.component == request.component && binding.port == request.port
                })
                .map_or_else(
                    || "unbound".to_owned(),
                    |binding| format!("{} {:?}", binding.implementation, binding.mode),
                );
            let outcome = match &event.outcome {
                Outcome::Applied { .. } => "applied".to_owned(),
                Outcome::Rejected { reason } => format!("rejected: {reason}"),
                Outcome::Denied { reason } => format!("denied: {reason:?}"),
                Outcome::Unknown { reason } => format!("unknown: {reason}"),
            };
            outline.push_str(&format!(
                "#{} {} on {}.{} [{binding}] capability={} approval={} -> {outcome}\n",
                event.sequence,
                request.transition,
                request.component,
                request.port,
                request.capability,
                request.approval.as_deref().unwrap_or("none"),
            ));
            if event.sequence > carried_after
                && let Some(before) = states.get(&request.component).cloned()
            {
                let result = advance(
                    &self.contracts,
                    &self.reads,
                    &mut states,
                    request,
                    &event.outcome,
                );
                let after = states[&request.component].as_deref().unwrap_or("?");
                outline.push_str(&format!(
                    "    state {} -> {}\n",
                    before.as_deref().unwrap_or("?"),
                    if result.is_ok() { after } else { "invalid" }
                ));
            }
            // The values under it: whole when short, cut and followed by a hash when long, and
            // a hash alone when the policy keeps values out or the value was not kept.
            let hidden = self
                .policies
                .get(&request.transition)
                .is_some_and(|policy| policy.hashes_only);
            let input = self.inputs.get(&event.sequence).filter(|_| !hidden);
            outline.push_str(&format!(
                "    in  {}\n",
                shown_value(input.map(String::as_str), &request.input_hash)
            ));
            if let Outcome::Applied { output } = &event.outcome {
                outline.push_str(&format!(
                    "    out {}\n",
                    shown_value(
                        (!hidden).then_some(output.as_str()),
                        &sha256_hex(output.as_bytes())
                    )
                ));
            }
        }
        serde_json::json!({
            "kind": "monitor",
            "transitions": transitions,
            "outline": outline,
        })
    }

    /// Writes [`Self::trace`] to `<directory>/<name>.json`, where `cargo-velocity` collects it.
    pub fn export_trace_to(&self, directory: &Path, name: &str) -> Result<PathBuf, String> {
        let path = directory.join(format!("{name}.json"));
        let payload = serde_json::to_vec(&self.trace()).map_err(|error| error.to_string())?;
        std::fs::write(&path, payload).map_err(|error| format!("{}: {error}", path.display()))?;
        Ok(path)
    }

    pub fn verify(&self, checkpoint: &Checkpoint) -> Result<(), String> {
        let (mut states, carried_after) = self.replay_start();
        let mut prior = Self::GENESIS.to_owned();
        for (index, event) in self.events.iter().enumerate() {
            if event.sequence != index as u64 + 1 || event.previous_hash != prior {
                return Err(format!("broken chain at event {}", index + 1));
            }
            let expected = event_hash(
                event.sequence,
                &event.previous_hash,
                &event.request,
                &event.outcome,
            );
            if event.hash != expected {
                return Err(format!("tampered event {}", event.sequence));
            }
            if event.sequence > carried_after {
                advance(
                    &self.contracts,
                    &self.reads,
                    &mut states,
                    &event.request,
                    &event.outcome,
                )?;
            }
            prior = event.hash.clone();
        }
        if states != self.states {
            return Err("component states disagree with ledger".into());
        }
        if checkpoint.sequence != self.events.len() as u64 || checkpoint.head != prior {
            return Err("checkpoint does not match ledger head".to_owned());
        }
        Ok(())
    }

    fn authorize(&self, request: &TransitionRequest) -> Option<Denial> {
        let Some(policy) = self.policies.get(&request.transition) else {
            return Some(Denial::UnknownTransition);
        };
        if request.policy != policy.id {
            return Some(Denial::Policy);
        }
        if request.capability != policy.capability {
            return Some(Denial::Capability);
        }
        // The input is read only for a policy that tests it.
        let none = serde_json::Value::Null;
        let tested = !policy.approval_unless.is_empty() || !policy.denied_when.is_empty();
        let input = match (&self.pending_input, tested) {
            (Some(encoded), true) => serde_json::from_str(encoded).unwrap_or(none),
            _ => none,
        };
        if let Some(condition) = policy.denying(&input) {
            return Some(Denial::InputDenied {
                condition: condition.to_string(),
            });
        }
        if let Some(required) = policy.approval_for(&input)
            && request.approval.as_deref() != Some(required)
        {
            return Some(Denial::Approval);
        }
        if let Some(limit) = policy.request_limit
            && self.used.get(&request.transition).copied().unwrap_or(0) >= limit
        {
            return Some(Denial::Budget);
        }
        None
    }

    fn deny<O>(
        &mut self,
        request: TransitionRequest,
        reason: Denial,
    ) -> Result<O, TransitionError> {
        let evidence = self.record(
            request,
            Outcome::Denied {
                reason: reason.clone(),
            },
        );
        Err(TransitionError::Denied { reason, evidence })
    }

    /// Appends the event. Only an applied outcome advances the state version.
    fn record(&mut self, request: TransitionRequest, outcome: Outcome) -> Receipt {
        let read = self.reads.contains(&request.transition);
        advance(
            &self.contracts,
            &self.reads,
            &mut self.states,
            &request,
            &outcome,
        )
        .expect("reserved transition is legal");
        // A read changed nothing, so calls prepared before it are not stale.
        if matches!(outcome, Outcome::Applied { .. }) && !read {
            self.state_version += 1;
        }
        let sequence = self.events.len() as u64 + 1;
        if let Some(input) = self.pending_input.take() {
            self.inputs.insert(sequence, input);
        }
        let previous_hash = self.head.clone();
        let hash = event_hash(sequence, &previous_hash, &request, &outcome);
        self.events.push(Event {
            sequence,
            previous_hash,
            request,
            outcome,
            hash: hash.clone(),
        });
        self.head = hash.clone();
        Receipt {
            sequence,
            event_hash: hash.clone(),
            chain_head: hash,
            state_version: self.state_version,
        }
    }
}

/// Async transitions use the same ledger as synchronous calls. The exclusive borrow
/// serializes decisions, including across suspension. No executor is required by core.
#[allow(async_fn_in_trait)]
pub trait AsyncTransitionMonitor: TransitionMonitor {
    async fn around_async<I, O, E, F>(
        &mut self,
        spec: &TransitionSpec,
        invocation: &Invocation,
        input: &I,
        join_point: F,
    ) -> Result<TransitionReceipt<O>, TransitionError>
    where
        I: Serialize,
        O: Serialize + DeserializeOwned,
        E: Into<PortFailure>,
        F: Future<Output = Result<O, E>>;
}

/// Async binding methods must still be inside their port on every resume.
#[doc(hidden)]
pub async fn guarded_binding<F: Future>(
    port: &'static str,
    method: &'static str,
    body: F,
) -> F::Output {
    let mut body = std::pin::pin!(body);
    std::future::poll_fn(|cx| {
        port_entered(port, method);
        body.as_mut().poll(cx)
    })
    .await
}

struct Reservation {
    request: TransitionRequest,
    fingerprint: String,
    binding: BindingDescriptor,
}

enum Start<O> {
    Replay(TransitionReceipt<O>),
    Run(Reservation),
}

impl LocalTransitionMonitor {
    fn prepare<I: Serialize, O: DeserializeOwned>(
        &mut self,
        spec: &TransitionSpec,
        invocation: &Invocation,
        input: &I,
    ) -> Result<Start<O>, TransitionError> {
        // Fixed pipeline: bind provenance -> idempotency -> state version -> policy, approval and
        // budget -> reserve -> join point -> settle and append evidence.
        let encoded = serde_json::to_string(input).map_err(|error| {
            TransitionError::Monitor(format!("encode transition input: {error}"))
        })?;
        let input_hash = sha256_hex(encoded.as_bytes());
        self.pending_input = Some(encoded);
        let binding = self
            .bindings
            .iter()
            .find(|binding| binding.component == spec.component && binding.port == spec.port)
            .cloned();
        let request = TransitionRequest {
            transition: spec.id.to_owned(),
            component: spec.component.to_owned(),
            port: spec.port.to_owned(),
            binding_hash: binding.as_ref().map(digest_json),
            policy: spec.policy.to_owned(),
            capability: spec.capability.to_owned(),
            input_hash: input_hash.clone(),
            request_id: invocation.request_id.clone(),
            idempotency_key: invocation.idempotency_key.clone(),
            artifact: invocation.artifact.clone(),
            approval: invocation.approval.clone(),
            expected_state_version: invocation.expected_state_version,
        };
        let Some(binding) = binding else {
            return self.deny(request, Denial::Unbound);
        };
        let fingerprint = digest_json(&request);
        if let Some(record) = self.idempotency.get(&request.idempotency_key) {
            if record.fingerprint == fingerprint {
                return settle(
                    spec,
                    binding,
                    input_hash,
                    record.outcome.clone(),
                    record.receipt.clone(),
                    None,
                )
                .map(Start::Replay);
            }
            return self.deny(request, Denial::IdempotencyConflict);
        }
        if request.expected_state_version != self.state_version {
            return self.deny(request, Denial::StateConflict);
        }
        if let Some(reason) = self.authorize(&request) {
            return self.deny(request, reason);
        }
        if let Some(contract) = self.contracts.get(&request.component) {
            let Some(Some(current)) = self.states.get(&request.component) else {
                return self.deny(request, Denial::ReconciliationRequired);
            };
            if !self.reads.contains(&request.transition)
                && contract.target(current, &request.transition).is_none()
            {
                return self.deny(
                    request,
                    Denial::InvalidState {
                        current: current.clone(),
                    },
                );
            }
        } else if self
            .contracts
            .values()
            .any(|c| c.rules.iter().any(|r| r.transition == request.transition))
        {
            return self.deny(request, Denial::UnknownTransition);
        }
        // A component waiting for reconciliation is in no known state, so it meets no guard.
        let state_of = |component: &str| self.states.get(component)?.as_deref();
        if let Some(unmet) = self.guards.iter().find(|guard| {
            guard.covers(&request.transition, &request.component) && !guard.met(state_of)
        }) {
            let denial = Denial::GuardNotMet {
                guard: unmet.to_string(),
                found: unmet.found(state_of),
            };
            return self.deny(request, denial);
        }
        *self.used.entry(request.transition.clone()).or_default() += 1;

        Ok(Start::Run(Reservation {
            request,
            fingerprint,
            binding,
        }))
    }

    fn finish<O: Serialize + DeserializeOwned, E: Into<PortFailure>>(
        &mut self,
        spec: &TransitionSpec,
        reservation: Reservation,
        joined: Result<O, E>,
    ) -> Result<TransitionReceipt<O>, TransitionError> {
        let Reservation {
            request,
            fingerprint,
            binding,
        } = reservation;
        let input_hash = request.input_hash.clone();
        let (outcome, output) = match joined {
            Ok(output) => match serde_json::to_string(&output) {
                Ok(encoded) => (Outcome::Applied { output: encoded }, Some(output)),
                Err(error) => (
                    Outcome::Unknown {
                        reason: format!("encode transition output: {error}"),
                    },
                    None,
                ),
            },
            Err(error) => match error.into() {
                PortFailure::Rejected(reason) => (Outcome::Rejected { reason }, None),
                PortFailure::Unknown(reason) => (Outcome::Unknown { reason }, None),
            },
        };
        let key = request.idempotency_key.clone();
        let receipt = self.record(request, outcome.clone());
        self.idempotency.insert(
            key,
            IdempotencyRecord {
                fingerprint,
                outcome: outcome.clone(),
                receipt: receipt.clone(),
            },
        );
        settle(spec, binding, input_hash, outcome, receipt, output)
    }
}

// Dropping an authorized future cannot prove that no external effect occurred.
// Preserve the charge and cache Unknown so a retry cannot execute twice.
struct InFlight<'a> {
    monitor: &'a mut LocalTransitionMonitor,
    spec: &'a TransitionSpec,
    reservation: Option<Reservation>,
}
impl Drop for InFlight<'_> {
    fn drop(&mut self) {
        if let Some(reservation) = self.reservation.take() {
            let _ = self.monitor.finish::<(), _>(
                self.spec,
                reservation,
                Err(PortFailure::Unknown(
                    "transition interrupted before settlement".into(),
                )),
            );
        }
    }
}

impl AsyncTransitionMonitor for LocalTransitionMonitor {
    async fn around_async<I, O, E, F>(
        &mut self,
        spec: &TransitionSpec,
        invocation: &Invocation,
        input: &I,
        join_point: F,
    ) -> Result<TransitionReceipt<O>, TransitionError>
    where
        I: Serialize,
        O: Serialize + DeserializeOwned,
        E: Into<PortFailure>,
        F: Future<Output = Result<O, E>>,
    {
        let reservation = match self.prepare(spec, invocation, input)? {
            Start::Replay(receipt) => return Ok(receipt),
            Start::Run(r) => r,
        };
        let mut flight = InFlight {
            monitor: self,
            spec,
            reservation: Some(reservation),
        };
        let mut body = std::pin::pin!(join_point);
        let joined = std::future::poll_fn(|cx| {
            // Never keep thread-local authority while another task can run.
            let _open = OpenPort::new(spec.port);
            body.as_mut().poll(cx)
        })
        .await;
        flight
            .monitor
            .finish(spec, flight.reservation.take().unwrap(), joined)
    }
}

impl TransitionMonitor for LocalTransitionMonitor {
    fn component_contract(&self, component: &str) -> Option<&Contract> {
        self.contracts.get(component)
    }

    fn around<I, O, E, F>(
        &mut self,
        spec: &TransitionSpec,
        invocation: &Invocation,
        input: &I,
        join_point: F,
    ) -> Result<TransitionReceipt<O>, TransitionError>
    where
        I: Serialize,
        O: Serialize + DeserializeOwned,
        E: Into<PortFailure>,
        F: FnOnce() -> Result<O, E>,
    {
        let reservation = match self.prepare(spec, invocation, input)? {
            Start::Replay(receipt) => return Ok(receipt),
            Start::Run(r) => r,
        };
        let joined = {
            let _open = OpenPort::new(spec.port);
            join_point()
        };
        self.finish(spec, reservation, joined)
    }

    fn state_version(&self) -> u64 {
        self.state_version
    }

    fn checkpoint(&self) -> Checkpoint {
        Checkpoint {
            sequence: self.events.len() as u64,
            head: self.head.clone(),
        }
    }
}

/// A value as one trace line: its compact JSON when short; its start and its hash when long,
/// so that a change past the cut still shows; its hash alone when there is no value to show.
fn shown_value(json: Option<&str>, hash: &str) -> String {
    const LIMIT: usize = 200;
    let hash = format!("sha256:{}", hash.chars().take(12).collect::<String>());
    match json {
        None => hash,
        Some(json) if json.chars().count() <= LIMIT => json.to_owned(),
        Some(json) => format!("{}… {hash}", json.chars().take(LIMIT).collect::<String>()),
    }
}

fn settle<O: DeserializeOwned>(
    spec: &TransitionSpec,
    binding: BindingDescriptor,
    input_hash: String,
    outcome: Outcome,
    evidence: Receipt,
    typed_output: Option<O>,
) -> Result<TransitionReceipt<O>, TransitionError> {
    match outcome {
        Outcome::Applied { output } => {
            let output = match typed_output {
                Some(output) => output,
                None => serde_json::from_str(&output).map_err(|error| {
                    TransitionError::Monitor(format!("decode recorded output: {error}"))
                })?,
            };
            Ok(TransitionReceipt {
                transition: spec.id.to_owned(),
                binding,
                input_hash,
                output,
                evidence,
            })
        }
        Outcome::Rejected { reason } => Err(TransitionError::Rejected { reason, evidence }),
        Outcome::Denied { reason } => Err(TransitionError::Denied { reason, evidence }),
        Outcome::Unknown { reason } => Err(TransitionError::Unknown { reason, evidence }),
    }
}

/// The format a transition is committed in. Format 3 wrote the whole monitor, every event
/// included, and the whole idempotency index with each transition, so a ledger grew with the
/// square of its length. Format 4 writes what the transition added: a summary of the state
/// with no events in it, and the one idempotency record the transition made. The events are
/// read back from the chain of commits.
///
/// A ledger may hold both. A format 3 commit, or an accepted change, carries everything up to
/// itself; format 4 commits after it are read on top of it.
const LEDGER_FORMAT: u16 = 4;

/// The last format that stored the whole state with each transition.
const WHOLE_STATE_FORMAT: u16 = 3;

/// What a format 4 commit stores as its state: the monitor without its events, and without the
/// policies, which the commit names by their own object. It is read back as a
/// `LocalTransitionMonitor` and then given both.
#[derive(Serialize)]
struct StateSummary<'a> {
    states: &'a States,
    policies: BTreeMap<String, Policy>,
    used: &'a BTreeMap<String, u64>,
    head: &'a str,
    events: [Event; 0],
    state_version: u64,
    carried: Option<&'a Carried>,
}

#[derive(Deserialize, Serialize)]
struct TransitionCommit {
    parent: Option<ObjectId>,
    policy: ObjectId,
    composition: ObjectId,
    state: ObjectId,
    request: ObjectId,
    outcome: ObjectId,
    receipt: ObjectId,
    idempotency: ObjectId,
    pipeline_version: u16,
}

/// A person's acceptance of a changed composition or policy, recorded on the monitor's history
/// between the last transition under the old ones and the first under the new.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct CarryForward {
    parent: ObjectId,
    from_policy: ObjectId,
    policy: ObjectId,
    from_composition: ObjectId,
    composition: ObjectId,
    state: ObjectId,
    idempotency: ObjectId,
    pub accepted_by: String,
    pub reason: String,
    pub change: LedgerChange,
}

/// Who accepts a ledger change, and where to put a component the change cannot place.
#[derive(Clone, Debug, Default)]
pub struct Acceptance {
    pub by: String,
    pub reason: String,
    /// The state to give a component, by component ID. Required for each component in
    /// [`LedgerChange::unplaced`]; optional for any other, where it replaces the state that
    /// would have been kept and settles a component that was waiting for reconciliation.
    pub states: BTreeMap<String, String>,
}

/// What differs between a ledger and the composition and policies asked of it, and what
/// carrying it forward would do to each component's state.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct LedgerChange {
    /// Transitions whose policy was `added`, `removed` or `changed`.
    pub policies: BTreeMap<String, String>,
    /// Components whose contract was `added`, `removed` or `changed`.
    pub contracts: BTreeMap<String, String>,
    /// Components that keep the state they are in, with that state.
    pub kept: BTreeMap<String, String>,
    /// New components, with the initial state they start in.
    pub started: BTreeMap<String, String>,
    /// Components the composition no longer has. Their state is let go.
    pub dropped: Vec<String>,
    /// Components whose current state the new contract does not have, with that state. A
    /// person has to name the state each one continues in.
    pub unplaced: BTreeMap<String, String>,
    /// Components waiting for reconciliation. They stay that way unless a state is named.
    pub unresolved: Vec<String>,
}

impl std::fmt::Display for LedgerChange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (transition, how) in &self.policies {
            writeln!(f, "policy {how}: {transition}")?;
        }
        for (component, how) in &self.contracts {
            writeln!(f, "contract {how}: {component}")?;
        }
        for (component, state) in &self.kept {
            writeln!(f, "{component} stays in {state}")?;
        }
        for (component, state) in &self.started {
            writeln!(f, "{component} starts in {state}")?;
        }
        for component in &self.dropped {
            writeln!(f, "{component} is no longer tracked")?;
        }
        for (component, state) in &self.unplaced {
            writeln!(
                f,
                "{component} is in {state}, which its contract no longer has: a state must be named"
            )?;
        }
        for component in &self.unresolved {
            writeln!(
                f,
                "{component} is waiting for reconciliation and stays so unless a state is named"
            )?;
        }
        Ok(())
    }
}

/// What `monitor-head` names: a transition, or an accepted change between two of them.
enum Head {
    Transition(TransitionCommit),
    Carry(Box<CarryForward>),
}

impl Head {
    fn read(store: &Store, id: &ObjectId) -> Result<Self, String> {
        match store.get(id).map_err(store_error)?.kind {
            ObjectKind::CarryForward => get_json(store, id, ObjectKind::CarryForward)
                .map(|carry| Self::Carry(Box::new(carry))),
            _ => get_json(store, id, ObjectKind::TransitionCommit).map(Self::Transition),
        }
    }
    fn policy(&self) -> &ObjectId {
        match self {
            Self::Transition(commit) => &commit.policy,
            Self::Carry(carry) => &carry.policy,
        }
    }
    fn composition(&self) -> &ObjectId {
        match self {
            Self::Transition(commit) => &commit.composition,
            Self::Carry(carry) => &carry.composition,
        }
    }
    fn state(&self) -> &ObjectId {
        match self {
            Self::Transition(commit) => &commit.state,
            Self::Carry(carry) => &carry.state,
        }
    }
    fn idempotency(&self) -> &ObjectId {
        match self {
            Self::Transition(commit) => &commit.idempotency,
            Self::Carry(carry) => &carry.idempotency,
        }
    }
}

/// A ledger as it stands against what is asked of it, before anything is decided.
struct Examined {
    store: Store,
    fresh: LocalTransitionMonitor,
    policy_id: ObjectId,
    composition_id: ObjectId,
    head: Option<(ObjectId, Head)>,
}

impl Examined {
    fn read(path: impl Into<PathBuf>, policies: Vec<Policy>) -> Result<Self, String> {
        let store = Store::open(path).map_err(store_error)?;
        let composition_id = store
            .read_ref("composition/current")
            .map_err(store_error)?
            .ok_or("no composition selected: composition/current ref is missing")?;
        let composition: CompositionDescriptor =
            get_json(&store, &composition_id, ObjectKind::Composition)?;
        let fresh = LocalTransitionMonitor::new(&composition, policies)?;
        let policy_id = put_json(&store, ObjectKind::Policy, &fresh.policies)?;
        let head = match store.read_ref("monitor-head").map_err(store_error)? {
            Some(id) => {
                let head = Head::read(&store, &id)?;
                Some((id, head))
            }
            None => None,
        };
        Ok(Self {
            store,
            fresh,
            policy_id,
            composition_id,
            head,
        })
    }

    /// The recorded state under the head, with its idempotency index.
    fn state(&self, head: &Head) -> Result<LocalTransitionMonitor, String> {
        recorded(&self.store, head)
    }

    /// What stands between the ledger and what is asked of it, if anything does.
    fn change(&self) -> Result<Option<LedgerChange>, String> {
        let Some((_, head)) = &self.head else {
            return Ok(None);
        };
        let state = self.state(head)?;
        let policy_changed = *head.policy() != self.policy_id;
        let composition_changed = *head.composition() != self.composition_id
            && (!self.fresh.contracts.is_empty() || !state.states.is_empty());
        if !policy_changed && !composition_changed {
            return Ok(None);
        }
        let mut change = LedgerChange::default();
        let before: BTreeMap<String, Policy> =
            get_json(&self.store, head.policy(), ObjectKind::Policy)?;
        change.policies = differences(&before, &self.fresh.policies);
        let composed: CompositionDescriptor =
            get_json(&self.store, head.composition(), ObjectKind::Composition)?;
        let before: Contracts = composed
            .components
            .into_iter()
            .filter_map(|component| Some((component.id, component.contract?)))
            .collect();
        change.contracts = differences(&before, &self.fresh.contracts);
        for (component, contract) in &self.fresh.contracts {
            match state.states.get(component) {
                None => {
                    change
                        .started
                        .insert(component.clone(), contract.initial.clone());
                }
                Some(None) => change.unresolved.push(component.clone()),
                Some(Some(held)) if contract.states.contains(held) => {
                    change.kept.insert(component.clone(), held.clone());
                }
                Some(Some(held)) => {
                    change.unplaced.insert(component.clone(), held.clone());
                }
            }
        }
        change.dropped = state
            .states
            .keys()
            .filter(|component| !self.fresh.contracts.contains_key(*component))
            .cloned()
            .collect();
        Ok(Some(change))
    }
}

/// Reads the monitor a head stands for: its state, every event and the idempotency index.
///
/// A head that carries everything is read as it is. A format 4 head holds only a summary, so
/// the commits behind it are walked back to the nearest one that carries everything, or to the
/// start, and their events and idempotency records are put back in order. The caller verifies
/// the result: the summary names the chain's head, and a chain that does not reach it fails.
fn recorded(store: &Store, head: &Head) -> Result<LocalTransitionMonitor, String> {
    let whole = |head: &Head| -> Result<LocalTransitionMonitor, String> {
        let mut state: LocalTransitionMonitor = get_json(store, head.state(), ObjectKind::State)?;
        state.idempotency = get_json(store, head.idempotency(), ObjectKind::IdempotencyIndex)?;
        Ok(state)
    };
    let appended = |head: &Head| match head {
        Head::Transition(commit) if commit.pipeline_version > LEDGER_FORMAT => Err(format!(
            "this ledger was written in format {}, by a newer Velocity than this one, which \
             reads up to format {LEDGER_FORMAT}",
            commit.pipeline_version
        )),
        Head::Transition(commit) => Ok(commit.pipeline_version > WHOLE_STATE_FORMAT),
        Head::Carry(_) => Ok(false),
    };
    if !appended(head)? {
        return whole(head);
    }
    let mut state: LocalTransitionMonitor = get_json(store, head.state(), ObjectKind::State)?;
    state.policies = get_json(store, head.policy(), ObjectKind::Policy)?;

    // Newest first: each format 4 commit's event, and the idempotency records it made.
    let mut tail = Vec::new();
    let mut earlier = None;
    let mut behind: Option<Head> = None;
    loop {
        let Head::Transition(commit) = behind.as_ref().unwrap_or(head) else {
            return Err("an accepted change was read as a transition".into());
        };
        let request: TransitionRequest = get_json(store, &commit.request, ObjectKind::Request)?;
        let outcome: Outcome = get_json(store, &commit.outcome, ObjectKind::Outcome)?;
        let receipt: Receipt = get_json(store, &commit.receipt, ObjectKind::Receipt)?;
        let made: BTreeMap<String, IdempotencyRecord> =
            get_json(store, &commit.idempotency, ObjectKind::IdempotencyIndex)?;
        tail.push((request, outcome, receipt, made));
        let Some(parent) = commit.parent.clone() else {
            break;
        };
        let parent = Head::read(store, &parent)?;
        if !appended(&parent)? {
            earlier = Some(whole(&parent)?);
            break;
        }
        behind = Some(parent);
    }
    if let Some(mut earlier) = earlier {
        state.events = std::mem::take(&mut earlier.events);
        state.idempotency = std::mem::take(&mut earlier.idempotency);
    }
    for (request, outcome, receipt, made) in tail.into_iter().rev() {
        let previous_hash = match state.events.last() {
            Some(event) => event.hash.clone(),
            None => LocalTransitionMonitor::GENESIS.to_owned(),
        };
        state.events.push(Event {
            sequence: receipt.sequence,
            previous_hash,
            request,
            outcome,
            hash: receipt.event_hash,
        });
        state.idempotency.extend(made);
    }
    Ok(state)
}

/// The keys two maps do not agree on, and how.
fn differences<T: Serialize>(
    before: &BTreeMap<String, T>,
    now: &BTreeMap<String, T>,
) -> BTreeMap<String, String> {
    let mut found = BTreeMap::new();
    for (key, value) in now {
        match before.get(key) {
            None => found.insert(key.clone(), "added".to_owned()),
            Some(old) if digest_json(old) != digest_json(value) => {
                found.insert(key.clone(), "changed".to_owned())
            }
            Some(_) => None,
        };
    }
    for key in before.keys().filter(|key| !now.contains_key(*key)) {
        found.insert(key.clone(), "removed".to_owned());
    }
    found
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct SignedCheckpoint {
    pub monitor_head: ObjectId,
    pub active_policy: ObjectId,
    pub sequence: u64,
    pub signature: Vec<u8>,
}

/// The store-backed host for the same pipeline. Every recorded transition is published as
/// immutable objects before the `monitor-head`, `state-head` and `idempotency-head` refs advance,
/// so a restart resumes with the same state, budget and idempotency index.
pub struct StoreTransitionMonitor {
    commit_error: Option<String>,
    store: Store,
    monitor: LocalTransitionMonitor,
    policy_id: ObjectId,
    composition_id: ObjectId,
    head: Option<ObjectId>,
    idempotency_head: Option<ObjectId>,
}

impl StoreTransitionMonitor {
    /// Opens the monitor over a store whose `composition/current` ref is already selected, for
    /// example by `cargo velocity bootstrap` or `CompositionDescriptor::select`.
    ///
    /// A ledger that holds history refuses to open under policies, or stateful contracts, other
    /// than the ones that history was recorded under. [`Self::pending_change`] says what
    /// differs and [`Self::carry_forward`] records a person's acceptance of it.
    pub fn open(path: impl Into<PathBuf>, policies: Vec<Policy>) -> Result<Self, String> {
        let examined = Examined::read(path, policies)?;
        if let Some((_, Head::Carry(carry))) = &examined.head {
            settle_refs(&examined.store, carry)?;
        }
        let Examined {
            store,
            fresh,
            policy_id,
            composition_id,
            head,
        } = examined;
        match store.read_ref("active-policy").map_err(store_error)? {
            Some(id) if id == policy_id => (),
            // A ledger with no history has recorded nothing under the earlier policies.
            active if head.is_none() => store
                .compare_and_swap_ref("active-policy", active.as_ref(), &policy_id)
                .map_err(store_error)?,
            _ => {
                return Err(
                    "active policy object differs from requested policy. Carry the ledger \
                     forward to accept the change"
                        .into(),
                );
            }
        }
        let idempotency_head = store.read_ref("idempotency-head").map_err(store_error)?;
        let monitor = match &head {
            Some((_, commit)) => {
                if *commit.policy() != policy_id {
                    return Err("monitor head belongs to another active policy".into());
                }
                let state_head = store.read_ref("state-head").map_err(store_error)?;
                if state_head.as_ref() != Some(commit.state()) {
                    return Err("state-head disagrees with monitor head".into());
                }
                if idempotency_head.as_ref() != Some(commit.idempotency()) {
                    return Err("idempotency-head disagrees with monitor head".into());
                }
                let mut state = recorded(&store, commit)?;
                if *commit.composition() != composition_id
                    && (!fresh.contracts.is_empty() || !state.states.is_empty())
                {
                    return Err("stateful composition changed. Use a new ledger or carry this one forward to accept the change".into());
                }
                state.contracts = fresh.contracts.clone();
                state.reads = fresh.reads.clone();
                state.guards = fresh.guards.clone();
                state.verify(&state.checkpoint())?;
                state.bindings = fresh.bindings.clone();
                state
            }
            None => fresh,
        };
        Ok(Self {
            store,
            monitor,
            commit_error: None,
            policy_id,
            composition_id,
            head: head.map(|(id, _)| id),
            idempotency_head,
        })
    }

    /// What differs between the ledger at `path` and the selected composition with these
    /// policies, when that difference is why [`Self::open`] would refuse. `None` when it would
    /// not refuse for that reason.
    pub fn pending_change(
        path: impl Into<PathBuf>,
        policies: Vec<Policy>,
    ) -> Result<Option<LedgerChange>, String> {
        Examined::read(path, policies)?.change()
    }

    /// Records that a person accepts the change [`Self::pending_change`] reports, so the ledger
    /// continues under the selected composition and these policies. The history stays: the
    /// acceptance is one more entry on it, naming who accepted, why, and what changed.
    ///
    /// Budgets already used and requests already answered carry over. Every component keeps
    /// its state where its new contract still has that state; the acceptance must name a state
    /// for each one that cannot be placed. Calls prepared before the change are stale after it.
    ///
    /// This is a person's decision. Ask for it where a person answers; do not call it to get
    /// past a refusal.
    pub fn carry_forward(
        path: impl Into<PathBuf>,
        policies: Vec<Policy>,
        acceptance: &Acceptance,
    ) -> Result<CarryForward, String> {
        if acceptance.by.trim().is_empty() {
            return Err("carrying a ledger forward needs the name of who accepts it".into());
        }
        let examined = Examined::read(path, policies)?;
        let Some(change) = examined.change()? else {
            return Err("nothing to carry forward: the ledger already matches".into());
        };
        let (head_id, head) = examined.head.as_ref().expect("a change implies history");
        let fresh = &examined.fresh;
        for (component, state) in &acceptance.states {
            let Some(contract) = fresh.contracts.get(component) else {
                return Err(format!("no component {component} has a state contract"));
            };
            if !contract.states.contains(state) {
                return Err(format!(
                    "{component} has no state {state}; it has: {}",
                    contract.states.join(", ")
                ));
            }
        }
        let unnamed: Vec<&str> = change
            .unplaced
            .keys()
            .filter(|component| !acceptance.states.contains_key(*component))
            .map(String::as_str)
            .collect();
        if !unnamed.is_empty() {
            return Err(format!(
                "name the state each of these continues in: {}",
                unnamed.join(", ")
            ));
        }
        let mut states: States = change
            .kept
            .iter()
            .chain(&change.started)
            .map(|(component, state)| (component.clone(), Some(state.clone())))
            .collect();
        states.extend(
            change
                .unresolved
                .iter()
                .map(|component| (component.clone(), None)),
        );
        for (component, state) in &acceptance.states {
            states.insert(component.clone(), Some(state.clone()));
        }
        let mut state = examined.state(head)?;
        state
            .used
            .retain(|transition, _| fresh.policies.contains_key(transition));
        state.policies = fresh.policies.clone();
        state.contracts = fresh.contracts.clone();
        state.reads = fresh.reads.clone();
        state.guards = fresh.guards.clone();
        state.carried = Some(Carried {
            after: state.events.len() as u64,
            states: states.clone(),
        });
        state.states = states;
        state.state_version += 1;
        state.verify(&state.checkpoint())?;
        let store = &examined.store;
        let carry = CarryForward {
            parent: head_id.clone(),
            from_policy: head.policy().clone(),
            policy: examined.policy_id.clone(),
            from_composition: head.composition().clone(),
            composition: examined.composition_id.clone(),
            // An accepted change carries everything up to itself, so what follows it can be
            // read without going further back.
            state: put_json(store, ObjectKind::State, &state)?,
            idempotency: put_json(store, ObjectKind::IdempotencyIndex, &state.idempotency)?,
            accepted_by: acceptance.by.clone(),
            reason: acceptance.reason.clone(),
            change,
        };
        let id = put_json(store, ObjectKind::CarryForward, &carry)?;
        store
            .compare_and_swap_ref("monitor-head", Some(head_id), &id)
            .map_err(store_error)?;
        settle_refs(store, &carry)?;
        Ok(carry)
    }

    /// Every accepted change on this ledger's history, oldest first.
    pub fn carried_forward(&self) -> Result<Vec<CarryForward>, String> {
        let mut found = Vec::new();
        let mut cursor = self.head.clone();
        while let Some(id) = cursor {
            cursor = match Head::read(&self.store, &id)? {
                Head::Transition(commit) => commit.parent,
                Head::Carry(carry) => {
                    let parent = carry.parent.clone();
                    found.push(*carry);
                    Some(parent)
                }
            };
        }
        found.reverse();
        Ok(found)
    }

    pub fn component_state(&self, component: &str) -> Result<Option<&str>, Denial> {
        self.monitor.component_state(component)
    }

    pub fn events(&self) -> &[Event] {
        self.monitor.events()
    }

    /// Verifies the in-memory hash chain against its own head.
    pub fn verify(&self) -> Result<(), String> {
        self.monitor.verify(&self.monitor.checkpoint())
    }

    /// Publishes the newest event and the state it produced, then advances the refs.
    fn commit(&mut self) -> Result<(), String> {
        let event = self.monitor.events.last().ok_or("no event to commit")?;
        let receipt = Receipt {
            sequence: event.sequence,
            event_hash: event.hash.clone(),
            chain_head: event.hash.clone(),
            state_version: self.monitor.state_version,
        };
        let prior_head = self.head.clone();
        let prior_state = prior_head
            .as_ref()
            .map(|id| parent_state(&self.store, id))
            .transpose()?;
        let request_id = put_json(&self.store, ObjectKind::Request, &event.request)?;
        let outcome_id = put_json(&self.store, ObjectKind::Outcome, &event.outcome)?;
        let receipt_id = put_json(&self.store, ObjectKind::Receipt, &receipt)?;
        // What this transition added, and no more: see `LEDGER_FORMAT`.
        let summary = StateSummary {
            states: &self.monitor.states,
            policies: BTreeMap::new(),
            used: &self.monitor.used,
            head: &self.monitor.head,
            events: [],
            state_version: self.monitor.state_version,
            carried: self.monitor.carried.as_ref(),
        };
        let state_id = put_json(&self.store, ObjectKind::State, &summary)?;
        let made: BTreeMap<&str, &IdempotencyRecord> = self
            .monitor
            .idempotency
            .get_key_value(&event.request.idempotency_key)
            .filter(|(_, record)| record.receipt.sequence == event.sequence)
            .map(|(key, record)| (key.as_str(), record))
            .into_iter()
            .collect();
        let idempotency_id = put_json(&self.store, ObjectKind::IdempotencyIndex, &made)?;
        let commit = TransitionCommit {
            parent: prior_head.clone(),
            policy: self.policy_id.clone(),
            composition: self.composition_id.clone(),
            state: state_id.clone(),
            request: request_id,
            outcome: outcome_id,
            receipt: receipt_id,
            idempotency: idempotency_id.clone(),
            pipeline_version: LEDGER_FORMAT,
        };
        let commit_id = put_json(&self.store, ObjectKind::TransitionCommit, &commit)?;
        self.store
            .compare_and_swap_ref("monitor-head", prior_head.as_ref(), &commit_id)
            .map_err(store_error)?;
        self.store
            .compare_and_swap_ref("state-head", prior_state.as_ref(), &state_id)
            .map_err(store_error)?;
        self.store
            .compare_and_swap_ref(
                "idempotency-head",
                self.idempotency_head.as_ref(),
                &idempotency_id,
            )
            .map_err(store_error)?;
        self.head = Some(commit_id);
        self.idempotency_head = Some(idempotency_id);
        Ok(())
    }

    /// Walks every commit reachable from `monitor-head` and checks that its objects exist, belong
    /// to the active policy, and agree with the state and idempotency refs.
    pub fn verify_store(&self) -> Result<(), String> {
        let active_policy = self
            .store
            .read_ref("active-policy")
            .map_err(store_error)?
            .ok_or("missing active-policy ref")?;
        if active_policy != self.policy_id {
            return Err("active policy ref changed".into());
        }
        let mut cursor = self.store.read_ref("monitor-head").map_err(store_error)?;
        let state_head = self.store.read_ref("state-head").map_err(store_error)?;
        let idempotency_head = self
            .store
            .read_ref("idempotency-head")
            .map_err(store_error)?;
        let mut first = true;
        // The policy each commit must have been recorded under. It is the active one until the
        // walk passes an accepted change, and what that change replaced before it.
        let mut governing = active_policy;
        while let Some(id) = cursor {
            let commit = Head::read(&self.store, &id)?;
            if *commit.policy() != governing {
                return Err("commit policy differs from active-policy".into());
            }
            self.store.get(commit.composition()).map_err(store_error)?;
            self.store.get(commit.state()).map_err(store_error)?;
            self.store.get(commit.idempotency()).map_err(store_error)?;
            if first {
                if state_head.as_ref() != Some(commit.state()) {
                    return Err("state-head disagrees with monitor head".into());
                }
                if idempotency_head.as_ref() != Some(commit.idempotency()) {
                    return Err("idempotency-head disagrees with monitor head".into());
                }
                first = false;
            }
            cursor = match commit {
                Head::Transition(commit) => {
                    self.store.get(&commit.request).map_err(store_error)?;
                    self.store.get(&commit.outcome).map_err(store_error)?;
                    self.store.get(&commit.receipt).map_err(store_error)?;
                    commit.parent
                }
                Head::Carry(carry) => {
                    self.store
                        .get(&carry.from_composition)
                        .map_err(store_error)?;
                    governing = carry.from_policy;
                    Some(carry.parent)
                }
            };
        }
        if first && (state_head.is_some() || idempotency_head.is_some()) {
            return Err("empty monitor history has state or idempotency refs".into());
        }
        Ok(())
    }

    pub fn sign_checkpoint(&self, key: &SigningKey) -> Result<SignedCheckpoint, String> {
        self.verify_store()?;
        let monitor_head = self
            .head
            .clone()
            .ok_or("cannot checkpoint empty monitor history")?;
        let sequence = self.monitor.events.len() as u64;
        let message = checkpoint_message(&monitor_head, &self.policy_id, sequence);
        let signature = key.sign(&message).to_bytes().to_vec();
        Ok(SignedCheckpoint {
            monitor_head,
            active_policy: self.policy_id.clone(),
            sequence,
            signature,
        })
    }

    pub fn verify_checkpoint(
        &self,
        checkpoint: &SignedCheckpoint,
        key: &VerifyingKey,
    ) -> Result<(), String> {
        self.verify_store()?;
        if self.head.as_ref() != Some(&checkpoint.monitor_head) {
            return Err("checkpoint does not name current monitor head".into());
        }
        if checkpoint.active_policy != self.policy_id {
            return Err("checkpoint policy differs from active policy".into());
        }
        if checkpoint.sequence != self.monitor.events.len() as u64 {
            return Err("checkpoint sequence differs from monitor history".into());
        }
        let signature = Signature::from_slice(&checkpoint.signature)
            .map_err(|error| format!("invalid checkpoint signature: {error}"))?;
        key.verify(
            &checkpoint_message(
                &checkpoint.monitor_head,
                &checkpoint.active_policy,
                checkpoint.sequence,
            ),
            &signature,
        )
        .map_err(|error| format!("checkpoint signature verification: {error}"))
    }
}

// The inner future settles first on drop. Publish that decision even when the
// caller aborts the task. A failed publication must block later operations.
struct Publication<'a> {
    host: &'a mut StoreTransitionMonitor,
    recorded: usize,
    done: bool,
}
impl<'a> Publication<'a> {
    fn new(host: &'a mut StoreTransitionMonitor) -> Result<Self, TransitionError> {
        if let Some(error) = &host.commit_error {
            return Err(TransitionError::Monitor(error.clone()));
        }
        Ok(Self {
            recorded: host.monitor.events.len(),
            host,
            done: false,
        })
    }
    fn publish(&mut self) -> Result<(), TransitionError> {
        if self.done {
            return Ok(());
        }
        self.done = true;
        if self.host.monitor.events.len() > self.recorded {
            self.host.commit().map_err(|error| {
                let message = format!("commit evidence: {error}");
                self.host.commit_error = Some(message.clone());
                TransitionError::Monitor(message)
            })?;
        }
        Ok(())
    }
}
impl Drop for Publication<'_> {
    fn drop(&mut self) {
        let _ = self.publish();
    }
}

impl AsyncTransitionMonitor for StoreTransitionMonitor {
    async fn around_async<I, O, E, F>(
        &mut self,
        spec: &TransitionSpec,
        invocation: &Invocation,
        input: &I,
        join_point: F,
    ) -> Result<TransitionReceipt<O>, TransitionError>
    where
        I: Serialize,
        O: Serialize + DeserializeOwned,
        E: Into<PortFailure>,
        F: Future<Output = Result<O, E>>,
    {
        let mut publication = Publication::new(self)?;
        let result = publication
            .host
            .monitor
            .around_async(spec, invocation, input, join_point)
            .await;
        publication.publish()?;
        result
    }
}
impl TransitionMonitor for StoreTransitionMonitor {
    fn component_contract(&self, component: &str) -> Option<&Contract> {
        self.monitor.contracts.get(component)
    }

    fn around<I, O, E, F>(
        &mut self,
        spec: &TransitionSpec,
        invocation: &Invocation,
        input: &I,
        join_point: F,
    ) -> Result<TransitionReceipt<O>, TransitionError>
    where
        I: Serialize,
        O: Serialize + DeserializeOwned,
        E: Into<PortFailure>,
        F: FnOnce() -> Result<O, E>,
    {
        let mut publication = Publication::new(self)?;
        let result = publication
            .host
            .monitor
            .around(spec, invocation, input, join_point);
        publication.publish()?;
        result
    }

    fn state_version(&self) -> u64 {
        self.monitor.state_version()
    }

    fn checkpoint(&self) -> Checkpoint {
        self.monitor.checkpoint()
    }
}

fn checkpoint_message(head: &ObjectId, policy: &ObjectId, sequence: u64) -> Vec<u8> {
    format!(
        "velocity.checkpoint.v1\nhead={}\npolicy={}\nsequence={sequence}",
        head.as_str(),
        policy.as_str()
    )
    .into_bytes()
}

fn parent_state(store: &Store, commit_id: &ObjectId) -> Result<ObjectId, String> {
    Ok(Head::read(store, commit_id)?.state().clone())
}

/// Moves the refs that follow `monitor-head` to what an accepted change recorded. `monitor-head`
/// moves first, so doing this again finishes a change that was interrupted after it.
fn settle_refs(store: &Store, carry: &CarryForward) -> Result<(), String> {
    for (name, wanted) in [
        ("state-head", &carry.state),
        ("idempotency-head", &carry.idempotency),
        ("active-policy", &carry.policy),
    ] {
        let held = store.read_ref(name).map_err(store_error)?;
        if held.as_ref() != Some(wanted) {
            store
                .compare_and_swap_ref(name, held.as_ref(), wanted)
                .map_err(store_error)?;
        }
    }
    Ok(())
}

fn put_json<T: Serialize>(store: &Store, kind: ObjectKind, value: &T) -> Result<ObjectId, String> {
    let payload =
        serde_json::to_vec(value).map_err(|error| format!("encode store object: {error}"))?;
    store.put(&Object { kind, payload }).map_err(store_error)
}

fn get_json<T: for<'a> Deserialize<'a>>(
    store: &Store,
    id: &ObjectId,
    kind: ObjectKind,
) -> Result<T, String> {
    let object = store.get(id).map_err(store_error)?;
    if object.kind != kind {
        return Err("store object has unexpected kind".into());
    }
    serde_json::from_slice(&object.payload).map_err(|error| format!("decode store object: {error}"))
}

fn store_error(error: StoreError) -> String {
    error.to_string()
}

/// An explicit graph is conservative by construction: an affected node pulls every reverse dependent.
#[derive(Default)]
pub struct VerificationGraph {
    dependencies: BTreeMap<String, BTreeSet<String>>,
}

impl VerificationGraph {
    pub fn link(&mut self, node: impl Into<String>, dependency: impl Into<String>) {
        self.dependencies
            .entry(node.into())
            .or_default()
            .insert(dependency.into());
    }

    pub fn affected_from(&self, changed: &str) -> BTreeSet<String> {
        let mut affected = BTreeSet::from([changed.to_owned()]);
        loop {
            let next: BTreeSet<String> = self
                .dependencies
                .iter()
                .filter(|(_, deps)| deps.iter().any(|dep| affected.contains(dep)))
                .map(|(node, _)| node.clone())
                .collect();
            let before = affected.len();
            affected.extend(next);
            if affected.len() == before {
                return affected;
            }
        }
    }
}

fn event_hash(
    sequence: u64,
    previous: &str,
    request: &TransitionRequest,
    outcome: &Outcome,
) -> String {
    digest_json(&("velocity.event.v2", sequence, previous, request, outcome))
}

/// Hashes the JSON encoding of a monitor-owned value. These are plain structs of strings and
/// integers with a fixed field order, so the encoding is deterministic and cannot fail.
fn digest_json<T: Serialize>(value: &T) -> String {
    sha256_hex(&serde_json::to_vec(value).expect("monitor-owned value encodes as JSON"))
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::fs;

    #[derive(Serialize)]
    struct SignRelease {
        artifact: String,
    }

    fn policy() -> Policy {
        Policy {
            id: "release.sign".into(),
            transition: "release.sign.v1".into(),
            capability: "crypto.sign".into(),
            required_approval: Some("release-manager".into()),
            request_limit: Some(1),
            hashes_only: false,
            approval_unless: Vec::new(),
            denied_when: Vec::new(),
        }
    }

    fn binding() -> BindingDescriptor {
        BindingDescriptor {
            component: "ReleaseService".into(),
            port: "crypto.signer".into(),
            implementation: "KnownVectorSigner".into(),
            crate_name: "velocity-test".into(),
            crate_version: "0.1.0".into(),
            feature_hash: "vectors-v1".into(),
            mode: BindingMode::KnownVector,
            dispatch: DispatchMode::Static,
            lifecycle: Lifecycle::Transient,
            thread_safety: ThreadSafety::SendSync,
        }
    }

    fn spec() -> TransitionSpec {
        TransitionSpec {
            id: "release.sign.v1",
            component: "ReleaseService",
            port: "crypto.signer",
            policy: "release.sign",
            capability: "crypto.sign",
        }
    }

    fn invocation(approval: Option<&str>) -> Invocation {
        Invocation {
            request_id: "req-1".into(),
            idempotency_key: "idem-1".into(),
            artifact: "artifact-a".into(),
            approval: approval.map(str::to_owned),
            expected_state_version: 0,
        }
    }

    fn input() -> SignRelease {
        SignRelease {
            artifact: "artifact-a".into(),
        }
    }

    fn composition() -> CompositionDescriptor {
        CompositionDescriptor {
            id: "release-test".into(),
            components: vec![ComponentDescriptor {
                contract: None,
                id: "ReleaseService".into(),
                required_ports: vec!["crypto.signer".into()],
                transitions: vec!["release.sign.v1".into()],
                reads: Vec::new(),
            }],
            ports: vec![PortDescriptor {
                id: "crypto.signer".into(),
                contract: "Signer".into(),
                dispatch: DispatchMode::Static,
                lifecycle: Lifecycle::Transient,
                thread_safety: ThreadSafety::SendSync,
            }],
            bindings: vec![binding()],
            policy_hash: "policy-v1".into(),
            guards: Vec::new(),
        }
    }

    fn monitor() -> LocalTransitionMonitor {
        LocalTransitionMonitor::new(&composition(), vec![policy()])
            .expect("valid composition and policies")
    }

    /// Opens a store-backed monitor, selecting the test composition on first use.
    fn store_monitor(
        path: &std::path::Path,
        policy: Policy,
    ) -> Result<StoreTransitionMonitor, String> {
        let store = Store::open(path).expect("open store");
        if store
            .read_ref("composition/current")
            .expect("read ref")
            .is_none()
        {
            composition()
                .select(&store, None)
                .expect("select composition");
        }
        StoreTransitionMonitor::open(path, vec![policy])
    }

    fn sign(
        monitor: &mut impl TransitionMonitor,
        spec: &TransitionSpec,
        invocation: &Invocation,
        calls: &Cell<u64>,
    ) -> Result<TransitionReceipt<String>, TransitionError> {
        monitor.around(spec, invocation, &input(), || {
            calls.set(calls.get() + 1);
            Ok::<_, String>("signature-a".to_owned())
        })
    }

    fn denial(result: Result<TransitionReceipt<String>, TransitionError>) -> Denial {
        match result {
            Err(TransitionError::Denied { reason, .. }) => reason,
            other => panic!("expected a denial, got {other:?}"),
        }
    }

    fn temp_path(name: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!("velocity-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        path
    }

    #[test]
    fn async_authority_follows_polls_across_threads() {
        use std::task::{Context, Poll, Waker};
        let mut monitor = monitor();
        let (spec, invocation, input) = (spec(), invocation(Some("release-manager")), input());
        let mut first = true;
        let body = std::future::poll_fn(|_| {
            port_entered("crypto.signer", "sign");
            if std::mem::take(&mut first) {
                Poll::Pending
            } else {
                Poll::Ready(Ok::<_, String>("signed".to_owned()))
            }
        });
        {
            let mut future = Box::pin(monitor.around_async(&spec, &invocation, &input, body));
            let mut cx = Context::from_waker(Waker::noop());
            assert!(future.as_mut().poll(&mut cx).is_pending());
            OPEN_PORTS.with(|ports| assert!(ports.borrow().is_empty()));
            std::thread::scope(|scope| {
                scope
                    .spawn(move || {
                        let mut cx = Context::from_waker(Waker::noop());
                        assert!(matches!(future.as_mut().poll(&mut cx), Poll::Ready(Ok(_))));
                        OPEN_PORTS.with(|ports| assert!(ports.borrow().is_empty()));
                    })
                    .join()
                    .unwrap();
            });
        }
        assert_eq!(monitor.state_version(), 1);
        assert_eq!(monitor.events().len(), 1);
    }

    #[test]
    fn async_denial_and_unpolled_drop_never_start_work() {
        let mut monitor = monitor();
        drop(monitor.around_async(
            &spec(),
            &invocation(Some("release-manager")),
            &input(),
            never_result(),
        ));
        assert!(monitor.events().is_empty());
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        let result = std::pin::pin!(monitor.around_async(
            &spec(),
            &invocation(None),
            &input(),
            never_result()
        ))
        .as_mut()
        .poll(&mut cx);
        assert!(matches!(
            result,
            std::task::Poll::Ready(Err(TransitionError::Denied {
                reason: Denial::Approval,
                ..
            }))
        ));
        async fn never_result() -> Result<String, String> {
            panic!("unauthorized body polled")
        }
    }

    #[test]
    fn interrupted_async_call_survives_store_reopen() {
        let path = temp_path("async-interruption");
        let request = invocation(Some("release-manager"));
        {
            let mut host = store_monitor(&path, policy()).unwrap();
            let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
            assert!(
                std::pin::pin!(host.around_async(
                    &spec(),
                    &request,
                    &input(),
                    std::future::pending::<Result<String, String>>()
                ))
                .as_mut()
                .poll(&mut cx)
                .is_pending()
            );
            assert_eq!(host.events().len(), 1);
            assert_eq!(host.state_version(), 0);
        }
        let mut host = store_monitor(&path, policy()).unwrap();
        let calls = Cell::new(0);
        assert!(matches!(
            sign(&mut host, &spec(), &request, &calls),
            Err(TransitionError::Unknown { .. })
        ));
        assert_eq!(host.events().len(), 1);
        let mut next = request;
        next.idempotency_key = "next".into();
        assert_eq!(
            denial(sign(&mut host, &spec(), &next, &calls)),
            Denial::Budget
        );
        assert_eq!(calls.get(), 0);
        host.verify().unwrap();
        fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn input_json_has_sorted_keys_at_every_depth() {
        #[derive(Serialize)]
        struct Unordered {
            zebra: u8,
            apple: Inner,
        }
        #[derive(Serialize)]
        struct Inner {
            pear: u8,
            fig: u8,
        }
        let value = Unordered {
            zebra: 1,
            apple: Inner { pear: 2, fig: 3 },
        };
        let input = TransitionInput::new()
            .with("value", &vec![value])
            .expect("encodes");
        assert_eq!(
            serde_json::to_string(&input).expect("serializes"),
            r#"{"value":[{"apple":{"fig":3,"pear":2},"zebra":1}]}"#
        );
    }

    #[test]
    fn a_policy_can_keep_values_out_of_the_trace() {
        let mut policy = policy();
        policy.hashes_only = true;
        let mut monitor =
            LocalTransitionMonitor::new(&composition(), vec![policy]).expect("monitor");
        let call = invocation(Some("release-manager"));
        monitor
            .around(&spec(), &call, &"the secret", || {
                Ok::<_, String>("the signature".to_owned())
            })
            .expect("applied");
        let trace = monitor.trace();
        let outline = trace["outline"].as_str().expect("outline");
        let lines: Vec<&str> = outline.lines().collect();
        assert_eq!(lines.len(), 3, "{outline}");
        assert!(lines[1].starts_with("    in  sha256:") && lines[2].starts_with("    out sha256:"));
        assert!(!outline.contains("secret") && !outline.contains("signature"));

        let yaml = "version: v1\npolicies:\n  - id: release.sign\n    transition: release.sign.v1\n    capabilities: [crypto.sign]\n    requires:\n      approvals: []\n    budgets:\n      requests:\n        limit: 1\n        window: run\n    trace: hashes\n";
        assert!(
            compile_policy_yaml(yaml)
                .expect("compiles")
                .policy
                .hashes_only
        );
        let plain = yaml.replace("    trace: hashes\n", "");
        let plain = compile_policy_yaml(&plain).expect("compiles").policy;
        assert!(!plain.hashes_only);
        // A policy that does not use the option hashes as it did before the option existed.
        assert!(
            !serde_json::to_string(&plain)
                .expect("json")
                .contains("hashes_only")
        );
        assert!(compile_policy_yaml(&yaml.replace("hashes", "none")).is_err());
    }

    #[test]
    fn a_long_value_is_cut_in_the_trace_and_keeps_its_hash() {
        let long = "x".repeat(500);
        let cut = shown_value(Some(&long), "0123456789abcdef");
        assert!(cut.starts_with(&"x".repeat(200)) && cut.ends_with("… sha256:0123456789ab"));
        assert_eq!(shown_value(Some("\"short\""), "0123"), "\"short\"");
        assert_eq!(shown_value(None, "0123456789abcdef"), "sha256:0123456789ab");
    }

    #[test]
    fn a_monitor_trace_records_each_decision_without_request_ids() {
        let mut monitor = monitor();
        let run = |monitor: &mut LocalTransitionMonitor, request: &str, approval| {
            let mut call = invocation(approval);
            call.request_id = request.into();
            call.idempotency_key = request.into();
            call.expected_state_version = monitor.state_version();
            let _ = monitor.around(&spec(), &call, &"artifact", || {
                Ok::<_, String>("signed".to_owned())
            });
        };
        run(&mut monitor, "first", None);
        run(&mut monitor, "second", Some("release-manager"));
        let trace = monitor.trace();
        assert_eq!(trace["kind"], "monitor");
        assert_eq!(trace["transitions"], serde_json::json!([spec().id]));
        let outline = trace["outline"].as_str().expect("outline");
        let lines: Vec<&str> = outline.lines().collect();
        assert_eq!(lines.len(), 5, "{outline}");
        assert!(
            lines[0].contains("approval=none") && lines[0].contains("-> denied: Approval"),
            "{outline}"
        );
        assert_eq!(lines[1], "    in  \"artifact\"", "{outline}");
        assert!(
            lines[2].contains("approval=release-manager") && lines[2].ends_with("-> applied"),
            "{outline}"
        );
        assert_eq!(lines[3], "    in  \"artifact\"", "{outline}");
        assert_eq!(lines[4], "    out \"signed\"", "{outline}");
        assert!(
            !outline.contains("first") && !outline.contains("second"),
            "{outline}"
        );

        let directory = std::env::temp_dir().join(format!("velocity-trace-{}", std::process::id()));
        std::fs::create_dir_all(&directory).expect("create");
        let path = monitor
            .export_trace_to(&directory, "monitor.example")
            .expect("export");
        let read: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).expect("read")).expect("json");
        assert_eq!(read, trace);
        std::fs::remove_dir_all(&directory).expect("clean up");
    }

    #[test]
    fn a_session_gives_each_call_a_fresh_request_at_the_current_state_version() {
        let monitor = LocalTransitionMonitor::new(&composition(), vec![policy()]).expect("valid");
        let mut session = Session::new("sitting-1", "app@1");
        let first = session.invocation(&monitor, "sign");
        let second = session
            .invocation(&monitor, "sign")
            .approved_by("treasurer");
        assert_eq!(first.request_id, "sitting-1/sign-1");
        assert_eq!(second.request_id, "sitting-1/sign-2");
        assert_eq!(first.expected_state_version, monitor.state_version());
        assert_eq!(first.approval, None);
        assert_eq!(second.approval.as_deref(), Some("treasurer"));
    }

    #[test]
    fn a_policy_tests_the_input_to_waive_an_approval_or_deny_the_call() {
        let yaml = "version: v1\npolicies:\n  - id: release.sign\n    transition: release.sign.v1\n    capabilities: [crypto.sign]\n    requires:\n      approvals: [release-manager]\n      unless:\n        - input: command.0\n          one_of: [cargo, ls]\n    denies:\n      - input: command.1\n        starts_with: publish\n      - input: place\n        equals: {env: prod}\n";
        let compiled = compile_policy_yaml(yaml).expect("policy compiles");
        let policy = compiled.policy.clone();
        // A policy that tests nothing is written, and so hashed, as it was before conditions.
        assert!(
            !serde_json::to_string(&self::policy())
                .unwrap()
                .contains("unless")
        );
        assert_eq!(
            policy.denied_when[0].to_string(),
            "command.1 starts with \"publish\""
        );
        let composition = composition();
        let mut monitor = LocalTransitionMonitor::new(&composition, vec![policy.clone()]).unwrap();
        let mut number = 0;
        let mut call = |monitor: &mut LocalTransitionMonitor,
                        approval: Option<&str>,
                        input: serde_json::Value| {
            number += 1;
            let mut call = invocation(approval);
            call.request_id = format!("req-{number}");
            call.idempotency_key = format!("idem-{number}");
            call.expected_state_version = monitor.state_version();
            assert_eq!(policy.approval_for(&input).is_some(), {
                input["command"][0] != "cargo" && input["command"][0] != "ls"
            });
            monitor.around(&spec(), &call, &input, || Ok::<_, String>("ran".to_owned()))
        };
        let json =
            |command: &[&str]| serde_json::json!({"command": command, "place": {"env": "dev"}});

        // Waived for the commands the policy names, needed for every other.
        call(&mut monitor, None, json(&["cargo", "test"])).expect("no approval is needed");
        assert_eq!(
            denial(call(&mut monitor, None, json(&["rm", "-rf"]))),
            Denial::Approval
        );
        call(&mut monitor, Some("release-manager"), json(&["rm", "-rf"])).expect("approved");
        // A position the input does not have is not a match.
        assert_eq!(
            denial(call(&mut monitor, None, json(&[]))),
            Denial::Approval
        );

        // Denied whatever approval it carries, and the denial names the rule.
        assert_eq!(
            denial(call(
                &mut monitor,
                Some("release-manager"),
                json(&["cargo", "publish"])
            )),
            Denial::InputDenied {
                condition: "command.1 starts with \"publish\"".into()
            }
        );
        let prod = serde_json::json!({"command": ["ls"], "place": {"env": "prod"}});
        assert_eq!(
            denial(call(&mut monitor, None, prod)),
            Denial::InputDenied {
                condition: "place equals {\"env\":\"prod\"}".into()
            }
        );
        // A rule about a parameter the transition does not have denies: it cannot be read.
        assert!(matches!(
            denial(call(
                &mut monitor,
                None,
                serde_json::json!({"command": ["ls"]})
            )),
            Denial::InputDenied { .. }
        ));
        monitor.verify(&monitor.checkpoint()).unwrap();

        for (bad, says) in [
            (
                "    requires:\n      unless:\n        - input: a\n          equals: 1\n",
                "no approval for it to waive",
            ),
            ("    denies:\n      - input: a\n", "exactly one of"),
            (
                "    denies:\n      - input: a\n        equals: 1\n        starts_with: b\n",
                "exactly one of",
            ),
            (
                "    denies:\n      - input: a..b\n        equals: 1\n",
                "malformed input path",
            ),
        ] {
            let yaml = format!("version: v1\npolicies:\n  - transition: release.sign.v1\n{bad}");
            let error = compile_policy_yaml(&yaml).unwrap_err();
            assert!(error.contains(says), "{error}");
        }
    }

    #[test]
    fn a_policy_without_an_approval_runs_on_budget_alone() {
        let yaml = "version: v1\npolicies:\n  - id: release.sign\n    transition: release.sign.v1\n    capabilities: [crypto.sign]\n    requires:\n      approvals: []\n    budgets:\n      requests:\n        limit: 1\n        window: run\n";
        let open = compile_policy_yaml(yaml).expect("policy compiles").policy;
        assert_eq!(open.required_approval, None);
        let mut monitor =
            LocalTransitionMonitor::new(&composition(), vec![open]).expect("valid policy");
        let sign = || Ok::<_, String>("signature".to_owned());
        monitor
            .around(&spec(), &invocation(None), &input(), sign)
            .expect("no approval is needed");
        // The budget still applies.
        let mut second = invocation(None);
        second.request_id = "req-2".into();
        second.idempotency_key = "idem-2".into();
        second.expected_state_version = monitor.state_version();
        let error = monitor
            .around(&spec(), &second, &input(), sign)
            .expect_err("budget is spent");
        assert!(matches!(
            error,
            TransitionError::Denied {
                reason: Denial::Budget,
                ..
            }
        ));
    }

    #[test]
    fn denial_is_recorded_and_explains_the_missing_approval() {
        let mut monitor = monitor();
        let calls = Cell::new(0);
        let result = sign(&mut monitor, &spec(), &invocation(None), &calls);
        assert_eq!(denial(result), Denial::Approval);
        assert_eq!(calls.get(), 0);
        assert_eq!(monitor.events().len(), 1);
        assert!(monitor.verify(&monitor.checkpoint()).is_ok());
    }

    #[test]
    fn applied_transition_returns_the_binding_and_consumes_the_budget() {
        let mut monitor = monitor();
        let calls = Cell::new(0);
        let receipt = sign(
            &mut monitor,
            &spec(),
            &invocation(Some("release-manager")),
            &calls,
        )
        .expect("approved join point runs");
        assert_eq!(receipt.output, "signature-a");
        assert_eq!(receipt.binding, binding());
        assert_eq!(receipt.evidence.sequence, 1);
        assert_eq!(receipt.evidence.state_version, 1);

        let mut second = invocation(Some("release-manager"));
        second.request_id = "req-2".into();
        second.idempotency_key = "idem-2".into();
        second.expected_state_version = 1;
        assert_eq!(
            denial(sign(&mut monitor, &spec(), &second, &calls)),
            Denial::Budget
        );
        assert_eq!(calls.get(), 1);
        assert!(monitor.verify(&monitor.checkpoint()).is_ok());
    }

    #[test]
    fn duplicate_request_reuses_the_receipt_without_running_the_join_point_again() {
        let mut monitor = monitor();
        let calls = Cell::new(0);
        let request = invocation(Some("release-manager"));
        let first = sign(&mut monitor, &spec(), &request, &calls);
        let second = sign(&mut monitor, &spec(), &request, &calls);
        assert!(first.is_ok());
        assert_eq!(first, second);
        assert_eq!(calls.get(), 1);
        assert_eq!(monitor.events().len(), 1);
    }

    #[test]
    fn reused_idempotency_key_with_a_different_request_is_a_conflict() {
        let mut monitor = monitor();
        let calls = Cell::new(0);
        sign(
            &mut monitor,
            &spec(),
            &invocation(Some("release-manager")),
            &calls,
        )
        .expect("first request applies");
        let mut other = invocation(Some("release-manager"));
        other.artifact = "artifact-b".into();
        assert_eq!(
            denial(sign(&mut monitor, &spec(), &other, &calls)),
            Denial::IdempotencyConflict
        );
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn stale_state_does_not_run_the_join_point() {
        let mut monitor = monitor();
        let calls = Cell::new(0);
        let mut stale = invocation(Some("release-manager"));
        stale.expected_state_version = 1;
        assert_eq!(
            denial(sign(&mut monitor, &spec(), &stale, &calls)),
            Denial::StateConflict
        );
        assert_eq!(calls.get(), 0);
    }

    #[test]
    fn requests_outside_the_policy_are_denied_before_the_join_point() {
        let calls = Cell::new(0);
        let approved = invocation(Some("release-manager"));

        let mut wrong_capability = spec();
        wrong_capability.capability = "crypto.export-key";
        assert_eq!(
            denial(sign(&mut monitor(), &wrong_capability, &approved, &calls)),
            Denial::Capability
        );

        let mut wrong_policy = spec();
        wrong_policy.policy = "release.other";
        assert_eq!(
            denial(sign(&mut monitor(), &wrong_policy, &approved, &calls)),
            Denial::Policy
        );

        let mut undeclared = spec();
        undeclared.id = "customer.delete.v1";
        assert_eq!(
            denial(sign(&mut monitor(), &undeclared, &approved, &calls)),
            Denial::UnknownTransition
        );

        let mut unbound = spec();
        unbound.port = "crypto.verifier";
        assert_eq!(
            denial(sign(&mut monitor(), &unbound, &approved, &calls)),
            Denial::Unbound
        );
        assert_eq!(calls.get(), 0);
    }

    #[test]
    fn rejected_and_unknown_outcomes_are_recorded_without_advancing_state() {
        let mut rejecting = monitor();
        let calls = Cell::new(0);
        let request = invocation(Some("release-manager"));
        let reject = |monitor: &mut LocalTransitionMonitor| {
            monitor.around(&spec(), &request, &input(), || {
                calls.set(calls.get() + 1);
                Err::<String, _>("key disabled")
            })
        };
        let first = reject(&mut rejecting);
        assert!(matches!(
            &first,
            Err(TransitionError::Rejected { reason, evidence })
                if reason == "key disabled" && evidence.state_version == 0
        ));
        // A retry replays the recorded rejection instead of calling the port again.
        assert_eq!(reject(&mut rejecting), first);
        assert_eq!(calls.get(), 1);
        assert_eq!(rejecting.state_version(), 0);

        let mut unknown = monitor();
        let result: Result<TransitionReceipt<String>, _> =
            unknown.around(&spec(), &request, &input(), || {
                Err(PortFailure::Unknown("signer timed out".into()))
            });
        assert!(matches!(result, Err(TransitionError::Unknown { .. })));
        assert_eq!(unknown.state_version(), 0);
        // The attempt still consumed the budget, because the effect may have happened.
        let mut retry = request.clone();
        retry.request_id = "req-2".into();
        retry.idempotency_key = "idem-2".into();
        assert_eq!(
            denial(sign(&mut unknown, &spec(), &retry, &calls)),
            Denial::Budget
        );
        assert!(unknown.verify(&unknown.checkpoint()).is_ok());
    }

    #[test]
    fn altered_evidence_fails_verification() {
        let mut monitor = monitor();
        let calls = Cell::new(0);
        sign(&mut monitor, &spec(), &invocation(None), &calls).expect_err("denied");
        let checkpoint = monitor.checkpoint();
        monitor.events[0].request.approval = Some("release-manager".into());
        assert!(
            monitor
                .verify(&checkpoint)
                .unwrap_err()
                .contains("tampered")
        );
    }

    #[test]
    fn one_transition_cannot_have_two_policies() {
        assert!(LocalTransitionMonitor::new(&composition(), vec![policy(), policy()]).is_err());
    }

    #[test]
    fn composition_descriptor_selects_an_explicit_binding_in_the_store() {
        let composition = CompositionDescriptor {
            id: "release-test".into(),
            components: vec![ComponentDescriptor {
                contract: None,
                id: "ReleaseService".into(),
                required_ports: vec!["crypto.signer".into()],
                transitions: vec!["release.sign.v1".into()],
                reads: Vec::new(),
            }],
            ports: vec![PortDescriptor {
                id: "crypto.signer".into(),
                contract: "Signer".into(),
                dispatch: DispatchMode::Static,
                lifecycle: Lifecycle::Transient,
                thread_safety: ThreadSafety::SendSync,
            }],
            bindings: vec![BindingDescriptor {
                component: "ReleaseService".into(),
                port: "crypto.signer".into(),
                implementation: "KnownVectorSigner".into(),
                crate_name: "velocity-test".into(),
                crate_version: "0.1.0".into(),
                feature_hash: "ed25519-vector-v1".into(),
                mode: BindingMode::KnownVector,
                dispatch: DispatchMode::Static,
                lifecycle: Lifecycle::Transient,
                thread_safety: ThreadSafety::SendSync,
            }],
            policy_hash: "policy-v1".into(),
            guards: Vec::new(),
        };
        let path =
            std::env::temp_dir().join(format!("velocity-composition-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        let store = Store::open(&path).expect("open composition store");
        let selected = composition
            .select(&store, None)
            .expect("select composition");
        assert_eq!(
            store
                .read_ref("composition/current")
                .expect("read composition ref"),
            Some(selected)
        );
        let _ = fs::remove_dir_all(path);
    }
    #[test]
    fn changed_policy_selects_its_transition_and_test_slice() {
        let mut graph = VerificationGraph::default();
        graph.link("invoice.send.v1", "policy:finance.invoice-send");
        graph.link("test:invoice_requires_approval", "invoice.send.v1");
        graph.link("test:unrelated", "policy:other");
        let affected = graph.affected_from("policy:finance.invoice-send");
        assert_eq!(
            affected,
            BTreeSet::from([
                "invoice.send.v1".into(),
                "policy:finance.invoice-send".into(),
                "test:invoice_requires_approval".into(),
            ])
        );
    }

    #[test]
    fn yaml_compilation_yields_a_stable_typed_policy_hash() {
        let yaml = include_str!("../tests/fixtures/release.sign.yaml");
        let compiled = compile_policy_yaml(yaml).expect("policy must compile");
        assert_eq!(compiled.policy, policy());
        assert_eq!(compiled.hash, policy_hash(&compiled.policy));
    }

    #[test]
    fn yaml_compilation_refuses_unknown_fields_and_non_v01_shapes() {
        let unknown = r#"
version: v1
policies:
  - id: release.sign
    transition: release.sign.v1
    capabilities: [crypto.sign]
    requires: { approvals: [release-manager] }
    budgets: { requests: { limit: 1, window: run } }
    ambient_authority: true
"#;
        assert!(
            compile_policy_yaml(unknown)
                .unwrap_err()
                .contains("unknown field")
        );

        let no_policies = r#"
version: v1
policies: []
"#;
        assert!(
            compile_policy_yaml(no_policies)
                .unwrap_err()
                .contains("exactly one")
        );
    }

    #[test]
    fn store_monitor_survives_restart_and_advances_commit_refs() {
        let path = temp_path("store-monitor");
        let calls = Cell::new(0);
        let request = invocation(Some("release-manager"));
        let first = {
            let mut monitor = store_monitor(&path, policy()).expect("open store monitor");
            let result = sign(&mut monitor, &spec(), &request, &calls);
            monitor.verify().expect("chain verifies");
            monitor.verify_store().expect("object graph verifies");
            result
        };
        let second = {
            let mut monitor = store_monitor(&path, policy()).expect("reopen store monitor");
            assert_eq!(monitor.state_version(), 1);
            let result = sign(&mut monitor, &spec(), &request, &calls);
            // The budget also survived the restart.
            let mut next = request.clone();
            next.request_id = "req-2".into();
            next.idempotency_key = "idem-2".into();
            next.expected_state_version = 1;
            assert_eq!(
                denial(sign(&mut monitor, &spec(), &next, &calls)),
                Denial::Budget
            );
            monitor.verify().expect("restarted chain verifies");
            monitor
                .verify_store()
                .expect("restarted object graph verifies");
            result
        };
        assert!(first.is_ok());
        assert_eq!(first, second);
        assert_eq!(calls.get(), 1);
        let store = Store::open(&path).expect("inspect object store");
        for name in ["monitor-head", "state-head", "idempotency-head"] {
            assert!(store.read_ref(name).expect("read ref").is_some(), "{name}");
        }
        let _ = fs::remove_dir_all(path);
    }

    /// One applied signing on a fresh ledger at `path`.
    fn signed_once(path: &std::path::Path) {
        let mut monitor = store_monitor(path, policy()).expect("open store monitor");
        sign(
            &mut monitor,
            &spec(),
            &invocation(Some("release-manager")),
            &Cell::new(0),
        )
        .expect("signed");
    }

    fn accepted() -> Acceptance {
        Acceptance {
            by: "ada".into(),
            reason: "the limit was raised".into(),
            states: BTreeMap::new(),
        }
    }

    #[test]
    fn a_ledger_with_history_refuses_a_different_policy_until_it_is_carried_forward() {
        let path = temp_path("store-policy");
        signed_once(&path);
        let mut widened = policy();
        widened.request_limit = Some(10);
        let error = store_monitor(&path, widened.clone())
            .err()
            .expect("refused");
        assert!(error.contains("Carry the ledger forward"), "{error}");

        let change = StoreTransitionMonitor::pending_change(&path, vec![widened.clone()])
            .expect("examined")
            .expect("a change is pending");
        assert_eq!(change.policies["release.sign.v1"], "changed");
        assert!(change.contracts.is_empty() && change.unplaced.is_empty());

        let nobody = Acceptance::default();
        assert!(
            StoreTransitionMonitor::carry_forward(&path, vec![widened.clone()], &nobody).is_err()
        );
        let carry =
            StoreTransitionMonitor::carry_forward(&path, vec![widened.clone()], &accepted())
                .expect("carried forward");
        assert_eq!(carry.change, change);

        let mut monitor = store_monitor(&path, widened.clone()).expect("opens after acceptance");
        // The one call already made still counts, and a call prepared before the change is stale.
        assert_eq!(monitor.state_version(), 2);
        let calls = Cell::new(0);
        let mut next = invocation(Some("release-manager"));
        next.request_id = "req-2".into();
        next.idempotency_key = "idem-2".into();
        next.expected_state_version = 1;
        assert_eq!(
            denial(sign(&mut monitor, &spec(), &next, &calls)),
            Denial::StateConflict
        );
        next.request_id = "req-3".into();
        next.idempotency_key = "idem-3".into();
        next.expected_state_version = 2;
        sign(&mut monitor, &spec(), &next, &calls).expect("the wider limit applies");
        monitor.verify().expect("chain verifies");
        monitor
            .verify_store()
            .expect("object graph verifies across the change");
        let history = monitor.carried_forward().expect("history");
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].accepted_by, "ada");
        drop(monitor);

        // Reopening needs nothing more, the earlier policy is now the one refused, and there
        // is nothing left to accept.
        store_monitor(&path, widened.clone()).expect("reopens");
        assert!(store_monitor(&path, policy()).is_err());
        let again = StoreTransitionMonitor::carry_forward(&path, vec![widened], &accepted());
        assert!(
            again
                .expect_err("nothing pending")
                .contains("nothing to carry forward")
        );
        let _ = fs::remove_dir_all(path);
    }

    fn bytes_under(directory: &std::path::Path) -> u64 {
        let mut bytes = 0;
        for entry in fs::read_dir(directory).expect("read directory") {
            let entry = entry.expect("entry");
            let meta = entry.metadata().expect("metadata");
            bytes += match meta.is_dir() {
                true => bytes_under(&entry.path()),
                false => meta.len(),
            };
        }
        bytes
    }

    fn copy_directory(from: &std::path::Path, to: &std::path::Path) {
        fs::create_dir_all(to).expect("create");
        for entry in fs::read_dir(from).expect("read directory") {
            let entry = entry.expect("entry");
            let target = to.join(entry.file_name());
            match entry.metadata().expect("metadata").is_dir() {
                true => copy_directory(&entry.path(), &target),
                false => drop(fs::copy(entry.path(), target).expect("copy")),
            }
        }
    }

    /// The `n`th call of a run, prepared against where the monitor stands.
    fn numbered(monitor: &StoreTransitionMonitor, n: u64, approval: Option<&str>) -> Invocation {
        let mut next = invocation(approval);
        next.request_id = format!("req-{n}");
        next.idempotency_key = format!("idem-{n}");
        next.expected_state_version = monitor.state_version();
        next
    }

    fn roomy(limit: u64) -> Policy {
        let mut policy = policy();
        policy.request_limit = Some(limit);
        policy
    }

    #[test]
    fn a_ledger_grows_by_what_each_transition_adds_and_not_by_its_length() {
        let path = temp_path("store-growth");
        let mut monitor = store_monitor(&path, roomy(1000)).expect("open");
        let calls = Cell::new(0);
        let mut sizes = Vec::new();
        for n in 1..=60 {
            let next = numbered(&monitor, n, Some("release-manager"));
            sign(&mut monitor, &spec(), &next, &calls).expect("applied");
            if n % 20 == 0 {
                sizes.push(bytes_under(&path));
            }
        }
        let (first, last) = (sizes[1] - sizes[0], sizes[2] - sizes[1]);
        // The last twenty transitions take the room the twenty before them took. Request
        // numbers gain a digit along the way, hence the little slack.
        assert!(last <= first + first / 20, "{sizes:?}");
        let _ = fs::remove_dir_all(path);
    }

    #[test]
    fn a_ledger_is_read_back_whole_from_its_commits() {
        let path = temp_path("store-read-back");
        let mut monitor = store_monitor(&path, roomy(3)).expect("open");
        let calls = Cell::new(0);
        let first = numbered(&monitor, 1, Some("release-manager"));
        let receipt = sign(&mut monitor, &spec(), &first, &calls).expect("applied");
        let unapproved = numbered(&monitor, 2, None);
        assert_eq!(
            denial(sign(&mut monitor, &spec(), &unapproved, &calls)),
            Denial::Approval
        );
        let third = numbered(&monitor, 3, Some("release-manager"));
        sign(&mut monitor, &spec(), &third, &calls).expect("applied");
        let events = monitor.events().to_vec();
        let version = monitor.state_version();
        drop(monitor);

        let mut monitor = store_monitor(&path, roomy(3)).expect("reopens");
        assert_eq!(monitor.events(), events);
        assert_eq!(monitor.state_version(), version);
        monitor.verify().expect("chain verifies");
        monitor.verify_store().expect("object graph verifies");
        // A request already answered is answered again from the record, and does not run.
        let again = sign(&mut monitor, &spec(), &first, &calls).expect("replayed");
        assert_eq!(again.evidence, receipt.evidence);
        assert_eq!(calls.get(), 2);
        assert_eq!(monitor.events().len(), 3);
        // The budget counts what was used before the restart: one call is left of three.
        let fourth = numbered(&monitor, 4, Some("release-manager"));
        sign(&mut monitor, &spec(), &fourth, &calls).expect("the third use");
        let fifth = numbered(&monitor, 5, Some("release-manager"));
        assert_eq!(
            denial(sign(&mut monitor, &spec(), &fifth, &calls)),
            Denial::Budget
        );
        drop(monitor);

        // An accepted change carries the whole index, and what follows is read on top of it.
        StoreTransitionMonitor::carry_forward(&path, vec![roomy(9)], &accepted())
            .expect("carried forward");
        let mut monitor = store_monitor(&path, roomy(9)).expect("opens after acceptance");
        let sixth = numbered(&monitor, 6, Some("release-manager"));
        sign(&mut monitor, &spec(), &sixth, &calls).expect("the wider limit applies");
        drop(monitor);
        let mut monitor = store_monitor(&path, roomy(9)).expect("reopens");
        assert_eq!(monitor.events().len(), 6);
        monitor.verify().expect("chain verifies");
        monitor.verify_store().expect("object graph verifies");
        let ran = calls.get();
        sign(&mut monitor, &spec(), &fourth, &calls).expect("replayed from before the change");
        sign(&mut monitor, &spec(), &sixth, &calls).expect("replayed from after it");
        assert_eq!(calls.get(), ran);
        let _ = fs::remove_dir_all(path);
    }

    /// `tests/fixtures/ledger-format-3` was written by Velocity before format 4: three
    /// transitions under `roomy(3)`, the second denied for want of an approval. If this test
    /// stops opening it, ledgers people already have stop opening too.
    #[test]
    fn a_ledger_written_in_the_earlier_format_opens_and_goes_on() {
        let fixture =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ledger-format-3");
        let path = temp_path("store-format-3");
        copy_directory(&fixture, &path);

        let mut monitor = store_monitor(&path, roomy(3)).expect("opens");
        assert_eq!(monitor.events().len(), 3);
        assert_eq!(monitor.state_version(), 2);
        assert!(matches!(
            monitor.events()[1].outcome,
            Outcome::Denied {
                reason: Denial::Approval
            }
        ));
        monitor.verify().expect("chain verifies");
        monitor.verify_store().expect("object graph verifies");

        let calls = Cell::new(0);
        sign(
            &mut monitor,
            &spec(),
            &invocation(Some("release-manager")),
            &calls,
        )
        .expect("replayed from the earlier format");
        assert_eq!(calls.get(), 0);
        let fourth = numbered(&monitor, 4, Some("release-manager"));
        sign(&mut monitor, &spec(), &fourth, &calls).expect("the third use");
        let fifth = numbered(&monitor, 5, Some("release-manager"));
        assert_eq!(
            denial(sign(&mut monitor, &spec(), &fifth, &calls)),
            Denial::Budget
        );
        let events = monitor.events().to_vec();
        drop(monitor);

        // The two transitions added in format 4 are read on top of the three before them.
        let mut monitor = store_monitor(&path, roomy(3)).expect("reopens");
        assert_eq!(monitor.events(), events);
        monitor.verify().expect("chain verifies");
        monitor.verify_store().expect("object graph verifies");
        sign(&mut monitor, &spec(), &fourth, &calls).expect("replayed");
        assert_eq!(calls.get(), 1);
        let _ = fs::remove_dir_all(path);
    }

    #[test]
    fn a_ledger_in_a_format_this_velocity_does_not_know_is_refused() {
        let path = temp_path("store-newer-format");
        let mut monitor = store_monitor(&path, policy()).expect("open");
        let calls = Cell::new(0);
        let first = invocation(Some("release-manager"));
        sign(&mut monitor, &spec(), &first, &calls).expect("applied");
        drop(monitor);

        let store = Store::open(&path).expect("open store");
        let head = store.read_ref("monitor-head").expect("read").expect("set");
        let mut commit: TransitionCommit =
            get_json(&store, &head, ObjectKind::TransitionCommit).expect("commit");
        commit.pipeline_version = LEDGER_FORMAT + 1;
        let newer = put_json(&store, ObjectKind::TransitionCommit, &commit).expect("put");
        store
            .compare_and_swap_ref("monitor-head", Some(&head), &newer)
            .expect("move head");
        let error = store_monitor(&path, policy()).err().expect("refused");
        assert!(error.contains("a newer Velocity"), "{error}");
        let _ = fs::remove_dir_all(path);
    }

    #[test]
    fn a_ledger_with_no_history_takes_the_policies_it_is_opened_with() {
        let path = temp_path("store-empty-policy");
        store_monitor(&path, policy()).expect("open store monitor");
        let mut widened = policy();
        widened.request_limit = Some(10);
        assert_eq!(
            StoreTransitionMonitor::pending_change(&path, vec![widened.clone()]),
            Ok(None)
        );
        store_monitor(&path, widened).expect("nothing was recorded under the earlier policy");
        let _ = fs::remove_dir_all(path);
    }

    /// The test composition with a state contract over the given states, where signing leaves
    /// `Draft` for the second of them.
    fn staged(states: [&str; 2]) -> CompositionDescriptor {
        let mut composition = composition();
        composition.components[0].contract = Some(Contract {
            states: states.map(String::from).into(),
            initial: "Draft".into(),
            terminal: vec![states[1].into()],
            rules: vec![Rule {
                transition: "release.sign.v1".into(),
                from: vec!["Draft".into()],
                to: states[1].into(),
            }],
        });
        composition
    }

    fn select(path: &std::path::Path, composition: &CompositionDescriptor) {
        let store = Store::open(path).expect("open store");
        let current = store.read_ref("composition/current").expect("read ref");
        composition
            .select(&store, current.as_ref())
            .expect("select");
    }

    #[test]
    fn a_changed_contract_needs_a_state_named_for_a_component_it_cannot_place() {
        let path = temp_path("store-contract");
        select(&path, &staged(["Draft", "Signed"]));
        signed_once(&path);

        select(&path, &staged(["Draft", "Released"]));
        let error = StoreTransitionMonitor::open(&path, vec![policy()])
            .err()
            .expect("refused");
        assert!(error.contains("stateful composition changed"), "{error}");
        let change = StoreTransitionMonitor::pending_change(&path, vec![policy()])
            .expect("examined")
            .expect("a change is pending");
        assert_eq!(change.contracts["ReleaseService"], "changed");
        assert_eq!(change.unplaced["ReleaseService"], "Signed");
        assert!(change.to_string().contains("a state must be named"));

        let carry = |states: &[(&str, &str)]| {
            let mut acceptance = accepted();
            acceptance.states = states
                .iter()
                .map(|(component, state)| (component.to_string(), state.to_string()))
                .collect();
            StoreTransitionMonitor::carry_forward(&path, vec![policy()], &acceptance)
        };
        assert!(carry(&[]).expect_err("unplaced").contains("ReleaseService"));
        assert!(
            carry(&[("ReleaseService", "Signed")])
                .expect_err("gone")
                .contains("Released")
        );
        assert!(carry(&[("Nobody", "Draft")]).is_err());
        carry(&[("ReleaseService", "Released")]).expect("carried forward");

        let monitor = StoreTransitionMonitor::open(&path, vec![policy()]).expect("opens");
        assert_eq!(
            monitor.component_state("ReleaseService"),
            Ok(Some("Released"))
        );
        // The earlier signing is still on the chain, though the new contract has no rule that
        // would let it end in the state it did.
        assert_eq!(monitor.events().len(), 1);
        monitor.verify().expect("chain verifies");
        monitor.verify_store().expect("object graph verifies");
        let _ = fs::remove_dir_all(path);
    }

    #[test]
    fn a_component_keeps_its_state_when_the_new_contract_still_has_it() {
        let path = temp_path("store-kept");
        select(&path, &staged(["Draft", "Signed"]));
        signed_once(&path);
        let mut wider = staged(["Draft", "Signed"]);
        let contract = wider.components[0].contract.as_mut().expect("contract");
        contract.states.push("Archived".into());
        select(&path, &wider);
        let change = StoreTransitionMonitor::pending_change(&path, vec![policy()])
            .expect("examined")
            .expect("a change is pending");
        assert_eq!(change.kept["ReleaseService"], "Signed");
        StoreTransitionMonitor::carry_forward(&path, vec![policy()], &accepted())
            .expect("nothing to name");

        // A change that stopped after moving the head is finished by the next open.
        let store = Store::open(&path).expect("open store");
        let active = store.read_ref("active-policy").expect("read ref");
        let state = store
            .read_ref("state-head")
            .expect("read ref")
            .expect("state");
        let stale = store
            .put(&Object {
                kind: ObjectKind::State,
                payload: b"{}".to_vec(),
            })
            .expect("put");
        store
            .compare_and_swap_ref("state-head", Some(&state), &stale)
            .expect("move back");
        let monitor = StoreTransitionMonitor::open(&path, vec![policy()]).expect("settles");
        assert_eq!(
            monitor.component_state("ReleaseService"),
            Ok(Some("Signed"))
        );
        assert_eq!(store.read_ref("state-head").expect("read ref"), Some(state));
        assert_eq!(store.read_ref("active-policy").expect("read ref"), active);
        let _ = fs::remove_dir_all(path);
    }

    #[test]
    fn store_checkpoint_signs_and_verifies_the_committed_head() {
        let path = temp_path("checkpoint");
        let mut monitor = store_monitor(&path, policy()).expect("open store monitor");
        sign(
            &mut monitor,
            &spec(),
            &invocation(Some("release-manager")),
            &Cell::new(0),
        )
        .expect("execute monitor");
        let key = SigningKey::from_bytes(&[7u8; 32]);
        let checkpoint = monitor.sign_checkpoint(&key).expect("sign checkpoint");
        monitor
            .verify_checkpoint(&checkpoint, &key.verifying_key())
            .expect("verify checkpoint");
        let mut altered = checkpoint.clone();
        altered.sequence += 1;
        assert!(
            monitor
                .verify_checkpoint(&altered, &key.verifying_key())
                .is_err()
        );
        let _ = fs::remove_dir_all(path);
    }

    #[test]
    fn composition_validates_dynamic_singleton_trait_object_requirements() {
        let port = PortDescriptor {
            id: "crypto.signer".into(),
            contract: "dyn Signer + Send + Sync + 'static".into(),
            dispatch: DispatchMode::Dynamic,
            lifecycle: Lifecycle::Singleton,
            thread_safety: ThreadSafety::SendSync,
        };
        let mut binding = BindingDescriptor {
            component: "ReleaseService".into(),
            port: "crypto.signer".into(),
            implementation: "Arc<dyn Signer + Send + Sync>".into(),
            crate_name: "aws-lc-rs".into(),
            crate_version: "1.12.3".into(),
            feature_hash: "release".into(),
            mode: BindingMode::Production,
            dispatch: DispatchMode::Dynamic,
            lifecycle: Lifecycle::Singleton,
            thread_safety: ThreadSafety::SendSync,
        };
        let component = ComponentDescriptor {
            contract: None,
            id: "ReleaseService".into(),
            required_ports: vec!["crypto.signer".into()],
            transitions: vec!["release.sign.v1".into()],
            reads: Vec::new(),
        };
        let composition = |binding: BindingDescriptor| CompositionDescriptor {
            id: "release-production".into(),
            components: vec![component.clone()],
            ports: vec![port.clone()],
            bindings: vec![binding],
            policy_hash: "policy-v1".into(),
            guards: Vec::new(),
        };
        assert!(composition(binding.clone()).validate().is_ok());
        binding.thread_safety = ThreadSafety::Send;
        assert!(composition(binding).validate().is_err());
    }

    #[test]
    fn store_monitor_needs_a_selected_composition() {
        let path = temp_path("no-composition");
        let error = StoreTransitionMonitor::open(&path, vec![policy()])
            .err()
            .expect("open must fail without a composition");
        assert!(error.contains("no composition selected"));
        let _ = fs::remove_dir_all(path);
    }

    #[test]
    fn port_declared_matches_whole_port_names() {
        const PORTS: &[&str] = &["crypto.signer", "audit.log"];
        // Usable in constant evaluation, which is how `#[transition]` calls it.
        const _: () = assert!(port_declared(PORTS, "audit.log"));
        assert!(!port_declared(PORTS, "crypto.sign"));
        assert!(!port_declared(&[], "crypto.signer"));
    }

    #[test]
    fn transition_input_records_arguments_by_name() {
        let input = TransitionInput::new()
            .with("artifact", &"artifact-a")
            .and_then(|input| input.with("attempt", &2u8))
            .expect("plain values encode");
        assert_eq!(
            serde_json::to_string(&input).expect("encode input"),
            r#"{"artifact":"artifact-a","attempt":2}"#
        );
    }

    const GATE: &str = "Gate";

    /// The release service beside a gate, signing allowed only while the gate is open.
    fn gated() -> (CompositionDescriptor, Vec<Policy>) {
        let mut composition = composition();
        composition.components.push(ComponentDescriptor {
            contract: Some(Contract {
                states: vec!["Closed".into(), "Open".into()],
                initial: "Closed".into(),
                terminal: Vec::new(),
                rules: vec![
                    Rule {
                        transition: "gate.open.v1".into(),
                        from: vec!["Closed".into()],
                        to: "Open".into(),
                    },
                    Rule {
                        transition: "gate.close.v1".into(),
                        from: vec!["Open".into()],
                        to: "Closed".into(),
                    },
                ],
            }),
            id: GATE.into(),
            required_ports: vec!["crypto.signer".into()],
            transitions: vec!["gate.open.v1".into(), "gate.close.v1".into()],
            reads: Vec::new(),
        });
        let mut gate = binding();
        gate.component = GATE.into();
        composition.bindings.push(gate);
        let composition = composition.guard(Guard::on("release.sign.v1").while_in(GATE, ["Open"]));
        let mut policies = vec![policy()];
        policies[0].request_limit = None;
        for step in ["open", "close"] {
            policies.push(Policy {
                id: format!("gate.{step}"),
                transition: format!("gate.{step}.v1"),
                capability: "crypto.sign".into(),
                required_approval: None,
                request_limit: None,
                hashes_only: false,
                approval_unless: Vec::new(),
                denied_when: Vec::new(),
            });
        }
        (composition, policies)
    }

    fn gate(step: &'static str) -> TransitionSpec {
        TransitionSpec {
            id: if step == "open" {
                "gate.open.v1"
            } else {
                "gate.close.v1"
            },
            component: GATE,
            port: "crypto.signer",
            policy: if step == "open" {
                "gate.open"
            } else {
                "gate.close"
            },
            capability: "crypto.sign",
        }
    }

    /// Opens the gate, signs, closes it and signs again, with a sign before any of it.
    fn sign_around_the_gate(monitor: &mut impl TransitionMonitor) -> Vec<Result<(), Denial>> {
        let calls = Cell::new(0);
        let mut session = Session::new("guarded", "release-test@1");
        let mut results = Vec::new();
        for step in ["sign", "open", "sign", "close", "sign"] {
            let invocation = session
                .invocation(monitor, "artifact-a")
                .approved_by("release-manager");
            let spec = if step == "sign" { spec() } else { gate(step) };
            results.push(match sign(monitor, &spec, &invocation, &calls) {
                Ok(_) => Ok(()),
                Err(TransitionError::Denied { reason, .. }) => Err(reason),
                Err(other) => panic!("{step}: {other:?}"),
            });
        }
        // Only the sign made while the gate was open reached the port, beside the two gate steps.
        assert_eq!(calls.get(), 3);
        results
    }

    fn unmet(found: &str) -> Result<(), Denial> {
        Err(Denial::GuardNotMet {
            guard: "release.sign.v1 while Gate in [Open]".into(),
            found: found.into(),
        })
    }

    #[test]
    fn a_guarded_transition_runs_only_while_the_other_component_is_in_a_named_state() {
        let (composition, policies) = gated();
        let mut monitor = LocalTransitionMonitor::new(&composition, policies).expect("valid");
        assert_eq!(
            sign_around_the_gate(&mut monitor),
            [
                unmet("Gate is Closed"),
                Ok(()),
                Ok(()),
                Ok(()),
                unmet("Gate is Closed")
            ]
        );
        // A denial by a guard is on the record like any other.
        assert_eq!(monitor.events().len(), 5);
        let trace = monitor.trace().to_string();
        assert!(
            trace.contains("-> denied: GuardNotMet") && trace.contains("Gate is Closed"),
            "{trace}"
        );
    }

    #[test]
    fn a_guard_holds_across_a_restart_of_the_store_monitor() {
        let path = temp_path("store-guard");
        let (composition, policies) = gated();
        select(&path, &composition);
        let open = |policies: &Vec<Policy>| {
            StoreTransitionMonitor::open(&path, policies.clone()).expect("open")
        };
        let mut monitor = open(&policies);
        let calls = Cell::new(0);
        let mut session = Session::new("guarded", "release-test@1");
        let mut step = |monitor: &mut StoreTransitionMonitor, spec: TransitionSpec| {
            let invocation = session
                .invocation(monitor, "artifact-a")
                .approved_by("release-manager");
            sign(monitor, &spec, &invocation, &calls)
        };
        assert_eq!(
            denial(step(&mut monitor, spec())),
            unmet("Gate is Closed").unwrap_err()
        );
        step(&mut monitor, gate("open")).expect("opened");
        drop(monitor);
        // The guard is read from the composition again, and the gate's state from the ledger.
        let mut monitor = open(&policies);
        step(&mut monitor, spec()).expect("signed while open");
        step(&mut monitor, gate("close")).expect("closed");
        drop(monitor);
        let mut monitor = open(&policies);
        assert_eq!(
            denial(step(&mut monitor, spec())),
            unmet("Gate is Closed").unwrap_err()
        );
        monitor.verify().expect("chain verifies");
        let _ = fs::remove_dir_all(path);
    }

    #[test]
    fn a_guard_is_not_met_while_the_component_it_names_awaits_reconciliation() {
        let (composition, policies) = gated();
        let mut monitor = LocalTransitionMonitor::new(&composition, policies).expect("valid");
        let mut session = Session::new("guarded", "release-test@1");
        let opening = session.invocation(&monitor, "artifact-a");
        let result: Result<TransitionReceipt<String>, _> =
            monitor.around(&gate("open"), &opening, &input(), || {
                Err(PortFailure::Unknown("no answer".into()))
            });
        assert!(matches!(result, Err(TransitionError::Unknown { .. })));
        let signing = session
            .invocation(&monitor, "artifact-a")
            .approved_by("release-manager");
        assert_eq!(
            denial(sign(&mut monitor, &spec(), &signing, &Cell::new(0))),
            unmet("Gate is not known").unwrap_err()
        );
    }

    #[test]
    fn a_composition_refuses_a_guard_it_cannot_check() {
        let (composition, _) = gated();
        composition.validate().expect("the gate is known");
        for (guard, reason) in [
            (
                Guard::on("release.sign.v1").while_in("Nobody", ["Open"]),
                "Nobody",
            ),
            (
                Guard::on("release.sign.v1").while_in(GATE, ["Ajar"]),
                "Ajar",
            ),
            (
                Guard::on("gate.open.v1").while_in(GATE, ["Open"]),
                "`from` is for",
            ),
            (
                Guard::on("release.ship.v1").while_in(GATE, ["Open"]),
                "release.ship.v1",
            ),
        ] {
            let mut composition = composition.clone();
            composition.guards = vec![guard];
            let error = composition.validate().expect_err("refused");
            assert!(error.contains(reason), "{error}");
        }
    }
}
