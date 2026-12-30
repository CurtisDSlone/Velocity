# {{name}}

A Velocity application: ordinary Rust in which everything the program does to the outside world
is a transition that passes through a monitor, which decides whether it may run and records
what happened.

## Route

Read [.claude/skills/velocity/SKILL.md](.claude/skills/velocity/SKILL.md) before editing
anything here. It is short, and it points at the rest:

- **Add or change a transition, a policy file, a read, a call by ID:** [references/transitions.md](.claude/skills/velocity/references/transitions.md)
- **Bind a cargo crate to a port, write a replay or a fake, change the composition:** [references/bindings.md](.claude/skills/velocity/references/bindings.md)
- **States, guards between components, invariants, a ledger that refuses to open:** [references/state.md](.claude/skills/velocity/references/state.md)
- **Write tests:** [references/testing.md](.claude/skills/velocity/references/testing.md)
- **Read the check report, a trace, the history; recover from a failed check:** [references/report.md](.claude/skills/velocity/references/report.md)
- **Decode a denial, a rejection, a panic or a refused command:** [references/refusals.md](.claude/skills/velocity/references/refusals.md)
- **See a whole program:** [examples/](.claude/skills/velocity/examples/src/main.rs)
- **Where this project's own files are:** [README.md](README.md)

## Workflow

```text
cargo velocity check --json     # after every edit that could change behavior
cargo fmt                       # before you finish
```

Finish when `ok` is `true`, and tell the person which traces are new or changed and what they
show.

`cargo velocity approve`, `rollback`, `bootstrap` over an accepted composition, an entry under
`[[outside]]`, and any loosening of a policy, a guard, `[[modules]]`, `[[checks]]` or
`clippy.toml` are a person's decisions. Report the diff and the command instead.
