# Configuration

`Velocity.toml` tells `cargo velocity` what your program is, what shows that it works, and which
rules it is held to. It sits beside the program's `Cargo.toml`. This page has every table and
every key, with the default, an example and the message you get when it is wrong.

![The tables of Velocity.toml on the left, each with a wire to what reads it: the check, the security gate, or the desk of a person who must accept the change](art/configuration-map.svg)
*Green tables are yours to edit. The three in the other colour are settings a person accepts.*

## A whole file

A new project starts with the first three tables. This one, from a program called `mailroom`, has
most of what the file can hold:

```toml
[composition]
package = "mailroom"

[[tests]]
id = "mailroom"
transition = "greeting.send.v1"
binding = "Greeter.greeting.out"
package = "mailroom"
inputs = ["docs/"]
fixture = "letters"

[[fixtures]]
id = "letters"
path = "fixtures/letters.json"
kind = "json"

[[checks]]
id = "lint"
command = ["cargo", "clippy", "-q", "-p", "mailroom", "--all-targets", "--", "-D", "warnings"]

[[checks]]
id = "has-title"
command = ["grep", "-q", "^# ", "docs/a.md"]
inputs = ["docs/a.md"]

[[invariants]]
id = "fresh_verification"
component = "Task"
assertion = { kind = "requires", transition = "task.complete.v1", prerequisite = "task.verify.v1", invalidated_by = ["task.edit.v1"] }

[[modules]]
name = "crate"
uses = ["composition", "greeter"]

[[modules]]
name = "composition"
uses = ["greeter", "mailer", "task"]

[[modules]]
name = "greeter"

[[modules]]
name = "mailer"

[[modules]]
name = "task"

[[modules]]
name = "host"

[build]
profile = "test"
features = []

[[outside]]
path = "src/host.rs"
reason = "reads the clock for the status line"

[[effect_free]]
crate = "serde_json"
reason = "turns values into text and back"

[approval]
mode = "manual"

[secure]
fail_on = "high"
```

Double brackets mean the table may appear many times. Order does not matter.

A name that is not known is an error, whether it is a table or a key in one:

```text
cargo-velocity: Velocity.toml: TOML parse error at line 29, column 2
   |
29 | [secuer]
   |  ^^^^^^
unknown field `secuer`, expected one of `invariants`, `composition`, ...
```

## Where paths start

Not every path starts in the same place. It makes no difference while you run `cargo velocity`
in the directory of `Velocity.toml`. From a workspace root, with `--config=apps/mailroom/Velocity.toml`,
it does:

| Path | Starts from |
|---|---|
| `inputs` of `[[tests]]` and `[[checks]]`, `path` of `[[fixtures]]` and `[[policies]]` | the directory you run the command in |
| `path` of `[[outside]]`, `binaries` of `[secure]`, the `velocity/policies/` directory | the directory of `Velocity.toml` |

## [composition]

Where the list of the program's parts comes from. Give one key, not both.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `package` | text | none | the cargo package with the function marked [`#[velocity::composition]`](attributes.md#composition) |
| `command` | list of text | none | a command that prints the composition as JSON, for a program whose tests cannot |

| When it is wrong | You see |
|---|---|
| no table at all | `no composition: add [composition] command = [...]`... |
| both keys, or neither | `` [composition] needs either `package` or `command`, not both `` |
| a package that is not there | `no package "mailrom" in this workspace; it has: mailroom, velocity, ...` |
| no marked function | `package mailroom did not describe a composition; mark the function that builds it with #[velocity::composition]` |
| the command fails, or prints something else | `` composition command `false` failed (exit status: 1) ``, `` composition command `echo hi` did not print a composition ``... |

A file with only `[[checks]]`, and no composition, is allowed. `check` then runs those commands
and nothing else: a gate, with no traces and no revisions.

## [[tests]]

One entry for each group of tests. A group is one command; `check` runs it, or reuses its last
pass.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `id` | text | required | the group's name, used in reports and by `show` and `approve` |
| `transition` | text | required | an action the group is about, such as `greeting.send.v1` |
| `binding` | text | required | `<Component>.<port>`, such as `Greeter.greeting.out` |
| `package` | text | read from `-p` in `command` | the cargo package the tests are in |
| `command` | list of text | `cargo test -p <package>` | what to run instead |
| `inputs` | list of paths | none | files and directories the tests read while they run |
| `fixture` | text | none | the `id` of a [`[[fixtures]]`](#fixtures) entry |

`transition` and `binding` decide which group a change selects for
[`test --affected`](commands.md#test). They do not limit what the tests may call.

A pass is reused until something it was built from changes. A file a test opens while it runs is
not one of those, so list it under `inputs`. With a `command` of its own, or for a library with
doc-tests, a group [depends on more](checking.md#why-only-some-tests-run). A group with no package and no `inputs` runs every
time.

| When it is wrong | You see |
|---|---|
| a transition, binding or fixture nobody declares | `test mailroom names transition:greeting.sent.v1, which is not declared`... |
| two entries with one `id` | `test mailroom is declared twice` |
| no package and no command | `` test t2 needs a `package` or a `command` `` |
| an input that is not there | `test t2 input nope/: No such file or directory (os error 2)` |

*More: [Test it](test-it.md).*

## [[fixtures]]

A file that tests stand on. When it changes, the groups that name it run again.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `id` | text | required | what `[[tests]]` calls it |
| `path` | path | required | one file |
| `kind` | text | required | a word of your own for what it is: `json`, `vectors` |

A missing file stops the check: `fixtures/nope.json: No such file or directory (os error 2)`.

## [[checks]]

A command that must succeed and is not a test: a linter, a formatter, a link checker. It runs
beside the tests and leaves no trace.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `id` | text | required | its name in the report |
| `command` | list of text | required | the program and its arguments. There is no shell, so no `&&` and no `*` |
| `package` | text | read from `-p` in a cargo command | its directory, and those of the workspace packages it depends on, are what the pass depends on |
| `inputs` | list of paths | none | more files the result depends on |
| `shared_target` | true or false | `false` | build a cargo command in the workspace's own build directory |

- Any file in the package counts, a document too. That differs from most test groups, which depend
  only on what they were built from ([Checking](checking.md#why-only-some-tests-run)).
- With no package and no `inputs`, the command runs every time.
- By default a cargo command builds in `velocity-checks` under the build directory, so it need not
  wait for the tests. That takes disk space; `shared_target = true` saves the space and waits.

A command that is not installed fails the check. A command you remove is reported under
[`rules_loosened`](check-report.md#rules-that-changed), and one you add under `checks_added`, so
that neither happens quietly.

## [[policies]]

A policy file kept somewhere other than `velocity/policies/`. Files in that directory are found
without being listed.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `id` | text | required | the policy's name |
| `path` | path | required | the YAML file |

> **Warning:** This tells `cargo velocity` about the file. It does not tell your program. The
> `policies()` function of the program has to load the same file, or its monitor refuses the
> transition.

| When it is wrong | You see |
|---|---|
| no such file | `policy shared: nope.yaml: No such file or directory (os error 2)` |
| the file is in `velocity/policies/` too | `policy mail.send is listed in Velocity.toml and also found in velocity/policies` |

*More: what goes in the file, in [Policy files](policy-files.md); a component with its policy from another
project, in [Use a crate](use-a-crate.md#take-a-component-from-another-velocity-project).*

## [[invariants]]

A rule that must hold on every path through a component's states. `check` follows the paths; no
test is needed.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `id` | text | required | the rule's name |
| `component` | text | one of the two | the component it is about |
| `components` | list of text | one of the two | several, for a rule about their states together |
| `assertion` | table | required | the rule, below |

| `kind` | Other keys | Holds when |
|---|---|---|
| `requires` | `transition`, `prerequisite`, `invalidated_by` (a list) | `transition` never happens without `prerequisite` before it, and nothing in `invalidated_by` in between |
| `forbid_state` | `state` | that state cannot be reached. For several components: `"Turn=Cleared, Recipe=Ready"` |
| `no_dead_ends` | none | no state is a trap: each can be left, or is an end |
| `can_finish` | none | an end can be reached from every state |

| When it is wrong | You see |
|---|---|
| a component with no states | `i2: missing component contract for Mailer` |
| a state that does not exist | `i2: unknown state Lost` |
| an unknown kind | `` unknown variant `never`, expected one of `requires`, `forbid_state`, `no_dead_ends`, `can_finish` `` |
| both `component` and `components` | `` i2: name one `component`, or several as `components = [..]`, not both `` |
| the same `id` twice | `empty or duplicate invariant id "fresh_verification"` |

*More: [State](state.md), and [Rules between components](rules-between-components.md).*

## [[modules]]

Which module may use which. With no entry, nothing is checked. With one, every module needs one.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `name` | text | required | a file or directory right under `src/`. `crate` is `main.rs` or `lib.rs`. `*` holds what every module may use |
| `uses` | list of text | none | other modules it may name |
| `crates` | list of text | none | crates it may name, spelled as in Rust. `std`, `core`, `alloc` and `velocity` need no listing |

[`cargo velocity modules`](commands.md#modules) prints entries that fit the code as it is.

| When it is wrong | You see |
|---|---|
| the code uses more than its entry allows | ``mailroom/src/main.rs:26 crate names the module greeter, which its `uses` does not list`` |
| a module with no entry | `no [[modules]] entry for: host` |
| a name that is not a module, or not a dependency | `[[modules]] crate uses store, which is not a module`, `[[modules]] crate lists the crate reqwest, which Cargo.toml does not depend on` |

*More: [Modules](modules.md).*

## [build]

How the program is built, for the record. Nothing here changes a build. The values are part of
what a pass depends on, so a change runs everything again.

| Key | Type | Default |
|---|---|---|
| `profile` | text | none |
| `target` | text | none |
| `features` | list of text | none |
| `rustflags` | list of text | none |

## [[outside]]

A file or directory that reaches the outside world with no [port](pieces.md), on purpose: the
module that draws on the screen, or code that runs before a monitor can exist. Without an entry
such code fails the check.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `path` | path | required | a file or a directory |
| `reason` | text | required | why, for the person who reads the report |

> **Agent:** This is a person's decision. Move the effect behind a port, or name the place to the
> person. Adding an entry yourself only moves the finding: the check then names it in `next`, every time, until
> a person accepts it.

A person accepts the list with [`bootstrap`](commands.md#bootstrap). The entry does not silence
clippy, which has its own list in `clippy.toml`; the function there still needs
`#[allow(clippy::disallowed_methods)]`, which the check accepts in a declared file only.

An entry that matches nothing is reported, so that the list does not outlive its reasons. One with an
empty reason stops the command: `[[outside]] src/host.rs needs a reason a person can read`.

## [[effect_free]]

A crate you may use outside a [binding](pieces.md), because all it does is compute. The check cannot
know what a crate does inside itself, so it names each one that ordinary code uses until somebody
answers.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `crate` | text | required | the crate's own name, also when `Cargo.toml` renames it |
| `reason` | text | required | why it has no effects, for the person who accepts it |

A crate that only bindings use needs no entry. Nor does a package of your own in the same workspace:
the check reads its code like the rest.

> **Agent:** You may propose an entry. Give a true reason and name it to the person. It counts once they
> accept it, and the check names every change to the list until they do.

A person accepts the list with [`bootstrap`](commands.md#bootstrap), and an empty list counts. Before
that an unlisted crate is only reported. After it, one that ordinary code uses fails the check. An entry for a crate that is not
a dependency is reported. One with an empty reason stops the command.

## [approval]

Who sets a [baseline](traces.md), the trace a later one is compared with.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `mode` | `"manual"` or `"auto"` | `"manual"` | `auto` lets a passing check set the baselines no person has approved |

The file alone does not switch it on. A person must also run
[`approvals --auto=on`](commands.md#approvals) for the store. Until then the check runs as
`manual` and says so. A baseline a person approved is never moved by a check.

Anything else is refused: `` unknown variant `automatic`, expected `manual` or `auto` ``.

## [secure]

What [`cargo velocity secure`](commands.md#secure) runs and what fails it.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `fail_on` | `critical`, `high`, `medium` or `low` | `high` | the lowest severity that fails the gate |
| `ssdf` | text | `"1.1"` | the version of the practice table. There is one |
| `binaries` | list of paths | none | built files to hash |

`[secure.severity]` changes how serious one finding of one scanner is:

```toml
[secure.severity]
"profile/overflow-checks" = "medium"
```

`[[secure.tools]]` adds a scanner of your own. It is started in the directory of `Velocity.toml`,
with your account and your environment:

```toml
[[secure.tools]]
id = "audit"
command = ["cargo", "audit", "--format", "sarif"]
format = "sarif"
```

| Key | Type | Default | Meaning |
|---|---|---|---|
| `id` | text | required | letters, digits, `-` and `_`. Not the name of a built-in scanner |
| `command` | list of text | required | the program and its arguments. `{out}` becomes a file the report is read from |
| `format` | `"sarif"` or `"jsonl"` | required | how it reports |
| `ssdf` | list of text | none | the practices its findings speak to, such as `"PW.4.4"` |
| `severity` | text, or a table of rule to severity | the tool's own | one severity for all its results, or one for each rule |
| `timeout_secs` | number above 0 | 300 | when to stop waiting |
| `ran_exit` | list of numbers | `[0, 1]` | exit codes that mean it ran |
| `inputs` | list of paths | none | read and not used yet: a tool runs every time |
| `offline` | list of text | none | arguments to add under `--offline`. Without them the tool is left out then |

Everything here waits for a person, who accepts it with `bootstrap`. Until then a new or changed
tool is not started, and a looser threshold is not followed. A stricter one is.

| When it is wrong | You see |
|---|---|
| a threshold of `info` | `[secure] fail_on = "info": expected critical, high, medium or low` |
| a rule with no scanner | `[secure.severity] "overflow-checks": a rule is written <scanner>/<rule>` |
| a taken name | `[[secure.tools]] id = "sbom" is the name of a built-in scanner`, or `is declared twice` |
| a name with other characters | `[[secure.tools]] id = "my tool": an id is letters, digits, - and _` |
| an empty command | `` [[secure.tools]] x: `command` names no program `` |
| no time at all | `[[secure.tools]] x: timeout_secs must be above 0` |
| an unknown format | `[[secure.tools]] x: format = "xml": expected sarif or jsonl` |
| an unknown practice | `[[secure.tools]] x: ssdf names "PW.99", which is not a task of SSDF 1.1` |

## The composition written by hand

For a program that has no function to describe itself, leave `[composition]` out and write the
parts here. Few programs need this, and nothing then compares the list with the code.

| Table | Keys |
|---|---|
| `[project]` | `id` |
| `[policy]` | `hash` |
| `[[components]]` | `id`, `required_ports`, `transitions`; optional `reads`, `contract` |
| `[[ports]]` | `id`, `contract`, `dispatch`, `lifecycle`, `thread_safety` |
| `[[bindings]]` | `component`, `port`, `implementation`, `crate_name`, `crate_version`, `feature_hash`, `mode`, `dispatch`, `lifecycle`, `thread_safety` |

The values are those of [`#[binding]`](attributes.md#binding). With `[composition]` present these
tables are refused:

```text
[composition] reads the composition from the application, so remove [project], [policy], [[components]], [[ports]] and [[bindings]]
```

*More: [Commands](commands.md), [Policy files](policy-files.md), [Refusals](refusals.md).*
