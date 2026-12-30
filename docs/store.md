# Velocity Store

*This page describes the store's model. For the commands that read it, see [check.md](check.md#history-and-metrics).*

Velocity's target persistence model is a Git-style content-addressed object store with a small set of mutable references.

It is inspired by Git's object/ref model. It is not a Git repository, does not shell out to `git`, and does not use Git commits as the monitor transaction path.

## Why This Model

Velocity already identifies its important inputs and outputs by content:

- Policy bundles.
- Component declarations and dependency ports.
- Production, test, fake, replay, and known-vector bindings.
- Transition manifests.
- Artifact and dependency provenance.
- Test fixtures and simulation traces.
- Verification results.
- State snapshots.
- Transition events, receipts, and checkpoints.

One object model can serve runtime evidence and incremental agent verification. A relational state database plus a separate test-result cache would split one dependency graph into two unrelated persistence systems.

## Objects And Refs

Every stored object has a type tag, canonical typed encoding, and full cryptographic digest.

```text
object_id = H(object_kind, canonical_object_bytes)
```

Objects are immutable and addressed by their digest:

```text
objects/
  component/<hash>
  binding/<hash>
  policy/<hash>
  manifest/<hash>
  artifact/<hash>
  state/<hash>
  request/<hash>
  outcome/<hash>
  event/<hash>
  receipt/<hash>
  verification/<hash>
  checkpoint/<hash>
```

Refs are small mutable names that point to immutable objects:

```text
refs/
  composition/current
  active-policy
  monitor-head
  state-head
  idempotency-head
  verification/<artifact-or-workspace>
```

The monitor is initially a single writer. It publishes all needed immutable objects first, then advances a ref atomically.

## Transition Commit

A governed effect produces a commit-like transition object:

```text
TransitionCommit {
  parent_commit: Hash,
  parent_state: Hash,
  policy: Hash,
  artifact: Hash,
  request: Hash,
  outcome: Hash,
  next_state: Hash,
  receipt: Hash,
  pipeline_version: Version,
}
```

`refs/monitor-head` identifies the current committed transition. `refs/state-head` identifies the state object that commit names, and `refs/idempotency-head` the idempotency object it names. What those two objects hold depends on the commit's format: see [What one transition writes](#what-one-transition-writes). A receipt points to the transition commit that authorized and recorded it.

The monitor advances a ref with compare-and-swap semantics:

```text
advance_ref(
  name = "monitor-head",
  expected = old_commit,
  next = new_commit,
)
```

If the expected head no longer matches, the monitor reports a conflict rather than treating a stale request as current.

## Publication Discipline

For local filesystems, v0.1 store publication should use:

1. Write canonical object bytes to a temporary file in the target object directory.
2. Flush object bytes and atomically rename to its content-addressed location.
3. Read/verify an existing object if the target already exists.
4. Lock the ref or run under the single-writer monitor lock.
5. Compare the current ref with the expected value.
6. Atomically replace the ref only after every referenced object is durable.
7. Flush the containing directory where platform support permits.

This is the Git-style part: immutable objects are safe to share and deduplicate; mutable refs are the only synchronization point.

## Incremental Verification

The same store records verification results:

```text
VerificationResult {
  manifest: Hash,
  policy: Hash,
  fixture: Hash,
  component_binding: Hash,
  adapter_contract: Hash,
  test_or_model: Hash,
  toolchain: Hash,
  result: Passed | Failed,
  trace: Option<Hash>,
}
```

`cargo-velocity` reuses a result only when every referenced object hash matches. When a component, crate binding, manifest, policy, fixture, or adapter contract changes, it walks reverse dependency objects to compute the conservative affected verification slice.

This makes runtime evidence and agent feedback use one provenance model.

## Diffs

The object graph is authoritative. Textual and semantic diffs are derived views.

For example, a policy diff should report authority changes rather than merely YAML line changes:

```text
Changed: finance.invoice-send
  request limit: 1 -> 10
  required approval: finance-send -> removed
  allowed path: /v1/invoices/send -> /v1/*
```

Likewise, a transition manifest diff can identify an added capability, an expanded destination class, or removed test coverage.

## Checkpoints And Retention

A checkpoint signs or otherwise externally commits a specific `monitor-head` object, policy hash, store format version, and timestamp.

```text
Checkpoint {
  monitor_head: Hash,
  active_policy: Hash,
  store_version: Version,
  timestamp: Timestamp,
  signature: Signature,
}
```

The checkpoint must be retained outside the monitor's mutable store. This detects tail deletion; a local chain head without an external commitment does not.

Garbage collection starts from refs and retained checkpoints, walks reachable objects, and deletes only unreachable objects after an explicit retention period. No garbage collection occurs on the authorization path.

## Injected Dependencies And Remote Effects

Velocity is not an HTTP, TLS, cloud, database, or crypto implementation. A component depends on a typed port and composition selects a crate-backed implementation for production or a fake/vector/replay implementation for tests.

```text
ReleaseService
  requires: Signer

production binding: AwsLcSigner
test binding: KnownVectorSigner
transition: release.sign.v1
```

The store commits the selected component binding beside the transition manifest and verification result. A change from one crypto crate adapter to another invalidates only transitions, fixtures, and tests reachable through that binding.

The object store makes local policy state and evidence commits atomic. It cannot atomically commit an arbitrary remote HTTP effect with the local ref update.

Remote adapters still require:

- Idempotency keys.
- Provider receipts.
- Explicit `unknown` outcomes.
- Reconciliation transitions.
- State/version conflict handling.

## Current Prototype

`velocity-store` now implements versioned object envelopes, SHA-256 object IDs, verified immutable publication, validated ref names, single-host compare-and-swap refs, and inspection commands. `StoreTransitionMonitor` in `velocity-core` publishes immutable policy, request, outcome, state, receipt, transition-commit, and idempotency-index objects before moving `monitor-head`, `state-head`, and `idempotency-head` refs. It can graph-walk verify every object reachable from `monitor-head` and sign a checkpoint over the active policy and committed head. Persisting that signed checkpoint to an external witness is the next deployment step.

Since then the store has gained:

- **Ref history.** Every value a ref has held is kept in a log beside the refs, which is what
  `cargo velocity log`, `diff` and `rollback` read. The log is not signed.
- **Source objects.** `SourceBlob` and `SourceTree` hold the files a check ran against. See
  [recovery.md](recovery.md#checkpoints).
- **Carry-forward commits.** `monitor-head` may point at a `CarryForward` object in place of a
  transition commit. It records a person's acceptance of changed policies or contracts, with
  the policy and composition before and after. Verification walks both kinds and switches the
  governing policy when it passes one. See
  [monitor.md](monitor.md#when-a-ledgers-rules-change).
- **A cache directory.** `<store>/cache/` holds files `check` may delete and rebuild at any
  time: `composition.json`, `workspace.json`, `checks.json` and `effects.json`. It is not part
  of the object graph.
- **An append-only ledger (format 4).** See below.

## What one transition writes

A transition commit carries a format number in `pipeline_version`.

| Format | State object | Idempotency object | Cost of one transition |
|---|---|---|---|
| 3 | the whole monitor, every event included | the whole index | grows with the ledger, so a ledger grew with the square of its length |
| 4 | a summary: component states, budgets used, the chain's head and the state version. No events, and no policies, which the commit names by their own object | the one record this transition made, or none | the same however long the ledger is |

In format 4 the events are not stored twice. Each commit already names its request, outcome and
receipt, and an event is those three with the hash of the event before it. Opening a ledger
walks the commits back from `monitor-head`, puts the events and idempotency records back in
order, and then verifies the chain as before: every hash is recomputed, the states are replayed
against the contracts, and the summary's head must be where the chain ends.

The walk stops at the first object that carries everything up to itself: a format 3 commit, or
a `CarryForward`, which always stores the whole state and the whole index. So:

- **A ledger written in format 3 opens as it is and goes on in format 4.** Nothing is
  converted and nobody is asked. The first format 4 commit after a format 3 one is the record
  of the change.
- **A Velocity from before format 4 refuses a ledger that has a format 4 commit at its head.**
  It reads the summary as a whole state, finds no events, and fails verification. It does not
  read the ledger wrongly.
- **A format newer than this Velocity knows is refused by name.**

Opening reads four small objects for each transition since the last object that carries
everything, so the time to open grows with that count. [performance.md](performance.md) has
the measurement. `verify_store` walks every commit in either format.
