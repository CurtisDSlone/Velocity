# Refusals

The ways Velocity says no, in its own words: what it means, what to do, and what not to do. A
refusal is the thing working. It names a rule somebody wrote, and it comes before the damage.

**To find a message,** type a few of its words in the search box and leave out the names that are
your own: `denied budget`, or `is not declared`. The box wants every word, so a whole line with
your test's name in it finds nothing.

![Five steps from the editor to a running program. At each one somebody else can say no, in words of its own, and more has already happened](art/refusals-who.svg)
*Find who is talking first. The letter is the part of this page to read.*

| | The message starts with, or is | Read |
|---|---|---|
| A | `error:` from the compiler, with your code under it | [The compiler](#a-the-compiler) |
| B | `cargo-velocity:` and then a list of usage lines, exit 2 | [The command line](#b-the-command-line) |
| C | `cargo-velocity:` and one sentence, exit 1 | [The set-up](#c-the-set-up), or [a person's command](#commands-that-want-a-person) |
| D | `next:` in the output of a check | [The report](#d-the-report) |
| E | `transition denied:`, `transition rejected:`, `transition outcome unknown:`, `monitor failure:` or a panic that names a port | [The monitor](#e-the-monitor) |

One thing holds for all of them:

> **Agent:** Never make a refusal go away by changing the rule that made it: a policy, a limit,
> `[[outside]]`, `clippy.toml`, a [baseline](traces.md). Change the code, or tell the person which rule is in
> the way and why.

## A. The compiler

Messages about `#[component]`, `#[transition]`, `#[binding]` and the other attributes are listed
with each attribute in [Attributes](attributes.md). These three come up most:

| You see | Means | Do |
|---|---|---|
| ``is bound to a port, but the impl of its port trait is not marked `#[binding]` `` | the struct is marked and its `impl` is not | add `#[binding]` above `impl Trait for X` |
| ``error[E0659]: `test` is ambiguous`` | `use velocity::*;` is in the file | import by name |
| `uses port mail.uot, which Mailer<M> does not declare with #[port]` | a port name is misspelt | use one constant for both |

Clippy speaks here too, from a list in the project's `clippy.toml`:

```text
error: use of a disallowed method `std::fs::read_to_string`
```

That code reaches outside without a port. Move the call into a [binding](pieces.md). Do not
follow clippy's hint to add an `allow`: the check refuses that next.

## B. The command line

Nothing was read and nothing was written. Correct the line and run it again.

| You see | Do |
|---|---|
| `unknown command metrcs` | look it up in [Commands](commands.md). There is no `--help` |
| `unknown option --by` | the command does not take it, or it needs `=`: `--by=ada`. Only `approve` takes `--by ada` |
| `--config is given twice`, `--config= needs a value` | as it says |
| `an argument is missing`, `too many arguments`, `an argument is empty` | compare with the usage line below it |
| `expected --affected as argument 2` | `test <store> --affected <node>`. For `verify` it is `--full`, for `approve` `--by` |
| `the store directory comes first, and --json is an option` | put the store before the options: `metrics .velocity-store --json` |
| `there is no store at nowhere, and metrics does not create one` | check the path. In a new project, run `check` first: it makes the store |

## C. The set-up

Something the command needs is wrong, so it stopped before the work. No test ran and no revision
was recorded. Under `--json` the sentence is in `error`.

## When Velocity.toml is wrong

| You see | Means | Do |
|---|---|---|
| `Velocity.toml: No such file or directory (os error 2)` | wrong directory | go to the project, or give `--config` |
| `Velocity.toml: TOML parse error at line 36, column 8` | a value or a key is wrong. The lines under it say which | see [Configuration](configuration.md) |
| ``unknown field `imputs`, expected one of ...`` | a key or a table nobody knows, most often misspelt | use one from the list. Do not take a rule out to get past it |
| `no composition: add [composition] command = [...]` | no `[composition]` table | add it with `package` |
| `` [composition] needs either `package` or `command`, not both `` | both, or neither | keep one |
| `no package "mailrom" in this workspace; it has: ...` | a misspelt package | use one from the list |
| `test mailroom names transition:greeting.sent.v1, which is not declared` | a `[[tests]]` entry names a part the program no longer has | set `transition` and `binding` to ones it has. Do not delete the entry to get past it |
| `test mailroom is declared twice` | two entries with one `id` | rename one |
| `[[outside]] src/host.rs needs a reason a person can read` | the `reason` is empty | the person who wants the entry says why |
| `use a separate development store for each Velocity.toml` | this store belongs to another project file | give `--store` a directory of its own |
| `policy mail.send is listed in Velocity.toml and also found in velocity/policies` | one file, named twice | remove the `[[policies]]` entry |
| `missing component contract for Mailer`, `unknown state Lost` | an `[[invariants]]` rule about states that are not there | correct the name |

## When the program's parts do not fit

| You see | Means | Do |
|---|---|---|
| `package mailroom did not describe a composition` | no function is marked | mark it with `#[velocity::composition]` |
| `only one function in a package may be marked #[velocity::composition]` | two are | keep it on the one tests use |
| `policy mail.sent governs mail.sent.v1, which no component declares` | a policy for an action that is not in the program | add the component's `.with::<...>()` line, or correct the name |
| `policy file velocity/policies/mail.send.yaml does not compile: ...`, from cargo or from `check` | a mistake in the YAML | the rest of the line says where. See [Policy files](policy-files.md#when-the-file-is-wrong) |
| `component Mailer requires unknown port mail.out` | its binding answers another port | give both the same constant |
| `component Mailer has no binding for port mail.out` | a composition written by hand leaves one out | add the `[[bindings]]` entry |
| `binding Mailer.mail.out thread safety does not satisfy port`, or `dispatch`, or `lifecycle` | the port asks for more than the binding says it gives | correct what the binding says, or use one that fits |
| `stateful transition task.edit.v1 has multiple owners` | two components with one action, and one of them has states | give each action one component |
| `duplicate component Greeter` | added twice | remove one |
| `guard on unknown component Nope`, `guard on no.v1, which no component declares` | a rule between components names a part that is not there | correct the name, or add the component |
| `names the component its transition belongs to: that is what from is for` | a rule about a component's own state | use `from` on the transition |
| `names Gone, which is not a state of Till`, `names Greeter, which has no state contract` | as it says | correct the state or the component |
| `unknown node "component:Nope". Use describe to list declared nodes` | as it says | `cargo velocity describe` |

Some of these arrive inside a failed test called `velocity_composition`, in the report.

## Commands that want a person

These refuse when nobody is typing at a terminal:

| You see | Settles |
|---|---|
| `approve must be run by a person at a terminal` | what a test is expected to do |
| `rollback must be run by a person at a terminal` | which earlier value counts |
| `waive must be run by a person at a terminal` | that a finding may stand |
| `turning automatic approval on or off must be done by a person at a terminal` | whether checks may set baselines |
| `retiring a baseline must be done by a person at a terminal` | that a test is gone for good |
| `bootstrap would replace the composition a person accepted, which a person must do at a terminal` | what the program is made of |

**Do:** show the person what it would accept and the exact command. **Do not** run it through
`script` or anything else that pretends to be a terminal. It is a decision, not an obstacle.

At a terminal, they can still say no:

| You see | Means |
|---|---|
| `` `auto` is the name automatic approvals carry; approve under your own `` | give your own name to `--by` |
| `no stored result for test nope` | no such group, or it never ran |
| `mailroom has no trace named nope; it has: ...` | take a name from the list |
| `the latest run of mailroom failed; only traces from a passing run can be approved` | get a passing check first |
| `the latest run of mailroom produced no traces` | no test of the group reached a monitor |
| `names no baseline in this store` | `--retire` found nothing by that name. `approvals` lists them |
| `nothing is retired until a check passes` | the latest check failed. Get a passing one first |
| `... is not missing: the latest check produced it` | `--retire` is for tests that are gone. To accept new behavior, `approve` |
| `has only 0 earlier value(s) on record` | there is nothing to roll back to |
| `has never held ...`, `already holds ...` | take an ID from `log` with that name |
| `feedback/latest is part of the evidence chain, which only moves forward` | the record of checks cannot be rolled back, and neither can that of a running program. To get files back, [`restore`](commands.md#restore) |
| `--until=400d is more than 180 days away, the longest a waiver may stand` | give a shorter time |
| `--until=never is refused for a high finding` | give a date |
| `the latest gate run reported no finding nope` | take an ID from `findings` |

## Verify, secure and recover

| You see | Means | Do |
|---|---|---|
| `nobody has accepted the selected composition` | `verify --full` needs an accepted one | a person runs [`bootstrap`](commands.md#bootstrap) |
| `Velocity.toml does not describe the composition selected in this store` | the program's parts changed since they were selected. `test` and `affected` say it too | undo the change, or a person accepts it |
| `` no composition/current ref; run `cargo-velocity bootstrap` first `` | the store holds no check yet | run `check`, which selects the parts |
| `[[outside]] in Velocity.toml is not what a person accepted` | for `verify --full`, every declared place must be accepted | a person runs `bootstrap` |
| `stored result says passed but this run failed with the same declared inputs: the test is flaky or its inputs are incomplete` | the same test, two answers | find what it depends on that is not listed: a clock, an order, a file |
| `--only names nope, which is neither a built-in scanner ...` | as it says | the message lists them |
| `no compatible passing source checkpoint` | nothing to go back to | run [`checkpoint`](commands.md#checkpoint) while things pass |
| `expected --from=... for the current development revision. Refresh the diagnosis before applying` | `--from` is the failed check, not the good one | copy `revision` from `diagnose` |
| `restore conflict: src/mailer.rs changed since the latest checkpoint` | you edited the file after the last check | run `check`, so that your edit is kept in the store, then try again |
| `no unique recovery candidate. Select a listed --path or repair manually` | more than one file changed, or none that `recover` may touch | choose from `candidates` with `--path` |
| `configuration changed since check`, `policy changed since check` | the rules moved after the check you diagnosed | run `check` again |
| `recovery undone: ...` | the files were put back and something went wrong, so your own version is in place again | the rest of the line says what |
| `run recovery from the same working directory as the original checks` | as it says | go to the directory `check` is run in |
| `run checkpoint first`, `target has no source snapshot` | the store has no copy of the source to go back to | run [`checkpoint`](commands.md#checkpoint) while things pass |
| `source changed during verification. Run check again before publishing a checkpoint` | a file was edited while the check ran | run it again |
| `selected path is outside the recovery candidates` | that file did not change since the last pass | use `restore` |
| `composition/current is a Composition and feedback/latest is a Checkpoint; there is nothing to compare` | `diff` needs two of a kind | compare two of one name: `feedback/latest~1 feedback/latest` |
| `expected a number after ~` | `feedback/latest~x` | give a number: `~1` |
| `no specs in velocity/specs`, `no spec of Mailer; there are ...` | `spec` has nothing to read by that name | [write one](write-a-spec.md), or correct the name |
| `--context, --build, --dot and --draft are each used alone`, `--save writes the spec given with --draft=<name>` | options of `spec` that do not go together | use one |
| `the store has no ref named nope` | no such name | `cargo velocity log <store>` lists them |

## Files that are in the way

| You see | Do |
|---|---|
| `already exists; nothing was written`, `already exists; not overwriting it` | `new`, `add`, `init` and `skill` never replace a file. Move it, or choose another name |
| `already exists and is not a report this command wrote` | give `report` another `--out` |
| `is inside the store; a report is written beside a store, never into it` | the same |
| `project name "Shop" must be lower-case letters, digits, '_' or '-'` | `shop` |
| `component name "till" must be letters and digits starting with a capital` | `Till` |
| `add component needs --capability=<value>` | give the option it names |
| `has no Velocity.toml; run this in a Velocity project or pass --dir=<project>` | `add` works inside a project |

## D. The report

The check ran and something does not stand, or somebody should know. The lines after `next:` say
what, most pressing first. After `continue` they are notes and the run has passed.

## What fails the check

| `next` says | Means | Do |
|---|---|---|
| `fix the failing test` | a test group failed | read its output, above. Do not change what the test expects, unless the new behavior is the one asked for |
| `fix what the check lint reports` | a `[[checks]]` command failed | read its output. Do not remove the entry |
| `no policy file governs transition` | an action with no rules | write its [policy](policy-files.md) |
| `code reaches the outside world with no port` | a file, the network, a process, the clock or a random number, used directly; or an environment variable or standard input read anywhere but in `main.rs` | put it in a binding and call it from a transition. Read a variable in `main.rs` and hand on its value, or where the binding is made. Do not declare it under `[[outside]]` yourself |
| `` an `allow` switches off a rule against direct effects `` | a clippy `allow` outside a binding | remove it, and move the effect into a binding, or into a free function the binding calls |
| `a module names something [[modules]] in Velocity.toml does not list for it` | the code crosses a line somebody drew | use what the module may use, or move the code. Do not widen the list unless asked |
| `no [[modules]] entry for` | a new module | add what `cargo velocity modules` prints for it |
| `[[modules]] crate uses store, which is not a module`, or another entry that names nothing | the module or the crate is gone, or misspelt | correct the entry |
| `forbidden state Completed is reachable`, or another rule with a path after it | a rule over states is broken, and the path shows how | follow the path and change `from` or `to`. Do not delete the rule |
| `the guards leave a joint state nothing can leave` | two components can block each other for ever | follow the path, and loosen one `guard` |
| `no reachable state allows` | a rule between components can never be met | check the state it names |

## What passes, and somebody should know

| `next` says | Means | Do |
|---|---|---|
| `differs from what was approved` | a trace changed or is gone | read the diff. Repair what you did not mean, report what you did |
| `has a baseline and this run produced no such trace` | the test was removed or renamed | put it back, or tell the person, who retires the baseline |
| `Review new behavior with` | a trace nobody has approved | read it with [`show`](commands.md#show). Work can go on |
| `Inspect composition changes` | the parts are not the accepted ones | tell the person if you meant it |
| `[[outside]] in Velocity.toml declares ... and no person has accepted that yet` | nobody has accepted the list, so the check follows the file | name each place to the person |
| `[[outside]] in Velocity.toml is not what a person accepted` | the list was edited | put it back if you did it. A person accepts it otherwise |
| `a crate is used outside a binding and nobody has said whether it reaches the outside world` | ordinary code names a crate the check knows nothing about. It fails the check once a person has accepted a list, and the step then says so | use it in a binding only, or propose an [`[[effect_free]]`](configuration.md#effect_free) entry |
| `[[effect_free]] in Velocity.toml is not what a person accepted` | the list was edited | name each crate and the reason to the person, who accepts it |
| `the rules this application is held to are less than` | a line of `clippy.toml` or `[[checks]]` is gone, or another file switches the lists off | put it back, or tell the person, who accepts it |
| `no person has turned automatic approval on for this store` | the file asks for `auto` and the store does not have it | pass on the command. Do not run it |
| `auto approval: this check passed, so the baseline moved` | the check accepted a changed trace by itself, as a person allowed | read the difference now. The next check does not repeat it |
| `auto approval: new traces of ... became baselines` | the same, for new traces | read them, and say what they show |
| `differs from a baseline a person approved, which auto approval never moves` | a trace changed that a person set | repair it, or pass on the command |
| `automatic baseline(s) await a person` | what the check accepted and nobody has read | tell the person. [`approvals`](commands.md#approvals) lists them |
| `the approval mode in effect changed` | the setting moved since the last check | put it back if you did it, and say so |
| `add a test that crosses transition` | an action no test uses | add one. When it names a package, that one may have the test: [run it here](use-a-crate.md#take-a-component-from-another-velocity-project) |
| `never reached a monitor` | a group that tests no action | have it call one, or remove the entry |
| ``opens a port with `velocity::outside_monitor` `` | code that is not a test goes round the monitor | call the transition |
| `neither the build of the test binary nor inputs covers it` | a test reads a file the check does not know of | add it to `inputs` |
| `a rule the last check had is gone` | a line left `clippy.toml` or `[[checks]]` | put it back unless you were asked to remove it |
| `has a command it did not have at the last check` | a new `[[checks]]` entry | name it to the person |
| `a value shaped like a credential was recorded in a trace` | a test used something that looks like a key | use a plainly fake value. If it was real, treat it as leaked |
| `no longer matches any direct effect or exemption` | an `[[outside]]` entry with nothing left to excuse | remove it, and say so |
| `the security gate last ran before` | dependencies or policies changed since | `cargo velocity secure` |
| `security waivers end within 7 days` | findings that will count again | tell the person |

## From the security gate

| `next` says | Do |
|---|---|
| `findings at or above high are open` | fix each in the code or the dependency; `findings` has the repair. Do not edit `[secure]` or add an ignore comment |
| `[secure] in Velocity.toml is not what a person accepted` | put it back if you changed it. A person accepts it otherwise |
| `this run is incomplete, so it passes over less than was asked` | tell the person which scanner is missing. It is not a pass |
| `a tool was told to ignore something it did not ignore at the last run` | take the ignore comment or entry out if you added it. It is not a waiver |
| `the waiver of ... no longer covers it` | the finding counts again: its time is over, it is more severe, or the dependency is another version |
| `under --strict the gate stands only when every scanner ran` | run the missing scanner, or have a person accept `[secure]` |

## E. The monitor

These are in your running program, as the error of a transition. In a trace they are the words
after the arrow: `-> denied: Approval`.

| The error starts with | Did your code run? | Counted in the budget? |
|---|---|---|
| `transition denied:` | no | no |
| `transition rejected:` | yes, and it said no. The words after it are your own | yes |
| `transition outcome unknown:` | yes, and nobody can say whether it took effect | yes |
| `monitor failure:` | usually not | see [below](#monitor-failure) |

The **join point** is the body of your method, the moment where your code and the monitor meet.
[The monitor](monitor.md#what-happens-to-a-call) shows the order of the questions.

## transition denied: Approval

The policy wants a role to approve this action, and the call carries none or another. The trace
shows which: `approval=none`.

**Do:** ask the person, and when they say yes, add `.approved_by("editor")` to the same invocation
and call again. In a test of the refusal, this is the result you want. **Do not** add the role
where nobody was asked.

## transition denied: Budget

The `limit` in the policy is used up. It counts the calls that ran, and failed ones too.

**Do:** look for the caller that calls too often, such as a retry in a loop. **Do not** raise the
limit to make a test pass.

## transition denied: InputDenied

```text
transition denied: InputDenied { condition: "to equals \"everyone@example.test\"" }
```

A `denies` rule matches this input. An approval does not change it. If every call is refused,
the rule names an input the action does not have.

**Do:** call with another input. **Do not** reword the input to slip past the rule.

## transition denied: InvalidState

```text
transition denied: InvalidState { current: "Ready" }
```

The component is in `Ready`, and this action may not start there.

**Do:** run the action that leads on first. [`cargo velocity graph`](commands.md#graph) shows
which. **Do not** add the state to `from` without asking what the order protects.

## transition denied: GuardNotMet

```text
transition denied: GuardNotMet { guard: "greeting.send.v1 while Task in [Verified, Completed]", found: "Task is Ready" }
```

A [rule between components](rules-between-components.md) allows this only while another one is in
certain states. `found` says where it is now.

**Do:** move the other component first. In a test of this component alone, give the test a
composition without the rule.

## transition denied: StateConflict

Something changed after this call was prepared. Two invocations were made, and the first has run.

**Do:** ask the session for the [invocation](glossary.md) right before each call. **Do not** keep them for later.

## transition denied: IdempotencyConflict

Every call has a request ID, so that a repeat gets the first answer and does not act twice. This
ID was used before for a call that ran, and something about this one is different.

**Do:** make a new invocation for each new call. Reuse one only to repeat the very same call.

## transition denied: Unbound

The composition does not name a binding for this component's port.

**Do:** add `.with::<Component<Binding>>()` to the composition the monitor was built from.

## transition denied: UnknownTransition

No policy governs this action, so nothing allows it. A program is refused by default.

**Do:** add a [policy file](policy-files.md) whose `transition` is exactly this name, and build
again.

## transition denied: Policy

The transition names one policy, and the file that governs it has another `id`.

**Do:** leave `policy` out of the attribute and `id` out of the file. Both then default to the same.

## transition denied: Capability

The same as above, for `capability` and `capabilities`.

## transition denied: ReconciliationRequired

The component has states, and an earlier action of it ended as `unknown`, so nobody knows which
one it is in. Every later call on it is refused, reads too.

**Do:** find out what happened on the other side, such as whether the card was charged.
`monitor.unresolved("Till")` gives the record of the call in question. See [State](state.md).
**Do not** try again blindly: the first attempt may have worked.

## transition rejected

Your method returned an error; what follows is its text. These come from Velocity's own test
bindings:

| You see | Means |
|---|---|
| `was called but no answer was set; give it one with on_charge` | a fake has no closure for this method |
| `replay diverged: recorded save ..., but save ... was asked` | the code made another call than the test wrote down |
| `replay diverged: nothing more was recorded, but save ... was asked` | the code made one call more |

## transition outcome unknown

The port said it could not tell, or an async call was dropped before it ended:
`transition interrupted before settlement`.

With `the program ended before the call did` or `the call panicked`, this is an earlier request sent
again. It was running when its program was killed or its code panicked. It is `interrupted` in the
record, it did not run now, and nothing is held because of it.

**Do not** treat it as a failure or as a success. Find out, then go on.

## monitor failure

The monitor could not do its work. If the message begins with `commit evidence:`, the action may
already have run and its record could not be written: look at the other side before you repeat it.
If it begins with `the call did not run:`, nothing has happened: another program uses the ledger.

| You see | Means | Do |
|---|---|---|
| `state contract mismatch for Task` | the monitor was built with other states than the code has | build both from one composition |
| `more than one policy for transition greeting.send.v1` | two policies for one action. The check stops on it, and so does the program, at the line of `composition.rs` it names | keep one: remove a file, or stop adding another project's `policies()` |

## was called outside the monitor

```text
<FakeMailerPort as MailerPort>::call was called outside the monitor: port mail.out may only be used from a #[transition] method declared on it, which runs it through the monitor. Call that method instead. In a test of the binding itself, wrap the call in velocity::outside_monitor("mail.out", ..)
```

A panic, because it is a mistake in the code. Something called the port directly.

**Do:** call the transition. **Do not** use `velocity::outside_monitor` anywhere but in a test of
the binding itself.

## A record that will not open

For a program that keeps its record in a store:

| You see | Means | Do |
|---|---|---|
| `no composition selected: composition/current ref is missing` | a new store | select the composition when the program starts. See [Go to production](go-to-production.md#2-give-it-a-ledger) |
| `active policy object differs from requested policy. Carry the ledger forward to accept the change` | the record was made under other policies | a person [carries it forward](go-to-production.md#4-decide-what-happens-when-the-rules-change) |
| `stateful composition changed. Use a new ledger or carry this one forward to accept the change` | the states or parts changed | the same |
| `carrying a ledger forward needs the name of who accepts it` | as it says | ask who |
| `nothing to carry forward: the ledger already matches` | as it says | open it |
| `this ledger was written in format ..., by a newer Velocity` | an older program on a newer record | update the program |

**Do not** delete the record to get past any of these. It is the only account of what the program
did, and the budgets start from zero without it.

## A call by name that does not fit

From `velocity_call`, before the monitor is asked, so nothing is recorded:

| You see | Do |
|---|---|
| `there is no transition card.chrge.v1` | use a name from `velocity_signatures()` |
| `` card.charge.v1 needs `cents` `` | give it |
| `` card.charge.v1 has no `tip`. It takes cents, note `` | leave it out |
| `` card.charge.v1 cannot read `cents`: invalid type ... `` | give the right type |
| `card.charge.v1 takes a JSON object` | name the inputs: `{"cents": 5}` |
| `is async: call it with velocity_call_async` | as it says |

The text is written for whoever made the JSON. Hand it back to them.

*More: [The monitor](monitor.md), [Investigate](investigate.md), [Check report](check-report.md).*
