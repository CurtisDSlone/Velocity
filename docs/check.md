# The check loop and `cargo velocity`

One command is the whole feedback loop:

```text
cargo velocity check --json
```

It reads the composition, runs the tests whose inputs changed, reuses stored passes for the
rest, compares each trace with the one a person approved, and prints one report. From a
workspace root, point at an application with `--config=<path>/Velocity.toml`.

| Section | What it covers |
|---|---|
| [The report](#the-report) | every field `check --json` prints |
| [Which tests run](#which-tests-run) | inputs, reuse and the two caches |
| [Effects with no port](#effects-with-no-port) | what the source scan reports, and declaring a place deliberate |
| [Traces and approval](#traces-and-approval) | what a trace is and how a person accepts one |
| [The composition](#the-composition) | following it, and accepting a baseline |
| [History and metrics](#history-and-metrics) | `log`, `diff`, `rollback`, `metrics` |
| [Scaffolding](#scaffolding) | `new`, `add component`, `add transition` |
| [Velocity.toml](#velocitytoml) | every table the file can hold |
| [Commands](#commands) | the full list |

## The report

A completed check writes JSON on stdout and exits 0 when the run stands, 1 when it does not. A
setup error, such as a malformed `Velocity.toml` or a composition that does not build, stops the
check before that report exists. It exits 1 with the error on stderr, and with `--json` it
prints a report of three fields on stdout: `ok` (`false`), `error` and `next`. No new revision
was recorded.

| Field | Meaning |
|---|---|
| `ok`, `verification` | The verdict. A failed test, a failed check command, a transition with no policy, a violated invariant, or guards that leave components stuck fails the run. |
| `next` | What to do, most pressing first. The first item is `continue` or `repair`. |
| `ran`, `reused`, `failed` | Counts of test groups. |
| `composition` | The store's object ID for the composition the tests ran against. |
| `checks[]` | Each `[[checks]]` command: `status` is `passed`, `failed` or `reused`, with `output` for a failure. A failed one fails the run. |
| `tests[].status` | `passed`, `failed` or `reused`. |
| `tests[].output` | The test command's output, for a failure. |
| `tests[].changed_inputs` | Why a test ran again. |
| `tests[].traces[]` | Each trace against the approved one: `verdict` is `unchanged`, `unapproved`, `changed` or `missing`; `diff` holds the changed lines; `content` holds an unapproved trace in full. |
| `behavior_diff`, `behavioral_changes` | What changed since the previous check, whether or not anything is approved. |
| `composition_change` | How the composition differs from the one a person accepted. Empty until one is accepted. |
| `transitions_without_policy` | Transitions no policy governs. Fails the check. |
| `transitions_without_evidence` | Transitions no test crosses. |
| `tests_without_evidence` | Tests that never reached a monitor. |
| `outside_monitor` | Uses of `velocity::outside_monitor` outside test code, as `file:line`. |
| `effects_without_port` | Direct uses of the file system, the network, a child process or the clock outside tests and bindings, as `file:line path`. See [Effects with no port](#effects-with-no-port). |
| `effects_declared_outside` | The same, counted for each place `[[outside]]` declares deliberate. |
| `modules` | How the package's modules stand against `[[modules]]`: `violations`, `undeclared`, `unknown` and `unused`. Absent when nothing is declared. Anything in the first three fails the run. See [Module dependencies](#module-dependencies). |
| `exemptions_outside_bindings` | An `allow` of Clippy's `disallowed-*` lists outside tests, bindings and declared places, as `file:line attribute`. This fails the run. |
| `rules_loosened` | Lines a `clippy.toml` or `[[checks]]` had at the last check and no longer has. |
| `guards[]` | Each group of components the composition's [guards](contracts.md#guards-between-components) connect: `stuck` is `violated` with a path when a joint state cannot be left, and `never_allowed` lists guarded transitions no reachable state allows. Either fails the run. Absent with no guards. |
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
composition, and fails on any trace that is not the approved one.

## Which tests run

`Velocity.toml` lists test groups. Each names a cargo package and runs `cargo test -p <package>`
unless it gives a `command`.

A stored pass is reused while all of these are unchanged:

- the source directories of the package and of every workspace package it depends on
- any files listed under `inputs`
- the command, the binding, the governing policies, the fixture and the state contract
- the build provenance: toolchain, `Cargo.lock`, and the `[build]` settings

A failure is never reused. A test with no package and no `inputs` always runs. This errs towards
rerunning: editing a README inside a dependency reruns the test. A test that reads files outside
its packages must list them under `inputs`, or a stale pass can be reused until `verify --full`
catches it.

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
any `inputs`, and the build provenance are unchanged. A failure is never reused. `new` writes
the clippy entry above into every project.

`check` starts these commands before it builds anything and collects them after the tests, so
they work while the tests are built and run. Cargo lets one build at a time into a build
directory, so a cargo command gets one of its own: `velocity-checks` under the workspace's
`target`. On one application of about twenty source files that made clippy cost nothing measurable after
an edit, where run after the tests it cost about 0.3 s. The price is disk (about 480 MB there)
and one slow first run that fills the directory (about 9 s there). `shared_target = true` on an entry builds
into the workspace's directory instead: no extra disk, and the command waits its turn.

`test --affected` does not run checks. `verify --full` runs them all.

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
`--json` it prints `ok`, `checks`, `next` and `elapsed_ms`. Nothing is traced and no revision is published,
because there is no composition to record against. Velocity's own repository is gated this way.

### Caches

`check` keeps four small caches in `<store>/cache/`. Other commands do not use them.

| File | Holds | Valid while |
|---|---|---|
| `composition.json` | the composition last read from the application | the package's sources, `Cargo.lock` and `[build]` are unchanged |
| `workspace.json` | the local part of `cargo metadata` | the workspace `Cargo.toml`, `Cargo.lock` and every local manifest are unchanged |
| `checks.json` | which `[[checks]]` commands last passed | each one's inputs are unchanged |
| `effects.json` | the effects found in each package | the package's Rust sources are unchanged |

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
`Instant::now` and `SystemTime::now`, whatever a `use` calls them, including inside macro
arguments such as `println!`. It leaves alone test code, an impl block marked `#[binding]`, any
impl of a struct marked `#[binding(...)]`, and a free function those call.

The list does not fail the check. It sets `review` to `available` and adds a step to `next`.
The fix is usually to put the call behind a port and make it from a transition. Code that is
meant to stay, such as a module that hosts the application or reads configuration before a
monitor exists, is declared by a person in `Velocity.toml`:

```toml
[[outside]]
path = "src/definitions.rs"       # a file or a directory, relative to Velocity.toml
reason = "reads the developer's models.json before a monitor exists"
```

A declared place moves to `effects_declared_outside` with its reason and a count, so it stays
visible. A declaration that no longer matches anything is reported in `next`.

### Forbidding them with Clippy

The list above is a report. To make a direct effect a failure, give the application a
`clippy.toml` with Clippy's three lists and a `[[checks]]` entry that runs clippy.
`cargo velocity new` writes both. Clippy resolves real paths, so the lists can name any crate:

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

A removed line is the other way round the lists. `check` remembers the lines of `clippy.toml`
and of `[[checks]]` in `<store>/rules.json`, and names any that are gone in `rules_loosened`,
with a step in `next` to put it back or tell the person. It does not fail the run, and it is
said once: the next check compares with the file as it now is.

Put `clippy.toml` beside the application's `Cargo.toml`. One at a workspace root also applies to
every other package there. Clippy sees only this application's code: what a dependency does
inside itself is not covered, so the claim is that your code cannot go around the monitor, not
that nothing can.

### What the scan misses

It is a reader of source, not a proof. It does not see an effect made through another crate
(`reqwest`, `rusqlite`), a method called on a value built elsewhere, or anything a macro
generates.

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
- Test code is not held to the lists.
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

Under `cargo velocity`, every monitor a test builds writes a trace when it is dropped. A trace
has three lines per call:

```text
#2 mail.send.v1 on Mailer.mail.out [FakeMail Fake] capability=mail.send approval=editor -> applied
    in  {"to":"ada@example.test"}
    out "queued"
```

The first line is the transition, the component and port, the binding that ran, the approval
presented, and how it settled. `in` and `out` are JSON. A value over 200 characters is cut and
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

## The composition

`check` reads the composition from the function marked
[`#[velocity::composition]`](annotations.md#composition).

Until a person accepts one, `check` follows whatever the application describes and says so in
`next`. A person accepts a baseline at a terminal:

```text
cargo velocity bootstrap <store> <Velocity.toml>
```

After that, `check` still runs the tests against the new composition and reports the difference
in `composition_change`. `verify --full` fails until a person accepts the change with
`bootstrap`, which refuses to replace an accepted composition without a terminal.

`cargo velocity graph` prints each state contract as Graphviz, or as JSON with `--json`.

## History and metrics

The store keeps every value a ref has held.

| Command | What it does |
|---|---|
| `log <store>` | lists the refs and what they hold |
| `log <store> <ref>` | lists one ref's values, newest first, named `<ref>~0`, `<ref>~1`, … |
| `diff <store> <a> <b>` | what changed between two revisions, with traces written out |
| `rollback <store> <ref> [~<n>]` | points a ref back at an earlier value. A person's decision; refuses without a terminal |
| `history <store>` | the checks, newest first |
| `metrics <store>` | what the loop has cost |

`cargo velocity diff .velocity-store verification/mail~1 verification/mail` shows what the last
change did to the behavior of the `mail` tests.

`metrics` reports, for each check, how long it took and how many tests ran or were reused. Over
the history it gives the median check time when tests ran and when all were reused, the reuse
rate, and how many checks failed and how long each repair took. Each check also lists where its
time went in `phases_ms`:

| Phase | Time spent |
|---|---|
| `composition` | reading the composition (building the test binary when it is not cached) |
| `metadata` | asking cargo for the workspace |
| `inputs` | hashing sources |
| `tests` | the test commands; split into `tests_build` and `tests_run` under `--json` |
| `checks` | starting the `[[checks]]` commands, and what was left of them once the tests were done |
| `effects` | scanning sources for effects with no port, when a file changed |
| `traces`, `evidence`, `snapshot`, `selection`, `provenance`, `invariants` | the rest |

The summary gives the median of each phase over checks that ran tests, and `uncovered` for time
no phase accounts for.

## Scaffolding

```text
cargo velocity new mailroom
cargo velocity add component Mailer --port=mail.out --transition=mail.send.v1 --capability=mail.send --approval=editor
cargo velocity add transition mail.recall.v1 --port=mail.out --capability=mail.recall
```

- `new` creates a project that builds, passes its tests and passes `check` as generated. It
  also writes the agent skill under `.claude/skills/velocity/`, and an `AGENTS.md` and a
  `CLAUDE.md` that route an agent to it. Inside a workspace that already has the skill it
  writes none of the three.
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
package = "mailroom"            # runs `cargo test -p mailroom`
# command = ["cargo", "test", "-p", "mailroom", "--", "mail"]
# inputs = ["fixtures/"]        # files the outcome depends on beyond the package sources
# fixture = "vectors"

[[invariants]]
id = "fresh_verification"
component = "Task"
assertion = { kind = "requires", transition = "task.complete.v1", prerequisite = "task.verify.v1", invalidated_by = ["task.edit.v1"] }
```

| Table | Purpose |
|---|---|
| `[composition]` | `package`, or `command` for a command that prints the composition. Not both. |
| `[[tests]]` | One per group of tests. |
| `[[checks]]` | A command that must pass but is not a test: `id`, `command`, and optionally `package`, `inputs`, `shared_target`. |
| `[[invariants]]` | What must hold on every path. See [contracts](contracts.md#invariant-exploration). |
| `[[policies]]` | A policy file kept outside `velocity/policies/`: `id`, `path`. |
| `[[outside]]` | A file or directory meant to reach the outside world with no port: `path`, `reason`. |
| `[[modules]]` | What a module may name: `name`, `uses`, `crates`. See [Module dependencies](#module-dependencies). |
| `[[fixtures]]` | A file a test depends on: `id`, `path`, `kind`. |
| `[build]` | `profile`, `target`, `features`, `rustflags`. Recorded as build provenance. |
| `[project]`, `[policy]`, `[[components]]`, `[[ports]]`, `[[bindings]]` | The composition written out by hand, for a project with no `[composition]` table. |

The store defaults to `.velocity-store` beside the file, so each application in a workspace has
its own. `--store=<dir>` puts it elsewhere.

## Commands

```text
check       [--reason=<text>] [--store=<dir>] [--config=<Velocity.toml>] [--json]
checkpoint  [--objective=<text>] [--reason=<text>] [--store=<dir>] [--config=<file>] [--json]
graph       [--config=<file>] [--json]
invariants  [--config=<file>] [--json]
explore | counterexample  [--depth=N] [--config=<file>] [--json]
modules     [--config=<file>] [--json]

history | metrics | last-good  <store> [--json]
diagnose    <store> [--json]
recover     <store> [--path=<file>] [--apply --from=<revision>] [--json]
restore     <store> <revision> [--path=<file>] [--apply] [--json]
show        <store> <test> [trace]
log         <store> [ref]
diff        <store> <revision> <revision>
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
bootstrap   <store> <Velocity.toml>                         a person's decision when it replaces an accepted composition
rollback    <store> <ref> [~<n> | <object-id>]             a person's decision
```

A revision is a ref, `<ref>~<n>` or an object ID. A node is one of `contract:<component>`,
`binding:<component>.<port>`, `component:<id>`, `transition:<id>`, `policy:<id>`,
`fixture:<id>`, `test:<id>`. Naming a node that is not in the graph is an error that lists the
known ones.
