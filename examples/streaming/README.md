# Streaming through an async Velocity transition

Run these commands from the workspace root.

```sh
cargo run -p velocity-streaming
cargo test -p velocity-streaming
cargo run -p cargo-velocity -- check --json --config=examples/streaming/Velocity.toml
```

`check` reads the composition from the test binary (`tracked()` in `src/main.rs`).

Declare an async transition and await it with the same monitor and invocation
as a synchronous one. The component delegates to an async port. Each poll
opens the declared port and closes it before returning to the executor.
An async binding checks access again on resume. Keep the work inside the
transition future. A separately spawned task does not inherit its authority.

The demo uses one Tokio runtime. A bounded channel carries provisional text.
Only the receipt supplies the final answer. A separate one-shot channel signals
cancellation even during backpressure. Dropping its sender also cancels.
Await the task so cleanup completes. Dropping an authorized, unfinished
transition records Unknown and retains the charge. Dropping an unpolled
transition has no effect. Cancellation cannot undo a completed effect.

The executable uses replay tokens. The Unix test uses a fixed, side-effect-free
echo process and awaits kill and reap outside the interrupted future. A pending
cancel wins before launch. An unconfirmed exit returns Unknown. Rejected
cancellations consume the authorized call and leave the monitor version unchanged.

## Applying this to a session

The demo creates one monitor per independent scenario. In a harness, retain
one monitor and session on a serialized worker across requests so budgets,
versions and idempotency survive. Bound worker admission. Keep the stop signal
independent of that queue. Return the monitor to the owning test thread for
trace export, as the example does.

Use separate ports and policies for inference and commands. Include the real
request in transition inputs. Do not record credentials. A dropped HTTP stream
does not confirm remote cancellation. A stopped process may already have edited
files. Reconcile uncertain effects before retrying, invalidate affected workspace
observations and supervise whole process groups for commands with descendants.
This example covers neither remote providers nor process trees.
