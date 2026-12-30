# Security

## Reporting a vulnerability

Report it privately through GitHub: on this repository, open **Security**, then **Report a
vulnerability**. Please do not open a public issue for it.

Say what you found, the version or commit, and how to reproduce it. You will get a reply within
seven days. Once a fix is released the report is credited to you, unless you ask otherwise.

## Supported versions

Velocity is at 0.1, a preview. Only the latest release gets fixes.

## What Velocity protects, and what it does not

Knowing which is which decides whether something is a vulnerability.

**Report these.** Each is something Velocity says it does:

- a transition that runs when its policy, its state contract or a guard should have refused it
- a port method that can be called from outside a transition
- a ledger, a trace or an approval that can be changed without the store noticing
- `approve`, `rollback` or `bootstrap` over an accepted composition running without a terminal
- `cargo velocity` writing outside the project or the store it was pointed at

**These are not vulnerabilities,** because Velocity does not claim to prevent them:

- **The monitor is not a sandbox.** It runs in the application's own process. Code that reaches
  the outside world without going through a port is reported by `check` where it can be seen,
  and is not stopped.
- **Production bindings are not checked.** A test runs against a fake or a replay.
- **The store is local files.** Anyone who can write to the directory can replace it whole.
  There is no signature and no outside witness yet.
- **A dependency is trusted as cargo trusts it.** What a crate does inside itself is not seen.

## The dependency tree

Every release is checked against the RustSec advisory database and a licence allow-list by
`cargo deny`, configured in [deny.toml](deny.toml), and ships a CycloneDX bill of materials for
each crate. The same checks run on every change and once a week.
