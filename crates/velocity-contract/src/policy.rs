//! Policies: what a policy file says, and the parser that reads one.
// file-kw: policy yaml rules approval budget parser
use serde::{Deserialize, Serialize};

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

// kw: parse rules config yaml
/// Compile one deliberately narrow policy. The YAML authoring form is never hashed or used
/// by the monitor directly; only the validated typed policy and its canonical hash are used.
pub fn compile_policy_yaml(source: &str) -> Result<Policy, String> {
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
                    "a policy file holds exactly one policy entry, found {}",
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
                "policy {} only supports the request window `run`",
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
    Ok(Policy {
        id: entry.id,
        transition: entry.transition,
        capability,
        required_approval: approval,
        request_limit: entry.budgets.requests.map(|requests| requests.limit),
        hashes_only,
        approval_unless: unless,
        denied_when: denies,
    })
}
