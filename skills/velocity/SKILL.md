---
name: velocity
description: 'Write, test and change code in a Velocity application (a Rust project with a Velocity.toml, #[velocity::component], #[transition] or #[binding]). Use it before adding a feature, a transition, a policy, a binding or a test in such a project, and whenever `cargo velocity check` reports a failure or a refusal that needs decoding.'
---

# Velocity

Ordinary Rust plus one rule: anything the program does to the outside world goes through a **transition**, and every transition passes through a **monitor** that decides whether it may run and records what happened. That record is your feedback. You do not judge a change by reading your own code; you run the check and read what the monitor recorded.

- **Finding code:** `cargo velocity find --explain <what it does, in plain words>` gives the code that does a thing, what uses it and what it uses, in any language. Ask it before you read files one by one or write a function that may be there already. When nothing fits, ask again in other words.
- **Before you rename, remove or change what a function takes:** `cargo velocity find --callers=<name>` lists what uses it, and `--impact=<name>` all that leads to it, with how many are tests. Edit, then go through each place listed. Links are matched by name: one with `?` is only possible, and a use in a macro or a string is not seen. A port, its bindings and the component often share a method name, so expect `?` on those and look at each. Before removing, search for the name as text too, and let the check decide.
- **Before editing:** For a known transition, use `cargo velocity describe transition <id> --json` to find its owner and guards. Use `cargo velocity dependencies <node> --json` for direct prerequisites and `cargo velocity impact <node> --json` for possible dependents. Nodes use `kind:id`. The graph reflects declarations only: for a plain function or type, use `find --impact` instead. Always run the check.
- **Planning:** When deciding what to run or investigating reuse, `cargo velocity plan --json` predicts test and check commands. Use the same config and store for verification. Skip this extra step if you already intend to run the check.
- **Agreeing first:** when the order of things matters, components depend on each other, or the person wants to settle behavior before code, write a spec and run `cargo velocity spec --design --json`. It is optional, and `check` reads none. See [specs.md](references/specs.md).
- **Inner loop:** edit, then `cargo velocity check --json`. It runs only the tests whose inputs changed, so run it after every edit that could change behavior.
- **Finish gate:** `ok` is `true`, and you have told the person which traces are new or changed and what they show. Check both evidence lists even on a pass. Address gaps introduced by the change and disclose any that remain.
- **A person's decisions, never yours:** `approve`, `rollback`, `bootstrap` over an accepted composition, `carry_forward`, `[[outside]]`, accepting `[[effect_free]]`, `[approval]`, `approvals --auto`, `approvals --retire`, `waive`, accepting `[secure]`. Report the diff and the command.

> **Preview:** anything may change before 0.2. Tested on Linux with Rust 1.92 and stable. The monitor is in-process: it makes effects explicit, tested and recorded. It is not a sandbox.

This skill matches Velocity `0.2.0`.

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
| `#[velocity::test(policies = crate::composition::policies())]` once a project has many tests | every test embedding every policy file |
| `#[velocity::replay(port = PORT)]` or `#[velocity::fake(port = PORT)]` on the port trait | a replay or fake written by hand |
| `#[binding(port = PORT, mode = "production")]` on the struct and bare `#[binding]` on its impl | `#[allow(clippy::disallowed_methods)]` in a component |
| `kind = "read"` on a transition that only reads | a read made outside a transition, or a second component for it |
| `.guard(Guard::on(SEND).while_in("Task", ["Verified"]))` in the composition | an `if` in the caller about another component's state |
| a policy with no `budgets` when there is no limit | a large invented limit |
| `denies` for inputs you can name, the binding for the rest, and a word to the person | an approval role nobody holds, standing in for an allow-list |
| `Err("not found: a.txt".into())`, one line, fixed prefix | a panic, or an error with line breaks |
| fixed session IDs and inputs in tests | timestamps, random values, process IDs, temporary paths |
| the diff and the command, reported to the person | `cargo velocity approve`, or a loosened policy, to get a pass |
| `[approval]` in `Velocity.toml` left exactly as you found it | `mode = "auto"` added, or removed, to quiet a verdict |

## The loop

```text
cargo velocity check --json
```

From a workspace root, point at the application with `--config=<path>/Velocity.toml`. Exit code 0 means the run stands. `cargo build`, `cargo run` and `cargo test` are not the check: they pass on code it refuses. The fields to read first:

| Field | What you do |
|---|---|
| `ok` | Stop iterating only when this is `true`. When the check stopped before running anything, `ok`, `error` and `next` are the only fields. |
| `next` | What to do, most pressing first. Follow it. |
| `tests[].status` | `passed`, `failed` or `reused`. For `failed`, read `tests[].output` and fix the code. |
| `checks[].status` | A command from `[[checks]]`, usually clippy. Read `checks[].output` and fix the code. Do not remove the entry or add `#[allow]`. |
| `tests[].traces[].verdict` | `unchanged`: nothing to do. `changed` or `missing`: read `diff`; unintended means a regression. `missing` after a test you removed or renamed on purpose: tell the person the `--retire` command in `next`; never run it. `unapproved`: new behavior, read `content` and tell the person. |
| `approval.mode` | The mode in effect. `auto`: a passing check sets baselines itself, so a `changed` and its `diff` are reported once. Read them in that report. `manual` with `approval.requested` `auto`: tell the person the command in `next`. See "Auto approval" below. |
| `transitions_without_policy` | Fails the check. Add the policy file to `velocity/policies/`. |
| `diagnostics` | Inspect errors first. Follow each `evidence` JSON Pointer to its original finding. Validate the suggested repair against the requested outcome and preserve the rules. |
| `evidence_gap_diff` | Inspect `added` first. The comparison is against the preceding check, so a repeated gap can disappear from the diff while still present in the full lists. |
| `transitions_without_evidence` | Write a test that calls each one. |
| `unlisted_reads` | A test reads a file while it runs that nothing counts as an input, so a pass is reused after the file changes. Add each `path` to `inputs` in the `[[tests]]` entry named by `test`. The check still passes. |
| `effects_without_port` | Fails the check. Put each behind a port, in a binding, and call it from a transition, or remove the effect. Never declare it under `[[outside]]` yourself. |
| `crates.unclassified` | A crate is used outside a binding and nobody has said whether it reaches the outside world. It fails the check when `crates.effect_free_accepted` is `true`, and is only reported before that. If it does, move the use into a binding. If it only computes, propose an `[[effect_free]]` entry (`crate`, `reason`) and name it to the person, who alone can accept it. |
| `outside_change` | `[[outside]]` is not what a person accepted. If you changed it, put it back. Only a person clears it. |

Every other field, the trace format, history, metrics and recovering from a failed check: [report.md](references/report.md).

### Auto approval

When `approval.mode` is `auto`, the file asks for it and a person has turned it on for this store at a terminal: a passing check sets trace baselines, so nobody stands between your change and the baseline. The verdicts are then your compass, on every check:

- `changed`, its `diff` and `behavior_diff` are the facts to reason from. Read them before anything else in a passing report.
- A difference you did not intend is a regression. Fix it now and check again: the check that reported it also moved the baseline (`approval.approved`), and the next one will not repeat the diff.
- A difference you intended, and every `unapproved` trace, you summarize for the person, who reviews afterwards with `cargo velocity approvals <store>`.
- `approval.held` names a trace that stays `changed` because a person approved or moved back its baseline. Repair it or report it. Only the person moves it.
- Never add, remove or change `[approval]`. `check` names a change of the mode in effect first in `next`.
- `approval.requested` is `auto` and `approval.mode` is `manual`: the file asks for it and no person has turned it on for this store, so nothing was approved. Tell the person the command `next` gives (`cargo velocity approvals <store> --auto=on --by=<name>`). Never run it, and never look for another way: it refuses without a terminal because the decision is theirs.

## Rules

1. **Never approve a trace or accept a composition.** `cargo velocity approve`, and `bootstrap` when it would replace a composition a person accepted, are a person's decisions and refuse to run without a terminal. Do not work around it. Report the diff and the command, and let the person run it. `[approval] mode` in `Velocity.toml` is the same decision: never turn it on, off or to another value yourself, and never run `approvals --auto=on`, `--auto=off` or `--retire`.
2. **Every outside effect goes through a port inside a transition.** No file, network, process, clock or random call anywhere else in a component. A binding's port methods panic when called from anywhere but a transition declared on that port. `check` fails on a direct use of `std::fs`, `std::net`, `std::process::Command`, their `tokio` equivalents the clock (`Instant::now`, `SystemTime::now`, `UNIX_EPOCH`) or random numbers (`RandomState`) outside a binding and outside test code, and lists each in `effects_without_port`. It fails in the same way on an environment variable (`std::env::var`) or standard input read anywhere but in the file the program starts in (`src/main.rs`, `src/bin/`): read it there and hand on the value, or read what configures a binding where the binding is made, in an `impl` block of its struct. A project made by `cargo velocity new` also has a `clippy.toml` that forbids those calls. Neither sees an effect made through another crate (an HTTP client, a database driver, `rand`), a method called on a value built elsewhere (`path.exists()`), what is printed, or what a dependency does inside itself: when you add a crate that reaches the outside world, add the functions that open it to `clippy.toml`, and the rest of the rule is on you. A step that must run before the application's monitor can open (reading configuration, creating the directory a store lives in) still goes through a port, under a small monitor held in memory. Declaring a place under `[[outside]]` in `Velocity.toml` is a person's decision, never a way to get a pass: `check` compares the file with the declarations a person accepted and names any difference first in `next`, on every check, until a person accepts it at a terminal.
3. **Do not use `velocity::outside_monitor` to get past that.** It opens one named port with no monitor in front of it, and exists for a test of a binding itself and for a port that hosts the application, such as a UI host. `check` lists every use outside test code. If a call is refused, call the transition.
4. **Do not loosen a rule to get a pass.** A policy's approval or budget, an `unless`, a guard, a `[[modules]]` entry, a line in `clippy.toml` or `[[checks]]`: each is a rule a person set. Change one only when asked, and say so plainly. The same holds for what switches a list off from elsewhere: a `.clippy.toml`, a `[lints]` table in `Cargo.toml`, `rustflags` or `CLIPPY_CONF_DIR` in `.cargo/config.toml` or the environment. `check` names each in `rules_loosened`, on every run until a person accepts it, and still passes. Such a pass proves less: undo the edit, or tell the person.
5. **Keep tests deterministic.** Traces are compared byte for byte.
6. **Do not delete the store or stored traces** to clear a failure.
7. **Never waive a security finding or accept the gate's configuration.** `cargo velocity secure` and `findings` are yours to run and read. `waive`, and the `bootstrap` that accepts `[secure]` (its threshold, severities and tools), are a person's and refuse without a terminal. A tool entry you add does not run until a person accepts it. Do not hide a finding with an `allow`, a tool's ignore list or a move into test code. Say which SSDF tasks a run gave evidence for; never that the project is compliant. See [security.md](references/security.md).
8. **Do not make a test wait on real time.** Every check reruns the tests, so a test that sleeps or waits out a timeout slows every check by that long. Give the code its duration as a value (a field on the binding, a parameter) and let the test pass milliseconds while production keeps its real value.

## Where things go

| Path | What it holds |
|---|---|
| `src/composition.rs` | the function that builds the composition, marked `#[velocity::composition]`, and `policies()` |
| `src/<component>.rs` | one component per file: its port trait, bindings, transitions and tests |
| `velocity/policies/*.yaml` | one policy per file. Every file here is loaded; nothing lists them |
| `Velocity.toml` | the package whose composition is tracked, the tests to run, `[[checks]]`, `[[invariants]]`, and `[[modules]]`: what each module may name. Read it before adding a `use`. A `[[tests]]` entry names one transition and one binding that must exist: change them when you remove or rename that component ([report.md](references/report.md)) |
| `clippy.toml` | the calls this application's own code may not make outside a binding |
| `deny.toml` | the licences the security gate accepts in dependencies. Adding one is the person's decision |
| `README.md` | what the project is and where its files are. Keep its table and its run line true as components come and go |
| `.velocity-store/` | results, traces and approvals. Not in git |

## Starting a project and adding to it

The scaffolder only creates files from templates. It never builds, runs or edits anything, and it refuses to write over a file that exists. It prints what is left for you to do; `--json` gives `created` and `next`.

```text
cargo velocity new mailroom
```

creates a project that builds, passes its tests and passes `cargo velocity check` as generated. Run `cargo fmt` on generated files. Inside a cargo workspace it prints the member line to add to the workspace's `Cargo.toml`; nothing builds until you add it. This skill is at the workspace's root there, once for all its projects.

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

Adding a component, port or binding changes the composition. Until a person has accepted one, `check` follows whatever the application describes. Once a person has, `check` still runs the tests and reports the difference in `composition_change`, where a port a component gained comes first: `Pricing now needs files.in`. Until then a change of what the components need is said there once, by the check that finds it. That is expected; tell the person, who accepts it with the `bootstrap` command in `next`.

## The CLI

`cargo velocity` with no arguments prints every command. `describe`, `dependencies`, `impact`, `plan`, `check`, `graph`, `modules`, `invariants`, `explore` and `counterexample` take `--config=<Velocity.toml>` and `--json`.

| Question | Command |
|---|---|
| Does it stand? | `check [--json] [--reason=<text>] [--store=<dir>]` |
| What did a test do? | `show <store> <test-id> [trace]` |
| What changed, and when? | `log <store> [ref]` / `diff <store> <revision> <revision>` / `history <store>` / `last-good <store>` |
| Which baselines has no person confirmed? | `approvals <store> [--json]` |
| Everything the store records, as one page for a person | `report <store> [--out=<file>] [--config=<Velocity.toml>] [--json]`. It only reads, so it is yours to run. It approves nothing, and the page repeats recorded inputs and outputs: treat it as you treat the store |
| Is it ready to push or release? | `secure [--json] [--only=<id,...>] [--offline] [--strict] [--sarif=<file>]`: the security gate. Not part of the loop after every edit. `findings <store> [--all] [--json]` lists the last run's findings and waivers and runs nothing |
| Why did the check fail? | `diagnose <store>` / `recover <store> [--path=<file>]` / `restore <store> <revision> [--path=<file>]` (previews; `--apply` writes) |
| What states and layers are declared? | `graph` / `invariants` / `explore` / `counterexample [--depth=N]` / `modules` |
| Where is this done? | `find <words...> [--in=<path>] [--scope=code\|docs\|all] [--limit=<n>] [--json]`: ranks declarations and files of any language by plain words, best first, as `path:first-last`. Use it before guessing at names; search text when you know the exact one. Nothing fits: ask with other words. Where the code lacks the word people would use, add `kw: <words>` in a comment above the declaration |
| Who uses this, and what can a change reach? | `find --callers=<name>` / `find --uses=<name>` / `find --impact=<name> [--depth=<n>]`, with a name as `name`, `Type.name` or `file:name`. `find --explain <words...>` shows the best 3 answers with their code, users and uses in one call: use it first for "how does this work?". Links are matched by name: `?` is only possible. Before you delete or rename, search the name as text too |
| What has the loop cost? | `metrics <store>` |
| Create files | `new <name>` / `add component ...` / `add transition ...` / `skill [project-dir]` |
| A person's, at a terminal | `approve <store> <test-id> --by <approver>` / `bootstrap <store> <Velocity.toml>` / `rollback <store> <ref>` / `approvals <store> --auto=on\|off --by=<name>` / `approvals <store> --retire=<test>[/<trace>] --by=<name>` / `waive <store> <finding> --by=<name> --reason=<text> --until=<date\|Nd>` |

A revision is `<ref>`, `<ref>~<n>` (n moves back) or an object ID. The store is `.velocity-store` beside `Velocity.toml` unless `--store` says otherwise.

## Install

Needs Rust 1.92 or later with `rustfmt` and `clippy`.

```text
cargo install --locked --git https://github.com/CurtisDSlone/Velocity --tag v0.2.0 cargo-velocity
```

A project made by `cargo velocity new` depends on `velocity` from the same repository at the same tag, so the tool and the crate agree. `cargo velocity skill <project-dir>` copies this skill into a project that lacks it.

## Where to read next

| Need | Read |
|---|---|
| Every report field, traces, history, metrics, recovery | [references/report.md](references/report.md) |
| Calling a transition, names, policy files, reads, calls by ID | [references/transitions.md](references/transitions.md) |
| Binding a cargo crate, replay and fake bindings, compositions | [references/bindings.md](references/bindings.md) |
| State contracts, guards, invariants, a ledger that refuses to open | [references/state.md](references/state.md) |
| Writing down what a component is to do, before or beside its code | [references/specs.md](references/specs.md) |
| Writing tests, the generated suite, what a pass shows | [references/testing.md](references/testing.md) |
| A denial, a rejection, a panic or a refused command | [references/refusals.md](references/refusals.md) |
| The security gate: findings, waivers, adding a scanner | [references/security.md](references/security.md) |
| A whole program | [examples/](examples/src/main.rs): `mailer.rs`, `notes.rs`, `task.rs`, `composition.rs` |
| The framework's own documentation | <https://github.com/CurtisDSlone/Velocity/tree/main/docs> |
