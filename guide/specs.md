# Specs

A **spec** says what a component is meant to do, in a short YAML file, before the code or beside
it. It is a place to agree: a person reads ten lines and says "yes, that", and an agent then
writes the code. What makes it more than a note is that a program can judge most of it.

After this page you know what a spec can promise, who judges each part, and when to do without one.

![A spec file with brackets around its parts, each leading to what judges it: the composition, the policy file, every path of the spec, and recorded traces](art/specs-judges.svg)
*Every part of a spec has its own judge, and the words have none. No model is asked whether the code
is right.*

## What is in one

A spec lives in `velocity/specs/<Component>.yaml`. This one is for an order that ships once:

```yaml
name: Order
intent: An order that ships once, after it is paid.
ports: [orders.desk]
states: {initial: Open, others: [Paid], terminal: [Shipped]}
transitions:
  order.pay.v1: {from: [Open], to: Paid, does: Refuses an amount of 0.}
  order.ship.v1: {from: [Paid], to: Shipped, approval: clerk}
always:
  - {kind: requires, transition: order.ship.v1, prerequisite: order.pay.v1}
examples:
  - name: an order ships once, after it is paid
    steps:
      - order.ship.v1: denied
      - order.pay.v1: rejected
      - order.pay.v1: applied
      - order.ship.v1: applied
      - order.ship.v1: denied
```

It speaks of three things:

- **The shape.** Which ports, which [states](state.md), which transition leads where, and who must
  approve one.
- **What always holds.** The same four rules as an [invariant](state.md#say-what-must-hold), over every
  path and not only the ones somebody thought of.
- **Examples.** A few calls from a fresh start, and how each ends. `denied` means the monitor
  refuses it. `rejected` means it ran and its own code said no.

It says nothing about how. There is no pseudocode in it, because nothing could check that.

## Three questions, in order

`cargo velocity spec` asks the first by itself, and the other two only when it is answered with yes.

**1. Does the spec agree with itself?** This needs no code. Suppose the spec lets an order ship
from `Open` as well:

```text
problem: Order: "order.ship.v1 needs order.pay.v1 before it" does not hold: Open --order.ship.v1--> Shipped
problems. change the spec; nothing was compared with the app
```

The states say one thing and the rule says another. You see the shortest way to break the rule,
before anyone has written a line of Rust. This is the cheapest moment to find it.

**2. Is the program what the spec says?** The component's ports, states and transitions come from
the composition, the approvals and limits from the policy files:

```text
differs: Order: order.ship.v1 from: the spec has Paid, the app has Open, Paid
differs: Order: order.ship.v1 approval: the spec has clerk, the app has manager
```

**3. Did a test show each example?** The command looks for a passing test whose
[trace](traces.md) begins with those calls, settled those ways:

```text
shown: Order: example "an order ships once, after it is paid" by orders/monitor.order.tests.an_order_ships_once_after_it_is_paid
matches. the app has what the specs state. `intent` and `does` are compared with nothing
```

It reads the traces of the last [`check`](commands.md#check) and starts no test itself. After a
change to the code, run `check` first.

## Rules between components

One more file, `velocity/specs/app.yaml`, holds what no single component can say. In the examples
that come with every project, mail may leave only for work that was verified:

```yaml
intent: Mail goes out only for work that has been verified.
guards:
  - {on: mail.send.v1, while: {Task: [Verified, Completed]}}
always:
  - {kind: requires, transition: mail.send.v1, prerequisite: task.verify.v1, invalidated_by: [task.edit.v1]}
examples:
  - name: no mail before the work is verified
    steps:
      - mail.send.v1: denied
      - task.edit.v1: applied
      - task.verify.v1: applied
      - mail.send.v1: applied
```

The components are then walked together, so two that wait for each other are found here too. What a
guard is, and how it is written in the code, is in
[Rules between components](rules-between-components.md).

## A step you choose

`check` does not read specs. Nothing is slower or stricter because a project has them, and a project
without any is not incomplete.

| Write one when | Do without when |
|---|---|
| the order of steps matters | the component keeps no state and has one or two calls |
| two components depend on each other | you are still finding out what you want |
| one person decides and another, or an agent, writes the code | the change is smaller than its spec |

To hold every later change to a rule, put it in `Velocity.toml` as an
[invariant](state.md#say-what-must-hold) as well. `spec` tells you which of its rules are not there:

```text
note: Order: no [[invariants]] entry says {...}, so `check` does not hold the app to it
```

## What a match does not show

- That the code does what `intent` and `does` say. Those are for a reader. Have one read them.
- That a real binding works. The traces come from tests, and tests use fakes.
- Anything no rule and no example mentions. A spec with no examples matches easily.

## Next

- Write one, build it, and watch it catch a change: [Write a spec](write-a-spec.md).
- Have an agent build what a spec says, and check the two against each other:
  [the last part of Write a spec](write-a-spec.md).
- Every option: [`spec`](commands.md#spec).

*More: [specs.md](../docs/specs.md), the page for people who change Velocity itself.*
