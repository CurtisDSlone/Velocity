# Security

## Reporting a vulnerability

Report it privately through GitHub: on this repository, open **Security**, then **Report a
vulnerability**. Please do not open a public issue for it.

Say what you found, the version (`cargo velocity --version`) or commit, and how to reproduce it. You
will get a reply within seven days. Once a fix is released the report is credited to you, unless you
ask otherwise.

## Supported versions

Only the latest release gets fixes.

## What Velocity protects, and what it does not

Knowing which is which decides whether something is a vulnerability.

**Report these.** Each is something Velocity says it does:

- a transition that runs when its policy, its state contract or a guard should have refused it
- a port method that can be called from outside a transition
- a ledger, a trace or an approval that can be changed without the store noticing
- `approve`, `rollback`, `bootstrap` over an accepted composition or accepted `[[outside]]`
  declarations, `approvals --auto=on|off` or `approvals --retire` running without a terminal
- a check setting or moving a trace baseline while automatic approval is not in effect for the
  store, or moving one a person approved or rolled back
- `waive`, or `bootstrap` accepting `[secure]`, running without a terminal
- `cargo velocity secure` starting a `[[secure.tools]]` command no person accepted, or printing or storing a secret it matched
- `cargo velocity` writing outside the project or the store it was pointed at

**These are not vulnerabilities,** because Velocity does not claim to prevent them:

- **The monitor is not a sandbox.** It runs in the application's own process. Code that reaches
  the outside world without going through a port fails `check` where the source scan can see
  it: the standard library's and tokio's file, network, process and clock calls, environment
  variables, standard input and random numbers, outside a binding, a test or a place a person
  declared under `[[outside]]`. Nothing stops it at run time. A crate used outside a binding is
  named, not looked into: whether it is free of effects is what a person says it is.
- **Production bindings are not checked.** A test runs against a fake or a replay.
- **The store is local files.** Anyone who can write to the directory can replace it whole.
  There is no signature and no outside witness yet.
- **A dependency is trusted as cargo trusts it.** What a crate does inside itself is not seen.

## What comes with a release

This file says how security is handled. What was found in one release is attached to that release, on
the repository's **Releases** page:

| File | What it is |
|---|---|
| `cargo-velocity-v<version>-x86_64-linux.tar.gz` | the program for Linux x86_64, built by the release workflow from the tagged commit, with the licences of what is compiled into it |
| the same name with `.sha256` | its checksum. It shows that a download is whole. It is not a signature |
| `install.sh` | downloads the two files above, compares them and installs the program |
| `<crate>.cdx.json` | the bill of materials (SBOM) of one crate, in CycloneDX 1.5: every dependency, with its version, licence and checksum |
| `security-report.html` | the security report: what each scanner found, and which tasks of NIST SP 800-218 that is evidence for. Open it in a browser |
| `security-report.json`, `security-report.sarif` | the same findings for a program to read |

The report is what `cargo velocity secure` printed for the tagged commit: known vulnerabilities and
licences by `cargo deny` against [deny.toml](deny.toml), secrets in the source, crypto, `unsafe` and the
release profile. A release is not made when it fails or when a scanner could not run. It says what
these scanners found on that day. It is not an audit, and nobody outside the project has done one.

On the public repository the dependency checks also run on every change and once a week.
[docs/secure.md](docs/secure.md) describes the gate, and the same command makes both for your own
application.
