# The store

Everything Velocity learns goes into a directory of its own, `.velocity-store`: what each check
found, what the tests did, who accepted which behavior and when. It is the project's memory. You
can ask it what changed between two checks, or what the program did before somebody raised a
limit, and it can be trusted to answer because nothing in it is rewritten.

After this page you know what is in that directory, how to read it, and why it is not your Git
history.

![Three test results of one project, with the traces each one names and the ref that moved](art/store-objects.svg)
*Three results name 27 traces, and 11 were written, because eight of them never changed. The ref
moved twice. What it pointed at before is still there.*

## Two kinds of thing

The idea is Git's, and if you know Git you know the store.

**An object** is one fact: a trace, a test result, an approval, a check. Its name is the SHA-256
of its content, so the same content is stored once, and changed content has another name. An
object is never edited.

**A ref** is a name that points at one object: `verification/examples` is the last result of the
tests called `examples`. A ref is the only thing that moves. Each move adds a line to the ref's
log, so every value it has had can still be found.

```text
.velocity-store/
  objects/82/5f152afc97e1869b…   one file for each object, named by its hash
  refs/verification/examples     one hash: where the name points now
  logs/verification/examples     one line for each move: from, to, when
  cache/                         answers `check` can work out again
  rules.json                     the lint rules the last check saw
```

Only `cache/` may be deleted. `check` fills it again.

## The names

| Ref | Points at |
|---|---|
| `feedback/latest` | the newest check. Each check names the one before it |
| `verification/<test>` | the last result of a test group, with its traces |
| `approved-trace/<test>/<trace>` | who accepted that trace, and the trace they accepted |
| `composition/accepted` | the components, ports and bindings a person [accepted](review-and-approve.md) |
| `composition/current` | the same as that one. Until a person accepts one, those of the last check |
| `outside/accepted`, `rules/accepted`, `security/…`, `approval/auto` | other decisions of a person, and the [security gate](release.md) |

## Ask it what changed

Every ref, and when it last moved:

```sh
cargo velocity log .velocity-store
```

```text
...
composition/accepted  composition examples: 3 components, 3 bindings  (0 earlier, last moved 2027-01-01 05:39:20Z)
composition/current  composition examples: 3 components, 3 bindings  (1 earlier, last moved 2027-01-01 05:39:20Z)
feedback/latest  Checkpoint  (3 earlier, last moved 2027-01-01 05:40:06Z)
...
```

One ref, newest first. `~1` is the value before the present one, `~2` the one before that:

```sh
cargo velocity log .velocity-store verification/examples
```

```text
verification/examples~0  2027-01-01 05:40:06Z  6aeca524804f79fd3d1e997e8c188c331a9df3eb794092df056eca47726a9f4a  result: passed, 9 traces
verification/examples~1  2027-01-01 05:39:21Z  db41bd5c9088e563ccc910712f06744c3dfefbe354d2945f01871059d436cad3  result: failed, 9 traces
verification/examples~2  2027-01-01 05:39:06Z  a30251990e81d5fa95a0bc889029cbbb36e588f170f4f140628cee6bdb27d19a  result: passed, 9 traces
```

And the difference between any two. In this project a policy let two letters out in a run. Somebody
changed it to three, changed the test that was about the limit, and a second person accepted it.
What did that change about what the program does?

```sh
trace=approved-trace/examples/monitor.mailer.tests.the_third_letter_is_past_the_budget
cargo velocity diff .velocity-store $trace~1 $trace
```

```text
approver: "ada" -> "grace"
previous: null -> "a17135c12d043c1da9e991a57e9b41dcde616de755a922a7e6950fb7819e0e3a"
trace:
  - #3 mail.send.v1 on Mailer.mail.out [FakeMail Fake] capability=mail.send approval=editor -> denied: Budget
  + #3 mail.send.v1 on Mailer.mail.out [FakeMail Fake] capability=mail.send approval=editor -> applied
  @ #3 mail.send.v1 on Mailer.mail.out [FakeMail Fake] capability=mail.send approval=editor -> applied
  + out "queued for reader3@example.test"
  + #4 mail.send.v1 on Mailer.mail.out [FakeMail Fake] capability=mail.send approval=editor -> denied: Budget
  @ #4 mail.send.v1 on Mailer.mail.out [FakeMail Fake] capability=mail.send approval=editor -> denied: Budget
  + in  {"to":"reader4@example.test"}
```

`-` and `+` are lines of the trace, and `@` names the call that the lines below it belong to.
The third letter used to be refused and now goes out. The fourth is refused. A diff of the source
would have shown a `2` that became a `3`.

[Investigate](investigate.md) goes on from here, with `history`, `show` and the
[report](commands.md#report), one page for all of it.

## Nothing is taken back

- **Objects stay.** Velocity has no command that deletes one, also when no ref leads to it.
- **A ref is never removed.** A baseline that is no longer needed is *retired*: the ref gets one
  more value that says so, and by whom.
- **Going back is a move forward.** `rollback` points a ref at a value it had before and logs that
  as one more move, so a rollback can be rolled back. It is a person's decision and refuses to run
  without a terminal. `feedback/latest` never goes back.
- **An altered object is noticed.** Its name is the hash of its content, and every read works the
  hash out again. After one word in a stored result was edited by hand, in a copy:

  ```text
  cargo-velocity: store corruption: object digest mismatch
  ```

That protects against accidents and quiet edits of a file. It is not a signature: someone who can
write to the directory can replace all of it, or write a new log. Where that matters, keep a copy
somewhere they cannot write.

## Why not Git

Git keeps the source that somebody chose to commit. The store keeps what happened, and much of
that is never in a commit:

| | Git | The store |
|---|---|---|
| A new entry when | somebody commits | a check runs, or a person accepts something |
| Holds | the text of the files | what the program did, was refused, and who accepted it |
| Work that failed | usually left out | kept, with its traces |
| A difference shows | changed lines | changed behavior |
| Needs | `git` | nothing |

They do not replace each other. Keep the source in Git. The `.gitignore` of a new project leaves
`.velocity-store` out, so a fresh clone starts with no history and no accepted baselines. To carry
them to another machine, copy the directory while nothing is writing to it.

The store can hold the source of a check too, when you ask for it. Then a failed check can name
the files that broke it and put them back: see [Recover](recover.md).

## The other store: a program's ledger

A running program can keep the record of its own calls in the same form, so that the next run
knows what the last one did: budgets used, requests answered, the state of each component. That is
a second directory, which the program names, and its head is `monitor-head`. Each call, allowed or
denied, adds a commit that names the one before it. `log` and `diff` read it in the same way:

```text
active-policy  Policy  (0 earlier, last moved 2027-01-01 05:43:16Z)
composition/current  composition shipper: 2 components, 2 bindings  (2 earlier, last moved 2027-01-01 05:43:21Z)
idempotency-head  IdempotencyIndex  (4 earlier, last moved 2027-01-01 05:43:22Z)
monitor-head  TransitionCommit  (4 earlier, last moved 2027-01-01 05:43:22Z)
state-head  State  (4 earlier, last moved 2027-01-01 05:43:22Z)
```

Keep the two apart. [Go to production](go-to-production.md) sets one up, and
[Stream and cancel](stream-and-cancel.md) has a program that needs it.

*More: [store.md](../docs/store.md), the page for people who change Velocity itself.*
