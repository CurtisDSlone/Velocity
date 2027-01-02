# State contracts

Some work has an order. A task is verified before it is completed. A seat is held before it is
paid for. A **state contract** writes that order down in the component: the states it can be in,
and which transition leads from where to where. The monitor then refuses a step taken out of
order, and `cargo velocity` can read the whole order as a graph before anything runs.

After this page you can read a contract, say what happens to a call it does not allow, and use
the analysis to find a mistake in the order itself.

![The states of a task and eight recorded calls that move through them](art/state-task.svg)
*Eight calls from one test, as recorded. Call 6 asks to complete a task that was edited after it
was verified. Its code never runs.*

## What a contract looks like

This is the component from the drawing, out of the examples that come with every new project:

```rust
#[state(initial = Ready, terminal = [Completed])]
pub enum Phase {
    Ready,
    Modified,
    Verified,
    Completed,
}

#[component(state = Phase)]
impl<N: Notes> Task<N> {
    #[transition(id = EDIT, port = PORT, from = [Ready, Modified, Verified], to = Modified)]
    pub fn edit(&self, cause: String) -> Result<(), String> { /* ... */ }

    #[transition(id = VERIFY, port = PORT, from = [Modified], to = Verified)]
    pub fn verify(&self, passed: bool) -> Result<(), String> { /* ... */ }

    #[transition(id = COMPLETE, port = PORT, from = [Verified], to = Completed)]
    pub fn complete(&self) -> Result<(), String> { /* ... */ }
}
```

| Part | Says |
|---|---|
| `initial` | the state it starts in, when the monitor's record is new |
| `terminal` | states where the work is over. No transition may leave one. Leave it out when the work goes round and never ends |
| `from` | the states a call may start in |
| `to` | the one state an applied call leads to |
| `kind = "read"` | in place of `from` and `to`: runs in every state, a terminal one too, and moves none |

Nothing in the component stores the state. The **monitor** keeps it, one state for each
component ID, and moves it when a call is applied. The body of a transition cannot set it, skip
it or forget it. The monitor's record of every call is its **ledger**. Two things that move on their
own, such as two seats or two tasks, need two ledgers or two components.

## What happens to a call

| The call | State afterwards | In the record |
|---|---|---|
| is allowed and its body returns `Ok` | the one in `to` | `applied` |
| is allowed and its body returns `Err` | as it was | `rejected` |
| starts from a state not in `from` | as it was. The body does not run and no budget is used | `denied: InvalidState { current: "Modified" }` |
| repeats a request that was already answered | as it was | nothing new: the first answer is returned |
| ends without anybody knowing what it did | not known | `unknown`, then `denied: ReconciliationRequired` for each new call, reads too |
| is cut off because the program was killed or the body panicked | as it was | `interrupted` |

The row before the last is the rule for work your program saw cut off: a timeout, a dropped connection,
a call somebody stopped. The monitor does not guess. After the last row it does not either: the state is
the one from before the call, so look at the world first. See
[Stream and cancel](stream-and-cancel.md).

The policy is asked before the state. A call that has no budget left is denied as `Budget`, even
when its state is wrong too. [The monitor](monitor.md) has the whole order.

In a trace, each call of a component with a contract has a `state` line:

```text
#5 task.edit.v1 on Task.notes.files [ReplayNotes Replay] capability=task.edit approval=none -> applied
    state Verified -> Modified
    in  {"cause":"notes.save"}
    out null
#6 task.complete.v1 on Task.notes.files [ReplayNotes Replay] capability=task.complete approval=none -> denied: InvalidState { current: "Modified" }
    state Modified -> Modified
    in  {}
```

## What is refused before anything runs

A contract that cannot be right stops the build or the check:

| Mistake | You see |
|---|---|
| a state that is not in the enum | a compile error at the misspelt name |
| `from` with no `to`, or neither | `#[transition] is missing`, and the key it needs |
| `from` or `to` on a read | `a read runs in any state and changes none`, and what to remove |
| a transition that leaves a terminal state | `the composition is not valid: component Task: task.verify.v1 leaves terminal state Completed` |

A contract can be well formed and still be a bad plan. That is what the graph is for.

## Read the graph

```sh
cargo velocity graph
```

It prints every contract in Graphviz DOT, for any viewer of that format. `--json` adds an
analysis: the shortest path to each state, and three lists that should be empty. To show all
three, this task was given states it should not have:

![A task contract with a dead end, a state that can never finish, and a state nothing reaches](art/state-findings.svg)
*Three different mistakes. `Parked` is not a dead end, because it has a way out: back to itself.*

```text
"cannot_finish": [
  "Abandoned",
  "Parked"
],
"dead_ends": [
  "Abandoned"
],
"unreachable": [
  "Archived"
]
```

These lists report. They fail nothing by themselves, because only you know whether a state was
meant that way: make `Abandoned` terminal and it leaves both lists. What must never happen is for
you to say, as an invariant.

## Say what must hold

An **invariant** is a statement about every path through the graph, kept in `Velocity.toml`,
apart from the code it is about. Someone who changes the transitions then has to meet a rule
they did not write in the same edit.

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

| `kind` | Holds when |
|---|---|
| `requires` | on every path, `prerequisite` was applied before `transition`, and nothing in `invalidated_by` was applied since |
| `forbid_state` | the state named in `state` is never reached |
| `no_dead_ends` | every state that can be reached is terminal or has a way out |
| `can_finish` | every state that can be reached has some path to a terminal one. The contract needs a terminal state |

`explore` checks them all:

```sh
cargo velocity explore
```

```text
verified — Declared applied transitions per component, and across the components an invariant or a guard names together. Excludes policy, budgets, values and external effects.
Task / can_finish Verified (4 visited, 5 edges, depth 3)
Task / fresh_verification Verified (4 visited, 5 edges, depth 3)
...
```

`check` does the same on every run, even when it reuses every test, and fails on a violation.

## A counterexample

Now suppose somebody wants to close small changes without a check, and adds one word:
`from = [Modified, Verified]` on `complete`. It compiles. The graph has no dead end and the work
still finishes. The invariant does not hold:

```sh
cargo velocity counterexample
```

```text
Task / fresh_verification Violated (2 visited, 4 edges, depth 2) — task.complete.v1 requires a current task.verify.v1 — Ready --task.edit.v1--> Modified --task.complete.v1--> Completed
...
```

![The search goes from Ready to Modified to Completed in two steps, and nothing on that path was a verification](art/state-counterexample.svg)
*The search goes one step further at a time, so the first path that breaks the rule is a shortest
one. At each state it also carries the answer to the invariant's own question.*

The path is the whole argument: edit, then complete. No test was needed to find it. `counterexample`
prints only what does not hold and exits 1; with nothing to show it exits 0.

`--depth=4` on `explore` or `counterexample` stops the search after four steps. An invariant it
could not settle in that many is `Bounded`, and the exit code is 2. A `requires` whose transition
can never run is `Vacuous`, and fails a check too: the rule is about something that cannot happen,
so nothing was shown.

<!-- demo: states -->

## What this does not show

The search follows the edges as declared. It runs no code, and knows nothing of policies,
budgets, inputs or what the world does. `Verified` means that no order of applied transitions
breaks the rule. It does not mean that `verify` checks the right thing: the body decides that, and
[tests](test-it.md) show it.

A read is taken at its word. The monitor does not know whether its body changes something.

## Next

- Add a contract to a component of your own, with tests: [Keep state in a component](keep-state.md).
- A rule about two components, such as "mail goes out only for verified work":
  [Rules between components](rules-between-components.md).
- Change the contract of a program that already has a ledger: [Go to production](go-to-production.md#4-decide-what-happens-when-the-rules-change).

*More: [contracts.md](../docs/contracts.md), the page for people who change Velocity itself.*
