# Performance

Measured numbers, with the machine, the commit and the commands. Nothing here is a claim about
another tool. Velocity runs `rustc` and `cargo`; these are the times around them.

The largest application measured is Terminal Velocity, a terminal harness built with Velocity. It is
not in the public repository, and neither are the commits named here: both are in the one Velocity is
developed in. The other commands run in either.

## Baseline, 2026-12-31

- **Tree:** the working tree on top of `e66c3cb`, not a released commit. The batches were
  taken across the commits `e66c3cb..e4f8e48`, as the paragraphs below say
- **Machine:** Intel Core Ultra 9 275HX, 24 threads, 15 GB, WSL2 (Linux 6.6.87.2), files on ext4
- **Toolchain:** rustc 1.92.0, cargo 1.92.0
- **`cargo-velocity`:** release build (`cargo build --release --locked -p cargo-velocity`, 18.0 s
  here), run as `target/release/cargo-velocity velocity <command>`. It was not installed.
- **Method:** wall time around the command, started from a script with its output captured, so
  it includes starting the process and printing the report. The median of the runs stated, with
  the fastest and slowest in brackets. Each batch had one warm-up run that is not counted, two
  for a check with no change. Phase times are the check's own `metrics.phases_ms`, medians over
  the same runs. Crates were already downloaded. "Cold" means no `target/` and no store.
- **Stores:** every check wrote to a store of its own, `--store=<dir>` outside the repository.
- **Load:** a kind cluster (Kubernetes in Docker) ran on the machine throughout. With nothing
  else running the one-minute load average sat between 0.4 and 2.7 while `vmstat` showed the
  processors 99 to 100 % idle. Each table gives the load average when its batch began; a high
  one is the build before it, not another program.
- **Previous baseline:** a column with that heading holds what this document said on 2026-12-29
  at commit `ea88141`, or on 2026-12-30 for the ledger. Those numbers were not measured again
  and describe a smaller Terminal Velocity (9,101 lines, 101 tests, 120 traces). A column headed
  "earlier run" holds a number another run took on the tree before the changes listed below,
  **measured under load by an earlier run, not repeated**.

What changed in `check` between the two baselines: it builds a package's tests once and starts
the binary itself ([One build](check.md#one-build)); a stored pass depends on the files the
build read, not on the package directory
([What a test binary was built from](check.md#what-a-test-binary-was-built-from)); an effect
with no port fails the check; and a scan for reads no `inputs` entry covers was added.

**Measured again the same day, after one more change.** `check` now keeps what the module scan
found ([Caches](check.md#caches)), parses a source file once for the three scans that read it,
times those scans apart from each other and from the parsing, and asks `rustc` and `cargo` for
their versions at the same time. The figures that change moves were taken again on the same
machine with a release build of that tree, and are the ones below that name `parse` or say
"after the scan cache". Every other figure is as it was. These batches had three warm-up runs,
and the load was higher than for the rest: other builds ran on the machine between batches.

**And a third time, for `examples/fetcher` only.** Its composition now comes from its test
binary (`[composition] package`) where it came from `cargo run … -- --composition`, and
`check` starts every test binary of a package with no doc-tests, not only a lone one
([One build](check.md#one-build)). The `fetcher` column below was taken again, with the
document's two warm-up runs, and says what it was before. The cause of the policy edit's
extra time was found in the same session and is under the first table.

**And a fourth time, for `examples/control-room` only.** Its library now says
`doctest = false`, having no doc example, and its composition comes from the library's test
binary where it came from `cargo run … -- --composition`. So `check` builds it once and starts
both test binaries, and a pass depends on the files they were built from. The `control-room`
column below was taken again and says what it was before. The other examples were moved the
same way and are not in this document's tables: `bootstrap-app`, `release-checklist`,
`shipyard` and `streaming` to `[composition] package`, and `file-workflow`,
`release-checklist` and `remediation-workflow` to `doctest = false`.

### Sizes

Sizes are of the tree each batch was measured on. At `c4161fb` Terminal Velocity is 39,632
lines in 58 files with 57 policy files and 35 module entries; its tests and traces were not
counted again.

| What | Size | Command |
|---|---|---|
| Terminal Velocity, Rust source | 28,377 lines in 51 files | `find examples/terminal-velocity/src -name '*.rs' \| xargs cat \| wc -l` |
| Terminal Velocity, tests | 285 | `cargo test -p terminal-velocity --locked -q` |
| Terminal Velocity, traces | 329 | `tests[].traces` in the check's report |
| Terminal Velocity, policy files, invariants, module entries | 54, 27, 30 | `ls velocity/policies`, `grep -c` in its `Velocity.toml` |
| The framework crates | 27,457 lines | the same `find` over `crates/` |
| The workspace's tests | 651 pass, 9 ignored, in 45 test binaries and doc-test runs; 655 in 46 after the scan cache | `cargo test --workspace --locked` |
| Store after one check of Terminal Velocity | 1,042,643 bytes in 325 files, 2.6 MB on disk | file sizes summed; `du -sh` |
| The same store after 159 checks | 19,941,371 bytes in 2,103 files, 27 MB on disk | the same; `history <store> --json` |

When this was measured, 14 of the 329 traces differed on every run because they recorded the
path of a temporary directory, so each check that ran the tests reported 14 behavioral changes
and the store grew by them. These were the 13 `monitor.focus_tests.*` traces and
`monitor.startup.tests.the_disk_binding_does_what_the_memory_one_stands_in_for`. Those tests
now use a fixed directory (see the changelog); the 159-check figure above predates that and
was not taken again.

### The check on Terminal Velocity

Command: `cargo velocity check --json --config=examples/terminal-velocity/Velocity.toml --store=<dir>`

Each edit was different from the one before, so every run saw a change. The source file was
put back with `git checkout` after each batch.

| Measure | Time | Runs, load at start | Previous baseline | Earlier run |
|---|---|---|---|---|
| Nothing changed | 0.09 s (0.05 to 0.12); 37 ms by its own metrics | 36 in four batches; 4.6, 3.9, 0.4, 1.7 | 0.06 s; 46 ms by its own metrics | 0.115 s |
| Nothing changed, debug `cargo-velocity` (`cargo run -q -p cargo-velocity --`) | 0.45 s (0.43 to 0.46); 296 ms by its own metrics | 7; 7.7 | 0.25 s | |
| One line added to a function body in `src/task.rs` | 2.47 s (2.32 to 3.80) | 28 in four batches; 4.6, 3.9, 0.4, 1.7 | 2.5 s | 2.79 s |
| One line added to a test's body in `src/task.rs` | 2.47 s (2.36 to 2.55) | 6; 5.1 | | |
| One comment line added to `velocity/policies/task.verify.yaml` | 2.74 s (2.66 to 3.35) | 16 in two batches; 4.6, 3.9 | 2.5 s | 2.80 s |
| One line added to `README.md` | 0.24 s (0.18 to 0.28) | 16 in two batches; 4.6, 3.9 | | 1.53 s |
| A new file `src/bench_new_<n>.rs` that no `mod` names | 0.32 s (0.31 to 0.36), and the check fails | 6; 6.5 | | |
| A new module: a file, `mod` in `src/main.rs`, a `[[modules]]` entry | 2.45 s (2.39 to 2.48) | 6; 6.2 | | |
| First check into an empty store, tests already built | 1.48 s (1.47 to 1.50) | 3; 1.2 | | |
| First check, no `target/debug`, no store | 30.0 s | 1; 2.7 | | |

The rows above the first check into an empty store are after the scan cache; the last two rows
were not taken again. Where a row has several batches its time is the middle of the batch
medians, which for the check with no change were 0.101, 0.079, 0.065 and 0.096 s, while the
check's own time stayed between 36 and 41 ms. The difference between batches is outside what
the check measures and is unexplained, as it was before the change (0.148 to 0.182 s around
120 to 126 ms). The source edit's batch medians were 2.46, 2.41, 2.49 and 2.51 s. A first batch
of the test edit, not in the table, had slow runs of the kind described next: 2.91 s (2.44 to
4.15).

Before the scan cache, in the same session and with the same script, alternating with the runs
above: no change 0.156 and 0.183 s (122 and 126 ms by its own metrics), source edit 2.55 and
2.64 s, policy edit 3.77 and 2.81 s, README edit 0.31 and 0.35 s, 8 runs each.

The new module took 3.92 s when this baseline was first taken, with 2,990 ms of `composition`
where these runs had 1,795. That second and more is the build and not the scan cache, which
accounts for about 0.14 s of it.

**The edits are noisy.** This paragraph is from before the scan cache. Runs came in two kinds.
Most source edits took 2.45 to 2.7 s (29 of 42), and the rest up to 3.77 s. For the policy edit 23 of 50 runs were under 3.0 s and 17 were
3.4 s or more. The slow runs came several in a row and hit whichever edit was running: with
source and policy edits alternating for 14 rounds, five of the six runs in rounds 9 to 11 were
slow. In a slow run the `composition` phase is about a second longer and `traces` is mostly 265
to 390 ms where it is otherwise about 78. The one-minute load average was between 1.0 and 1.6
at the time. The cause was not found; the medians above include those runs.

A policy edit costs more than a source edit, where the previous baseline had them equal: its
`composition` phase had batch medians of 2.2 to 2.8 s against 1.7 to 1.8 s before the scan
cache, and 2.2 to 2.3 s against 1.8 s after it.

**Why.** The extra time is the compiler's, not `check`'s. `#[velocity::test]` builds its
monitor from `::velocity::policies!()` unless it is given `policies = ..`, and that macro
writes an `include_str!` of every policy file where it stands. Terminal Velocity had 62 such
tests in 16 files and none named its policies, so the text of each of its 55 policy files was
part of 63 function bodies, and a one-line policy edit changed all of them where a source edit
changes one. Measured by running the compiler's own command for the test binary directly,
with `-Ztime-passes`, 5 edits of each kind alternating, medians:

| Pass | Source edit | Policy edit | Policy edit, tests given `policies = crate::composition::policies()` |
|---|---|---|---|
| `type_check_crate` | 0.11 s | 0.18 s | 0.06 s |
| `MIR_borrow_checking` | 0.04 s | 0.27 s | 0.02 s |
| `codegen_to_LLVM_IR` | 0.61 s | 0.50 s | 0.02 s |
| `LLVM_passes` | 0.90 s | 0.72 s | 0.04 s |
| The compiler, wall | 2.48 s (2.14 to 2.81) | 2.71 s (2.52 to 4.90) | 2.43 s (1.62 to 3.13); its last two runs were 1.62 and 1.76 s |

The last column was first a trial that was undone: every `#[velocity::test]` in Terminal
Velocity was given the one function that already holds the policies, so a policy edit changed
one body. Since `c4161fb` it is in the tree: every `#[velocity::test]` there names
`crate::composition::policies()`. The first two columns, and the policy-edit rows of the
tables above and below, are from before that and were not measured again. The flags need `RUSTC_BOOTSTRAP=1` on the stable compiler, set for these
runs only, in a build directory of their own. The load average was 5.2 to 7.8, so the wall
times are loose and the passes are the finding: a policy edit has the compiler check types
and borrows again in 63 bodies, 0.30 s more than a source edit, and generates about as much
code as the source edit did. Under `check` the lint runs beside the build, and the
difference in `composition` was larger: 1,858 and 1,886 ms for a source
edit against 2,882 and 2,449 ms for a policy edit, batch medians of 6 runs each on this tree,
load 2.9 to 5.4. An edit that leaves a policy file's length as it was regenerates less code
than one that changes it (`codegen_to_LLVM_IR` 0.18 s against 0.50 s, 4 runs each). Cargo
also runs the build script again after a policy edit, which `cargo test --timings` puts at
under a millisecond.

Terminal Velocity's tests took 4.6 to 4.7 s in those runs (`tests_run`, 319 tests), where the
table above has 0.35 s for 285. That is the tree the runs were made on, not `check`.

The file no `mod` names reuses the stored pass, as [check.md](check.md#which-tests-run) says,
and the check still exits 1: the module scan reads every file under `src` and reports
`no [[modules]] entry for: bench_new_0`.

Where the time goes after the scan cache, `metrics.phases_ms` in milliseconds, medians of the
first batch of each (6 runs; 10 for no change; 8 for the policy and README edits). The test
edit is its second batch, the first having had the slow runs.

| Phase | No change | Source edit | Test edit | Policy edit | README edit | File no `mod` names | New module |
|---|---|---|---|---|---|---|---|
| `composition` (the build) | 1 | 1,823 | 1,854 | 2,269 | 3 | 3 | 1,795 |
| `tests_build` | 0 | 3 | 5 | 3 | 0 | 0 | 2 |
| `tests_run` | 0 | 345 | 350 | 340 | 0 | 0 | 345 |
| `traces` | 2 | 78 | 80 | 78 | 2 | 2 | 84 |
| `parse` | absent | 72 | 72 | absent | absent | 72 | 72 |
| `effects` | 1 | 10 | 9 | 1 | 1 | 8 | 8 |
| `reads` | 0 | 18 | 17 | 0 | 1 | 17 | 16 |
| `modules` | 0 | 7 | 7 | 0 | 0 | 6 | 5 |
| `checks` | 13 | 70 | 64 | 13 | 142 | 138 | 60 |
| `invariants` | 7 | 7 | 7 | 8 | 7 | 7 | 7 |
| `evidence`, `inputs` | 3, 3 | 4, 3 | 4, 3 | 3, 3 | 4, 3 | 4, 3 | 4, 3 |
| `elapsed_ms` | 37 | 2,474 | 2,455 | 2,742 | 170 | 267 | 2,431 |
| Tests | reused | ran | ran | ran | reused | reused | ran |
| Lint | reused | ran | ran | ran | ran | ran | ran |

Before the scan cache the same rows read, for no change and for a source edit: `effects` 2 and
168, `reads` 0 and 80, `modules` 79 and 71, `checks` 19 and 70, `elapsed_ms` 121 and 2,519,
with no `parse` row. `effects` then included `reads`.

Reading the table:

- **The build is the cost of an edit.** `composition` is 74 % of a source edit. Under one build
  it is the tests' build too, so `tests_build` is what starting the binary took.
- **The tests take 0.33 to 0.35 s.** The previous baseline had 1.04 s, held up by tests in
  `src/process.rs` that waited on a one-second timeout. Those tests no longer wait on real time.
- **An edit names its file.** `changed_inputs` was `examples/terminal-velocity/src/task.rs` for
  the source edit, and the policy file and its directory for the policy edit. The previous
  baseline had the package directory for every edit. A README edit now reuses the tests; only
  the lint runs again, which is the 142 ms under `checks`.
- **No phase is inside another,** apart from `tests`, which is the sum of `tests_build` and
  `tests_run`. In no run here did the phases without those two add up to more than
  `elapsed_ms`: the closest run of each batch was 2 to 11 ms under it. Before the scan cache the timer for `effects` ran over the reads scan too, and
  the phases added up to more than `elapsed_ms`.
- **The three scans cost 107 ms of a source edit,** 72 of it the one parse: before the scan
  cache they were 239 (168 for `effects` with `reads` inside it, and 71 for `modules`).
- **`modules` is nothing when no source changed,** where it was 79 of 121 ms: the stored answer
  is used after hashing the 51 files, the package's `Cargo.toml` and the `[[modules]]` entries.
  With a debug `cargo-velocity` it is 15 of 296 ms, where it was 341 of 632.
- **`checks` is 13 ms with nothing to run,** 10 in projects with no `[[checks]]` entry (below),
  where both were 17 to 20. Starting the checks works out the build provenance, which runs
  `rustc --version` (8.6 ms here, 10 runs) and `cargo --version` (5.8 ms). They are still run on
  every check, now both at once.
- **`traces` is 440 to 470 ms on a first check into an empty store,** where all 329 traces are
  written, against 78 when 14 are. (14 was the number of traces that differed on every run at
  the time.)

### Three scans, one parse

Three scans read Terminal Velocity's 51 files with `syn`: `modules`, and `effects` and `reads`
when a Rust file changed. Before the scan cache each parsed every file for itself and `modules`
did so on every check. Now a file is parsed once and the syntax handed to each scan that wants
it, and `modules` scans only when its stored answer no longer stands.

| What | Time | How measured |
|---|---|---|
| `syn::parse_file` over the 51 files, 28,377 lines | 52.6 ms (51.8 to 69.0) | a scratch program, release build, syn 2.0.119 with proc-macro2's `span-locations` as `cargo-velocity` has it, 21 rounds. Not taken again |
| Dropping the parsed files | 7.8 ms (6.6 to 10.7) | the same. `check` no longer drops them: they are kept until the process ends |
| Reading the 51 files | 0.6 ms (0.5 to 0.8) | the same |
| `parse` phase | 71 to 73 ms | batch medians of the edits in the table above, after the scan cache |
| `effects`, `reads`, `modules` phases, parsing left out | 8 to 10, 16 to 18, 5 to 7 ms | the same |
| The same three before the scan cache, each with its own parse | 88, 80, 71 to 89 ms | `effects` − `reads`, `reads`, `modules`, in the table as it stood |

The `parse` phase is 19 ms more than the scratch program's parse of the same files. The
difference was not looked into.

### Two smaller examples, and the two paths

A package with no doc-tests is built once by `check`. A package with a library that has
doc-tests, which a library has unless it says `doctest = false`, is left to `cargo test`, and
its pass depends on whole directories. All three examples here are now on the first path; the
figures marked "before" show the second, and a composition read by running a command.

| | `skills/velocity/examples` | `examples/fetcher` | `examples/control-room` |
|---|---|---|---|
| Source | 521 lines, 5 files | 271 lines, 2 files | 2,443 lines, 7 files |
| Tests, traces | 10, 9 | 7, 2; one of the tests is `velocity_composition` | 18, 11; one of the tests is `velocity_composition` |
| Composition read from | the test binary (`package`) | the test binary (`package`); it was `cargo run … -- --composition` (`command`) | the library's test binary (`package`); it was `cargo run … -- --composition` (`command`) |
| Tests | one binary, started by `check` | one binary, started by `check` | library and binary, both started by `check`; before, `cargo test` |
| `changed_inputs` after a source edit | `…/src/task.rs` | `examples/fetcher/src/web.rs` | `examples/control-room/src/archive.rs`; before, `examples/control-room` |
| Nothing changed, after the scan cache | 0.061 s (0.021 to 0.088); 14 ms | 0.050 s (0.036 to 0.064); 13 ms. With the command: 0.142 s (0.133 to 0.155); 114 ms | 0.022 s (0.021 to 0.028); 14 ms. Before: 0.160 s (0.142 to 0.173); 121 ms |
| Source edit, one line in a function body | 0.378 s (0.375 to 0.408) | 0.409 s (0.368 to 0.451). With the command: 0.719 s (0.707 to 0.754) | 0.520 s (0.509 to 0.532). Before: 1.073 s (1.041 to 1.108) |
| Test edit, one line in a test's body | 0.393 s (0.385 to 0.407) | 0.398 s (0.373 to 0.412). With the command: 0.721 s (0.694 to 0.750) | 0.508 s (0.502 to 0.522). Before, not taken again: 1.081 s (0.998 to 1.452) |
| Policy edit, one comment line | 0.404 s (0.370 to 0.442) | 0.413 s (0.379 to 0.421). With the command: 0.730 s (0.705 to 0.801) | 0.516 s (0.478 to 0.531). Before, not taken again: 1.062 s (1.035 to 1.141) |
| README edit | no README | no README | 0.062 s (0.038 to 0.063); the pass is reused. Before: 0.363 s (0.340 to 0.431); the tests ran again |
| Source edit: `composition` | 316 ms | 340 ms | 428 ms; 501 ms before |
| Source edit: `tests_build` | 3 ms | 2 ms; 331 ms with the command | 0 ms; 484 ms before |
| Source edit: `tests_run` | 0 ms | 0 ms | 8 ms; 10 ms before |
| Source edit: `traces` | 36 ms | 47 ms | 50 ms; 49 ms before |
| Nothing changed: `composition` | 1 ms | 1 ms; 99 ms with the command | 1 ms; 107 ms before |
| Nothing changed: `checks` | 10 ms | 10 ms | 10 ms |
| Load at start | 2.5 | 4.3 | 3.7 |
| Load at start, the three rows with nothing changed | 9.6 | 8.9 | 8.3 |
| Load at start, `fetcher` and `control-room` taken again | | 2.4 to 3.2 with the command, 2.6 to 3.0 without | 2.0 to 2.1 before; after, 2.5 to 2.7 for the edits and 7.2 for nothing changed and the README |

Edits are 6 runs each and checks with no change 10. The files edited were `src/task.rs` and
`velocity/policies/task.verify.yaml`; `src/web.rs` and `velocity/policies/web.get.yaml`;
`src/archive.rs`, `velocity/policies/session.load.yaml` and `README.md`.

- The first two columns are one build: `tests_build` is 2 to 3 ms. While `fetcher` took its
  composition from a command, `check` built twice, 327 ms for the command and 331 ms for the
  tests, and a source edit took 0.72 s where it now takes 0.41 s.
- With nothing changed, `composition` took 95 to 99 ms where a command reads it, against 1 ms
  where it comes from the test binary: the command is run on every check to see what it
  prints. None of the three declares `[[modules]]`, so what moved their
  check with nothing changed is the two version commands run at once.
- `control-room` was on the earlier path: its pass depended on the package directory, so a
  README edit ran its tests again, and it built twice over, once for the command and once for
  `cargo test`. With `doctest = false` and the composition read from the library's test binary
  a source edit takes 0.52 s where it took 1.07 s, and a README edit runs nothing.

### Test suites

| Command | Time | Tests | Previous baseline | Earlier run |
|---|---|---|---|---|
| `cargo test --workspace --locked -q`, built | 9.54 s (9.36 to 9.89), 5 runs, load 6.3 | 651, and 9 ignored; 655 after the scan cache, time not taken again | 2.26 s, 346 tests | |
| `cargo test -p cargo-velocity --locked -q --test one_build`, built | 7.78 s (7.63 to 7.90), 3 runs, load 5.2 | 8 | | |
| `cargo test -p terminal-velocity --locked -q`, built | 0.459 s (0.440 to 0.466), 7 runs, load 2.7 | 285 | 1.14 s, 101 tests | 1.185 s |
| `cargo test -p shipyard --locked -q`, built | 0.124 s (0.122 to 0.127), 5 runs, load 6.1 | 43 | | |
| Alternating `-p shipyard` and `-p terminal-velocity`, 3 rounds | 0.122, 0.139, 0.144 s and 0.461, 0.498, 0.501 s, load 5.8 | no rebuild between them | 0.12 s and 1.15 s | |

The workspace suite is four times as long as it was. One test binary accounts for it:
`crates/cargo-velocity/tests/one_build.rs`, whose 8 tests run cargo builds, takes 7.8 s alone.
The load averages here follow the 44 s build of the workspace's tests just before.

The 4 s rebuild between example packages that an earlier measurement saw, and the previous
baseline did not, did not happen here either.

### A project made by `cargo velocity new`

Command: `cargo velocity new mailroom --velocity=<path to crates/velocity>`, 52 packages in its
lock file, 140 lines of Rust.

| Measure | Time | Previous baseline |
|---|---|---|
| `cargo build`, cold | 4.61 s (4.48 to 5.00), 3 runs, load 1.3 | 4.6 s |
| `cargo velocity check --json`, cold | 5.38 s (5.16 to 5.76), 7 runs, all passed; `composition` 5.21 s | 5.4 s; `composition` 5.3 s |
| `cargo velocity check --json`, nothing changed, after the scan cache | 0.020 s (0.019 to 0.032), 10 runs, load 3.1; 12 ms by its own metrics, 10 of them `checks`. Before it, alternating in the same session: 0.035 s (0.034 to 0.056); 19 ms, 17 of them `checks` | 0.07 s; 19 ms |
| `cargo build --release`, `target/release` removed | 7.06 s (6.98 to 7.24), 3 runs, load 7.9 | 6.6 s |
| `target/` after a cold check and a debug build | 457,193,265 bytes; 441 MB on disk, of which `debug` 314 MB and `velocity-checks` 127 MB | 406 MB |

The release builds ran straight after the cold checks, which is the load of 7.9.

The previous baseline had one cold check of eight exit 1, unexplained. All seven passed here.

### Release binary size

| Program | File | Stripped | Largest parts of `.text` (`cargo bloat --release --crates`, 0.12.1) | Previous baseline |
|---|---|---|---|---|
| Fresh scaffold | 1,365,360 bytes | 1,083,232 | std 350 KiB, velocity_core 211 KiB, serde_yaml with unsafe_libyaml 108 KiB, serde_json 35 KiB, velocity_contract 30 KiB, sha2 12 KiB, the application 3 KiB; 770 KiB in all | 1,359,296; 1,079,752 stripped; 770 KiB |
| Terminal Velocity | 16,269,936 bytes | 13,110,696 | std 1.4 MiB, aws_lc_sys 1.3 MiB, velocity_core 840 KiB, terminal_velocity 811 KiB, regex (three crates) 780 KiB, reqwest 551 KiB, rustls 476 KiB, serde_json 197 KiB, h2 184 KiB, tokio 145 KiB, serde_yaml 116 KiB; 8.5 MiB in all | 14,265,632; 11,485,560 stripped; 7.2 MiB |
| `cargo-velocity`, after the scan cache | 9,969,496 bytes | 8,174,792 | not taken | not measured |

`cargo build --release --locked -p terminal-velocity` took 26.3 s (one run, load 6.7) with the
release build of `cargo-velocity` already there.

### One transition through a monitor

A scaffold's one transition with its budget removed, called in a loop with a fake binding,
release build. The program is a scratch crate, not in this repository. It selects the
composition with `CompositionDescriptor::select` and opens the store with
`StoreTransitionMonitor::open`.

| Monitor | Calls | Per call | Previous baseline |
|---|---|---|---|
| `LocalTransitionMonitor` | 1,000 / 2,500 / 10,000 | 6.3 / 6.0 / 6.1 µs (3 runs; 6.17 to 6.31, 5.91 to 6.10, 6.07 to 6.17) | 6.2 / 6.0 / 6.4 µs |
| `StoreTransitionMonitor` | first 100 | 18.6 and 22.3 ms (2 runs) | 16 ms |
| `StoreTransitionMonitor` | 101 to 1,000 | 19.5 and 19.1 ms | 16 ms |
| `StoreTransitionMonitor` | 1,001 to 2,500 | 21.6 and 22.2 ms | 16 ms |
| `StoreTransitionMonitor` | 2,501 to 10,000 | 17.3 ms (1 run) | 17 ms |

The load average was 6.6 falling to 4.0 for the first store run and 2.2 falling to 1.7 for the
second. Each call waits on the disk, which the cluster's database also writes to, so these are
noisy; the run to 10,000 calls had its fastest stretch last.

## Append-only ledger

The store-backed monitor commits a summary of the state and the one idempotency record a
transition made, not the whole monitor and the whole index
([store.md](store.md#what-one-transition-writes)). The format before it, in which the store grew
with the square of the number of transitions, cannot be written by this tree, so its numbers
were not measured again. They are in the column on the right as this document had them.

| Calls | Store now | Files now | Previous baseline, this format | Previous baseline, the format before |
|---|---|---|---|---|
| first 100 | 230,448 bytes | 513 | 0.23 MB | 5.4 MB |
| 1,000 | 2,304,957 bytes | 5,013 | 2.35 MB | 523 MB |
| 2,500 | 5,777,457 bytes | 12,513 | 5.89 MB | 3.27 GB |
| 10,000 | 23,139,966 bytes | 50,013 | 23.6 MB; 60,012 files | not run |

Sizes are the bytes in the files. A transition added five files in these runs, and a file
system that gives every file a 4 KiB block uses more: `du -sh` showed 206 MB for the
10,000-transition store, where the previous baseline had 247 MB.

Opening a ledger reads its commits back. Opening the 10,000-transition store took 273, 251 and
242 ms (three runs), against 5.0 and 5.5 ms for an empty one. The previous baseline had 0.24 and
0.27 s, and 5 ms.

`cargo test --workspace --locked`: 651 tests pass and 9 are ignored. The checks of Terminal
Velocity, `fetcher`, `control-room` and the skill's examples passed in every run above but the
one that was meant to fail. The other examples' checks were not run for this baseline.
