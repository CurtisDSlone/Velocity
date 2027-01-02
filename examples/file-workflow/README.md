# File workflow experiment

A test-only Velocity application compares three ways to drive a bounded file batch.
It uses local monitors and fake source and destination ports. No files are transformed
on disk. There is no new framework API.

Run from the repository root:

```sh
cargo test --locked -p velocity-file-workflow
cargo run -q -p cargo-velocity -- check --config=examples/file-workflow/Velocity.toml --json
cargo test --locked --release -p velocity-file-workflow timing -- --ignored --nocapture
```

[Components](src/lib.rs) freeze a source snapshot and destination bytes for each item.
The input binding trims and uppercases text. An empty transformation is invalid.
Validation retains the approved artifact in memory. Save compares it with the submitted
artifact and checks both source and destination under a single borrow before mutation.
This is a fake conditional write, not a filesystem atomicity guarantee. Equal output
already present at read time is skipped. The batch accepts at most eight items and the
monitor permits at most four authorized saves. Each driver has the same dispatch ceiling.

[Drivers](src/drivers.rs) share admission, data transport, effects and failure mapping.
The experiment varies only routing. [Tests](src/tests.rs) assert expected data and
binding calls, compare complete event histories and replay recorded decisions through
the reducer.
