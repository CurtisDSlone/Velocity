# The store

Velocity keeps what it records in a directory of its own: objects that never change, and small
names that point at them. This page is for someone changing `velocity-store` or a crate that
writes to it. For what the store means to a person using Velocity see the guide's
[The store](../guide/store.md), and for the commands that read one see
[check.md](check.md#history-and-metrics).

The model is Git's, objects and refs. The store is not a Git repository, runs no `git`, and
needs none.

## Two kinds of store

| | The check store | A runtime ledger |
|---|---|---|
| Written by | `cargo velocity` | `StoreTransitionMonitor`, in a running application |
| Where | `.velocity-store` beside `Velocity.toml`, or `--store=<dir>` | the path the application opens |
| Holds | compositions, test results, traces, approvals, source, scans | the calls the monitor decided |
| Head | `feedback/latest` | `monitor-head` |

Both are written through the same crate, and `cargo velocity log` and `report` read either.
Keep them in two directories, and use one check store for each `Velocity.toml`.

## On disk

```text
.velocity-store/
  objects/
    3f/
      9a0c…            62 more hex digits: one object, whatever its kind
  refs/
    composition/current      64 hex digits and a newline
    feedback/latest
    approved-trace/<test>/<trace>
  logs/
    composition/current      one line for each value the ref has held
  refs.lock, ledger.lock   empty: what writers take a hold on
  rules.json           the lines of clippy.toml and [[checks]] at the last check
  cache/               may be deleted at any time; `check` rebuilds it
```

A ledger can be copied or moved while nothing is writing to it, and opens where it is put.

```mermaid
flowchart LR
  subgraph refs["refs: names that move"]
    latest["feedback/latest"]
    approved["approved-trace/examples/sends"]
    accepted["composition/accepted"]
  end
  subgraph objects["objects: never change"]
    rev2["check revision"]
    rev1["check revision before it"]
    result["verification result"]
    trace["trace"]
    approval["trace approval"]
    composition["composition"]
  end
  latest --> rev2
  rev2 -- previous --> rev1
  rev2 --> result
  rev2 --> composition
  result --> trace
  approved --> approval
  approval --> trace
  accepted --> composition
```

## Objects

One object is one file: an envelope around a JSON payload.

| Bytes | Content |
|---|---|
| 4 | `VSTO` |
| 1 | the envelope's format, `1` |
| 1 | the object's kind |
| 4 | the payload's length, big-endian |
| the rest | the payload, at most 16 MiB |

An object's ID is the SHA-256 of the whole envelope, kind included, so the same payload under
two kinds is two objects. The kind is inside the file and not in its path. Reading an object
checks the envelope and recomputes the hash, and a file that does not match is an error.

| Kind | What it holds |
|---|---|
| `Composition` | the components, ports, bindings, guards and contracts of an application |
| `Policy` | the policies a composition was built with |
| `BuildProvenance` | what a test binary was built from, as far as it changes a result |
| `SourceBlob`, `SourceTree` | the files a check or a checkpoint saw |
| `VerificationResult` | one test's or check's result, with its key and traces |
| `Trace` | one trace's text |
| `TraceApproval` | who accepted a trace, or retired one; also the switch for automatic approval |
| `Checkpoint` | one revision of check history: what `feedback/latest` points at |
| `Manifest` | records told apart by their own `kind` field: accepted `[[outside]]` entries, a security run, what `[secure]` was accepted as, a waiver |
| `Request`, `Outcome`, `State`, `Receipt`, `IdempotencyIndex`, `TransitionCommit` | one decided call in a ledger; see [below](#what-one-transition-writes) |
| `CarryForward` | a person's acceptance of changed rules for a ledger |

The numbers of `Component`, `Port`, `Binding`, `Fixture` and `TestRegistration` are reserved in
the format and nothing writes them: a composition holds its components, ports and bindings
itself. Never give a kind's number to another kind.

## Refs

| Ref | Points at |
|---|---|
| `composition/current` | the composition in use: the last one a check saw, and once a person has accepted one, that one |
| `composition/accepted` | the one a person accepted with `bootstrap` |
| `outside/accepted` | the `[[outside]]` entries accepted with it |
| `effect_free/accepted` | the `[[effect_free]]` entries accepted with it |
| `rules/accepted` | the lines of `clippy.toml` and `[[checks]]` accepted with it, and what switches the lists off |
| `feedback/latest` | the newest check revision |
| `verification/<test>` | the last stored result of a test or check |
| `approved-trace/<test>/<trace>` | the approval in force for a trace, or its retirement |
| `approval/auto` | whether a person has turned automatic approval on |
| `security/run`, `security/accepted`, `security/waiver/<finding>` | the security gate's; see [secure.md](secure.md) |
| `monitor-head` | the newest commit of a ledger |
| `state-head`, `idempotency-head` | the state and idempotency objects that commit names |
| `active-policy` | the policies that govern the ledger now |

A ref is never deleted. Each move adds a line to the ref's log, `<old or -> <new> <seconds>`,
which is what `log`, `diff` and `rollback` read. The log is not signed. `rollback` gives a ref
one more value. It refuses `feedback/latest` and the last three rows above: evidence only moves
forward.

## How a write reaches the disk

1. Write the object to a temporary file beside its place, sync it, and rename it there. An
   object that is already there is checked and left.
2. Take the system's lock on `refs.lock`, and wait for it. It keeps two writers apart, and goes
   when its process ends.
3. Compare the ref with the value the writer expected. Another value is a conflict, and
   nothing is written.
4. Write the new value to a temporary file, sync it, rename it over the ref, and add the
   log's line.
5. Let go of the lock. The file stays: removing it while another writer waits would let two in.

Objects go first and refs last, so a ref never names an object that is not there. Objects are
safe to write twice. The ref is the one place where writers meet.

What this does not do:

- **Directories are not synced.** A power cut soon after a rename can lose it on a file system
  that needs that.
- **An older Velocity is not kept out.** Up to 0.1.0 a writer made `<ref>.lock` beside the ref, and
  one that was killed left it there. This version passes over such a file, and that one does not
  look at `refs.lock`. Do not let both write to one store at the same time.
- **A power cut can lose the call that was running.** The note of it in `ledger.lock` is not synced.
  A process that is only killed leaves the note, and the call is recorded from it.
- **Nothing is collected.** Objects no ref reaches stay until the store is deleted.

A ledger's three heads move one at a time, `monitor-head` first. The commit it names says what the
others are to hold, so when a process is killed between two of those moves, the next open finishes
them. It does so only when each holds what the commit before says. Anything else is refused, with
`state-head disagrees with monitor head` or the same for `idempotency-head`.

`StoreTransitionMonitor` takes `ledger.lock` for the whole of a call, before the binding runs, so
that what acts can be recorded: see [monitor.md](monitor.md#the-two-monitors). While the body runs
the file holds the request as JSON: names and hashes, no input. It is empty otherwise. A file that is
not empty and that nobody holds is from a process that was killed in a call. The next open appends that
call to the ledger and empties the file. If the ledger has the request already, or the text is cut
short, which means the body had not begun, it only empties it.

## What one transition writes

```mermaid
flowchart RL
  head(["monitor-head"]) --> c3
  c3["commit 3"] -- parent --> c2["commit 2"] -- parent --> c1["commit 1"]
  c3 --> request["request"]
  c3 --> outcome["outcome"]
  c3 --> receipt["receipt"]
  c3 --> state["state summary"]
  c3 --> idem["idempotency record"]
  c3 --> policy["policies"]
  c3 --> composition["composition"]
  sh(["state-head"]) --> state
  ih(["idempotency-head"]) --> idem
```

A transition commit names its parent, the policies, the composition, the request, the outcome,
the receipt, the state and the idempotency object. It carries a format number in
`pipeline_version`.

| Format | State object | Idempotency object | Cost of one transition |
|---|---|---|---|
| 3 | the whole monitor, every event included | the whole index | grows with the ledger, so a ledger grew with the square of its length |
| 4 | a summary: component states, budgets used, the chain's head and the state version. No events, and no policies, which the commit names by their own object | the one record this transition made, or none | the same however long the ledger is |
| 5 | as in 4 | as in 4 | as in 4. Used only for a commit that records an [interrupted call](monitor.md#after-a-program-is-killed), whose outcome a reader of format 4 does not know |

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

A call that was denied is an event like any other, and is committed.

## Carrying a ledger forward

`monitor-head` may point at a `CarryForward` in place of a transition commit. It records a
person's acceptance of changed policies or contracts: the commit before it, the policies and
composition before and after, the whole state and index, who accepted, why, and the change as
it was shown. Verification walks both kinds, and switches the governing policies when it passes
one. See [monitor.md](monitor.md#when-a-ledgers-rules-change).

## Approvals

- **A person's approval** is a `TraceApproval` with the trace, who approved and what it
  replaced. The time is in the ref's log.
- **An automatic one**, written by a passing check under `[approval] mode = "auto"`, also has
  `automatic: true` and `check`, the revision it came from. A check revision records
  `approval_mode` only when it ran with `auto` in effect. `approval/auto` holds
  `{auto, by, previous}` under the same object kind. See
  [check.md](check.md#automatic-approval).
- **A retired baseline** is one more value of `approved-trace/<test>/<trace>`: an approval with
  `retired: true`, the retired `trace`, who retired it as `approver`, the approval it replaces
  as `previous`, and the `check` that showed it missing. The trace has no baseline while its
  ref holds that, and `rollback` puts the baseline back. See
  [check.md](check.md#retiring-a-baseline).

Fields were added this way, and not by changing a kind, so that a store written before them
reads as it is. An approval with neither field is a person's and in force. A Velocity from
before retirement reads one as an approval still in force, and reports the trace missing
again.

## Signing a head

`StoreTransitionMonitor::sign_checkpoint` signs the head, the active policies and the sequence
number with an ed25519 key, and `verify_checkpoint` checks a signature against the store. A
chain shows that nothing inside it was changed. It cannot show that its newest entries were
removed: for that, keep a signed checkpoint somewhere the application cannot write. Velocity
does not keep one for you.

## What a store cannot promise

A call to another service and a move of a ref are two events, and no store can make them one.
A program can stop after a message was sent and before that was recorded. So bindings that reach
outside need what they always did: an idempotency key the other side honours, its receipt, and
an honest `unknown` when neither can be had. See
[monitor.md](monitor.md#after-an-unknown-outcome).

## Looking inside

```sh
cargo velocity log <dir>                             # every ref and when it last moved
cargo velocity log <dir> composition/accepted        # the values one ref has held
cargo run -p velocity-store -- refs <dir>            # every ref and its object
cargo run -p velocity-store -- verify <dir>          # that each ref's object is intact
cargo run -p velocity-store -- show <dir> <hash>     # one object's kind and size
```

`velocity-store` creates the directory it is given when there is none, so check the path.
