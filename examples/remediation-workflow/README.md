# Service remediation experiment

This test-only application runs one remediation under three drivers, one written by hand, one driven by its contract and one by a reducer, on what the [public API tests](../../crates/velocity-core/tests/remediation_feasibility.rs) show the monitor can do. All bindings are synthetic. Approval is a fixture value. No services are contacted.

## Unknown is a terminal observation

The restart binding increments its effect counter before simulating a lost acknowledgement.
The host maps the resulting `TransitionError::Unknown` directly to `Reply::Unknown`.
Each [driver](src/drivers.rs) returns `Suspended` from that reply. No further dispatch is allowed.
A fresh invocation might report budget exhaustion before unresolved state. Neither a later
denial nor a healthy observation resolves the original operation. The monitor's `unresolved`
names it (the recorded event and the receipt), but nothing resolves an unknown outcome yet.

The [tests](src/tests.rs) inject that loss at the first and second restart. A healthy reading
remains queued. The final attempt also exercises a pending cancellation at the next dispatch
boundary. Each case requires Unknown as the last monitor event and the last driver observation,
with an exact count of real fixture effects. In contrast, a known rejection permits a bounded
retry after a fresh observation, and an authorization denial routes to the fake pager.

## Comparison

Fifteen scripts across three drivers produced 45 traces. The handwritten loop, monitor-state
driver and pure routing function agreed on each script's outcome, binding calls and complete
monitor history. Replaying their observations through the pure function reproduced the routes.
The state driver still needs the returned health value and a remaining-attempt count.
The pure function makes routing independently inspectable, but it is specific to this workflow.
This experiment does not establish a need for a new framework crate.

The monitor checks the restart prerequisite for settling and the guard on verification.
The no-dispatch-after-Unknown rule is tested in the drivers. It is not a universal guarantee
of the monitor. Cancellation is modeled at dispatch boundaries. The settle operation records
a fake call without sleeping. No durable recovery, authorization infrastructure or resolution
of unknown effects is implemented.

Run from the repository root.

```sh
cargo test --locked -p velocity-core --test remediation_feasibility
cargo test --locked -p velocity-remediation-workflow
cargo run -q -p cargo-velocity -- check --config=examples/remediation-workflow/Velocity.toml --json
```
