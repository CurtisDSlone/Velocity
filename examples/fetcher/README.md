# Fetcher

The smallest case of binding a cargo crate to a port. One component, `Fetcher`, has one
transition, `web.get.v1`, on the port `tools.web`. In production the port is bound to the
`ureq` crate; in tests it is bound to a replay generated from the port trait, so a test fetches
nothing.

Run these from the workspace root:

```text
cargo run -q -p velocity-fetcher -- https://example.com/
cargo test -p velocity-fetcher
cargo run -q -p cargo-velocity -- check --config=examples/fetcher/Velocity.toml
```

The first command uses the network. It prints `HTTP <status>` and the page as text, cut at
6,000 characters with a note saying so. Only `https://` addresses are fetched, and a redirect
is followed only to another one. The ledger is held in memory and ends with the process.

- The policy, [velocity/policies/web.get.yaml](velocity/policies/web.get.yaml), asks for no
  approval and allows ten fetches per run. The tests cross it once and then spend it.
- `#[velocity::replay(port = PORT)]` on the `Web` trait generates `ReplayWeb`, which hands back
  recorded pages in order.
- `check` reads the composition from the test binary: `tracked()` in `src/main.rs`, marked
  `#[velocity::composition]`, is the app with the replay bound. So one build serves the
  composition and the tests. `--composition` prints the same thing as JSON for a person to
  read.

| Path | What it holds |
|---|---|
| `src/main.rs` | the component, its transition, the composition and the tests |
| `src/web.rs` | the port trait, the `ureq` binding and its limits |
