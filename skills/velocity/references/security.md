# The security gate

`cargo velocity secure` runs security scanners over the project and writes one report. It is
separate from `check`: `check` is the loop after every edit, the gate is for before a push or
a release, and when the person asks. Nothing in it changes `check`'s `ok`.

## What is yours and what is not

| Yours | A person's, at a terminal |
|---|---|
| `cargo velocity secure --json`, and reading the report | `cargo velocity waive <store> <finding> ...`: saying a finding is acceptable |
| `cargo velocity findings <store> [--all] [--json]` | `cargo velocity bootstrap <store> <Velocity.toml>`: accepting `[secure]` |
| Fixing what a finding names | Loosening `fail_on`, a `[secure.severity]` entry |
| Adding a `[[secure.tools]]` entry when asked, and saying you did | Removing or changing an accepted tool |

`waive` refuses without a terminal and refuses `--by=auto`. No option, environment variable or
key waives a finding. Do not look for one, and do not hide a finding instead: no
`#[allow]`, no moving code into `tests/` or a binding to get past a rule, no entry under a
tool's own ignore list (`[advisories] ignore` in `deny.toml`, an inline suppression). The gate
lists what a tool was told to ignore and names a new one in `next`. Report the finding, its
`id` and the `waive` command to the person.

## Reading the report

| Field | What to do |
|---|---|
| `next` | Start here. Most pressing first; `continue` when there is nothing. |
| `ok` | `false`: a finding at or above `fail_on` is open. Fix it or report it. |
| `complete` | `false`: a scanner did not run, so `ok` covers less than was asked. Say which (`scanners[]` with `status: not_run` and `why`). `not_installed` is a tool the person installs. Never describe an incomplete run as clean. |
| `accepted`, `secure_change` | `[secure]` in the file is not what a person accepted. If you changed it without being asked, put it back. Otherwise tell the person the `bootstrap` command. |
| `findings[]` | `id`, `severity`, `scanner`/`rule`, `at`, `subject`, `repair`, `state` (`open`, `waived`, `waiver_expired`). `repair` says what would clear it. |
| `waivers.expiring_soon` | Tell the person: the finding fails the gate again when the waiver ends. |
| `practices[]` | Which SSDF practices the run gave evidence for. |

Which licences are allowed, in `deny.toml`, is the person's decision. A new project starts with
four. For `l:rejected`, name the crate and its licence and ask, or use another crate: do not add
the licence yourself. `there is no deny.toml` in `next` means every licence is refused: ask which
are allowed, and never fill the list with whatever the dependencies happen to use.

A secret finding shows a prefix and a length, never the value. Do not print the value
yourself either: name the file and line. A secret that reached a commit is still in history
after you delete the line, so tell the person it has to be revoked where it was issued.

`check` carries a pointer to the last gate run (`security`, with `stale` when the lock file,
a policy or `[secure]` changed since), `secrets_in_traces` when a recorded trace holds a
credential-shaped value (a `review` diagnostic: fix the test or the binding so the value is
not recorded, and tell the person), and `checks_added` for a `[[checks]]` line that is new.

## What the words mean

The report says which tasks of NIST SP 800-218 (SSDF) version 1.1 a run gave evidence for.
Say that, in those words. Never say the project is compliant with, conforms to or meets the
framework, and never give a score: most of the framework is about an organisation's people
and process, and the report lists those practices as `organisational`.

## Adding a scanner

Only when asked. An entry is a command line that will run on the person's machine:

```toml
[[secure.tools]]
id = "audit"
command = ["cargo", "audit", "--format", "sarif"]   # an argument list; no shell
format = "sarif"                                    # or "jsonl"
ssdf = ["RV.1.1"]
```

It does not run until a person accepts it: the scanner is `not_run`, `not_accepted`, and
`secure_change` says `added tool`. That is the expected result of your edit, not a fault to
work around. Tell the person what you added, the full command, and the `bootstrap` command.
The keys and both report formats are in the framework's `docs/secure.md`.
