# Investigate

The check is green, and something is different. Or you are new to an application and want to know
what it can do before you touch it. Every check leaves its result in the [store](store.md), and
a dozen commands read it, or your source, without changing either. After this page you know which
one answers which question.

![Each command placed over the checks it reads, from all of them on the left to your edited files on the right](art/investigate-time.svg)
*Commands on the left read the store and need its path. Commands on the right build your code and read that.*

| You ask | Command |
|---|---|
| which checks passed, and why were they run? | `history <store>` |
| what moved since last time? | `log <store>` |
| what exactly is different? | `diff <store> <old> <new>` |
| what did a test make the program do? | `show <store> <test>` |
| what is connected to what? | `inspect <store>` |
| what is this transition, and who guards it? | `describe transition <id>` |
| what could this change break? | `impact <node>` |
| what does this stand on? | `dependencies <node>` |
| which steps can follow which? | `graph` |
| what will the next check run? | `plan` |
| is the check getting slower? | `metrics <store>` |
| can I have all of it on a page? | `report <store>` |

All start with `cargo velocity`. [Commands](commands.md) has their options.

## The case

Work through one. The Velocity repository has an application with three components, a mailer, a
notebook and a task, in `skills/velocity/examples`. Check it once, then be the careless
colleague: raise the limit on mail from 2 to 5, and bend the test until it passes again.

```sh
cd "$checkout/skills/velocity/examples"
cargo velocity check
sed -i 's/limit: 2/limit: 5/' velocity/policies/mail.send.yaml
sed -i 's/for call in 1..=3/for call in 1..=6/' src/mailer.rs
cargo velocity check
```

```text
...
verification=passed review=available
ran=1 reused=0 failed=0
next: continue
...
```

`$checkout` is your copy of the repository, as in [Install](install.md). On macOS write
`sed -i ''`. Now forget what you did. All you know is that it passes.

## 1. See what moved

```sh
cargo velocity log .velocity-store
```

```text
composition/current  composition examples: 3 components, 3 bindings  (1 earlier, last moved 2027-01-01 05:52:07Z)
feedback/latest  Checkpoint  (1 earlier, last moved 2027-01-01 05:52:07Z)
verification/examples  result: passed, 9 traces  (1 earlier, last moved 2027-01-01 05:52:07Z)
```

Each line is a **ref**, a name for the newest value of something, and the store keeps the ones
before it. `verification/examples` is the result of the test entry `examples`.
`composition/current` is the whole application as the check saw it: components, bindings and
rules. That one moves only when the application itself is put together differently or its rules
change, so a tests-only change would have left it alone.

## 2. See what is different

`~1` means one value back:

```sh
cargo velocity diff .velocity-store verification/examples~1 verification/examples
```

```text
composition: "e0a53c87..." -> "d0bd4e1b..."
...
traces.monitor.mailer.tests.the_third_letter_is_past_the_budget:
  - #3 mail.send.v1 on Mailer.mail.out [FakeMail Fake] capability=mail.send approval=editor -> denied: Budget
  + #3 mail.send.v1 on Mailer.mail.out [FakeMail Fake] capability=mail.send approval=editor -> applied
  ...
  + #6 mail.send.v1 on Mailer.mail.out [FakeMail Fake] capability=mail.send approval=editor -> denied: Budget
  ...
```

There it is. The third letter used to be refused, and now it goes out, and so do the fourth and
fifth. Of nine traces this is the only one that moved. (Hashes are shortened here.)

Ask the same of the composition, to see whether the code or the rules did it:

```sh
cargo velocity diff .velocity-store composition/current~1 composition/current
```

```text
policy_hash: "187c005c..." -> "eb082144..."
```

Nothing else: no binding was swapped and no component added. A policy file changed.

## 3. Read one test's calls

```sh
cargo velocity show .velocity-store examples \
  monitor.mailer.tests.the_third_letter_is_past_the_budget
```

```text
== monitor.mailer.tests.the_third_letter_is_past_the_budget (not approved) 5e414828...
#1 mail.send.v1 on Mailer.mail.out [FakeMail Fake] capability=mail.send approval=editor -> applied
    in  {"to":"reader1@example.test"}
    out "queued for reader1@example.test"
...
#6 mail.send.v1 on Mailer.mail.out [FakeMail Fake] capability=mail.send approval=editor -> denied: Budget
    in  {"to":"reader6@example.test"}
```

The name says third and the refusal is at the sixth. Names are not checked by anything. Traces
are, and `(not approved)` tells you why nobody was warned: there is no
[baseline](review-and-approve.md) to compare with. Without a trace name, `show` prints them all.

## 4. Ask what it touches

```sh
cargo velocity impact policy:mail.send
```

```text
{
  "composition": "examples",
  "dependents": [
    "test:examples",
    "transition:mail.send.v1"
  ],
  "node": "policy:mail.send",
  "scope": "declared dependencies and guards only",
  "tests": [
    "examples"
  ]
}
```

One transition lives under this rule. `dependencies transition:mail.send.v1` looks the other
way:

```text
  "dependencies": [
    "component:Mailer",
    "component:Task",
    "policy:mail.send"
  ],
```

![The policy, the components, the transition and the test as a graph, with impact going forward and dependencies going back](art/investigate-impact.svg)
*Impact goes forward to the end. Dependencies goes back one step.*

Why would mail depend on a task? `cargo velocity describe transition mail.send.v1` prints
everything declared about it, and under `guards` is the answer: it needs `Task` to be `Verified`
or `Completed`. That is a [rule between components](rules-between-components.md).

A node is `component:<id>`, `contract:<component>` for its states, `transition:<id>`,
`binding:<component>.<port>`, `policy:<id>` or `test:<id>`. Mind the `scope` line: these commands know what is declared. If two components
share a helper function, no command here tells you.

## 5. Look ahead

Put the limit and the test back, and before you check, ask what will run:

```sh
git restore src velocity
cargo velocity plan
```

```text
Planned commands · 1 run, 0 reuse
test examples  run  inputs_changed
```

After a check the same command says `reuse  matching_pass`.

For a component with [states](state.md), `cargo velocity graph` prints them as a drawing in the
Graphviz language:

```text
    c0_s0 -> c0_s1 [label="task.edit.v1"];
    c0_s1 -> c0_s1 [label="task.edit.v1"];
    c0_s2 -> c0_s1 [label="task.edit.v1"];
    c0_s1 -> c0_s2 [label="task.verify.v1"];
    c0_s2 -> c0_s3 [label="task.complete.v1"];
```

Save it with `> states.dot` and open that in any Graphviz viewer. `graph --json` adds what was
worked out from it: the shortest path to each state, dead ends, and states nothing reaches.

## 6. Put it on one page

```sh
cargo velocity report .velocity-store --config=Velocity.toml
```

```text
wrote velocity-report.html (37108 bytes)
```

One HTML file, with nothing to install and nothing loaded from elsewhere. Open it in a browser:

- **Policy board.** One row for each transition: its policy, who must approve, its limit, how
  often it was applied and denied, and which tests cross it. The terms come from the files that
  `--config` names. Without that option they read *not in this store*.
- **Behavior history.** Every check, and what each one changed. A port a component gained or lost is
  listed first.
- **State graphs.** Each edge with the number of times a test travelled it. An edge marked
  *never* is a step nobody tested.
- **Composition map**, which begins with what each component needs, and **Traces**, and at the end a list of what the page cannot know.

This is the page to send to a person who has to decide and does not use a terminal. It repeats
what the store holds, including inputs and outputs, so treat it as you would treat the store.

## 7. Watch the time

```sh
cargo velocity metrics .velocity-store
```

```text
09d2cd6ce0e7 passed     448 ms  ran 1 reused 0 failed 0
             checks 9, composition 126, effects 1, evidence 1, inputs 7, ...
0c220c5253bd passed     267 ms  ran 1 reused 0 failed 0
             checks 11, composition 142, effects 1, evidence 1, inputs 15, ...

checks: 2
...
median_ms_when_tests_ran: 357
...
reuse_rate: 0.0
...
```

That was on one laptop. The second line of each check says where the milliseconds went. When a
check feels slow, compare `tests` with the rest: if `tests` is most of it, the cure is in your
tests. A `reuse_rate` near 0 with many test entries means that each edit reruns them all, and
splitting the application into [packages](checking.md) may help.

> **Agent:** An agent has the same commands. `describe`, `impact` and `plan` before an edit are
> cheaper for it than reading the source, and each takes `--json` or prints JSON already.

When you are done, delete `velocity-report.html` and `.velocity-store` in the example.

## When it goes wrong

| You see | It means |
|---|---|
| `an argument is missing` | the command reads a store and wants its path, mostly `.velocity-store` |
| `there is no store at ..., and show does not create one` | wrong directory, or nothing was checked yet |
| `unknown node "...". Use describe to list declared nodes` | a typing error, or a kind of node there is not. A port is none: ask for its binding |
| `examples has no trace named ...; it has: ...` | the full name is needed. The message lists them |
| `... has only 1 earlier value(s) on record` | `~4` goes back further than the store does |
| `describe` and its like take a while | they build your tests first, since the answer comes from the compiled program |
| a limit `used` of nothing in the report | a check's store counts no budget. The [ledger of a running program](go-to-production.md) does |

*More: [Commands](commands.md), [The store](store.md), [Checking](checking.md).*
