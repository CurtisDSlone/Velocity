# Check report

`cargo velocity check --json` prints one JSON object that says what was checked and what was
found. This page has every field of it, what it means, and what to do about it. Read it when you
write a script around `check`, or when a field in a report is new to you. The plain output of
`check` is the same report, shorter.

![A real check report, cut down. The verdict is on top, and each diagnostic points with a path to the place further down that proves it](art/check-report-pointers.svg)
*One run after two edits: a greeting got an exclamation mark, and a letter reads a file directly.
Cut short and put in reading order; the program prints the same fields in another order.*

## Read it in this order

1. **`ok`**. The exit code says the same: 0 for `true`, 1 for `false`.
2. **`next`**. What to do, most pressing first. Its first entry is `continue` or `repair`. An entry
   after `continue` is something to tell a person or look at, not a failure.
3. **`diagnostics`**. Each finding in one shape, with `evidence`, a path to the place in this
   report that proves it. `/tests/0/traces/1` is `tests[0].traces[1]`.

> **Agent:** Act on `next`, in order, and stop when it says `continue`. Where an entry says that
> something is a person's decision, put it in your answer and leave it alone.

## What fails a run

| Fails it | Reported, and the run stands |
|---|---|
| a test group failed: `tests[].ok` | a trace is new, changed or missing: `tests[].traces[]` |
| a command failed: `checks[].ok` | the composition is not the accepted one: `composition_change` |
| an action has no policy: `transitions_without_policy` | the `[[outside]]` list is not the accepted one: `outside_change` |
| an effect has no port: `effects_without_port` | no test crosses an action: `transitions_without_evidence` |
| a clippy exemption in the wrong place: `exemptions_outside_bindings` | a test reached no monitor: `tests_without_evidence` |
| a module uses what it may not: `modules` | a rule or command was added or removed: `rules_loosened`, `checks_added` |
| a crate used outside a binding is not classified, once a person has accepted a list: `crates.unclassified` | the same before anybody accepted one, or `[[effect_free]]` is not the accepted list: `crates` |
| a rule over states is broken or unsettled: `invariants` | a secret in a trace, a file read and not listed: `secrets_in_traces`, `unlisted_reads` |
| rules between components leave a trap: `guards` | the security gate is stale or failed: `security` |

[`verify --full`](commands.md#verify) is stricter: a trace that is not the approved one fails it
too.

A passing report says that your tests passed with the bindings they use, and that the rules held.
It says nothing about a production binding no test ran.

A field with nothing to say is often left out. These can be absent: `checks`, `guards`, `modules`,
`exemptions_outside_bindings`, `rules_loosened`, `checks_added`, `secrets_in_traces`,
`unlisted_reads`, `security`, `reason`, `recovery` and `diagnosis`. A script treats an absent one as
empty.

## Verdict

| Field | Type | Meaning | Do |
|---|---|---|---|
| `ok` | true or false | the run stands | |
| `verification` | `passed`, `failed` | the same in a word | |
| `review` | `available`, `clear` | whether this run brought something a person may want to look at. `clear` does not mean everything is approved: a trace nobody has approved counts only in the check where it is new or differs from the previous one | nothing in a hurry. It stops nothing |
| `next` | list of text | what to do | follow it |
| `diagnostics` | list | see [below](#diagnostics) | |
| `ran`, `reused` | numbers | test groups run, and passes reused | |
| `failed` | number | test groups that failed. Commands in `checks` are **not** counted | use `ok` for the verdict |

## Tests

`tests[]` has one entry for each `[[tests]]` group.

| Field | Meaning |
|---|---|
| `id` | the group |
| `status` | `passed`, `failed` or `reused` |
| `ok` | whether it passed, now or when it was stored |
| `command` | what runs, as a list |
| `result` | the object ID of the stored result |
| `changed_inputs` | why it ran again: what differs from the stored result. Mostly files; also `policy:`, `contract:`, `env:` or `targets:` and a name. At most 20, then `and N more` |
| `problem` | always null here. `verify --full` uses it for a result that contradicts a stored one |
| `output` | the end of what the command printed, for a failure. Otherwise null |
| `traces` | see next |

`tests[].traces[]` has one entry for each trace, compared with its baseline, the trace a person or
an automatic approval set as the expected one.

| Field | Meaning |
|---|---|
| `name` | such as `monitor.mailer.tests.mail_send_runs_through_the_monitor` |
| `verdict` | see below |
| `trace` | the object ID of the one this run made. Null when it is missing |
| `approved` | the object ID of the expected one, or null |
| `approver`, `baseline` | who set it, and whether that was a `person` or `auto` |
| `diff` | the lines that differ, `-` expected and `+` found |
| `content` | the whole trace, when nobody has approved one yet |

| `verdict` | Means | Do |
|---|---|---|
| `unchanged` | the same behavior as approved | nothing |
| `unapproved` | a new trace | read `content`. Is this what you meant? |
| `changed` | the behavior differs | read `diff`. Repair it if you did not mean it. If you did, tell the person |
| `missing` | a baseline, and no such trace | put the test back, or tell the person it was removed on purpose |

`checks[]` has one entry for each `[[checks]]` command: `id`, `status`, `ok`, `command`, and
`output` when it failed.

*More: [Traces](traces.md), and [Review and approve](review-and-approve.md).*

## What the source was found to do

These come from reading the code, tests left out.

| Field | Each entry | Do |
|---|---|---|
| `effects_without_port` | `./src/mailer.rs:42 std::fs::read_to_string` | move it behind a port, into a binding, and call that from a transition |
| `effects_declared_outside` | `{"path": "src/host.rs", "reason": "...", "uses": 2}` | nothing. A person declared it |
| `crates.unclassified` | `{"crate": "ureq", "uses": ["./src/pricing.rs:5 ureq::get"]}` | use it in a binding only, or propose an [`[[effect_free]]`](configuration.md#effect_free) entry |
| `exemptions_outside_bindings` | `./src/host.rs:3 #[allow(clippy::disallowed_methods)]` | remove it. A binding carries its own |
| `outside_monitor` | `./src/main.rs:39` | call the transition. `velocity::outside_monitor` is for a test of a binding |
| `modules` | `violations`, `undeclared`, `unknown`, and `unused`, which fails nothing | use what the module already may, or move the code |
| `unlisted_reads` | `{"test": "mailroom", "at": "src/mailer.rs:112", "path": "letter.txt", ...}` | add the path to `inputs` of that `[[tests]]` entry |

The scan knows the common ways of reaching outside: files, network, processes, the clock, random
numbers, and environment variables or standard input read anywhere but in `main.rs`. It does
not know what a crate does, so it asks: one that is used outside a binding is in
`crates.unclassified` until somebody settles it. That fails the check once a person has accepted the
project with [`bootstrap`](commands.md#bootstrap), and is only said before. The other lists in `crates` are `effect_free`,
`only_in_bindings` and `not_named`.

## What is not covered

| Field | Meaning | Do |
|---|---|---|
| `transitions_without_policy` | actions the monitor will always refuse | write the [policy file](policy-files.md) |
| `transitions_without_evidence` | actions no test crosses | add a test |
| `tests_without_evidence` | groups that never reached a monitor | have the test call a transition, or remove the entry |
| `evidence_gap_diff` | how the last two lists moved since the previous check: `added`, `no_longer_listed`. Null on the first check | look at `added` |

## States and rules

| Field | Meaning |
|---|---|
| `invariants` | each rule by name, with `verdict`: `verified`, `violated`, or one that leaves it open: `bounded` when a depth limit cut it short, `vacuous` when the action the rule is about can never run. A broken one has `counterexample`, the steps that break it |
| `guards[]` | each group of components tied by [rules between them](rules-between-components.md). `stuck.verdict` is `violated` when they can reach a point nothing leads out of. `never_allowed` lists actions no reachable state allows. Both fail the check. `bounded` means there were more points than are walked: it fails nothing, and `next` says what stays open. |
| `contracts` | a hash of each component's states and moves |

Here is a trap, found by reading and not by running. Opening the gate waits for the task, and the
task waits for the gate:

```text
"guards": ["gate.open.v1 while Task in [Completed]", "task.verify.v1 while Gate in [Open]"],
"stuck": {
  "verdict": "violated",
...
  "counterexample": [{"from": "Task=Ready, Gate=Shut", "transition": "task.edit.v1", "to": "Task=Modified, Gate=Shut"}],
  "reason": "Task=Modified, Gate=Shut has no outgoing transition and is not terminal"
},
"never_allowed": ["gate.open.v1", "task.verify.v1"]
```

## What a person has accepted

| Field | Meaning | Do |
|---|---|---|
| `composition` | the object ID of the parts this run tested | |
| `needs` | each component, with the [ports](pieces.md) it needs and what is bound to each | |
| `composition_change` | how the parts differ from the accepted ones. What a component needs comes first, in words: `Pricing now needs files.in`. Until somebody accepts, only that, compared with the last check and said once | tell the person if you meant it |
| `outside_accepted` | whether anybody has accepted the `[[outside]]` list | |
| `outside_change` | `added`, `removed` or `changed`, one line for each place | put it back, or tell the person |
| `crates.effect_free_accepted` | whether anybody has accepted the `[[effect_free]]` list | |
| `crates.effect_free_change` | `added`, `removed` or `changed`, one line for each crate | put it back, or tell the person |
| `approval` | `mode` in effect; `requested` by `Velocity.toml`; `enabled_by`, the person who switched it on for this store; `approved`, baselines this check set; `held`, those it may not move; `unreviewed`, automatic ones no person has confirmed | tell the person what was set |

## Rules that changed

| Field | Meaning | Do |
|---|---|---|
| `rules_loosened` | lines gone from `clippy.toml` or `[[checks]]`, and what [switches the lists off](../docs/check.md#forbidding-them-with-clippy) from another file | put them back unless you were asked to remove them |
| `rules_accepted` | whether anybody has accepted the rules | |
| `checks_added` | commands new in `[[checks]]`. They ran | name them to the person |

Once somebody has accepted the project with [`bootstrap`](commands.md#bootstrap), `rules_loosened` is
said on every check until the rule is back or the change is accepted. Before that a line that is gone is
said once, and so is `checks_added`.

## Security

| Field | Meaning | Do |
|---|---|---|
| `security` | the last [`secure`](commands.md#secure) run: `revision`, `ok`, `complete`, `open` (findings), `stale`, which is true when dependencies, a policy or `[secure]` changed since, and `expiring_soon`, findings whose waiver ends within 7 days. Absent until it has run | run `secure` when it is stale |
| `secrets_in_traces` | where a value shaped like a credential was recorded: `test`, `trace`, `transition`, `side` (`in` or `out`), `rule`, and `shown`, which is not the value | put a plainly fake value in the test |

## History

| Field | Meaning |
|---|---|
| `revision`, `previous` | this check, and the one before it |
| `behavior_diff`, `behavioral_changes` | traces that differ from the **previous check**, approved or not, and how many. On a first check that is all of them |
| `checkpoint`, `last_good` | this source, and the last that passed. Null until somebody runs [`checkpoint`](commands.md#checkpoint) |
| `reason` | what you gave with `--reason` |
| `diagnosis` | what [`diagnose`](commands.md#diagnose) prints. Present when the run failed, when it was a recovery, and when a policy, the composition, a state contract or `Velocity.toml` changed since the previous check |
| `recovery` | what [`recover`](commands.md#recover) put back, when it ran this check |
| `metrics` | what it cost: `elapsed_ms`, `tests_ms` for each group, `phases_ms`. Its `failed` **does** count commands |

`approved` in a trace and `behavior_diff` answer different questions. The first compares with
what a person expects, the second with a few minutes ago.

## Diagnostics

Each has `code`, `severity` (`error` fails the run, `review` does not), `subject`, `evidence` and
`repair`, one sentence on what to do:

```text
{
  "code": "effects_without_port",
  "severity": "error",
  "subject": "./src/mailer.rs:42 std::fs::read_to_string",
  "evidence": "/effects_without_port/0",
  "repair": "Put the effect behind a port, in a binding, and call it from a transition. Declaring the place under [[outside]] is a person's decision."
}
```

| `code` | Severity | Found |
|---|---|---|
| `failed_test` | error | a test group failed |
| `failed_check` | error | a `[[checks]]` command failed |
| `missing_policy` | error | an action with no policy |
| `effects_without_port` | error | an effect with no port |
| `misplaced_exemption` | error | a clippy exemption in the wrong place |
| `invariant_unverified` | error | a rule is broken, or not settled |
| `guard_conflict` | error | rules between components leave a trap |
| `module_dependency`, `undeclared_module`, `unknown_module` | error | the code and `[[modules]]` disagree |
| `trace_drift` | review | a trace is changed or missing |
| `uncovered_transition` | review | no test crosses an action |
| `silent_test` | review | a group reached no monitor |
| `outside_monitor` | review | a port opened by hand |
| `outside_change` | review | `[[outside]]` is not what was accepted |
| `unclassified_crate` | review, then error once a list is accepted | a crate used outside a binding that nobody has classified |
| `effect_free_change` | review | `[[effect_free]]` is not what was accepted |
| `rules_loosened` | review | a rule is gone, or the lists are switched off |
| `secret_in_trace` | review | a value shaped like a credential |

Match on `code` in a script. The sentences may change.

## When there is no report

Some mistakes stop `check` before it has anything to report: a `Velocity.toml` that does not
parse, a program that does not build. It exits 1, records no revision, and prints three fields:

```text
{"error":"no package \"mailrom\" in this workspace; it has: mailroom, velocity, ...","next":["fix this, then run check again: ..."],"ok":false}
```

So look for `error` first. For a program that does not build it holds what the compiler said, with
the file and the line:

```text
`cargo test -p mailroom` failed (exit status: 101):
error[E0308]: mismatched types
  --> src/greeter.rs:88:22
...
```

A wrong command line gives the same three fields with exit code 2.

A `Velocity.toml` with only `[[checks]]` gives a short report: `ok`, `checks`, `diagnostics`,
`next` and `elapsed_ms`.

*More: [Checking](checking.md) for how a run is decided, and [Refusals](refusals.md) for the
messages behind `error`.*
