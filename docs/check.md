# The check loop and `cargo velocity`

One command is the whole feedback loop:

```text
cargo velocity check --json
```

It reads the composition, runs the tests whose inputs changed, reuses stored passes for the
rest, compares each trace with its baseline (the one a person approved, or under
[automatic approval](#automatic-approval) the one a passing check set), and prints one report.
From a workspace root, point at an application with `--config=<path>/Velocity.toml`.

This page is the contract of the command for someone changing `cargo-velocity`. A person using
it starts at the guide's [Checking](../guide/checking.md).

| Section | What it covers |
|---|---|
| [What one check does](#what-one-check-does) | the order of the work |
| [Inspect the application](#inspect-the-application) | `describe`, `dependencies`, `impact` |
| [Plan verification](#plan-verification) | Preview execution and reuse |
| [The report](#the-report) | every field `check --json` prints, and every [diagnostic code](#diagnostic-codes) |
| [Which tests run](#which-tests-run) | inputs, reuse and the two caches |
| [Effects with no port](#effects-with-no-port) | what the source scan fails the check for, declaring a place deliberate, and who accepts a declaration |
| [Traces and approval](#traces-and-approval) | what a trace is, how a person accepts one, and [automatic approval](#automatic-approval) |
| [The composition](#the-composition) | following it, and accepting a baseline |
| [History and metrics](#history-and-metrics) | `log`, `diff`, `rollback`, `metrics` |
| [Scaffolding](#scaffolding) | `new`, `add component`, `add transition` |
| [Velocity.toml](#velocitytoml) | every table the file can hold |
| [Commands](#commands) | the full list |

## What one check does

```mermaid
flowchart TD
  start["check the command line, read Velocity.toml, open or create the store"]
  start --> bg["start the [[checks]] commands in the background"]
  start --> comp["read the composition: from the cache, or build the test binary and ask it"]
  comp --> key["for each test group, work out its key"]
  key -->|"a stored pass has this key"| reuse["reuse its result and traces"]
  key -->|"no such pass"| run["run the test binary, where each monitor writes a trace"]
  run --> compare["compare each trace with its baseline"]
  reuse --> compare
  compare --> scan["evaluate invariants and guards, and scan the source for effects, reads and modules"]
  bg --> collect["collect the [[checks]] results"]
  scan --> collect
  collect --> record["record a revision at feedback/latest"]
  record --> auto["under automatic approval, and when the run passed, set or move baselines"]
  auto --> report["print the report and exit 0 or 1"]
```

The boxes say what depends on what. Some of the scans start earlier than drawn.

## Inspect the application

Run these from the application root or add `--config=<path>/Velocity.toml`.
The queries load the current composition, including any configured composition command,
and policy declarations. They do not run the verification suite or update the store.
Use a trusted project. Output is JSON, compact with `--json`.

```sh
cargo velocity describe --json
cargo velocity describe component Mailer --json
cargo velocity describe transition mail.send.v1 --json
cargo velocity dependencies test:examples --json
cargo velocity impact component:Mailer --json
```

- `describe` lists the composition and available node IDs. A focused query shows the owning component, its bindings, applicable guards and direct dependencies. For a transition, `read_only` describes its declaration. Bindings are component-wide.
- `dependencies` lists immediate prerequisites. Use a node from `describe`, including a binding, policy, test or fixture. Guard alternatives contribute edges to each component whose state is consulted.
- `impact` follows the edges in reverse, transitively. It lists dependent nodes and configured test IDs, including the requested test itself when querying a test. An unknown node fails with an error.

These queries explain declared relationships. A test group can exercise more transitions than its configuration names. An empty impact list gives no guarantee that a change is safe to skip. Run `check` to verify.

## Find code

```sh
cargo velocity find retry a failed request
cargo velocity find --in=src --limit=5 --json retry a failed request
```

`find` answers "where is this done?" when you do not know what it is called. It works on files in any
language and needs no `Velocity.toml` and no store. Each answer is a place to read, best first:
`path:first-last`, what is declared there, and the first sentence of its comment. `--json` adds the
score.

The same search is a program of its own, for a project that does not use Velocity:
`cargo install --locked --path crates/velocity-find`, then `velocity-find retry a failed request`. To build
it into something else, use the `velocity-search` crate, which ranks the texts it is handed.

It ranks with BM25. A file is split into its declarations by the words languages declare things with,
and where it knows none, into stretches between blank lines. A name counts for more than a comment,
a comment for more than a line of code, and a test for half of what it tests. Nothing is stored for a
question in words: each run reads the files again, so an answer is never out of date.

Where the words people would ask with are not in the code, add them in a comment, in the form the
language has: `kw: retry backoff` above a declaration, `file-kw: http client` near the top of a file.
They count for the most.

It leaves out what `.gitignore` and `.ignore` name, names that start with a dot, files over 2 MB and
files that are not UTF-8 text. `--scope` is `code` unless it says `docs` or `all`. It exits with 1 when
nothing matches. It matches words and not meanings, so ask again with another word when nothing fits.

### The code map

```sh
cargo velocity find --callers=compare_and_swap_ref
cargo velocity find --uses=Store.open
cargo velocity find --impact=src/store.rs:open --depth=2
cargo velocity find --explain swap a ref only if it has not moved
```

| Option | Answers |
|---|---|
| `--callers` | what uses it, with the line of the use |
| `--uses` | what it uses |
| `--impact` | everything that leads to it, by the number of steps, and how many of those are tests. `--depth` is 3 unless you say |
| `--explain` | the 3 best answers to a question, each with its code, what uses it and what it uses |

Say a name as `open`, `Store.open`, `Store::open` or `src/store.rs:open`. Each place of that name gets an
answer. It exits with 1 when nothing has the name.

**A link is a match of names, not a compiler's answer.** It is likely when one declaration fits best: the
type or module written before the name, the file's imports, the same file, or a telling name that only one
thing has. A link with a `?` is only possible: several things have that name, and the line says how many.
`--json` has the same as `sure` and `among`. An impact follows likely links and counts the possible ones.
Before you delete something because nothing uses it, search for the name as text: a name built while the
program runs, used by a macro, or passed on as a plain word such as `map(text)` is not seen.

Measured against the Go type checker on a Go project and against `rustc` on this repository's crates,
99% of likely links were right, a third of possible ones were, and 97% of the real uses were found as one
or the other.

What was read of each file is kept in your cache directory (`~/.cache/velocity-find`, or the directory in
`VELOCITY_FIND_CACHE`), one file for each directory asked about, and only files whose size or time changed
are read again. It holds names and first lines of comments, and can be deleted at any time.

## Plan verification

Run `cargo velocity plan --json` with the same `--config` and `--store` as the next
ordinary check. It reads inputs and previous results using the executor's cache keys.
It can invoke Cargo, build the composition or execute the configured composition command.
Use trusted projects. The planner does not launch the configured test or check groups,
select a baseline, record a revision or populate the verification cache.

A successful plan has `kind: verification_plan`. Totals `run` and `reuse` count test
groups and check commands together. Entries in `tests` and `checks` give the ID, action
and reason. An unchanged pass yields `matching_pass`. Missing inputs, absence of a
reusable result, previous failure or a changed key require execution. Test
`changed_inputs` lists differences in tracked input hashes when comparable: the files that
changed where the pass depends on [what its build read](#what-a-test-binary-was-built-from),
otherwise a package directory. Changes to a command, fixture or toolchain can change the key
without a named input change.
Check commands store only a key, so their changed-input lists are empty.

A plan has no success verdict for the application. Run `check` even when every command
can be reused. Invariants, module rules and other findings can still fail. Inputs and
cache state can also change between planning and execution. Avoid planning on every
edit when you will immediately run the check anyway.

## The report

A completed check writes JSON on stdout and exits 0 when the run stands, 1 when it does not. A
setup error, such as a malformed `Velocity.toml` or a composition that does not build, stops the
check before that report exists. It exits 1 with the error on stderr, and with `--json` it
prints a report of three fields on stdout: `ok` (`false`), `error` and `next`. Where a build
failed, `error` holds the compiler's errors too, up to 80 lines, and `next` only the first line.
No new revision was recorded.

| Field | Meaning |
|---|---|
| `ok`, `verification` | The verdict. A failed test, a failed check command, a transition with no policy, an effect with no port in a place nobody declared, a violated invariant, or guards that leave components stuck fails the run. |
| `diagnostics[]` | Each finding has a stable `code`, `severity` (`error` or `review`), `subject`, an `evidence` JSON Pointer into this report and suggested `repair` text. Follow the pointer to inspect the original result. |
| `next` | What to do, most pressing first. The first item is `continue` or `repair`. |
| `ran`, `reused`, `failed` | Counts of test groups. |
| `composition` | The store's object ID for the composition the tests ran against. |
| `checks[]` | Each `[[checks]]` command: `status` is `passed`, `failed` or `reused`, with `output` for a failure. A failed one fails the run. |
| `tests[].status` | `passed`, `failed` or `reused`. |
| `tests[].command`, `tests[].ok`, `tests[].result` | The command of the group, whether it passed, and the object ID of the stored result. |
| `tests[].problem` | Under `verify --full`: a run that contradicts a stored result with the same key. Null otherwise. |
| `tests[].output` | The test command's output, for a failure. |
| `tests[].changed_inputs` | Why a test ran again. |
| `tests[].traces[]` | Each trace, by `name`, against the approved one. `trace` is the one produced and `approved` the one expected, as object IDs. `verdict` is `unchanged`, `unapproved`, `changed` or `missing`; `diff` holds the changed lines; `content` holds an unapproved trace in full. `approver` is who approved the baseline, and `baseline` is `person` or `auto` for who set it, null when there is none. |
| `approval` | `mode` is the mode in effect, `manual` or `auto`. `requested` is what `[approval]` in `Velocity.toml` asks for, and `enabled_by` is the person who turned automatic approval on for this store, null while it is off. `mode` is `auto` only when both say so. `approved[]` lists the baselines this check set under auto mode: `test`, `trace`, `id` (the trace now expected), `replaces` (the one before, null for a first baseline) and `approval` (the stored object). `held[]` lists traces that differ from a baseline this check may not move, with `why`: `person`, `rollback` or `missing`. `unreviewed` counts the automatic baselines no person has confirmed. See [Automatic approval](#automatic-approval). |
| `behavior_diff`, `behavioral_changes` | What changed since the previous check, whether or not anything is approved. |
| `needs` | Each component, with the ports it needs and what is bound to each: `{"Mailer": {"mail.out": "FakeMail"}}`. See [What each component needs](#what-each-component-needs). |
| `composition_change` | How the composition differs from the one a person accepted: what the components need first, in words, then every difference by path. Until one is accepted, only how what they need differs from the last check, said once. |
| `outside_change` | How `[[outside]]` differs from the declarations a person accepted: `added`, `removed` or `changed`, one line for each place. Empty until a person has accepted. It does not fail the run; it is first in `next` on every check until a person accepts again. See [Who accepts a declaration](#who-accepts-a-declaration). |
| `outside_accepted` | Whether a person has accepted this store's `[[outside]]` declarations. Until then the check follows the file and says so in `next`. |
| `transitions_without_policy` | Transitions no policy governs. Fails the check. |
| `transitions_without_evidence` | Transitions no test crosses. Where a component's binding comes from another local package that no `[[tests]]` entry names, `next` offers that package's tests. |
| `evidence_gap_diff` | Changes in the two evidence lists since the preceding feedback revision for the same config path. `added` and `no_longer_listed` each contain `transitions` and `tests`. Null without a comparable predecessor, including older revisions. A removed declaration can also disappear from the lists. This field leaves the verdict unchanged. |
| `tests_without_evidence` | Tests that never reached a monitor. |
| `outside_monitor` | Uses of `velocity::outside_monitor` outside test code, as `file:line`. |
| `effects_without_port` | Direct uses of the file system, the network, a child process, the clock, random numbers, environment variables or standard input outside tests, bindings and declared places, as `file:line path`. This fails the run. See [Effects with no port](#effects-with-no-port). |
| `effects_declared_outside` | The same, counted for each place `[[outside]]` declares deliberate. |
| `crates` | The direct dependencies of the code that ships. `unclassified` lists each that is used outside a binding and that nobody has declared, with `uses`, every place as `file:line path`. `effect_free` lists the `[[effect_free]]` entries, with `accepted` and the number of `uses`. `only_in_bindings` and `not_named` are names. `effect_free_change` is how the entries differ from what a person accepted, and `effect_free_accepted` whether anybody has. Once it is `true`, an entry in `unclassified` fails the run; the rest fails nothing. See [Crates nobody has classified](#crates-nobody-has-classified). |
| `modules` | How the package's modules stand against `[[modules]]`: `violations`, `undeclared`, `unknown` and `unused`. Absent when nothing is declared. Anything in the first three fails the run. See [Module dependencies](#module-dependencies). |
| `exemptions_outside_bindings` | An `allow` of Clippy's `disallowed-*` lists outside tests, bindings and declared places, as `file:line attribute`. This fails the run. |
| `rules_loosened` | Lines of `clippy.toml` or `[[checks]]` that are gone, and what switches the lists off from another file or the environment: against what a person accepted, on every check. See [Forbidding them with Clippy](#forbidding-them-with-clippy). |
| `rules_accepted` | Whether a person has accepted this store's rules. Until then a line that is gone is said once. |
| `unlisted_reads` | Files and directories test code names to read while it runs, which neither the build read nor `inputs` lists. Each has `test`, `at` (`file:line`), `written` (the path as the test writes it, from the package's directory) and `path` (what to add to `inputs`). It fails nothing. Absent when there is none. See [Reads nothing covers](#reads-nothing-covers). |
| `guards[]` | Each group of components the composition's [guards](contracts.md#guards-between-components) connect: `stuck` is `violated` with a path when a joint state cannot be left, and `never_allowed` lists guarded transitions no reachable state allows. Either fails the run. Past 20,000 joint states `stuck` is `bounded`, which fails nothing and is said in `next`. Absent with no guards. |
| `security`, `secrets_in_traces`, `checks_added` | See [The security gate in the report](#the-security-gate-in-the-report). Each is absent when there is nothing to say. |
| `invariants` | Each `[[invariants]]` entry by its ID, with its verdict and, when it fails, a counterexample. See [contracts](contracts.md#invariant-exploration). |
| `contracts` | Component IDs mapped to state contract digests. |
| `review` | `available` when there is something a person may want to look at; `clear` otherwise. It never stops the loop. |
| `revision`, `previous` | This check's ID in the history, and its parent's. |
| `checkpoint`, `last_good` | The source revision, and the latest passing one, when [source capture](recovery.md#checkpoints) is on. |
| `diagnosis` | For a failed or recovered run. See [recovery](recovery.md#recovery). |
| `reason`, `recovery` | The reason given with `--reason`, and what a recovery applied. |
| `metrics` | What this check cost: `elapsed_ms`, the counts, `tests_ms` for each test command that ran, and `phases_ms`. See [History and metrics](#history-and-metrics). |

`check` and `test --affected` report changed, missing and unapproved traces without failing.
`verify <store> --full <config>` is the strict form: it runs everything, requires an accepted
composition and accepted `[[outside]]` and `[[effect_free]]` entries, stops on rules that are less than a
person accepted, checks that every ref's object is intact, and
fails on any trace that is not the approved one.

### Diagnostic codes

An `error` fails the run. A `review` does not.

| Code | Severity | The finding |
|---|---|---|
| `failed_check` | error | a `[[checks]]` command failed |
| `failed_test` | error | a test group failed |
| `missing_policy` | error | a transition has no policy |
| `invariant_unverified` | error | an invariant is violated or could not be settled |
| `guard_conflict` | error | guards leave components stuck, or a guarded transition can never run |
| `effects_without_port` | error | a direct effect outside a binding, a test and a declared place |
| `misplaced_exemption` | error | an `allow` of Clippy's `disallowed-*` lists in the wrong place |
| `module_dependency`, `unknown_module`, `undeclared_module` | error | the code and `[[modules]]` disagree |
| `trace_drift` | review | a trace is not its baseline, or was not produced |
| `uncovered_transition` | review | no test crosses a transition |
| `silent_test` | review | a test never reached a monitor |
| `outside_monitor` | review | a use of `velocity::outside_monitor` |
| `outside_change` | review | `[[outside]]` is not what a person accepted |
| `unclassified_crate` | review, or error once a person has accepted an `[[effect_free]]` list | a crate is used outside a binding and nobody has said whether it has effects |
| `effect_free_change` | review | `[[effect_free]]` is not what a person accepted |
| `rules_loosened` | review | a rule in `clippy.toml` or `[[checks]]` is gone, or the lists are switched off |
| `secret_in_trace` | review | a value shaped like a credential in a trace |

They are made in `crates/cargo-velocity/src/diagnostics.rs`. A code is a name agents match on:
add one, and do not rename one.

## Which tests run

`Velocity.toml` lists test groups. Each names a cargo package and runs `cargo test -p <package>`
unless it gives a `command`. Where the package has no doc-tests `check` is the runner of that
command and starts the test binaries itself ([One build](#one-build)).

A stored pass is reused while all of these are unchanged:

- what the test binary was built from (below)
- any files listed under `inputs`
- the command, the binding, the governing policies, the fixture and the state contract
- the build provenance: the versions of `rustc` and `cargo`, the `[build]` settings, and the
  contents of `Cargo.lock`, `rust-toolchain.toml` and `.cargo/config.toml` in the directory
  `check` runs in

A failure is never reused. A test with no package and no `inputs` always runs.

### What a test binary was built from

Where `check` builds the test binaries itself ([One build](#one-build)), a pass depends on the
files that build read, not on everything in the package. With several test binaries that is
every file any of them was built from, and the application an integration test starts:

- every file the compiler read for the package and for each local package it depends on, as
  cargo's dep-info lists them. That includes a file named by `include_str!` or
  `include_bytes!`, wherever it is.
- every path a build script of those packages watches with `cargo:rerun-if-changed`. A
  directory is watched whole, so a file added to it counts. A build script that names nothing
  is rerun by cargo when anything in its package changes, and so that whole package counts.
- the environment variables the build read (`env!`, `option_env!`, `rerun-if-env-changed`),
  apart from those cargo sets itself from the manifest, such as `CARGO_PKG_VERSION`
- `Cargo.toml` of each of those packages and of the workspace, and `Cargo.lock`
- the places in each of those packages where cargo finds a target nobody declared:
  `src/lib.rs`, `src/main.rs`, `build.rs`, and the files in `src/bin`, `tests`, `examples` and
  `benches`

So editing a README, a design document or a source file no module names reuses the pass, and
`changed_inputs` names the files that changed, relative to the workspace root. More than
twenty are counted, not listed.

This is cargo's own rule for when a build is out of date, with contents in place of
timestamps. The same files with the same contents give the same build, so the list a build
left is still the list while nothing on it has changed; a new file can change the build only
if a file on the list changes to name it, or it lands in a watched directory or in one of the
places above. What cargo does not know, this does not know either: a procedural macro that
reads a file without telling cargo, for one. `velocity::policies!()` reads a directory, which
is why a project's `build.rs` watches `velocity/policies`.

**A file a test reads while it runs is not part of the build.** A fixture opened with
`std::fs`, a directory a test walks, a scenario file: list each under `inputs` in the
`[[tests]]` entry, or a pass is reused after it changes, until `verify --full` runs everything
again. `inputs` paths are relative to where `check` runs.

A pass depends on whole directories instead, as every pass did before, when `check` did not
build the binaries or cannot say what the build read: the entry has a `command`; the package
has doc-tests; a runner is configured; the build left no dep-info
for one of its parts, or one names a file that is gone; something the test depends on changed
while it was being built and run; or the pass was stored by an earlier `cargo-velocity`. Then
the inputs are the directories of the package and of every local package it depends on, apart
from build output and hidden directories, and editing a README runs the test again. A pass
stored that way is still reused while nothing in those directories changes, and the next run
records what the build read.

`plan` decides the same way from the same record.

### Reads nothing covers

For an entry whose pass depends on what its build read, `check` looks in the package's test
code for a path it can work out, and lists in `unlisted_reads` each one that is a file or
directory of the project, exists, and is covered neither by what the build read nor by the
entry's `inputs`:

```json
"unlisted_reads": [
  { "test": "notices", "at": "notices/src/board.rs:338",
    "written": "fixtures/boards",
    "path": "notices/fixtures/boards" }
]
```

`next` says to add `path` to `inputs` in that entry. A directory under `inputs` covers
everything in it. The list fails nothing and changes no verdict: `ok`, `verification`, `review`
and the exit code are what they would be without it. It is absent for an entry on whole
directories, which cover the package already, and `verify --full` does not make it.

Two ways of writing a path are worked out, both starting at the package's directory:

- from `env!("CARGO_MANIFEST_DIR")`, alone or as the start of `concat!(..)` or of
  `format!("{}/..", ..)`, through `Path::new`, `PathBuf::from` and `.join("..")`. Where a
  `.join` takes something that is not a string, what was written before it is listed: the
  directory the test reads under.
- as a string, or `Path::new` of one with `.join("..")`, handed straight to `read`,
  `read_to_string`, `read_dir`, `read_link`, `metadata`, `symlink_metadata`, `canonicalize`,
  `exists`, `copy` or `File::open` of `std::fs` or `tokio::fs`. Cargo runs a package's tests in
  the package's directory, so that is where a relative path starts.

Test code is what the scan for effects takes it to be: items under `#[cfg(test)]` or `#[test]`,
and a file its parent declares with `#[cfg(test)] mod name;`. It is also every file where the
package's integration tests are: `tests/`, or the directory of a `[[test]]` target's `path`.

It reads the text and guesses nothing, so it misses more than it finds. Not seen:

- a path held in a variable, a constant or a function's result, including the package
  directory bound to a name first: `let root = Path::new(env!("CARGO_MANIFEST_DIR"));
  root.join("fixtures")`
- a relative path read through a method (`Path::new("fixtures/a.json").exists()`), through
  another crate, or by a binding the test builds with a root
- a path made from the working directory (`std::env::current_dir()`), from an environment
  variable read while the test runs, or with `format!` in any other shape
- the package directory with nothing after it, which says where and not what
- a file that is not there when `check` looks, one outside the workspace, and one under the
  build directory
- a read made by a program the test starts
- test code in a local package the application depends on

So an empty list is not a statement that `inputs` is complete. A temporary directory a test
makes is never listed: its path is not written down.

### One build

`check` needs a package's test binary twice: to read the composition from it, and to run the
tests. Where a package has no doc-tests, `check` asks cargo for it once. It runs
`cargo test -p <package>` with itself set as the runner, so cargo builds as usual and then
hands over each test binary with the arguments, the working directory and the whole
environment it would have started it with (`CARGO_MANIFEST_DIR`, the `CARGO_PKG_*` values,
`OUT_DIR`, what a build script set with `rustc-env`, `[env]` from cargo's configuration, the
library path). `check` starts the binaries from that record: once with `velocity_composition`,
and once for the tests, with nothing added but `VELOCITY_TRACE_DIR`. The same binaries run the
same tests with the same arguments as `cargo test -p <package>` would.

A package with several test binaries, such as a library beside a binary or files under
`tests/`, is handled the same way. `check` starts each binary cargo handed over, in the order
cargo ran them, and stops at the first that fails, as `cargo test` does. The line it prints
before each is cargo's: `Running unittests` or `Running tests/<name>.rs`.

`check` leaves the package to `cargo test`, exactly as before, when any of these holds: the
`[[tests]]` entry gives a `command`; the package has a target with doc-tests, which a library
has unless its manifest says `doctest = false`; an environment variable or a cargo
configuration file names a `runner`; or cargo, asked, hands over anything other than the test
binaries it built for the package, each once.

Doc-tests stay with cargo for two reasons. Cargo hands a doc-test to the runner as it does a
test binary, so a runner that only writes down what it was handed would let every doc-test
pass without running. And no build reports which files `rustdoc` read for them, so a pass
could not be tied to the files it was built from. A library with no doc-tests can say so,
which puts its package on this path:

```toml
[lib]
doctest = false
```

The composition is built a second time when `[composition]` gives a `command` instead of a
`package`: `check` cannot know that what the command prints is what the test binary would
say, so it runs the command, which is a build of its own. Mark the function with
`#[velocity::composition]` and name the `package` to have one build.

Invariants are evaluated on every check, even when every test is reused.

### Commands that are not tests

A linter, a formatter or an audit goes in `[[checks]]`. It needs no transition and leaves no
trace; it only has to succeed.

```toml
[[checks]]
id = "lint"
command = ["cargo", "clippy", "-q", "-p", "mailroom", "--all-targets", "--", "-D", "warnings"]
```

A pass is reused while the sources of the package named after `-p` (or by `package = "..."`),
any `inputs`, and the build provenance are unchanged. For a clippy command, `clippy.toml` counts
too. A failure is never reused, and a command with no package and no `inputs` always runs.
`new` writes the clippy entry above into every project.

`check` starts these commands before it builds anything and collects them after the tests, so
they work while the tests are built and run. Cargo lets one build at a time into a build
directory, so a cargo command gets one of its own: `velocity-checks` under the workspace's
`target`. On one application of about twenty source files that made clippy cost nothing measurable after
an edit, where run after the tests it cost about 0.3 s. The price is disk (about 480 MB there)
and one slow first run that fills the directory (about 9 s there). `shared_target = true` on an entry builds
into the workspace's directory instead: no extra disk, and the command waits its turn.

`test --affected` does not run checks. `verify --full` runs them all. Where no `[[tests]]` entry
depends on the node, `test --affected` says that nothing ran and exits 2.

### A file with only checks

A workspace with no application of its own can still gate on commands. A `Velocity.toml` that
holds `[[checks]]` and nothing else needs no composition:

```toml
# Follows from the lock file and the policy, so a pass is reused until one changes.
[[checks]]
id = "supply-chain"
command = ["cargo", "deny", "check", "bans", "licenses", "sources"]
inputs = ["Cargo.lock", "deny.toml"]

# The advisory database changes while the lock file does not. No inputs: it always runs.
[[checks]]
id = "advisories"
command = ["cargo", "deny", "check", "advisories"]
```

`cargo velocity check` runs them, reuses a pass as above, and exits 0 only when all pass. With
`--json` it prints `ok`, `diagnostics`, `checks`, `next` and `elapsed_ms`. Nothing is traced and no revision is published,
because there is no composition to record against. Velocity's own repository is gated this way.

### Caches

`check` keeps a few small caches in `<store>/cache/`. Other commands do not use them.

| File | Holds | Valid while |
|---|---|---|
| `composition.json` | the composition last read from the application | the package's sources, `Cargo.lock` and `[build]` are unchanged, or, where `check` built the test binary itself, [what that build read](#what-a-test-binary-was-built-from) is |
| `workspace.json` | the local part of `cargo metadata` | the workspace `Cargo.toml`, `Cargo.lock` and every local manifest are unchanged, and no file has appeared or gone where cargo finds targets |
| `checks.json` | which `[[checks]]` commands last passed | each one's inputs are unchanged |
| `effects.json` | the effects found in each package | the package's Rust sources are unchanged |
| `reads.json` | the paths each package's test code names | the Rust sources under the package's `src` and where its integration tests are (`tests`, unless the manifest says otherwise) are unchanged |
| `modules.json` | what the module scan found in each package | the package's `Cargo.toml`, its `[[modules]]` entries and their order, and the path and text of every Rust file under its `src` outside `src/bin` are unchanged |

The first two trust file hashes. A composition that depends on something else, such as an environment
variable, is not noticed; delete the file to force a fresh read.

## Effects with no port

The port guard catches a port used around the monitor. It cannot see code that never went near
a port, such as a component calling `std::fs` directly. `check` reads the source for that and
lists each place in `effects_without_port`:

```text
src/definitions.rs:87 std::fs::read_to_string
```

It looks for `std::fs`, `std::net`, `std::process::Command`, their `tokio` equivalents, and
`Instant::now` and `SystemTime::now`, for the standard library's random numbers
(`RandomState`), and for a program's environment variables (`std::env::var` and its siblings,
`set_var` and `remove_var` too) and standard input (`std::io::stdin`, `tokio::io::stdin`). It
finds them whatever a `use` calls them, including inside macro arguments such as `println!`. It leaves alone test code, an impl block marked `#[binding]`, any
impl of a struct marked `#[binding(...)]`, and a free function those call.

That function is at the top level of the binding's file, or is called as `module::function` from
the file of that name, and the call is written out: `read(path)`. The scan reads syntax and does
not know the type a method is called on, so a method of another type is not followed, even when
only a binding calls it. Neither is a function handed on as a value, as in `path.map(read)`, and a struct
that is not a binding may not carry an `allow`. Each fails the check, and `next` says for that
place what to write instead:

| A binding uses | Write |
|---|---|
| a method of a private struct that makes the effect | a free function in the binding's file, called from the binding |
| `path.map(read)` | a `match` that calls `read(path)` |
| a struct that holds a `std::fs::File` under an `allow` | the struct with an `OwnedFd` or a `Box<dyn Read>`, and a free function that makes it from the file or turns it into one |

Environment variables and standard input are what a program is started with, so the file it
starts in may read them: `src/main.rs`, `src/bin/<name>.rs` and `src/bin/<name>/main.rs`. Hand
what they say on as a value. Anywhere else such a read is an input that no signature, trace or
test shows, and it fails the check. What only configures a binding, such as an address, can be
read where the binding is made, in an `impl` block of its struct:

```rust
impl WebNotices {
    pub fn from_environment() -> Result<Self, String> {
        let address = std::env::var("NOTICES_URL").map_err(|_| "set NOTICES_URL")?;
        Ok(Self { address })
    }
}
```

Test code is `#[cfg(test)]` and `#[test]` items, the `tests`, `benches` and `examples`
directories, and any file its parent declares with `#[cfg(test)] mod name;`, with every file
in that module's directory.

Anything in the list fails the check: `ok` is `false`, the exit code is 1, each place has a
diagnostic with the code `effects_without_port`, and `next` says what to do. The fix is to put
the call behind a port, in a binding, and make it from a transition, or to remove the effect.
A step that has to happen before the application's monitor can open, such as reading
configuration or creating the directory a store lives in, can still be governed: by a small
monitor held in memory over a component of its own.

Code that is meant to stay outside, such as a module that hosts the application, is declared
by a person in `Velocity.toml`:

```toml
[[outside]]
path = "src/definitions.rs"       # a file or a directory, relative to Velocity.toml
reason = "reads the developer's models.json before a monitor exists"
```

A declared place moves to `effects_declared_outside` with its reason and a count, so it stays
visible, and no longer fails the check. A declaration that no longer matches anything is
reported in `next`.

### Who accepts a declaration

`Velocity.toml` is a file an agent can edit, so a declaration alone must not be a way round
the rule. What counts is the list a person accepted. `bootstrap`, run by a person at a
terminal, records the file's `[[outside]]` entries with the composition it accepts, under the
ref `outside/accepted`, and prints each:

```text
cargo velocity bootstrap <store> <Velocity.toml>
accepted as the baseline
accepted outside: src/host.rs: draws on the terminal
```

From then on every check compares the file with that list. An entry that was added or
removed, or whose reason changed, is a line in `outside_change`:

```text
added src/desk.rs: it is fine
changed src/host.rs: the reason was "draws on the terminal" and is "hosts"
removed src/old.rs: starts the service
```

While `outside_change` is not empty, `review` is `available`, each line has a diagnostic with
the code `outside_change`, and the step naming the change is first in `next` after `continue`
or `repair`. It is repeated on every check. Nothing a check does clears it: putting the file
back does, and so does a person accepting the new list with `bootstrap`, which accepts nothing
without a terminal. `cargo velocity log <store> outside/accepted` shows each list that was
accepted, and `rollback` moves it back like any other ref.

This is one of two records in a store that say "a person set this at a terminal". The other
is the marker for [automatic approval](#automatic-approval), under `approval/auto`. They are
separate refs holding different kinds of object: `bootstrap` never touches the marker,
`approvals --auto` never touches this list, and `approvals` lists neither as a baseline.

The check itself still follows the file: a newly declared place does not fail the run, so the
change is announced, not refused. `verify --full` is the strict form here as elsewhere. It
stops when the file is not the accepted list.

Until a person has accepted anything for a store, there is no list to compare with. The check
then follows the file, as it follows a composition nobody accepted, and while the file
declares any place it says so in `next` and sets `review` to `available`.

### Crates nobody has classified

The scan knows the standard library and `tokio`. A call to any other crate may reach the
outside world, and nothing in the application's own source says whether it does. So `check`
does not guess. Each direct dependency of the code that ships is one of these:

| It is | How that is known | In `crates` |
|---|---|---|
| used only in bindings | read from the source | `only_in_bindings` |
| declared free of effects | `[[effect_free]]` in `Velocity.toml`, which a person accepts | `effect_free` |
| neither | it is used outside a binding and nobody has declared it | `unclassified` |
| named nowhere | read from the source | `not_named` |

An unclassified crate is named with every place that uses it:

```text
unclassified crate: ureq is used outside a binding at ./src/pricing.rs:5 ureq::get
```

There are two ways to settle it. If the crate reaches the outside world, put the use behind a
port, in a binding, and call it from a transition. If it only computes, declare it:

```toml
[[effect_free]]
crate = "serde_json"            # the crate's own name, not what Cargo.toml renames it to
reason = "turns values into text and back"
```

An agent may propose an entry. What counts is the list a person accepted, under the same rule as
for a [declared place](#who-accepts-a-declaration): `bootstrap` at a terminal records it, under
the ref `effect_free/accepted`, and from then on an entry that was added, removed or given
another reason is a line in `crates.effect_free_change`, first in `next` on every check until a
person accepts again. Until a person has accepted anything, the check follows the file and says
so. `verify --full` stops when the file is not the accepted list.

An entry speaks for the crate's use in this application, in every version and with every
feature. `tokio` is the one to think about: its files, network, processes, clock and standard
input are still found by the scan above whatever is declared, and its signals and timers are not.

**An unclassified crate fails the check once a person has accepted a list**, an empty one too.
`ok` is then `false`, the diagnostic `unclassified_crate` is an error, and the step is first in
`next` after `repair`. Before that it is only reported: `review` is `available`, the diagnostic
is for review, and the step says what turns the rule on. So a project that existed before this
rule goes on passing until somebody runs `bootstrap` in it, which accepts the list with
everything else and says so:

```text
from now on a crate that is used outside a binding and is not under [[effect_free]] fails the check
```

Settle the crates a check names before you accept, or the next check fails on them. An entry
nobody has accepted yet is still followed, as a declared place is: it stops the failure, and is
named first in `next` on every check until a person accepts it or it is gone.

What counts as a use is any place outside tests and bindings that names the crate: a call, a
type, a derive, a macro or its arguments, or a `pub use` that hands it on. A package of your own
that the application depends on by path is not asked about. It is read like the application, and
its dependencies are asked about in turn. Velocity's own crates are not asked about either.

### Forbidding them with Clippy

The scan for effects knows the standard library and `tokio`, and the rule for crates asks about
a crate as a whole. To forbid single functions of any crate, and to have them refused before a
person has accepted a list, give the application a `clippy.toml` with Clippy's three lists and a
`[[checks]]` entry that runs clippy. `cargo velocity new` writes both. Clippy resolves real
paths, so the lists can name any crate:

```toml
disallowed-methods = [
  { path = "std::fs::read_to_string", reason = "read files through a port, inside a transition" },
  { path = "reqwest::Client::new", reason = "use the web port" },
]
disallowed-types = [
  { path = "std::process::Command", reason = "run programs through a port, inside a transition" },
]
disallowed-macros = []
```

The reason is what the agent reads when the check fails. Clippy has no wildcards, so each
function is listed. Three things keep the lists honest:

- **A binding is exempt without anyone writing it.** `#[binding]` puts the `allow` on the struct
  and on the impl it marks. An inherent impl of a binding, or a helper function a binding calls,
  is not marked, so it carries its own `allow`, which `check` accepts there.
- **Tests are exempt with one line** at the top of `main.rs` or `lib.rs`:
  `#![cfg_attr(test, allow(clippy::disallowed_methods, clippy::disallowed_types, clippy::disallowed_macros))]`.
  The code that ships is still linted, because clippy also builds it without `test`.
- **Any other `allow` fails the check.** `check` reads the source for `allow` or `expect` of the
  three lints, of `clippy::style`, `clippy::all` or `warnings`, and lists each in
  `exemptions_outside_bindings`. One is accepted only in a file a person declared under
  `[[outside]]`. One that covers a whole crate (`#![allow(..)]` in `main.rs` or `lib.rs`) is
  never accepted.

**The lists are settings, and a setting can be taken away**, so they count for what a person
accepted. `bootstrap` at a terminal records the lines of `clippy.toml` and `[[checks]]` in the store,
under the ref `rules/accepted`. From then on every check names what is less than that in
`rules_loosened`, first in `next`, until it is put back or a person accepts again. It does not fail
the run. `verify --full` does stop. These are named:

| Edit | How it is named |
|---|---|
| a line removed from `clippy.toml` | `clippy.toml: disallowed-methods std::path::Path::exists` |
| a command removed from `[[checks]]`, or changed | `Velocity.toml [[checks]]: lint: cargo clippy ...` |
| a flag in that command that allows a list | `Velocity.toml [[checks]]: lint: -A clippy::disallowed_methods in its command` |
| a `.clippy.toml`, or a `clippy.toml` nearer to the package, that leaves calls out | `.clippy.toml: Clippy reads it in place of clippy.toml, and it leaves out calls that one forbids` |
| a list, `style` or `all` allowed under `[lints.clippy]` in `Cargo.toml` or the workspace's | `Cargo.toml: disallowed_methods = "allow" under [lints.clippy]` |
| `rustflags` that allow one or cap lints, `CLIPPY_CONF_DIR` or `CLIPPY_ARGS` under `[env]`, or an alias named `clippy`, in `.cargo/config.toml` here, above, or in your home | `.cargo/config.toml: CLIPPY_CONF_DIR under [env]` |
| `CLIPPY_CONF_DIR`, or `RUSTFLAGS` that allow one, where the check is started | `the environment: CLIPPY_CONF_DIR` |

Another order, a better reason, a new line or any other flag is no difference. Until a person has
accepted (`rules_accepted` is `false`) there is nothing to hold a removed line against but the last
check, so it is said once. What switches a list off is said every time all the same.

Each takes away only what Clippy sees, and not the scan for effects: `std::fs::read` still fails the
check. A program put in the compiler's place (`rustc-wrapper`) is not named, since one that
caches looks the same as one that hides. To see what changed since the last commit:

```sh
git status --short -- clippy.toml .clippy.toml Cargo.toml Velocity.toml .cargo
```

**A build is not the check.** `cargo build`, `cargo run` and `cargo test` pass on code the check
refuses, because none of them runs the scan or the lists.

Put `clippy.toml` beside the application's `Cargo.toml`. One at a workspace root also applies to
every other package there. Clippy sees only this application's code: what a dependency does
inside itself is not covered, so the claim is that your code cannot go around the monitor, not
that nothing can.

### What the scan misses

It is a reader of source, not a proof. What fails the check is a path written in the
application's own code that starts with one of these, under whatever name a `use` gives it:

```text
std::fs  std::net  std::os::unix::net  std::process::Command
tokio::fs  tokio::net  tokio::process
std::time::Instant::now  std::time::SystemTime::now  std::time::UNIX_EPOCH  tokio::time::Instant::now
std::hash::RandomState  std::collections::hash_map::RandomState
```

or is one of these, in any file but the one a program starts in:

```text
std::env::var  std::env::var_os  std::env::vars  std::env::vars_os  std::env::set_var  std::env::remove_var
std::io::stdin  tokio::io::stdin
```

It does not see:

- which call of another crate (`reqwest`, `rusqlite`, `ureq`, `rand`) is an effect. It names the
  crate when it is used outside a binding and is not declared free of effects, and that fails
  the check only once a person has accepted a list. List the functions that open such a crate in
  `clippy.toml` to have the `lint` check refuse them from the start;
- whether a crate declared under `[[effect_free]]` is free of effects. That is a person's word;
- a trait a `use` brings in for its methods, in a file that also holds a binding: the methods
  could be called from either, and it is taken to be the binding;
- a name that reaches another file by `use super::*`, when that name is a crate's item and the
  file it comes from holds a binding;
- a value of a crate's type used where nothing names the crate, such as `client.get(url)` on
  what a function handed back;
- a function a binding calls, when ordinary code calls it too: it counts as the binding's;
- what Velocity's own crates do, among them `velocity-store`, which writes to the disk;
- what a build script or its dependencies do;
- a method called on a value, such as `path.exists()`, `path.symlink_metadata()` or
  `file.write_all(..)`, when no path from the list is written where it is called;
- a program put in the compiler's place by `rustc-wrapper` or the like, which could hide what Clippy
  would say. Other ways to switch its lists off [are named](#forbidding-them-with-clippy);
- environment variables and standard input read in the file a program starts in. A program whose
  manifest gives its file another path than cargo's own is held to the rule in that file too;
- what a program prints: `println!`, `std::io::stdout` and `std::io::stderr`. Nearly every
  program prints in `main`, so finding it would say nothing. Where the terminal is one of the
  application's ports, name the macros in `disallowed-macros` in `clippy.toml`;
- the program's arguments, the working directory and the directory for temporary files;
- threads, tasks and waiting (`std::thread`, `tokio::spawn`, `sleep`, `interval`). None reaches
  the outside world by itself, and what runs in one is read like any other code. The order they
  run in can still make two runs differ;
- the order of a `HashMap`, which is another in every run;
- a listed function whose module is brought in whole, as in `use std::env::*;` and then `var(..)`;
- what a dependency does inside itself, and anything a macro of another crate writes out;
- a file under a directory named `tests`, `benches` or `examples`, wherever it is.

So a pass shows that the code does not call the listed functions outside a binding. It does
not show that nothing reaches the outside world.

## Module dependencies

`Velocity.toml` can say what each module of the application may name. `check` then fails when
the code steps outside it, so a design's layering holds without anyone reading every `use`:

```toml
[[modules]]
name = "*"                  # what every module may name
crates = ["serde"]

[[modules]]
name = "inference"
uses = ["types"]            # other modules of this crate
crates = ["reqwest"]        # crates from Cargo.toml, written as Rust writes them

[[modules]]
name = "types"              # names nothing but itself
```

- A module is a file or a directory directly under `src/`; everything inside a directory is
  that one module. The crate root (`main.rs` or `lib.rs`) is the module `crate`.
- With no `[[modules]]` nothing is checked. With any, every module needs an entry.
- `std`, `core`, `alloc` and `velocity` need no listing.
- Test code is not held to the lists. A file its parent declares with `#[cfg(test)] mod name;`
  is test code, with every file in that module's directory, and is no module of the package.
- Listing a crate under one module only is how "only `inference` talks to `reqwest`" is said.

The report's `modules` field has four lists:

| List | Holds | Fails the run |
|---|---|---|
| `violations` | a module names a module or crate its entry does not list, as `file:line message` | yes |
| `undeclared` | modules with no entry | yes |
| `unknown` | an entry for a module that does not exist, or one listing a module or crate that does not | yes |
| `unused` | an allowance nothing uses, as `module: name` | no |

`cargo velocity modules` prints the entries that describe the code as it stands, to start
from. Widening an entry afterwards changes the design, which is a person's decision.

It reads paths as written: `use` items, paths in code and attributes, and `name::` inside a
macro's arguments. It does not see a name that arrives through a glob import from another
module, or one written out by another crate's macro.

## Traces and approval

Under `cargo velocity`, every monitor a test builds writes a trace when it is dropped. A call
that was applied has three lines:

```text
#2 mail.send.v1 on Mailer.mail.out [FakeMail Fake] capability=mail.send approval=editor -> applied
    in  {"to":"ada@example.test"}
    out "queued"
```

The first line is the transition, the component and port, the binding that ran, the approval
presented, and how it settled. `in` and `out` are JSON. `out` is there only when the call was
applied, and a call on a component with a state contract has one line more, `state Idle -> Busy`. A value over 200 characters is cut and
followed by its hash, so a change past the cut still shows. A policy with `trace: hashes` shows
hashes only. Request IDs are left out, so a trace depends on behavior alone.

A trace a person has accepted is the expected behavior of its test:

```text
cargo velocity show <store> <test> [trace]       # read one
cargo velocity approve <store> <test> --by <name> [trace...]
```

| A test's trace is | `check` | `verify --full` |
|---|---|---|
| the approved one | passes | passes |
| not approved yet | passes, and says so | fails |
| different from the approved one | passes, with the diff | fails, with the diff |
| approved but not produced | passes, with a warning | fails |

`approve` records who approved and what it replaces, accepts only traces from a passing run, and
refuses to run without a terminal, so an agent cannot accept the behavior it just wrote.
Approvals live in the store, which is not committed with the source. Sharing them between
machines is not built yet.

### Automatic approval

Waiting for a person before any trace has a baseline means `changed` never fires. A project
can ask for a passing check to set baselines itself:

```toml
[approval]
mode = "auto"       # "manual" is the default; any other value stops the check
```

The file states what the project asks for. It takes effect in a store only once a person has
turned it on there, at a terminal:

```text
cargo velocity approvals <store> --auto=on --by=<name>     # a person's decision
cargo velocity approvals <store> --auto=off --by=<name>    # a person's decision
```

Both refuse to run without a terminal, as `approve`, `rollback` and `bootstrap` do, and
`--by=auto` is refused. The answer is kept in the ref `approval/auto`, so
`cargo velocity log <store> approval/auto` shows who turned it on or off and when. A store
starts without one. No option to `check` and no environment variable stands in for the file
or for the person.

The marker is one of two records in a store that a person sets at a terminal. The other is the
list of accepted `[[outside]]` declarations, which `bootstrap` keeps under `outside/accepted`:
see [Who accepts a declaration](#who-accepts-a-declaration). Neither command changes the
other's record.

| `[approval] mode` | The store | In effect |
|---|---|---|
| `manual`, or absent | either | manual |
| `auto` | never turned on, or turned off | manual. `approval.requested` is `auto`, `approval.mode` is `manual`, and `next` names the command for the person |
| `auto` | turned on by a person | auto |

Setting the file back to `manual` turns it off and needs nobody. When the mode in effect
differs from the previous check's, `next` says so first.

With `auto` in effect, when a check passes (`ok` is `true`):

| A trace is | That check reports | And then |
|---|---|---|
| not approved yet | `unapproved`, with its `content` | it becomes the baseline |
| different from a baseline a check set | `changed`, with the `diff` | the baseline moves to it, so the diff is reported once |
| different from a baseline a person approved, or moved back with `rollback` | `changed`, with the `diff`, on every check | nothing. A person's baseline is never moved by a check |
| approved but not produced | `missing` | nothing. A check never removes a baseline; a person [retires](#retiring-a-baseline) it |

A check that fails sets and moves nothing. What the check did is in `approval.approved` and
`approval.held`.

An automatic approval is stored like a person's, at `approved-trace/<test>/<trace>`, with the
approver `auto`, `automatic: true` and `check`, the revision of the check it came from.
`approve --by auto` is refused, so the name is never a person's. A person reviews afterwards:

```text
cargo velocity approvals <store> [--json]              # whether it is on, and what no person has confirmed yet
cargo velocity log <store> approved-trace/<test>/<trace>   # each baseline, when, from which check
cargo velocity diff <store> <revision> <revision>      # what a move accepted
cargo velocity approve <store> <test> --by <name>      # confirm: the baseline is now a person's
cargo velocity rollback <store> approved-trace/<test>/<trace>   # put it back; a check leaves it there
```

`approvals` says first whether automatic approval is on for the store and who set that
(`auto` under `--json`). It then lists the automatic baselines, each with its check, when it was set, how
many automatic approvals (`moves`) led to it since a person last approved (`confirmed`) or
since it had none, and the `read` and `confirm` commands for it; then the baselines people
set. With automatic approval off again, by the file or by a person, automatic baselines stay
baselines and stay listed.

`verify --full` takes an automatic baseline as the approved trace. It still needs a composition
a person accepted.

### Retiring a baseline

A test that is renamed or removed leaves its baseline behind, and every check after reports
the trace `missing`. A person retires it at a terminal:

```text
cargo velocity approvals <store> --retire=<test>/<trace> --by=<name>   # one baseline
cargo velocity approvals <store> --retire=<test> --by=<name>           # every missing one of a test
```

It refuses without a terminal, as `approve`, `rollback` and `--auto=on|off` do, and refuses
`--by=auto`. It is the same act for a baseline a person approved and for one a check set, and
no check does it, in either approval mode.

Only a baseline that is missing is retired. Missing is read from the store and nothing is run:
the latest check (`feedback/latest`) passed, and its revision records no trace of that name
for that test, because the test did not produce it or `Velocity.toml` no longer lists the
test. So:

- A baseline the latest check produced is refused, with `approve` and `rollback` named as the
  commands for a test that still runs. Named as `<test>/<trace>`, it stops the whole request;
  named as `<test>`, the missing ones are retired and the others are left and counted.
- After a failed check nothing is retired, because a failing test may not get as far as its
  traces. Before any check nothing is known.
- The answer is as fresh as the latest check. Run `check` first if the code changed since.

A retirement is one more value of `approved-trace/<test>/<trace>`: a record with
`retired: true`, the baseline's `trace`, who retired it as `approver`, the approval it
replaces as `previous`, and `check`, the check that showed it missing. While the ref holds it
the trace has no baseline: it is no longer reported `missing`, and if it is produced again it
is `unapproved`, as new. `log` shows `baseline retired by <name>` with the time, `diff` shows
what the ref held before, and `cargo velocity rollback <store> approved-trace/<test>/<trace>`
brings the baseline back.

When a check reports a `missing` trace, `next` names the command for the person. `approvals`
marks each baseline the latest check shows missing (`missing` and `retire` under `--json`) and
lists the retired ones with who retired them and the `restore` command.

## The composition

`check` reads the composition from the function marked
[`#[velocity::composition]`](annotations.md#composition).

Until a person accepts one, `check` follows whatever the application describes and says so in
`next`. A person accepts a baseline at a terminal:

```text
cargo velocity bootstrap <store> <Velocity.toml>
```

After that, `check` still runs the tests against the new composition and reports the difference
in `composition_change`, on every check. `verify --full` fails until a person accepts the change with
`bootstrap`, which refuses to replace an accepted composition without a terminal.

The same acceptance covers the places declared under `[[outside]]`: see
[Who accepts a declaration](#who-accepts-a-declaration). It covers the crates under
`[[effect_free]]` too, and turns on the rule that a crate missing from that list fails the
check: see [Crates nobody has classified](#crates-nobody-has-classified). And it covers the lines of
`clippy.toml` and `[[checks]]`: see [Forbidding them with Clippy](#forbidding-them-with-clippy).

`cargo velocity graph` prints each state contract as Graphviz, or as JSON with `--json`.

### What each component needs

A component needs the ports it requires, and the composition says which. `check` prints one line
for each component before the verdict, and has the same under `needs` with `--json`, where each
port comes with what is bound to it:

```text
Mailer needs mail.out
Pricing needs files.in and rates
verification=passed review=available
composition changed, not accepted yet:
  Pricing now needs files.in
  mail.out of Mailer is now bound to SmtpMail (Production, from lettre), before to FakeMail (Fake, from app)
  bindings[2].component: "Vault" -> "Pricing"
  ...
```

When that changes it leads `composition_change`, in this order: a port a component gained or a
component that is new, a port with another binding, a port that is no longer needed or a
component that is gone. A binding is another one when its type, its crate or its mode differs. A
new version of its crate is among the differences by path that follow.

Where nobody has accepted a composition there is nothing to hold the change against. The check
that finds it then compares with the check before and says it once, without the differences by
path. `cargo velocity diff <store> composition/current~1 composition/current` says it again, and
[the report](report.md) keeps it beside the check that brought it.

## History and metrics

The store keeps every value a ref has held.

| Command | What it does |
|---|---|
| `log <store>` | lists the refs and what they hold |
| `log <store> <ref>` | lists one ref's values, newest first, named `<ref>~0`, `<ref>~1`, … |
| `diff <store> <a> <b>` | what changed between two revisions, with traces written out |
| `rollback <store> <ref> [~<n>]` | points a ref back at an earlier value. A person's decision; refuses without a terminal |
| `approvals <store>` | says whether automatic approval is on for the store, and lists every trace baseline and who set it, the automatic ones no person has confirmed first |
| `approvals <store> --auto=on\|off --by=<name>` | turns automatic approval on or off for the store. A person's decision; refuses without a terminal |
| `approvals <store> --retire=<test>[/<trace>] --by=<name>` | retires the baseline of a trace the latest check shows `missing`. A person's decision; refuses without a terminal |
| `history <store>` | the checks, newest first |
| `report <store> [--out=<file>]` | writes one HTML page of everything the store records: the policy board, behavior history, state graphs, the composition and every trace. It only reads and decides nothing. See [report.md](report.md) |
| `metrics <store>` | what the loop has cost |

`cargo velocity diff .velocity-store verification/mail~1 verification/mail` shows what the last
change did to the behavior of the `mail` tests.

`metrics` reports, for each check, how long it took and how many tests ran or were reused. Over
the history it gives the median check time when tests ran and when all were reused, the reuse
rate, and how many checks failed and how long each repair took. Each check also lists where its
time went in `phases_ms`:

| Phase | Time spent |
|---|---|
| `composition` | reading the composition (building the test binary when it is not cached). Under [one build](#one-build) this build is the tests' build too |
| `metadata` | asking cargo for the workspace |
| `inputs` | hashing sources |
| `tests` | the test commands; split into `tests_build` and `tests_run` under `--json`. Under [one build](#one-build) `tests_build` is only what starting the binary took, unless the composition was cached and the build happened here |
| `checks` | starting the `[[checks]]` commands, and what was left of them once the tests were done |
| `parse` | parsing Rust sources for the three scans below. A file is parsed once however many of them read it. Absent when none of them had to scan |
| `effects` | scanning sources for effects with no port, when a file changed, less the parsing |
| `reads` | looking in test code for [reads nothing covers](#reads-nothing-covers), for entries whose pass depends on what a build read, less the parsing |
| `modules` | holding the package's modules against `[[modules]]`: a few milliseconds when [the stored answer](#caches) stands, otherwise the scan less the parsing |
| `traces`, `evidence`, `snapshot`, `selection`, `provenance`, `invariants` | the rest |

No phase's time is inside another's, except that `tests` is the sum of `tests_build` and
`tests_run`. The summary gives the median of each phase over checks that ran tests, and
`uncovered` for time no phase accounts for.

## The security gate in the report

`cargo velocity secure` is a separate command with its own report: [secure.md](secure.md).
`check` runs none of its scanners. It says three things about security, and none of them
changes `ok` or the exit code:

- `security`: the last gate run on this store, when there is one: `revision`, `ok`,
  `complete`, `open` (findings at or above the threshold), `stale` and `expiring_soon`.
  `stale` is true when `Cargo.lock`, a policy file or `[secure]` is not what that run read,
  and `next` then names the command. Reading it costs one ref and one object.
- `secrets_in_traces`: a credential-shaped value in a trace this check collected, as `test`,
  `trace`, `transition`, `rule` and a redacted `shown`. Each is a `review` diagnostic,
  `secret_in_trace`, so `review` is `available`. The value is never printed. It is told here
  and not only by the gate because a trace becomes a baseline and then history.
- `checks_added`: a `[[checks]]` line that the last check on this store did not have. A check
  is a command, it has just run, and the report says so once.

`bootstrap` at a terminal also accepts `[secure]`, and for a file with only `[[checks]]` that
is all it accepts.

## Scaffolding

```text
cargo velocity new mailroom
cargo velocity add component Mailer --port=mail.out --transition=mail.send.v1 --capability=mail.send --approval=editor
cargo velocity add transition mail.recall.v1 --port=mail.out --capability=mail.recall
```

- `new` creates a project that builds, passes its tests and passes `check` as generated. It
  also writes the agent skill under `.claude/skills/velocity/`, and an `AGENTS.md` and a
  `CLAUDE.md` that route an agent to it. In a cargo workspace the three go to the workspace's root,
  once: a later project finds the skill there and gets none of its own. An `AGENTS.md` or `CLAUDE.md` that
  the workspace has is left as it is, and `new` prints the line to add.
- `add component` creates one file (port trait, fake binding, component, a transition, a test)
  and its policy.
- `add transition` creates a policy and prints the method to paste.
- `--approval=<role>` writes the approval into the policy and into the test's invocation.
  `--limit=<n>` writes the budget, and for `add component` a second test that spends it. Left
  out, neither is written: the policy then asks for no approval and sets no limit.

The scaffolder only creates files. It never builds, runs or edits, and it refuses to write over
a file that exists. The wiring left to do, a `mod` line and one line in the composition, is
printed, or returned with `--json`. The templates are ordinary files in
[crates/cargo-velocity/templates/](../crates/cargo-velocity/templates/).

`cargo velocity skill <project-dir>` copies the agent skill into another project, under
`.claude/skills/velocity/`: the entry file, its references and its example programs. The source
is [skills/velocity/](../skills/velocity/SKILL.md). It writes nothing when any of those files is
already there. It does not write an `AGENTS.md` or a `CLAUDE.md`: it prints the step of pointing
the project's own at the skill.

## Velocity.toml

```toml
[composition]
package = "mailroom"            # the package with the #[velocity::composition] function

[[tests]]
id = "mail"
transition = "mail.send.v1"
binding = "Mailer.mail.out"
package = "mailroom"            # runs `cargo test -p mailroom`, built once; see One build
# command = ["cargo", "test", "-p", "mailroom", "--", "mail"]
# inputs = ["fixtures/"]        # files a test reads while it runs; the build does not know them
# fixture = "vectors"

[[invariants]]
id = "fresh_verification"
component = "Task"
assertion = { kind = "requires", transition = "task.complete.v1", prerequisite = "task.verify.v1", invalidated_by = ["task.edit.v1"] }
```

| Table | Purpose |
|---|---|
| `[composition]` | `package`, or `command` for a command that prints the composition. Not both. |
| `[[tests]]` | One per group of tests. `package` may be another local package whose component the application uses: its tests then run here and their traces are evidence here. |
| `[[checks]]` | A command that must pass but is not a test: `id`, `command`, and optionally `package`, `inputs`, `shared_target`. |
| `[[invariants]]` | What must hold on every path. See [contracts](contracts.md#invariant-exploration). |
| `[[policies]]` | A policy file kept outside `velocity/policies/`: `id`, `path`. It tells `check` only; the application's `policies()` must load the file too. |
| `[[outside]]` | A file or directory meant to reach the outside world with no port: `path`, `reason`. A person's to write, and accepted with `bootstrap`. |
| `[[effect_free]]` | A crate that may be used outside a binding because it has no effects: `crate`, `reason`. An agent may propose one. A person accepts it with `bootstrap`. See [Crates nobody has classified](#crates-nobody-has-classified). |
| `[[modules]]` | What a module may name: `name`, `uses`, `crates`. See [Module dependencies](#module-dependencies). |
| `[approval]` | `mode`: `manual` (the default) or `auto`, which takes effect once a person has turned it on for the store. See [Automatic approval](#automatic-approval). |
| `[[fixtures]]` | A file a test depends on: `id`, `path`, `kind`. |
| `[build]` | `profile`, `target`, `features`, `rustflags`. Recorded as build provenance. |
| `[secure]` | The security gate's threshold, scanners and exceptions. See [secure.md](secure.md). |
| `[project]`, `[policy]`, `[[components]]`, `[[ports]]`, `[[bindings]]` | The composition written out by hand, for a project with no `[composition]` table. |

A key or a table that is not known stops every command that reads the file, with the line it is on and
the names that are known. A misspelt `inputs` would otherwise cover nothing and say nothing.

The store defaults to `.velocity-store` beside the file, so each application in a workspace has
its own. `--store=<dir>` puts it elsewhere.

## Commands

The whole command line is checked before anything is read, opened or created. An argument that
starts with `-` is an option and must be one the command takes, written once. A command that
names a store takes it first, so `metrics --json` is refused and creates nothing. A command line
that is wrong prints the reason and the command's usage and exits with 2, and with `--json` also
prints `{"ok": false, "error": ...}`.

Only `check`, `checkpoint`, `bootstrap` and `secure` create a store. Every other command that names one
needs it to be there already, and says `there is no store at <dir>` when it is not.

```text
check       [--objective=<text>] [--reason=<text>] [--store=<dir>] [--config=<file>] [--json]
checkpoint  [--objective=<text>] [--reason=<text>] [--store=<dir>] [--config=<file>] [--json]
plan        [--config=<file>] [--store=<dir>] [--json]
describe    [component <id>|transition <id>] [--config=<file>] [--json]
dependencies | impact <node> [--config=<file>] [--json]
graph       [--config=<file>] [--json]
spec        [<component>|app] [--design] [--draft=<name> [--save]] [--context|--build|--dot] [--config=<file>] [--store=<dir>] [--json]
invariants  [--config=<file>] [--json]
explore | counterexample  [--depth=N] [--config=<file>] [--json]
modules     [--config=<file>] [--json]
find        <words...> [--in=<path>] [--scope=code|docs|all] [--limit=<n>] [--json]
secure      [--config=<file>] [--store=<dir>] [--only=<id,...>] [--offline] [--strict]
            [--sarif=<file>] [--json]

history | metrics | last-good  <store> [--json]
diagnose    <store> [--json]
recover     <store> [--path=<file>] [--apply --from=<revision>] [--json]
restore     <store> <revision> [--path=<file>] [--apply] [--json]
show        <store> <test> [trace]
log         <store> [ref]
report      <store> [--out=<file>] [--config=<Velocity.toml>] [--limit=<n>] [--stamp] [--json]
approvals   <store> [--json]
findings    <store> [--all] [--json]
diff        <store> <revision> <revision> [--json]
inspect     <store>

new         <name> [--dir=<parent>] [--velocity=<path or git URL> [--tag=<tag>]] [--json]
add component <Name> --port=<id> --transition=<id> --capability=<id> [--policy=<id>] [--approval=<role>] [--limit=<n>] [--dir=<project>] [--json]
add transition <id> --port=<id> --capability=<id> [--policy=<id>] [--approval=<role>] [--limit=<n>] [--dir=<project>] [--json]
skill       [project-dir]
init        [Velocity.toml]

affected    <store> <changed-node> [Velocity.toml]
test        <store> --affected <changed-node> [Velocity.toml]
verify      <store> --full [Velocity.toml]

approve     <store> <test> --by <approver> [trace...]      a person's decision
approvals   <store> --auto=on|off --by=<name>              a person's decision
approvals   <store> --retire=<test>[/<trace>] --by=<name>  a person's decision
bootstrap   <store> <Velocity.toml>                         a person's decision when it replaces an accepted composition; accepts [[outside]] too
rollback    <store> <ref> [~<n> | <object-id>]             a person's decision
waive       <store> <finding> --by=<name> --reason=<text> --until=<date|Nd|Nh>   a person's decision
waive       <store> <finding> --revoke --by=<name> [--reason=<text>]             a person's decision
--version                                                  which version this is
```

A revision is a ref, `<ref>~<n>` or an object ID. A node is one of `contract:<component>`,
`binding:<component>.<port>`, `component:<id>`, `transition:<id>`, `policy:<id>`,
`fixture:<id>`, `test:<id>`. Naming a node that is not in the graph is an error that lists the
known ones.
