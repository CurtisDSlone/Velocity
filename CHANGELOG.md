# Changelog

What changed in each release, newest first. Versions follow [Semantic Versioning](https://semver.org).
Before 1.0 a minor version may break anything: the attributes, `Velocity.toml`, the report
`check` prints and the store's format. A store written by one 0.x version is not promised to
open in the next.

## Unreleased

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
