# {{name}}

A Velocity application. Everything it does to the outside world is a transition that passes
through a monitor, which decides whether it may run and records what happened.

```text
cargo run                       # run it with the fake binding
cargo test                      # the tests
cargo velocity check            # the feedback loop: run what changed, compare behavior
```

| Path | What it holds |
|---|---|
| `src/main.rs` | the entry point |
| `src/composition.rs` | which components, ports and bindings make up the app; the function marked `#[velocity::composition]` is what `cargo velocity` tracks |
| `src/{{module}}.rs` | the `{{Component}}` component: its port, a fake binding, one transition, its tests |
| `velocity/policies/` | one YAML file per policy; every file here is loaded |
| `Velocity.toml` | how `cargo velocity` reads the composition, which tests it runs, and other commands that must pass |
| `clippy.toml` | the calls this application's code may not make outside a binding |
| `deny.toml` | the licences `cargo velocity secure` accepts in what this project depends on. Yours to change |
velocity:if alone
| `AGENTS.md`, `CLAUDE.md` | what a coding agent reads first: where to look for what |
| `.claude/skills/velocity/` | the agent skill those point at: an entry file, references, example programs |
velocity:end alone

Add a capability with `cargo velocity add component <Name> --port=… --transition=… --capability=…`.
It creates the files and prints the two lines to add by hand.
