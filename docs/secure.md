# The security gate

`cargo velocity secure` runs a set of security scanners over a project and writes one report.
It is a separate command from `check`: run it before a push and before a release, not after
every edit. This guide is for the person who operates it and for whoever changes the code in
`crates/cargo-velocity/src/secure.rs` and `src/secure/`.

```text
cargo velocity secure   [--config=<Velocity.toml>] [--store=<dir>] [--only=<id,...>]
                        [--offline] [--strict] [--sarif=<file>] [--json]
cargo velocity findings <store> [--all] [--json]
cargo velocity waive    <store> <finding> --by=<name> --reason=<text> --until=<date|Nd|Nh>
cargo velocity waive    <store> <finding> --revoke --by=<name> [--reason=<text>]
```

## What it is and is not

- It gives **evidence for some technical tasks** of NIST SP 800-218, the Secure Software
  Development Framework (SSDF), version 1.1. The framework describes what an organisation
  does. Of its 19 practices and 42 tasks, a full run with every built-in scanner gives
  evidence for 19 tasks: PO.3.3, PO.4.1, PO.4.2, PS.1.1, PS.2.1, PS.3.2, PW.1.2, PW.2.1,
  PW.4.1, PW.4.4, PW.5.1, PW.6.1, PW.6.2, PW.7.2, PW.8.2, PW.9.1, RV.1.1, RV.1.2 and RV.2.2.
  The rest is about people, roles and process, and no tool shows it. The report lists those
  practices as `organisational`. Nothing the gate prints says a project follows the
  framework, and there is no score.
- A scanner that did not run is `not_run`. It is never a pass.
- It is not a sandbox. An accepted tool runs with your account and environment, as a
  `[[checks]]` command does.
- The store is local files and is not signed. Whoever can write the directory can write a run
  or a waiver. The terminal check on `waive` and `bootstrap` stops an agent using the
  commands; it is the same strength `approve` has, and no more.

## Reading a run

`secure` exits 0 when the gate stands, 1 when it does not or it could not start, and 2 for a
wrong command line. `--json` prints:

| Field | Meaning |
|---|---|
| `ok` | No finding at or above `fail_on` is open. Under `--strict`, also `complete` and `accepted`. |
| `complete` | Every scanner ran, apart from those that do not apply here. `ok` with `complete: false` is a pass over less than was asked, and `next` says so. |
| `fail_on` | The threshold in effect: the stricter of the file's and the accepted one. `high` by default. |
| `accepted`, `secure_change` | Whether `[secure]` is what a person accepted, and each difference: `added`, `removed`, `changed`. |
| `scanners[]` | `id`, `kind` (`builtin`, `tool`), `status` (`clean`, `findings`, `not_run`, `error`), `why` for `not_run` (`not_installed`, `not_accepted`, `skipped`, `offline`, `timeout`, `not_applicable`), `tool` (its name and version), `ssdf`, `command`, `note`, `elapsed_ms`. |
| `findings[]` | `id`, `scanner`, `rule`, `severity`, `title`, `message`, `subject` (`kind`, `id`), `at` (`file:line`), `version` (a dependency's), `ssdf`, `first_seen` (seconds), `state` (`open`, `waived`, `waiver_expired`), `waiver` (its object), `repair`. Most severe first. |
| `counts` | Open findings by severity, and `waived`. |
| `waivers` | `standing`, `expired`, `void`, `revoked`, `orphaned`, and `expiring_soon` (ids ending within 7 days). |
| `tool_suppressed` | What a tool was told to ignore in its own way: a suppressed SARIF result, an `[advisories] ignore` entry in `deny.toml`. Listed, never counted as a waiver; a new one is named in `next`. |
| `evidence` | `sbom` and `surface` (object ids in the store), `binaries` (path, SHA-256, whether it carries a dependency list), `unsafe_code` (uses by file), `crypto` (bindings that name a crypto crate). |
| `practices[]` | Each SSDF practice: `status` (`evidence`, `gap`, `organisational`), `tasks` with evidence, `not_covered`, and `from` (the scanners). `gap` means a scanner mapped to it did not run. |
| `inputs` | Hashes of `Cargo.lock`, the policies and `[secure]`, which `check` compares to tell a stale run. |
| `check` | The check revision that was latest when the gate ran. |
| `next` | What to do, most pressing first. `continue` when there is nothing. |
| `revision`, `previous`, `elapsed_ms` | The stored run, the one it replaced, and how long this took. |

Severities are `critical`, `high`, `medium`, `low` and `info`. A finding's `id` is the first
16 hex characters of a hash over the scanner, the rule and an anchor that leaves out line
numbers and dependency versions, so it stays the same while lines move and a patch version
changes. Two findings on one anchor are `<id>` and `<id>-2`. A moved function is a new id.

`--only=<id,...>` runs some scanners; the rest are `not_run`, `skipped`. `--offline` passes
cargo-deny its `--offline` and leaves out any tool with no `offline` arguments.
`--strict` fails on an incomplete run and on an unaccepted `[secure]`: it is the form for a
pipeline. `--sarif=<file>` also writes the findings as one SARIF 2.1.0 log.

`cargo velocity findings <store>` lists the last run's open findings with their place and
repair, then the waivers by state. It runs nothing. `--all` adds `info` findings and waived
ones.

## The built-in scanners

Their command lines are fixed in `cargo-velocity`. None needs accepting.

| Scanner | Reads or runs | Findings | SSDF |
|---|---|---|---|
| `advisories` | `cargo deny --format sarif check advisories` | One for each advisory, by crate. SARIF `error` is `high`, `warning` `medium`. `deny.toml` stays the policy. | RV.1.1, RV.1.2, PW.4.4 |
| `supply-chain` | `cargo deny --format sarif check bans licenses sources` | One for each ban, licence or source the tool reports. A new project's `deny.toml` allows four licences. With no such file it refuses every licence; `next` then says that once. | PW.4.1, PW.4.4 |
| `sbom` | `cargo cyclonedx --format json --spec-version 1.5 --override-filename velocity-secure-sbom` | None. The CycloneDX documents are stored as one object, without their serial number and timestamp, and the files the tool wrote are removed from the tree. | PS.3.2, PW.4.4 |
| `vet` | `cargo vet --locked`, only where a `supply-chain` directory exists | `unvetted` (`medium`) when it does not pass. Its report is not read. | PW.4.1 |
| `binaries` | The files `[secure] binaries` names | `binary-missing` (`medium`), `not-auditable` (`info`: no `.dep-v0` section). The hash of each is evidence. Nothing is built. | PS.2.1, PS.3.2 |
| `secrets-source` | Rust, TOML, YAML, JSON and `.env` files git does not ignore | A token of a known provider's shape or a private key (`high`); a random-looking value of 20 characters or more under a name such as `token` or `password` (`keyed-secret`, `medium`). | PS.1.1, PW.7.2 |
| `secrets-traces` | The traces of each test's latest result, from the store | The same rules, `high`, on the transition whose values they are among. | PW.8.2 |
| `crypto` | `Cargo.lock`, the sources, the composition | `weak-algorithm-crate` (`medium`: `md5`, `md-5`, `md4`, `sha1`, `sha-1`, `sha1_smol`, `des`, `rc4`), `hard-coded-key` (`medium`), `randomness` outside a binding (`medium`), `crypto-outside-port` (`info`). | PW.4.1, PW.5.1 |
| `unsafe` | The sources | `unsafe` outside a binding and outside a place declared under `[[outside]]` (`medium`). The count by file is evidence, and is not a measure of safety. | PW.5.1 |
| `profile` | The workspace's `Cargo.toml`, `Velocity.toml` | `overflow-checks` (`low`), `lock-file` (`medium`), `panic-abort`, `toolchain-file`, `not-locked` (`info`). | PW.6.1, PW.6.2 |
| `posture` | The composition in the store and the policy files | `open-write` (`medium`: a transition that is not a read, on a production binding, with no approval, no `denies` and no limit), `composition-unaccepted`, `outside-unaccepted` (`low`), `declared-outside` (`info`). The composition is the surface inventory. | PW.1.2, PW.2.1, PW.9.1 |

The gate itself stands for PO.3.3, PO.4.1, PO.4.2, PW.7.2 and RV.2.2: its runs are stored,
its threshold and scanner list are written down and accepted, every finding has an identity
and a state, and a waiver is a recorded response with an owner and an end.

`cargo-deny` and `cargo-cyclonedx` are tools a person installs (`cargo install cargo-deny`,
`cargo install cargo-cyclonedx`); `cargo-deny` needs a newer Rust than 1.92 to install, which
changes nothing about the workspace's toolchain. Without one, its scanners are `not_run`,
`not_installed`.

What the source scanners read: files under the directory of `Velocity.toml`, honouring
`.gitignore`. A hidden directory and `target` are never entered, so a store, `.git` or a
directory of secrets is not read. `Cargo.lock` and files over a megabyte are left out. Test
code (`#[cfg(test)]`, `#[test]`, `tests/`, `benches/`) is left out of the `unsafe`, key and
randomness rules. The rules read names, not types: `rand::random()` is reported whether
`rand` is the crate or a local module. The built-in secret scan reads files as they are now.
A dedicated scanner, added as a tool, also reads git history.

**A secret's value is never stored or printed.** A finding shows the rule, the place, the
provider's prefix and a length: `ghp_... (40 characters, not shown)`. The token rules are
taken from the default configuration of gitleaks (MIT) and matched by hand: `cargo-velocity`
has no regular-expression engine.

## `[secure]` in `Velocity.toml`

```toml
[secure]
fail_on = "high"                  # critical | high | medium | low
ssdf = "1.1"
binaries = ["target/release/app"]

[secure.severity]
"profile/overflow-checks" = "medium"     # <scanner>/<rule>

[[secure.tools]]
id = "audit"
command = ["cargo", "audit", "--format", "sarif"]
format = "sarif"                  # sarif | jsonl
ssdf = ["RV.1.1", "PW.4.4"]
```

| Key | Meaning |
|---|---|
| `fail_on` | The lowest severity that fails the gate. `high` when absent. |
| `ssdf` | The version of the practice table. Only `1.1` exists. |
| `binaries` | Built files to hash, relative to `Velocity.toml`. |
| `[secure.severity]` | A severity for one rule of one scanner. |
| `[[secure.tools]]` `id` | Names the scanner. Letters, digits, `-` and `_`; not a built-in's name. |
| `command` | An argument list. Started directly with no shell, in the directory of `Velocity.toml`, with standard input closed. `{out}` in an argument becomes a file in a fresh temporary directory, and the report is then read from it instead of standard output. |
| `format` | `sarif` or `jsonl`. |
| `ssdf` | The tasks its findings are evidence for. An id the table does not have stops the gate. |
| `severity` | One severity for every result (`severity = "low"`), or one for each rule (`severity = { "rule-id" = "high" }`). |
| `timeout_secs` | 300 when absent. Past it the process is killed and the scanner is `not_run`, `timeout`. |
| `ran_exit` | Exit codes that mean the tool ran. `[0, 1]` when absent; any other code is `error`. Findings come from the output and never from the exit code. |
| `offline` | Arguments to add under `--offline`. Without them the tool is `not_run`, `offline`. |
| `inputs` | Read and kept. Not used yet: a tool runs on every gate run. |

A key the table does not have is an error, so a mistyped `fail_on` cannot leave the default
in place without a word.

**SARIF** is read as a subset: the tool's name and version, and for each result its rule,
`level` (`error` is `high`, `warning` `medium`, `note` `low`, `none` `info`; absent is
`warning`), `kind` (`pass`, `notApplicable` and `informational` are skipped), message, first
location, fingerprints and suppressions. A rule's `security-severity` property, where a tool
gives one, decides instead: 9 and up `critical`, 7 `high`, 4 `medium`, above 0 `low`.
At most 5,000 results are read and the rest are counted in the scanner's `note`.

**JSON lines** is for a tool you wrap yourself: one object a line, with `rule` and `message`
and optionally `severity`, `title`, `file`, `line`, `subject` (`transition:<id>`,
`dependency:<crate>`, ...) and `fingerprint`. A line that is not such an object makes the
scanner `error`: output that cannot be read has shown nothing.

## Who accepts what

`Velocity.toml` is a file anybody can edit, and a tool entry is a command line. So what counts
is the table a person accepted, kept in the store under `security/accepted`:

```text
cargo velocity bootstrap <store> <Velocity.toml>      # at a terminal
```

At a terminal, `bootstrap` records `[secure]` beside the composition and `[[outside]]` and
prints the threshold, each severity and each tool with its full command. From a shell with no
terminal on its input it records nothing for the gate. For a file that has only `[[checks]]`
and no composition, `[secure]` is all there is to accept, and `bootstrap` refuses without a
terminal.

Until then, and after any edit:

- A tool that is not in the accepted table exactly as the file has it is **not started**:
  `not_run`, `not_accepted`. That holds for a changed command and for any changed setting.
- A looser `fail_on` and a `[secure.severity]` entry are not followed. A stricter `fail_on`
  is followed at once, since it only asks for more.
- Every difference is in `secure_change` on every run, and first in `next`.

A store in which nobody accepted anything holds the default: no tools, no overrides, `high`.
So a project that declares nothing is `accepted: true`.

## Waivers

A waiver says a finding is known and acceptable, for a reason, until a time.

```text
cargo velocity waive .velocity-store f3a91c0d52e87b14 --by=ada \
    --reason="only reachable through the replay binding" --until=30d
```

- It is a person's decision. `waive` refuses without a terminal on standard input, and
  refuses `--by=auto`. No option, environment variable or `Velocity.toml` key waives anything.
- A reason and an end are required. `--until` takes a span (`30d`, `12h`), a date
  (`2027-03-01`, through the end of that day, UTC) or `never`. The longest is 180 days.
  `never` is refused for a `high` or `critical` finding.
- Only a finding the latest run reported can be waived. The waiver keeps a snapshot of it.
- It stops counting by itself: past its end the finding is `waiver_expired` and fails the
  gate again; when the finding's severity rises above the snapshot's, or a dependency's
  version is no longer the one waived, the waiver is `void` and `next` says why.
- Waiving again extends; `--revoke` ends it. A waiver whose finding is no longer reported is
  kept and listed as `orphaned`.

## What is stored

| Ref | Holds |
|---|---|
| `security/run` | The latest run. It holds no time of the run, so a run that found what the last one found is the same object and the ref does not move. `log` gives the earlier ones. |
| `security/accepted` | The `[secure]` table a person accepted. |
| `security/waiver/<finding>` | One waiver. A ref is never deleted: extending and revoking are new values. |

Each is a `Manifest` object tagged with a `kind`, so there is no new object kind and an older
`cargo-velocity` still opens the store. `cargo velocity log <store> security/waiver/<finding>`
shows every value a waiver held, `diff` what changed between two, and `rollback`, a person's
decision as always, restores one. The types are in `velocity_core::security`, for any program
that reads them. The SBOM is an object the run names.

`cargo velocity report <store>` shows all of it in a section titled **SSDF evidence**: the
practices, the scanners, the findings, each waiver with its history, and the runs. A policy
row and a composition row say in words how many findings concern them. See
[report.md](report.md).

## What `check` says

`check` runs no scanner and none of this changes its verdict or exit code.

- `security`: a pointer to the last gate run on the store (`revision`, `ok`, `complete`,
  `open`, `stale`, `expiring_soon`). `stale` is true when `Cargo.lock`, a policy or `[secure]`
  changed since. Absent until the gate has run.
- `secrets_in_traces`, with a `review` diagnostic `secret_in_trace`: a credential-shaped
  value in a trace this check collected, before it becomes history or a baseline.
- `checks_added`: a `[[checks]]` line that was not there at the last check. It is a command
  and it ran.

## Limits

- Tool entries are not reused by `inputs`; every run starts every accepted tool.
- `cargo vet` and `cargo auditable` are read by exit status and by a section name. `cargo
  audit bin`, `cargo-geiger`, gitleaks and Trivy have no built-in support: each is a tool
  entry, and was not run when this was written.
- Two advisories on one crate that the tool gives no separate fingerprint for are told apart
  only by order.
- Under `--offline` the advisory database's age is not reported, only that it was not
  refreshed.
- Not built: the rule for a seeded generator behind a port that handles secrets, the posture
  rules that need a transition's parameter names, FIPS reporting, input constraints, fuzzing,
  and a waiver recorded from an application's own interface.
