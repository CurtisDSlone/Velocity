# Annotations

Everything an application writes to use Velocity is one of the attributes below, re-exported
from the `velocity` crate. Each generates ordinary Rust that you can read with `cargo expand`.

| Attribute | Goes on | What it gives you |
|---|---|---|
| [`#[component]`](#component) | a struct and its inherent impl | the component's descriptor, and its transitions woven through the monitor |
| [`#[transition]`](#transition) | a method inside a `#[component]` impl | a method that asks the monitor before it runs and records what happened |
| [`#[state]`](#state) | a unit enum | a state contract: which transitions may run in which state |
| [`#[binding]`](#binding) | an implementation of a port | the binding's descriptor, and a guard that refuses calls made around the monitor |
| [`#[velocity::composition]`](#composition) | the function that builds the composition | lets `cargo velocity check` read the composition from the test binary |
| [`#[velocity::test]`](#test) | a test function | the test's monitor and session, built for it |
| [`#[velocity::replay]`](#replay) | a port trait | a replay binding that hands back recorded answers in order |
| [`#[velocity::fake]`](#fake) | a port trait | a fake binding that answers each method with a closure the test gives it |
| [`velocity::policies!()`](#policies) | an expression | every policy file in `velocity/policies/`, embedded at compile time |

A value that names a port, transition, policy or capability may be a string literal or a
`&'static str` constant. Declare each name once as a `const` and a misspelt one does not compile.

This page is the contract of `velocity-macros`: every argument and what it generates. The
guide's [Attributes](../guide/attributes.md) is the short table for a user.

## A whole component

```rust
use velocity::{binding, component};

pub const PORT: &str = "mail.out";
pub const SEND: &str = "mail.send.v1";

pub trait Mail {
    fn send(&self, to: &str) -> Result<String, String>;
}

#[component]
pub struct Mailer<M> {
    #[port(PORT)]
    mail: M,
}

#[component]
impl<M: Mail> Mailer<M> {
    #[transition(id = SEND, port = PORT)]
    pub fn mail_send(&self, to: String) -> Result<String, String> {
        self.mail.send(&to)
    }
}

#[binding(port = PORT, mode = "fake")]
pub struct FakeMail;

#[binding]
impl Mail for FakeMail {
    fn send(&self, _to: &str) -> Result<String, String> {
        Ok("queued".into())
    }
}
```

with `velocity/policies/mail.send.yaml`:

```yaml
version: v1
policies:
  - transition: mail.send.v1
```

## component

On the **struct**, `#[component]` records the component's ID (the struct name unless
`id = "..."` is given) and the ports named by `#[port(...)]` on its fields. Fields without
`#[port]` are ordinary fields.

On the struct's **inherent impl**, `#[component]` weaves every method marked `#[transition]`.
Use one such impl block per component. `#[component(state = Phase)]` makes the component
stateful; see [state](#state).

Generated: `VELOCITY_COMPONENT_ID`, `VELOCITY_PORTS`, `VELOCITY_TRANSITIONS`,
`velocity_component()`, and an implementation of `velocity::Component` when every port field is
one of the struct's type parameters. That implementation is what lets a composition name the
component and its binding in one type: `.with::<Mailer<FakeMail>>()`.

## transition

```rust
#[transition(id = SEND, port = PORT)]
pub fn mail_send(&self, to: String) -> Result<String, String> { ... }
```

| Key | Required | Meaning |
|---|---|---|
| `id` | yes | the transition's name, ending in a version: `mail.send.v1` |
| `port` | yes | the one port this method may call. A step that needs two ports is two transitions |
| `policy` | no | the policy that governs it. Defaults to the ID without its version: `mail.send` |
| `capability` | no | the capability it asks for. Same default |
| `from`, `to` | in a stateful component | the states it may start in, and the one it ends in |
| `kind` | no | `"change"`, the default, or `"read"` for a transition that only reads. See [contracts](contracts.md#transitions-that-only-read) |

The method must return `Result<Output, Error>` written out in full, with a serializable
`Output` and an `Error` that converts into `velocity::PortFailure` (a `String` does). Each
parameter must be a plain `name: Type` with a serializable type, because the parameters are
recorded by name as the transition's input. The method may be `async`.

A transition of seven parameters or fewer as written, `self` included, does not trip Clippy's
`too_many_arguments` once the monitor and the invocation are woven in. One over the limit as
written is still reported.

The method callers see is not the one you wrote. It takes the monitor and an invocation first
and returns a receipt:

```rust
let invocation = session.invocation(&monitor, "send").approved_by("editor");
match mailer.mail_send(&mut monitor, &invocation, "ada".into()) {
    Ok(receipt) => receipt.output,                                  // it ran
    Err(velocity::TransitionError::Denied { reason, .. }) => ...,   // policy refused; the body did not run
    Err(other) => ...,                                              // it ran and failed, or the monitor failed
}
```

Your body becomes the closure the monitor runs once it has checked the policy, approval, state,
budget and whether this request was already answered. If any check fails the body never runs.

An `async` transition holds `&mut monitor` until it settles. Dropping it while it is pending
records the outcome as unknown, and blocks a component that has a state contract, so cancel by letting the body return
what it has.

### Calling a transition by its ID

`#[component(call = "json")]` on the impl adds a second way in, for a caller that holds an ID
and a JSON value instead of typed arguments: a model asking for a tool, a command line, a
request handler. It can be combined with `state`: `#[component(state = Phase, call = "json")]`.

```rust
#[component(call = "json")]
impl<M: Mail> Mailer<M> {
    /// Send one message.
    #[transition(id = SEND, port = PORT)]
    pub fn mail_send(
        &self,
        /// Who it goes to.
        to: String,
        copies: Option<u32>,
    ) -> Result<String, String> { ... }
}

let input = serde_json::json!({"to": "ada"});
Mailer::<SmtpMail>::velocity_fits(SEND, &input)?;            // does it fit? nothing is called
let receipt = mailer.velocity_call(&mut monitor, &invocation, SEND, input)?;
receipt.output                                                // a serde_json::Value
```

| Generated | What it is |
|---|---|
| `velocity_signatures()` | one `TransitionSignature` per transition: its ID, the method's doc comment, a JSON schema of its parameters, whether it is `async`, whether it is a read |
| `velocity_fits(id, &input)` | whether the JSON fits the parameters, without calling anything |
| `velocity_call(&self, monitor, invocation, id, input)` | the typed method, reached by ID. An `async` transition answers `CallError::Asynchronous` |
| `velocity_call_async(..)` | the same, awaited. Takes every transition. Generated when one is `async` |

- The monitor governs and records the call exactly as it does a typed one: same policy, same
  trace line.
- The input is an object naming each parameter. A field left out is `null`, which only an
  `Option` parameter accepts, so `Option` is how a parameter is made optional. A field that is
  not a parameter is refused.
- An input that does not fit is `CallError::Input`, raised before the monitor is asked, so
  nothing is recorded. Its text is one line worded for whoever wrote the JSON:
  ``mail.send.v1 needs `to` ``.
- The schema is read from how each type is written: strings, numbers, `bool`, `Vec`, `Option`.
  A type it does not know is described as anything. A doc comment on a parameter becomes its
  description; the attribute takes it off before the compiler sees it.
- Every parameter type must implement `Deserialize` and own its data, so `&str` parameters do
  not work with `call = "json"`.

## state

```rust
#[velocity::state(initial = Ready, terminal = [Completed])]
enum Phase { Ready, Modified, Verified, Completed }

#[velocity::component(state = Phase)]
impl<W: Workspace> Task<W> {
    #[transition(id = "task.edit.v1", port = "workspace",
        from = [Ready, Modified, Verified], to = Modified)]
    fn edit(&self) -> Result<u64, String> { ... }
}
```

`terminal` is optional. [contracts.md](contracts.md) covers what the monitor does with the
contract, the graph, and invariants.

## binding

`#[binding]` goes in two places.

On the **struct**, with arguments:

| Key | Required | Meaning |
|---|---|---|
| `port` | yes | the port it implements |
| `mode` | yes | `production`, `fake`, `known-vector`, `replay` or `fault-injecting` |
| `crate_name`, `crate_version` | no | the third-party crate it adapts, both or neither. Defaults to the crate declaring the struct |
| `features` | no | the crate features it relies on. Recorded in the descriptor, as the three below are |
| `dispatch` | no | `static`, the default, or `dynamic` |
| `lifecycle` | no | `transient`, the default, or `singleton` |
| `thread_safety` | no | `send-sync`, the default, `send` or `local`. `#[velocity::fake]` records `local` |

On the **impl of the port trait**, bare. This makes every method stop with a panic unless the
monitor is running a transition declared on that port, on that thread. A binding whose impl is
not marked does not compile. An implementation with no port trait marks its inherent impl.

Both also carry `#[allow(clippy::disallowed_methods, clippy::disallowed_types,
clippy::disallowed_macros)]`. A binding is where direct effects belong, so an application that
forbids them in `clippy.toml` never exempts a binding by hand. See
[check.md](check.md#forbidding-them-with-clippy).

`velocity::outside_monitor(port, || ...)` opens one named port without a monitor. It exists for
a test of a binding itself and for a port that hosts the application. `check` lists every use
outside test code.

## composition

```rust
#[velocity::composition]
pub fn composition() -> CompositionDescriptor {
    CompositionDescriptor::new("mailroom", &policies()).with::<Mailer<FakeMail>>()
}
```

Mark the function that builds the composition tests use: no parameters, not generic, returning
`CompositionDescriptor`. Mark one per package. The function is left as written. Beside it goes a
test named `velocity_composition` that fails when the composition is not valid and hands it to
`cargo velocity check` when asked. `Velocity.toml` names the package:

```toml
[composition]
package = "mailroom"
```

So `check` builds only the test binary, once, starts it for the composition and again for the
tests, and reuses the composition it read last time while the files that binary was built from
are unchanged. The older form, `[composition] command = [...]` naming a command that prints
`composition().to_json()`, still works. It is a second build, and the command runs on every
check. Giving both is an error.

## test

```rust
#[velocity::test]
fn a_letter_is_sent(monitor: &mut LocalTransitionMonitor, session: &mut Session) {
    let mailer = Mailer { mail: FakeMail };
    let invocation = session.invocation(monitor, "send");
    let receipt = mailer.mail_send(monitor, &invocation, "ada".into()).expect("allowed");
    assert_eq!(receipt.output, "queued");
}
```

- Ask for a `LocalTransitionMonitor`, a `Session`, both or neither, in any order, by `&mut`
  reference or by value. Any other parameter is a compile error.
- The monitor is built from `crate::composition::composition()` and `velocity::policies!()`.
  Name others with `#[velocity::test(composition = other(), policies = some_policies())]`.
  Without `policies`, each test embeds every policy file in its own body, so one policy edit
  makes the compiler check and generate every test again. An application with many tests or
  many policy files gives every test the one function that already holds them:
  `#[velocity::test(policies = crate::composition::policies())]`.
- The session's ID is the test's name, so requests are the same on every run.
- For an `async fn`, put the runtime's attribute below: `#[velocity::test]` then
  `#[tokio::test]`.
- A test that needs two monitors, or a store-backed one, builds them itself under plain
  `#[test]`.

## replay

```rust
#[velocity::replay(port = PORT)]
pub trait Web {
    fn get(&self, url: &str) -> Result<String, String>;
}

let web = ReplayWeb::new()
    .on_get("https://a.test/", Ok("first".into()))
    .on_get("https://b.test/", Err("refused".into()));
```

The trait is left as written. Generated: `Replay<Trait>` (or `name = "..."`), a binding in
`replay` mode with one `on_<method>` per required method. Each `on_` call records the next
expected call and its answer. A call that is not the next one recorded returns `Err` from a
method that returns `Result<_, E>` (so `E: From<String>`) and panics from any other.
`remaining()` counts recorded calls never asked for.

- Arguments are compared as JSON. Mark one that is not serializable, or that a test should not
  pin, with `#[replay(skip)]`.
- Answers are values. For a binding that must act while it answers, such as pushing pieces of
  a stream, use [`#[velocity::fake]`](#fake).
- Generic traits and methods with type parameters are not supported.

## fake

```rust
#[velocity::fake(port = PORT)]
pub trait Station {
    fn reading(&self, place: &str) -> Result<i32, String>;
    async fn forecast(&self, place: &str, days: &[u8]) -> Result<String, String>;
}

let station = FakeStation::new()
    .on_reading(|place| if place == "oslo" { Ok(4) } else { Err("unknown place".into()) })
    .on_forecast(|place, days| Box::pin(async move {
        Ok(format!("{place}: {} days", days.len()))
    }));
```

The trait is left as written. Generated: `Fake<Trait>`, a binding in `fake` mode with one
`on_<method>` per required method. Each takes a closure with the method's own parameters, which
may keep state between calls.

- For an `async` method the closure returns a boxed future, `Box::pin(async move { ... })`. The
  future may await and may borrow the arguments, so a fake can push pieces of a stream and wait
  to be cancelled while it answers.
- A method with no answer set returns `Err` when it returns `Result<_, E>` (so
  `E: From<String>`) and panics otherwise. Either names the method and the `on_` to call.
- `name = "..."` names the struct. `mode = "..."` sets another binding mode.
- The closures are not `Send`, so the fake is for single-threaded tests. Generic traits and
  methods with generic parameters are not supported.

Use `#[velocity::replay]` when a test should pin the exact calls in order, and
`#[velocity::fake]` when the answer depends on the arguments or must do something while it
answers.

## policies

`velocity::policies!()` reads every `.yaml` and `.yml` file in `velocity/policies/` beside the crate's `Cargo.toml` at compile
time and returns a `Vec<velocity::Policy>`, in file-name order. `cargo velocity` discovers the
same directory, so the two cannot disagree. Pass another directory as a string literal.

Each file is parsed while the macro expands. One that is no policy is a compile error that names
the file and says what is wrong, once for each file however many tests read it.

Adding or removing a file does not by itself rebuild the crate. Give the crate a build script
that prints `cargo:rerun-if-changed=velocity/policies`.

The policy file format is in [monitor.md](monitor.md#policies).
