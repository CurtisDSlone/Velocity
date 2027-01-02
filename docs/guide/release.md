# Release

The behavior is approved and the program runs. One more question before others get it: is it
safe to hand out? A dependency may have a known hole or a licence you cannot accept, and
somebody may have pasted a token into a test. `cargo velocity secure` looks for these, and keeps
what it found in the same [store](store.md) as your checks. After this page it passes, each
exception has a name and an end date, and a build server can repeat it.

It is separate from `check`. Run it before a push or a release, not after every edit.

![Scanners put findings on a ladder of severity, and those above the fail_on line stop the release](art/release-gate.svg)
*The line starts under `high`.*

## 1. Run it once

Two of the scanners are programs of their own. Install them, and run the gate:

```sh
cargo install cargo-deny cargo-cyclonedx
cargo velocity secure
```

(`cargo-deny` wants a newer Rust than the 1.92 that Velocity needs.) The steps use the `notices`
program of [Your first program](first-program.md):

```text
security=passed complete=yes accepted=yes fail_on=high ssdf=1.1
...
scanner supply-chain: findings [cargo-deny 0.22.3]
...
scanner secrets-source: clean
scanner secrets-traces: clean
...
finding d4a455bc3369414c medium supply-chain b:duplicate at Cargo.toml:1: Detected two or more versions of the same crate [open]
finding 56b21a4bd4aea80f low profile overflow-checks at profile:release: Release builds do not check integer overflow [open]
2 info findings: `cargo velocity findings .velocity-store --all` lists them
revision=9ceca69f...
next: continue
```

It passes, with findings. Only those at or above `fail_on` stop it. In the first line,
`complete=yes` matters as much as `passed`: every scanner that applies did run.

## 2. Say which licences are fine

Every crate you depend on comes under a licence, and the gate refuses one that nobody has allowed.
The list is in `deny.toml`, beside `Cargo.toml`, where `cargo-deny` reads it. A new project starts
with this one:

```toml
[licenses]
allow = ["MIT", "Apache-2.0", "BSD-3-Clause", "Unicode-3.0"]

[licenses.private]
ignore = true
```

These four cover what a new project uses. They are a starting point and not advice: read them, and
change them to what you may distribute. The last two lines leave your own crate out of it, for as
long as `Cargo.toml` says `publish = false`. Before you publish it, give it a `license` and take
that line out.

When you [add a crate](use-a-crate.md), it may bring a licence that is not listed. The gate then
fails and names it:

```text
finding 7acde55a123eafdb high supply-chain l:rejected at .../unicode-ident-1.0.27/Cargo.toml:35: A license was not explicitly accepted [open]
```

Add the licence to the list, or use another crate. That is a decision about what you may
distribute and how. A person makes it, not the one who wants the crate.

> **Note:** A project made inside a workspace that has a `deny.toml` gets none of its own: the
> workspace has decided. A project made before Velocity wrote this file has none either, and then
> every licence is refused. `next` says so: `there is no deny.toml`. Write the file above.

## 3. Read a finding and repair it

```sh
cargo velocity findings .velocity-store
```

```text
run 9ceca69f... fail_on=high
finding d4a455bc3369414c medium supply-chain b:duplicate at Cargo.toml:1: Detected two or more versions of the same crate [open]
    found 2 duplicate entries for crate 'syn'
    repair: Fix what the tool reports. Do not silence it with an ignore comment or an ignore file. ...
...
finding 56b21a4bd4aea80f low profile overflow-checks at profile:release: Release builds do not check integer overflow [open]
    [profile.release] does not set overflow-checks = true, so arithmetic that overflows wraps silently in a release build.
    repair: Set `overflow-checks = true` under `[profile.release]` in the workspace's Cargo.toml. ...
...
```

`findings` runs nothing and shows the last run again, with the repair for each. Take the easy
one and add to `Cargo.toml`:

<!-- append: Cargo.toml -->
```toml
[profile.release]
overflow-checks = true
```

If there is one named `composition-unaccepted` as well, nobody has accepted the composition yet.
It goes away when [a person does](review-and-approve.md#6-accept-a-changed-composition), which you
want before a release in any case.

What a serious one looks like, if a token gets into the source:

```text
security=failed complete=yes accepted=yes fail_on=high ssdf=1.1
...
finding 2b9b30b00bddf7c6 high secrets-source github-pat at src/notifier.rs:5: A GitHub personal access token [open]
```

The report names the place and never prints the token. Deleting the line is half the repair. If
it was ever pushed, revoke it where it was issued. `secrets-traces` looks for the same in the
traces of your tests, where a secret can arrive without being in any source file.

## 4. Waive what you cannot repair

The two versions of `syn` come from other people's crates, and you cannot merge them. If such a
finding is in your way, a person may let it pass for a time:

```sh
cargo velocity waive .velocity-store d4a455bc3369414c --by=Ada \
  --reason="two versions of syn, both only run while building" --until=30d
```

```text
waived d4a455bc3369414c (medium supply-chain: b:duplicate) by Ada until 2027-01-31 05:59:42Z
security/waiver/d4a455bc3369414c=460cfa5d...
the next `cargo velocity secure` counts it
```

- **It has a name, a reason and an end.** `--until` takes a date, days or hours. For a `high` or
  `critical` finding the end is at most 180 days away. When it is over, the finding is open again.
- **It covers one finding.** The ID stays the same when lines move or a patch version changes,
  and another finding of the same kind is not covered.
- **It is listed.** The finding shows as `[waived]`, and `findings` names who waived it and why.
- **It can be taken back**, with `waive .velocity-store <id> --revoke --by=Ada`.

Do not use a tool's own way of looking away, such as an `ignore` list in `deny.toml` or a comment
in the code. Those have no end date and nobody's name.

## 5. Set your own bar

`[secure]` in `Velocity.toml` moves the line and adds scanners of your own. Here the line goes to
`medium`, the built program is included, and a small script looks for `FIXME`:

<!-- append: Velocity.toml -->
```toml
[secure]
fail_on = "medium"
binaries = ["target/release/notices"]

[[secure.tools]]
id = "fixme"
command = ["sh", "todo.sh"]
format = "jsonl"
ssdf = ["PW.7.2"]
offline = []
```

And `todo.sh`, which prints one JSON object for each line it finds:

<!-- file: todo.sh -->
```sh
grep -rn FIXME src | while IFS=: read -r file line rest; do
  printf '{"rule":"fixme","message":"marked FIXME","file":"%s","line":%s}\n' "$file" "$line"
done
```

`format = "sarif"` is for scanners that speak SARIF, the common format for findings, and many do.
`ssdf` says which task of NIST's Secure Software Development Framework the tool gives evidence
for. `offline` lists the arguments to add under `--offline`; an empty list says that the tool
needs no network.

```sh
cargo build --release
cargo velocity secure
```

```text
security=passed complete=no accepted=no fail_on=medium ssdf=1.1
...
scanner fixme: not_run (not_accepted)
...
```

The stricter line counts at once, and only the waiver keeps the two versions of `syn` from stopping
it. The new command does not run, because what the gate starts on
your machine, and what would make it more lenient, wait for a person:

```sh
cargo velocity bootstrap .velocity-store Velocity.toml
```

```text
...
accepted as the baseline
from now on a crate that is used outside a binding and is not under [[effect_free]] fails the check
accepted rules: 48 in force
accepted [secure]: fail_on = medium
accepted tool: fixme: sh todo.sh
composition=76c3b9ae...
```

Now `secure` runs it, and a `FIXME` in the source is a finding like any other. All keys are in
[Configuration](configuration.md).

## 6. Repeat it on a build server

```sh
cargo velocity secure --strict --sarif=security.sarif
```

| Option | What it does |
|---|---|
| `--strict` | also fails when a scanner could not run, or when `[secure]` is not what a person accepted. Without it, a missing tool leaves a pass with `complete=no` |
| `--sarif=<file>` | writes the findings as one SARIF file, for a page that shows such files. A waived one is marked as suppressed |
| `--json` | prints the whole report for a program |
| `--offline` | uses the advisories already on the machine and says so. For a train, not for a release |
| `--only=<id,...>` | runs some scanners, for a quick look. The result is never `complete` |

It exits with 0 when the gate stands, 1 when it does not, and 2 for a wrong command line.

Waivers and what was accepted are in the store, which is on your machine and not in Git. A
server that starts with an empty store knows none of them. Give it a copy of the store, or run
the strict gate where the store is. (`secure` and `verify` read a copied store. `check` refuses
one that was made for a `Velocity.toml` at another path.)

## 7. Release

With everything committed, in the working copy whose store holds the approvals:

```sh
cargo build --release
cargo velocity check
cargo velocity verify .velocity-store --full
cargo velocity secure --strict
```

Each has to pass, and then the tag is yours to set. Afterwards
`cargo velocity log .velocity-store security/run` lists each run with its time. A run holds the list
of dependencies, known as an SBOM, and the SHA-256 of each file under `binaries`. So months later
you can say what was in the file you gave out.

## What a pass does not say

It says that these scanners found nothing above the line, on that day. It does not say that the
program is secure, and it does not make you compliant with the framework it cites. Most of that is
about people and not about tools. Nor does it confine anything: an accepted tool runs with your
account, as the programs do that you start yourself.

## When it goes wrong

| You see | It means |
|---|---|
| `there is no deny.toml, so cargo-deny accepts no licence` | nobody has said which licences are allowed. See step 2 |
| `l:rejected`, with a `deny.toml` there | a crate brought a licence the file does not list |
| `complete=no`, and a scanner is `not_run (not_installed)` | the program it needs is not there. See step 1 |
| `not_run (not_applicable)` | there is nothing for it to look at. That is not a gap |
| `binary-missing` | build first, with `cargo build --release`. If `CARGO_TARGET_DIR` is set, the program is there and not in `target/` |
| `waive must be run by a person at a terminal` | run it yourself, in a terminal |
| `a waiver takes --reason=<text> and --until=<date\|Nd\|Nh>` | one of the two is missing |
| `the latest gate run reported no finding ...` | the ID is from an older run, or it is repaired. Look at `findings` |
| `[secure] in Velocity.toml is not what a person accepted` | read the change it names, and accept it with `bootstrap` or put it back |

> **Agent:** An agent may run `secure` and `findings` and repair what they show. It does not
> waive, and it does not get past the gate by editing `[secure]` or `deny.toml`.

*More: [Commands](commands.md), [Configuration](configuration.md), [Go to production](go-to-production.md).*
