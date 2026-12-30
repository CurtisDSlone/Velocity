# Velocity

A Rust framework for building applications with coding agents. Everything an application does
to the outside world is a transition that passes through a monitor, which decides whether it
may run and records what happened. The record, not a reviewer, is the feedback.

## Route

Pick by what you are doing. Read the file before you edit.

- **Build or change an application that uses Velocity:** [skills/velocity/SKILL.md](skills/velocity/SKILL.md). It routes on to its own references and example programs.
- **Change the framework crates under `crates/`:** [CONTRIBUTING.md](CONTRIBUTING.md), then the document for the part you are touching:
  - attributes and what they generate (`velocity-macros`): [docs/annotations.md](docs/annotations.md)
  - the monitor, policies, the two monitors, carrying a ledger forward (`velocity-core`): [docs/monitor.md](docs/monitor.md)
  - state contracts, guards, invariants (`velocity-contract`): [docs/contracts.md](docs/contracts.md)
  - the store, refs and history (`velocity-store`): [docs/store.md](docs/store.md)
  - the generated suite and replay streams (`velocity-test`): [docs/testing.md](docs/testing.md)
  - `cargo velocity`, the check report, the scaffolder and its templates (`cargo-velocity`): [docs/check.md](docs/check.md), [docs/recovery.md](docs/recovery.md)
- **Change the agent skill:** edit [skills/velocity/](skills/velocity/SKILL.md). Add a new file to the list in `crates/cargo-velocity/src/scaffold.rs`; a test fails until you do. Its examples are a workspace member and must keep passing.
- **Change what a new project starts with:** `crates/cargo-velocity/templates/`.
- **How long things take and how large they are:** [docs/performance.md](docs/performance.md), the measured baseline, with the machine and the commands.
- **Dependencies and licences:** [deny.toml](deny.toml) and the root [Velocity.toml](Velocity.toml).
- **Security:** [SECURITY.md](SECURITY.md). Never report a vulnerability in an issue or a pull request.
- **Releasing:** [CHANGELOG.md](CHANGELOG.md) and `.github/workflows/release.yml`. A release is the tag `v<version>`.

## Workflow

```text
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo run -q -p cargo-velocity -- check --config=skills/velocity/examples/Velocity.toml
cargo run -q -p cargo-velocity -- check        # the dependency gate; needs cargo-deny
```

## Rules

- A change needs a test that fails without it, and a line under **Unreleased** in the changelog when behavior changes.
- Nothing shaped like one application goes in `crates/`. Velocity has no packages of its own: an application binds a cargo crate to a port it owns.
- No new dependency in the framework crates without a reason. A licence not in `deny.toml` is a decision for a person.
- When behavior an application's agent relies on changes, change the skill in the same commit.
- `cargo velocity approve`, `rollback` and `bootstrap` over an accepted composition are a person's decisions, here as anywhere.
- Rust 1.92 is the oldest toolchain supported. Do not use anything newer.
