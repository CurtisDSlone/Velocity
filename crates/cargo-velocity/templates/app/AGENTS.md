# {{name}}

velocity:if alone
A Velocity application: ordinary Rust in which everything the program does to the outside world
is a transition that passes through a monitor, which decides whether it may run and records
what happened.
velocity:end alone
velocity:if workspace
A cargo workspace with Velocity applications: ordinary Rust in which everything a program does
to the outside world is a transition that passes through a monitor, which decides whether it may
run and records what happened. Each directory with a `Velocity.toml` is one application.
velocity:end workspace

## Route

Read [.claude/skills/velocity/SKILL.md](.claude/skills/velocity/SKILL.md) before editing
anything here. It is short, and it points at the rest:

- **Add or change a transition, a policy file, a read, a call by ID:** [references/transitions.md](.claude/skills/velocity/references/transitions.md)
- **Bind a cargo crate to a port, write a replay or a fake, change the composition:** [references/bindings.md](.claude/skills/velocity/references/bindings.md)
- **States, guards between components, invariants, a ledger that refuses to open:** [references/state.md](.claude/skills/velocity/references/state.md)
- **Write tests:** [references/testing.md](.claude/skills/velocity/references/testing.md)
- **Read the check report, a trace, the history; recover from a failed check:** [references/report.md](.claude/skills/velocity/references/report.md)
- **Decode a denial, a rejection, a panic or a refused command:** [references/refusals.md](.claude/skills/velocity/references/refusals.md)
- **Run the security gate, read a finding, add a scanner:** [references/security.md](.claude/skills/velocity/references/security.md)
- **See a whole program:** [examples/](.claude/skills/velocity/examples/src/main.rs)
velocity:if alone
- **Where this project's own files are:** [README.md](README.md)
velocity:end alone
velocity:if workspace
- **Where an application's own files are:** the `README.md` in its directory
velocity:end workspace

## Workflow

```text
cargo velocity find --explain <what it does>   # before you write: the code that does it, and what uses it
cargo velocity find --callers=<name>           # before you rename, remove or change a function
cargo velocity check --json     # after every edit that could change behavior
cargo fmt                       # before you finish
cargo velocity report .velocity-store   # one page of what the store records, for a person
cargo velocity secure --json    # the security gate, before a push or a release
```

velocity:if workspace
Run these here, at the workspace's root. `find` reads the whole workspace. Name the application for
the rest: add `--config=<application>/Velocity.toml` to `check` and `secure`, and give `report` its
store, `<application>/.velocity-store`.

velocity:end workspace
`find` matches names and asks no compiler, so a place marked `?` is only possible and a few are
missed. Go through each place it lists after your edit. The check has the last word.

Finish when `ok` is `true`, and tell the person which traces are new or changed and what they
show.

`cargo velocity approve`, `rollback`, `bootstrap` over an accepted composition, an entry under
`[[outside]]`, accepting one under `[[effect_free]]`, the `[approval]` mode, `approvals --auto` and `approvals --retire`, `waive`,
accepting `[secure]` (the gate's threshold, severities and tools), a licence added to
`deny.toml`, and any
loosening of a policy, a guard, `[[modules]]`, `[[checks]]` or `clippy.toml` are a person's
decisions. Report the diff and the command instead. For a trace that is `missing` because you
removed or renamed its test on purpose, that is the `--retire` command `check` prints.

A file, network, process or clock call outside a binding fails the check
(`effects_without_port`). Put it behind a port and call it from a transition. Adding the file
to `[[outside]]` is not yours to do, and `check` reports it against what a person accepted.
Reading an environment variable or standard input anywhere but in `main.rs` fails it too: read it
there and hand on the value, or read it where the binding it configures is made.

A crate used outside a binding is named in `crates.unclassified`, and fails the check once a
person has accepted the project with `bootstrap`. If it reaches the outside
world, use it in a binding only. If it only computes, propose an `[[effect_free]]` entry with a
reason and tell the person, who accepts it.
