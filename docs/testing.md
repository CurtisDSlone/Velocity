# Testing

*The crate is `velocity-test`. For writing tests step by step see the guide's
[Test it](../guide/test-it.md).*

Tests run against a local monitor with fake or replay bindings, so they need no network, no
credentials and no clock. Each leaves a trace that `cargo velocity check` compares with the
approved one: approved by a person, or by a passing check where the project has turned on
[automatic approval](check.md#automatic-approval).

| Section | What it covers |
|---|---|
| [Writing a test](#writing-a-test) | `#[velocity::test]` |
| [Generated behavioral tests](#generated-behavioral-tests) | a suite derived from the state contract and policies |
| [Replay and fake bindings](#replay-and-fake-bindings) | test bindings generated from the port trait |
| [Deterministic streams](#deterministic-streams) | partial answers, stalls and interruption |

Keep tests deterministic. Traces are compared byte for byte, so give sessions fixed IDs and keep
timestamps, random values, process IDs and temporary paths out of transition inputs and outputs.
Do not make a test wait on real time: every check reruns the tests. A file a test reads while
it runs goes under `inputs` in its `[[tests]]` entry
([check.md](check.md#what-a-test-binary-was-built-from)).

## Writing a test

```rust
#[velocity::test]
fn a_letter_is_sent(monitor: &mut LocalTransitionMonitor, session: &mut Session) {
    let mailer = Mailer { mail: FakeMail };
    let invocation = session.invocation(monitor, "send").approved_by("editor");
    let receipt = mailer.mail_send(monitor, &invocation, "ada".into()).expect("allowed");
    assert_eq!(receipt.output, "queued");
}
```

The attribute builds the monitor from the application's composition and policies, and a session
whose ID is the test's name. [annotations.md](annotations.md#test) lists its options. Test the
refusals as well as the successful path: a missing approval, an illegal order, a spent budget.

## Generated behavioral tests

Add `velocity-test` as a development dependency. Build a `Suite` from the
same composition and policies as the application tests. Supply a fresh fake
or replay component and map transition IDs to actual methods with deterministic
inputs. The suite covers both sync and
async transitions.

```rust
let c = composition();
let policies = velocity::policies!();
let suite = velocity_test::Suite::new(&c, &policies, "Task")?
    .with_budget_steps(10);

let coverage = suite.verify(fixture, async |task, id, monitor, call| {
    match id {
        "task.edit.v1" => task.edit(monitor, call),
        "task.verify.v1" => task.verify(monitor, call).await,
        "task.complete.v1" => task.complete(monitor, call),
        _ => panic!("missing fixture for {id}"),
    }.map(|receipt| receipt.evidence)
}).await?;
```

For different return types, map to `receipt.evidence` in each arm. Derive input
values from the case or invocation so an exact retry supplies identical inputs.
Use the supplied monitor and invocation. A dispatch must perform one monitored
call. The suite needs exactly one policy for each transition, and rejects compositions listing
production bindings. It cannot
inspect arbitrary code in the fixture or dispatcher, so use test doubles there too.

### What runs

Inspect `suite.cases()` before executing. For each reachable state the suite
uses one shortest setup path from the initial state and tries each declared
transition. A stateless component gets one case per transition. Setup failure
is a test failure, including a path blocked by policy. The suite returns
unreachable state names separately. It does not search for alternative paths.

Every case uses a new local monitor and fixture. It checks version conflicts,
missing approval when one is required and the policy has no `unless`, the expected authorization or denial, resulting
state, evidence and ledger integrity. Applied probes also exercise exact
retries and conflicting reuse of the idempotency key. Test approvals are
values supplied to a local fixture. They do not approve development traces.

Budget checks use the configured limit. An already exhausted budget takes
precedence over an illegal source state. When the tested action consumes the
last call the suite tries one more. For stateless calls and self-loops,
`with_budget_steps(n)` permits up to n additional setup calls per case to
reach a limit. The default is zero extra setup calls. A limit beyond this
bound is left untested. Assert the returned counts for required coverage.

A component with four states and three transitions generates 12 state/action pairs. Five apply, six encounter
invalid states and one encounters an exhausted budget. Two additional budget
probes bring the total budget denials to three. The suite checks control flow
and receipts. Add application assertions for output values, domain side effects,
external workspace identity and recovery from actual failures.

A read-only transition is expected to apply from every reachable state with no version advance.
A policy with no `budgets` has no limit, so the suite makes no budget probe for it.

## Replay and fake bindings

`#[velocity::replay(port = PORT)]` on a port trait generates `Replay<Trait>`: a binding in
`replay` mode with one `on_<method>` per port method, each recording the next expected call and
its answer. A call that is not the next one recorded is refused.
[annotations.md](annotations.md#replay) has the details.
`#[velocity::fake(port = PORT)]` generates `Fake<Trait>`, which answers each method with a
closure the test supplies. An `async` method's closure returns a boxed future, so the fake can
await and act while it answers. See [annotations.md](annotations.md#fake). `ReplayStream` below
helps write such an answer.

## Deterministic streams

`ReplayStream::default().emit("partial").fail(PortFailure::Unknown(...))`
delivers a prefix and reports an uncertain outcome. Use `.stall()` instead
to suspend after the prefix. Await `.play(send)` in an async test binding.
The callback accepts each chunk and returns a future yielding
`Result<(), PortFailure>`. Successful playback returns the concatenated text.

`velocity_test::interrupt(future)` polls an owned future once and drops it.
It returns an error if the future finished. Use a controlled suspension and
assert the observed prefix or monitor event so the test proves where it stopped.

## A host's own record

A monitor leaves its trace behind by itself. A host that keeps a record of its own, such as a
front end's clicks and views, writes it to the same place with
`velocity::export_record(name, payload)`, where `payload` is the record as JSON. It writes
nothing when no check is running. `velocity::export_record_to(directory, name, payload)` writes
to a directory of your choice. The check stores the record and
compares it like any other trace. `examples/ui` does this in `Trace::export`.

## Traces of generated cases

Velocity caches configured test groups. Each generated case produces its own
monitor trace within that group. Reordering cases can change the numeric
suffixes on trace names. Compare the setup paths and decisions during review.
