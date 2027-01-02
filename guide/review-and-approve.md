# Review and approve

A change is finished, its check passes, and the report says `review=available`. Now a person
decides whether the new behavior is the one they want. After this page you can review a change
from its report, settle each difference with one command, take a decision back, and choose how
much of this you want to do by hand.

Two things can be accepted, and they catch different changes:

- a **baseline**, for one trace: what a test makes the program do;
- the accepted **composition**, for the whole application: which parts it has, what is plugged
  into each, and what the rules say.

[Change it, and accept what it does](change-and-accept.md) makes the first ones. This page
starts from there: the `notices` program with all three traces approved and its composition
accepted.

![Four kinds of difference, each settled by a person's command when it was meant and sent back to the code when it was not](art/review-desk.svg)
*One question, four times.*

## 1. Get the change

To follow along, have everything committed, as that page ends, and play the author. Reword the
refusal, rename a test, and raise the limit:

<!-- run -->
```sh
sed -i 's/a notice is one line, and not empty/a notice is one line with text on it/' \
  src/notifier.rs
sed -i 's/fn nobody_else_does/fn without_an_editor_nothing_is_posted/' \
  src/notifier.rs
sed -i 's/limit: 2/limit: 5/' velocity/policies/notice.post.yaml
cargo velocity check
```

On macOS write `sed -i ''`. The author tells you: "I reworded the message and gave a test a
better name."

## 2. Read the report

```text
...
  trace monitor.notifier.tests.an_editor_posts_a_notice: unchanged (0b41b917...)
  trace monitor.notifier.tests.an_empty_notice_is_rejected: CHANGED from e5871505... (approved by Ada) to 184f18ab...
    outline:
      - #1 notice.post.v1 on Notifier.notice.out [FakeNotices Fake] capability=notice.post approval=editor -> rejected: refused: a notice is one line, and not empty
      + #1 notice.post.v1 on Notifier.notice.out [FakeNotices Fake] capability=notice.post approval=editor -> rejected: refused: a notice is one line with text on it
  trace monitor.notifier.tests.nobody_else_does: MISSING; approved but not produced
  trace monitor.notifier.tests.without_an_editor_nothing_is_posted: not approved yet (17686a09...)
check lint: passed
Notifier needs notice.out
verification=passed review=available
composition changed, not accepted yet:
  policy_hash: "f36df39b..." -> "e6d194a1..."
...
```

(Hashes are shortened here.) Hold each line against what the author said:

| The report says | Said? |
|---|---|
| `CHANGED`, and the two lines differ in the message only | yes |
| `MISSING`, and a `not approved yet` with the same hash the missing one had | yes: the same behavior under a new name |
| `composition changed`, `policy_hash` | no |

The last one is the find. No trace shows it, because no test posts more than two notices. The
report says that a rule changed and not which, so ask Git:

```sh
git diff velocity/policies
```

Nobody meant to raise the limit. Put it back and check again:

<!-- run -->
```sh
git restore velocity/policies
cargo velocity check
```

The `composition changed` lines are gone. What is left is what the author told you about.

> **Note:** This also shows a missing test. [Spend the budget](test-it.md#2-spend-the-budget)
> has it, and with that test the raised limit fails the check.

## 3. Read before you approve

A new trace has nothing to be compared with, so its difference says nothing. Read it whole:

```sh
cargo velocity show .velocity-store notices \
  monitor.notifier.tests.without_an_editor_nothing_is_posted
```

```text
== monitor.notifier.tests.without_an_editor_nothing_is_posted (not approved) 17686a09...
#1 notice.post.v1 on Notifier.notice.out [FakeNotices Fake] capability=notice.post approval=none -> denied: Approval
    in  {"text":"Free lunch"}
```

Ask: is that what the test's name promises? Is the ending right, and the reason after it? Is
there an `out` that should not be there?

## 4. Approve, by name

```sh
cargo velocity approve .velocity-store notices --by Ada \
  monitor.notifier.tests.an_empty_notice_is_rejected \
  monitor.notifier.tests.without_an_editor_nothing_is_posted
```

```text
monitor.notifier.tests.an_empty_notice_is_rejected: approved 184f18ab... by Ada (approval=09a7c9c6..., from result edab1288...)
monitor.notifier.tests.without_an_editor_nothing_is_posted: approved 17686a09... by Ada (approval=a4777169..., from result edab1288...)
```

Use your own name. Without trace names the command approves every trace of `notices`, which is
right when you have read them all. It approves what the latest check stored, so check first.

`approve` and the other commands on this page that change what is accepted ask for a terminal. A
script or an agent gets a refusal that says what to show you instead.

## 5. Retire what is gone

`nobody_else_does` is still approved and no test produces it. If you meant to remove a test, or
renamed it, retire its baseline:

```sh
cargo velocity approvals .velocity-store --by=Ada \
  --retire=notices/monitor.notifier.tests.nobody_else_does
```

```text
notices/monitor.notifier.tests.nobody_else_does: retired by Ada; it held 17686a09... (approved by Ada). `cargo velocity rollback .velocity-store approved-trace/notices/monitor.notifier.tests.nobody_else_does` brings it back
```

A missing trace that nobody mentioned deserves a question. Deleting a test is the easiest way to
make it stop failing. This is why the check keeps saying `MISSING` until a person answers.

## 6. Accept a changed composition

Had the limit been meant, or had the change added a component or swapped a binding, this is the
command:

```sh
cargo velocity bootstrap .velocity-store Velocity.toml
```

Then ask for the strict answer:

```sh
cargo velocity verify .velocity-store --full
```

```text
...
verification=passed review=clear
ran=1 reused=0 failed=0
```

`check` is for working: it passes while differences wait. `verify --full` is for deciding: it
runs every test again, reuses nothing, and fails if a trace differs from its baseline or the
composition is not the accepted one. Run it before you merge or release. Here it passes, so the
change can go in:

```sh
cargo fmt
git commit -am "A clearer refusal, and a better test name"
```

## 7. Take a decision back

An approval erases nothing. The one before it is still there, and its history is a ref like
any other:

```sh
cargo velocity log .velocity-store \
  approved-trace/notices/monitor.notifier.tests.an_empty_notice_is_rejected
```

```text
...an_empty_notice_is_rejected~0  2027-01-01 06:08:19Z  09a7c9c6...  approved by Ada
...an_empty_notice_is_rejected~1  2027-01-01 06:05:57Z  d44b843d...  approved by Ada
```

```sh
cargo velocity rollback .velocity-store \
  approved-trace/notices/monitor.notifier.tests.an_empty_notice_is_rejected '~1'
```

```text
approved-trace/notices/monitor.notifier.tests.an_empty_notice_is_rejected: 09a7c9c6... -> d44b843d...  (approved by Ada)
```

The old wording is the baseline again and the next check says `CHANGED`. Nothing was erased:
the log now has three lines, and the same command once more returns to the new wording. Do that
now if you follow along. Rollback moves what was accepted and not your source, for which see
[Recover](recover.md).

## See everything that is accepted

```sh
cargo velocity approvals .velocity-store
```

```text
automatic approval: off for this store; a person turns it on at a terminal with `cargo velocity approvals .velocity-store --auto=on --by=<name>`
approved automatically, not confirmed by a person: 0
approved by a person: 3
  notices/monitor.notifier.tests.an_editor_posts_a_notice  2027-01-01 06:05:57Z  by Ada
  notices/monitor.notifier.tests.an_empty_notice_is_rejected  2027-01-01 06:08:19Z  by Ada
  notices/monitor.notifier.tests.without_an_editor_nothing_is_posted  2027-01-01 06:08:19Z  by Ada
retired by a person: 1
  notices/monitor.notifier.tests.nobody_else_does  2027-01-01 06:08:19Z  by Ada
    restore: cargo velocity rollback .velocity-store approved-trace/notices/monitor.notifier.tests.nobody_else_does
```

The store is on your machine, and a new project's `.gitignore` leaves it out of Git. A fresh
clone starts with nothing accepted.

## Let a passing check approve

When an agent writes most of the tests, approving each new trace by hand gets old. Automatic
approval lets a passing check set baselines that no person has set. You read them later, and
until then a further change to them is at least reported.

It takes two yeses. One is in `Velocity.toml`, where a reviewer of the project can see it. A new
project has these lines as a comment:

<!-- append: Velocity.toml -->
```toml
[approval]
mode = "auto"
```

The other is a person's, for this store:

```sh
cargo velocity approvals .velocity-store --auto=on --by=Ada
```

After a new test and a check:

```text
verification=passed review=available
approval=auto requested=auto auto-approved=1 unreviewed=1
auto-approved: notices: 1 new, 0 moved to changed behavior
```

![A baseline starts as none, becomes automatic or a person's, and only a person's command moves it from there](art/review-life.svg)
*Auto mode works inside the dashed box and nowhere else.*

`approvals` lists what waits, with a `read:` and a `confirm:` command for each. To confirm is to
approve by name, as in step 4. `--auto=off` turns it off again. Take the two lines out of
`Velocity.toml` as well, or each check says that they ask for something nobody turned on.

Be clear about what it gives up. An automatic baseline records what the program did and not that
anybody wanted it, and a passing check may move it. The composition is never accepted
automatically.

## When it goes wrong

| You see | Do this |
|---|---|
| `approve must be run by a person at a terminal` | run it yourself, in a terminal and not from a script or an agent |
| `` `auto` is the name automatic approvals carry; approve under your own `` | pass your name to `--by` |
| `CHANGED` on every check, differently each time | the test does not repeat. See [Keep the trace still](test-it.md#5-keep-the-trace-still), and do not approve it |
| `... is not missing: the latest check (...) produced it` | only the baseline of a test that is gone can be retired. To accept new behavior, approve it |
| `Velocity.toml does not describe the composition selected in this store` | `verify --full` found a composition nobody accepted. Step 6 |
| `bootstrap would replace the composition a person accepted` | as with `approve`: a person, at a terminal |
| `approval=manual requested=auto` | one of the two yeses is missing. The `next:` line has the command |

> **Agent:** An agent makes the change, runs the check and tells you what differs. All commands
> that settle a difference are yours. A good request is: "show me each CHANGED trace and say
> whether you meant it."

*More: [Traces](traces.md), [Checking](checking.md), [Policies](policies.md).*
