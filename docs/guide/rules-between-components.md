# Rules between components

A [state contract](state.md) puts the steps of one component in order. Many rules are about two:
mail goes out only for work that was verified; a file is handled only while its batch is open; a
tool runs only for a call somebody allowed. Such a rule is a **guard**. It is written where the
components are put together, the monitor enforces it on every call, and `cargo velocity` checks
that the components can still get their work done under it.

After this page you can write a guard, read what it refuses, and find out whether two guards wait
for each other.

![Two state graphs: Item may move only while Batch is Active, and Batch may report only while Item is Closed](art/rules-interlock.svg)
*Two components that lock each other on purpose. Opening the batch lets the item move. Closing the
item lets the batch report.*

## Write a guard

The drawing is [`examples/file-workflow`](../../examples/file-workflow/README.md), a program that
works through a batch of files. Its composition, the function that lists the components, has both
guards:

```rust
#[velocity::composition]
fn composition() -> CompositionDescriptor {
    CompositionDescriptor::new("file-workflow", &velocity::policies!())
        .with::<Batch<Input, Output>>()
        .with::<Item<Input, Output>>()
        .guard(Guard::on_component("Item").while_in("Batch", ["Active"]))
        .guard(Guard::on(REPORT).while_in("Item", ["Closed"]))
}
```

| Write | To say |
|---|---|
| `Guard::on("mail.send.v1")` | the rule is on one transition |
| `Guard::on_component("Item")` | the rule is on every transition of a component: its reads, and ones added later |
| `.while_in("Batch", ["Active"])` | the call may run while that component is in one of these states |
| `.or_while_in("Recipe", ["Running"])` | or while this is so. One way is enough |
| a second `.guard(..)` on the same transition | both must hold |

The component a guard names needs a state contract. The one it is on does not: a mailer with no
states of its own can wait for a task that has them.

A guard lives in the composition because it is about this application. `Item` does not know that
there is a batch, so it can be used, and tested, without one.

## What a guard refuses

From the examples in every new project, where mail waits for a verified task:

```text
#1 mail.send.v1 on Mailer.mail.out [FakeMail Fake] capability=mail.send approval=editor -> denied: GuardNotMet { guard: "mail.send.v1 while Task in [Verified, Completed]", found: "Task is Ready" }
    in  {"to":"ada@example.test"}
```

The refusal quotes the rule and says where the other component stands. The editor had approved
this letter. An approval does not lift a guard, and a guard does not replace an approval: the
monitor asks [the policy, then the component's own state, then the guards](monitor.md), and one
no is enough. A refused call does not run and uses no budget.

A component whose last call ended as [unknown](stream-and-cancel.md) is in no known state, so a
guard that waits for it is not met.

## The joint graph

Two correct graphs can make a wrong pair. So Velocity also walks the **joint graph**: one state of
each component, taken together. `Batch` has three states and `Item` four, which makes twelve
pairs. Each step is one transition of one component, taken only when its own contract and every
guard on it allow.

![The twelve pairs of Batch and Item states, with no guards, with the right guards, and with one wrong word](art/rules-joint.svg)
*Columns are the states of `Batch`, rows those of `Item`. Solid pairs can be reached. The guards
remove the pair where a report was sent with work still open.*

`explore` walks it, for each group of components that guards connect, whether or not you ask:

```sh
cargo velocity explore
```

```text
...
Batch + Item guards hold (6 joint states visited)
```

`check` does the same on every run and fails on two mistakes:

- **a stuck pair:** no transition can change anything, and at least one component is not in a
  terminal state.
- **a transition that is never allowed:** it has a guard, and no pair that can be reached meets it.

## When guards wait for each other

On the right of the drawing one word is different. `Item` may move while `Batch` is `Done`, and
`Batch` is done only after `Item` is closed. Each guard reads well alone:

```sh
cargo velocity counterexample
```

```text
violated — Declared applied transitions per component, and across the components an invariant or a guard names together. Excludes policy, budgets, values and external effects.
Batch + Item: the guards leave a joint state nothing can leave — Batch=New, Item=Ready --batch.open.v1--> Batch=Active, Item=Ready
Batch + Item: no reachable state allows batch.report.v1, item.close.v1, item.read.v1, item.save.v1, item.skip.v1, item.validate.v1 under every transition of Item while Batch in [Done]; batch.report.v1 while Item in [Closed]
```

Read the first line as a path: open the batch, and nothing can happen any more. Read the second
as the reason: the transitions that were shut out, and the guards that shut them out.

## Say what the guards are for

A guard says what the program may do now. An invariant over several components says what the
guards are there to achieve, so that a later change to one of them is caught. Use `components` in
place of `component`:

```toml
[[invariants]]
id = "report_after_close"
components = ["Batch", "Item"]
assertion = { kind = "requires", transition = "batch.report.v1", prerequisite = "item.close.v1" }

[[invariants]]
id = "no_report_with_work_open"
components = ["Batch", "Item"]
assertion = { kind = "forbid_state", state = "Batch=Done, Item=Checked" }
```

The kinds are [those of one component](state.md#say-what-must-hold). `requires` may name
transitions of different components. `forbid_state` takes states that must never hold together,
as `Component=State` with commas between, and may leave out components it does not care about.

Take away the second guard and both are violated, each with the path that shows it:

```text
Batch + Item / no_report_with_work_open Violated (9 visited, 10 edges, depth 4) — Batch=Done, Item=Checked is reachable — Batch=New, Item=Ready --batch.open.v1--> Batch=Active, Item=Ready --item.read.v1--> Batch=Active, Item=Loaded --item.validate.v1--> Batch=Active, Item=Checked --batch.report.v1--> Batch=Done, Item=Checked
Batch + Item / report_after_close Violated (2 visited, 2 edges, depth 2) — batch.report.v1 requires a current item.close.v1 — Batch=New, Item=Ready --batch.open.v1--> Batch=Active, Item=Ready --batch.report.v1--> Batch=Done, Item=Ready
```

> **Note:** When guards leave a transition no way to run at all, an invariant that names it stops
> the command with `unknown transition batch.report.v1`, and the finding about the guards is not
> printed. Take that invariant out for a moment to see it.

## What a guard cannot do

- **Count.** It looks at a state and does not move it. After one item was read the batch is still
  `Active`, so a second read is allowed. "Once for each opening" belongs in the component that
  moves.
- **See values.** "Only for the letter that was verified" is about data. Put what identifies it in
  the inputs, and compare it in the body or in a [policy](policies.md).
- **Show that the joint graph is whole when it is very large.** The walk stops at 20,000 joint
  states. A mistake met before that still fails the check. What lies further on is not settled: an
  invariant that held so far is `Bounded`, which is not a pass, and the check says in `next` that
  the guards were walked in part, and passes. Connect fewer components with guards, or give them
  fewer states.

## Test a guard

Write one test that is refused, and one that does the steps in order and succeeds, both over the
whole composition. To test the guarded component alone, give the test a composition without its
neighbour:

```rust
fn alone() -> CompositionDescriptor {
    CompositionDescriptor::new("mailer", &crate::composition::policies())
        .with::<Mailer<FakeMail>>()
}

#[velocity::test(composition = alone())]
fn an_approved_letter_is_sent(monitor: &mut LocalTransitionMonitor, session: &mut Session) {
    // ...
}
```

[`mailer.rs`](../../skills/velocity/examples/src/mailer.rs) has both kinds whole.

> **Agent:** A guard is a rule a person set. When one is in the way, call the transitions that
> lead to the state it names. Do not widen it to get a pass.

*More: [contracts.md](../contracts.md), the page for people who change Velocity itself.*
