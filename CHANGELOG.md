# Changelog

What changed in each release, newest first. Versions follow [Semantic Versioning](https://semver.org).
Before 1.0 a minor version may break anything: the attributes, `Velocity.toml`, the report
`check` prints and the store's format. A store written by one 0.x version is not promised to
open in the next.

## Unreleased

## 0.2.0

An agent gets answers faster and about more: what a change reaches, where the
code for a thing is, what the program is meant to do. A record of what a program did is harder to
lose and harder to get wrong. And there is a user guide.

### Coming from 0.1.0

Change the tag in your `Cargo.toml` to `v0.2.0`, install the command again at that tag, and run
`cargo velocity check`. For the new agent skill, delete `.claude/skills/velocity/` and run
`cargo velocity skill .`, which writes over nothing that is there. A store and a ledger from 0.1.0 open as
they are. These can stop a project that passed:

- **A direct effect with no port fails the check.** It was only listed. That is the file system, the
  network, a process, the clock or random numbers outside a binding, and an environment variable or
  standard input read anywhere but in the file the program starts in. Move it into a binding. Code
  that has to stay outside is declared under `[[outside]]`, which a person accepts.
- **A key that `Velocity.toml` does not know is an error.** A misspelt one was passed over.
- **A file in `velocity/policies/` that is no policy is a compile error,** and two policies for one
  transition fail the check. Both used to panic when the program started.
- **A file that a test reads while it runs goes under `inputs`** in its `[[tests]]` entry. A stored pass
  now depends on what the test was built from, not on the whole package. `unlisted_reads` in the report
  names the ones that are missing.
- **`Outcome` has a new variant, `Interrupted`,** so a `match` over it needs an arm.
- **Some traces read differently** and are `changed` once where a person had approved them: of a
  component built with another binding than its composition names, of a failing call under
  `trace: hashes`, and of a test that catches a panic from a transition.
- **A wrong command line exits with 2,** where some commands exited with 1.
- **Do not let 0.1.0 and 0.2.0 write to one store at the same time.** Neither sees the other's lock.
  Once a ledger holds an interrupted call, 0.1.0 refuses to open it.

### Added

- **A built program for Linux x86_64** with each release, and [install.sh](install.sh), which downloads it,
  checks its checksum and installs it. Building it with `cargo install` works as before.
- **`cargo velocity --version`** prints the version.
- **A user guide,** [docs/guide/](docs/guide/README.md): a first program, the ideas with drawings, how to do each
  thing, and every command, attribute, policy key and refusal. Each page is Markdown and HTML.
- **`cargo velocity find`** finds the code that does a thing, in any language, from plain words. Its code
  map says what uses a name and what a change to it may reach: `--callers`, `--uses`, `--impact`,
  `--explain`. Links are matched by name, and it says when one is only possible. `velocity-find` is the
  same search as a program that needs nothing else of Velocity.
- **`cargo velocity secure`,** a security gate beside the check: advisories, licences, a bill of
  materials, secrets in source and in traces, crypto, `unsafe`, and the release profile. `waive` lets a
  person pass a finding for a time, `findings` lists them, and `[[secure.tools]]` adds a scanner once a
  person accepts it. It maps what it finds to NIST SP 800-218.
- **`cargo velocity report`** writes what a store records as one HTML page, for a person.
- **`cargo velocity spec`** compares what a component is meant to do, in `velocity/specs/`, with what it
  declares and what its tests showed. `--design` finds rules that do not hold before there is code.
- **`plan`, `describe`, `dependencies` and `impact`** answer questions about a program without running it.
- **Automatic approval,** off until a person turns it on for a store at a terminal. A passing check then
  sets baselines itself and lists them for review. A person can also retire the baseline of a test that is
  gone.
- **Crates are classified.** `check` names a crate used outside a binding that nobody has said is free of
  effects. An agent may propose an `[[effect_free]]` entry, and a person accepts it. It fails a check
  only once a person has accepted a list.
- **`check` says more:** what each component needs and when that changes, in words; which rule against
  direct effects has been loosened since a person accepted them; values in a trace that look like a
  credential; and what to write where the effect scan cannot follow a binding.
- `LocalTransitionMonitor::unresolved` and `StoreTransitionMonitor::unresolved` name the call whose
  unknown outcome holds a component. `velocity::export_record` and `export_record_to` hand a host's own
  record to a running check. A store-backed monitor can take on new stateless components.
- `cargo velocity new` writes a `deny.toml` with the four licences a new project's dependencies use, and
  `publish = false`. In a workspace it writes the skill, `AGENTS.md` and `CLAUDE.md` once, at the root.

### Changed

- **A call its program did not live to record is on the ledger,** as `interrupted`. It used to leave no
  sign. It counts against the budget, and the same request is not run again. A power cut can still lose one.
- **A store-backed monitor runs no call that it could not record afterwards.** The binding used to run
  first, and then the record failed.
- **A record names the binding that ran.** It named the one in the composition, whichever ran.
- **`check` builds once** and starts the test binaries itself, for a package with no doc-tests. Editing
  a README reruns nothing.
- `check --json` gives the compiler's errors in `error` when the code does not compile.
- `trace: hashes` covers the text of an error too, in a trace and in a report.
- `test --affected` says that nothing ran, and exits 2, when no test depends on what was named.
- The command line is checked whole before anything is read or created, so `metrics --json` no longer
  makes a directory of that name.
- A rejected call reads `transition rejected: ...` where it read `join point rejected: ...`.
- `#[transition]` no longer sets off Clippy's `too_many_arguments` by adding its own two.

### Fixed

- **With cargo 1.101, a stored pass depended on the whole package,** so any edit ran every test again, and
  `unlisted_reads` was empty. That cargo keeps what it builds in other places, which are now looked in.
- **`check --json` left out what the compiler said** where `CARGO_TERM_COLOR` is `always`, as in many a CI.
- A lock left by a killed program no longer stops a store, and a ledger whose program was killed between
  the moves of its heads opens.
- A new project's first check failed now and then in `lint`, with `No such file or directory`.
- Guards that join more than 20,000 joint states were called stuck at the edge of the walk. They are
  `bounded`: the check passes and says what was not walked. A mistake past the limit is not found.
  Walking them is faster: 0.4 s where a composition of fifteen components took 24.7 s.
- `recover --apply` judged the files it put back by the build of those that had failed.
- The skill's description was cut in half, so an agent choosing a skill by it saw only the start.

## 0.1.0

The first public preview.

- **The monitor.** Every outside effect is a transition that passes policy, state contract and
  guards before it runs, and is recorded whether it ran or was refused.
- **Attributes.** `#[component]`, `#[transition]`, `#[binding]`, `#[state]`,
  `#[velocity::composition]`, `#[velocity::test]`, `#[velocity::fake]`, `#[velocity::replay]`.
- **Policies in YAML.** Approvals, budgets, and conditions on a transition's input.
- **State contracts.** Declared states, a generated behavioural suite, invariants and
  cross-component guards explored over the whole graph.
- **`cargo velocity check`.** Runs the tests whose inputs changed, compares each trace with the
  one a person approved, and runs the commands in `[[checks]]`.
- **The store.** Content-addressed objects and refs with history, diff, rollback, source
  checkpoints and recovery.
- **Scaffolding.** `cargo velocity new`, `add component` and `add transition`.
- **Module dependencies.** `[[modules]]` says what each module may name, and `check` fails
  outside it.

Known gaps: a step that must follow another is not declarable, a binding cannot be shared
between components, and `outside_monitor` has no async form.

Also in it, and listed as unreleased at the time:

- **The store-backed ledger is append-only (format 4).** A transition writes a summary of the
  state and the one idempotency record it made, where it used to write the whole monitor and
  the whole index, so a ledger no longer grows with the square of its length: 10,000
  transitions took 23.6 MB where 2,500 used to take 3.27 GB. A ledger written before this
  opens as it is and goes on in the new format. An earlier Velocity refuses a ledger this one
  has written to. Opening reads the commits back, 0.25 s for 10,000 of them. An accepted change
  (`carry_forward`) now stores a whole idempotency index and moves `idempotency-head` to it.
- **The agent skill is a directory.** `skills/velocity/` holds an entry file, six references and
  example programs. `cargo velocity new` and `cargo velocity skill` copy all of it into
  `.claude/skills/velocity/`, and `skill` writes nothing when any of those files is already
  there.
- **`new` writes `AGENTS.md` and `CLAUDE.md`** that route an agent to the skill. A project made
  inside a workspace that already has the skill gets neither, and no second copy of the skill.
  `skill` prints the step of pointing a project's own `AGENTS.md` or `CLAUDE.md` at it.
- **`new` outside a checkout of Velocity** writes a git dependency on the repository at the tag
  `v<version>` when `--velocity` is not given, now that the workspace names its repository.
- **`add component` and `add transition` write a budget only with `--limit` and an approval only
  with `--approval`.** `--limit` used to default to 10, and `requires` was always written. The
  test of a spent budget is generated only with a limit.
- **A generated component declares its port and transition IDs once as constants**, and leaves
  `policy` and `capability` out of the attribute, and `id` and `capabilities` out of the policy
  file, when they are the transition's ID without its version.
- **`check --json` prints a report when it stops early.** A check that cannot get as far as
  running anything prints `ok`, `error` and `next` on standard output, with the same text on
  standard error, and exits 1. Standard output used to be empty.
- **A `[[tests]]` entry that names a transition or binding the composition lacks** is reported
  with what to set in `Velocity.toml`.
