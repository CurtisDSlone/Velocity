# The check report, traces and history

`cargo velocity check --json` reads the composition, runs the tests whose inputs changed, reuses stored passes for the rest, compares each trace with the one a person approved, and prints one report. Exit code 0 means the run stands.

## Every field

| Field | Meaning | What you do |
|---|---|---|
| `ok` | The verdict. | Stop iterating only when this is `true`. |
| `next` | What to do, most pressing first. | Follow it. |
| `tests[].status` | `passed`, `failed` or `reused`. | For `failed`, read `tests[].output` and fix the code. |
| `tests[].changed_inputs` | Why a test ran again. | Confirm it matches what you edited. |
| `checks[].status` | A command from `[[checks]]` in `Velocity.toml`, usually clippy: `passed`, `failed` or `reused`. A failed one fails the check. | Read `checks[].output` and fix the code. Do not remove the entry or add `#[allow]` to get a pass. |
| `tests[].traces[].verdict` | `unchanged`, `unapproved`, `changed` or `missing`. | See below. |
| `tests[].traces[].diff` | The lines of behavior that changed. | This is the fact to reason from. |
| `tests[].traces[].content` | What an unapproved trace records, one decision per line. | Read it to confirm the behavior is what you meant, and summarise it for the person. |
| `composition_change` | Components, ports or bindings differ from the composition a person accepted. The tests still ran. Empty until a person has accepted one. | Undo it if unintended. If intended, continue and summarize the new wiring for review. |
| `transitions_without_policy` | Transitions no policy file governs. This fails the check. | Add the policy file to `velocity/policies/`. |
| `transitions_without_evidence` | Transitions no test crosses. | Write a test that calls each one. |
| `tests_without_evidence` | Tests that never reached a monitor. | Make the test call a transition. |
| `outside_monitor` | Places outside test code that open a port with no monitor, as `file:line`. | Do not add to it. Name them to the person. |
| `effects_without_port` | Places outside tests and bindings that use the file system, the network, a child process or the clock directly, as `file:line path`. | If you wrote one, put it behind a port and call it from a transition. Name the rest to the person. |
| `effects_declared_outside` | The same, for places a person declared deliberate under `[[outside]]` in `Velocity.toml`. | Nothing. Do not add a declaration yourself. |
| `exemptions_outside_bindings` | An `allow` that switches off `clippy.toml`'s lists outside a binding, as `file:line attribute`. This fails the check. | Remove the `allow` and put the effect behind a port. |
| `modules` | Present when `Velocity.toml` has `[[modules]]`. `violations`: a module names a module or crate its entry does not list. `undeclared`: a module with no entry. | Use what the module may already name, or move the code to a module that may. For a new module, add its entry from `cargo velocity modules`. Do not widen an existing entry unless asked; name it to the person. |
| `rules_loosened` | Lines `clippy.toml` or `[[checks]]` had at the last check and no longer has. | Put the line back unless you were asked to remove it. Name the change to the person either way. |
| `invariants` | Each `[[invariants]]` entry with its verdict and, when it fails, a counterexample. | Fix the contract or the guard the counterexample walks through. |
| `guards` | For each group of components joined by guards: whether a joint state is stuck, and guarded transitions nothing allows (`never_allowed`). Either fails the check. | Fix the guard or the contract. Do not remove a guard to get a pass. |
| `behavior_diff` | What changed in recorded behavior since the previous check. | Confirm it is the change you meant. |
| `review` | `clear` or `available`. `available` means this check has something for a person to read: behavior, policies, contracts or the composition changed since the previous check, a trace drifted from an approved one, or one of the lists above is not empty. It says nothing about `unapproved` traces: a run can be `clear` while every trace is still unapproved. | Name what is listed to the person. Read unapproved traces from `tests[].traces[].verdict`, whatever `review` says. |
| `diagnosis` | Present after a failed check: which inputs changed since the last good one. | See "A failed check" below. |

Each completed check publishes a feedback revision. `review: available` never fails a check. Strict full verification (`cargo velocity verify <store> --full`) still enforces accepted baselines.

### When there is no report

When `check` cannot get as far as running tests, there is nothing to report on: a policy file does not parse, the composition is not valid, a `[[tests]]` entry names something the composition lacks. With `--json` it prints `{"ok": false, "error": "...", "next": [...]}` and exits 1, with none of the other fields. The same text is on standard error. An error from the composition arrives as the output of a failed `velocity_composition` test; the cause is the `panicked at` line inside it.

### What counts as an input

A test group's inputs are every file in its package's directory, apart from build output and hidden directories, plus anything its entry lists under `inputs`. So an edit to a README in the package runs the tests again, and `changed_inputs` says which path changed. With nothing changed, the pass is `reused`.

### `[[tests]]` in `Velocity.toml`

```toml
[[tests]]
id = "mail"                      # names the group in the store: `cargo velocity show <store> mail`
transition = "mail.send.v1"      # a transition this group exercises
binding = "Mailer.mail.out"      # the binding it runs on, written <Component>.<port>
package = "mailroom"             # runs `cargo test -p mailroom`
```

`transition` and `binding` place the group in the dependency graph, and both must name things the composition declares. One entry covers every test in the package: transitions it does not name are still traced and counted as evidence. A new component therefore needs no change here. Removing or renaming the component an entry names does: point `transition` and `binding` at one that exists, or `check` stops with `test <id> names transition:<x>, which is not declared`.

A `Velocity.toml` with only `[[checks]]` is a gate: `check` runs the commands, prints the verdict, and its exit code is the verdict. Nothing is traced.

## Trace verdicts

- **`unchanged`**: behavior matches what a person approved. Nothing to do.
- **`changed`** or **`missing`**: behavior differs from what was approved. Read the diff. If you did not intend that exact difference, it is a regression: fix the code and check again. If intended, continue and summarize the difference for later review.
- **`unapproved`**: new behavior nobody has accepted yet. `check` still passes. Read each trace's `content` (or run `cargo velocity show <store> <test> [trace]`), check it against what you intended, and tell the person which traces are new and what they show.

## Reading a trace

```text
#2 task.verify.v1 on Task.notes.files [ReplayNotes Replay] capability=task.verify approval=none -> applied
    state Modified -> Verified
    in  {"passed":true}
    out null
#3 mail.send.v1 on Mailer.mail.out [FakeMail Fake] capability=mail.send approval=editor -> denied: Budget
    in  {"to":"reader3@example.test"}
```

The first line is the transition, the component and port, the binding that ran, the approval presented, and how it settled: `applied`, `denied: <reason>` or `rejected: <error>`. A `state` line follows every call on a stateful component: a call that was refused or rejected shows the same state twice. `in` is the input it was given and `out` is what an applied one returned, as JSON. A value over 200 characters is cut and followed by its hash, so a change past the cut still shows. A transition whose values are secret gets `trace: hashes` in its policy entry (beside `capabilities`), and its trace shows hashes only. A changed value is one changed line in a diff.

## History

- `cargo velocity log <store>` lists every ref and what it holds.
- `cargo velocity log <store> <ref>` lists the values that ref has held, newest first, named `<ref>~0`, `<ref>~1` and so on.
- `cargo velocity diff <store> <revision> <revision>` shows what changed between two of them, with traces written out. For example `cargo velocity diff .velocity-store verification/mail~1 verification/mail` shows what your last change did to the behavior of the `mail` tests.

Reading history is yours to do. `cargo velocity rollback` moves a ref back and is a person's decision, like `approve`: it refuses to run without a terminal.

## A failed check

Inspect `diagnosis` in the report or run `cargo velocity diagnose <store> --json`. Preview `cargo velocity recover <store> --json`. Apply a justified candidate with `--from=<failed-revision> --path=<source-file> --apply` and read the new check. A candidate identifies a correlation, not a cause. Preserve unrelated edits and never relax an obligation to clear a failure. For an intentional change to requirements, record the rationale with `check --reason="..." --json`.

For source recovery, `cargo velocity checkpoint --json` enables snapshots of eligible files under the cargo workspace or application root in this store. Inspect `cargo velocity history <store> --json` and `cargo velocity last-good <store> --json`. Preview `cargo velocity restore <store> <revision> --path=<file>` before using `--apply` on the paths you mean. Preserve unrelated work and rerun check. Never restore a policy to bypass a failure.

## What the loop costs

`cargo velocity metrics <store> [--json]` reports, for each check, how long it took and how many tests ran or were reused, and over the history the median check time when tests ran and when all were reused, the reuse rate, and how many failing checks and how many seconds each repair took. Each check lists where its time went in `phases_ms`: `composition` (reading the composition, which builds the test binary when its sources changed), `metadata` (asking cargo for the workspace), `inputs` (hashing sources), `tests` (split into `tests_build` and `tests_run` under `--json`), `traces`, and smaller ones. `uncovered` is time no phase accounts for. Use it to compare before and after a change to how you work.

## More than one application in a workspace

From a workspace root, point at an application with `--config=<path>/Velocity.toml`. Its store defaults to `.velocity-store` beside that file, so applications do not collide. `--store=<dir>` puts it elsewhere.
