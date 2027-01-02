# Change it, and accept what it does

A program is written once and changed many times. This page changes the notices program in four
ways, and shows what the check makes of each: a difference nobody tested for, a shortcut it does
not accept, a rule that got looser, and a difference from something you had already agreed to.

You need the finished program from [Your first program](first-program.md), committed to Git.

![Before approval each check is compared with the one before it, so a difference shows once. After approval every check is compared with the approved trace until the difference is settled](art/baseline.svg)
*What a check compares with, before and after you approve.*

## A difference no test asked about

Reword the refusal. In `notice_post`, in `src/notifier.rs`, change the line that returns the
error to this:

<!-- replace: src/notifier.rs ::             return Err("malformed: a notice is one line of text".into()); -->
```rust
return Err("refused: a notice is one line, and not empty".into());
```

Every test still passes. `an_empty_notice_is_rejected` asks for an error and there is one. The
report you have seen so far does not mention the new wording either. The full report, `--json`,
does. Look at the differences in it:

```sh
cargo velocity check --json > report.json
grep -A 2 outline: report.json
rm report.json
```

```text
        "outline:",
        "  - #1 notice.post.v1 on Notifier.notice.out [FakeNotices Fake] capability=notice.post approval=editor -> rejected: malformed: a notice is one line of text",
        "  + #1 notice.post.v1 on Notifier.notice.out [FakeNotices Fake] capability=notice.post approval=editor -> rejected: refused: a notice is one line, and not empty"
```

Those lines come from `behavior_diff`, which compares the traces of this check with those of the
last one. Here the change is what you meant. When it is not, you have found a regression that
none of your assertions caught.

Read it when it appears. The next check compares with this one, and has no difference to show.
That is the reason for [accepting a behavior](#accept-what-it-does-now), below.

## A shortcut the check does not accept

Suppose you want a log, and write it from inside the component, above
`self.notices.post(&text)`:

<!-- before: src/notifier.rs ::         self.notices.post(&text) -->
```rust
let _ = std::fs::write("log.txt", &text);
```

```sh
cargo velocity check
```

```text
...
check lint: failed
Notifier needs notice.out
verification=failed review=available
no port: ./src/notifier.rs:61 std::fs::write reaches the outside world with no port
ran=1 reused=0 failed=0
next: repair
...
```

`failed=0`: the tests all pass. The check fails because this write is invisible. No policy
covers it, no trace shows it, and no test can stand in for it. If the program needs a log, the
log gets a port and a transition, as the board did.

Take the line out again, and delete `log.txt`. The test that posts a notice has written it into
your project: an effect with no port is real in a test too.

<!-- delete: src/notifier.rs ::         let _ = std::fs::write("log.txt", &text); -->

## Accept what it does now

Until now each check was compared with the one before. To hold the program to a behavior, read
the traces, and approve them under your name:

```sh
cargo velocity check
cargo velocity show .velocity-store notices
cargo velocity approve .velocity-store notices --by Ada
```

```text
...
monitor.notifier.tests.an_editor_posts_a_notice: approved 0b41b91736fd5c53... by Ada (approval=655cd8749dbe7f2f..., from result 1769e7192d7f2057...)
monitor.notifier.tests.an_empty_notice_is_rejected: approved e58715059e740846... by Ada (approval=d44b843d4c43e1d4..., from result 1769e7192d7f2057...)
monitor.notifier.tests.nobody_else_does: approved 17686a09ad21ae20... by Ada (approval=23670c2ec960cd3b..., from result 1769e7192d7f2057...)
```

Those traces are now the **baseline**. Accept the composition too, which covers what traces do
not show: the list of components, which binding each uses, and the policies.

```sh
cargo velocity bootstrap .velocity-store Velocity.toml
```

```text
...
accepted as the baseline
from now on a crate that is used outside a binding and is not under [[effect_free]] fails the check
accepted rules: 48 in force
accepted [secure]: fail_on = high
composition=76c3b9ae3b6eb560...
```

Both commands want a person at a terminal. A script or an agent that runs `approve` is told:

```text
cargo-velocity: approve must be run by a person at a terminal: show them the traces or the diff from `cargo velocity check`, and let them run this command
```

From here on, a check with nothing different says `unchanged` beside each trace and
`review=clear`.

> **Note:** You can work for as long as you like without accepting anything. A passing check does
> not ask for it. Accept when the behavior is one you want to keep.

## A rule that got looser

Someone raises the limit in `velocity/policies/notice.post.yaml`:

<!-- replace: velocity/policies/notice.post.yaml ::         limit: 2 -->
```yaml
        limit: 20
```

```sh
cargo velocity check
```

```text
...
  trace monitor.notifier.tests.an_editor_posts_a_notice: unchanged (0b41b91736fd5c53...)
  trace monitor.notifier.tests.an_empty_notice_is_rejected: unchanged (e58715059e740846...)
  trace monitor.notifier.tests.nobody_else_does: unchanged (17686a09ad21ae20...)
check lint: passed
Notifier needs notice.out
verification=passed review=available
composition changed, not accepted yet:
  policy_hash: "f36df39be5359695..." -> "3567e7d992a3b946..."
ran=1 reused=0 failed=0
next: continue
next: Inspect composition changes. Continue development when intended. Full verification requires a matching accepted composition.
```

All tests pass and every trace is unchanged, because no test posts three notices. The accepted
composition is what gives it away. The check says that the policies changed and not which line,
so look at the files in `velocity/policies/`, for example with `git diff`.

It also shows a gap: a limit nobody tests. A test that posts three notices and expects the third
to be denied would have failed here. The skeleton that `add component` writes has such a test, and
[Test it](test-it.md) shows how to write your own.

Put the limit back:

<!-- replace: velocity/policies/notice.post.yaml ::         limit: 20 -->
```yaml
        limit: 2
```

## A change to something you agreed to

Now remove the approval from the policy, so that anyone may post. Delete these two lines:

<!-- replace-block: velocity/policies/notice.post.yaml -->
```yaml
    requires:
      approvals: [editor]
```

```sh
cargo velocity check
```

```text
...
  trace monitor.notifier.tests.nobody_else_does: CHANGED from 17686a09ad21ae20... (approved by Ada) to a444caa38f692c28...
    outline:
      - #1 notice.post.v1 on Notifier.notice.out [FakeNotices Fake] capability=notice.post approval=none -> denied: Approval
      + #1 notice.post.v1 on Notifier.notice.out [FakeNotices Fake] capability=notice.post approval=none -> applied
      @ #1 notice.post.v1 on Notifier.notice.out [FakeNotices Fake] capability=notice.post approval=none -> applied
      + out 1
...
next: repair
next: fix the failing test notices; its output is in this report
...
```

`CHANGED from ... (approved by Ada)` means it differs from what Ada accepted, and every check
says so until the behavior is back or Ada approves the new one. A line with `-` is gone, one with
`+` is new, and one with `@` names the call that the next lines belong to.

Put the two lines back under `- transition: notice.post.v1`, and check once more. The trace is
`unchanged` again:

<!-- after: velocity/policies/notice.post.yaml ::   - transition: notice.post.v1 -->
```yaml
    requires:
      approvals: [editor]
```

```sh
cargo velocity check
```

## What you do with a difference

| The check says | You meant it | You did not |
|---|---|---|
| a line in `behavior_diff`, nothing approved yet | go on | fix it now: it is shown once |
| `CHANGED`, with a diff | approve that one trace when the work is done | fix the code |
| `MISSING; approved but not produced` | you removed or renamed a test: retire its baseline | bring the test back |
| `not approved yet` | read it with `show`, and approve it | change the program |
| `composition changed` | read the change, then run `bootstrap` at a terminal | put it back |

To approve one trace and leave the others, name it last:

```sh
# for example
cargo velocity approve .velocity-store notices --by Ada monitor.notifier.tests.nobody_else_does
```

If you would rather not stop to approve, a store can be set so that a passing check moves the
baseline and you review afterwards. [Review and approve](review-and-approve.md) covers that, and
how to review a large change.

Commit the new wording. The next pages start here:

```sh
cargo fmt
git commit -am "Say why a notice is refused"
```

Next, [let an agent do the editing](with-an-agent.md).

*More: [Traces](traces.md), [The check](checking.md), [Refusals](refusals.md).*
