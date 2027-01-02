# Contributing

Velocity's design is still moving. Before writing anything larger than a
fix, open an issue saying what you want to change, so the work is not wasted.

## Where things are

An arrow points at what a crate depends on.

```mermaid
flowchart TD
  app["an application"] --> velocity
  app -. "tests only" .-> test["velocity-test: generated suite, replay streams"]
  cli["cargo-velocity: the command, its report, the security gate"] --> core
  cli --> store
  cli --> find["velocity-find: searches a directory for code"]
  find --> search["velocity-search: ranks code by plain words"]
  test --> velocity["velocity: what an application names"]
  velocity --> macros["velocity-macros: the attributes"]
  velocity --> core["velocity-core: the monitor, policies, descriptors"]
  core --> store["velocity-store: objects and refs"]
  core --> contract["velocity-contract: states, guards, invariants, policy files"]
  macros --> contract
```

`cargo-velocity` does not link the application it checks. It builds the application's test
binary, asks it for the composition, and runs it. [AGENTS.md](AGENTS.md#route) says which
document covers which crate.

| Directory | Holds |
|---|---|
| `crates/` | the framework |
| `skills/velocity/` | what a coding agent reads to work in a Velocity application, with its example programs |
| `examples/` | applications, each with its own `Velocity.toml` and check |
| `docs/` | these documents, for people who change the framework |
| `docs/guide/`, `docs/guide-page/` | the user guide, and what makes its HTML |

## Building and testing

You need Rust 1.92 or later with `rustfmt` and `clippy`.

```text
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

[AGENTS.md](AGENTS.md#workflow) has the whole workflow, with the `cargo velocity check` lines
that follow these.

On the public repository CI runs these on Rust 1.92 and on stable, then `cargo velocity check`
on every example and on the skill's examples, and scaffolds a new project outside the
repository and checks it.

## The dependency checks

```text
cargo install --locked cargo-deny          # needs a newer Rust than the workspace does
cargo install --locked --path crates/cargo-velocity
cargo velocity check                       # at the repository root
```

The root [Velocity.toml](Velocity.toml) holds only `[[checks]]`: licences, banned crates and
sources, and known vulnerabilities. A new dependency with a licence that is not in
[deny.toml](deny.toml) fails it. Adding a licence there is a decision, so say why in the pull
request.

## What a change needs

- A test that fails without it.
- No new dependency in the framework crates without a reason. Velocity has no packages of its
  own on purpose: a capability from the ecosystem is bound to a port by the application.
- Nothing shaped like one application inside `crates/`.
- A line under **Unreleased** in [CHANGELOG.md](CHANGELOG.md) when behaviour changes.
- The user guide in [docs/guide/](docs/guide/README.md) changed too, when what a person types or
  reads changes, and its HTML made again with `python3 docs/guide-page/make.py`.
  [docs/guide-page/README.md](docs/guide-page/README.md) says how a page is written.
- The agent skill in [skills/velocity/](skills/velocity/SKILL.md) changed in the same commit, when
  the change is to something an application's agent relies on.

## Licence

Velocity is under the MIT licence. By contributing you agree that your contribution is under
the same licence.

## Security

Do not report a vulnerability in an issue or a pull request. See [SECURITY.md](SECURITY.md).
