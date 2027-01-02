# Component state contracts

A state contract describes which transitions may run and where a successful
call takes the component. Declare the states once and place the edges on the
methods that perform the work. The guide introduces them for a user in
[State](../guide/state.md) and [Rules between components](../guide/rules-between-components.md); this
page is the contract of `velocity-contract` and of what `check` does with it.

```rust
#[velocity::state(initial = Ready, terminal = [Completed])]
enum Phase { Ready, Modified, Verified, Completed }

#[velocity::component(state = Phase)]
impl<W: Workspace> Task<W> {
    #[transition(id = "task.edit.v1", port = "workspace",
        from = [Ready, Modified, Verified], to = Modified)]
    fn edit(&self) -> Result<u64, String> {
        self.workspace.edit()
    }

    #[transition(id = "task.verify.v1", port = "workspace",
        from = [Modified], to = Verified)]
    async fn verify(&self) -> Result<u64, String> {
        self.workspace.verify().await
    }

    #[transition(id = "task.complete.v1", port = "workspace",
        from = [Verified], to = Completed)]
    fn complete(&self) -> Result<u64, String> {
        self.workspace.complete()
    }
}
```

The enum has unit variants. The terminal list is optional. Use bare variant
names in each rule. Every transition on a stateful impl needs a nonempty
source list and one target. Composition validation rejects duplicate states,
unknown names, incomplete or ambiguous rules and outgoing terminal edges.

The existing `#[component]` form stays stateless. Handwritten Rust
`ComponentDescriptor` literals now need `contract: None` or a matching
`Some(Contract)`. Existing serialized compositions without a contract still
load. A generated stateful method refuses a missing or mismatched contract.

## Read the graph

In an application's directory, run the following commands.

```sh
cargo velocity graph
cargo velocity graph --json
cargo velocity check --json
```

The default graph is Graphviz DOT. JSON includes each contract, its digest,
one shortest path from the initial state to every reachable state, unreachable
states, reachable nonterminal dead ends and reachable states with no path to
a declared terminal. A cycle can have outgoing edges and still have no path
to completion. With no terminals declared, the last analysis is omitted from
consideration and returns an empty list.

The graph assumes applied effects. It does not account for actual input values,
policy denials, budgets, external changes or combinations of independent
components. Reachability findings are diagnostic. They do not by themselves
fail a check or prove the implementation satisfies a general invariant.

## Runtime behavior

Each monitor keeps one state per component ID. Use separate ledgers for
independent tasks. Inspect `monitor.component_state("Task")` to obtain the
known state, `Ok(None)` for a stateless or unknown component, or
`Err(Denial::ReconciliationRequired)` after an unresolved effect.

| Event | State effect |
|---|---|
| Exact idempotent retry | Return the previous outcome without executing or advancing again. |
| Illegal source state | Record InvalidState before budget reservation or port access. |
| Applied | Advance the component and increment the monitor version. |
| Rejected | Keep the prior state and the budget charge. |
| Unknown, including an interrupted authorized future | Mark the component unresolved and block fresh work on it. |
| Interrupted: the program was killed in the call, or its body panicked | Keep the prior state and the budget charge. Nothing is blocked. |

`monitor.unresolved("Task")` names the transition that left a component
unresolved: the recorded event, whose outcome is `Unknown`, and the receipt its
caller was given. It is `None` while the state is known. It reads the ledger
and changes nothing: the component stays unresolved, an exact retry is still
given that same receipt, and every other call on the component is still denied,
reads included. A denial does not always say so. Policy is checked before state,
so a spent budget is reported as `Budget`; ask `unresolved` instead of reading
the denial.

There is no reconciliation transition yet. An applied transition on another
component, such as a health probe, is evidence and clears nothing. Investigate
external effects before starting a reconciled ledger. Never discard the old
evidence.
Reopening a persistent monitor checks the saved state against its event
history and refuses composition drift for stateful ledgers. The application
owns persistence of its actual workspace data.

## Transitions that only read

A transition marked `kind = "read"` is not part of the state graph. It takes no `from` or `to`,
runs in every state including a terminal one, leaves the state as it was and does not advance the
state version. Its policy still governs it and the ledger still records it. The composition lists
it under the component's `reads`. Exploration and the graph ignore it, since it adds no edge. The
monitor takes the declaration on trust: it cannot check that the body changes nothing.

## Feedback and scope

The CLI records contract digests by component in reports and checkpoints.
`contract:Task` is an affected-test dependency. A rule change invalidates
the relevant cached tests even when their file inputs stay fixed. State
changes are printed in the monitor trace. Full verification still compares
the resulting behavior to explicitly accepted baselines.

The contract above establishes a sequencing property for edits made through the
monitor. An external editor can change files without issuing a transition.
A production workspace must bind verification to a source revision and
recheck it at completion. General data predicates remain future work.

## Guards between components

A contract belongs to one component. A rule about two of them, such as "a tool runs only for a
call the turn has cleared", is a guard, declared where the components are wired together:

```rust
CompositionDescriptor::new("app", &policies())
    .with::<Turn<C, I>>()
    .with::<FileTools<F>>()
    .guard(Guard::on_component("Files").while_in("Turn", ["Cleared"]))
```

- `Guard::on("files.write.v1")` guards one transition. `Guard::on_component("Files")` guards
  every transition of a component, reads included.
- `.while_in("Turn", ["Cleared"])` names the component whose state decides, and the states that
  allow. `.or_while_in("Recipe", ["Running"])` adds another way to be allowed.
- A guard is wiring, so it lives in the composition and not on the transition: a component that
  named its neighbours could not be used in another application. It is part of the
  composition's identity, so adding one shows as a composition change once a person has
  accepted a composition.

The monitor checks a guard after the policy and the component's own state, and before the call
is counted against the budget. A guard that
is not met is a denial, `GuardNotMet`, recorded like any other, with the guard as written and
where the named components stand: `Turn is Idle`. A component awaiting reconciliation is in no
state, so a guard that names it is not met.

`validate` refuses a guard it cannot check: an unknown transition, component or state, a
component with no contract, a guard on a component's own transitions (that is what `from` is
for), or the same guard twice.

A guard only reads. It cannot say "exactly once per clearance": after one tool call the turn is
still `Cleared`, and a second is allowed until the turn moves. Keep such a rule in the
component that moves, and state the part a guard does give as an invariant, below.

Guards are not checked again when a ledger is replayed, and the generated test suite does not
yet produce cases for them. Write a test of the denial by hand.

## Invariant exploration

Declare independent obligations in `Velocity.toml`. For example, an application that edits and verifies a task
requires a successful verification since the most recent edit.

```toml
[[invariants]]
id = "fresh_verification"
component = "Task"
assertion = { kind = "requires", transition = "task.complete.v1", prerequisite = "task.verify.v1", invalidated_by = ["task.edit.v1"] }
```

```sh
cargo velocity invariants
cargo velocity explore --json
cargo velocity counterexample --depth=4
```

The CLI loads the composition from the application. Exploration follows declared applied edges without invoking transition
handlers. It excludes policies, budgets, payloads and external effects. A
verdict applies to that model only.

An invariant names one `component`, or several as `components = ["Turn", "Files"]`. Several are
explored together: a joint state is one state per stateful component, written
`Turn=Cleared, Recipe=Idle`, and a step is one transition on one component, taken only when its
own contract and every guard on it allow. Components that guards connect to the ones named are
brought in. Across components, `requires` may name transitions of different components,
`forbid_state` takes states that must never hold together (`Turn=Prompted, Recipe=Running`),
and `no_dead_ends` says no joint state is stuck: not final for every component, with no step
that changes a state. A joint graph is walked up to 20,000 states; past that a finding is
`bounded`, not `verified`.

Whether or not an invariant names them, each group of components that guards connect is checked
for two mistakes in the wiring: a joint state nothing can leave, as when two guards wait on
each other, and a guarded transition no reachable state allows. Either fails `check` and
`explore`, with the path to the stuck state.

Past 20,000 joint states the walk stops. A mistake it met before that still fails the run. What
lies further on is left open: `stuck` is `bounded`, `never_allowed` is empty, `check` passes and
says so in `next`, and `explore` exits 2.

- `requires` starts unsatisfied. A prerequisite sets a bit and any transition in
  `invalidated_by` clears it. The guarded transition checks the bit before
  changing it. An unreachable guarded transition gives a vacuous result.
- `forbid_state` takes a `state` name and checks every reachable state including
  the initial one.
- `no_dead_ends` requires an outgoing edge at each reachable nonterminal.
- `can_finish` checks whether each reachable state has some path to a terminal.
  It uses full graph reachability even when the search for a failing prefix is
  depth limited. An infinite loop can still occur when an exit exists.

Breadth-first search visits each state once per assertion, or twice at most
for `requires` to distinguish verification histories. Each violation includes
a shortest sequence of applied edges. An empty sequence means the initial
state violates the assertion. For example, a faulty self-loop that invalidates
verification but leaves the state Verified can yield
`edit → verify → revise → complete`.

By default search runs to exhaustion or the first violation per assertion.
`--depth=N` limits witness length. Exploration exits 0 for verified, 1 for
a violation or input error, and 2 when inconclusive or no invariants exist.
`counterexample` filters out verified findings. JSON includes the verdict,
scope, visited count, edges checked, depth and any witness.

`check` evaluates all declared invariants without a depth limit even when
tests are reused. Violated or vacuous obligations fail verification and appear
in the revision diagnosis. Projects without declarations retain existing check
behavior. These checks introduce no human approval step.

## Changing a contract under a ledger that has history

A store-backed monitor refuses to open when its history was recorded under different state
contracts. A person accepts the change and the ledger carries on with its history intact. See
[When a ledger's rules change](monitor.md#when-a-ledgers-rules-change).
