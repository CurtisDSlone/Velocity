# Velocity

A Rust framework for building applications with coding agents. It gives the agent a fast check
to iterate against, and a monitor that enforces the program's contracts while it runs and keeps
proof of what it did.

An agent writes code quickly and then needs to know whether it is right. Reading its own diff
does not tell it, and asking another model is a second guess. Velocity gives it something that
is neither: a record of what the program did. Anything the program does to the outside world
is a **transition**. Every transition passes through a **monitor** that decides whether it may
run and writes down what happened. The agent runs one command and reads that record.

```rust
#[component]
impl<M: Mail> Mailer<M> {
    #[transition(id = "mail.send.v1", port = "mail.out")]
    pub fn mail_send(&self, to: String) -> Result<String, String> {
        self.mail.send(&to)
    }
}

#[velocity::test]
fn a_letter_is_sent(monitor: &mut LocalTransitionMonitor, session: &mut Session) {
    let mailer = Mailer { mail: FakeMail };
    let invocation = session.invocation(monitor, "send");
    mailer.mail_send(monitor, &invocation, "ada".into()).expect("allowed");
}
```

`cargo velocity check` runs that test and keeps the trace it left:

```text
#1 mail.send.v1 on Mailer.mail.out [FakeMail Fake] capability=mail.send approval=none -> applied
    in  {"to":"ada"}
    out "queued"
```

## The loop an agent works in

```text
edit  ->  cargo velocity check --json  ->  read what changed  ->  edit
```

The check answers the three things an agent needs after an edit:

- **Did it still pass?** Only the tests whose inputs changed run again. Stored passes are
  reused for the rest.
- **What did the behavior become?** Each test leaves a trace like the one above. The report
  gives the lines that differ from the last accepted run, so a regression is a diff, with no
  assertion written for it.
- **What is missing?** A transition with no policy, a transition no test crosses, a test that
  never reached the monitor, a port opened around the monitor: each is listed, with what to do
  next.

The report is JSON with a `next` list, most pressing first. The agent follows it until `ok` is
true. No model grades the result.

## The monitor

The monitor is in the program, in tests and in production alike. Before a transition's body
runs, it checks, in order:

1. the binding is the one the composition names
2. the call is not a replay of one already settled
3. the policy: the capability, the inputs it refuses, the approval presented, the budget
4. the component's state contract: this transition is allowed from the state it is in
5. the guards: conditions that read other components' states

Then it runs the body and settles the call as `applied`, `rejected` (the body failed), `denied`
(a rule refused it, and the body never ran) or `unknown` (it was cut off, and the component is
held until someone reconciles it).

The contract is declared beside the code, **enforced on every call at run time**, and each
decision is recorded in a ledger whose entries are linked by hash. That record is the proof of
behavior: what was asked, under which policy and approval, and what was decided. An entry
changed afterwards no longer matches the chain, and the ledger fails verification.

- **State contracts.** Declare a component's states and which transition moves between them.
  The monitor refuses the wrong order, a generated suite tests every state and transition, and
  invariants are checked over the whole graph.
- **Policy outside the code.** Approvals, budgets and refused inputs are YAML a person reviews.
- **What an agent cannot do.** It cannot approve its own traces, accept its own wiring or roll
  history back: those commands refuse to run without a person at a terminal.
- **A ledger that lasts.** A program that must remember keeps its history in a local store,
  with log, diff, rollback and source recovery. No git required.

## Speed and size

Measured on one machine; [docs/performance.md](docs/performance.md) has the machine, the
method and the commands. None of these is a comparison with another tool.

| What | Measured |
|---|---|
| Check, nothing changed, 9,100-line application | 0.06 s |
| Check after a one-line edit, same application | 2.5 s, of which 1.2 s is `rustc` and 1.2 s the tests |
| Check, nothing changed, new project | 0.07 s |
| First check of a new project, empty `target/` | 5.4 s |
| One transition through the in-memory monitor | 6 µs |
| One transition through the store-backed monitor, synced to disk | 16 to 17 ms |
| Ledger of 10,000 transitions | 23.6 MB |
| Opening that ledger and verifying it | about 0.25 s |
| Release binary of a new project | 1.36 MB, 1.08 MB stripped |
| Velocity's share of that binary's code | 240 KiB of 770 KiB |

Where the speed comes from:

- **Reuse by content.** A test's pass is stored against a hash of its inputs. Unchanged inputs
  mean a stored pass, not a rerun.
- **One build, read once.** The composition is compiled once per check and cargo's metadata is
  cached between checks.
- **Checks run side by side.** Lints and dependency checks run beside the tests, not after
  them.
- **An append-only ledger.** A transition writes what it added, not the whole history, so a
  store grows with the number of transitions.
- **No runtime of its own.** The attributes generate plain Rust at compile time, and ports are
  generic parameters. There is no daemon, no reflection and no second build system: Velocity
  runs `cargo` and `rustc`.

## The cargo ecosystem as it is

Velocity has no packages of its own. A crate from crates.io is bound to a port the application
owns, with a fake or replay binding beside it for tests. The composition names which binding is
in use, and the monitor refuses a call through any other.

## Start

You need Rust 1.92 or later, with `rustfmt` and `clippy`.

```text
git clone https://github.com/CurtisDSlone/Velocity
cd Velocity
cargo install --locked --path crates/cargo-velocity
cd ..                         # anywhere outside the checkout
cargo velocity new mailroom
cd mailroom
cargo velocity check
```

The first check builds the project; later ones reuse what has not changed.
`new` creates a project that builds, passes its tests and passes `check`. It also copies in the
agent skill, [skills/velocity/](skills/velocity/SKILL.md), which is what a coding agent reads to
work in a Velocity application: a short entry file, references for each subject, and example
programs the tests keep passing. An `AGENTS.md` and a `CLAUDE.md` in the new project route an agent to
it.

## Documentation

| Read | For |
|---|---|
| [skills/velocity/](skills/velocity/SKILL.md) | instructions for coding agents, with references and example programs |
| [AGENTS.md](AGENTS.md) | where a coding agent working in this repository should look for what. `CLAUDE.md` includes it |
| [docs/annotations.md](docs/annotations.md) | every attribute: `#[component]`, `#[transition]`, `#[state]`, `#[binding]`, `#[velocity::composition]`, `#[velocity::test]`, `#[velocity::replay]`, `#[velocity::fake]` |
| [docs/check.md](docs/check.md) | the check loop, the report, traces and approval, history, metrics, scaffolding, `Velocity.toml`, all commands |
| [docs/monitor.md](docs/monitor.md) | what the monitor checks, policy files, the two monitors, carrying a ledger forward |
| [docs/contracts.md](docs/contracts.md) | state contracts, read-only transitions, the graph, invariants |
| [docs/testing.md](docs/testing.md) | writing tests, the generated suite, replay bindings, streams |
| [docs/recovery.md](docs/recovery.md) | source checkpoints, diagnosis of a failed check, restoring files |
| [docs/store.md](docs/store.md) | the content-addressed store behind all of it |
| [docs/performance.md](docs/performance.md) | measured times and sizes: the check, a new project, one transition through each monitor, the ledger |
| [docs/comparison.md](docs/comparison.md) | where Velocity sits beside plain Rust and proof-oriented languages |

## Crates

| Crate | What it is |
|---|---|
| `velocity` | what an application depends on: the runtime types and the attributes |
| `velocity-core` | transitions, policies, the monitor and its two hosts, descriptors |
| `velocity-macros` | the attributes |
| `velocity-contract` | state contracts and their analysis |
| `velocity-store` | immutable objects, refs and their history |
| `velocity-test` | the generated behavioral suite, replay streams, interruption |
| `cargo-velocity` | the `cargo velocity` command |

## What it does not do

- It does not check production bindings. A replay can pass every test while the real binding is
  wrong.
- Code that reaches the outside world with no port at all is caught only where it is named: a
  source scan knows the standard library's file, network, process and clock calls, and a
  project's `clippy.toml` forbids the calls it lists. What a dependency does inside itself is
  not seen.
- It is not a theorem prover. A contract is enforced on the calls that happen and checked over
  the declared state graph; nothing is proved for every possible input.
- The monitor is in-process. It makes effects explicit, tested and recorded; it is not a sandbox.
- It is a v0.1 prototype. Sharing approvals between machines, signed history and an external
  witness for the ledger are not built.

## Working on Velocity itself

```text
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo run -q -p cargo-velocity -- check        # the dependency checks; needs cargo-deny
```

## Licence

Velocity is under the MIT licence in [LICENSE](LICENSE). An application you build with Velocity
is yours, under whatever terms you choose.
