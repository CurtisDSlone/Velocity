# The monitor

![A recording drum. A pen rides along a rail and writes one line after another round it, and two of the lines stand out as refusals](art/cover-ideas.svg)

The monitor stands between your program and everything outside it. This page follows one call
through it, from the moment your code asks to the line that is written down. After it you can
look at any refusal and say which check made it, and you know what the record is worth and what
it leaves out.

The examples come from a small mail program. Its main action is `mail.send.v1`, and its rules
say that somebody in the role `editor` must approve a letter. That much is written out in
[Pieces](pieces.md). For this page it also has a letter that must be checked before it may go,
with an action of its own, `letter.check.v1`.

## One door

Anything a program does to the outside world is a **transition**: a named action, such as
`mail.send.v1`. A **port** is the trait the action goes out through, and a **component** is the
struct that holds the port and has the action as a method. Your code never calls the port itself.
It asks for the transition, and the monitor decides.

![A wall with one door in it, the monitor. A call is let through to the port or refused, and both are written down](art/monitor.svg)
*The two lines at the bottom are real. Number 6 had no approval and never reached the port.*

Three things follow from there being one door:

- A rule is checked in one place. No caller has to remember it, and none can forget it.
- A refusal leaves the same kind of record as a success, so you can test that something does
  *not* happen.
- The record is made by the monitor and not by your code, so it does not depend on anyone
  adding a log line.

## What happens to a call

The monitor asks nine questions, always in this order. The first "no" ends the call, and your
code does not run.

![Nine gates, one above the other, with ten calls falling through them. Seven stop, each at a different gate](art/monitor-gates.svg)
*Ten calls from one test. Follow a line down to see how far it got.*

This is the record those ten calls left, cut to the seven refusals:

```text
#1 mail.send.v1 on Mailer.mail.out [FakeMail Fake] capability=mail.send approval=editor -> denied: GuardNotMet { guard: "mail.send.v1 while Letter in [Checked]", found: "Letter is Draft" }
...
#3 letter.check.v1 on Letter.letter.file [FakeLetters Fake] capability=letter.check approval=none -> denied: InvalidState { current: "Checked" }
...
#4 mail.send.v1 on Mailer.mail.out [FakeMail Fake] capability=mail.send approval=editor -> denied: StateConflict
...
#5 mail.send.v1 on Mailer.mail.out [FakeMail Fake] capability=mail.send approval=editor -> denied: InputDenied { condition: "to equals \"everyone@example.test\"" }
...
#6 mail.send.v1 on Mailer.mail.out [FakeMail Fake] capability=mail.send approval=none -> denied: Approval
...
#8 mail.send.v1 on Mailer.mail.out [FakeMail Fake] capability=mail.send approval=editor -> denied: IdempotencyConflict
...
#10 mail.send.v1 on Mailer.mail.out [FakeMail Fake] capability=mail.send approval=editor -> denied: Budget
```

What each question is about:

| Gate | The question |
|---|---|
| 1 binding | Does the [composition](pieces.md) name something to do the work behind this port? |
| 2 request | Every call carries a request ID. Has this one been answered? The same request again gets the earlier answer, nothing runs and no line is added. The same ID with anything else about the call changed is refused |
| 3 state version | The monitor counts the calls that were applied, reads left out. Was this call prepared after the last one? |
| 4 to 7 policy | The [policy file](policies.md): is there one, does it deny this input, does the call carry the approval, is there budget left? |
| 8 own state | A component may have [states](state.md). May this action start from the one it is in? If an earlier call left that state unknown, nothing may |
| 9 guards | Is the [other component](rules-between-components.md) a rule names in a state that allows it? |

The order explains results that look odd at first:

- **A spent budget hides a wrong state.** Gate 7 comes before gate 8, so a call that would fail
  both says `Budget`.
- **A refusal costs nothing.** The call is counted against the budget only after gate 9. A call
  that ran and failed is counted.
- **A refusal is not remembered as an answer.** Gate 2 knows only the calls that ran. Ask a
  person, add the approval to the same invocation, and the call is decided afresh.
- **There is one state version for the whole monitor**, not one for each component. Prepare two
  calls, run the first, and the second is a `StateConflict`.

You do not fill in request IDs or versions. A `Session` makes an **invocation**, which is the
slip of paper a call carries, just before you need it:

```rust
let call = session.invocation(monitor, "send").approved_by("editor");
let result = mailer.send(monitor, &call, "ada@example.test".into(), "Hello".into());
```

Try it. The panel puts the nine questions on six rows: 2 and 3 are its Request, and the two about
the policy file itself are left out, because here they always answer yes. Its last two rows are what
follows: the port and the record.

<!-- demo: monitor -->

## How a call ends

| Outcome | What happened | Budget | Component's state |
|---|---|---|---|
| `applied` | your code ran and returned `Ok` | used | moves on |
| `rejected` | your code ran and returned `Err` | used | as it was |
| `denied` | a gate said no and your code did not run | not used | as it was |
| `unknown` | your code ran and nobody can say whether it took effect | used | not known |
| `interrupted` | your code was running when the program was killed, or it panicked | used | as it was |

`rejected` and `unknown` are the pair to keep apart. "No such mailbox" is a fact: the letter did
not go. "The server stopped answering after I handed the letter over" is not. A port says which
by the error it returns. A plain string is a rejection, and `PortFailure::Unknown` has to be
chosen:

```rust
Err("no such mailbox: gone@example.test".into())
Err(PortFailure::Unknown(
    "the server stopped answering after the letter was handed over".into(),
))
```

An `async` transition dropped while it is running is recorded as `unknown` too
([Stream and cancel](stream-and-cancel.md)). When a component has states, an unknown outcome blocks
every later call on it with `ReconciliationRequired`, reads too, because nobody knows which state it
is in ([State](state.md)). A component without states carries on.

Nobody saw how an `interrupted` call ended, so look at the world before you repeat it. Nothing is held
because of it. With a ledger in a store, the next `open` writes the entry for a program that was
killed, and `monitor.interrupted()` gives it to you.

The caller gets a receipt for a call that was applied, and an error that says how it
ended otherwise. Both say where the line is in the record. This is one receipt, cut short:

```text
TransitionReceipt {
    transition: "mail.send.v1",
...
    output: "queued for ada@example.test",
    evidence: Receipt {
        sequence: 7,
        event_hash: "5a976de6a297cb82834ba3f71b1410a8db467a46b0d2a42803d9bf39805375f3",
...
        state_version: 2,
    },
}
```

Each line's hash covers the line before it, so a record that was edited in the middle no longer
adds up.

## A port is shut until the monitor opens it

What stops code from going round the monitor and calling the port itself? The port does. It is
open only while the monitor is running a transition declared on it, and only on that thread.

![A timing diagram. The port is closed, open while the body runs, and closed again. Calls from anywhere else panic](art/monitor-port.svg)
*The port is open for one body, on one thread. Everyone else gets a panic, also in between.*

A call from anywhere else stops the program, and the message says what to do:

```text
<FakeMail as Mail>::send was called outside the monitor: port mail.out may only be used from a #[transition] method declared on it, which runs it through the monitor. Call that method instead. In a test of the binding itself, wrap the call in velocity::outside_monitor("mail.out", ..)
```

It is a panic and not an error because it is a mistake in the code, not something to handle. It
happens when the line runs, so a test has to reach it. `#[binding]` on the implementation puts
the check in place, and an implementation without it does not compile
([Pieces](pieces.md#what-the-compiler-holds-you-to)).

## Two monitors

Both ask the same questions in the same order. They differ in what is left when the program
ends.

![Three runs with a monitor in memory each start from nothing. Three runs over a store share one record, and the third is denied](art/monitor-ledger.svg)
*The same program on three days, with a limit of two letters. Only the second monitor remembers.*

| | `LocalTransitionMonitor` | `StoreTransitionMonitor` |
|---|---|---|
| Keeps its record | in memory | in a directory, a [store](store.md) |
| Use it for | tests, and programs where each run stands alone | budgets, states and retries that must last |
| Each call costs | memory | a write to disk that is finished before the call returns |

The store-backed one also refuses to open when its record was made under other policies or other
states. That is deliberate: [Go to production](go-to-production.md#4-decide-what-happens-when-the-rules-change)
shows how a person carries the record over to the new rules.

## What the monitor cannot see

The monitor is a library inside your process. It makes effects explicit and recorded. It does
not fence them in, and it is not a sandbox.

- **An effect with no port.** Code that calls `std::fs::write` directly never comes to the door.
  [`cargo velocity check`](checking.md) reads the source for the common ways of doing that and
  fails, but it does not know every crate.
- **What a binding does.** The record says the port answered `queued for ada@example.test`. Only
  the binding knows whether a letter left.
- **Which implementation you handed over.** The name in the record, `[FakeMail Fake]`, is the one
  the composition names. Build the component with another binding of the same port and that one
  runs, under the first one's name. Build both in one place
  ([Pieces](pieces.md#one-component-several-bindings)).
- **Who approved.** `approved_by("editor")` is a word the caller presents. The monitor compares it
  with the word in the policy. Asking a real person is your program's work.
- **A body that panics.** A plain transition whose body panics leaves no line, although the port
  may have been called. Return an error instead.
- **Whether a read only reads.** A transition marked `kind = "read"` is believed.

*More: [Pieces](pieces.md), [Policies](policies.md), [Traces](traces.md), and every refusal with
its fix in [Refusals](refusals.md).*
