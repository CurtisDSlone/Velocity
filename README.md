# Velocity

**[Read the guide](docs/guide/README.md)** · [Install](docs/guide/install.md) · [Your first program](docs/guide/first-program.md) · [Commands](docs/guide/commands.md) · [What changed](CHANGELOG.md)

Velocity is an agent-first framework for building Rust programs. AI writes the code. Velocity gets
it to software you can trust, faster.

It gives the agent a fast check to iterate against, and a monitor that enforces the program's
contracts while it runs and keeps proof of what it did.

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
  gives the lines that differ from the baseline: the run a person approved, or under automatic
  approval the last passing one. So a regression is a diff, with no assertion written for it.
- **What is missing?** A transition with no policy, a transition no test crosses, a test that
  never reached the monitor, a port opened around the monitor, a direct file, network, process,
  clock or environment call outside a binding (which fails the check), a file a test reads that nothing
  counts as an input: each is listed, with what to do next.

The report is JSON with a `next` list, most pressing first. The agent follows it until `ok` is
true. No model grades the result.

## The monitor

The monitor is in the program, in tests and in production alike. Before a transition's body
runs, it checks, in order:

1. the composition names a binding for the port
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
- **What an agent cannot do.** It cannot approve its own traces, accept its own wiring, declare
  a place outside the monitor, switch automatic approval on, retire a baseline or roll history
  back: those commands refuse to run without a person at a terminal. Where a person has
  switched automatic approval on for a store, a passing check sets baselines itself and lists
  them for review.
- **A security gate beside the check.** `cargo velocity secure` runs dependency, secret and code
  scanners and keeps what they found. Only a person can waive a finding, for a time.
- **A ledger that lasts.** A program that must remember keeps its history in a local store,
  with log, diff, rollback and source recovery. No git required.

## Speed and size

Measured on one machine; [docs/performance.md](docs/performance.md) has the machine, the
method and the commands. None of these is a comparison with another tool.

| What | Measured |
|---|---|
| Check, nothing changed, an application of 28,377 lines | 0.09 s |
| Check after a one-line edit, same application | 2.5 s, of which 1.8 s is the build and 0.35 s the tests |
| Check, nothing changed, new project | 0.02 s |
| First check of a new project, empty `target/` | 5.4 s |
| One transition through the in-memory monitor | 6 µs |
| One transition through the store-backed monitor, synced to disk | 17 to 22 ms |
| Ledger of 10,000 transitions | 23.1 MB |
| Opening that ledger and verifying it | about 0.25 s |
| Release binary of a new project | 1.36 MB, 1.08 MB stripped |
| Velocity's share of that binary's code | 240 KiB of 770 KiB |

Where the speed comes from:

- **Reuse by content.** A test's pass is stored against a hash of its inputs. Unchanged inputs
  mean a stored pass, not a rerun.
- **One build, read once.** The composition is read from the test binary, which `check` builds
  once and starts itself for the tests. A pass depends on the files that build read, so
  editing a README reruns nothing. Cargo's metadata and the source scans are cached between
  checks.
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
in use, and every line of the record says which one that was.

## Start

You need Linux, and Rust 1.92 or later with `rustfmt` and `clippy`. Nothing is tested on macOS or
Windows yet. Velocity is installed from this repository; it is not on crates.io:

```text
curl -fsSL https://github.com/CurtisDSlone/Velocity/releases/latest/download/install.sh | sh
cargo velocity new mailroom
cd mailroom
cargo velocity check
```

[install.sh](install.sh) downloads the program of the latest release for Linux x86_64, checks its checksum
and puts it in cargo's `bin` directory. To build it yourself instead:

```text
cargo install --locked --git https://github.com/CurtisDSlone/Velocity --tag v0.2.0 cargo-velocity
```

The project depends on the `velocity` crate from this repository at the same tag.

The first check builds the project; later ones reuse what has not changed.
The [user guide](docs/guide/README.md) goes on from here: one program built step by step, then the
ideas, how to do each thing, and every command.

`new` creates a project that builds, passes its tests and passes `check`. It also copies in the
agent skill, [skills/velocity/](skills/velocity/SKILL.md), which is what a coding agent reads to
work in a Velocity application: a short entry file, references for each subject, and example
programs the tests keep passing. An `AGENTS.md` and a `CLAUDE.md` in the new project route an agent to
it.

## Documentation

| Read | For |
|---|---|
| [the user guide](docs/guide/README.md) | start here: a first program, the ideas behind it, how-tos, and pages to look things up in |
| [skills/velocity/](skills/velocity/SKILL.md) | instructions for coding agents, with references and example programs |
| [CONTRIBUTING.md](CONTRIBUTING.md) | changing Velocity itself: a map of the crates, the checks, what a change needs |
| [AGENTS.md](AGENTS.md) | where a coding agent working in this repository should look for what. `CLAUDE.md` includes it |
| [docs/annotations.md](docs/annotations.md) | every attribute: `#[component]`, `#[transition]`, `#[state]`, `#[binding]`, `#[velocity::composition]`, `#[velocity::test]`, `#[velocity::replay]`, `#[velocity::fake]` |
| [docs/check.md](docs/check.md) | the check loop, the report, traces and approval, history, metrics, scaffolding, `Velocity.toml`, all commands |
| [docs/monitor.md](docs/monitor.md) | what the monitor checks, policy files, the two monitors, carrying a ledger forward |
| [docs/specs.md](docs/specs.md) | specs, `cargo velocity spec` |
| [docs/contracts.md](docs/contracts.md) | state contracts, read-only transitions, the graph, invariants |
| [docs/testing.md](docs/testing.md) | writing tests, the generated suite, replay bindings, streams |
| [docs/report.md](docs/report.md) | `cargo velocity report`: one HTML page of what a store records, for a person |
| [docs/secure.md](docs/secure.md) | `cargo velocity secure`: the security gate, its scanners, findings and waivers |
| [docs/recovery.md](docs/recovery.md) | source checkpoints, diagnosis of a failed check, restoring files |
| [docs/store.md](docs/store.md) | the content-addressed store behind all of it |
| [docs/performance.md](docs/performance.md) | measured times and sizes: the check, the test suites, a new project, one transition through each monitor |
| [docs/comparison.md](docs/comparison.md) | where Velocity sits beside plain Rust and proof-oriented languages |
| [docs/bugs.md](docs/bugs.md) | known bugs and how to get round them |
| [SECURITY.md](SECURITY.md) | reporting a vulnerability, what is protected, and the bill of materials and security report of each release |

## Crates

| Crate | What it is |
|---|---|
| `velocity` | what an application depends on: the runtime types and the attributes |
| `velocity-core` | transitions, policies, the monitor and its two hosts, descriptors |
| `velocity-macros` | the attributes |
| `velocity-contract` | state contracts and their analysis, and the reader of policy files |
| `velocity-store` | immutable objects, refs and their history |
| `velocity-search` | finds the code that does a thing, in any language: BM25 over declarations and files, and a map of what uses what |
| `velocity-find` | that search as a program of its own, which `cargo velocity find` runs |
| `velocity-test` | the generated behavioral suite, replay streams, interruption |
| `cargo-velocity` | the `cargo velocity` command |

## Examples

| Example | Shows |
|---|---|
| [control-room](examples/control-room/) | an agent proposing shell, file and web actions, each a governed transition |
| [shipyard](examples/shipyard/) | a release pipeline with production and replay compositions over the same components |
| [fetcher](examples/fetcher/) | the smallest case of binding a cargo crate to a port, with a generated replay |
| [streaming](examples/streaming/) | async transitions, cancellation, interrupted calls |
| [release-checklist](examples/release-checklist/) | a UI button as a governed transition |
| [ui](examples/ui/) | an example library for headless, traceable interfaces. Not part of the framework |
| [bootstrap-app](examples/bootstrap-app/) | the first end-to-end app: a signer behind a port, a store-backed monitor |
| [file-workflow](examples/file-workflow/) | a test-only comparison of handwritten, contract-driven and reducer-driven batches under one monitor |
| [remediation-workflow](examples/remediation-workflow/) | a synthetic service remediation where every driver suspends on an unknown restart outcome |

## What it does not do

- It does not check production bindings. A replay can pass every test while the real binding is
  wrong.
- Code that reaches the outside world with no port at all fails the check only where it is
  named: a source scan knows the standard library's and tokio's file, network, process and
  clock calls, environment variables and standard input, and a project's `clippy.toml` forbids the calls it lists. What a dependency does
  inside itself is not seen.
- It is not a theorem prover. A contract is enforced on the calls that happen and checked over
  the declared state graph; nothing is proved for every possible input.
- The monitor is in-process. It makes effects explicit, tested and recorded; it is not a sandbox.
- Sharing approvals between machines, signed history and an external
  witness for the ledger are not built.

## Working on Velocity itself

```text
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo run -q -p cargo-velocity -- check --config=skills/velocity/examples/Velocity.toml
cargo run -q -p cargo-velocity -- check        # the dependency gate; needs cargo-deny
python3 docs/guide-page/make.py --check        # the HTML guides are current and their links resolve
```

Every example has its own check, with `--config=examples/<name>/Velocity.toml`.
[AGENTS.md](AGENTS.md) says where to look for what.

## Licence

Velocity is under the MIT licence in [LICENSE](LICENSE). An application you build with Velocity is
yours, under whatever terms you choose.
