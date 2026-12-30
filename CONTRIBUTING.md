# Contributing

Velocity is a preview and its design is still moving. Before writing anything larger than a
fix, open an issue saying what you want to change, so the work is not wasted.

## Building and testing

You need Rust 1.92 or later with `rustfmt` and `clippy`.

```text
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

CI runs these on Rust 1.92 and on stable, runs `cargo velocity check` on the skill's example
programs, then scaffolds a new project outside the repository and checks that too.

The agent skill is [skills/velocity/](skills/velocity/SKILL.md). A file added there must be
added to the list in `crates/cargo-velocity/src/scaffold.rs`; a test fails until it is. Its
examples are a workspace member, so they are built and tested with everything else.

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
- The agent skill in [skills/velocity/](skills/velocity/SKILL.md) changed in the same commit, when
  the change is to something an application's agent relies on.

## Licence

Velocity is under the MIT licence. By contributing you agree that your contribution is under
the same licence.

## Security

Do not report a vulnerability in an issue or a pull request. See [SECURITY.md](SECURITY.md).
