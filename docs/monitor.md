# The monitor, policies and the ledger

Every transition passes through a monitor. The monitor decides whether the transition may run,
runs it, and records what happened. This page covers what it checks, the policy files that
govern it, the two monitors, and what to do when a ledger's rules change under it. The pipeline
is in `crates/velocity-core/src/lib.rs`, and the reader of policy files in
`crates/velocity-contract/src/policy.rs`. The guide tells the same story for a user:
[The monitor](../guide/monitor.md) and [Policies](../guide/policies.md).

## What the monitor does with a call

In order, for every transition:

1. Find the binding the composition names for the transition's port. None: denied.
2. Check the request. A repeat of one already answered returns the earlier answer without
   running anything. The same key with a different input is a conflict, and so is a stale
   state version.
3. Check the policy, in this order: that there is one for the transition, its ID, the
   capability, the inputs it denies, the approval the invocation presents, and the budget.
4. In a stateful component, check the transition may start from the current state.
5. Check each [guard](contracts.md#guards-between-components) the composition puts on the
   transition: the other component must be in one of the states the guard names.
6. Count the call against the budget.
7. Open the port and run the body. The port is closed to everything else.
8. Settle: record the outcome and, when applied, advance the state. The record names the
   binding that ran, which is the one whose method the body entered first. Where that is not the
   composition's, the call still counts and its receipt, its event and its trace say so. A body
   that reached no port is recorded under the composition's.

```mermaid
sequenceDiagram
  participant App as application
  participant Mon as monitor
  participant Body as transition body
  participant Port as binding
  App->>Mon: invocation and input
  alt already answered
    Mon-->>App: the earlier answer, and nothing runs
  else a check fails
    Mon->>Mon: record denied
    Mon-->>App: Denied, with the reason
  else allowed
    Mon->>Mon: count the call, open the port
    Mon->>Body: run
    Body->>Port: the one call outside
    Port-->>Body: answer
    Body-->>Mon: Ok or Err
    Mon->>Mon: close the port, record, advance the state when Ok
    Mon-->>App: receipt or error
  end
```

| Outcome | Meaning | Budget used | State |
|---|---|---|---|
| applied | the body returned `Ok` | yes | advances |
| rejected | the body returned `Err` | yes | unchanged |
| denied | a check in steps 1 to 6 failed; the body did not run | no | unchanged |
| unknown | the body reported it cannot tell, or an authorized `async` call was dropped | yes | a component with a state contract is blocked until reconciled |
| interrupted | the call began, and the program ended or the body panicked before it settled | yes | unchanged; nothing is blocked |

Only the monitor produces `denied`. A body that decides not to act returns `Err`, which is
`rejected`. Keep error text to one line, since a trace is one decision per line.

## Sessions and invocations

Get every invocation from a `Session`. It supplies a fresh request ID and the state version the
monitor expects.

```rust
let mut session = velocity::Session::new("fixed-id", "app@1.0");
let invocation = session.invocation(&monitor, "send").approved_by("editor");
```

A hand-built invocation is usually refused as a state conflict or treated as a retry. Give a
session a fixed ID in tests so traces are the same on every run.

## Policies

One YAML file per policy in `velocity/policies/` beside `Velocity.toml`, ending in `.yaml` or
`.yml`. Every file there is loaded; nothing lists them. A file holds exactly one policy, and a
key it does not know is an error. A transition with no policy fails `check`.

The smallest policy names its transition and nothing else:

```yaml
version: v1
policies:
  - transition: mail.send.v1
```

Everything a policy can say:

```yaml
version: v1
policies:
  - transition: mail.send.v1
    id: mail.send                 # default: the transition without its version
    capabilities: [mail.send]     # default: the same
    requires:
      approvals: [editor]         # leave out when no approval is needed
      unless:                     # the approval is waived when every one of these holds
        - input: to
          starts_with: "team-"
    denies:                       # the call is denied when any one of these holds
      - input: attachments.0.kind
        one_of: [exe, bat]
    budgets:
      requests:
        limit: 5                  # leave out `budgets` for no limit
        window: run
    trace: hashes                 # record hashes of input, output and error text, not the values
```

- **Names.** `id` must match the `policy` of the `#[transition]`, and `capabilities` must
  include its `capability`. Both sides default to the transition's ID without its version, so
  they agree unless you name one differently.
- **Capabilities.** The list holds exactly one.
- **Approvals.** The list holds at most one. The invocation must present it with `approved_by`.
  `unless` needs an approval to waive.
- **Input conditions.** `unless` and `denies` test the call's recorded input. `input` is a
  path: a parameter's name, then object keys and list positions, separated by dots
  (`command.0`). Each condition has exactly one test: `equals` (any JSON value, `null`
  included), `one_of` (a list of values) or `starts_with` (a string). There are no patterns.
  A path that leads nowhere does not match. A `denies` rule whose first name is not a parameter
  of the transition denies every call, because a rule that cannot be read was not passed. A
  denied call is `Denial::InputDenied`, carrying the rule as written, and no approval lifts it.
  `Policy::approval_for(&input)` and `Policy::denying(&input)` answer the same questions for
  code that asks a person before it calls.
- **Budgets.** `limit` is above zero. `window: run` is the only window. It means the life of the monitor's ledger: a
  local monitor starts fresh each time, a store-backed one keeps counting across restarts. A
  budget counts every call the monitor let through, including ones whose body then failed.
- **Shared policies.** A policy kept outside `velocity/policies/` is listed in `Velocity.toml`
  under `[[policies]]` with an `id` and a `path`.

The composition records a hash of the policies. Changing a policy is a behavior change: once a
person has accepted a composition, `check` reports a changed policy as a composition change.

## The two monitors

| | `LocalTransitionMonitor` | `StoreTransitionMonitor` |
|---|---|---|
| Keeps its ledger | in memory | in a store directory |
| Use it for | tests and simulations | a program that must remember across runs |
| Built with | `new(&composition, policies)` | `open(path, policies)`, over a store whose composition was selected with `CompositionDescriptor::select` or `cargo velocity bootstrap` |
| Evidence | writes a trace when dropped, under `cargo velocity` | hash-linked commits in the [store](store.md) |

Both run the same pipeline. `monitor.component_state("Task")` gives a component's current
state on either, and `monitor.unresolved("Task")` gives the transition whose unknown outcome
left it waiting for reconciliation.

## After a program is killed

The store-backed monitor leaves a note of each call in the store before the body runs, and takes
it away when the record is written. A program killed in between leaves the note, and the next one
to open the ledger records the call from it as `interrupted`.

- The effect may have happened or not. Nobody was there to see, so nothing is claimed.
- The component stays in the state it was in, and the next call on it is decided as usual. This
  is where it differs from `unknown`, which the program itself reported. If the state must not
  be trusted, look at the world before the next call.
- The same request again is not run. It gets `TransitionError::Unknown`, with `the program ended
  before the call did` as the reason. Work to be repeated needs a new request.
- The binding in the record is the one the composition names. Which one ran is known only once the
  call has settled.

`monitor.interrupted()` gives the event when it is the last on the ledger. Ask right after
`open`, to tell a person or to look at the world first. The next recorded call puts it behind, and it
stays in `monitor.events()`.

A ledger opened under [changed rules](#when-a-ledgers-rules-change) is refused first, and the call
is recorded once the change is accepted. A call whose body panics is recorded as `interrupted` by
both monitors, with `the call panicked` as the reason, and the panic goes on to the caller. The
text of the panic is not recorded. In an `async` body a panic is a dropped call, and is `unknown`.

The note is not synced to disk, since every call would wait for that. So a power cut, unlike a kill,
can lose it, and then the ledger does not mention the call.

## After an unknown outcome

An unknown outcome on a component with a state contract leaves its state unknown, and the
monitor then denies every transition on it, reads included, as `ReconciliationRequired`.

| Call | What happens |
|---|---|
| the same request again, with the invocation that was sent | the recorded `Unknown` and its receipt are returned; the body does not run and nothing is recorded |
| a fresh request on the component, read or not | denied before the binding. The reason is `ReconciliationRequired` unless policy refuses first: a spent budget is `Budget` |
| a transition on another component | decided on its own. Applied, it is evidence on the ledger and changes nothing about the unresolved one |
| a transition guarded on the component | `GuardNotMet`, since the component is in no known state |

`unresolved(component)` returns an `Unresolved { component, event, receipt }`: the event as
recorded and the receipt the caller was given. It is `None` when the state is known. It is a
read of the ledger on both monitors, and the store-backed one answers the same after it is
reopened and after the ledger is carried forward. Nothing it returns is permission to act.

No operation resolves an unknown outcome. The one thing that names a state for an unresolved
component is a person [carrying the ledger forward](#when-a-ledgers-rules-change), which needs
a change of rules to carry and is tied to no observation.

A store-backed transition writes what it added and nothing more, so its cost does not grow with
the ledger. It is still far dearer than an in-memory one, because each object and each ref is
synced to disk before the call returns: [performance.md](performance.md) has both numbers. The
ledger's format is in [store.md](store.md#what-one-transition-writes).

One process at a time makes a call on a ledger. Before anything runs, a store-backed monitor takes
a hold on the store and looks whether the ledger is where it left it. If another process is in the
middle of a call, or has written since this one opened the ledger, the call fails with `the call did
not run: …`. The first can be tried again. After the second, open the ledger again. The hold is the
operating system's, so it goes when its process does, however that ends.

When a store-backed monitor still cannot write a call's evidence, as on a full disk, the call fails
with `commit evidence: …` and the monitor refuses every later call in that process. The body may
have run. What is left on disk, and when such a ledger opens again, is in
[store.md](store.md#how-a-write-reaches-the-disk).

Under `cargo velocity`, a local monitor that recorded anything writes a trace named after the
test when it is dropped, so a test produces evidence without writing any.

## The port guard

A binding's port methods stop with a panic unless the monitor is running a transition declared
on that port, on that thread. So a call around the monitor fails the first time it runs, and
the message names the method and the port. The same guard tells the monitor which binding runs.
After a ledger is opened again only the hash of another binding is left, and a trace shows
`[another binding, sha256:…]`; a repeat of such a call gives a receipt that names the composition's.

What the guard does not see is code that reaches the outside world with no port at all, such as
a component calling `std::fs` directly. `check` reads the source for the standard ways of doing
that and fails on each one outside a binding, a test or a place a person declared; see
[Effects with no port](check.md#effects-with-no-port).

## When a ledger's rules change

A store-backed monitor refuses to open when its history was recorded under different policies
or different state contracts. A ledger with no history yet takes whatever it is opened with.

```rust
if let Some(change) = StoreTransitionMonitor::pending_change(path, policies)? {
    println!("{change}");            // what was added, removed or changed
    // ask a person, then:
    StoreTransitionMonitor::carry_forward(path, policies, &Acceptance { by, reason, states })?;
}
```

Applications can opt into `StoreTransitionMonitor::extend_stateless(path, policies)`.
It returns true when no change is needed or it has recorded an additive extension
as `velocity:stateless-extension`. Existing components, ports, bindings, guards and
policies must remain present. New components must be stateless, with approval required
for each new write and no approval exceptions. A false result leaves the change pending.
The application can still offer read-only browsing while a person reviews it.

`pending_change` reports the difference. `carry_forward` records a person's acceptance of it as
one more entry on the history, and the ledger continues.

- A component keeps its state when the new contract still has a state of that name.
- A new component starts in its initial state. A removed one is no longer tracked.
- A component whose state the new contract lacks is *unplaced*. The acceptance must name the
  state it continues in.
- A component waiting for reconciliation stays that way unless the acceptance names a state.
- Events recorded before the change stay on the chain and their hashes are still verified. They
  are not replayed against the new contract, since it may have no rule for them.
- Requests already answered are kept, and so is the budget used by each transition that still
  has a policy.
- The state version advances, so a call prepared before the change is stale after it.

`carried_forward()` lists every acceptance on a ledger's history.

Accepting is a person's decision, like approving a trace. An application shows the change and
asks where a person answers.

A change that touches no state contract and no policy, such as a new stateless component, opens
without a record.
