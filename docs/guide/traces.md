# Traces

A trace is what the monitor wrote down during one test: every action the code asked for, in
order, and how each ended. It is how you find out what a change did without reading the code.
After this page you can read a trace line by line, you know what each verdict asks of you, and
you know what a trace cannot tell you.

## Read one

Every test that uses a monitor leaves a trace behind when it runs under `cargo velocity check`.
You write nothing for it. Show one by naming the store, the test group and the trace:

```sh
cargo velocity show .velocity-store mailroom monitor.mailer.tests.a_letter_is_sent
```

```text
== monitor.mailer.tests.a_letter_is_sent (not approved) f9b6ec60fd8379cc50b8dd98871019fe786418bf3dd3221fd488efb3d7893463
#1 mail.send.v1 on Mailer.mail.out [FakeMail Fake] capability=mail.send approval=editor -> applied
    in  {"text":"Hello","to":"ada@example.test"}
    out "queued for ada@example.test"
```

The name says which test it came from: `a_letter_is_sent`, in the module `mailer::tests`. A test
with two monitors leaves two, the second ending in `.2`. Leave the name out to see every trace
of the group.

![One line of a trace taken apart: number, action, component, port, binding, capability, approval and outcome](art/traces-anatomy.svg)
*Everything on the line comes from a declaration in the code or from the call. None of it is a
log message somebody chose.*

The end of the line is one of four:

```text
-> applied
-> rejected: no such mailbox: gone@example.test
-> denied: Approval
-> unknown: the server stopped answering after the letter was handed over
```

After `rejected:` and `unknown:` comes the text your code returned. After `denied:` comes the
monitor's reason, and [Refusals](refusals.md) explains each. Only `applied` has an `out` line.
[The monitor](monitor.md#how-a-call-ends) says what the four mean.

Two things are left out on purpose. Request IDs and times are not shown, because they differ
without the behavior differing. A call that repeats an earlier request exactly adds no line,
because nothing was decided. A value longer than 200 characters is cut and followed by its hash, so a
change past the cut still shows.

An action of a component with states also has a line such as `state Verified -> Modified`
([State](state.md)).

## What a check does with them

A trace on its own says what happened. It becomes useful when there is one to compare it with.
A **baseline** is the trace somebody accepted as right for that test. Each check lays this
run's traces beside the baselines, by name:

![Baselines on the left and this run on the right. Equal is unchanged, different is changed, new is unapproved, gone is missing](art/traces-verdicts.svg)
*The eight letters are the start of each trace's ID. The ID is made from the content, so equal
IDs mean equal traces, letter for letter.*

| `--json` | On the screen | What to do |
|---|---|---|
| `unchanged` | `unchanged` | nothing. The monitor decided exactly what it decided before |
| `changed` | `CHANGED from .. (approved by sam) to ..` | read the difference below it. Not what you meant: the code is wrong. What you meant: a person accepts it |
| `unapproved` | `not approved yet` | read it once. Nobody has said what this test should do |
| `missing` | `MISSING; approved but not produced` | find out why the test stopped leaving it. Usually it was renamed or removed |

None of these fails an ordinary check. A change in behavior is often the whole point of the
work, so the check tells you and lets you go on. Two things are stricter: a failing test, which
always fails the check, and `cargo velocity verify <store> --full`, which accepts nothing but
`unchanged`.

Before there is a baseline you still see what your last edit did: in the report `--json` prints,
`behavior_diff` compares each trace with the check before this one.
[Change and accept](change-and-accept.md) walks through accepting one, and
[Review and approve](review-and-approve.md) covers baselines a passing check sets by itself.

## Read a difference

The code was changed to add `, one copy` to what it returns. The next check printed:

```text
  trace monitor.mailer.tests.a_letter_is_sent: CHANGED from f9b6ec60fd8379cc50b8dd98871019fe786418bf3dd3221fd488efb3d7893463 (approved by sam) to 605dc8acc6c4297ea142bc6c8812399f37b6a0298b26368650a6420499fe566c
    outline:
      @ #1 mail.send.v1 on Mailer.mail.out [FakeMail Fake] capability=mail.send approval=editor -> applied
      - out "queued for ada@example.test"
      + out "queued for ada@example.test, one copy"
```

`-` is a line only the baseline has and `+` a line only this run has. A line with `@` did not
change. It is there to say which call the change belongs to.

Compare that with a policy whose approval was removed:

```text
  trace monitor.mailer.tests.without_approval_nothing_is_sent: CHANGED from d1d1ebb7e5583af5ac822b133322ed6249a166c5a886b47e2cee09f7ef1dc0ab (approved by sam) to 6e9b10f1df1faef66f02a82b4ce2783d50a93ee7a475525a3bb00b6d17813ca5
    outline:
      - #1 mail.send.v1 on Mailer.mail.out [FakeMail Fake] capability=mail.send approval=none -> denied: Approval
      + #1 mail.send.v1 on Mailer.mail.out [FakeMail Fake] capability=mail.send approval=none -> applied
      @ #1 mail.send.v1 on Mailer.mail.out [FakeMail Fake] capability=mail.send approval=none -> applied
      + out "queued for ada@example.test"
```

The first is a change in words. In the second, something that used to be refused now happens.
Look for that kind first: a `denied` that became `applied`, an action that is new, a call that
is made twice.

## Tests have to repeat exactly

Traces are compared letter for letter, so a test that gives another answer on each run never
has a baseline. Here a fake put the clock in its answer:

```text
      - out "queued for ada@example.test"
      + out "queued for ada@example.test at 1798782026215"
```

Accept it, and the next run differs again. Worse, you may not notice at once. While nothing in
the code changes, the stored result is [used again](checking.md#why-only-some-tests-run) and the
trace looks steady. It moves the next time you edit something else, and the blame falls on the
wrong edit.

So keep out of inputs, outputs and error texts whatever differs between runs: times, random
values, process IDs, temporary paths, the order of a hash map. When the program needs a clock,
make the clock a port and let the fake say what time it is. `#[velocity::test]` gives each test
a session with a fixed name, so request IDs already repeat.

Keep an error to one line as well. A trace is read line by line.

## What a trace does not see

The monitor notes what goes into a transition and what comes out. What your code does in
between is not noted.

![A recorder at the entrance and one at the exit. In between the body adds a line to the letter, and the trace stays the same](art/traces-blind.svg)
*This was tried. The body added a signature to every letter, and the check said `unchanged`.*

The letter that left was different, the input was the same, and `FakeMail` ignores the text, so
nothing showed it. Two ways to close the gap:

- Let the answer carry what matters. A fake that returns `queued for ada@example.test, 5
  letters` makes the length part of the trace.
- Pin what the port is handed. A **replay** binding knows the exact calls it should get, and
  Velocity writes it for you. Put this above the trait:

  ```rust
  #[velocity::replay(port = PORT)]
  ```

  and give a test the calls in order:

  ```rust
  let mailer = Mailer {
      mail: ReplayMail::new().on_send("ada@example.test", "Hello", Ok("queued".into())),
  };
  ```

  With the signature added, the test fails and says where:

  ```text
  replay diverged: recorded send {"text":"Hello","to":"ada@example.test"}, but send {"text":"Hello\n-- mailroom","to":"ada@example.test"} was asked
  ```

[Test it](test-it.md) says when to use which. And a trace shows only what a test asked for. An
action no test calls has no trace, and the check lists it under `no evidence`.

## Secrets

A trace is kept in the store and can end up in a [report](commands.md#report), so a password
in it is a password written down. Use made-up values in tests. For an action that handles a real
secret, add `trace: hashes` to its [policy](policies.md#keep-a-value-out-of-the-record):

```text
#1 mail.send.v1 on Mailer.mail.out [FakeMail Fake] capability=mail.send approval=editor -> applied
    in  sha256:483fb98b21bf
    out sha256:77e2d78f251d
```

A hash shows that a value changed without saying to what. Know its limits:

- A short or guessable value can be found by trying candidates until the hash agrees.
- It covers traces. A program that runs over a [store](store.md) also keeps the output of every
  applied call there, in clear, so that a repeated request can be given its first answer, and the
  text of every error. Inputs are kept there only as hashes. Do not return a secret from a
  transition, and put none in an error.
- The reason for a refusal stays readable. It quotes the policy file, not the call.

A check also looks for values shaped like a credential in the traces it collects, and names the
place without printing the value.

*More: [Checking](checking.md) for when traces are made and compared,
[Investigate](investigate.md) for going back through old ones.*
