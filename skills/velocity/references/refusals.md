# Denials, rejections and refused commands

What you see, what it means, and what to do. A transition that does not return its output returns a `velocity::TransitionError`:

| Variant | Meaning |
|---|---|
| `Denied { reason, .. }` | The monitor refused before the body ran. `reason` is a `Denial` from the table below. It is recorded. |
| `Rejected { reason, .. }` | The body ran and returned `Err`. It is recorded, and it used budget. |
| `Unknown { reason, .. }` | The body ran and its effect is not known. Never treat this as success or failure. The component is blocked until reconciled. |
| `Monitor(message)` | The monitor itself failed. Nothing is recorded, unless the message says evidence could not be committed, in which case the body may already have run. |

## Denials

In a trace a denial reads `-> denied: <reason>`.

| `Denial` | Raised when | Fix |
|---|---|---|
| `Unbound` | the composition selects no binding for this component's port | add the component with `.with::<Component<Binding>>()`, or construct it with the binding the composition names |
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
| `ReconciliationRequired` | an earlier transition of this component settled as `Unknown` | the outcome must be established before the component moves again. Do not drop a pending transition; let it settle |

## While building and running

| You see | Meaning | Fix |
|---|---|---|
| a compile error saying to put `#[velocity::binding]` on `impl <PortTrait> for <Binding>` | the struct is marked and its impl is not | add bare `#[binding]` above the impl |
| a panic naming a port method, called outside a transition | code reached a binding around the monitor | call the transition. In a test of the binding itself, wrap the call in `velocity::outside_monitor(PORT, \|\| ..)` |
| a replay returning an error that says it diverged, or that nothing more was recorded | the code made a call the test did not record next | fix the code if the call is wrong; otherwise record the calls in the order they happen |
| `CallError::Input { reason }` from `velocity_call` | the JSON does not fit the parameters. The monitor was not asked | the reason is one line for whoever wrote the JSON: hand it back to them |
| `CallError::Asynchronous` | the transition is `async` | use `velocity_call_async` |
| `StoreTransitionMonitor::open` refuses the policies or contracts | the ledger's history was recorded under others | see "A ledger that refuses to open" in [state.md](state.md). Accepting the change is a person's decision |

## From `cargo velocity check`

| You see | Meaning | Fix |
|---|---|---|
| `policy file <name> does not compile: ...`, inside a failed `velocity_composition` test | a policy file has a field or a shape the policy language lacks. The message names the field, the ones allowed, the line and the column | fix the file. A condition takes `input` and one of `equals`, `one_of`, `starts_with`, and nothing else |
| `test <id> names transition:<x>, which is not declared` (or `binding:<x>`) | a `[[tests]]` entry in `Velocity.toml` names a transition or binding the composition no longer has, usually after a component was removed or renamed | set that entry's `transition` and `binding` (`<Component>.<port>`) to ones that exist. See [report.md](report.md) |
| `--json` printed only `ok`, `error` and `next` | the check stopped before it ran anything | fix what `error` says and run it again |
| `policy <id> governs <transition>, which no component declares` | a policy file with no component in the composition | add the `.with::<...>()` line to `composition()`, or remove the policy file |
| `guard on <id>, which no component declares` | a guard names a transition or component the composition lacks | add the component before the guard, or correct the name |
| `transitions_without_policy` is not empty | a transition has no policy file | add it. Every transition needs one, even with no approval and no limit |
| `exemptions_outside_bindings` is not empty | an `allow` switches off `clippy.toml`'s lists outside a binding | remove it and put the effect behind a port |
| `checks[].status` is `failed` | a `[[checks]]` command failed, usually clippy | read `checks[].output` and fix the code |
| a trace verdict of `changed` or `missing` | behavior differs from what a person approved | read the `diff`. Unintended: fix the code. Intended: say so to the person |
| `composition_change` is not empty | the wiring differs from what a person accepted | undo it if unintended. Otherwise tell the person, who runs the `bootstrap` command in `next` |
| `guards[].stuck` or `never_allowed` reports a counterexample | guards leave a joint state nothing can leave, or a transition nothing allows | fix the guard or the contract it walks through |
| `approve`, `rollback` or `bootstrap` says it needs a terminal | these are a person's decisions | do not work around it. Report the command and why |
