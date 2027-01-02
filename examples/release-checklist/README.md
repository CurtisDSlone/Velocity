# Release checklist

A UI button as a governed transition. The window has four switches, a progress bar and a
Publish button. Toggling a switch is ordinary UI state. Publishing is the transition
`release.publish.v1` on the `ReleaseDesk` component, so the monitor decides whether it runs and
records the decision either way. The interface is built with [`examples/ui`](../ui/), which
runs the same app headlessly or in a window.

The policy, [velocity/policies/release.publish.yaml](velocity/policies/release.publish.yaml),
requires the approval `release-manager` and allows one publish per run. The publisher is a
fake that records what it was asked to publish; nothing leaves the machine.

Run these from the workspace root:

```text
cargo test -p velocity-release-checklist
cargo run -p velocity-release-checklist -- --store=/tmp/checklist-store --clicks=root/card/item-3,root/publish
cargo run -p velocity-release-checklist -- --store=/tmp/checklist-store --approval=release-manager --clicks=root/card/item-3,root/publish
cargo run -p velocity-release-checklist --features window -- --store=/tmp/checklist-store --approval=release-manager
cargo run -q -p cargo-velocity -- check --config=examples/release-checklist/Velocity.toml
```

- `--clicks` clicks the given paths in order, as a test or an agent would, and prints the view
  as text with the number of steps and ledger entries.
- The first run is denied and the second publishes; both are entries in the same ledger, kept
  in the store `--store` names. `--version=<v>` sets the version shown and published.
- `--features window` opens a native window. Without it the app builds and tests headlessly.
- `check` reads the composition from the library's test binary: `tracked()` in `src/lib.rs`,
  marked `#[velocity::composition]`, is the app with the headless host bound. `--composition`
  prints it as JSON for a person to read.

| Path | What it holds |
|---|---|
| `src/lib.rs` | the publisher port and its fake, the `ReleaseDesk` component, the checklist app and the tests |
| `src/main.rs` | the command line: headless clicks or a window, over a store-backed monitor |
