//! Generate real method calls from the declared graph. Each case starts with
//! fresh bindings and a fresh monitor so earlier cases cannot spend its budget.
// file-kw: property based generated tests fuzz coverage state machine
use serde::Serialize;
use velocity::{
    BindingMode, CompositionDescriptor, Denial, Invocation, LocalTransitionMonitor, Outcome,
    Policy, Receipt, Session, TransitionError, TransitionMonitor,
};

#[derive(Debug, Clone, Serialize)]
pub struct Case {
    pub from: Option<String>,
    pub setup: Vec<String>,
    pub transition: String,
    pub expected: Result<Option<String>, Denial>,
}

#[derive(Debug, Default, Serialize)]
pub struct Coverage {
    pub applied: usize,
    pub invalid_state: usize,
    pub budget: usize,
    pub budget_setup_calls: usize,
    pub stale: usize,
    pub approval: usize,
    pub retries: usize,
    pub conflicts: usize,
    pub unreachable: Vec<String>,
}

pub struct Suite<'a> {
    composition: &'a CompositionDescriptor,
    policies: &'a [Policy],
    component: &'a str,
    cases: Vec<Case>,
    budget_steps: u64,
    unreachable: Vec<String>,
    reads: &'a [String],
}

type Monitor = LocalTransitionMonitor;
type Call = Result<Receipt, TransitionError>;

impl<'a> Suite<'a> {
    pub fn new(
        composition: &'a CompositionDescriptor,
        policies: &'a [Policy],
        component: &'a str,
    ) -> Result<Self, String> {
        composition.validate()?;
        if composition
            .bindings
            .iter()
            .any(|b| b.mode == BindingMode::Production)
        {
            return Err("use a test composition without production bindings".into());
        }
        let descriptor = composition
            .components
            .iter()
            .find(|c| c.id == component)
            .ok_or_else(|| format!("unknown component {component}"))?;
        if descriptor.transitions.is_empty() {
            return Err(format!("{component} has no transitions"));
        }
        for id in &descriptor.transitions {
            if policies.iter().filter(|p| p.transition == *id).count() != 1 {
                return Err(format!("{id} requires exactly one policy"));
            }
        }
        let mut suite = Self {
            composition,
            policies,
            component,
            cases: Vec::new(),
            budget_steps: 0,
            unreachable: Vec::new(),
            reads: &descriptor.reads,
        };
        let paths = if let Some(contract) = &descriptor.contract {
            let graph = contract.analyze();
            suite.unreachable = graph.unreachable;
            graph
                .paths
                .into_iter()
                .map(|(state, path)| (Some(state), path))
                .collect()
        } else {
            vec![(None, vec![])]
        };
        for (from, setup) in paths {
            for id in &descriptor.transitions {
                let spent = setup.iter().filter(|step| *step == id).count() as u64;
                let expected = if suite
                    .policy(id)
                    .request_limit
                    .is_some_and(|limit| spent >= limit)
                {
                    Err(Denial::Budget)
                } else if descriptor.reads.contains(id) {
                    // A read runs in every state and leaves it as it was.
                    Ok(from.clone())
                } else if let (Some(state), Some(contract)) = (&from, &descriptor.contract) {
                    // Derive the expectation directly from the declaration, independently
                    // of the monitor's target lookup.
                    let rule = contract.rules.iter().find(|r| r.transition == *id).unwrap();
                    if rule.from.contains(state) {
                        Ok(Some(rule.to.clone()))
                    } else {
                        Err(Denial::InvalidState {
                            current: state.clone(),
                        })
                    }
                } else {
                    Ok(None)
                };
                suite.cases.push(Case {
                    from: from.clone(),
                    setup: setup.clone(),
                    transition: id.clone(),
                    expected,
                });
            }
        }
        Ok(suite)
    }

    /// Allow up to this many extra fixture calls per repeatable edge to reach
    /// its configured limit. Never lower policy limits to manufacture a denial.
    #[must_use]
    pub fn with_budget_steps(mut self, steps: u64) -> Self {
        self.budget_steps = steps;
        self
    }

    pub fn cases(&self) -> &[Case] {
        &self.cases
    }

    fn policy(&self, id: &str) -> &Policy {
        self.policies
            .iter()
            .find(|p| p.transition == id)
            .expect("validated transition policy")
    }

    fn invocation(&self, session: &mut Session, m: &Monitor, id: &str) -> Invocation {
        let mut call = session.invocation(m, id);
        call.approval = self.policy(id).required_approval.clone();
        call
    }

    /// Dispatch through the application's actual generated methods. Return the
    /// receipt's evidence to support methods with different output types.
    pub async fn verify<T>(
        &self,
        mut fixture: impl FnMut() -> T,
        mut dispatch: impl AsyncFnMut(&mut T, &str, &mut Monitor, &Invocation) -> Call,
    ) -> Result<Coverage, String> {
        let mut coverage = Coverage {
            unreachable: self.unreachable.clone(),
            ..Coverage::default()
        };
        for case in &self.cases {
            let mut app = fixture();
            let mut m = Monitor::new(self.composition, self.policies.to_vec())?;
            let mut session = Session::new("contract", "velocity-test@1");
            let label = format!(
                "{} {:?} via {:?} -> {}",
                self.component, case.from, case.setup, case.transition
            );
            for id in &case.setup {
                let call = self.invocation(&mut session, &m, id);
                let n = m.events().len();
                let result = dispatch(&mut app, id, &mut m, &call).await;
                check_event(&m, n, self.component, id, &result, None)
                    .map_err(|e| format!("{label}: setup {id}: {e}"))?;
            }
            let id = &case.transition;
            let version = m.state_version();
            let state = |m: &Monitor| {
                m.component_state(self.component)
                    .map(|s| s.map(str::to_owned))
                    .map_err(|e| format!("{label}: {e:?}"))
            };
            // An applied read does not advance the state version; anything else advances it once.
            let step = u64::from(!self.reads.contains(id));
            if state(&m)? != case.from || version != case.setup.len() as u64 {
                return Err(format!(
                    "{label}: setup reached unexpected state or version"
                ));
            }
            let mut stale = self.invocation(&mut session, &m, id);
            stale.expected_state_version = version.wrapping_sub(1);
            let mut probes = vec![(stale, Denial::StateConflict)];
            // A policy that waives the approval for some inputs is not probed: whether this
            // call needs it depends on what the dispatcher sends.
            let policy = self.policy(id);
            if policy.required_approval.is_some() && policy.approval_unless.is_empty() {
                probes.push((session.invocation(&m, id), Denial::Approval));
            }
            for (call, denial) in probes {
                let n = m.events().len();
                let result = dispatch(&mut app, id, &mut m, &call).await;
                check_event(&m, n, self.component, id, &result, Some(&denial))
                    .map_err(|e| format!("{label}: {e}"))?;
                if m.state_version() != version || state(&m)? != case.from {
                    return Err(format!("{label}: denial advanced state"));
                }
                if denial == Denial::Approval {
                    coverage.approval += 1
                } else {
                    coverage.stale += 1
                }
            }

            let call = self.invocation(&mut session, &m, id);
            let n = m.events().len();
            let result = dispatch(&mut app, id, &mut m, &call).await;
            check_event(
                &m,
                n,
                self.component,
                id,
                &result,
                case.expected.as_ref().err(),
            )
            .map_err(|e| format!("{label}: {e}"))?;
            match &case.expected {
                Ok(target) => {
                    if state(&m)? != *target || m.state_version() != version + step {
                        return Err(format!(
                            "{label}: expected {target:?} and a version advance of {step}"
                        ));
                    }
                    coverage.applied += 1;
                    let head = m.checkpoint();
                    let retry = dispatch(&mut app, id, &mut m, &call).await;
                    if retry != result || m.checkpoint() != head {
                        return Err(format!("{label}: retry failed to reuse original receipt"));
                    }
                    coverage.retries += 1;
                    let mut conflict = call.clone();
                    conflict.request_id.push_str("-different");
                    let n = m.events().len();
                    let result = dispatch(&mut app, id, &mut m, &conflict).await;
                    check_event(
                        &m,
                        n,
                        self.component,
                        id,
                        &result,
                        Some(&Denial::IdempotencyConflict),
                    )
                    .map_err(|e| format!("{label}: {e}"))?;
                    coverage.conflicts += 1;
                    if state(&m)? != *target || m.state_version() != version + step {
                        return Err(format!("{label}: retry or conflict changed state"));
                    }
                    let spent = case.setup.iter().filter(|s| *s == id).count() as u64 + 1;
                    // A policy with no limit has no budget to probe.
                    let remaining = self.policy(id).request_limit.map(|limit| limit - spent);
                    let repeatable = target == &case.from;
                    if let Some(remaining) = remaining
                        && (remaining == 0 || (repeatable && remaining <= self.budget_steps))
                    {
                        for _ in 0..remaining {
                            let next = self.invocation(&mut session, &m, id);
                            let n = m.events().len();
                            let result = dispatch(&mut app, id, &mut m, &next).await;
                            check_event(&m, n, self.component, id, &result, None)
                                .map_err(|e| format!("{label}: budget setup: {e}"))?;
                            coverage.budget_setup_calls += 1;
                        }
                        let next = self.invocation(&mut session, &m, id);
                        let n = m.events().len();
                        let result = dispatch(&mut app, id, &mut m, &next).await;
                        check_event(&m, n, self.component, id, &result, Some(&Denial::Budget))
                            .map_err(|e| format!("{label}: {e}"))?;
                        coverage.budget += 1;
                        if state(&m)? != *target
                            || m.state_version() != version + step * (1 + remaining)
                        {
                            return Err(format!("{label}: wrong state after budget probe"));
                        }
                    }
                }
                Err(reason) => {
                    if state(&m)? != case.from || m.state_version() != version {
                        return Err(format!("{label}: refusal changed state"));
                    }
                    if reason == &Denial::Budget {
                        coverage.budget += 1
                    } else {
                        coverage.invalid_state += 1
                    }
                }
            }
            m.verify(&m.checkpoint())
                .map_err(|e| format!("{label}: {e}"))?;
        }
        Ok(coverage)
    }
}

fn check_event(
    m: &Monitor,
    n: usize,
    component: &str,
    id: &str,
    actual: &Call,
    denial: Option<&Denial>,
) -> Result<(), String> {
    if m.events().len() != n + 1 {
        return Err(format!("expected exactly one new event, got {actual:?}"));
    }
    let event = &m.events()[n];
    if event.request.component != component || event.request.transition != id {
        return Err(format!(
            "unexpected dispatch {}.{}",
            event.request.component, event.request.transition
        ));
    }
    let receipt = match (denial, actual, &event.outcome) {
        (None, Ok(receipt), Outcome::Applied { .. }) => receipt,
        (
            Some(expected),
            Err(TransitionError::Denied { reason, evidence }),
            Outcome::Denied { reason: recorded },
        ) if reason == expected && recorded == expected => evidence,
        _ => return Err(format!("expected denial {denial:?}, got {actual:?}")),
    };
    if receipt.chain_head != m.checkpoint().head
        || receipt.event_hash != event.hash
        || receipt.sequence != event.sequence
        || receipt.state_version != m.state_version()
    {
        return Err("receipt does not match recorded decision".into());
    }
    Ok(())
}
