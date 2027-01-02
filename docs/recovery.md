# Checkpoints and recovery

`check` keeps a history of every run. With source capture switched on, each entry also holds
the source it ran against, so a failing change can be traced to the files that caused it and
those files put back. Nothing here needs git. The guide's [Recover](../guide/recover.md) walks
through it with a broken change.

| Section | What it covers |
|---|---|
| [Checkpoints](#checkpoints) | switching on source capture, history, restoring files by hand |
| [Recovery](#recovery) | reading the diagnosis of a failed check and applying a candidate repair |
| [Evolving a requirement](#evolving-a-requirement) | changing a contract on purpose, with a recorded reason |

## Checkpoints

Use one store per application. A normal check saves verification history
without copying source. Run checkpoint once in the application to enable
source capture for that store. Subsequent checks capture source automatically,
including failed tests that reach the report stage.

```sh
cargo velocity checkpoint --objective="Implement session recovery" --json
cargo velocity check --json
cargo velocity history .velocity-store --json
cargo velocity last-good .velocity-store --json
cargo velocity diff .velocity-store feedback/latest~1 feedback/latest --json
cargo velocity restore .velocity-store feedback/latest~1
```

The last command previews changes. To apply a selected path, name the revision, by
its ID or as a ref, and a filename relative to the source root.

```sh
cargo velocity restore .velocity-store "$revision" --path=src/lib.rs --apply
cargo velocity check --json
```

Repeat `--path` for several files. Omitting it selects every changed path
between the latest source checkpoint and the target, including file creations
and deletions. Preview those paths first. Already captured edits from different
authors cannot be distinguished. Use a path selection to preserve other work.

### Storage and scope

The store publishes immutable revisions by compare-and-swap on
`feedback/latest`. Each revision links its parent, objective, configuration
fingerprint, composition, policy hashes, test results, trace IDs and verdict.
Velocity stores each file as a `SourceBlob` and each sorted path, file ID
and permissions manifest as a `SourceTree`. Identical content shares one
object. The tree ID is part of the revision. Back up the entire store.
No Git executable, repository or commit is required.

The source root is the nearest ancestor of Velocity.toml with a Cargo.toml
containing a workspace table, falling back to the application directory.
Capture includes rs, toml, yaml, yml, json, lock, md, txt, sh and py files.
Local .velocityignore, .ignore and .gitignore patterns apply regardless of
tracking status. The walker skips the active store, .velocity-store, target,
node_modules, version control directories, source.git and names beginning
with .env. Exclude secrets before the first capture. Eligible file symlinks
are refused and directory symlinks are never followed. The store limits each
encoded object to 16 MiB. Files outside this scope need separate recovery.

A source difference between capture before and after verification prevents
publication. This cannot detect a transient change reverted during the run.
Use a single writer while verifying or restoring.

The earlier private Git prototype's revisions remain visible in history.
Their trees cannot be restored by this format. Keep the old store intact and
run checkpoint to establish a native recovery point. Only native source
revisions qualify for last-good.

### What history and restore do

History lists newest first. `last-good` selects the most recent passing
source revision matching the latest recorded configuration, composition and
policy entries. A successful current revision qualifies. Recheck after changing
requirements. A development pass does not certify review or full coverage.

Restore accepts a full Velocity revision ID or a reference such as
`feedback/latest~2` in this history. Run inside the original source root.
It compares each selected file with the latest checkpoint, refuses conflicts,
and validates target objects before replacing files. Each replacement is
staged beside its destination. A multi-file restore is not one atomic operation.
An interruption during application can leave a partially restored tree.
There is no forced overwrite. Recheck after applying to record the result.
The previous history remains intact. Runtime effects, approvals, budgets and
monitor state are never rewound by this command.

## Recovery

Use `checkpoint` to start [source capture](#checkpoints) while the
application is passing. Run each check from the same directory, with the
same configuration and store. A failing check that reaches the report stage
records its evidence, returns a nonzero status and includes a diagnosis.

```sh
cargo velocity checkpoint --json
# Make an implementation change.
cargo velocity check --json
cargo velocity diagnose .velocity-store --json
cargo velocity recover .velocity-store --json
```

The last two commands read history. The recovery preview adds `selected`
and `applied: false`. Use the full failed revision ID from the preview for
`--from`. Review the candidate against the objective. An agent can apply the
selection directly without approving traces.

```sh
cargo velocity recover .velocity-store --from="$revision" --apply --json
```

If several files qualify, name the intended paths relative to the source root.
Repeat `--path` as needed. A unique candidate is selected automatically.
There is no automatic fallback to the entire workspace.

```sh
cargo velocity recover .velocity-store --from="$revision" --path=src/task.rs --apply --json
```

### Reading the diagnosis

| Field | Meaning |
|---|---|
| classification | passed, observed_regression, failure_without_baseline, configuration_failure, obligations_changed, invariant_violation, invariant_inconclusive or recovered |
| revision, reason | The check this diagnosis is of, and the reason given with it |
| failures | Per-test transition, binding, first observed failure in the current streak (`first_observed`), `preceding_pass`, `changed_inputs` and `candidates` |
| invariants | Each invariant's finding at that check, whether it held or not |
| baseline | Most recent passing native source checkpoint within the same uninterrupted requirements history, when available for a failed test |
| candidates | Union of eligible files across the failed tests |
| obligation_changes | Configuration hash, policy, composition and contract differences against the parent, including previous and current rule values |
| actions | Applicable development actions. Review remains asynchronous. |

Search walks parents backwards. It stops when the configuration, composition,
contract hashes or policies differ. This is stricter than the historical
`last-good` lookup, which can find a matching checkpoint beyond an intervening
requirements change. The first observed failure only locates a boundary in
recorded tests. It cannot establish causality or find an unrecorded edit.

A candidate must be an existing Rust file modified across that test's failure
boundary and still different from the passing baseline, with unchanged mode.
Its path must fall within an explicit test input or a local package's src
directory, including local dependencies. Tests directories, policy directories,
hidden paths and build.rs are excluded. Recovery refuses configured policy
files and fixtures. New or deleted files, older checks without scope metadata
and changes outside those inputs may require direct repair. No live model is
involved in selection.

### Applying and rechecking

The command requires a current revision, checks live configuration and policies,
runs the application's composition command, and checks selected file contents
and permissions. It attempts to undo the selected replacements if the resulting
composition fails to build or changes declared obligations. Use a single writer.
File replacements are individually atomic. A process crash, a concurrent edit
or an I/O failure can leave a partial restore. Preview does not run live checks.

A completed recovery reruns all previously failing groups and uses the normal
input cache for the others. Its new revision records the failed revision,
baseline, selected paths and test IDs under `recovery`. A failing recheck stays
failed and keeps its evidence for further diagnosis. Inspect the new verdict,
coverage and behavioral differences before continuing. A setup error can
prevent publication of a report after files have been restored.

Recovery restores whole files. It cannot distinguish authors, undo external
effects or detect changes in intent embedded in implementation code. It never
moves a runtime ledger or accepts a baseline.

## Evolving a requirement

When the objective calls for a different contract, edit the declaration and
record the reason with the check. Prior checkpoints and their compositions
remain available for review through history and diff.

```sh
cargo velocity check --reason="Permit a second edit before verification" --json
cargo velocity history .velocity-store --json
cargo velocity diff .velocity-store feedback/latest~1 feedback/latest --json
```

A reason explains the change. It grants no authority. Recovery never rewrites
a contract to get a passing test.
