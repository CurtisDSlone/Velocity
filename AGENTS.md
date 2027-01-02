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
  - state contracts, guards, invariants (`velocity-contract`): [docs/contracts.md](docs/contracts.md). What a policy file may say is in this crate too (`src/policy.rs`), since the macros read policy files: [docs/monitor.md](docs/monitor.md#policies)
  - specs and `cargo velocity spec` (`velocity-core`, `cargo-velocity`): [docs/specs.md](docs/specs.md)
  - the store, refs and history (`velocity-store`): [docs/store.md](docs/store.md)
  - finding code in any language (`velocity-search`, `velocity-find`, `cargo velocity find`): [docs/check.md](docs/check.md#find-code)
  - the generated suite and replay streams (`velocity-test`): [docs/testing.md](docs/testing.md)
  - `cargo velocity`, the check report, the scaffolder and its templates (`cargo-velocity`): [docs/check.md](docs/check.md), [docs/recovery.md](docs/recovery.md)
  - `cargo velocity report`, the page a person reads a store from, and its model (`cargo-velocity`): [docs/report.md](docs/report.md)
  - `cargo velocity secure`, `findings` and `waive`: the security gate, its scanners, `[secure]` and waivers (`cargo-velocity`, types in `velocity-core`): [docs/secure.md](docs/secure.md)
- **Change the agent skill:** edit [skills/velocity/](skills/velocity/SKILL.md). Add a new file to the list in `crates/cargo-velocity/src/scaffold.rs`; a test fails until you do. Its examples are a workspace member and must keep passing.
- **Change what a new project starts with:** `crates/cargo-velocity/templates/`.
- **Work on an example under `examples/`:** it is a Velocity application, so the skill applies. Run its check with `--config=examples/<name>/Velocity.toml`.
- **Explain Velocity to a person new to it:** the user guide, [docs/guide/](docs/guide/README.md), whose pages and their order are in `docs/guide/guide.toml`. Read [docs/guide-page/README.md](docs/guide-page/README.md) before writing a page: it has the rules for words, drawings and demos. When a command, its output or the scaffold changes, run the steps of the pages that show it in a scratch project and change them too. After a change to a page, a drawing or a demo run `python3 docs/guide-page/make.py`, which writes the HTML beside each page, and `python3 docs/guide-page/shot.py lint` after a drawing.
- **How long things take and how large they are:** [docs/performance.md](docs/performance.md), the measured baseline, with the machine, the commit and the commands.
- **Known bugs, and how to get round them:** [docs/bugs.md](docs/bugs.md). When you fix one, take it out and add the changelog line.
- **Dependencies and licences:** [deny.toml](deny.toml) and the root [Velocity.toml](Velocity.toml).
- **Security:** [SECURITY.md](SECURITY.md). Never report a vulnerability in an issue or a pull request.
- **Releasing:** [CHANGELOG.md](CHANGELOG.md). A release is the tag `v<version>`, and `.github/workflows/release.yml` builds it.

## Workflow

```text
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo run -q -p cargo-velocity -- check --config=skills/velocity/examples/Velocity.toml
cargo run -q -p cargo-velocity -- check        # the dependency gate; needs cargo-deny
python3 docs/guide-page/make.py --check        # the HTML guides are current and their links resolve
```

Every example has its own check: `cargo run -q -p cargo-velocity -- check --config=examples/<name>/Velocity.toml`.

## Rules

- A change needs a test that fails without it, and a line under **Unreleased** in the changelog when behavior changes.
- Nothing shaped like one application goes in `crates/`. Velocity has no packages of its own: an application binds a cargo crate to a port it owns.
- No new dependency in the framework crates without a reason. A licence not in `deny.toml` is a decision for a person.
- When behavior an application's agent relies on changes, change the skill in the same commit.
- `cargo velocity approve`, `rollback`, `bootstrap` over an accepted composition, `approvals --auto=on|off`, `approvals --retire`, an entry under `[[outside]]`, accepting one under `[[effect_free]]` and the `[approval]` mode are a person's decisions, here as anywhere. So are `cargo velocity waive` and accepting `[secure]`.
- Rust 1.92 is the oldest toolchain supported. Do not use anything newer.
