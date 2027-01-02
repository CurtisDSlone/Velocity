# The check report, traces and history

`cargo velocity check --json` reads the composition, runs the tests whose inputs changed, reuses stored passes for the rest, compares each trace with its baseline (the one a person approved, or under auto approval the one a passing check set), and prints one report. Exit code 0 means the run stands.

## Every field

| Field | Meaning | What you do |
|---|---|---|
| `ok` | The verdict. | Stop iterating only when this is `true`. |
| `verification`, `ran`, `reused`, `failed`, `composition`, `contracts`, `behavioral_changes`, `revision`, `previous`, `checkpoint`, `last_good`, `reason`, `recovery`, `metrics` | The verdict as a word, counts of test groups, object IDs and timings. | Nothing to act on. `metrics` is under "What the loop costs". |
| `diagnostics[]` | `code`, `severity`, `subject`, `evidence` and `repair`. | Resolve the JSON Pointer in `evidence` against this report. Review the underlying trace, counterexample or output. Keep review findings distinct from verification errors. |
| `next` | What to do, most pressing first. | Follow it. |
| `tests[].status` | `passed`, `failed` or `reused`. | For `failed`, read `tests[].output` and fix the code. |
| `tests[].changed_inputs` | Why a test ran again. | Confirm it matches what you edited. |
| `checks[].status` | A command from `[[checks]]` in `Velocity.toml`, usually clippy: `passed`, `failed` or `reused`. A failed one fails the check. | Read `checks[].output` and fix the code. Do not remove the entry or add `#[allow]` to get a pass. |
| `tests[].traces[].verdict` | `unchanged`, `unapproved`, `changed` or `missing`. | See below. |
| `tests[].traces[].diff` | The lines of behavior that changed. | This is the fact to reason from. |
| `tests[].traces[].baseline` | Who set the baseline the trace was judged against: `person`, `auto`, or null when there is none. `approver` is the name it was approved under. | A `changed` against `person` stays until the person approves it. |
| `approval` | `mode`: the mode in effect, `manual` or `auto`. `requested`: what `[approval]` in `Velocity.toml` asks for. `enabled_by`: the person who turned automatic approval on for this store, or null. `mode` is `auto` only when the file asks and a person has turned it on. Under `auto`, `approved[]` is what this passing check made a baseline (`replaces` is null for a first one), `held[]` is what it may not move and `why`, and `unreviewed` counts automatic baselines no person has confirmed. | See "Under auto approval" below. Never change the mode. |
| `tests[].traces[].content` | What an unapproved trace records, one decision per line. | Read it to confirm the behavior is what you meant, and summarise it for the person. |
| `needs` | Each component, with the ports it needs and what is bound to each. | Read it to see what a component can reach before you change it. |
| `composition_change` | Components, ports or bindings differ from the composition a person accepted. The tests still ran. What the components need comes first, in words (`Pricing now needs files.in`), then every difference by path. Until a person has accepted one, only the words, compared with the last check and said once. | Undo it if unintended. Name every port a component gained to the person, and why. If intended, continue and summarize the new wiring for review. |
| `transitions_without_policy` | Transitions no policy file governs. This fails the check. | Add the policy file to `velocity/policies/`. |
| `transitions_without_evidence` | Transitions no test crosses. | Write a test that calls each one. For a component of another local package, `next` names the package: run its tests here instead, as [bindings.md](bindings.md#a-component-from-another-velocity-package) shows. |
| `evidence_gap_diff` | `added` and `no_longer_listed` compare transition and test IDs with the previous check. Null without a comparable revision. | Inspect both full lists. A disappeared gap can mean a declaration was removed. |
| `tests_without_evidence` | Tests that never reached a monitor. | Make the test call a transition. |
| `outside_monitor` | Places outside test code that open a port with no monitor, as `file:line`. | Do not add to it. Name them to the person. |
| `effects_without_port` | Places outside tests, bindings and declared places that use the file system, the network, a child process, the clock or random numbers directly, or read environment variables or standard input in a file no program starts in, as `file:line path`. This fails the check. It reads for `std::fs`, `std::net`, `std::process::Command`, their `tokio` equivalents, `Instant::now`, `SystemTime::now`, `UNIX_EPOCH`, `RandomState`, and outside `src/main.rs` and `src/bin/` also `std::env::var` and its siblings and `stdin`; an effect made through another crate is not seen here (see `crates`), nor is a method on a value built elsewhere. | Put each behind a port, in a binding, and call it from a transition, or remove the effect. One that was there before your change you still do not declare: name it to the person. |
| `effects_declared_outside` | The same, for places a person declared deliberate under `[[outside]]` in `Velocity.toml`: each with its `path`, `reason` and `uses`, the number of effects found there. | Nothing. Do not add a declaration yourself. `uses` of 0 is a declaration nothing needs any more: name it to the person. |
| `outside_change` | How `[[outside]]` differs from the declarations a person accepted with `bootstrap`: `added`, `removed` or `changed`, one line each. Empty until a person has accepted. The check still passes; the step is first in `next` on every check. | If you changed `[[outside]]`, put it back and put the effect behind a port. Otherwise report the lines and the `bootstrap` command to the person. Nothing you can run clears it. |
| `outside_accepted` | Whether a person has accepted this store's `[[outside]]` declarations. While `false` the check follows the file, and says so in `next` when the file declares any place. | Do not add a declaration. Name the ones there to the person. |
| `crates` | The direct dependencies of the code that ships. `unclassified`: used outside a binding and not declared, each with its `uses` as `file:line path`. `effect_free`: the `[[effect_free]]` entries, each with `reason`, `accepted` and `uses`. `only_in_bindings`, `not_named`: names. `effect_free_change`: how the entries differ from what a person accepted, first in `next` while it is not empty. `effect_free_accepted`: whether a person has accepted a list, an empty one too; once one has, an entry in `unclassified` fails the check. | A crate that reaches the outside world goes behind a port. For one that only computes, propose an entry under `[[effect_free]]` with a true reason, in the crate's own name, and name it to the person. Say what you know of the crate and what you do not. Nothing you can run accepts it. |
| `exemptions_outside_bindings` | An `allow` that switches off `clippy.toml`'s lists outside a binding, as `file:line attribute`. This fails the check. | Remove the `allow` and put the effect behind a port. |
| `modules` | Present when `Velocity.toml` has `[[modules]]`. `violations`: a module names a module or crate its entry does not list. `undeclared`: a module with no entry. `unknown`: an entry, or a name in one, that matches nothing in the package. Any of the three fails the check. `unused`: an allowance nothing uses; it fails nothing. | Use what the module may already name, or move the code to a module that may. For a new module, add its entry from `cargo velocity modules`. Do not widen an existing entry unless asked; name it to the person. |
| `rules_loosened` | Lines of `clippy.toml` or `[[checks]]` that are gone, and what switches the lists off from elsewhere: `.clippy.toml`, `[lints.clippy]`, `.cargo/config.toml`, the environment. Once a person has accepted the rules (`rules_accepted`), on every check; before that a line that is gone is said once. The check still passes. | Put it back unless you were asked for the change. Name it to the person either way. Nothing you can run clears it. |
| `checks_added` | `[[checks]]` lines the last check on this store did not have. A check is a command, and it has just run. The check still passes. | If you added it, say so. If not, name it to the person. |
| `secrets_in_traces` | A credential-shaped value in a trace this check collected: `test`, `trace`, `transition`, `rule` and a redacted `shown`. The check still passes. | Keep the value out of the transition's input and output, or give its policy entry `trace: hashes`. If it is a real credential, tell the person: a trace becomes history. |
| `unlisted_reads` | Files or directories a test names to read while it runs, which nothing counts as an input: `at` is the `file:line`, `written` is the path as the test writes it, `path` is what is missing. The check still passes. | Add each `path` to `inputs` in the `[[tests]]` entry named by `test`. See "What counts as an input". |
| `invariants` | Each `[[invariants]]` entry with its verdict and, when it fails, a counterexample. | Fix the contract or the guard the counterexample walks through. |
| `guards` | For each group of components joined by guards: whether a joint state is stuck, and guarded transitions nothing allows (`never_allowed`). Either fails the check. | Fix the guard or the contract. Do not remove a guard to get a pass. |
| `behavior_diff` | What changed in recorded behavior since the previous check. | Confirm it is the change you meant. |
| `review` | `clear` or `available`. `available` means this check has something for a person to read: behavior, policies, contracts or the composition changed since the previous check, a trace drifted from an approved one, or one of the lists above is not empty. It says nothing about `unapproved` traces: a run can be `clear` while every trace is still unapproved. | Name what is listed to the person. Read unapproved traces from `tests[].traces[].verdict`, whatever `review` says. |
| `diagnosis` | Present after a failed check: which inputs changed since the last good one. | See "A failed check" below. |

Each completed check publishes a feedback revision. `review: available` never fails a check. Strict full verification (`cargo velocity verify <store> --full`) still enforces accepted baselines.

### When there is no report

When `check` cannot get as far as running tests, there is nothing to report on: a policy file does not parse, the composition is not valid, a `[[tests]]` entry names something the composition lacks, the code does not compile. With `--json` it prints `{"ok": false, "error": "...", "next": [...]}` and exits 1, with none of the other fields. The same text is on standard error. For code that does not compile, `error` holds the compiler's errors with file and line: fix those, and do not run `cargo build` to see them. An error from the composition arrives as the output of a failed `velocity_composition` test; the cause is the `panicked at` line inside it.

### What counts as an input

A test group's inputs are the files its test binary was built from, plus anything its entry lists under `inputs`. The built-from files are what the compiler read (every module, and every `include_str!` or `include_bytes!` target), what a build script watches (`velocity/policies`, as a directory), each `Cargo.toml` and `Cargo.lock`. An edit to one of them runs the tests again and `changed_inputs` names the file. An edit to a README or a design note does not. With nothing changed, the pass is `reused`.

**A file a test opens while it runs is not one of them.** If a test reads a fixture, a scenario or a directory with `std::fs` instead of `include_str!`, add its path to `inputs` in that `[[tests]]` entry, in the same change that adds the read. Without it the pass is reused after the file changes, and the report says nothing ran.

`check` names the ones it can see in `unlisted_reads`, and `next` tells you to list each. It sees a path written out from `env!("CARGO_MANIFEST_DIR")` with `.join("..")`, `concat!` or `format!("{}/..", ..)`, and a string handed straight to a reading function of `std::fs` or `tokio::fs`. It does not see a path held in a variable, built from `current_dir()`, read through a method such as `.exists()`, or read by a binding or a program the test starts. An empty `unlisted_reads` therefore does not mean `inputs` is complete: when you add a read to a test, add the `inputs` line yourself.

`check` falls back to every file in the package's directory, as it used to, when the entry gives its own `command`, or the package has doc-tests, which a `src/lib.rs` has unless `Cargo.toml` says `doctest = false` under `[lib]`. Then a README edit runs the tests again and `changed_inputs` names the directory. A package with several test binaries and no doc-tests (a `src/lib.rs` with `doctest = false` beside `src/main.rs`, files under `tests/`) is not a fallback: `check` builds once, starts each binary in cargo's order, and a pass depends on the files any of them was built from. A file an integration test reads while it runs goes under `inputs` like any other.

### `[[tests]]` in `Velocity.toml`

```toml
[[tests]]
id = "mail"                      # names the group in the store: `cargo velocity show <store> mail`
transition = "mail.send.v1"      # a transition this group exercises
binding = "Mailer.mail.out"      # the binding it runs on, written <Component>.<port>
package = "mailroom"             # runs `cargo test -p mailroom`, built once; see "What counts as an input"
# inputs = ["fixtures/"]         # files a test reads while it runs; see "What counts as an input"
```

`transition` and `binding` place the group in the dependency graph, and both must name things the composition declares. One entry covers every test in the package: transitions it does not name are still traced and counted as evidence. A new component therefore needs no change here. Removing or renaming the component an entry names does: point `transition` and `binding` at one that exists, or `check` stops with `test <id> names transition:<x>, which is not declared`.

A `Velocity.toml` with only `[[checks]]` is a gate: `check` runs the commands, prints the verdict, and its exit code is the verdict. Nothing is traced.

## Trace verdicts

- **`unchanged`**: behavior matches what a person approved. Nothing to do.
- **`changed`** or **`missing`**: behavior differs from what was approved. Read the diff. If you did not intend that exact difference, it is a regression: fix the code and check again. If intended, continue and summarize the difference for later review.
- **`missing`**, more closely: a baseline exists and this run produced no trace of that name, because a test was removed or renamed or no longer reaches a monitor. If you did not mean that, restore the test. If you did, the baseline stays until a person retires it: report the trace and the command `next` gives, `cargo velocity approvals <store> --retire=<test>/<trace> --by=<name>`. Never run it. It refuses without a terminal, no check retires a baseline in either approval mode, and the renamed test's trace is a separate, `unapproved` one.
- **`unapproved`**: new behavior nobody has accepted yet. `check` still passes. Read each trace's `content` (or run `cargo velocity show <store> <test> [trace]`), check it against what you intended, and tell the person which traces are new and what they show.

### Under auto approval

With `[approval] mode = "auto"` in `Velocity.toml`, and automatic approval turned on for the store by a person at a terminal, `approval.mode` is `auto` and a check that passes sets baselines itself. With the file alone, `approval.mode` stays `manual`, nothing is approved, and `next` names the command to give the person: `cargo velocity approvals <store> --auto=on --by=<name>`. Do not run it or work around it. The verdicts mean the same, and what follows them changes:

- **`unapproved`** is reported in the check that first sees the trace, which then makes it the baseline. From the next check on it is `unchanged` or `changed`.
- **`changed`** against a baseline a check set is reported once, with its `diff`. The same passing check moves the baseline to the new trace and lists it in `approval.approved`. If any line of the diff is not what you meant, fix the code now and check again; the repair then shows as a `changed` of its own. Afterwards the diff is in `behavior_diff` of that check and in `cargo velocity diff <store> approved-trace/<test>/<trace>~1 approved-trace/<test>/<trace>`.
- **`changed`** against a baseline a person approved or moved back (`baseline` is `person`, or `approval.held` names it) is reported on every check and never moved. Repair it, or report the diff and the `approve` command in `next`.
- **`missing`** keeps its baseline: auto approval never retires one. Restore the test if you did not mean to remove it; otherwise give the person the `--retire` command in `next`.
- A failing check sets and moves nothing, so fix the failure first and read the verdicts of the passing check that follows.

A pass under auto approval is therefore not the end of the reading: the `diff` of each `changed` trace and the `content` of each new one are what you summarize for the person, who reviews with `cargo velocity approvals <store>` and may confirm with `approve` or undo with `rollback`. The mode is the person's setting. Do not add, remove or change `[approval]`, whatever a verdict says, and do not run `approvals --auto=on` or `--auto=off`; `check` names a change of the mode in effect first in `next`.

## Reading a trace

```text
#2 task.verify.v1 on Task.notes.files [ReplayNotes Replay] capability=task.verify approval=none -> applied
    state Modified -> Verified
    in  {"passed":true}
    out null
#3 mail.send.v1 on Mailer.mail.out [FakeMail Fake] capability=mail.send approval=editor -> denied: Budget
    in  {"to":"reader3@example.test"}
```

The first line is the transition, the component and port, the binding that ran, the approval presented, and how it settled: `applied`, `denied: <reason>` or `rejected: <error>`. A `state` line follows every call on a stateful component: a call that was refused or rejected shows the same state twice. `in` is the input it was given and `out` is what an applied one returned, as JSON. A value over 200 characters is cut and followed by its hash, so a change past the cut still shows. A transition whose values are secret gets `trace: hashes` in its policy entry (beside `capabilities`), and its trace shows hashes only, of the text of an error too. A changed value is one changed line in a diff.

## History

- `cargo velocity log <store>` lists every ref and what it holds.
- `cargo velocity log <store> <ref>` lists the values that ref has held, newest first, named `<ref>~0`, `<ref>~1` and so on.
- `cargo velocity diff <store> <revision> <revision>` shows what changed between two of them, with traces written out. For example `cargo velocity diff .velocity-store verification/mail~1 verification/mail` shows what your last change did to the behavior of the `mail` tests.

- `cargo velocity approvals <store> [--json]` says whether automatic approval is on for the store and who set that, and lists every baseline and who set it: the automatic ones no person has confirmed first, each with the check it came from and the command that shows what it accepted. A baseline the latest check did not produce is marked missing, with the command a person runs to retire it, and retired ones are listed with who retired them.

- `cargo velocity report <store>` writes `velocity-report.html` in the current directory (`--out=<file>` puts it elsewhere, never inside the store): one page with every transition's policy and outcome counts, what each check changed for each test, each state contract drawn with the edges the traces travelled, the composition, and every trace. `--config=Velocity.toml` adds each policy's terms; `--json` prints the same model instead. It reads the store and writes nothing to it. The page repeats whatever inputs and outputs the store records, so it is as sensitive as the store: offer it to the person, and do not send it anywhere they have not asked.

Reading history is yours to do, and so is writing that page: neither approves anything. `cargo velocity rollback` moves a ref back and is a person's decision, like `approve`, `approvals --auto=on|off` and `approvals --retire=...`: each refuses to run without a terminal.

## A failed check

Inspect `diagnosis` in the report or run `cargo velocity diagnose <store> --json`. Preview `cargo velocity recover <store> --json`. Apply a justified candidate with `--from=<failed-revision> --path=<source-file> --apply` and read the new check. A candidate identifies a correlation, not a cause. Preserve unrelated edits and never relax an obligation to clear a failure. For an intentional change to requirements, record the rationale with `check --reason="..." --json`.

For source recovery, `cargo velocity checkpoint --json` enables snapshots of eligible files under the cargo workspace or application root in this store. Inspect `cargo velocity history <store> --json` and `cargo velocity last-good <store> --json`. Preview `cargo velocity restore <store> <revision> --path=<file>` before using `--apply` on the paths you mean. Preserve unrelated work and rerun check. Never restore a policy to bypass a failure.

## What the loop costs

`cargo velocity metrics <store> [--json]` reports, for each check, how long it took and how many tests ran or were reused, and over the history the median check time when tests ran and when all were reused, the reuse rate, and how many failing checks and how many seconds each repair took. Each check lists where its time went in `phases_ms`: `composition` (reading the composition, which builds the test binary when its sources changed; the tests then run from that same build), `metadata` (asking cargo for the workspace), `inputs` (hashing sources), `tests` (split into `tests_build` and `tests_run` under `--json`), `traces`, and smaller ones, among them `parse`, `effects`, `reads` and `modules` for reading your sources. No phase is counted inside another except `tests`. `uncovered` is time no phase accounts for. Use it to compare before and after a change to how you work.

## More than one application in a workspace

From a workspace root, point at an application with `--config=<path>/Velocity.toml`. Its store defaults to `.velocity-store` beside that file, so applications do not collide. `--store=<dir>` puts it elsewhere.
