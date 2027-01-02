# Shipyard

Takes a project directory and releases it through six governed stages. The run stops at the
first stage that is refused or fails, and nothing after it runs.

| Stage | What it does | Requires |
|---|---|---|
| read | reads `shipyard.toml` and the version's entry in `CHANGELOG.md` | |
| preflight | asks the registry's index whether the version is already published | |
| test | runs the test command | the command is on the allowlist |
| build | runs the build command and digests the artifact | the command is on the allowlist |
| sign | signs the digest with an Ed25519 key | |
| publish | writes the artifact and its record to the registry | the approval `release-manager` |

Each stage may run once per run. The approvals and limits are in `velocity/policies/`; `plan`
prints them. The allowlist belongs to whoever runs the release, not to the project: `plan`
prints it, and `--allow=<command>` adds one exact command. Two more
policies there, `scenario.read` and `evidence.vacant`, govern the files the command line names,
not a stage.

From the workspace root:

```text
cargo run -q -p shipyard -- plan
cargo run -q -p shipyard -- replay no-approval
cargo run -q -p shipyard -- desk ships --clicks=root/decision/run,root/decision/buttons/approve
cargo run -q -p shipyard -- release --project=<dir> --registry=<dir> --key=<file> --approval=release-manager
cargo run -q -p cargo-velocity -- check --config=examples/shipyard/Velocity.toml
```

A project's `shipyard.toml`:

```toml
name = "widget"
version = "1.2.0"
test = "make test"
build = "make build"
artifact = "dist/widget.tar"
```

`scenarios/` holds whole runs as data. `replay` and `desk` answer every port from one, so they
touch nothing.

With no `--index`, preflight looks in the registry directory and the release needs no network.
With `--index=https://…` it reads a sparse index in the crates.io layout. The web binding reads
at most 1 MiB of a response and says when it cut one, so an entry longer than that stops the run
instead of passing.

| Path | What it holds |
|---|---|
| `src/pipeline.rs` | the stages in order and the report |
| `src/composition.rs` | what the app is made of in each mode; `replay()`, marked `#[velocity::composition]`, is what `cargo velocity check` tracks |
| `src/release_reader.rs` … `src/publisher.rs` | one component per stage: port, bindings, transition, tests |
| `src/scenario.rs`, `src/tape.rs` | whole runs from data |
| `src/desk_files.rs` | the files the command line names (a scenario file, the `--evidence` directory), read through a port under a monitor held in memory |
| `src/production.rs` | a real release |
| `src/app.rs` | the front end |
