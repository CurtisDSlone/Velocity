# Bootstrap App

This is the first Velocity bootstrap application. It is intentionally small, but it exercises the intended framework model:

```text
ReleaseService component
  -> Signer dependency port
  -> KnownVectorSigner test binding
  -> release.sign.v1 woven by #[transition]
  -> StoreTransitionMonitor around advice and evidence
  -> composition/current store ref
```

Run it from the Velocity workspace root:

```text
cargo run -p velocity-bootstrap-app -- --store=/tmp/velocity-bootstrap-store
cargo run -p cargo-velocity -- inspect /tmp/velocity-bootstrap-store
cargo run -p cargo-velocity -- affected /tmp/velocity-bootstrap-store binding:ReleaseService.crypto.signer
cargo run -q -p cargo-velocity -- check --config=examples/bootstrap-app/Velocity.toml
```

`check` reads the composition from the test binary, from the function marked
`#[velocity::composition]` in `src/main.rs`. `--composition` prints it as JSON for a person to
read.
