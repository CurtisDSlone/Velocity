---
name: velocity
description: Write, test and change code in a Velocity application (a Rust project with a Velocity.toml, #[velocity::component], #[transition] or #[binding]). Use it before adding a feature, a transition, a policy, a binding or a test in such a project, and whenever `cargo velocity check` reports a failure or a refusal that needs decoding.
---

# Velocity

Ordinary Rust plus one rule: anything the program does to the outside world goes through a **transition**, and every transition passes through a **monitor** that decides whether it may run and records what happened. That record is your feedback. You do not judge a change by reading your own code; you run the check and read what the monitor recorded.

- **Inner loop:** edit, then `cargo velocity check --json`. It runs only the tests whose inputs changed, so run it after every edit that could change behavior.
- **Finish gate:** `ok` is `true`, and you have told the person which traces are new or changed and what they show.
- **A person's decisions, never yours:** `approve`, `rollback`, `bootstrap` over an accepted composition, `carry_forward`, `[[outside]]`. Report the diff and the command.

> **Preview:** anything may change before 0.2. Tested on Linux with Rust 1.92 and stable. The monitor is in-process: it makes effects explicit, tested and recorded. It is not a sandbox.

This skill matches Velocity `0.1.0`.

## The pieces

- A **port** is a trait for one outside capability (a signer, a shell, a mail sender).
- A **binding** is an implementation of a port. There is a production one and at least one replay or fake one for tests.
- A **component** is a struct holding ports. Its `#[transition]` methods are the only code that calls them.
- A **policy** is a YAML file saying which approval and how many calls a transition is allowed.
- A **trace** is the monitor's record of one test: each transition asked for, the approval presented, and whether it was applied, denied or rejected.

## Write this

| Write | Not |
|---|---|
| the port call inside a `#[transition]` method | `std::fs`, a crate or the port called from anywhere else |
| `const SEND: &str = "mail.send.v1"` used in every attribute | the same string typed in three places |
| `#[transition(id = SEND, port = PORT)]` | `policy = ..., capability = ...` when they follow the ID |
| `fn send(&self, to: String) -> Result<String, String>` | `&str` parameters, `impl Trait`, a bare return type |
| `session.invocation(&monitor, "send").approved_by("editor")` | an invocation built by hand |
| `#[velocity::test] fn t(monitor: &mut LocalTransitionMonitor, session: &mut Session)` | a monitor built in each test |
| `#[velocity::replay(port = PORT)]` or `#[velocity::fake(port = PORT)]` on the port trait | a replay or fake written by hand |
| `#[binding(port = PORT, mode = "production")]` on the struct and bare `#[binding]` on its impl | `#[allow(clippy::disallowed_methods)]` in a component |
| `kind = "read"` on a transition that only reads | a read made outside a transition, or a second component for it |
| `.guard(Guard::on(SEND).while_in("Task", ["Verified"]))` in the composition | an `if` in the caller about another component's state |
| a policy with no `budgets` when there is no limit | a large invented limit |
| `denies` for inputs you can name, the binding for the rest, and a word to the person | an approval role nobody holds, standing in for an allow-list |
| `Err("not found: a.txt".into())`, one line, fixed prefix | a panic, or an error with line breaks |
| fixed session IDs and inputs in tests | timestamps, random values, process IDs, temporary paths |
| the diff and the command, reported to the person | `cargo velocity approve`, or a loosened policy, to get a pass |

## The loop

```text
cargo velocity check --json
```

From a workspace root, point at the application with `--config=<path>/Velocity.toml`. Exit code 0 means the run stands. The fields to read first:

| Field | What you do |
|---|---|
| `ok` | Stop iterating only when this is `true`. When the check stopped before running anything, `ok`, `error` and `next` are the only fields. |
| `next` | What to do, most pressing first. Follow it. |
| `tests[].status` | `passed`, `failed` or `reused`. For `failed`, read `tests[].output` and fix the code. |
| `checks[].status` | A command from `[[checks]]`, usually clippy. Read `checks[].output` and fix the code. Do not remove the entry or add `#[allow]`. |
| `tests[].traces[].verdict` | `unchanged`: nothing to do. `changed` or `missing`: read `diff`; unintended means a regression. `unapproved`: new behavior, read `content` and tell the person. |
| `transitions_without_policy` | Fails the check. Add the policy file to `velocity/policies/`. |
| `transitions_without_evidence` | Write a test that calls each one. |
| `effects_without_port` | If you wrote one, put it behind a port and call it from a transition. |

Every other field, the trace format, history, metrics and recovering from a failed check: [report.md](references/report.md).

## Rules

1. **Never approve a trace or accept a composition.** `cargo velocity approve`, and `bootstrap` when it would replace a composition a person accepted, are a person's decisions and refuse to run without a terminal. Do not work around it. Report the diff and the command, and let the person run it.
2. **Every outside effect goes through a port inside a transition.** No file, network, process, clock or random call anywhere else in a component. A binding's port methods panic when called from anywhere but a transition declared on that port. `check` lists direct uses of `std::fs`, `std::net`, `std::process::Command`, their `tokio` equivalents and the clock in `effects_without_port`, and a project made by `cargo velocity new` has a `clippy.toml` that forbids those calls outside a binding. When you add a crate that reaches the outside world, add the functions that open it to that file. What a dependency does inside itself is not seen, so that part of the rule is on you. Declaring a place under `[[outside]]` in `Velocity.toml` is a person's decision.
3. **Do not use `velocity::outside_monitor` to get past that.** It opens one named port with no monitor in front of it, and exists for a test of a binding itself and for a port that hosts the application, such as a UI host. `check` lists every use outside test code. If a call is refused, call the transition.
4. **Do not loosen a rule to get a pass.** A policy's approval or budget, an `unless`, a guard, a `[[modules]]` entry, a line in `clippy.toml` or `[[checks]]`: each is a rule a person set. Change one only when asked, and say so plainly.
5. **Keep tests deterministic.** Traces are compared byte for byte.
6. **Do not delete the store or stored traces** to clear a failure.

## Where things go

| Path | What it holds |
|---|---|
| `src/composition.rs` | the function that builds the composition, marked `#[velocity::composition]`, and `policies()` |
| `src/<component>.rs` | one component per file: its port trait, bindings, transitions and tests |
| `velocity/policies/*.yaml` | one policy per file. Every file here is loaded; nothing lists them |
| `Velocity.toml` | the package whose composition is tracked, the tests to run, `[[checks]]`, `[[invariants]]`, and `[[modules]]`: what each module may name. Read it before adding a `use`. A `[[tests]]` entry names one transition and one binding that must exist: change them when you remove or rename that component ([report.md](references/report.md)) |
| `clippy.toml` | the calls this application's own code may not make outside a binding |
| `README.md` | what the project is and where its files are. Keep its table and its run line true as components come and go |
| `.velocity-store/` | results, traces and approvals. Not in git |

## Starting a project and adding to it

The scaffolder only creates files from templates. It never builds, runs or edits anything, and it refuses to write over a file that exists. It prints what is left for you to do; `--json` gives `created` and `next`.

```text
cargo velocity new mailroom
```

creates a project that builds, passes its tests and passes `cargo velocity check` as generated. Run `cargo fmt` on generated files. Inside a cargo workspace it prints the member line to add to the workspace's `Cargo.toml`; nothing builds until you add it.

```text
cargo velocity add component Mailer --port=mail.out --transition=mail.send.v1 \
  --capability=mail.send --approval=editor --limit=5
```

creates `src/mailer.rs` (port trait, fake binding, component, one transition and its tests) and `velocity/policies/mail.send.yaml`. Leave out `--approval` for an action that needs none and `--limit` for one with no limit: nothing is written for either. `Velocity.toml` needs no change. Then do the steps it prints:

1. Add `mod mailer;` to `src/main.rs`.
2. Add `.with::<crate::mailer::Mailer<crate::mailer::FakeMailerPort>>()` to the chain in `composition()` in `src/composition.rs`. Until you do, `check` stops with "policy mail.send governs mail.send.v1, which no component declares".
3. Replace the placeholder port method and the fake's answer with the real capability, and write a production binding beside the fake when there is one.
4. Run `cargo velocity check --json`.
5. The new file starts with `#![allow(dead_code)]`, because nothing outside its tests calls the component yet. Remove that line once something does.

Prefer a new component per capability, each on a port of its own. `add component` always writes a new port trait and a new fake, so do not point it at a port ID another component already declares: for a second component on an existing port, write the file by hand and import that port's trait ([state.md](references/state.md)). It writes stateless code only. To add a second transition to a component that exists:

```text
cargo velocity add transition mail.recall.v1 --port=mail.out --capability=mail.recall
```

creates the policy file and prints the method to paste into that component's `#[component] impl` block. Add a test that calls it.

Adding a component, port or binding changes the composition. Until a person has accepted one, `check` follows whatever the application describes. Once a person has, `check` still runs the tests and reports the difference in `composition_change`. That is expected; tell the person, who accepts it with the `bootstrap` command in `next`.

## The CLI

`cargo velocity` with no arguments prints every command. `check`, `graph`, `modules`, `invariants`, `explore` and `counterexample` take `--config=<Velocity.toml>` and `--json`.

| Question | Command |
|---|---|
| Does it stand? | `check [--json] [--reason=<text>] [--store=<dir>]` |
| What did a test do? | `show <store> <test-id> [trace]` |
| What changed, and when? | `log <store> [ref]` / `diff <store> <revision> <revision>` / `history <store>` / `last-good <store>` |
| Why did the check fail? | `diagnose <store>` / `recover <store> [--path=<file>]` / `restore <store> <revision> [--path=<file>]` (previews; `--apply` writes) |
| What states and layers are declared? | `graph` / `invariants` / `explore` / `counterexample [--depth=N]` / `modules` |
| What has the loop cost? | `metrics <store>` |
| Create files | `new <name>` / `add component ...` / `add transition ...` / `skill [project-dir]` |
| A person's, at a terminal | `approve <store> <test-id> --by <approver>` / `bootstrap <store> <Velocity.toml>` / `rollback <store> <ref>` |

A revision is `<ref>`, `<ref>~<n>` (n moves back) or an object ID. The store is `.velocity-store` beside `Velocity.toml` unless `--store` says otherwise.

## Install

Needs Rust 1.92 or later with `rustfmt` and `clippy`.

```text
cargo install --locked --git https://github.com/CurtisDSlone/Velocity --tag v0.1.0 cargo-velocity
```

A project made by `cargo velocity new` depends on `velocity` from the same repository at the same tag, so the tool and the crate agree. `cargo velocity skill <project-dir>` copies this skill into a project that lacks it.

## Where to read next

| Need | Read |
|---|---|
| Every report field, traces, history, metrics, recovery | [references/report.md](references/report.md) |
| Calling a transition, names, policy files, reads, calls by ID | [references/transitions.md](references/transitions.md) |
| Binding a cargo crate, replay and fake bindings, compositions | [references/bindings.md](references/bindings.md) |
| State contracts, guards, invariants, a ledger that refuses to open | [references/state.md](references/state.md) |
| Writing tests, the generated suite, what a pass shows | [references/testing.md](references/testing.md) |
| A denial, a rejection, a panic or a refused command | [references/refusals.md](references/refusals.md) |
| A whole program | [examples/](examples/src/main.rs): `mailer.rs`, `notes.rs`, `task.rs`, `composition.rs` |
| The framework's own documentation | <https://github.com/CurtisDSlone/Velocity/tree/main/docs> |
