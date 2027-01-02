# Write a spec

You will say what a component has to do, have the plan checked, write the code, and then see a
change to the code caught by the [spec](specs.md). It takes one YAML file and one Rust file.

The example is an order: paid once, shipped once, in that order, and only a clerk may ship it.

![The five steps of the example beside the five calls a test made, matched one by one](art/specs-example.svg)
*Where this page ends: what the spec promised and what the monitor recorded are the same five lines.*

You need a project in which `cargo velocity check` passes. To follow along with the same files,
make one as [Install](install.md) shows, with the name `orders`.

## 1. Write what should happen

Make the directory `velocity/specs` and in it `Order.yaml`. The file's name is the component's name:

```yaml
name: Order
intent: An order that ships once, after it is paid.
ports: [orders.desk]
states: {initial: Open, others: [Paid], terminal: [Shipped]}
transitions:
  order.pay.v1: {from: [Open], to: Paid, does: Refuses an amount of 0.}
  order.ship.v1: {from: [Open, Paid], to: Shipped, approval: clerk}
always:
  - {kind: requires, transition: order.ship.v1, prerequisite: order.pay.v1}
```

Ask whether it holds together. There is no `Order` in the program yet, and none is needed:

```sh
cargo velocity spec --design
```

```text
problem: Order: "order.ship.v1 needs order.pay.v1 before it" does not hold: Open --order.ship.v1--> Shipped
problems. change the spec; nothing was compared with the app
```

The rule at the bottom is right and the line above it is not: shipping may start in `Open`, where
nothing was paid. Change it to `from: [Paid]` and ask again:

```text
Order
  Open  (first)
    --order.pay.v1--> Paid
  Paid
    --order.ship.v1--> Shipped
  Shipped  (end)

holds: Order: order.ship.v1 needs order.pay.v1 before it
sound. the spec holds together. Without --design it is compared with the app
```

Read the drawing of it as you would read it to somebody else. Is there a way back that you forgot,
such as a refund? Now is when that costs one line.

## 2. Add an example

A rule says what must never happen. An example tells one story from start to end. Add this to the
file:

```yaml
examples:
  - name: an order ships once, after it is paid
    steps:
      - order.ship.v1: denied
      - order.pay.v1: rejected
      - order.pay.v1: applied
      - order.ship.v1: applied
      - order.ship.v1: denied
```

Each step is a call and its end. `denied`: the monitor does not let it run. `rejected`: it runs and
its own code says no, here to an amount of 0. Write down at least one thing that must be refused.

Examples are checked against the spec as well. Had the last line said `applied`:

```text
problem: Order: example "an order ships once, after it is paid": step 5: order.ship.v1 would be denied, not applied, because Order is Shipped
```

With `--design` at `sound`, this is the file to show to whoever decides. Nothing else exists yet.

## 3. Write the code

Ask for the files, as for [any component](first-program.md):

```sh
cargo velocity add component Order --port=orders.desk --transition=order.ship.v1 \
  --capability=order.ship --approval=clerk
cargo velocity add transition order.pay.v1 --port=orders.desk --capability=order.pay
```

Replace all of `src/order.rs`. The attributes say what the spec says, and the test makes the calls of
the example, in its order, from a new monitor:

```rust
//! `Order`: an order that ships once, after it is paid.
// Nothing outside this file's tests uses the component yet.
#![allow(dead_code)]

use velocity::{binding, component, state};

pub const PORT: &str = "orders.desk";
pub const PAY: &str = "order.pay.v1";
pub const SHIP: &str = "order.ship.v1";

pub trait Desk {
    fn write(&self, line: &str) -> Result<String, String>;
}

#[binding(port = PORT, mode = "fake")]
pub struct FakeDesk;

#[binding]
impl Desk for FakeDesk {
    fn write(&self, line: &str) -> Result<String, String> {
        Ok(format!("wrote {line}"))
    }
}

#[state(initial = Open, terminal = [Shipped])]
pub enum Phase {
    Open,
    Paid,
    Shipped,
}

#[component(id = "Order")]
pub struct Order<D> {
    #[port(PORT)]
    pub desk: D,
}

#[component(state = Phase)]
impl<D: Desk> Order<D> {
    #[transition(id = PAY, port = PORT, from = [Open], to = Paid)]
    pub fn pay(&self, amount: u32) -> Result<String, String> {
        if amount == 0 {
            return Err("nothing was paid".into());
        }
        self.desk.write(&format!("paid {amount}"))
    }

    #[transition(id = SHIP, port = PORT, from = [Paid], to = Shipped)]
    pub fn ship(&self) -> Result<String, String> {
        self.desk.write("shipped")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use velocity::{LocalTransitionMonitor, Session};

    #[velocity::test]
    fn an_order_ships_once_after_it_is_paid(
        monitor: &mut LocalTransitionMonitor,
        session: &mut Session,
    ) {
        let order = Order { desk: FakeDesk };
        let call = session.invocation(monitor, "early").approved_by("clerk");
        assert!(order.ship(monitor, &call).is_err());
        for (amount, paid) in [(0, false), (9, true)] {
            let call = session.invocation(monitor, &format!("pay {amount}"));
            assert_eq!(order.pay(monitor, &call, amount).is_ok(), paid);
        }
        for (name, shipped) in [("ship", true), ("again", false)] {
            let call = session.invocation(monitor, name).approved_by("clerk");
            assert_eq!(order.ship(monitor, &call).is_ok(), shipped);
        }
    }
}
```

Add it to the program. In `src/main.rs`, beside the other `mod` line:

```rust
mod order;
```

In `src/composition.rs`, at the end of the chain in `composition()`:

```rust
        .with::<crate::order::Order<crate::order::FakeDesk>>()
```

## 4. Compare

The check comes first, because the comparison reads what it records:

```sh
cargo fmt
cargo velocity check
cargo velocity spec
```

```text
...
holds: Order: order.ship.v1 needs order.pay.v1 before it
holds: Order: example "an order ships once, after it is paid"
note: Order: no [[invariants]] entry says {"invalidated_by":[],"kind":"requires","prerequisite":"order.pay.v1","transition":"order.ship.v1"}, so `check` does not hold the app to it
shown: Order: example "an order ships once, after it is paid" by orders/monitor.order.tests.an_order_ships_once_after_it_is_paid
no spec: Greeter
matches. the app has what the specs state. `intent` and `does` are compared with nothing
```

`no spec: Greeter` is information and not a fault: the component every new project has needs none.

## 5. Make the rule permanent

The `note` is worth acting on. The comparison runs when you ask for it, and `check` runs all the
time. At the end of `Velocity.toml`:

```toml
# Nothing ships unpaid.
[[invariants]]
id = "paid_before_shipped"
component = "Order"
assertion = { kind = "requires", transition = "order.ship.v1", prerequisite = "order.pay.v1" }
```

The note is gone from the next `cargo velocity spec`, and from now on `check` fails on a contract that
breaks the rule, whoever changes it and whether or not they read the spec.

## 6. See it catch a change

Change two things, as somebody in a hurry might: `from = [Open, Paid]` on `ship` in `src/order.rs`,
and `manager` in place of `clerk` in `velocity/policies/order.ship.yaml`.

```sh
cargo velocity spec
```

```text
...
differs: Order: order.ship.v1 from: the spec has Paid, the app has Open, Paid
differs: Order: order.ship.v1 approval: the spec has clerk, the app has manager
...
differs. change the app to match the spec, or the spec if it is what is wrong
```

It does not say which of the two is wrong, and it cannot know. Decide that, then change one of them.
Put both back here.

## What goes wrong

| You see | Because | Do |
|---|---|---|
| `differs: Order: it is not in the composition yet` | there is a spec and no component | write it, and add its line in `src/composition.rs` |
| `not shown`, and a test makes those calls | the last check ran before the test was there, or the test makes another call first | run `check`; start the test from a new monitor with the example's first step |
| `not shown` after you changed a test | its trace no longer begins with the example | give the example a test of its own |
| `would be denied, not applied` | the spec's own states do not allow the step | the message names the state. Change the step or the states |
| `shown` although you just broke the code | the traces are from before the change | run `check`, then `spec` |

## Let an agent do the writing

Give it the spec and these two commands: `cargo velocity check --json` and
`cargo velocity spec --json`. Both exit with 0 only when there is nothing left to do, and both say
in `next` what that is. Ask it not to change the spec to end a difference.

*More: [Specs](specs.md), for what each part is compared with. [`spec`](commands.md#spec), for every
option.*
