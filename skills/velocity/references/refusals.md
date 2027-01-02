# Denials, rejections and refused commands

What you see, what it means, and what to do. A transition that does not return its output returns a `velocity::TransitionError`:

| Variant | Meaning |
|---|---|
| `Denied { reason, .. }` | The monitor refused before the body ran. `reason` is a `Denial` from the table below. It is recorded. |
| `Rejected { reason, .. }` | The body ran and returned `Err`. It is recorded, and it used budget. |
| `Unknown { reason, .. }` | The body ran and its effect is not known. Never treat this as success or failure. A component with a state contract is blocked from then on. The exception is the reason `the program ended before the call did` or `the call panicked`: an earlier request, recorded as `Interrupted`, was sent again. It did not run now and nothing is blocked. |
| `Monitor(message)` | The monitor itself failed. Nothing is recorded, unless the message says evidence could not be committed, in which case the body may already have run. |

## Denials

In a trace a denial reads `-> denied: <reason>`.

| `Denial` | Raised when | Fix |
|---|---|---|
| `Unbound` | the composition selects no binding for this component's port | add the component with `.with::<Component<Binding>>()` |
| `UnknownTransition` | the monitor holds no policy for this transition ID, or the ID belongs to another component's contract | add `velocity/policies/<name>.yaml` with `transition:` set to the ID; check the ID's spelling |
| `Policy` | the `policy` the transition names is not the `id` of the policy file that governs it | make the two agree, or leave both out so they default to the ID without its version |
| `Capability` | the `capability` the transition names is not the one in the policy's `capabilities` | make the two agree, or leave both out so they default to the ID without its version |
| `Approval` | the policy requires an approval and the invocation carries none, or carries another role (the trace shows which, as `approval=<role>`) | the caller asks a person and adds `.approved_by("<role>")`. In a test of the denial, this is the expected result. Do not remove the requirement |
| `Budget` | the limit in `budgets` is spent | expected when a test probes the limit. Otherwise the caller made more calls than a person allowed: fix the caller, not the limit |
| `InputDenied { condition }` | a `denies` condition in the policy matches the input | the call is not allowed with this input. `condition` is the rule as written |
| `InvalidState { current }` | the component is in a state the transition's `from` does not list | take the transitions that lead there first. `cargo velocity graph` shows the edges |
| `GuardNotMet { guard, found }` | a guard allows this only while another component is in certain states | move that component first. In a test of this component alone, use `#[velocity::test(composition = alone())]` |
| `StateConflict` | the invocation was prepared against an older state version | get the invocation from the `Session` just before the call, after any earlier transition has settled |
| `IdempotencyConflict` | a request ID was reused with a different input | get a fresh invocation for each call. Reusing one is only for retrying the same call |
| `ReconciliationRequired` | an earlier transition of this component settled as `Unknown` | the outcome must be established before the component moves again. Do not drop a pending transition; let it settle. `monitor.unresolved("<component>")` names the transition that caused it. A spent budget is reported as `Budget` first, so ask `unresolved` and do not rely on the denial |

## While building and running

| You see | Meaning | Fix |
|---|---|---|
| a compile error saying to put `#[velocity::binding]` on `impl <PortTrait> for <Binding>` | the struct is marked and its impl is not | add bare `#[binding]` above the impl |
| a panic naming a port method, called outside a transition | code reached a binding around the monitor | call the transition. In a test of the binding itself, wrap the call in `velocity::outside_monitor(PORT, \|\| ..)` |
| a replay returning an error that says it diverged, or that nothing more was recorded | the code made a call the test did not record next | fix the code if the call is wrong; otherwise record the calls in the order they happen |
| `CallError::Input { reason }` from `velocity_call` | the JSON does not fit the parameters. The monitor was not asked | the reason is one line for whoever wrote the JSON: hand it back to them |
| `CallError::Asynchronous` | the transition is `async` | use `velocity_call_async` |
| `the call did not run: another program ...` from a `StoreTransitionMonitor` | another process is in the middle of a call on the ledger, or has written to it since this one opened it. Nothing has happened | try again, or open the ledger again and repeat the call |
| `commit evidence: ...` from a `StoreTransitionMonitor` | the call may have run and could not be recorded, as on a full disk | look at what the call did before you repeat it, and open the ledger again |
| `StoreTransitionMonitor::open` refuses the policies or contracts | the ledger's history was recorded under others | see "A ledger that refuses to open" in [state.md](state.md). Accepting the change is a person's decision |

## From `cargo velocity check`

| You see | Meaning | Fix |
|---|---|---|
| `policy file <path> does not compile: ...`, from cargo as a compile error or from `check` before it builds | a policy file has a field or a shape the policy language lacks. The message names the field, the ones allowed, the line and the column | fix the file. A condition takes `input` and one of `equals`, `one_of`, `starts_with`, and nothing else |
| ``unknown field `<x>`, expected one of ...`` | a key or a table in `Velocity.toml` that Velocity does not know, most often a misspelling | use the name from the list; do not delete a rule to get past it |
| `test <id> names transition:<x>, which is not declared` (or `binding:<x>`) | a `[[tests]]` entry in `Velocity.toml` names a transition or binding the composition no longer has, usually after a component was removed or renamed | set that entry's `transition` and `binding` (`<Component>.<port>`) to ones that exist. See [report.md](report.md) |
| `--json` printed only `ok`, `error` and `next` | the check stopped before it ran anything, most often because the code does not compile | fix what `error` says and run it again. The compiler's errors are in it |
| `policy <id> governs <transition>, which no component declares` | a policy file with no component in the composition | add the `.with::<...>()` line to `composition()`, or remove the policy file |
| `guard on <id>, which no component declares` | a guard names a transition or component the composition lacks | add the component before the guard, or correct the name |
| `transitions_without_policy` is not empty | a transition has no policy file | add it. Every transition needs one, even with no approval and no limit |
| `exemptions_outside_bindings` is not empty | an `allow` switches off `clippy.toml`'s lists outside a binding | remove it and put the effect behind a port. A free function that a binding calls by name may have one; a method or a struct that is not a binding may not |
| `effects_without_port` is not empty | code outside a binding and outside tests uses the file system, the network, a child process, the clock or random numbers directly, or reads an environment variable or standard input anywhere but in `main.rs` | put the call in a binding, behind a port, and call it from a transition; or remove the effect. Read a variable in `main.rs` and hand on its value, or in an `impl` block of the binding it configures. A step that runs before the application's monitor opens gets a small monitor in memory. Do not declare it under `[[outside]]` |
| `next` says a crate is used outside a binding and nobody has said whether it reaches the outside world | a direct dependency is named in ordinary code and has no `[[effect_free]]` entry. Once a person has accepted a list this fails the check | if it has effects, move the use into a binding. If it only computes, propose the entry and name it to the person |
| `next` says `[[effect_free]]` is not what a person accepted | an entry was added, removed or reworded since a person accepted them | if nobody asked for the change, put it back. Otherwise name each crate and the reason to the person, who runs the `bootstrap` command in `next` at a terminal |
| `next` says `[[outside]]` is not what a person accepted | an entry under `[[outside]]` was added, removed or reworded since a person accepted them | if you changed it, put it back. Otherwise tell the person, who runs the `bootstrap` command in `next` at a terminal |
| `cargo build` or `cargo test` passes and `check` fails | neither runs the scan for effects or the lists in `clippy.toml` | the check is right. Fix what `next` names |
| `next` says the rules this application is held to are less than a person accepted, or than they were | a line of `clippy.toml` or `[[checks]]` is gone, or a `.clippy.toml`, `[lints.clippy]`, `.cargo/config.toml` or the environment switches the lists off | put it back or remove the switch. If you were asked for it, tell the person, who runs the `bootstrap` command in `next` at a terminal |
| `checks[].status` is `failed` | a `[[checks]]` command failed, usually clippy | read `checks[].output` and fix the code |
| a trace verdict of `changed` or `missing` | behavior differs from the baseline: what a person approved, or under auto approval what the last passing check recorded | read the `diff`. Unintended: fix the code. Intended: say so to the person |
| `next` says the approval mode in effect changed | `[approval]` in `Velocity.toml`, or a person's switch for the store, differs from the last check | if you changed the file, put it back and tell the person. It is theirs to set |
| `next` says the check ran in manual mode though `Velocity.toml` asks for `auto` | no person has turned automatic approval on for this store | give the person the command in `next`. Do not run it or look for another way |
| `composition_change` is not empty | the wiring differs from what a person accepted, or, where nobody has, what the components need differs from the last check | undo it if unintended. Otherwise tell the person, who runs the `bootstrap` command in `next` |
| `guards[].stuck` or `never_allowed` reports a counterexample | guards leave a joint state nothing can leave, or a transition nothing allows | fix the guard or the contract it walks through |
| a trace stays `missing` after you removed or renamed its test on purpose | its baseline is still in the store, and only a person retires one | report the trace and the `approvals <store> --retire=<test>/<trace> --by=<name>` command from `next`. Do not run it |
| `approve`, `rollback`, `bootstrap`, `approvals --auto=...` or `approvals --retire=...` says it needs a terminal | these are a person's decisions | do not work around it. Report the command and why |
