# Transitions and policies

Programs that show all of this: [mailer.rs](../examples/src/mailer.rs) and [notes.rs](../examples/src/notes.rs).

## Calling a transition

The signature you write is not the one callers use. You write:

```rust
#[transition(id = "mail.send.v1", port = "mail.out")]
fn send(&self, to: String) -> Result<String, String> { ... }
```

Callers pass the monitor and an invocation first, and get a receipt or a recorded refusal:

```rust
let mut session = velocity::Session::new("fixed-id", "app@1.0");
let invocation = session.invocation(&monitor, "send").approved_by("editor");
match desk.send(&mut monitor, &invocation, to) {
    Ok(receipt) => receipt.output,                                // it ran
    Err(velocity::TransitionError::Denied { reason, .. }) => ..., // refused; the body did not run
    Err(other) => ...,                                            // it ran and failed, or the monitor failed
}
```

The body becomes the closure the monitor runs once it has checked, in order: the binding, whether this request was already answered, the state version, the policy (capability, input denials, approval, budget), the component's own state contract, and any guard. If a check fails the body never runs.

- Get every invocation from a `Session`. It supplies a fresh request ID and the state version the monitor expects; a hand-built one is usually refused as a state conflict or treated as a retry.
- Parameters must be plain `name: Type` with serializable types that own their data, because they are recorded as the transition's input. The return type must be `Result<Output, Error>` written out in full.
- A transition of seven parameters or fewer as written, `self` included, does not trip Clippy's `too_many_arguments` once the monitor and the invocation are woven in. One over the limit as written is still reported: group the inputs in a struct, do not add an `allow`.
- A component struct may have fields that are not ports, such as configuration. Only fields marked `#[port(..)]` are ports. A transition names exactly one port: a step that needs two capabilities is two transitions, and the caller carries the first one's output into the second.
- A budget counts calls the monitor let through, including ones whose body then failed. `window: run` means the life of the monitor's ledger: a `LocalTransitionMonitor` starts fresh each time, but a `StoreTransitionMonitor` keeps its counts in the store across restarts, so a limit of 1 there means once per store. Give each real run its own store directory when a limit is per run.
- A body that decides not to act returns `Err`, which is recorded as `rejected`, the same as a failure, and has used budget. Only the monitor produces `denied`. Start such reasons with a fixed prefix if callers must tell them apart.
- Keep error text to one line. A trace is one decision per line, and a line break in a reason breaks that.

### Async

A transition may be `async fn`. Await it with the same monitor and invocation. Use `async fn` for guarded binding implementations too, so access is checked on each poll. Keep port work inside the transition future.

Dropping a pending authorized transition records `Unknown`, and blocks a component that has a state contract, so a cancelled call should settle: signal cancellation, have the body return what it has as an applied result, and let the caller take the next transition. A pending transition holds `&mut monitor`; pin it and `select!` on it with your other events in the same task, since nothing else needs the monitor until it settles.

## Names and policies

A policy and its capability are named after the transition without its version unless you say otherwise: `mail.send.v1` gives `mail.send` for both. So the short forms are enough when you follow that convention:

```rust
#[transition(id = SEND, port = PORT)]            // policy and capability default to "mail.send"
```

```yaml
version: v1
policies:
  - transition: mail.send.v1                     # id and capabilities default to mail.send
```

Write `policy`, `capability`, `id` or `capabilities` out only when a name differs. The scaffolder does the same: it writes them out only when `--policy` or `--capability` gives another name. Both forms mean the same and compile to the same policy.

Names must agree: the `port` in `#[port]`, `#[transition]` and `#[binding]`; the `transition` in `#[transition]` and the policy file; and, when you write them out, the `policy` and the policy file's `id`, and the `capability` and the policy file's `capabilities`. Each attribute value may be a string literal or a `&'static str` constant, so declare each name once as a `const` and use it everywhere in Rust; a misspelt constant does not compile. A mismatch with the YAML shows up as a refusal in a trace, or as `transitions_without_policy`.

An approval and a limit are written only when there is one to state:

```yaml
version: v1
policies:
  - transition: mail.send.v1
    requires:            # leave out when no approval is needed
      approvals: [editor]
    budgets:             # leave out when there is no limit
      requests:
        limit: 5
        window: run
```

Do not invent a large limit to satisfy the file. No `budgets` means no limit, and the generated suite then has no budget to probe. Every transition still needs its policy file.

## A policy that tests the input

`requires.unless` waives the approval when every condition holds; `denies` refuses the call when any one does, as `Denial::InputDenied`:

```yaml
    requires:
      approvals: [developer]
      unless:
        - input: command.0
          one_of: [cargo, ls]
    denies:
      - input: command.0
        equals: sudo
```

A condition is a path into the input (`command.0`, `name`) and one of `equals`, `one_of`, `starts_with`. Those three are all there is. Code that asks a person first calls `Policy::approval_for(&input)` to learn whether to ask. Adding `unless` loosens a policy: do it only when asked.

There is no negated condition and no allow-list. A policy can refuse what it names (`denies`), and it can ask for an approval except for what it names (`unless`). It cannot refuse everything except a prefix. When a rule is "only inputs that start with X", deny the cases you can name, enforce the rest in the production binding where the effect is made (an HTTPS-only client, a path kept under a root), and tell the person that this part of the rule is held by the binding and not by the policy. Do not stand in for an allow-list with an approval role nobody holds: any caller can present that role.

## A transition that only reads

Reading through a port is an outside effect and goes through a transition like any other. Mark it `kind = "read"`:

```rust
#[transition(id = "notes.load.v1", port = PORT, kind = "read")]
pub fn load(&self, name: String) -> Result<String, String> { self.notes.load(&name) }
```

A read is governed by its policy, counted against its budget, held by any guard on it, and recorded in the trace. On a stateless component that is all the marking means. It differs in three ways in a stateful component: it takes no `from` or `to` and runs in every state, including a terminal one; it leaves the component's state as it was; and it does not advance the state version, so an invocation prepared before it is not stale. Put the read on the component that owns the port instead of adding a second component for it. The monitor cannot check that the body really changes nothing; that is your declaration. The generated suite expects a read to apply from every reachable state.

## Calling a transition by its ID

When a caller has only a transition's ID and JSON (a model's tool call, a command line, a request), put `#[component(call = "json")]` on the impl. Do not write a second description of the transition or a parser for its arguments. Generated:

- `velocity_signatures()`: for each transition its ID, the method's doc comment, and a JSON schema of the parameters.
- `velocity_fits(id, &input)`: does the JSON fit. Nothing is called.
- `velocity_call(&self, monitor, invocation, id, input)`, where `input` is a `serde_json::Value`, and `velocity_call_async` when a transition is `async`. The receipt's `output` is a `serde_json::Value`.

They return `velocity::CallError`: `NoTransition`, `Input { transition, reason }` (the JSON does not fit; the monitor was not asked and nothing is recorded), `Asynchronous`, or `Transition(TransitionError)`. Make a parameter optional with `Option<T>`. A doc comment on a parameter becomes its description.
