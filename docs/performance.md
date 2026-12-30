# Performance

Measured numbers, with the machine, the commit and the commands. Nothing here is a claim about
another tool. Velocity runs `rustc` and `cargo`; these are the times around them.

## Baseline, 2026-12-29

- **When:** before the first public commit of this repository
- **Machine:** Intel Core Ultra 9 275HX, 24 threads, 15 GB, WSL2 (Linux 6.6.87.2), files on ext4
- **Toolchain:** rustc 1.92.0
- **`cargo-velocity`:** release build (`cargo install --path crates/cargo-velocity`)
- **Method:** wall time around the command, median of the runs stated. Phase times are the
  check's own `metrics.phases_ms`. Crates were already downloaded; "cold" means an empty
  `target/` and no store.

### The check on a larger application (9,101 lines, 101 tests, 120 traces)

The application is a terminal program built with Velocity. It is not in this repository, so
these rows cannot be reproduced from it; the scaffold rows below can.

Command: `cargo velocity check --json --config=<application>/Velocity.toml`

| Measure | Time | Where it goes |
|---|---|---|
| Nothing changed, release `cargo-velocity` | 0.06 s (5 runs); 46 ms by its own metrics | lint reuse 18 ms, modules 19 ms |
| Nothing changed, debug `cargo-velocity` (`cargo run -p cargo-velocity`) | 0.25 s (5 runs) | modules 97 ms of 194 ms |
| One line added to a function body in `src/task.rs` | 2.5 s (5 of 6 runs between 2.48 and 2.54; the first was 3.45) | composition 1.2 s (this is the compile), tests 1.17 s (build 0.13, run 1.04) |
| One comment line added to `velocity/policies/task.verify.yaml` | 2.5 s (4 runs, 2.48 to 2.65) | the same: composition 1.25 s, tests 1.17 s |

Every edit reruns all 101 tests: `changed_inputs` is the package directory. The 1.04 s test
run is held up by a few tests in `src/process.rs` that wait on a one-second timeout.

The `checks` phase reports about 20 ms even when clippy ran, because the checks run beside the
tests. The phase time is not the lint's cost.

### A project made by `cargo velocity new`

Command: `cargo velocity new mailroom --velocity=<path to crates/velocity>`, 52 packages in its
lock file.

| Measure | Time |
|---|---|
| `cargo build`, cold | 4.6 s |
| `cargo velocity check --json`, cold | 5.4 s (7 passing runs, 5.2 to 5.9); composition phase 5.3 s |
| `cargo velocity check --json`, nothing changed | 0.07 s; 19 ms by its own metrics |
| `cargo build --release`, cold | 6.6 s |
| `target/` after a debug build and a check | 406 MB |

One cold check of eight exited 1 after 4.9 s. Its output was not captured and seven further
cold runs passed. It is unexplained.

### Release binary size

| Program | File | Stripped | Largest parts of `.text` (`cargo bloat --release --crates`) |
|---|---|---|---|
| Fresh scaffold | 1,359,296 bytes | 1,079,752 | std 350 KiB, velocity_core 210 KiB, serde_yaml with unsafe_libyaml 108 KiB, serde_json 35 KiB, velocity_contract 30 KiB, the application 3 KiB; 770 KiB in all |
| The larger application | 14,265,632 bytes | 11,485,560 | aws_lc_sys 1.3 MiB, std 1.0 MiB, velocity_core 673 KiB, reqwest 550 KiB, rustls 476 KiB, regex (three crates) 761 KiB, the application 303 KiB, serde_json 264 KiB, serde_yaml 108 KiB; 7.2 MiB in all |

### One transition through a monitor

A scaffold's one transition with its budget removed, called in a loop with a fake binding,
release build. The program is a scratch crate, not in this repository.

| Monitor | Calls | Per call | Store on disk |
|---|---|---|---|
| `LocalTransitionMonitor` | 1,000 / 2,500 / 10,000 | 6.2 / 6.0 / 6.4 µs | none |
| `StoreTransitionMonitor` | first 100 | 17 ms | 5.4 MB in 612 files |
| `StoreTransitionMonitor` | 101 to 1,000 | 20 ms | 523 MB in 6,012 files |
| `StoreTransitionMonitor` | 1,001 to 2,500 | 25 ms | 3.27 GB in 15,012 files |

The store grows with the square of the number of transitions: each commit writes the whole
monitor again, and the newest such object at 2,500 transitions is 1.7 MB. 10,000 transitions
were not run; on this curve they would take about 52 GB.

## Append-only ledger, 2026-12-30

The store-backed monitor now commits in format 4: a transition writes a summary of the state and
the one idempotency record it made, not the whole monitor and the whole index
([store.md](store.md#what-one-transition-writes)). Same machine, toolchain and program as the
baseline.

| Calls | Store before (format 3) | Store now (format 4) | Per call before | Per call now |
|---|---|---|---|---|
| first 100 | 5.4 MB | 0.23 MB | 17 ms | 16 ms |
| 1,000 | 523 MB | 2.35 MB | 20 ms | 16 ms |
| 2,500 | 3.27 GB | 5.89 MB | 25 ms | 16 ms |
| 10,000 | not run; about 52 GB on that curve | 23.6 MB | not run | 17 ms |

Sizes are the bytes in the files. Each transition is six objects, and a file system that gives
every file a 4 KiB block uses more: `du` showed 247 MB for the 10,000-transition store, 60,012
files. The number of files has not changed.

The time per call has not moved much because it was never the size: each of the six objects and
three refs is synced to disk before the call returns. That is unchanged.

Opening a ledger now reads its commits back. Opening the 10,000-transition store took 0.24 s
and 0.27 s (two runs), against 5 ms for an empty one. Before, opening read one object, of a
size that grew with the ledger; that time was not measured.
