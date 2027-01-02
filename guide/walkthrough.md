# Walk through a real app

The other pages in this part build a small program. This one takes an app that is already built and
goes through a working day with it: see what it is made of, check it, loosen a rule, take a
shortcut, go back, and accept the result.

The app is Shipyard, in `examples/shipyard`. It releases a project in six stages: read, preflight,
test, build, sign and publish. A release is a good thing to hold to rules, because a bad one cannot
be taken back. Nothing here publishes anything: the runs are replayed from files in `scenarios/`.

You need the `cargo velocity` command ([Install](install.md)) and a clone of the Velocity
repository. Begin with no uncommitted changes, and stay in this directory for the whole page:

```sh
cd examples/shipyard
```

## 1. See what it may do

```sh
cargo run -q -- plan
```

```text
read       release.read.v1       approval: none             at most 1 per run
preflight  release.preflight.v1  approval: none             at most 1 per run
test       release.test.v1       approval: none             at most 1 per run
build      release.build.v1      approval: none             at most 1 per run
sign       release.sign.v1       approval: none             at most 1 per run
publish    release.publish.v1    approval: release-manager  at most 1 per run
...
```

Each line is a **transition**, an action that has to pass the monitor. The approvals and limits come
from the [policy files](policy-files.md) in `velocity/policies/`, not from the code.

Now a run in which nobody approves:

```sh
cargo run -q -- replay no-approval
```

```text
Nobody approves, so the run stops at publish.
...
sign       ran          signed with key replay-key
publish    refused      policy requires an approval that was not given
```

## 2. Check it

```sh
cargo velocity check
```

```text
...
test result: ok. 44 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.02s
...
Publisher needs registry.publish
...
verification=passed review=available
...
ran=1 reused=0 failed=0
next: continue
...
```

| The line | Says |
|---|---|
| `Publisher needs registry.publish` | the one way to the outside that this component has asked for. There is one such line for each component |
| `verification=passed` | the tests pass, and so do the rules that Velocity adds |
| `review=available` | there is behavior that nobody has accepted yet. It does not stop you |
| `next:` | what to do now. Read these first when a check fails |

The full output also names a place in `examples/ui` that opens a port with no monitor, and four
crates declared free of effects. They are there for a person to judge, and the last step comes back
to the crates. [Check report](check-report.md) explains every line.

## 3. Look at the tree

The check has stored what the app is made of:

```sh
cargo velocity inspect .velocity-store
```

```text
composition=shipyard
components=8
bindings=8
binding ReleaseReader.project.files -> ReplayFiles [shipyard@0.1.0 Replay]
binding Preflight.tools.web -> ReplayWeb [shipyard@0.1.0 Replay]
binding TestRunner.tests.shell -> ReplayTests [shipyard@0.1.0 Replay]
binding Builder.build.shell -> ReplayBuild [shipyard@0.1.0 Replay]
binding Signer.crypto.signer -> ReplaySigner [shipyard@0.1.0 Replay]
binding Publisher.registry.publish -> ReplayRegistry [shipyard@0.1.0 Replay]
binding UiShell.ui.host -> HeadlessHost [example-ui@0.1.0 Replay]
binding Desk.desk.files -> MemoryDesk [shipyard@0.1.0 Fake]
```

Read a line as: component, port, and what is plugged in. Every one is a `Replay` or a `Fake`, so
this is the app as it is tested. The real registry is not in the list. What a passing check says
about that one is only what the tests that use it directly have asked.

Before you change something, ask what stands on it:

```sh
cargo velocity impact policy:release.publish
```

```text
...
  "dependents": [
    "test:shipyard",
    "transition:release.publish.v1"
  ],
...
```

[Commands](commands.md#look-at-the-program) has the other questions you can ask.

## 4. Mark a place to come back to

```sh
cargo velocity checkpoint --objective="Ship what was approved, once"
```

```text
...
checkpoint=107225fd...
last-good=107225fd...
...
ran=0 reused=1 failed=0
...
```

From now on each check also keeps the source it looked at. Nothing ran, because nothing had changed.
This page shortens the long hashes.

## 5. Loosen a rule

Let a run publish twice. In `velocity/policies/release.publish.yaml`, change the limit:

<!-- replace: velocity/policies/release.publish.yaml ::         limit: 1 -->
```yaml
        limit: 2
```

No Rust has changed, and the program does something new:

```sh
cargo run -q -- replay second-publish
```

```text
...
publish    ran          published as widget/1.2.0
publish    ran          published as widget/1.2.0
```

Before the edit, the second line said `refused      policy allows no more of these in one run`. Now
check:

```sh
cargo velocity check
```

```text
...
    publisher::tests::an_approved_publish_runs_once_per_run
    scenario::tests::a_second_publish_in_one_run_is_refused_on_budget
    tests::the_plan_states_what_the_policies_require

test result: FAILED. 41 passed; 3 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.02s
...
verification=failed review=available
...
next: repair
...
```

Three tests ask for the old limit, so they fail. That is the app's own work: its authors wrote a
test that spends the limit. A limit that no test spends can be loosened and still pass, until
somebody has accepted the composition. [Change it, and accept what it
does](change-and-accept.md#a-rule-that-got-looser) shows that case.

If you had meant it, you would change the tests too. You did not, so ask what going back one check
would change:

```sh
cargo velocity restore .velocity-store feedback/latest~1
```

```text
{
  "applied": false,
  "from": "ebe3f4e3...",
  "next": "check",
  "paths": [
    "examples/shipyard/velocity/policies/release.publish.yaml"
  ],
  "to": "107225fd..."
}
```

One file, and the right one. Take it, and check again:

```sh
cargo velocity restore .velocity-store feedback/latest~1 --apply
cargo velocity check
```

```text
...
ran=1 reused=0 failed=0
next: continue
...
```

## 6. Take a shortcut

Somebody wants a log of what was published, and writes it where it is easiest. In `release_publish`,
in `src/publisher.rs`, add a line above `self.port.publish(&package)`:

<!-- before: src/publisher.rs ::         self.port.publish(&package) -->
```rust
let _ = std::fs::write("published.log", &package.version);
```

```sh
cargo velocity check
```

```text
...
test result: ok. 44 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.02s
...
verification=failed review=available
...
no port: examples/shipyard/src/publisher.rs:118 std::fs::write reaches the outside world with no port
ran=1 reused=0 failed=0
next: repair
...
```

**It compiles, all 44 tests pass, and the check fails.** The component said that it needs
`registry.publish`, and this line also writes a file. No policy covers that, no trace shows it, and
no test can stand in for it. The tests have even written the file into your project.

To keep the log, give it a port and a transition of its own, as [Your first
program](first-program.md) does with its board. To drop it, go back to the last check that passed,
which has a name:

```sh
cargo velocity last-good .velocity-store
```

```text
{
  "revision": "d1b52a18..."
}
```

```sh
cargo velocity restore .velocity-store <revision> \
  --path=examples/shipyard/src/publisher.rs --apply
rm published.log
cargo velocity check
```

```text
...
verification=passed review=available
...
```

`--path` takes one file and leaves your other edits alone. It counts from the top of the repository.
`git status` now shows no changes: the store is not in Git.

> **Note:** There is also a `recover` command, which picks the file for you when a test has started to fail. It does
> not help with the two failures on this page: it never touches a policy, and here no test failed.
> [Recover](recover.md) says which to use when.

## 7. Accept it

So far each check has looked at the app by itself or beside the check before. To hold the app to
what it does **now**, a person accepts two things.

**What it does.** Read the traces, which are the record of each test's calls, and approve them under
your own name:

```sh
cargo velocity show .velocity-store shipyard
cargo velocity approve .velocity-store shipyard --by Ada
```

This is the one that matters most in the list. The first publish is applied, and the second is
denied:

```text
== monitor.publisher.tests.an_approved_publish_runs_once_per_run (not approved) ecaeaba2...
#1 release.publish.v1 on Publisher.registry.publish [ReplayRegistry Replay] capability=registry.publish approval=release-manager -> applied
...
#2 release.publish.v1 on Publisher.registry.publish [ReplayRegistry Replay] capability=registry.publish approval=release-manager -> denied: Budget
...
```

**What it is made of.** This is `bootstrap`:

```sh
cargo velocity bootstrap .velocity-store Velocity.toml
```

It accepts the tree of step 3, the policies, the lint rules, the security settings, and the crates
that `Velocity.toml` lists as free of effects. Shipyard lists `serde`, `serde_json`, `sha2` and
`toml`, each with a reason. Read those before you run it, because you are agreeing with them.

Both commands want a person at a terminal, and refuse a script or an agent. What changes afterwards:

| Somebody | Before you accept | After |
|---|---|---|
| changes what a test's calls do | the difference shows once | the trace is `CHANGED` in every check until it is settled |
| changes a policy | it shows only if it changes what a test sees | the check says `composition changed` until you accept it or it is put back |
| gives a component another port or binding | the check says so once | the same, in every check |
| uses a crate outside a binding, without listing it | the check says so | the check fails |

You do not have to accept in order to work. Do it when the behavior is one you want to keep. The
store is not in Git, so this holds for your copy only. [Review and approve](review-and-approve.md)
shows how to accept one trace at a time, and how to take a decision back.

## 8. Hand it to an agent

An agent can do steps 1 to 6 by itself, and the `next:` lines tell it where it stands. It cannot do
step 7. So ask for the result, and keep the decision:

```text
Add a log of published versions to Shipyard. Give it its own port, transition and policy.
Work until `cargo velocity check` passes. Then show me what changed in behavior and in the
composition, and the commands I should run to accept it.
```

That is the shortcut of step 6, done properly. [Work with an agent](with-an-agent.md) shows how to
review what comes back.

## When it goes wrong

| You see | Do this |
|---|---|
| `use a separate development store for each Velocity.toml` | the store was made with another `Velocity.toml`. Run the commands in `examples/shipyard` |
| `restore` lists files you did not expect | other edits were made since that check. Name the one you want with `--path` |
| `no port:` names `published.log` again | the line is still in `src/publisher.rs` |

*More: [The store](store.md), [Policies](policies.md), [Go to production](go-to-production.md).*
