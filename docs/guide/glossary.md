# Glossary

Each word the guide uses in its own sense, with a link to the page that explains it.

## The program

| Word | Means | More |
|---|---|---|
| binding | code that implements a port. A production binding does the real thing; a fake or a replay stands in for it in tests | [Pieces](pieces.md) |
| capability | the name of what a transition is allowed to do, such as `notice.post`. The policy must list it. It is the transition's name without the version unless you say otherwise | [Policies](policies.md) |
| component | a struct that holds ports. Its transitions are the only code that may call them | [Pieces](pieces.md) |
| composition | the list of components and the binding each one uses, with the rules between them. A program may have several, such as one for tests and one for production | [Pieces](pieces.md) |
| dependency injection | giving a piece what it needs instead of letting it fetch it. Here a component is given its binding | [Pieces](pieces.md#one-component-several-bindings) |
| effect | anything that reaches outside the program: a file, the network, another process, the clock. A direct effect is one made with no port | [The monitor](monitor.md) |
| fake | a binding for tests that touches nothing and answers predictably | [Test it](test-it.md) |
| invocation | what a call carries with it: its own id, the approval it presents and the state it expects. A session makes it | [The monitor](monitor.md) |
| join point | the body of a transition: the code that runs once the monitor has said yes | [Refusals](refusals.md#e-the-monitor) |
| module | a part of the crate. `[[modules]]` in `Velocity.toml` says which other parts each may use | [Module boundaries](modules.md) |
| port | a trait for one thing the program needs from outside, in the program's own words | [Pieces](pieces.md) |
| read | a transition marked `kind = "read"`, because it changes nothing. It runs in any known state | [State contracts](state.md) |
| receipt | what a caller gets back from a transition that ran: its output and what was recorded about it | [The monitor](monitor.md) |
| replay | a binding for tests that answers with calls written down beforehand, and objects to any other | [Test it](test-it.md) |
| request ID | the name of one call. The same call again under it gets the first answer and does not run twice | [The monitor](monitor.md) |
| session | what makes invocations. Its id is fixed in tests, so that traces are the same each time | [The monitor](monitor.md) |
| state version | a count that goes up with each call the monitor applies, reads left out. A call prepared at an older one is denied as `StateConflict` | [The monitor](monitor.md) |
| transition | one thing the program does to the outside world. It has an id with a version, such as `mail.send.v1`, and always goes through the monitor | [Pieces](pieces.md) |

## The rules

| Word | Means | More |
|---|---|---|
| approval, on a call | the role that said yes to this one call, such as `editor`. The policy says which is needed. Not the same as approving a trace | [Policies](policies.md) |
| budget | how many calls of a transition the monitor lets through. It lasts as long as the monitor's ledger | [Policies](policies.md) |
| counterexample | a shortest path of transitions that breaks a rule about states | [State contracts](state.md#a-counterexample) |
| denied input | a value the policy never allows, whoever approves | [Policies](policies.md) |
| guard | a rule that a transition may run only while another component is in certain states | [Rules between components](rules-between-components.md) |
| invariant | something that must hold on every path through the declared states, written under `[[invariants]]`. The check looks for a path that breaks it | [State contracts](state.md#say-what-must-hold) |
| joint graph | the states of several components taken together, one of each, and the steps the guards leave between them | [Rules between components](rules-between-components.md#the-joint-graph) |
| outside | said of a file or directory that a person has declared may reach the world with no port, under `[[outside]]` in `Velocity.toml` | [Configuration](configuration.md#outside) |
| policy | the rules for one transition, in a YAML file in `velocity/policies/` | [Policies](policies.md) |
| state contract | the states a component can be in, and which transition moves it from one to another | [State contracts](state.md) |
| terminal state | a state where the work is over. No transition leaves it | [State contracts](state.md) |

## What happens to a call

| Word | Means | More |
|---|---|---|
| applied | it ran and returned `Ok`. A component with states moves on | [The monitor](monitor.md) |
| carry forward | go on with a ledger under changed rules. A person accepts the change, and it becomes an entry in the ledger | [Go to production](go-to-production.md#4-decide-what-happens-when-the-rules-change) |
| denied | a rule refused it. Your code never ran | [Refusals](refusals.md) |
| interrupted | your code was running when the program was killed or it panicked. Nobody saw how it ended, and nothing is held because of it | [The monitor](monitor.md) |
| ledger | the monitor's own record of every call it decided: in memory, or in a store where it outlives the program | [Go to production](go-to-production.md#2-give-it-a-ledger) |
| monitor | what every transition passes through. It applies the rules, runs the call or refuses it, and writes the record | [The monitor](monitor.md) |
| port guard | what stops a port from being called without the monitor: the program panics and names the port | [The monitor](monitor.md) |
| reconciliation | finding out what really happened after an `unknown`. Until then a component with states is held | [Stream and cancel](stream-and-cancel.md) |
| rejected | it ran and returned `Err` | [The monitor](monitor.md) |
| unknown | your code ran, or was cut off while it did, and nobody can say whether it took effect | [Stream and cancel](stream-and-cancel.md) |

## The check and the record

| Word | Means | More |
|---|---|---|
| approve | accept a trace as the one to hold to, as a person, with `cargo velocity approve` | [Review and approve](review-and-approve.md) |
| automatic approval | a setting, made by a person for one store, under which a passing check sets baselines and a person reviews later | [Review and approve](review-and-approve.md) |
| baseline | the trace that later ones are compared with | [Traces](traces.md) |
| check | `cargo velocity check`: build, run what changed, compare the traces, report | [Checking](checking.md) |
| checkpoint | a check that also keeps a copy of the source. After the first, every check in that store does | [Recover](recover.md) |
| evidence | a trace that shows a test used a transition. A transition without it is one no test has called | [Check report](check-report.md) |
| exemption | an `allow` that switches off clippy's rule against direct effects. `#[binding]` carries one. Anywhere else it fails the check, unless a person declared the file | [Refusals](refusals.md#what-fails-the-check) |
| finding | a problem the security gate reports | [Release](release.md) |
| fixture | a file that tests stand on, named under `[[fixtures]]` | [Configuration](configuration.md#fixtures) |
| gate | a check that must pass before something may go on. `cargo velocity secure` is the one for security | [Release](release.md) |
| key | the fingerprint of everything a pass depends on. The pass is reused while the key stays the same | [Checking](checking.md#why-only-some-tests-run) |
| next | the lines of the report that say what to do, most pressing first | [Check report](check-report.md) |
| node | one part of the program as `kind:name`, such as `transition:mail.send.v1`, for commands that ask what depends on what | [Commands](commands.md#test) |
| object | one fact in the store, such as a trace or a result, named by the hash of its content. It is never edited | [The store](store.md) |
| ref | a name in the store that points at one object, usually the newest of its kind, and remembers the earlier ones | [The store](store.md) |
| report | what `check --json` prints; also the HTML page that `cargo velocity report` writes for a person | [Check report](check-report.md) |
| retire | say, as a person, that a baseline is no longer expected because its test is gone on purpose | [Review and approve](review-and-approve.md) |
| reused | not run, because nothing it depends on changed since it passed | [Checking](checking.md) |
| review | whether the last check brought something for a person to read: `clear` or `available`. It never fails a check | [Check report](check-report.md) |
| revision | one check in the history of a store, named by a hash. In a command it can also be the name of a ref, with `~1` for the value before | [Commands](commands.md#read-what-happened) |
| scanner | one of the tools the security gate runs, built in or declared by you | [Release](release.md) |
| skill | instructions for a coding agent, in `.claude/skills/velocity/` | [Work with an agent](with-an-agent.md) |
| spec | what a component is meant to do, in a YAML file, written before its code or beside it. `cargo velocity spec` compares the two | [Specs](specs.md) |
| store | the directory that keeps results, traces, approvals and history. `.velocity-store/` is the check's; a program can keep one of its own | [The store](store.md) |
| test group | the tests of one `[[tests]]` entry, usually a package. They run or are reused together | [Checking](checking.md#why-only-some-tests-run) |
| trace | what one test made the monitor write down: each call, its input, how it ended and what came out | [Traces](traces.md) |
| verdict | how a trace stands against its baseline: `unchanged`, `changed`, `missing` or `unapproved` | [Traces](traces.md) |
| verification | whether the check passed: the tests, the other commands and the rules | [Checking](checking.md) |
| waiver | a person's decision to live with a finding, with a reason and, for a serious one, an end date | [Release](release.md) |
