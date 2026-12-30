# The monitor, policies and the ledger

Every transition passes through a monitor. The monitor decides whether the transition may run,
runs it, and records what happened. This page covers what it checks, the policy files that
govern it, the two monitors, and what to do when a ledger's rules change under it.

## What the monitor does with a call

In order, for every transition:

1. Find the binding the composition names for the transition's port. None: denied.
2. Check the request. A repeat of one already answered returns the earlier answer without
   running anything. A stale state version is a conflict.
3. Check the policy: the capability, the approval the invocation presents, and the budget.
4. In a stateful component, check the transition may start from the current state.
5. Check each [guard](contracts.md#guards-between-components) the composition puts on the
   transition: the other component must be in one of the states the guard names.
6. Count the call against the budget.
7. Open the port and run the body. The port is closed to everything else.
8. Settle: record the outcome and, when applied, advance the state.

| Outcome | Meaning | Budget used | State |
|---|---|---|---|
| applied | the body returned `Ok` | yes | advances |
| rejected | the body returned `Err` | yes | unchanged |
| denied | a check in steps 1 to 6 failed; the body did not run | no | unchanged |
| unknown | the body reported it cannot tell, or an authorized `async` call was dropped | yes | the component is blocked until reconciled |

Only policy, state and guards produce `denied`. A body that decides not to act returns `Err`, which is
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

One YAML file per policy in `velocity/policies/` beside `Velocity.toml`. Every file there is
loaded; nothing lists them. A transition with no policy fails `check`.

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
    trace: hashes                 # record hashes of input and output, not the values
```

- **Names.** `id` must match the `policy` of the `#[transition]`, and `capabilities` must
  include its `capability`. Both sides default to the transition's ID without its version, so
  they agree unless you name one differently.
- **Approvals.** The invocation must present one of the listed approvals with `approved_by`.
- **Input conditions.** `unless` and `denies` test the call's recorded input. `input` is a
  path: a parameter's name, then object keys and list positions, separated by dots
  (`command.0`). Each condition has exactly one test: `equals` (any JSON value, `null`
  included), `one_of` (a list of values) or `starts_with` (a string). There are no patterns.
  A path that leads nowhere does not match. A `denies` rule whose first name is not a parameter
  of the transition denies every call, because a rule that cannot be read was not passed. A
  denied call is `Denial::InputDenied`, carrying the rule as written, and no approval lifts it.
  `Policy::approval_for(&input)` and `Policy::denying(&input)` answer the same questions for
  code that asks a person before it calls.
- **Budgets.** `window: run` is the only window. It means the life of the monitor's ledger: a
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
state on either.

A store-backed transition writes what it added and nothing more, so its cost does not grow with
the ledger. It is still far dearer than an in-memory one, because each object and each ref is
synced to disk before the call returns: [performance.md](performance.md) has both numbers. The
ledger's format is in [store.md](store.md#what-one-transition-writes).

Under `cargo velocity`, a local monitor that recorded anything writes a trace named after the
test when it is dropped, so a test produces evidence without writing any.

## The port guard

A binding's port methods stop with a panic unless the monitor is running a transition declared
on that port, on that thread. So a call around the monitor fails the first time it runs, and
the message names the method and the port.

What the guard does not see is code that reaches the outside world with no port at all, such as
a component calling `std::fs` directly. `check` reads the source for the standard ways of doing
that and lists them; see [Effects with no port](check.md#effects-with-no-port).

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

`pending_change` reports the difference. `carry_forward` records a person's acceptance of it as
one more entry on the history, and the ledger continues.

- A component keeps its state when the new contract still has a state of that name.
- A new component starts in its initial state. A removed one is no longer tracked.
- A component whose state the new contract lacks is *unplaced*. The acceptance must name the
  state it continues in.
- A component waiting for reconciliation stays that way unless the acceptance names a state.
- Events recorded before the change stay on the chain and their hashes are still verified. They
  are not replayed against the new contract, since it may have no rule for them.
- Budgets already used and requests already answered are kept.
- The state version advances, so a call prepared before the change is stale after it.

`carried_forward()` lists every acceptance on a ledger's history.

Accepting is a person's decision, like approving a trace. An application shows the change and
asks where a person answers.

A change that touches no state contract and no policy, such as a new stateless component, opens
without a record.
