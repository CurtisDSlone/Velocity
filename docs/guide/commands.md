# Commands

![A cabinet of small drawers. One is pulled out, and one card stands up from the rest](art/cover-lookup.svg)

Every `cargo velocity` command: what it is for, its options, what it touches and what it prints.
Most days need one of them, [`check`](#check). The rest are for starting, for looking, for
undoing, and for the few decisions that are a person's.

![The commands placed in the work: start, the loop of edit and check, a desk where a person decides, and the release. Below hang the commands that look at the program, the past and a failure](art/commands-moments.svg)
*Find the moment you are in, then the command. Square marks are the ones that need a person.*

| You want to | Command |
|---|---|
| start a project, or add a piece to one | [`new`](#new), [`add`](#add), [`init`](#init), [`skill`](#skill) |
| know whether the program still holds | [`check`](#check), [`plan`](#plan), [`test`](#test) |
| see what the program is made of | [`describe`](#describe), [`dependencies`](#dependencies), [`impact`](#impact), [`affected`](#affected), [`inspect`](#inspect), [`modules`](#modules) |
| see its states and the rules over them | [`graph`](#graph), [`invariants`](#invariants), [`explore`](#explore), [`counterexample`](#counterexample) |
| read what happened | [`show`](#show), [`log`](#log), [`diff`](#diff), [`history`](#history), [`metrics`](#metrics), [`report`](#report) |
| agree on what to build, and compare | [`spec`](#spec) |
| get back to something that worked | [`checkpoint`](#checkpoint), [`diagnose`](#diagnose), [`recover`](#recover), [`restore`](#restore), [`last-good`](#last-good) |
| decide, as a person | [`approve`](#approve), [`approvals`](#approvals), [`bootstrap`](#bootstrap), [`rollback`](#rollback), [`waive`](#waive) |
| let something out of the door | [`verify`](#verify), [`secure`](#secure), [`findings`](#findings) |

## What all of them share

The examples come from a small program called `mailroom`, checked from its own directory.

**The store.** The record of checks lives in a directory, the [store](store.md), which is
`.velocity-store` beside `Velocity.toml` unless you say otherwise. `check`, `checkpoint`, `plan`,
`secure` and `spec` take it as an option, `--store=<dir>`. Every other command that needs it takes it as the first word.

**The project file.** `--config=<file>` names a `Velocity.toml` other than the one in the current
directory. Commands that take it as a last word say so in their usage line.

**Options.** They are written `--name=value`, with the `=`. One exception: `approve` takes
`--by <name>` with a space. An option given twice, or one the command does not know, stops it
before anything is read.

**`--json`.** One JSON document on standard output. Where a command builds something first,
cargo's own lines go to standard error.

**`--version`.** `cargo velocity --version` prints which one you have, such as
`cargo-velocity 0.2.0`. Say it when you report a problem.

**Exit codes.**

| Code | Means |
|---|---|
| 0 | it did what you asked, and for a verdict: it passed |
| 1 | it was refused, or the verdict is a failure |
| 2 | the command line is wrong, or the store named is not there. The usage is printed, or with `--json` a document with the `error` |

`explore` and `counterexample` also use 2 for "could not be settled", and `test --affected` for
"nothing ran". There is no `--help` and
no `--version`: any unknown word prints the full list.

**What a command touches.** Each entry below says so in one line. "Builds" means it builds the
package's tests and starts the test binary once to ask what the program is made of. Your tests do
not run then, but your code is compiled and started, so use it on code you trust.

## Start

### new

Makes a project that builds, passes its tests and passes `check` as it is.

```text
cargo velocity new <name> [--dir=<parent>] [--velocity=<path or git URL> [--tag=<tag>]] [--json]
```

| Option | Default | Meaning |
|---|---|---|
| `<name>` | required | lower-case letters, digits, `_` and `-`, starting with a letter |
| `--dir` | `.` | the directory to make it in |
| `--velocity` | the public repository, at this version's tag | where the project gets the `velocity` crate. Inside a checkout of Velocity the default is that checkout |
| `--tag` | none | a tag of the git URL. Ignored with a path |

*Writes `<name>/` and nothing else. Refuses if it exists.*

```sh
cargo velocity new shop
```

```text
created ./shop/Cargo.toml
created ./shop/build.rs
...
next: cd ./shop
next: cargo fmt (names change line lengths, so generated files may need it)
next: cargo velocity check
```

*More: [Your first program](first-program.md).*

### add

Writes the files for one more component, or the policy for one more transition.

```text
cargo velocity add component <Name> --port=<id> --transition=<id> --capability=<id>
    [--policy=<id>] [--approval=<role>] [--limit=<n>] [--dir=<project>] [--json]
cargo velocity add transition <id> --port=<id> --capability=<id>
    [--policy=<id>] [--approval=<role>] [--limit=<n>] [--dir=<project>] [--json]
```

| Option | Default | Meaning |
|---|---|---|
| `--port` | required | the port the action goes out through, such as `pay.out` |
| `--transition` | required for a component | the action, ending in a version: `card.charge.v1` |
| `--capability` | required | usually the transition without its version |
| `--policy` | the transition without its version | the policy's name |
| `--approval` | none | the role that must approve each call |
| `--limit` | none | calls allowed for each monitor |
| `--dir` | `.` | the project |

*Writes new files only. It never edits one: the lines to add by hand are in `next`.*

```sh
cargo velocity add component Till --port=pay.out --transition=card.charge.v1 \
  --capability=card.charge --approval=cashier --limit=5
```

```text
created ./src/till.rs
created ./velocity/policies/card.charge.yaml
next: add `mod till;` beside the other `mod` lines in src/main.rs
next: add `.with::<crate::till::Till<crate::till::FakeTillPort>>()` to the chain in `composition()` in src/composition.rs
next: replace `TillPort::call` and the fake's answer in src/till.rs with the real capability
...
```

`add transition` writes the policy and prints a method for you to paste into the component.

### init

Writes an example `Velocity.toml` for a project that has none.

```text
cargo velocity init [Velocity.toml]
```

*Writes that one file. Refuses to overwrite.*

### skill

Puts the coding agent's instructions for Velocity into a project that was not made with `new`.

```text
cargo velocity skill [project-dir]
```

*Writes `.claude/skills/velocity/` under the directory, `.` by default. Refuses if it is there.*

*More: [Work with an agent](with-an-agent.md).*

## Check the work

### check

Runs what your last change affects and prints what it found. This is the loop.

```text
cargo velocity check [--reason=<text>] [--store=<dir>] [--config=<Velocity.toml>]
    [--objective=<text>] [--json]
```

| Option | Default | Meaning |
|---|---|---|
| `--reason` | none | why you changed something. It is kept with the revision |
| `--objective` | none | the larger aim, kept the same way |
| `--store` | `.velocity-store` beside the config file | made if it is not there |
| `--config` | `Velocity.toml` | |
| `--json` | off | the whole [report](check-report.md) |

*Builds, runs the tests and the `[[checks]]` commands that need it, and writes a revision to the
store. Exit 0 when the run stands, 1 when it does not.*

```text
  changed: src/greeter.rs
result=622c8971e5d330536bc351e8e0770895c2cf67cb06d94efd12e0d3c1c6acd675 passed=true
...
  trace monitor.greeter.tests.greeting_send_runs_through_the_monitor: CHANGED from ef269de53bbcb81b37906e0207839d6841b05c9d277d1e4cdf2dba11f12e8eec (approved by ada) to 9c10df7d62b1ffef493a3df5dd9343bfab23dedc0eaeab1096a36aea16eb33f5
    outline:
      @ #1 greeting.send.v1 on Greeter.greeting.out [FakeGreeterPort Fake] capability=greeting.send approval=none -> applied
      - out "fake:hello"
      + out "posted:hello"
...
check lint: passed
Greeter needs greeting.out
verification=passed review=available
ran=1 reused=0 failed=0
next: continue
next: mailroom differs from what was approved. Inspect the diff and repair unintended changes. Intended changes can proceed in development.
```

The line before the verdict says which [ports](pieces.md) each component needs.

`ran`, `reused` and `failed` count groups of tests, one for each `[[tests]]` entry. A failed
`[[checks]]` command is not among them, so look at `verification`.

*More: [Checking](checking.md), and every field in [Check report](check-report.md).*

### plan

Says what `check` would run and why, without running it.

```text
cargo velocity plan [--config=<Velocity.toml>] [--store=<dir>] [--json]
```

*Builds. Writes nothing. Exit 0 whatever it finds: a plan is not a verdict.*

```text
Planned commands · 1 run, 1 reuse
test mailroom  run  previous_failure
check lint  reuse  matching_pass
```

| Reason | Means |
|---|---|
| `matching_pass` | nothing it depends on has changed since it passed |
| `inputs_changed` | a file it was built from, or lists, changed |
| `key_changed` | its command, policy, fixture, toolchain or another part of its key changed |
| `previous_failure` | a failure is never reused |
| `previous_not_reusable` | the last result was not one that can be reused |
| `no_stored_result`, `no_cached_pass` | it has not run here, or its pass was not kept |
| `no_declared_inputs` | the entry names no package and no `inputs`, so it always runs |

### test

Runs only the test groups that depend on one part of the program.

```text
cargo velocity test <store> --affected <node> [Velocity.toml]
```

A **node** is a part written `kind:name`, such as `transition:mail.send.v1`. [`describe`](#describe)
lists them.

*Builds, runs the selected groups, stores their results. Records no revision and starts no
`[[checks]]` command, so it does not replace `check`. Refuses when the program's parts are not the
ones selected in the store.*

When no group depends on the part, nothing runs. It says so on standard error and exits 2:

```text
cargo-velocity: nothing ran: no [[tests]] entry depends on transition:mail.send.v1. An entry is selected by the `transition` and the `binding` it names, and may cross others. `cargo velocity check` runs every entry whose inputs changed
```

## Look at the program

These answer from the code as it is now. None of them writes to a store.

### describe

Lists the parts: components, ports, bindings, rules between components and every node name.

```text
cargo velocity describe [component <id> | transition <id>] [--config=<Velocity.toml>] [--json]
```

*Builds. Prints JSON either way; `--json` makes it one line.*

```sh
cargo velocity describe transition mail.send.v1
```

```text
{
  "bindings": [
    {
      "component": "Mailer",
...
      "implementation": "FakeMailerPort",
...
      "mode": "Fake",
      "port": "mail.out",
...
  "dependencies": [
    "component:Mailer",
    "policy:mail.send"
  ],
  "guards": [],
  "node": "transition:mail.send.v1",
  "read_only": false
}
```

### dependencies

What one node stands on, one step away.

```text
cargo velocity dependencies <node> [--config=<Velocity.toml>] [--json]
```

*Builds.* A node is one word, `test:mailroom`, or two, `test mailroom`.

```text
{
  "composition": "mailroom",
  "dependencies": [
    "binding:Greeter.greeting.out",
    "transition:greeting.send.v1"
  ],
  "node": "test:mailroom"
}
```

The kinds are `component:<id>`, `transition:<id>`, `binding:<component>.<port>`,
`policy:<id>`, `contract:<component>`, `fixture:<id>` and `test:<id>`.

### impact

What stands on one node, all the way up, and the tests among it.

```text
cargo velocity impact <node> [--config=<Velocity.toml>] [--json]
```

*Builds.*

```text
{
  "composition": "mailroom",
  "dependents": [
    "transition:mail.send.v1"
  ],
  "node": "component:Mailer",
  "scope": "declared dependencies and guards only",
  "tests": []
}
```

An empty `tests` does not mean the change is safe. It means no `[[tests]]` entry names it.

### affected

The same question, asked of the composition selected in a store.

```text
cargo velocity affected <store> <node> [Velocity.toml]
```

*Reads the store. Where there is a `Velocity.toml`, it also builds, adds the tests to the answer, and
refuses when the program's parts are not the ones the store has selected. Prints one node to a line,
in order of name, the one you asked about among them.*

```text
component:Mailer
transition:mail.send.v1
```

### find

Where the code does a thing, when you do not know what it is called. For files in any language.

```text
cargo velocity find <words...> [--in=<path>] [--scope=code|docs|all] [--limit=<n>] [--explain] [--json]
cargo velocity find --callers=<name> | --uses=<name> | --impact=<name> [--depth=<n>] [--in=<path>] [--limit=<n>] [--json]
```

| Option | Default | Meaning |
|---|---|---|
| `<words...>` | | what it does, in a few words |
| `--explain` | off | shows the code of the 3 best answers, what uses each and what each uses |
| `--callers` | | what uses the thing with this name |
| `--uses` | | what the thing with this name uses |
| `--impact` | | everything a change to it can reach, and how many of those are tests |
| `--depth` | 3 | how many steps `--impact` follows |
| `--in` | `.` | the file or directory to look in |
| `--scope` | `code` | `docs` for prose such as Markdown, `all` for data files too |
| `--limit` | 10 | the most places to print |

*Reads the files. Builds nothing, and needs no `Velocity.toml` and no store. Exits with 1 when nothing
matches.*

With a Python file that has one function:

```text
$ cargo velocity find send a letter
app/mail.py:1-3  def send
    Sends one letter.
```

Each place is a file with its first and last line. The best is first. When nothing fits, use another
word for the same thing, or add the words in a comment: `kw: post mail` above a function.

Once you know the name, ask what uses it:

```text
$ cargo velocity find --callers=send
app/mail.py:1-3  def send
    app/news.py:3-4  def publish  at line 4
```

Say `Type.name` or `file:name` when several things have the name. These links come from matching names,
not from a compiler. One that starts with `?` is only possible, because other things have that name too.

### inspect

Which binding is plugged into which port, in the composition the store has selected.

```text
cargo velocity inspect <store>
```

*Reads the store.*

```text
composition=mailroom
components=3
bindings=3
binding Greeter.greeting.out -> FakeGreeterPort [mailroom@0.1.0 Fake]
binding Mailer.mail.out -> FakeMailerPort [mailroom@0.1.0 Fake]
binding Task.work.files -> ReplayFiles [mailroom@0.1.0 Replay]
```

### modules

Writes down which module uses which, as entries you can paste into `Velocity.toml`.

```text
cargo velocity modules [--config=<Velocity.toml>] [--json]
```

*Reads the source. Builds nothing.*

```text
[[modules]]
name = "composition"
uses = ["greeter", "mailer", "task"]

[[modules]]
name = "crate"
uses = ["composition", "greeter"]
...
```

*More: [Modules](modules.md).*

### graph

The states each component moves through.

```text
cargo velocity graph [--config=<Velocity.toml>] [--json]
```

*Builds.* The plain form is Graphviz, so `cargo velocity graph | dot -Tsvg > states.svg` draws it
if Graphviz is installed. `--json` adds what the command worked out: `paths` to each state,
`unreachable` states, `dead_ends`, and states that `cannot_finish`.

```text
digraph velocity {
...
    c0_s0 [label="Ready",shape=ellipse,color=black];
...
    c0_s0 -> c0_s1 [label="task.edit.v1"];
...
```

*More: [State](state.md).*

### spec

Says whether the [specs](specs.md) in `velocity/specs/` hold together, and whether the program is what
they say.

```text
cargo velocity spec [<component>|app] [--design] [--draft=<name> [--save]] [--context|--build|--dot]
                    [--config=<Velocity.toml>] [--store=<dir>] [--json]
```

| Option | Means |
|---|---|
| `<component>` or `app` | only that spec. Without it, all of them |
| `--design` | only ask whether the specs hold together. Needs no code |
| `--draft=<name>` | read a spec on standard input in place of `velocity/specs/<name>.yaml` |
| `--save` | with `--draft`: write it there if it is sound |
| `--context` | print what there is to know of a component: specs, policies, source, composition |
| `--build` | take source files on standard input, and keep them only if `check` and the comparison pass |
| `--dot` | the states of the specs as Graphviz |

`--context`, `--build`, `--dot` and `--draft` are each used alone.

*Builds, except with `--design`, `--save` or `--dot`. Reads the traces of the last check and runs no test. Exit 0 when the
specs are sound and the program matches, 1 when not. Only `--save` and `--build` write: one the
spec, the other source files, which it puts back when the check fails.*

```text
holds: Order: order.ship.v1 needs order.pay.v1 before it
shown: Order: example "an order ships once, after it is paid" by orders/monitor.order.tests.an_order_ships_once_after_it_is_paid
matches. the app has what the specs state. `intent` and `does` are compared with nothing
```

`--context` and `--build` are for a caller with one reply and no tools, such as a step of a recipe.
`--build` reads each file after a line `=== <path>`. It accepts Rust under `src/` and `tests/` and
policies for transitions that have none. It refuses a change to a policy that exists, a test that
went missing and `todo!()`.

*More: [Write a spec](write-a-spec.md).*

### invariants

Lists the `[[invariants]]` rules `Velocity.toml` declares. It does not test them.

```text
cargo velocity invariants [--config=<Velocity.toml>] [--json]
```

*Builds.*

```text
Task / fresh_verification Requires { transition: "task.complete.v1", prerequisite: "task.verify.v1", invalidated_by: ["task.edit.v1"] }
```

### explore

Follows every path through the declared states and says whether each rule holds.

```text
cargo velocity explore [--depth=<n>] [--config=<Velocity.toml>] [--json]
```

*Builds. Exit 0 when every rule holds, 1 when one is broken, 2 when there are no rules or the
answer is not certain.* `--depth` stops after that many steps; without it every path is followed.

```text
verified — Declared applied transitions per component, and across the components an invariant or a guard names together. Excludes policy, budgets, values and external effects.
Task / fresh_verification Verified (4 visited, 5 edges, depth 3)
```

### counterexample

The same work and exit codes as `explore`, listing only the rules that do not hold, each with the
path that breaks it.

```text
cargo velocity counterexample [--depth=<n>] [--config=<Velocity.toml>] [--json]
```

```sh
cargo velocity counterexample --depth=1
```

```text
inconclusive — Declared applied transitions per component, and across the components an invariant or a guard names together. Excludes policy, budgets, values and external effects.
Task / fresh_verification Bounded (2 visited, 1 edges, depth 1) — depth limit left obligations unexplored
```

## Read what happened

These read the store and start nothing. They are safe while a check is running.

A **revision** in these commands is one of three things: a name from `log`, such as
`feedback/latest`; that name and a number of steps back, `feedback/latest~2`; or a full object ID.

### show

The traces of a test group's latest result, in full.

```text
cargo velocity show <store> <test> [trace]
```

```text
== monitor.greeter.tests.greeting_send_runs_through_the_monitor (differs from the one ada approved) 9c10df7d62b1ffef493a3df5dd9343bfab23dedc0eaeab1096a36aea16eb33f5
#1 greeting.send.v1 on Greeter.greeting.out [FakeGreeterPort Fake] capability=greeting.send approval=none -> applied
    in  {"input":"hello"}
    out "posted:hello"
```

*More: [Traces](traces.md).*

### log

Every name in the store, or the past values of one.

```text
cargo velocity log <store> [name]
```

```text
composition/current  composition mailroom: 3 components, 3 bindings  (1 earlier, last moved 2027-01-01 05:38:38Z)
feedback/latest  Checkpoint  (1 earlier, last moved 2027-01-01 05:38:38Z)
verification/mailroom  result: passed, 5 traces  (1 earlier, last moved 2027-01-01 05:38:38Z)
```

### diff

What differs between two revisions: results, traces, policies, composition and cost.

```text
cargo velocity diff <store> <revision> <revision> [--json]
```

```sh
cargo velocity diff .velocity-store feedback/latest~1 feedback/latest
```

```text
metrics.elapsed_ms: 55 -> 380
...
reason: null -> "say posted"
...
traces.mailroom.monitor.greeter.tests.greeting_send_runs_through_the_monitor:
  @ #1 greeting.send.v1 on Greeter.greeting.out [FakeGreeterPort Fake] capability=greeting.send approval=none -> applied
  - out "fake:hello"
  + out "posted:hello"
```

Between two compositions, what the components need comes first: `Pricing now needs files.in`.
Both revisions must be the same kind of thing. Two equal ones print `no difference`.

### history

Every check, newest first, as JSON: whether it passed, its reason, its objective and its parent.

```text
cargo velocity history <store> [--json]
```

```text
[
  {
    "objective": null,
    "parent": "bd917efec73d3cdf2546ce72ce0acd3021f514206348508bec974c81c2be4e06",
    "passed": true,
    "reason": null,
    "recovery": null,
    "review": "available",
    "revision": "46f08b358838221319b83d2fb8a8431ff9e33219e4c0476c15c80f5550ca43e9",
    "source": null
  },
...
```

### metrics

How long each check took and where the time went, then totals over the history.

```text
cargo velocity metrics <store> [--json]
```

```text
bd917efec73d passed    7788 ms  ran 1 reused 0 failed 0
             checks 452, composition 6699, effects 1, evidence 1, inputs 7, invariants 0, metadata 430, modules 0, parse 1, provenance 14, reads 0, selection 63, snapshot 0, tests 15, traces 100
...
checks: 2
failed: 0
...
reuse_rate: 0.0
...
```

Here `failed` counts failed `[[checks]]` commands too, which the line from `check` does not.

### report

One HTML page a person can read the whole store from. It fetches nothing and needs no server.

```text
cargo velocity report <store> [--out=<file>] [--config=<Velocity.toml>] [--limit=<n>]
    [--stamp] [--json]
```

| Option | Default | Meaning |
|---|---|---|
| `--out` | `velocity-report.html` | where to write it. Not inside the store, and not over a file that is not an earlier report |
| `--config` | none | also shows the terms of each policy file |
| `--limit` | 200 | how many revisions or records to show |
| `--stamp` | off | writes the time into the page. Without it the same store gives the same bytes |
| `--json` | off | the page's content as JSON on standard output. Not with `--out` |

*Reads the store, writes one file. Exit 0 whether or not the last check passed.*

```text
wrote velocity-report.html (136289 bytes)
```

> **Warning:** The page repeats the inputs and outputs the store holds. Send it only where you
> would send the store.

*More: [Investigate](investigate.md).*

## Get back to something that worked

### checkpoint

A `check` that also keeps a copy of the source. Once a store has one, every later `check` keeps
the source too.

```text
cargo velocity checkpoint [--reason=<text>] [--store=<dir>] [--config=<Velocity.toml>]
    [--objective=<text>] [--json]
```

*As `check`.*

```text
verification=passed review=available
checkpoint=c2a08e69e0a0afd519128373b9ed5c99569326cf562f0cc680f8d39dac899187
last-good=c2a08e69e0a0afd519128373b9ed5c99569326cf562f0cc680f8d39dac899187
ran=1 reused=0 failed=0
next: continue
```

### diagnose

Says what kind of failure the latest check was, and which files changed since it last passed.

```text
cargo velocity diagnose <store> [--json]
```

*Reads the store. Exit 0 even when the diagnosis is bad news.*

```text
{
  "actions": [
    "repair",
    "recover"
  ],
  "baseline": "c2a08e69e0a0afd519128373b9ed5c99569326cf562f0cc680f8d39dac899187",
  "candidates": [
    "src/mailer.rs"
  ],
  "classification": "observed_regression",
...
  "revision": "2950f65e9685ee8b23be66d41ef844b0a6d163875b25d389b4659619d726a37f"
}
```

| `classification` | Means |
|---|---|
| `passed`, `recovered` | nothing to do |
| `observed_regression` | it passed before, under the same rules. `candidates` are the source files that changed since, when the store has a copy of the source |
| `failure_without_baseline` | the failing test has no earlier pass under the same rules |
| `configuration_failure` | no test failed, and something else did: a `[[checks]]` command, a missing policy, an effect with no port |
| `invariant_violation`, `invariant_inconclusive` | a rule over states is broken, or not settled |
| `obligations_changed` | policies, composition, rules or `Velocity.toml` changed, so the two checks do not ask the same. A check that passed can have it too |

### recover

Puts the files that broke a test back as they were at the last pass.

```text
cargo velocity recover <store> [--path=<file>]... [--apply --from=<revision>] [--json]
```

| Option | Default | Meaning |
|---|---|---|
| `--path` | the candidate, when there is exactly one | a file to put back. May be repeated |
| `--apply` | off | do it. Without it the command prints what it would do |
| `--from` | needed with `--apply` | the `revision` that `diagnose` printed: the **failed** check, not the good one |

*Without `--apply` it only reads. With it, it changes your files and runs a check.*

*More: [Recover](recover.md).*

### restore

Puts files back from any revision that has a copy of the source.

```text
cargo velocity restore <store> <revision> [--path=<file>]... [--apply] [--json]
```

*Without `--apply` it only reads. With it, it changes your files. It runs no check.*

```text
{
  "applied": false,
  "from": "d41bb8e95abc278348dfb33d1ccb79d7759dc408fa4fcb80501c4e9d4e4a4bcd",
  "next": "check",
  "paths": [
    "src/mailer.rs"
  ],
  "to": "c2a08e69e0a0afd519128373b9ed5c99569326cf562f0cc680f8d39dac899187"
}
```

### last-good

The revision of the latest pass that has a copy of the source.

```text
cargo velocity last-good <store> [--json]
```

*Reads the store. Exit 1 when there is none.*

```text
{
  "revision": "c2a08e69e0a0afd519128373b9ed5c99569326cf562f0cc680f8d39dac899187"
}
```

## Decide, as a person

These settle what counts as right. They refuse when there is no terminal to type at, so that an
agent or a script does not settle it by accident.

> **Agent:** Do not run these, and do not look for a way round the refusal. Say which command is
> needed, and show the person the trace or the change it would accept.

### approve

Makes the traces of a group's latest result the expected ones.

```text
cargo velocity approve <store> <test> --by <name> [trace...]
```

`--by` takes its name after a space. Name traces to approve only those; with none, all of them.

*Writes the store. Needs a terminal.*

```text
...
monitor.greeter.tests.greeting_send_runs_through_the_monitor: approved 9c10df7d62b1ffef493a3df5dd9343bfab23dedc0eaeab1096a36aea16eb33f5 by ada (approval=2de2e8128abac1ef2ea14a76cc8427522ab24e86598b0a0b72e0329a624161f3, from result 622c8971e5d330536bc351e8e0770895c2cf67cb06d94efd12e0d3c1c6acd675)
monitor.mailer.tests.mail_send_is_refused_once_its_budget_is_spent: already approved (26240b1380f80eb632edce48a3bdf5e79723409b03719b2eb694d236205cc9b5)
...
```

### approvals

Lists who approved what. The other two forms change a setting or retire a baseline.

```text
cargo velocity approvals <store> [--json]
cargo velocity approvals <store> --auto=on|off --by=<name>
cargo velocity approvals <store> --retire=<test>[/<trace>] --by=<name>
```

- `--auto=on` lets a passing check set the baselines no person has approved. `Velocity.toml` must
  ask for it as well, with [`[approval] mode = "auto"`](configuration.md#approval).
- `--retire` takes away the baseline of a test that no longer exists. Without a trace name it
  covers the whole group. It refuses while the test still runs.

*The list only reads. The other two write the store and need a terminal.*

```text
automatic approval: on for this store, set by ada 2027-01-01 05:45:43Z
approved automatically, not confirmed by a person: 1
  mailroom/monitor.mailer.more.no_approval_no_letter  2027-01-01 05:45:45Z  from check b9a59a1f7c428062ee15eac878f595bed163cf1b37e14b3d7fade7ad26c98250  1 automatic approval(s) since it had none
    read:    cargo velocity show .velocity-store mailroom monitor.mailer.more.no_approval_no_letter
    confirm: cargo velocity approve .velocity-store mailroom --by <name> monitor.mailer.more.no_approval_no_letter
approved by a person: 5
...
```

### bootstrap

Accepts the program's parts as they are now, with its `[[outside]]` places, its
`[[effect_free]]` crates, the rules in `clippy.toml` and `[[checks]]`, and its `[secure]` settings. A rule
that is gone since you last accepted is printed as `accepted without: ...`. If you did not expect one, put
it back and accept again.

```text
cargo velocity bootstrap <store> <Velocity.toml>
```

*Builds and writes the store, which it makes if needed.* At a terminal it accepts:

```text
accepted as the baseline
accepted outside: src/host.rs: draws on the terminal
accepted effect free: serde_json: turns values into text and back
from now on a crate that is used outside a binding and is not under [[effect_free]] fails the check
accepted rules: 48 in force
accepted [secure]: fail_on = high
composition=60a3e4a3b41ffd74ae7e61660fa503741b0a4cc514a54b4453fadadff09d8483
```

Settle the crates the last check named as unclassified first, or the next check fails on them.

Without a terminal, in a store where nobody has accepted anything, it selects the composition and
prints only the last line: that is not an acceptance. Once a person has accepted one, replacing it
with another needs a terminal. A file with only `[[checks]]` has no composition, so only its `[secure]`
is accepted, and that always needs a terminal.

### rollback

Moves a name in the store back to an earlier value, such as a baseline you approved by mistake.

```text
cargo velocity rollback <store> <name> [~<n> | <object-id>]
```

*Writes the store. Needs a terminal.* The default is one step back. `composition/accepted` and
`composition/current` move together. The record of checks, `feedback/latest`, does not move back, and
neither do the names a running program keeps its [record](store.md#the-other-store-a-programs-ledger)
under.

```text
approved-trace/mailroom/monitor.greeter.tests.greeting_send_runs_through_the_monitor: 2de2e8128abac1ef2ea14a76cc8427522ab24e86598b0a0b72e0329a624161f3 -> 714a1e9162b0b37ec7635abb0381e3c8b32e7d1b9062eacf834da62b7db31c56  (approved by ada)
```

### waive

Lets one finding of the security gate stand, for a reason and until a date.

```text
cargo velocity waive <store> <finding> --by=<name> --reason=<text> --until=<when>
cargo velocity waive <store> <finding> --revoke --by=<name> [--reason=<text>]
```

`--until` is a span, `30d` or `12h`; a date, `2027-03-01`; or `never`, which is refused for a
`high` or `critical` finding. The longest span is 180 days.

*Writes the store. Needs a terminal.*

```text
waived d4a455bc3369414c (medium supply-chain: b:duplicate) by ada until 2027-01-31 05:45:08Z
security/waiver/d4a455bc3369414c=3895543ab99311b084ec23f9a6b4c55e5bcd863c06b169a28fb97c7ee937ae18
the next `cargo velocity secure` counts it
```

*More: [Review and approve](review-and-approve.md).*

## Let it out of the door

### verify

Runs everything again and accepts nothing that has moved.

```text
cargo velocity verify <store> --full [Velocity.toml]
```

*Builds, runs every test group and every `[[checks]]` command, and stores the results. Records no
revision.* It differs from `check` in four ways:

- No pass is reused.
- A person must have accepted the composition, the `[[outside]]` places and the `[[effect_free]]`
  crates. The rules must not be less than the ones they accepted.
- A trace that is changed, missing or not approved fails it.
- A result that contradicts a stored one with the same inputs is reported as flaky.

```text
...
  trace monitor.task.tests.a_task_is_verified_before_it_is_completed: unchanged (13f49fec180b3f6c2b1a01a20b680141d7ed0a62e6b8659d8e36a1fd1d673dfa)
check lint: passed
Mailer needs mail.out
Notebook needs notes.files
Task needs notes.files
verification=passed review=clear
ran=1 reused=0 failed=0
```

### secure

Runs the security scanners over the project, its dependencies and its stored traces.

```text
cargo velocity secure [--config=<Velocity.toml>] [--store=<dir>] [--only=<id,...>]
    [--offline] [--strict] [--sarif=<file>] [--json]
```

| Option | Default | Meaning |
|---|---|---|
| `--only` | every scanner | run these. The rest count as not run |
| `--offline` | off | do not refresh the advisory database, and leave out tools that need the network |
| `--strict` | off | also fail when a scanner did not run or `[secure]` is not accepted. For a pipeline |
| `--sarif` | none | also write the findings as a SARIF file, which code hosts can read |

*Runs `cargo-deny`, `cargo-cyclonedx` and `cargo-vet` where installed, and the tools a person
accepted. Writes the store, which it makes if needed. Exit 0 when the gate stands, 1 when it does
not.*

```text
security=passed complete=yes accepted=yes fail_on=high ssdf=1.1
scanner advisories: clean [cargo-deny 0.22.3]: run offline: the advisory database was not refreshed
scanner supply-chain: findings [cargo-deny 0.22.3]
...
finding d4a455bc3369414c medium supply-chain b:duplicate at Cargo.toml:1: Detected two or more versions of the same crate [open]
finding 56b21a4bd4aea80f low profile overflow-checks at profile:release: Release builds do not check integer overflow [open]
2 info findings: `cargo velocity findings .velocity-store --all` lists them
revision=ff593e9d5a74553ccaf7a84aeff1c10961c9af0807f7a26f1940131aeda9268f
next: continue
```

> **Note:** The licences it accepts are in `deny.toml`. A new project starts with four, and which to
> allow is a person's choice: see [Release](release.md). With no such file cargo-deny accepts no
> licence, so nearly every dependency is a `high` finding, and `next` says why.

A pass says these scanners found nothing at or above the threshold. It does not say the program is
secure. *More: [Release](release.md).*

### findings

What the last `secure` run left open, with the place and the repair for each.

```text
cargo velocity findings <store> [--all] [--json]
```

*Reads the store. Exit 0 also when there are findings.* `--all` adds the waived ones and those of
`info` severity.

```text
run e80eb94251ae7eaed3b1ddb4f60396af330f8359172378b9cee4b3e88a2b9810 fail_on=high
finding 56b21a4bd4aea80f low profile overflow-checks at profile:release: Release builds do not check integer overflow [open]
    [profile.release] does not set overflow-checks = true, so arithmetic that overflows wraps silently in a release build.
    repair: Set `overflow-checks = true` under `[profile.release]` in the workspace's Cargo.toml. It costs a little at run time, which is why a project may accept this.
3 more are waived or of info severity: --all lists them
...
```

*More: when a command says no, [Refusals](refusals.md) has its words.*
