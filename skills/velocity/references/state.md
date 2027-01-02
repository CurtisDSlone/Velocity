# State contracts, guards and ledgers

Programs that show all of this: [task.rs](../examples/src/task.rs), the guard in [composition.rs](../examples/src/composition.rs) and the invariants in [Velocity.toml](../examples/Velocity.toml).

## A stateful component

```rust
#[velocity::state(initial = Ready, terminal = [Completed])]
pub enum Phase { Ready, Modified, Verified, Completed }

#[component(state = Phase)]
impl<N: Notes> Task<N> {
    #[transition(id = EDIT, port = PORT, from = [Ready, Modified, Verified], to = Modified)]
    pub fn edit(&self, cause: String) -> Result<(), String> { Ok(()) }

    #[transition(id = VERIFY, port = PORT, from = [Modified], to = Verified)]
    pub fn verify(&self, passed: bool) -> Result<(), String> { ... }
}
```

- The states are a unit enum. Every transition gives a source list and one target; a `kind = "read"` transition gives neither and runs in every state.
- A call from a state not in `from` is denied as `InvalidState { current }` and the body does not run. A body that returns `Err` is `rejected` and the state stays where it was.
- A contract needs no terminal state: a component that cycles declares none and states `no_dead_ends` as its invariant.
- A component that only records state still names a port, because every transition does. Declare it on the port of the component it is about, import that port's trait and `PORT`, and hold the binding in a field no transition uses, as [task.rs](../examples/src/task.rs) does with the notes. Do not give it a port trait and a fake of its own on the same port ID.
- The scaffolder does not write state contracts. `add component` and `add transition` produce stateless code: write a stateful component by hand from this page, and add `from` and `to` to a method `add transition` printed.
- An `Unknown` outcome (a pending transition was dropped, or a binding reported that it cannot tell) blocks that component pending reconciliation. `monitor.unresolved("Task")` gives the event and the receipt of that transition, or `None`. It only reads: nothing resolves an unknown outcome yet, and a probe on another component that answers "healthy" is evidence, not a resolution. Stop and report; do not retry on a new ledger.
- A call that was running when its program was killed, or whose body panicked, is recorded as `Interrupted`. The component keeps the state it was in and nothing is blocked, though the effect may have happened. After `StoreTransitionMonitor::open`, `monitor.interrupted()` gives that event when the ledger ends with one: check the world, or tell the person, before repeating the work.
- Inspect the declared graph with `cargo velocity graph` (Graphviz DOT) or `cargo velocity graph --json`.
- Test illegal orderings, rejection, cancellation and retries as well as the successful path.

## Invariants

State what must hold on every path apart from the transitions themselves, in `Velocity.toml`:

```toml
[[invariants]]
id = "fresh_verification"
component = "Task"
assertion = { kind = "requires", transition = "task.complete.v1", prerequisite = "task.verify.v1", invalidated_by = ["task.edit.v1"] }

[[invariants]]
id = "can_finish"
component = "Task"
assertion = { kind = "can_finish" }
```

The kinds used here: `requires` (a transition applies only after its prerequisite, with nothing in `invalidated_by` since; leave `invalidated_by` out when nothing undoes it), `can_finish` (a terminal state is reachable from every state) and `no_dead_ends` (every reachable state that is not terminal has a way out, so it holds for a contract with terminal states too). `check` reports each under `invariants` and fails on a violation, with the path that breaks it. `cargo velocity invariants`, `explore` and `counterexample --depth=N` run the same analysis on its own. It follows the declared edges without running any body, so it says nothing about policies, budgets or values.

## A rule about two components

A rule about two components is a guard in the composition, not code in the caller:

```rust
.guard(Guard::on_component("Files").while_in("Turn", ["Cleared"]))   // every transition of Files
.guard(Guard::on("mail.send.v1").while_in("Task", ["Verified", "Completed"]))   // one transition
```

- The monitor denies anything else as `GuardNotMet { guard, found }`, naming the guard as written and where the other component stands. A guard holds a `kind = "read"` transition like any other.
- `.or_while_in(component, [states])` adds an alternative.
- Do not remove or widen a guard to get a pass: like a policy, it is a rule a person set.
- A test of a guarded component on its own builds a composition without the neighbour: `#[velocity::test(composition = alone())]`.
- State what the guard is for as an invariant over both, with `components = ["Task", "Mailer"]` in place of `component`.
- `check` fails, under `guards`, when guards leave a joint state nothing can leave or a guarded transition nothing allows. Past 20,000 joint states it leaves the rest open, says so in `next` and passes: tell the person, and join fewer components with guards if it has to be settled.
- A guard cannot count: "once per clearance" stays in the component that moves.

## A ledger that refuses to open

A `StoreTransitionMonitor` keeps its history in a store. Once that history holds a transition, `open` refuses policies other than the ones it was recorded under, and refuses changed state contracts. That is expected after you change a policy file or a `#[state]` enum in an application that keeps a ledger between runs.

- `StoreTransitionMonitor::pending_change(path, policies)` returns what differs: which policies and contracts were added, removed or changed, which components keep their state, and which are `unplaced` because their current state no longer exists.
- Applications may opt into `StoreTransitionMonitor::extend_stateless(path, policies)` for additive stateless components whose writes always require approval. The monitor attributes migrations to `velocity:stateless-extension`. A false result leaves the decision pending.
- `StoreTransitionMonitor::carry_forward(path, policies, &Acceptance { by, reason, states })` records a person's acceptance on the history and lets the ledger continue. The history, budgets already used and requests already answered all stay. `states` must name a state for every unplaced component.
- **Accepting is a person's decision, like `approve`.** In application code, show the change and ask where a person answers. Never call `carry_forward` yourself to get past a refusal, in a test of real data or anywhere else. Report the change and let the person decide.
- A change that touches no state contract and no policy, such as a new stateless component, opens without a record. A ledger with no history yet takes whatever policies it is opened with.
