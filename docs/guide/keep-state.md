# Keep state in a component

You have a component whose steps have an order, and nothing holds them to it. This page gives it a
[state contract](state.md), tests the orders that must be refused, and ends with one test that
tries every step from every state. All of it is in one file. (To keep the record itself from one
run of a program to the next, see [Go to production](go-to-production.md#2-give-it-a-ledger).)

The example is a seat in a theatre. It can be held, let go, and sold once.

![The attributes that make the contract, numbered, beside the graph they describe](art/keep-state-seat.svg)
*What you will write, and the graph it makes.*

You need a project in which `cargo velocity check` passes. To follow along with the same files, make
one in a checkout of Velocity as [Install](install.md) shows, with the name `boxoffice`.

## 1. Start from a component without one

Ask for the component and the policies of its other transitions:

```sh
cargo velocity add component Seat --port=seat.desk --transition=seat.hold.v1 --capability=seat.hold
cargo velocity add transition seat.release.v1 --port=seat.desk --capability=seat.release
cargo velocity add transition seat.pay.v1 --port=seat.desk --capability=seat.pay
cargo velocity add transition seat.show.v1 --port=seat.desk --capability=seat.show
```

The scaffolder writes no states. It gives you `src/seat.rs`, four policy files and a list of what
is left. Replace all of `src/seat.rs`:

```rust
//! `Seat`: one seat in a theatre.

// Nothing outside this file's tests uses the component yet.
#![allow(dead_code)]

use velocity::{binding, component};

pub const PORT: &str = "seat.desk";
pub const HOLD: &str = "seat.hold.v1";
pub const RELEASE: &str = "seat.release.v1";
pub const PAY: &str = "seat.pay.v1";
pub const SHOW: &str = "seat.show.v1";

/// What the component needs from the seating system.
pub trait SeatDesk {
    fn mark(&self, note: &str) -> Result<(), String>;
    fn charge(&self, card: &str) -> Result<String, String>;
    fn label(&self) -> Result<String, String>;
}

#[binding(port = PORT, mode = "fake")]
pub struct FakeSeatDesk;

#[binding]
impl SeatDesk for FakeSeatDesk {
    fn mark(&self, _note: &str) -> Result<(), String> {
        Ok(())
    }

    fn charge(&self, card: &str) -> Result<String, String> {
        match card {
            "declined" => Err("the card was declined".into()),
            card => Ok(format!("paid with {card}")),
        }
    }

    fn label(&self) -> Result<String, String> {
        Ok("row F, seat 12".into())
    }
}

#[component(id = "Seat")]
pub struct Seat<D> {
    #[port(PORT)]
    pub desk: D,
}

#[component]
impl<D: SeatDesk> Seat<D> {
    #[transition(id = HOLD, port = PORT)]
    pub fn hold(&self, name: String) -> Result<(), String> {
        self.desk.mark(&format!("held for {name}"))
    }

    #[transition(id = RELEASE, port = PORT)]
    pub fn release(&self) -> Result<(), String> {
        self.desk.mark("open")
    }

    #[transition(id = PAY, port = PORT)]
    pub fn pay(&self, card: String) -> Result<String, String> {
        self.desk.charge(&card)
    }

    #[transition(id = SHOW, port = PORT, kind = "read")]
    pub fn show(&self) -> Result<String, String> {
        self.desk.label()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use velocity::{LocalTransitionMonitor, Session};

    fn seat() -> Seat<FakeSeatDesk> {
        Seat { desk: FakeSeatDesk }
    }

    #[velocity::test]
    fn an_open_seat_can_be_paid_for(monitor: &mut LocalTransitionMonitor, session: &mut Session) {
        let pay = session.invocation(monitor, "pay");
        seat()
            .pay(monitor, &pay, "card 1".to_owned())
            .expect("nothing says no");
    }
}
```

Add it to the program. In `src/main.rs`, beside the other `mod` line:

```rust
mod seat;
```

In `src/composition.rs`, at the end of the chain in `composition()`:

```rust
        .with::<crate::seat::Seat<crate::seat::FakeSeatDesk>>()
```

Check it:

```sh
cargo fmt
cargo velocity check
cargo velocity show .velocity-store boxoffice monitor.seat.tests.an_open_seat_can_be_paid_for
```

```text
== monitor.seat.tests.an_open_seat_can_be_paid_for (not approved) 7abba421ddc2da91ff97f99077fa86b58d7ed9d477788d808535ab61c5c8a0dd
#1 seat.pay.v1 on Seat.seat.desk [FakeSeatDesk Fake] capability=seat.pay approval=none -> applied
    in  {"card":"card 1"}
    out "paid with card 1"
```

There is the problem: somebody paid for a seat that nobody held.

## 2. Decide the states

Write them down before you write code. Ask of each transition where it may start and where it ends:

| | starts in | ends in |
|---|---|---|
| hold | Open | Held |
| release | Held | Open |
| pay | Held | Sold |
| show | anywhere | where it was |

Two questions find most mistakes now. Is there a way out of every state that is not an end? And
what should happen when a step fails? Here a declined card leaves the seat `Held`, which needs no
state of its own: a body that returns `Err` moves nothing.

The monitor keeps **one** state for a component. This contract is about one seat. A theatre with
many seats needs a ledger for each, or a contract about something there is one of.

## 3. Write the contract

Three changes, all in `src/seat.rs`. Import `state`:

```rust
use velocity::{binding, component, state};
```

Put the enum above the component, name it on the `impl` block, and give each transition its
`from` and `to`. A read gets neither:

```rust
/// Every state a seat can be in, and where it starts and may end.
#[state(initial = Open, terminal = [Sold])]
pub enum Place {
    Open,
    Held,
    Sold,
}

#[component(id = "Seat")]
pub struct Seat<D> {
    #[port(PORT)]
    pub desk: D,
}

#[component(state = Place)]
impl<D: SeatDesk> Seat<D> {
    #[transition(id = HOLD, port = PORT, from = [Open], to = Held)]
    pub fn hold(&self, name: String) -> Result<(), String> {
        self.desk.mark(&format!("held for {name}"))
    }

    #[transition(id = RELEASE, port = PORT, from = [Held], to = Open)]
    pub fn release(&self) -> Result<(), String> {
        self.desk.mark("open")
    }

    #[transition(id = PAY, port = PORT, from = [Held], to = Sold)]
    pub fn pay(&self, card: String) -> Result<String, String> {
        self.desk.charge(&card)
    }

    /// A read: it runs in every state and changes none.
    #[transition(id = SHOW, port = PORT, kind = "read")]
    pub fn show(&self) -> Result<String, String> {
        self.desk.label()
    }
}
```

```sh
cargo velocity graph
```

```text
digraph velocity {
  rankdir=LR;
  subgraph cluster_0 {
    label="Seat";
    start0 [shape=point];
    start0 -> c0_s0;
    c0_s0 [label="Open",shape=ellipse,color=black];
    c0_s1 [label="Held",shape=ellipse,color=black];
    c0_s2 [label="Sold",shape=doublecircle,color=black];
    c0_s0 -> c0_s1 [label="seat.hold.v1"];
    c0_s1 -> c0_s0 [label="seat.release.v1"];
    c0_s1 -> c0_s2 [label="seat.pay.v1"];
  }
}
```

Compare it with your table, edge by edge. A state in gray cannot be reached, and one in red has no
way to an end.

## 4. Test the orders that must be refused

The test from step 1 now fails, as it should. Replace the whole `tests` module:

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use velocity::{Denial, LocalTransitionMonitor, Session, TransitionError, TransitionMonitor};

    fn seat() -> Seat<FakeSeatDesk> {
        Seat { desk: FakeSeatDesk }
    }

    /// Whether the call was refused because of where the seat stands, and where that was.
    fn refused_in<T>(result: Result<T, TransitionError>) -> String {
        match result {
            Err(TransitionError::Denied {
                reason: Denial::InvalidState { current },
                ..
            }) => current,
            Err(other) => panic!("expected InvalidState, got: {other}"),
            Ok(_) => panic!("expected InvalidState, and it was allowed"),
        }
    }

    #[velocity::test]
    fn an_open_seat_cannot_be_paid_for(
        monitor: &mut LocalTransitionMonitor,
        session: &mut Session,
    ) {
        let pay = session.invocation(monitor, "pay");
        let result = seat().pay(monitor, &pay, "card 1".to_owned());
        assert_eq!(refused_in(result), "Open");
        // The refusal is on the record, and the seat is where it was.
        assert_eq!(monitor.events().len(), 1);
        assert_eq!(monitor.component_state("Seat"), Ok(Some("Open")));
        assert_eq!(monitor.state_version(), 0);
    }

    #[velocity::test]
    fn two_people_cannot_hold_one_seat(
        monitor: &mut LocalTransitionMonitor,
        session: &mut Session,
    ) {
        let first = session.invocation(monitor, "first");
        seat()
            .hold(monitor, &first, "ada".to_owned())
            .expect("open");
        let second = session.invocation(monitor, "second");
        let result = seat().hold(monitor, &second, "grace".to_owned());
        assert_eq!(refused_in(result), "Held");
    }

    #[velocity::test]
    fn a_declined_card_leaves_the_seat_held(
        monitor: &mut LocalTransitionMonitor,
        session: &mut Session,
    ) {
        let hold = session.invocation(monitor, "hold");
        seat().hold(monitor, &hold, "ada".to_owned()).expect("open");
        let declined = session.invocation(monitor, "declined");
        let result = seat().pay(monitor, &declined, "declined".to_owned());
        assert!(matches!(result, Err(TransitionError::Rejected { .. })));
        assert_eq!(monitor.component_state("Seat"), Ok(Some("Held")));

        let pay = session.invocation(monitor, "pay");
        seat()
            .pay(monitor, &pay, "card 1".to_owned())
            .expect("held");
        // A sold seat can still be looked at, and nothing else.
        let show = session.invocation(monitor, "show");
        seat().show(monitor, &show).expect("a read runs anywhere");
        let release = session.invocation(monitor, "release");
        assert_eq!(refused_in(seat().release(monitor, &release)), "Sold");
    }
}
```

Each test does three things worth copying:

- It names the state the call was refused in. `is_err()` would also pass when the policy refused
  the call, for a reason that has nothing to do with the order.
- It looks at the state after the refusal. `component_state` gives it.
- The third one shows that a *failed* payment is not a *refused* one: the body ran, and the seat
  stays held.

```sh
cargo fmt
cargo velocity check
```

```text
test seat::tests::an_open_seat_cannot_be_paid_for ... ok
test seat::tests::two_people_cannot_hold_one_seat ... ok
test seat::tests::a_declined_card_leaves_the_seat_held ... ok
...
verification=passed review=available
```

The record of the third test reads as its story:

```text
#1 seat.hold.v1 on Seat.seat.desk [FakeSeatDesk Fake] capability=seat.hold approval=none -> applied
    state Open -> Held
    in  {"name":"ada"}
    out null
#2 seat.pay.v1 on Seat.seat.desk [FakeSeatDesk Fake] capability=seat.pay approval=none -> rejected: the card was declined
    state Held -> Held
    in  {"card":"declined"}
...
#5 seat.release.v1 on Seat.seat.desk [FakeSeatDesk Fake] capability=seat.release approval=none -> denied: InvalidState { current: "Sold" }
    state Sold -> Sold
    in  {}
```

## 5. Say what must stay true

The contract is now the only thing that says a seat is held before it is paid for. Say it a second
time, as a rule about the contract. At the end of `Velocity.toml`:

```toml
# A seat is paid for only while somebody holds it.
[[invariants]]
id = "pay_needs_a_hold"
component = "Seat"
assertion = { kind = "requires", transition = "seat.pay.v1", prerequisite = "seat.hold.v1", invalidated_by = ["seat.release.v1"] }

[[invariants]]
id = "every_seat_can_be_sold"
component = "Seat"
assertion = { kind = "can_finish" }
```

```sh
cargo velocity explore
```

```text
verified — Declared applied transitions per component, and across the components an invariant or a guard names together. Excludes policy, budgets, values and external effects.
Seat / every_seat_can_be_sold Verified (3 visited, 3 edges, depth 2)
Seat / pay_needs_a_hold Verified (3 visited, 3 edges, depth 2)
```

> **Try it:** Change `pay` to `from = [Open, Held]` and run `cargo velocity counterexample`. It
> prints the shortest way to break the rule:
> `Open --seat.pay.v1--> Sold`. Change it back.

## 6. Try every step from every state

Three states and four transitions are twelve cases. You wrote tests for the ones you thought of.
`velocity-test` makes them all from the contract. Add it, and a runtime for its `async` test.
`$checkout` is the checkout you made the project from:

```sh
cargo add --dev --path "$checkout/crates/velocity-test"
cargo add --dev tokio --features macros,rt
```

Then add one test at the end of the `tests` module. It says how to call each transition, and the
suite does the rest:

```rust
    /// Tries every transition from every state the contract can reach.
    #[tokio::test]
    async fn every_order_is_allowed_or_refused_as_declared() {
        let composition = crate::composition::composition();
        let policies = crate::composition::policies();
        let suite = velocity_test::Suite::new(&composition, &policies, "Seat").unwrap();
        let coverage = suite
            .verify(seat, async |seat, id, monitor, call| match id {
                HOLD => seat.hold(monitor, call, "ada".into()).map(|r| r.evidence),
                RELEASE => seat.release(monitor, call).map(|r| r.evidence),
                PAY => seat.pay(monitor, call, "card 1".into()).map(|r| r.evidence),
                SHOW => seat.show(monitor, call).map(|r| r.evidence),
                _ => panic!("no call for {id}"),
            })
            .await
            .unwrap();
        assert_eq!((coverage.applied, coverage.invalid_state), (6, 6));
        assert!(coverage.unreachable.is_empty());
    }
```

The suite brings a fresh seat to each state, tries each transition there, and compares what
happened with the contract. Six of the twelve apply: three moves, and the read in all three states.
Six are refused. It also sends each request a second time, and one that is out of date.

Each case leaves a trace of its own, so this test has twelve: the first has the name of the test,
and the others end in `.2` to `.12`.

The two numbers are yours to assert. When someone adds a state or a transition, they change, and
this test makes them look.

## What goes wrong

| You see | Because | Do |
|---|---|---|
| `#[transition] is missing`, then `from` or `to` | the `impl` has a contract, so every transition needs one | give `from` and `to`, or `kind = "read"` |
| `declare #[component(state = Phase)] on the impl block` | a transition has `from`, and the `impl` names no enum | add `state = ...` to the `#[component]` on the `impl`, not the one on the struct |
| `denied: Budget` where you expect `InvalidState` | the policy is asked before the state | in a test about order, stay within the budget |
| `cargo-velocity: pay_needs_a_hold: missing component contract for Seat` | an invariant names a component that has no contract | add the contract, or take the invariant out |
| a program refuses to open its ledger after the change | its history was made under other rules | a person decides how it goes on: [Go to production](go-to-production.md#4-decide-what-happens-when-the-rules-change) |

## Next

- Hold one component back until another is ready:
  [Rules between components](rules-between-components.md).
- A step that takes long or can be cut off: [Stream and cancel](stream-and-cancel.md).
