# Recover

It worked an hour ago. Since then there were six edits, perhaps an agent's, and now the check
fails. After this page you can ask the store when it last passed and what changed since, and put
back the one file that matters without losing the rest of your work.

None of this needs Git, and none of it replaces Git. Commits hold what you decided to keep. The
store holds the source of every check, including the ones between two commits.

![Three checks over three files: recover copies one file from the last good check and leaves the others](art/recover-time.svg)
*Files go back. History only goes forward.*

## 1. Switch it on while it works

A plain check records results and not source. One `checkpoint`, run once in a project, changes
that for every later check:

```sh
cargo velocity checkpoint --objective="Post notices to the board"
```

```text
...
verification=passed review=clear
checkpoint=27b3e223...
last-good=27b3e223...
...
```

It runs a check and stores the source that was checked. Each one is a **checkpoint**, named by
its revision, a long hash which this page shortens. `--objective` is a note to whoever reads the
history.

What is stored: files ending in `rs`, `toml`, `yaml`, `yml`, `json`, `lock`, `md`, `txt`, `sh`
and `py` in the workspace. What your `.gitignore` or a `.velocityignore` names is left out, and
so is anything that starts with `.env`.

> **Warning:** A secret in one of those files goes into the store, as it would go into a commit.
> Put its name in `.velocityignore` before the first checkpoint.

## 2. Break something

These steps use the `notices` program of [Your first program](first-program.md), with everything
committed so that `git diff` can show what happened. Make one good edit and one bad one, and
check:

<!-- run -->
```sh
sed -i '1i //! Posts notices to the board.' src/main.rs
sed -i 's/text.trim().is_empty() ||/text.is_empty() ||/' src/notifier.rs
cargo velocity check
```

(The first line wants GNU `sed`. On macOS, type the comment into the file yourself.)

```text
...
test notifier::tests::an_empty_notice_is_rejected ... FAILED
...
verification=failed review=available
checkpoint=8c206478...
last-good=27b3e223...
ran=1 reused=0 failed=1
next: repair
next: fix the failing test notices; its output is in this report
...
```

`checkpoint` and `last-good` have parted. The distance between them is where to look.

## 3. Ask what changed since it passed

```sh
cargo velocity diagnose .velocity-store
```

```text
{
  "actions": [
    "repair",
    "recover"
  ],
  "baseline": "27b3e223...",
  "candidates": [
    "src/main.rs",
    "src/notifier.rs"
  ],
  "classification": "observed_regression",
  "failures": {
    "notices": {
      ...
      "first_observed": "8c206478...",
      "preceding_pass": "27b3e223...",
      "transition": "notice.post.v1"
    }
  },
  ...
```

Read it in this order:

1. **`classification`** says what kind of trouble it is. `observed_regression` is the plain
   case: the same test passed before, under the same rules.
2. **`first_observed`** and **`preceding_pass`** are the two checks it broke between. If you
   checked ten times since, it is still the first failure that counts.
3. **`candidates`** are the source files that changed between those two and are still different.
   One of them is likely to blame, and the command does not claim to know which.

| `classification` | What to do |
|---|---|
| `observed_regression` | repair it, or go on to step 4 |
| `obligations_changed` | a rule, a state contract or the composition changed, so the failure may be the new rule working. Read `obligation_changes`, and fix the code or the rule |
| `failure_without_baseline` | it never passed under these rules. There is nothing to go back to |
| `configuration_failure` | the project could not be checked. Fix what the report names |
| `invariant_violation`, `invariant_inconclusive` | an [invariant](state.md) does not hold, or the search ran out |
| `passed`, `recovered` | nothing |

Often this is all you need, and you fix the line by hand.

## 4. Put one file back

`recover` without `--apply` changes nothing. It prints the diagnosis again with what it would
take, under `selected`:

```sh
cargo velocity recover .velocity-store
```

With one candidate it selects that. Here there are two, so `selected` is empty and you choose.
Give it the `revision` it printed, which is the failed check you have looked at:

```sh
cargo velocity recover .velocity-store --from=<revision> --path=src/notifier.rs --apply
```

If another check has run since, it refuses, so that you never act on an old diagnosis. It puts
the file back, checks the result and prints that report. Then see for yourself:

```sh
git diff --stat
cargo velocity check
```

```text
 src/main.rs | 1 +
...
verification=passed review=clear
checkpoint=a4134d98...
last-good=a4134d98...
ran=0 reused=1 failed=0
...
```

The bad edit is gone and the good one is still there. Nothing ran this time, because `recover`
had already checked these files.

It copies whole files. A good edit in the same file goes too, though not for ever: it is in the
failed checkpoint, and `restore`, in the next section, can fetch it from there.

What `recover` never touches: policies, tests in a `tests` directory, fixtures, `build.rs`, and
files that are new. It puts back code, and not the rules the code is held to.

## Go back to any check

`restore` is the general tool. It takes any revision, needs no failure, and includes policies.
Make a change to go back from, in the code and in a policy, and ask what would come back:

```sh
sed -i 's/Err("[a-z]*: a notice/Err("no: a notice/' src/notifier.rs
sed -i 's/limit: 2/limit: 1/' velocity/policies/notice.post.yaml
cargo velocity check
cargo velocity log .velocity-store feedback/latest
cargo velocity restore .velocity-store feedback/latest~1
```

```text
...
{
  "applied": false,
  "from": "2d2451c7...",
  "next": "check",
  "paths": [
    "src/notifier.rs",
    "velocity/policies/notice.post.yaml"
  ],
  "to": "9e87a199..."
}
```

That is a preview. `feedback/latest` is the newest check, and `~1` the one before. To take one
file:

```sh
cargo velocity restore .velocity-store feedback/latest~1 --path=src/notifier.rs --apply
cargo velocity check
```

Leave `--path` out and it takes all it listed, including files it would delete because they did
not exist then. So look at the preview first. Here the policy still has the new limit.

To read what was different, ask for the two checks:

```sh
cargo velocity diff .velocity-store feedback/latest~1 feedback/latest
```

## Say why, when you meant it

Sometimes the rule changes on purpose and the code follows. Tell the history:

```sh
cargo velocity check --reason="One notice a run is enough"
```

The reason is kept with that check and shows in `cargo velocity history .velocity-store`. It
explains and it permits nothing: the change still waits for
[a person to accept it](review-and-approve.md).

If you followed along, `git restore .` now takes you back to the program as you committed it.

## Which way back

| You want back | Use |
|---|---|
| the code before a failing check | `recover` |
| a file as it was at some check | `restore` |
| what was approved before | `rollback`, in [Review and approve](review-and-approve.md#7-take-a-decision-back) |
| the code you committed | Git |
| a notice that was posted, a mail that was sent | nothing here. What a program did outside is done |

## When it goes wrong

| You see | It means |
|---|---|
| `last-good` says `no compatible passing source checkpoint` | there was no `checkpoint` before it broke, or the rules have changed since. Use Git, or repair |
| `no unique recovery candidate. Select a listed --path or repair manually` | several files changed. Name one or more with `--path` |
| `expected --from=... for the current development revision` | you gave `last-good`, or a check has run since. `--from` is the failed check, and the message has the right one |
| `restore conflict: src/notifier.rs changed since the latest checkpoint` | the file has edits no check has seen. Run `cargo velocity check` to store them, and then restore |
| `candidates` is empty, and it fails | the change is in something `recover` leaves alone, such as a policy, a fixture or a new file. `cargo velocity diff` shows it |
| `source` is `null` in the history | that check is from before the first `checkpoint` |

> **Agent:** An agent may use `diagnose`, `recover` and `restore` by itself. They change
> files in the project, and nothing that a person has accepted.

*More: [The store](store.md), [Investigate](investigate.md), [Checking](checking.md).*
