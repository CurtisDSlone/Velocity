# The report

*`cargo velocity report <store>` writes one HTML page that shows what a store records, for a
person who did not run anything. For the store's model see [store.md](store.md); for the
commands that read one ref at a time see [check.md](check.md#history-and-metrics).*

```text
cargo velocity report <store> [--out=<file>] [--config=<Velocity.toml>] [--limit=<n>] [--stamp] [--json]
```

```text
cargo velocity report .velocity-store                         # writes velocity-report.html here
cargo velocity report .velocity-store --config=Velocity.toml  # also reads the policy files
cargo velocity report workspace/.session/state/store --out=ledger.html
cargo velocity report .velocity-store --json                  # the same model, as JSON
```

## What it is and is not

- **It only reads.** It writes nothing to the store, moves no ref, takes no lock and needs no
  terminal. It is safe to run while a check runs, and an agent may run it.
- **It decides nothing.** It is not `approve`. A page that shows a changed trace has accepted
  nothing, and it exits 0 whether the latest check passed or failed.
- **It is as sensitive as the store.** The page repeats the inputs and outputs the store
  records. Send it only where you would send the store. It never shows more than the store
  does: a value a trace keeps as a hash stays a hash, and in a ledger the output of a
  transition whose policy says `trace: hashes`, and the text of its errors, are shown as their
  hashes although the ledger holds them.
- **It is one file that fetches nothing.** Style, drawings and a few lines of script are
  inside it. There is no font, image, stylesheet or script from anywhere else, and every link
  stays on the page. With scripts off it reads the same: the script only adds two buttons
  that open or close every fold, opens the folds for printing, and sorts a table when a
  column heading is pressed.
- **The same store gives the same bytes.** Nothing depends on the clock, the machine or the
  order a directory lists its files in, so two reports can be compared with `diff` and a
  test can compare one. `--stamp` writes the time it was generated, which is the one thing
  that makes two reports of one store differ.

## Where it is written

`--out=<file>` names the file. Without it the page is `velocity-report.html` in the current
directory.

- A file inside the store is refused: a report is written beside a store, never into it.
- An existing file is replaced only when it is an earlier report, which is known by its first
  line. Any other existing file is refused and left as it was.
- `--json` prints the model to standard output and writes no file. `--json` with `--out` is
  refused.

A wrong command line, or a store that is not there, exits 2 with the usage, as every command
does. Anything else it will not do exits 1 with the reason. The command never creates a store.

## Two kinds of store

A store is read for what it holds, not for what made it.

- A **check store** is what `cargo velocity check` keeps beside `Velocity.toml`: check
  revisions (`feedback/latest` and its parents), each test's latest result
  (`verification/<test>`), the traces of those results, and baselines
  (`approved-trace/<test>/<trace>`).
- A **runtime ledger** is what an application's monitor writes as it runs: the chain of
  transitions from `monitor-head`, the state at `state-head` and the policies at
  `active-policy`.

The summary at the top says which it found. A store may be both.

| Section | From a check store | From a runtime ledger |
|---|---|---|
| Policy board | policy name and hash for each transition; outcome counts and the tests that cross it, from the traces of each test's latest result. **Not the terms** (capability, required approval, limit, trace mode) unless `--config` is given, and never a budget used | the terms, from the policy object; the budget used, from the state; outcome counts over every record. **No tests**, so nothing is marked as lacking evidence |
| Behavior history | every revision, what each changed for each test, each baseline and every time it was set | **nothing**: a ledger has no tests, traces by test, baselines or revisions |
| State graphs | edges travelled by the traces of each test's latest result. **No current state** | edges travelled by the records, and the state each component is in now |
| Composition map | components, ports, bindings, calls counted from traces, whether it is accepted and when, the accepted `[[outside]]` places | the same, with calls counted from records; usually no acceptance and no `[[outside]]`, since `bootstrap` records those |
| Traces | by test, then by trace, with inputs and outputs as the trace has them | the records in order, 25 to a fold. **Inputs are hashes**: a ledger keeps no input |

Neither kind records **who** accepted a composition: the ref and its time are there and no
name is. The last section of the page lists everything a section wanted and the store did not
hold.

`--config=<Velocity.toml>` reads that file and the policy files it names, and builds nothing.
With it a check store's board has each policy's terms, a row whose file no longer has the hash
the latest check recorded is marked, and the declared `[[outside]]` places are listed beside
the accepted ones.

## The sections

**Summary.** The store as it was named, its kind, the composition and its policy hash, the
latest check with its verdict, the approval mode the latest check ran under and who turned
automatic approval on or off, the ledger's head, and counts.

**Policy board.** One row for each transition any part of the store names. A row is marked,
with a tag that says why, when the transition has `no policy`, has `no evidence` (no test's
trace crosses it, or the latest check listed it as without evidence), or its `policy file
differs from the one checked`. A limit counts requests in one ledger, which is one run; there
is no other window.

**Behavior history.** First each change to what the components need, such as `Pricing now needs
files.in`, with the check that brought it. Then the check revisions, oldest first and numbered
from 1. Then, for each
test: what each revision changed (`first recorded`, a trace `added`, `changed` or `missing`,
the result `failed` or `passed again`, the `test gone`), with the changed lines of a changed
trace folded beneath it; and each baseline with whether the latest trace matches it and every
time it was set: approved by a named person, set automatically by a passing check (`auto`),
retired, or rolled back to an earlier value. Refs that went back to a value they held before
are listed last.

**State graphs.** Each component with a state contract, drawn with its states in columns by
distance from the initial one. An edge a recorded, applied transition travelled is a heavy
solid line whose label ends with the count; one never travelled is a thin dashed line
labelled `never`. Initial, terminal and unreachable states say so beneath their box, and in a
ledger the current state has a double border and the word `CURRENT`. A table of every edge is
folded beneath each drawing and is the exact reading where a dense graph is crowded.

**Composition map.** What each component needs, one line for each, as `check` prints it. When the
latest check ran with other needs than a person accepted, those lines come first, and stand in the
summary too. Then each component, the ports it requires, what is bound to each with its
crate, version and mode, and the calls recorded through it by outcome. An unbound port is
marked. Guards and the `[[outside]]` places follow.

**Traces.** Each transition in order with the binding that ran, the approval presented, the
outcome, the state change, and the input and output as recorded. A row that did not settle as
`applied` is marked and its outcome is in capitals. Everything is folded until opened.

**SSDF evidence.** Only when `cargo velocity secure` has run on the store. The last run with
its verdict, whether it was complete and whether `[secure]` was accepted; each practice of
NIST SP 800-218 with the tasks the run gave evidence for, those it did not, and the practices
that are an organisation's and that no tool shows; the scanners with what did not run and
why; the findings, most severe first; each waiver with its state and every value it held;
what tools were told to ignore; and the earlier runs. A policy row and a composition row say
how many findings concern them, open and waived, and link here. Waiver states are told as of
the last time the store recorded a run or a waiver, not the clock, so the page stays the same
for the same store. The section reports evidence. It gives no score and does not say the
project follows the framework. See [secure.md](secure.md).

**Left out and not held.** What was cut to bound the page, and what the store does not hold.

No information is carried by color alone: a marked row has a tag or a word in capitals, and an
edge differs by its line and its label. The page follows the system's light or dark setting.

## What is left out

`--limit=<n>` (default 200) is the most entries of one sequence that go on the page:

- ledger records: the newest `n` are listed, and all are counted in the tables;
- transitions of one trace: the first `n`;
- check revisions: the newest `n`, with the changes they brought.

A recorded value is shown up to 2,000 characters, a trace that is not a monitor's up to
20,000, and a diff up to 120 lines. Chains are followed back 50,000 steps for the counts.

Whatever is cut is marked with the word *Cut* and a count at the place it would have been,
and listed again in the last section and in the model's `cuts`. Nothing is dropped silently.

## The model

`--json` prints the model the page is drawn from, and the page uses nothing else. It is the
`Report` struct in `crates/cargo-velocity/src/report.rs`, where every field is documented.
`model` is its version, now `1`: it goes up when a field is renamed, removed or changes
meaning, and stays when one is only added.

| Field | Holds |
|---|---|
| `header` | `store`, `kind` (`check`, `ledger`, `check and ledger`, `neither`), `application`, `composition`, `policy_hash`, `latest` (`revision`, `number`, `passed`, `at`, `review`), `approval` (`mode`, `enabled`, `by`, `at`), `ledger` (`sequence`, `state_version`, `chain_head`), `counts`, `config`, `generated` |
| `policies[]` | `transition`, `component`, `read`, `policy`, `policy_hash`, `terms` (`ledger`, `config`, `none`), `capability`, `required_approval`, `conditions`, `limit`, `used`, `trace`, `applied`, `denied`, `rejected`, `unknown`, `tests`, `flags` |
| `history.revisions[]` | `id`, `number`, `at`, `passed`, `review`, `objective`, `reason`, `recovery`, `approval_mode`, `composition`, `ran`, `reused`, `failed`, `without_evidence`, `changes` |
| `history.tests[]` | `test`, `transition`, `binding`, `passed`, `changes[]` (`revision`, `what`, `trace`, `from`, `to`, `diff`, `diff_cut`), `baselines[]` (`trace`, `state`, `log[]` of `at`, `approver`, `automatic`, `retired`, `trace`, `check`, `rollback`) |
| `history.returns[]` | `reference`, `at`, `to` |
| `graphs[]` | `component`, `states`, `initial`, `terminal`, `current`, `edges[]` (`transition`, `from`, `to`, `travelled`), `unreachable`, `dead_ends`, `cannot_finish` |
| `composition` | `application`, `id`, `acceptance`, `accepted`, `accepted_at`, `components[]` (`id`, `stateful`, `transitions`, `ports[]` with the binding and the four counts), `guards`, `outside_accepted`, `outside_declared` |
| `tests[]` | `test`, `passed`, `result`, `traces[]` (`name`, `id`, `kind`, `baseline`, `steps[]`, `steps_cut`, `text`) |
| `ledger` | `records`, `shown[]` (steps, oldest first), `cut`, `carried[]`, `states` |
| `security` | absent until a gate has run. `run` (`revision`, `at`, `ok`, `complete`, `accepted`, `stale`, `ssdf`, `fail_on`, `check`, `as_of`), `secure_change`, `accepted_tools`, `scanners[]`, `findings[]`, `waivers[]` (the waiver, its `state`, `history[]`), `practices[]`, `dependencies`, `tool_suppressed`, `evidence`, `runs[]`, `runs_total`. The run's own types are in `velocity_core::security` |
| `findings` on a `policies[]` row, a component and a port | the ids of the findings that concern it; absent when none |
| `cuts[]`, `missing[]` | sentences: what was left off the page, and what the store does not hold |

A step is `sequence`, `at`, `transition`, `component`, `port`, `implementation`, `mode`,
`capability`, `approval`, `outcome` (`applied`, `denied`, `rejected`, `unknown`,
`interrupted`, `unread`),
`detail`, `from`, `to`, `input`, `output` and `other`. A value is `text`, `hashed` and `cut`.
An interrupted call counts as `unknown` where outcomes are counted: of neither is it known whether the
effect happened. Times are seconds since the Unix epoch. Lists are in a fixed order.

## Limits

- Counts and travelled edges in a check store come from the traces of each test's **latest**
  result, read back from the outline a monitor writes. A line the reader does not know is
  shown as it is and counted nowhere.
- A trace that is not a monitor's, such as a UI trace, is shown as its text and contributes
  no counts.
- The drawing places states on a grid and bends edges to keep them apart. A contract with
  many edges between few states is crowded; the table beneath it is exact.
- The page is static. A store that changes needs the command run again.
