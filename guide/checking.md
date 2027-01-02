# Checking

`cargo velocity check` is the one command you run after an edit. It builds, tests, compares what
the program did with what it did before, looks for ways around the rules and says what to do
next. This page explains what it does in between, why it is often finished at once, and what a
pass is worth.

## The loop

```sh
cargo velocity check
```

![Edit, check, record, read, and edit again. A person outside the loop accepts a record, and every later check is compared with it](art/loop.svg)
*The loop is for whoever writes the code. Accepting what it does is for a person.*

Edit, check, do what `next` says, and check again. The last lines are the answer. This is a
check of the mail program from [Pieces](pieces.md), after its policy and its tests grew:

```text
...
check lint: passed
Mailer needs mail.out
verification=passed review=available
no evidence: transition letter.edit.v1 is not crossed by any test
ran=1 reused=0 failed=0
next: continue
next: Review new behavior with `cargo velocity show .velocity-store mailroom`. No approval is needed to continue development.
next: add a test that crosses transition letter.edit.v1
```

| Line | Says |
|---|---|
| `verification=` | whether the run stands. The exit code says the same: 0 or 1 |
| `review=` | `available` when this run brought something worth a person's look. It never stops you |
| `no evidence:` | an action no test calls, so nobody has seen it run |
| `ran= reused= failed=` | how many test groups ran, were answered from the store, and failed |
| `next:` | `continue` or `repair`, then what to do, most pressing first |

With `--json` the same comes as one document for a program to read, which is what a coding agent
uses. [Check report](check-report.md) lists every field.

The point of the loop is that you do not judge a change by reading it again. You run it, and read
what the [monitor](monitor.md) recorded.

## What happens in one check

![Four lanes over time: your lint command, cargo and your tests, the check itself, and the store](art/checking-run.svg)
*Read it from left to right. The dashed path is taken only when something changed.*

1. **Read `Velocity.toml` and start the other commands.** Anything under `[[checks]]`, such as
   clippy, starts first and works beside the rest, in a build directory of its own.
2. **Get the wiring.** The test binary is built once. Started for the first time, it writes down the
   [composition](pieces.md#composition-what-is-plugged-into-what). The check makes sure every
   port has a binding and every policy names an action the program has. If the build or this
   fails, no test is run and you get the error alone. When no source file changed, nothing is
   built and the composition of the last check is used.
3. **Ask whether anything changed.** If not, the last result is used. If so, the same binary is
   started again to run the tests, and each monitor in them leaves a [trace](traces.md).
4. **Compare.** Each trace is laid beside its baseline, also when the result was reused.
5. **Read the source.** The check looks for code that reaches the outside world with no port,
   for `allow` lines that switch off the rule against it, for crates used outside a binding that
   nobody has [classified](configuration.md#effect_free), and for modules that use what
   [`[[modules]]`](modules.md) does not list for them.
6. **Say what it found** and record the check in the [store](store.md), pass or fail. So there is
   a history to go back through ([Investigate](investigate.md)).

Before the verdict the check prints what each component needs, such as `Mailer needs mail.out`. A
port that a component gained, lost or has another binding for is the first thing under `composition
changed`, because it says what new part of the world the code can reach.

These make a check fail:

- a failing test, or a failing command under `[[checks]]`
- an action with no policy
- an effect with no port, or an `allow` that hides one
- a module that reaches outside its list
- a crate used outside a binding that is not classified, once a person has accepted the project with
  [`bootstrap`](commands.md#bootstrap)
- a [rule about states](state.md) that is broken or could not be settled, or
  [rules between components](rules-between-components.md) that leave the program stuck

These do not, though each is reported: a trace that changed, is new or is missing; a composition
that differs from the accepted one; an action no test calls; a crate used outside a binding that
nobody has classified.

## What a failure looks like

Someone adds a shortcut to the body of a transition, `std::fs::write(..)`, next to the call to the
port. The tests still pass and every trace is `unchanged`. The check is not fooled:

```text
...
check lint: failed
Mailer needs mail.out
verification=failed review=available
...
no port: ./src/mailer.rs:58 std::fs::write reaches the outside world with no port
ran=1 reused=0 failed=0
next: repair
next: fix what the check lint reports (`cargo clippy -q -p mailroom --all-targets -- -D warnings`); its output is in this report
...
```

It was caught twice. Clippy has the call on a list in `clippy.toml`, and the check's own reading of
the source found it as well. The next `next` line says what to do: put the call in a binding,
behind a port, or take it out.

## Why only some tests run

`Velocity.toml` names your tests in groups, one `[[tests]]` entry each, usually one for each
package. A group is run or reused as a whole. Together with a pass the store keeps a **key**: a
fingerprint of everything the pass depends on. Each check makes the key again and compares.

![Two keys with nine teeth, one stored with the last pass and one made now. They differ in one tooth, the source files](art/checking-key.svg)
*Each tooth is the fingerprint of one thing the pass depends on. All of them have to fit.*

| Part of the key | In detail |
|---|---|
| source files | the files the compiler really read for this binary, in this package and the local ones it uses, with their `Cargo.toml` files |
| policies | the one for the group's action, and those of a component with states |
| inputs you list | files named under `inputs` in the `[[tests]]` entry |
| binding, states, command | the entry's binding, the component's state rules, the test command |
| toolchain, `Cargo.lock`, cargo's settings, `[build]` | what it was built with |

The first row needs the check to start the test binary itself. It leaves that to cargo for a library
with doc-tests, for an entry with a `command` of its own and where cargo is given a runner. A pass
then depends on every file in the package and in the local packages it uses. For a library,
`doctest = false` under `[lib]` in `Cargo.toml` brings the finer form back.

It goes by content and not by date, so saving a file unchanged runs nothing. The first line after
a test run names what was different:

```text
  changed: src/mailer.rs
```

Three things surprise people:

- **A failure is never reused.** It runs again on every check until it passes.
- **Only the last result counts.** Change a file, check, change it back, and the tests run once
  more. The store still has the older result, but the check looks at the latest.
- **A new project runs its tests twice.** The first check creates `Cargo.lock`, which is a part of
  the key. The third check reuses.

On one laptop, a check of the mail program with nothing to run took about 50 milliseconds, and one
after an edit to a source file between 0.4 and 1.1 seconds.

To see what would run without running it, ask for the plan:

```sh
cargo velocity plan --json
```

```json
{"checks":[{"action":"run","changed_inputs":[],"id":"lint","reason":"key_changed"}],"kind":"verification_plan","reuse":0,"run":2,"tests":[{"action":"run","changed_inputs":["src/mailer.rs"],"id":"mailroom","reason":"inputs_changed"}]}
```

<!-- demo: stale -->

## When a stored pass is wrong

The key is only as good as the list of what goes into it. One thing is easy to miss: a file a test
opens **while it runs**. The compiler never read it, so it is no part of the key. Here a test
reads `fixtures/friends.txt`:

```text
unlisted read: src/mailer.rs:97 names fixtures/friends.txt, which test mailroom does not list under inputs
```

The file was then emptied of addresses, so the test ought to fail. The next check said:

```text
verification=passed review=available
ran=0 reused=1 failed=0
```

That pass is stale. Listing the file puts it in the key:

```toml
[[tests]]
id = "mailroom"
transition = "mail.send.v1"
binding = "Mailer.mail.out"
package = "mailroom"
inputs = ["fixtures/friends.txt"]
```

```text
  changed: fixtures/friends.txt
...
verification=failed review=available
ran=1 reused=0 failed=1
```

The check finds such a path only when it is written out in the test. One that is put together from
variables is for you to list. The same holds for anything else outside the key: an environment
variable read while the test runs, the clock, a service on the network. Keep those out of tests, or
behind a port with a fake.

When in doubt, run everything. This reuses nothing, and it accepts only approved traces and an
accepted composition, which makes it the form for a release:

```sh
cargo velocity verify .velocity-store --full Velocity.toml
```

## What a pass does not show

![Six parts of a program across, five parts of a check down. Tests and traces stop at the fake bindings, and nothing reaches the outside world](art/checking-reach.svg)
*Where each part of a check looks. The two columns on the right are yours.*

A pass means that your tests passed, that every action has a policy and that the check found no
way round the monitor. With `unchanged` traces it also means that the monitor decided what it
decided before. It does not mean:

- **that the real bindings work.** Tests run with fakes. Try the real ones on purpose:
  [Go to production](go-to-production.md).
- **that changed behavior is right.** The check shows a difference and goes on. Someone has to read
  it.
- **that nothing reaches outside without a port.** The source is read for `std::fs`, `std::net`,
  `std::process::Command`, their `tokio` versions, the clock, random numbers, and environment
  variables or standard input anywhere but in `main.rs`. What is printed is not looked at. A crate used
  outside a binding is named, and what it does there is for you to say. Its functions are refused
  only if they are in `clippy.toml`. What a dependency does inside itself is
  not seen.
- **that the dependencies are safe.** That is [`cargo velocity secure`](release.md), a command of
  its own.

> **Agent:** You are done when `ok` is `true` and you have told the person which traces are new or
> changed and what they show. `ok` alone is not that.

*More: [Check report](check-report.md) for every field, [Configuration](configuration.md) for
`Velocity.toml`, [Test it](test-it.md) for the tests themselves.*
