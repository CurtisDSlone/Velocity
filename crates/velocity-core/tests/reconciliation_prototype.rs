//! A private prototype of reconciling an unknown outcome. It lives in this test file and
//! nowhere else: the monitor has no operation that resolves an unknown, and this adds none.
//!
//! The prototype decides whether a proposed resolution would be acceptable, using only what
//! both monitors already let anyone read. It cannot apply one: it holds no binding, charges no
//! budget, appends no event and changes no state. An accepted proposal is kept in the
//! prototype's own list, which is exactly the part a real design has to put on the ledger.

mod fixture;

use fixture::*;
use velocity_core::{
    Acceptance, Checkpoint, Contract, Denial, Event, Outcome, Receipt, StoreTransitionMonitor,
    TransitionMonitor,
};

/// What an independent observation is taken to show about the unknown action.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Verdict {
    /// The effect happened: the component is in the state the action leads to.
    Present,
    /// The effect did not happen: the component is in the state it was in before.
    Absent,
}

/// A proposed resolution. Nothing in it is trusted. Each field is checked against the ledger.
#[derive(Clone, Debug)]
struct Proposal {
    component: String,
    /// The receipt of the unknown action, as `unresolved` gives it.
    unknown: Receipt,
    /// The state version and the end of the ledger the proposer saw.
    state_version: u64,
    head: Checkpoint,
    /// The contract the proposer read the states from.
    contract: String,
    /// The receipt of an applied observation made after the unknown action.
    observation: Receipt,
    verdict: Verdict,
    decided_by: String,
}

/// What an accepted proposal would record. A real design appends this to the ledger.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Resolution {
    component: String,
    unknown_event: String,
    observation_event: String,
    contract: String,
    from: String,
    to: String,
    at: Checkpoint,
    decided_by: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Refused {
    NobodyDecided,
    NothingUnresolved,
    NotTheUnresolvedAction,
    StaleStateVersion,
    StaleLedger,
    ContractChanged,
    AlreadyResolved,
    ObservationNotOnLedger,
    ObservationNotApplied,
    ObservationNotIndependent,
    ObservationBeforeTheUnknown,
    ObservationNotFresh,
    ObservationAlreadyUsed,
    NoStateToResolveTo,
}

/// The identity of a contract. A real design would use the hash the composition already has.
fn identity(contract: &Contract) -> String {
    serde_json::to_string(contract).expect("a contract encodes as JSON")
}

/// The state the component was in when the event at `sequence` was asked for, by replaying
/// its applied transitions through the contract.
fn state_before(events: &[Event], component: &str, contract: &Contract, sequence: u64) -> String {
    let mut state = contract.initial.clone();
    for event in events.iter().filter(|event| {
        event.sequence < sequence
            && event.request.component == component
            && matches!(event.outcome, Outcome::Applied { .. })
    }) {
        // A read has no rule, so it moves nothing.
        if let Some(to) = contract.target(&state, &event.request.transition) {
            state = to.to_owned();
        }
    }
    state
}

/// The prototype. Its list of accepted resolutions is in memory and is lost with it.
#[derive(Default)]
struct Reconciler {
    accepted: Vec<Resolution>,
}

impl Reconciler {
    /// Checks a proposal against the ledger. It takes the monitor by shared reference, so it
    /// cannot run a transition, and so can neither retry the action nor authorize anything.
    fn propose(
        &mut self,
        ledger: &impl Ledger,
        proposal: &Proposal,
    ) -> Result<Resolution, Refused> {
        if proposal.decided_by.trim().is_empty() {
            return Err(Refused::NobodyDecided);
        }
        // The original unknown, as the monitor identifies it now.
        let Some(unresolved) = ledger.unresolved_in(&proposal.component) else {
            return Err(Refused::NothingUnresolved);
        };
        if unresolved.receipt != proposal.unknown {
            return Err(Refused::NotTheUnresolvedAction);
        }
        // The current version and the current end of the ledger.
        if proposal.state_version != ledger.state_version() {
            return Err(Refused::StaleStateVersion);
        }
        if proposal.head != ledger.checkpoint() {
            return Err(Refused::StaleLedger);
        }
        // The contract in force.
        let Some(contract) = ledger.component_contract(&proposal.component) else {
            return Err(Refused::NothingUnresolved);
        };
        if identity(contract) != proposal.contract {
            return Err(Refused::ContractChanged);
        }
        if self
            .accepted
            .iter()
            .any(|held| held.unknown_event == unresolved.event.hash)
        {
            return Err(Refused::AlreadyResolved);
        }
        // A fresh, independent observation that is on this ledger.
        let observed = ledger
            .recorded()
            .get(proposal.observation.sequence.wrapping_sub(1) as usize)
            .filter(|event| event.hash == proposal.observation.event_hash)
            .ok_or(Refused::ObservationNotOnLedger)?;
        if !matches!(observed.outcome, Outcome::Applied { .. }) {
            return Err(Refused::ObservationNotApplied);
        }
        if observed.request.component == unresolved.event.request.component
            || observed.request.port == unresolved.event.request.port
            || observed.request.binding_hash == unresolved.event.request.binding_hash
        {
            return Err(Refused::ObservationNotIndependent);
        }
        if observed.sequence <= unresolved.event.sequence {
            return Err(Refused::ObservationBeforeTheUnknown);
        }
        // Nothing has been applied since the observation was made.
        if proposal.observation.state_version != ledger.state_version() {
            return Err(Refused::ObservationNotFresh);
        }
        if self
            .accepted
            .iter()
            .any(|held| held.observation_event == observed.hash)
        {
            return Err(Refused::ObservationAlreadyUsed);
        }
        let from = state_before(
            ledger.recorded(),
            &proposal.component,
            contract,
            unresolved.event.sequence,
        );
        let to = match proposal.verdict {
            Verdict::Absent => from.clone(),
            Verdict::Present => contract
                .target(&from, &unresolved.event.request.transition)
                .ok_or(Refused::NoStateToResolveTo)?
                .to_owned(),
        };
        let resolution = Resolution {
            component: proposal.component.clone(),
            unknown_event: unresolved.event.hash,
            observation_event: observed.hash.clone(),
            contract: proposal.contract.clone(),
            from,
            to,
            at: ledger.checkpoint(),
            decided_by: proposal.decided_by.clone(),
        };
        self.accepted.push(resolution.clone());
        Ok(resolution)
    }
}

/// A lost restart followed by a healthy observation, and a proposal that binds to both.
fn observed_after_a_lost_restart(
    monitor: &mut impl Ledger,
    world: &World,
    verdict: Verdict,
) -> (velocity_core::Invocation, Proposal) {
    let mut session = session();
    let (invocation, _) = lose_a_restart(monitor, world, &mut session);
    let probe = session.invocation(monitor, "observe");
    let observation = observe(monitor, world, &probe, Answer::Done)
        .expect("the probe is independent")
        .evidence;
    (invocation, proposal(monitor, observation, verdict))
}

fn proposal(monitor: &impl Ledger, observation: Receipt, verdict: Verdict) -> Proposal {
    Proposal {
        component: ACTUATOR.into(),
        unknown: monitor.unresolved_in(ACTUATOR).expect("unresolved").receipt,
        state_version: monitor.state_version(),
        head: monitor.checkpoint(),
        contract: identity(monitor.component_contract(ACTUATOR).expect("contract")),
        observation,
        verdict,
        decided_by: "a person".into(),
    }
}

/// Both monitors: an accepted proposal names the state, and leaves the ledger, the charge,
/// the recorded unknown and every denial exactly as they were.
fn a_bound_proposal_is_accepted_and_changes_nothing(monitor: &mut impl Ledger) {
    let world = World::default();
    let (invocation, proposal) = observed_after_a_lost_restart(monitor, &world, Verdict::Present);
    let before = snapshot(monitor);
    let unresolved = monitor.unresolved_in(ACTUATOR).expect("unresolved");

    let mut reconciler = Reconciler::default();
    let resolution = reconciler
        .propose(monitor, &proposal)
        .expect("bound to the unknown, the version, the contract and a fresh observation");
    assert_eq!(
        (resolution.from.as_str(), resolution.to.as_str()),
        ("Idle", "Restarted")
    );
    assert_eq!(resolution.unknown_event, unresolved.event.hash);
    assert_eq!(resolution.at, before.0);

    // History and the original idempotency result are untouched, and nothing was retried.
    assert_eq!(snapshot(monitor), before);
    assert_eq!(monitor.unresolved_in(ACTUATOR), Some(unresolved.clone()));
    let again = restart(monitor, &world, &invocation, Answer::Done).expect_err("still unknown");
    assert_eq!(again.evidence(), Some(&unresolved.receipt));
    assert_eq!(snapshot(monitor), before);
    assert_eq!(world.effects(), (1, 0, 1));

    // The prototype authorizes nothing: the charge stands, and the monitor still denies.
    let mut session = session();
    let fresh = session.invocation(monitor, "restart-again");
    assert_eq!(
        denial(restart(monitor, &world, &fresh, Answer::Done)),
        Denial::Budget
    );
    let read = session.invocation(monitor, "status");
    assert_eq!(
        denial(status(monitor, &world, &read, Answer::Done)),
        Denial::ReconciliationRequired
    );
    assert_eq!(world.effects(), (1, 0, 1));
}

#[test]
fn a_bound_proposal_is_accepted_and_changes_nothing_on_the_local_monitor() {
    a_bound_proposal_is_accepted_and_changes_nothing(&mut local(Some(1)));
}

#[test]
fn a_bound_proposal_is_accepted_and_changes_nothing_on_the_store_monitor() {
    let path = store_path("prototype");
    a_bound_proposal_is_accepted_and_changes_nothing(&mut stored(&path, Some(1)));
    let _ = std::fs::remove_dir_all(path);
}

#[test]
fn an_absent_effect_resolves_to_the_state_before_the_action() {
    let mut monitor = local(None);
    let world = World::default();
    let mut session = session();
    let applied = session.invocation(&monitor, "first");
    restart(&mut monitor, &world, &applied, Answer::Done).expect("applied");
    lose_a_restart(&mut monitor, &world, &mut session);
    let probe = session.invocation(&monitor, "observe");
    let observation = observe(&mut monitor, &world, &probe, Answer::Done)
        .expect("applied")
        .evidence;
    let resolution = Reconciler::default()
        .propose(&monitor, &proposal(&monitor, observation, Verdict::Absent))
        .expect("accepted");
    assert_eq!(
        (resolution.from.as_str(), resolution.to.as_str()),
        ("Restarted", "Restarted")
    );
}

#[test]
fn a_healthy_observation_alone_resolves_nothing() {
    let mut monitor = local(None);
    let world = World::default();
    observed_after_a_lost_restart(&mut monitor, &world, Verdict::Present);
    // Nobody proposed anything, so nothing is accepted and the monitor is where it was.
    assert!(Reconciler::default().accepted.is_empty());
    assert_eq!(
        monitor.component_state(ACTUATOR),
        Err(Denial::ReconciliationRequired)
    );
}

#[test]
fn a_duplicate_resolution_is_refused() {
    let mut monitor = local(None);
    let world = World::default();
    let (_, first) = observed_after_a_lost_restart(&mut monitor, &world, Verdict::Present);
    let mut reconciler = Reconciler::default();
    reconciler.propose(&monitor, &first).expect("accepted once");
    assert_eq!(
        reconciler.propose(&monitor, &first),
        Err(Refused::AlreadyResolved)
    );
    // The other verdict for the same unknown is a duplicate too, however fresh its evidence.
    let mut session = session();
    let probe = session.invocation(&monitor, "observe-again");
    let observation = observe(&mut monitor, &world, &probe, Answer::Done)
        .expect("applied")
        .evidence;
    let second = proposal(&monitor, observation, Verdict::Absent);
    assert_eq!(
        reconciler.propose(&monitor, &second),
        Err(Refused::AlreadyResolved)
    );
    assert_eq!(reconciler.accepted.len(), 1);
}

#[test]
fn a_stale_proposal_is_refused() {
    let world = World::default();
    let mut session = session();

    // Something was applied after the proposal was written: the version moved.
    let mut monitor = local(None);
    let (_, stale) = observed_after_a_lost_restart(&mut monitor, &world, Verdict::Present);
    let probe = session.invocation(&monitor, "later");
    observe(&mut monitor, &world, &probe, Answer::Done).expect("applied");
    assert_eq!(
        Reconciler::default().propose(&monitor, &stale),
        Err(Refused::StaleStateVersion)
    );
    // Rewriting the version does not make the old observation fresh.
    let mut rewritten = stale.clone();
    rewritten.state_version = monitor.state_version();
    rewritten.head = monitor.checkpoint();
    assert_eq!(
        Reconciler::default().propose(&monitor, &rewritten),
        Err(Refused::ObservationNotFresh)
    );

    // Something was recorded that applied nothing: the version stands and the ledger moved.
    let mut monitor = local(None);
    let (_, stale) = observed_after_a_lost_restart(&mut monitor, &world, Verdict::Present);
    let fresh = session.invocation(&monitor, "restart-again");
    assert_eq!(
        denial(restart(&mut monitor, &world, &fresh, Answer::Done)),
        Denial::ReconciliationRequired
    );
    assert_eq!(
        Reconciler::default().propose(&monitor, &stale),
        Err(Refused::StaleLedger)
    );
}

#[test]
fn a_proposal_bound_to_something_else_is_refused() {
    let world = World::default();
    let mut monitor = local(None);
    let (_, good) = observed_after_a_lost_restart(&mut monitor, &world, Verdict::Present);
    let refused = |change: &dyn Fn(&mut Proposal)| {
        let mut proposal = good.clone();
        change(&mut proposal);
        Reconciler::default()
            .propose(&monitor, &proposal)
            .expect_err("refused")
    };

    assert_eq!(
        refused(&|p| p.decided_by = " ".into()),
        Refused::NobodyDecided
    );
    assert_eq!(
        refused(&|p| p.component = PROBE.into()),
        Refused::NothingUnresolved
    );
    // Another event, or the right event with another hash, is not the unresolved action.
    assert_eq!(
        refused(&|p| p.unknown = p.observation.clone()),
        Refused::NotTheUnresolvedAction
    );
    assert_eq!(
        refused(&|p| p.unknown.event_hash = "0".repeat(64)),
        Refused::NotTheUnresolvedAction
    );
    // A contract with another rule is not the one in force.
    let mut other = contract();
    other.rules[0].to = "Idle".into();
    assert_eq!(
        refused(&|p| p.contract = identity(&other)),
        Refused::ContractChanged
    );
    // The observation has to be an event on this ledger, with its own hash.
    assert_eq!(
        refused(&|p| p.observation.sequence = 99),
        Refused::ObservationNotOnLedger
    );
    assert_eq!(
        refused(&|p| p.observation.sequence = 0),
        Refused::ObservationNotOnLedger
    );
    assert_eq!(
        refused(&|p| p.observation.event_hash = "0".repeat(64)),
        Refused::ObservationNotOnLedger
    );
    // The unknown action is not evidence about itself.
    assert_eq!(
        refused(&|p| p.observation = p.unknown.clone()),
        Refused::ObservationNotApplied
    );
}

#[test]
fn an_observation_that_is_not_independent_or_not_later_is_refused() {
    let world = World::default();
    let mut session = session();

    // A read of the actuator made before the unknown is the same component and port.
    let mut monitor = local(None);
    let read = session.invocation(&monitor, "status");
    let own = status(&mut monitor, &world, &read, Answer::Done)
        .expect("a read while the state is known")
        .evidence;
    lose_a_restart(&mut monitor, &world, &mut session);
    assert_eq!(
        Reconciler::default().propose(&monitor, &proposal(&monitor, own, Verdict::Present)),
        Err(Refused::ObservationNotIndependent)
    );

    // A probe that answered before the action says nothing about what the action did.
    let mut monitor = local(None);
    let probe = session.invocation(&monitor, "observe");
    let earlier = observe(&mut monitor, &world, &probe, Answer::Done)
        .expect("applied")
        .evidence;
    lose_a_restart(&mut monitor, &world, &mut session);
    assert_eq!(
        Reconciler::default().propose(&monitor, &proposal(&monitor, earlier, Verdict::Present)),
        Err(Refused::ObservationBeforeTheUnknown)
    );

    // A probe whose own outcome is unknown is not an observation.
    let mut monitor = local(None);
    lose_a_restart(&mut monitor, &world, &mut session);
    let probe = session.invocation(&monitor, "observe");
    let lost = observe(&mut monitor, &world, &probe, Answer::Lost)
        .expect_err("unknown")
        .evidence()
        .cloned()
        .expect("recorded");
    assert_eq!(
        Reconciler::default().propose(&monitor, &proposal(&monitor, lost, Verdict::Present)),
        Err(Refused::ObservationNotApplied)
    );
}

/// The gap that keeps this a prototype: what was accepted is not on the ledger.
#[test]
fn an_accepted_resolution_does_not_survive_the_prototype() {
    let path = store_path("prototype-reopen");
    let world = World::default();
    let mut monitor = stored(&path, None);
    let (_, proposal) = observed_after_a_lost_restart(&mut monitor, &world, Verdict::Present);
    Reconciler::default()
        .propose(&monitor, &proposal)
        .expect("accepted");
    drop(monitor);

    let monitor = stored(&path, None);
    assert!(monitor.unresolved(ACTUATOR).is_some());
    // A new prototype has no record of the first, so it accepts the same proposal again.
    assert!(Reconciler::default().propose(&monitor, &proposal).is_ok());
    let _ = std::fs::remove_dir_all(path);
}

/// What exists today: a person carrying a ledger forward may name a state for an unresolved
/// component. It needs an unrelated change to carry, and it is bound to no unknown event and
/// no observation, so it is not the reconciliation this prototype describes.
#[test]
fn carrying_a_ledger_forward_is_the_only_operation_that_names_a_state_today() {
    let path = store_path("prototype-carry");
    let world = World::default();
    let mut session = session();
    let mut monitor = stored(&path, None);
    let (invocation, error) = lose_a_restart(&mut monitor, &world, &mut session);
    drop(monitor);

    let named = Acceptance {
        by: "a person".into(),
        reason: "the service was seen running".into(),
        states: [(ACTUATOR.to_owned(), "Restarted".to_owned())].into(),
    };
    // With nothing else changed there is nothing to carry, and so no way to name the state.
    assert!(StoreTransitionMonitor::carry_forward(&path, policies(None), &named).is_err());
    let wider = policies(Some(5));
    StoreTransitionMonitor::carry_forward(&path, wider.clone(), &named).expect("carried forward");

    let mut monitor = StoreTransitionMonitor::open(&path, wider).expect("open");
    assert_eq!(monitor.component_state(ACTUATOR), Ok(Some("Restarted")));
    assert_eq!(monitor.unresolved(ACTUATOR), None);
    // The unknown event, its receipt and its idempotency result are all still there.
    assert!(matches!(
        monitor.events()[0].outcome,
        Outcome::Unknown { .. }
    ));
    let again =
        restart(&mut monitor, &world, &invocation, Answer::Done).expect_err("still unknown");
    assert_eq!(again.evidence(), error.evidence());
    assert_eq!(world.effects(), (1, 0, 0));
    let _ = std::fs::remove_dir_all(path);
}
