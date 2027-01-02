# Tests

Every test file in [examples/src/](../examples/src/mailer.rs) is written this way.

## Writing a test

`#[velocity::test]` hands a test its monitor and session, so it does not build them:

```rust
#[velocity::test]
fn a_letter_is_sent(monitor: &mut LocalTransitionMonitor, session: &mut Session) {
    let desk = Mailer { mail: FakeMail };
    let invocation = session.invocation(monitor, "send").approved_by("editor");
    let receipt = desk.send(monitor, &invocation, "ada@example.test".to_owned()).expect("allowed");
    assert_eq!(receipt.output, "queued for ada@example.test");
}
```

- Ask for either parameter, both, or neither, in any order, by reference or by value (`mut monitor: LocalTransitionMonitor`).
- The monitor is built from `crate::composition::composition()` and the policy files in `velocity/policies/`. Name others with `#[velocity::test(composition = other(), policies = some_policies())]`.
- In an application with many tests or many policy files, give every test the one function that already holds them: `#[velocity::test(policies = crate::composition::policies())]`. Without it each test embeds every policy file in its own body, so one policy edit makes the compiler check and generate every test again.
- The session's ID is the test's name, so requests are the same on every run.
- For an `async fn`, put the runtime's attribute below it: `#[velocity::test]` then `#[tokio::test]`.
- A test that needs two monitors, or a store-backed one, builds them itself with `#[test]`.
- Under `cargo velocity check` the monitor records what it decided, so a test produces a trace without asserting on one.

## What to cover

- Each transition, at least once: `transitions_without_evidence` lists the ones no test crosses.
- The refusals as well as the successes: a missing approval, a spent budget, a call from the wrong state, a guard not met, an input the policy denies. Each is one line in a trace, and a person reads those lines to see what the application will not do.
- A body's own `Err` paths.

## Keeping a trace stable

Traces are compared byte for byte, so anything that varies between runs shows up as changed behavior.

- Fixed session IDs (the attribute gives one) and fixed inputs.
- No timestamps, random values, process IDs or temporary paths in a transition's inputs or outputs. Take a clock or a random source through a port and answer it from a replay.
- One line per error.
- A test of a binding itself, with no monitor in front of it, wraps the call in `velocity::outside_monitor(PORT, || { ... })`. That is what `outside_monitor` is for.
- A host that keeps a record of its own beside the monitor's, such as a front end's clicks and views, writes it with `velocity::export_record(name, payload)`, which does nothing when no check is running. `check` stores and compares it like any trace.

## The generated suite

`velocity-test` derives one case per transition per reachable state from a component's contract, and checks that each call is applied, denied or refused as the contract and the policies say. Add `velocity-test` and an async runtime as development dependencies:

```rust
#[tokio::test]
async fn generated_task_contract() {
    let composition = composition();
    let policies = policies();
    let suite = velocity_test::Suite::new(&composition, &policies, "Task").unwrap();
    let coverage = suite
        .verify(fixture, async |task, id, monitor, call| {
            match id {
                EDIT => task.edit(monitor, call, "notes.save".into()),
                VERIFY => task.verify(monitor, call, true),
                COMPLETE => task.complete(monitor, call),
                _ => panic!("missing fixture for {id}"),
            }
            .map(|receipt| receipt.evidence)
        })
        .await
        .unwrap();
    assert_eq!(coverage.applied, 5);
    assert_eq!(coverage.invalid_state, 6);
    assert!(coverage.unreachable.is_empty());
}
```

`fixture` returns a fresh component with fake or replay bindings. The dispatcher maps each transition ID to the real method with fixed inputs and returns the receipt's evidence. Assert the coverage counts you require, and assert domain effects separately: the suite checks control flow and receipts, not output values.

`velocity_test::ReplayStream` delivers a scripted prefix and then fails or stalls, and `velocity_test::interrupt(future)` polls a future once and drops it, for tests of partial responses and suspended calls.

## What a pass does and does not show

- It shows that each test passed. Only `unchanged` shows that the monitor recorded the same decisions as the baseline; a pass with `changed` or `unapproved` traces shows new behavior that you still have to read.
- It does not check the production bindings. A replay binding can pass every test while the real one is wrong, so say so when you have changed a production binding and nothing has exercised it.
- It does not prove nothing reaches the outside world without a port. A pass shows that the code outside bindings and tests makes none of the calls `check` reads for (`std::fs`, `std::net`, `std::process::Command`, their `tokio` equivalents, `Instant::now`, `SystemTime::now`, `RandomState`, and outside `main.rs` environment variables and standard input: any of them fails the check) and none `clippy.toml` names. A crate used outside a binding is named under `crates.unclassified`, which fails the check only once a person has accepted an `[[effect_free]]` list, and one a person declared free of effects is taken at their word. A method called on a value built elsewhere (`path.exists()`), what is printed, the order threads run in, or what a dependency does inside itself is not seen.
- A port used outside a transition is caught when it runs, so only code a test runs is covered.
