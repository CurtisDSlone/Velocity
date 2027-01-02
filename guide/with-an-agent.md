# Work with an agent

The loop you have used by hand, edit, check, read, edit, is one a coding agent can run on its
own. After each edit it learns from the check what the program now does, and from `next` what to
do about it. You then review a list of behaviors, not the agent's account of its own work.

This page hands the notices program to an agent, follows one real change from request to
approval, and says what stays yours. You need the program as
[Change it, and accept what it does](change-and-accept.md) left it.

## What the agent finds

`new` put the instructions in the project, so there is nothing to paste. Two files at the top
point at a skill, a set of instructions for an agent, in `.claude/skills/velocity/`:

| File | Who reads it | What it does |
|---|---|---|
| `AGENTS.md` | agents that look for that name | says what the project is, where to look for what, and what is a person's decision |
| `CLAUDE.md` | Claude Code | one line that includes `AGENTS.md` |
| `SKILL.md` | Claude Code loads it as a skill; `AGENTS.md` sends others to it | the loop, the rules, and how to write each part |
| `references/` | the agent, when it needs one | a page each on transitions, bindings, state, specs, tests, the report, refusals and security |
| `examples/` | the agent, as a model to copy | a small program with a mailer, notes and a task with states |

An agent that reads neither name needs one sentence from you: "Read `AGENTS.md` first."

`AGENTS.md` is yours to add to. Put what is particular to your project there, and leave the
skill's files alone.

### How it finds its way

The instructions tell the agent to ask before it edits. Two commands answer, and you can run them too:

| The agent wants to know | It runs |
|---|---|
| where the code does a thing, what uses it and what it uses | `cargo velocity find --explain <words>` |
| what a rename, a removal or a new argument would break | `cargo velocity find --callers=<name>`, or `--impact=<name>` for all that leads to it |

They read the files as they are, so there is nothing to set up. They match names and ask no compiler, so they
can miss a use or show one that is only possible, which starts with `?`. The check is still what says whether
the change is right. [`find`](commands.md#find) has every option.

If the agent keeps missing something, add the words you would use for it in a comment above the code:
`// kw: notice board post`.

## Ask for something real

Give the work a branch of its own, so that `git diff` shows what the agent did:

```sh
git switch -c remove-a-notice
```

Open the project in your agent and say what you want to be true, not which lines to write:

```text
Let an editor take a notice down again, by its text. One that is not there is an error.
Run `cargo velocity check --json` after each edit until `ok` is true.
Then tell me which traces are new and what they show.
```

![You ask; the agent edits and checks; the check fails with three reasons; the agent repairs each and passes; an attempt to approve is refused; the agent reports; you read and approve](art/agent-lanes.svg)
*One change, top to bottom. The agent and the check talk as often as they need to. You speak twice.*

Yours will write other code than this one did. What to expect is the same.

### The first edit, and what the check says

The agent adds `remove` to the port and to both bindings, and a transition beside the one for
posting:

```rust
/// Takes one notice down, named by its text.
#[transition(id = NOTICE_REMOVE, port = PORT)]
pub fn notice_remove(&self, text: String) -> Result<usize, String> {
    self.notices.remove(&text)
}
```

It runs `cargo velocity check --json`. The report is long; these are the fields that matter:

```json
{
  "ok": false,
  "composition_change": [
    "+ components[0].transitions[1]: \"notice.remove.v1\""
  ],
  "transitions_without_policy": ["notice.remove.v1"],
  "transitions_without_evidence": ["notice.remove.v1"],
  "next": [
    "repair",
    "fix what the check lint reports (`cargo clippy -q -p notices --all-targets -- -D warnings`); its output is in this report",
    "no policy file governs transition notice.remove.v1: put one in velocity/policies/ (`cargo velocity add transition notice.remove.v1 --port=<id> --capability=<id>` creates it), or list a policy kept elsewhere under [[policies]] in Velocity.toml and have your policies() load that file too",
    "add a test that crosses transition notice.remove.v1",
    "Inspect composition changes. Continue development when intended. Full verification requires a matching accepted composition."
  ]
}
```

The code compiles and does what was asked, and it is not finished. It has no rules, no test has
run it, and (the lint) nothing calls it. An agent that had been asked "are you done?" might well
have said yes.

### The repair

One repair for each line of `next`. The policy comes from a command:

```sh
# the agent runs this
cargo velocity add transition notice.remove.v1 --port=notice.out \
  --capability=notice.remove --approval=editor --limit=2
```

Then it writes three tests, one for each way a call can end, and teaches `src/main.rs` a
`--remove=` argument. The next check has `"ok": true`, no gaps, and three traces with the verdict
`unapproved`, which means new.

### What you get back

The agent's report is the traces, the policy and the command for you to run. You can see all of
it for yourself:

```sh
# you run these, once the agent is done
cargo velocity check
cargo velocity show .velocity-store notices
```

```text
...
#1 notice.remove.v1 on Notifier.notice.out [FakeNotices Fake] capability=notice.remove approval=editor -> applied
    in  {"text":"Lunch is at noon"}
    out 0
...
#1 notice.remove.v1 on Notifier.notice.out [FakeNotices Fake] capability=notice.remove approval=none -> denied: Approval
    in  {"text":"Lunch is at noon"}
...
#1 notice.remove.v1 on Notifier.notice.out [FakeNotices Fake] capability=notice.remove approval=editor -> rejected: no such notice: Free lunch
    in  {"text":"Free lunch"}
```

Those three are the request, in the program's own words: an editor can, nobody else can, and a
notice that is not there is an error. The three traces from before are `unchanged`, so posting
still works as you left it.

## Review it in four looks

1. **The policies.** Read every file in `velocity/policies/` that is new or changed. Is the
   approval you expect there? Here the agent chose a limit of 2, because the other policy had
   one. Is that what you want for taking notices down? Nothing but you can say.
2. **The new traces,** with `show`. Is this what you asked for? Is there one for each way it
   should be refused?
3. **What changed without being asked.** A `CHANGED` or `MISSING` trace, a composition change
   you did not expect, a line gone from `clippy.toml`.
4. **The real binding.** No test ran `FileNotices::remove`. Read it, and try it:

   ```sh
   # with the --remove argument this agent wrote
   cargo run -q -- --remove="Lunch is at noon" --remove="Free lunch"
   cat board.txt
   ```

   ```text
   took down "Lunch is at noon". On the board: 1
   refused "Free lunch": transition rejected: no such notice: Free lunch
   Bring a chair
   ```

> **Note:** The how-to pages go on from the program without this change. To follow them, do not
> accept it yet: commit it on its branch, and go back with `git switch -`.

Then accept it, as before:

```sh
# at a terminal, once you have read them
cargo velocity approve .velocity-store notices --by Ada
cargo velocity bootstrap .velocity-store Velocity.toml
```

## What stays yours

The agent writes the code, the tests and the first draft of a policy. It does not decide what is
acceptable. These commands refuse to run unless a person is at a terminal:

| Command | What it decides |
|---|---|
| `approve` | this behavior is the one to hold to |
| `bootstrap`, once a composition has been accepted | these components, bindings and policies are right |
| `approvals --auto=on` or `off` | whether a passing check may set the baseline by itself |
| `approvals --retire=...` | a test and its baseline are gone on purpose |
| `rollback` | the store's history goes back to an earlier point |
| `waive` | a security finding can wait, for a reason and a time |

An agent that tries gets a sentence it can pass on, such as:

```text
cargo-velocity: retiring a baseline must be done by a person at a terminal: show them the missing trace and this command, and let them run it
```

Other decisions are lines in files, which an agent can edit as it can any file: a policy's
approval or limit, an entry under `[[outside]]` that lets code reach the world with no port, a
function removed from `clippy.toml`. The instructions tell it not to. And the check names such a
change: a policy, a port a component gained, an `[[outside]]` or an `[[effect_free]]` entry against the composition you accepted, and a rule gone
from `clippy.toml` or `[[checks]]`. That is a good reason to accept a composition before
you hand the program over: until then, a raised limit passes without a word.

The lists in `clippy.toml` can also be switched off from a `.clippy.toml`, a `[lints]` table in
`Cargo.toml` or a file under `.cargo`. The check names that too, on every run until you accept it
([all of them](../docs/check.md#forbidding-them-with-clippy)), but it does not fail. So read its first lines
yourself, and before you commit an agent's work, look at the files that say what is checked:

```sh
git status --short -- clippy.toml .clippy.toml Cargo.toml Velocity.toml .cargo
```

A file listed there that you did not ask to have changed is worth a question. And when an agent
says "it builds", ask for the check: `cargo build` passes on code the check refuses.

> **Warning:** This keeps an honest agent honest. It is not a lock. An agent with a shell runs as
> you, and could pretend to be a terminal or write to the store. If you cannot trust it that far,
> contain it with something built for that, such as a separate account or a virtual machine.

## What the agent reads in the report

| Field | What it does about it |
|---|---|
| `ok` | goes on until it is `true` |
| `next` | follows it, top line first |
| `tests[].output`, `checks[].output` | reads the failure and fixes the code |
| `tests[].traces[].verdict` and `diff` | `changed` and not meant: a regression to fix. `unapproved`: new, to tell you about |
| `behavior_diff` | confirms that what changed since the last check is what it meant to change |
| `transitions_without_policy`, `effects_without_port` | moves the effect behind a port, or writes the policy |
| `transitions_without_evidence` | writes the missing test |

[The check report](check-report.md) has every field.

## Requests that work well

- **Ask for a behavior and its refusals.** "Only an editor", "at most two", "never an empty one"
  each become a rule and a trace.
- **One capability at a time.** A short list of new traces gets read.
- **Say what must not change.** "Posting stays as it is" can be checked in one look.
- **Settle the order of steps first.** When a request has steps that must follow each other, have
  the agent write a [spec](write-a-spec.md) of ten lines. You agree on that, and
  `cargo velocity spec` then says whether the code matches it.
- **Ask for traces, not a summary.** "Tell me which traces are new and what they show" gets
  facts that you can look up.

If approving after each change slows you down, a store can be set so that passing checks move the
baseline and you review later. You turn that on yourself; see
[Review and approve](review-and-approve.md).

Next, [walk through a real app](walkthrough.md) from the first check to accepting it.

*More: [Review and approve](review-and-approve.md), [Investigate](investigate.md),
[Specs](specs.md).*
