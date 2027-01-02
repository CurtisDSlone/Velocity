# Attributes

An attribute is the line in `#[...]` above a piece of Rust code. Velocity has nine, and they are
how your code tells the monitor what it is. This page lists every argument of each, what the
attribute makes for you, and what the compiler says when you get one wrong.

| Attribute | Goes on | Says |
|---|---|---|
| [`#[component]`](#component) | a struct, and its `impl` | this holds the decisions |
| [`#[port("...")]`](#port) | a field of that struct | this is a way out |
| [`#[transition(...)]`](#transition) | a method of that `impl` | this is an action the monitor governs |
| [`#[binding(...)]`](#binding) | a struct, and its `impl` of a port trait | this is what really answers a port |
| [`#[velocity::state(...)]`](#state) | an enum | these are the states a component can be in |
| [`#[velocity::composition]`](#composition) | a function | this lists the parts of the program |
| [`#[velocity::test]`](#test) | a test function | hand me a monitor and a session |
| [`#[velocity::fake(...)]`](#fake) | a port trait | make me a binding that answers from closures |
| [`#[velocity::replay(...)]`](#replay) | a port trait | make me a binding that answers from a script |

There is also a macro, [`velocity::policies!()`](#policies), that reads the policy files.
[Pieces](pieces.md) explains the ideas behind them.

![On the left the code you write for one transition. On the right what callers meet after the macros have run: two more parameters, a receipt, and your body inside a closure the monitor runs](art/attributes-weave.svg)
*The method you wrote is not the one that is called. Your body runs inside it, or not at all.*

Import the ones you use by name: `use velocity::{binding, component};`.

> **Warning:** Do not write `use velocity::*;`. It brings in `velocity::test`, and every `#[test]`
> in that file then fails with ``error[E0659]: `test` is ambiguous``.

`port`, and the `id`, `policy` and `capability` of a transition, take text or a constant:
`port = PORT`. A constant is spelled in one place, and a misspelt one does not compile. Every other
argument that is text must be written out, or you see `` `mode` must be a string literal ``.

The examples on this page are one file, `src/lib.rs`, with a policy file for each transition. It
compiles and its tests pass.

## component

On the struct, it says which fields are ports:

```rust
use velocity::{LocalTransitionMonitor, Session, binding, component, state};

pub const PORT: &str = "mail.out";

pub trait Mail {
    fn send(&self, to: &str) -> Result<String, String>;
}

#[component]
pub struct Mailer<M> {
    #[port(PORT)]
    pub mail: M,
}
```

| Argument | Needed | Default | Meaning |
|---|---|---|---|
| `id` | no | the struct's name | the component's name in policies, traces and `Velocity.toml` |

On the `impl` block, it turns the marked methods into transitions:

| Argument | Needed | Meaning |
|---|---|---|
| `state` | when the component has states | the enum marked [`#[velocity::state]`](#state), as in `state = Phase` |
| `call` | no | `"json"` is the only value. Adds a way to call a transition by its name; see [below](#calling-by-name) |

**It makes** the description that [`with::<...>()`](#composition) adds to a composition, and the
code that stands between a caller and your method.

| You see | The mistake |
|---|---|
| `unknown #[component] key; expected one of: id` | `state` or `call` is on the struct. Both belong on the `impl` |
| `unknown #[component] key; expected one of: state, call` | `id` is on the `impl`. It belongs on the struct |
| `#[component] goes on a struct or on its inherent impl block` | it is on something else |
| `#[component] goes on the inherent impl block, not on a trait impl` | it is on `impl Trait for X`. Write a plain `impl X` |
| `` `call` must be "json" `` | another value |

## port

On a field of a `#[component]` struct. It takes one name, in brackets: `#[port("mail.out")]`, or a
constant as above. Write the field's type as a parameter of the struct, as `M` is here, so that a
test can plug in something else.

| You see | The mistake |
|---|---|
| `expected #[port("port.id")] with one port ID, or a constant holding one` | no name, or something that is not one |
| `a port ID must not be empty` | `#[port("")]` |
| `this port is already declared on another field` | two fields with one name |

## transition

On a method inside an `impl` marked `#[component]`. This is an action: the only code that may use
the port, and only with the monitor's leave.

```rust
#[component]
impl<M: Mail> Mailer<M> {
    #[transition(id = "mail.send.v1", port = PORT)]
    pub fn send(&self, to: String) -> Result<String, String> {
        self.mail.send(&to)
    }

    #[transition(id = "mail.preview.v1", port = PORT, kind = "read")]
    pub fn preview(&self, to: String) -> Result<String, String> {
        Ok(format!("a letter for {to}"))
    }
}
```

| Argument | Needed | Default | Meaning |
|---|---|---|---|
| `id` | yes | | the action's name, ending in a version |
| `port` | yes | | the one port it may use |
| `policy` | no | the `id` without its version | the `id` of the [policy](policy-files.md) that governs it |
| `capability` | no | the same | the capability it asks for |
| `from` | in a component with states | | a list of states it may start in: `from = [Ready, Modified]` |
| `to` | in a component with states | | the state it ends in: `to = Modified` |
| `kind` | no | `"change"` | `"read"` says it changes nothing. It then runs in any state, and takes no `from` or `to` |

**The method** must return `Result<Output, Error>`, written out. `Output` and every parameter must
be something serde can write, because they are recorded. `Error` must turn into a
`velocity::PortFailure`, which a `String` does. It may be `async`.

**Callers see** two more parameters first, a monitor and an invocation, and get a receipt:

```rust
#[cfg(test)]
fn send_one(monitor: &mut LocalTransitionMonitor, session: &mut Session) -> String {
    let mailer = Mailer { mail: FakeMail };
    let call = session.invocation(monitor, "send").approved_by("editor");
    match mailer.send(monitor, &call, "ada@example.test".into()) {
        Ok(receipt) => receipt.output,
        Err(error) => error.to_string(),
    }
}
```

| You see | The mistake |
|---|---|
| `unknown #[transition] key; expected one of: id, port, policy, capability, from, to, kind` | a misspelt argument |
| `` #[transition] is missing `id = "..."` ``, or `port`, `from`, `to` | the argument is needed. `from` and `to` are, once the component has `state` |
| `` `id` must not be empty ``, `` `port` is given more than once `` | as it says |
| `this transition ID is already used in this impl block` | two methods with one name |
| `a transition must return Result<Output, Error>` | the method returns something else, or nothing |
| `a transition must return Result<Output, Error>, written with both type arguments` | an alias such as `std::io::Result<()>`. Write both types |
| `` a transition parameter must be a plain `name: Type`, because it is recorded by name as the transition input `` | a pattern such as `(a, b): (String, String)` |
| `` `monitor` and `invocation` are added by #[transition]; rename this parameter `` | your own parameter has one of those names |
| `a const fn cannot be a transition` | as it says |
| ``the trait bound `Instant: serde::Serialize` is not satisfied`` | a parameter or an output that serde cannot write |
| `` `kind` must be "read" or "change" `` | another value |
| `` a read runs in any state and changes none; remove `from` and `to` `` | `kind = "read"` together with states |
| `declare #[component(state = Phase)] on the impl block` | `from` or `to` in a component without states |
| `expected a bare state variant` | `from = ["Ready"]`. Write `from = [Ready]` |
| `expected an array of state variants` | `from = Ready`. Write `from = [Ready]` |
| ``no variant or associated item named `Raedy` found for enum `Phase` `` | a misspelt state |
| `#[transition] must be on a method inside an impl block marked #[velocity::component]` | the `impl` is not marked |

One mistake is found later. A port the component does not have passes `cargo check`, and stops
`cargo build` and `cargo test` once something uses the component:

```text
error[E0080]: evaluation panicked: transition mail.send.v1 uses port mail.uot, which Mailer<M> does not declare with #[port]
```

### Calling by name

With `#[component(call = "json")]` on the `impl`, a caller that has a name and some JSON, such as
a model asking for a tool, can call any transition of the component. It passes the same monitor
and leaves the same trace.

```rust
#[component]
pub struct Desk<M> {
    #[port(PORT)]
    pub mail: M,
}

#[component(call = "json")]
impl<M: Mail> Desk<M> {
    /// Send one letter.
    #[transition(id = "desk.send.v1", port = PORT)]
    pub fn send(
        &self,
        /// Who it goes to.
        to: String,
        copies: Option<u32>,
    ) -> Result<String, String> {
        let sent = self.mail.send(&to)?;
        Ok(format!("{sent}, {} copies", copies.unwrap_or(1)))
    }
}
```

| You get | What it does |
|---|---|
| `Desk::<M>::velocity_signatures()` | each transition's name, its doc comment, a JSON schema of its parameters, and whether it is async or a read |
| `Desk::<M>::velocity_fits(id, &input)` | says whether the JSON fits, and calls nothing |
| `desk.velocity_call(monitor, &call, id, input)` | calls it. The output is JSON |
| `desk.velocity_call_async(...)` | the same, awaited. Made when one of the transitions is `async` |

Only an `Option` parameter may be left out. JSON that does not fit is refused before the monitor
is asked, so nothing is recorded. These came from a component that charges a card:

```text
card.charge.v1 needs `cents`
card.charge.v1 has no `tip`. It takes cents, note
card.charge.v1 cannot read `cents`: invalid type: string "one", expected u64
there is no transition card.chrge.v1
```

Every parameter type must also be one serde can read, and own its data: `String`, not `&str`.

## binding

On the struct, with arguments, and on its `impl` of the port trait, without:

```rust
#[binding(port = PORT, mode = "fake")]
pub struct FakeMail;

#[binding]
impl Mail for FakeMail {
    fn send(&self, to: &str) -> Result<String, String> {
        Ok(format!("queued for {to}"))
    }
}
```

| Argument | Needed | Default | Meaning |
|---|---|---|---|
| `port` | yes | | the port it answers |
| `mode` | yes | | `production`, `fake`, `known-vector`, `replay` or `fault-injecting` |
| `crate_name`, `crate_version` | both or neither | your own package | the crate that does the work, for the record |
| `features` | no | empty | the features it was built with, for the record |
| `dispatch` | no | `static` | `static` or `dynamic` |
| `lifecycle` | no | `transient` | `transient` or `singleton` |
| `thread_safety` | no | `send-sync` | `local`, `send` or `send-sync` |

These are statements about your code. They are shown in traces, in `describe` and in `inspect`,
and a change to one is a change to the composition. None of them changes how the code runs.

The one on the `impl` does more: it shuts the port. A method called from anywhere but a
transition on that port stops the program with a panic that names the port. It also carries the
exemption from the project's clippy rules, so this code may use the file system, the clock and the
network without an `allow` of its own.

| You see | The mistake |
|---|---|
| `` #[binding] is missing `port = "..."` ``, or `mode` | as it says |
| `` `mode` must be one of: production, fake, known-vector, replay, fault-injecting `` | another value, such as `prod` |
| `` `dispatch` must be one of: static, dynamic `` | the same, and so for `lifecycle` and `thread_safety` |
| `` #[binding] needs `crate_name` and `crate_version` together `` | one of the two |
| `` `B` is bound to a port, but the impl of its port trait is not marked `#[binding]` `` | put `#[binding]` on `impl Trait for B` |
| `#[binding] takes no arguments on an impl block; put them on the struct` | as it says |
| `#[binding] goes on a struct, and on the impl block of its port trait` | it is on something else |
| ``the trait bound `B: Binding` is not satisfied`` | the struct is not marked at all |
| `component Mailer requires unknown port mail.out` | the binding names another port than the component does. Found when the tests run |

## state

On an enum of bare names. The monitor keeps the component's state; your code never holds it.

```rust
#[state(initial = Shut, terminal = [Sealed])]
pub enum Flap {
    Shut,
    Open,
    Sealed,
}

#[component]
pub struct Envelope<M> {
    #[port(PORT)]
    pub mail: M,
}

#[component(state = Flap)]
impl<M: Mail> Envelope<M> {
    #[transition(id = "envelope.open.v1", port = PORT, from = [Shut], to = Open)]
    pub fn open(&self) -> Result<(), String> {
        Ok(())
    }

    #[transition(id = "envelope.seal.v1", port = PORT, from = [Shut, Open], to = Sealed)]
    pub fn seal(&self) -> Result<(), String> {
        Ok(())
    }
}
```

| Argument | Needed | Meaning |
|---|---|---|
| `initial` | yes | the state a new component is in |
| `terminal` | no | a list of states that are meant to be the end |

| You see | The mistake |
|---|---|
| `a state enum requires unit variants and no generics` | a variant that holds data, such as `Ready(u8)` |
| `` #[state] is missing `initial = "..."` `` | as it says. Write a bare name, `initial = Shut` |
| ``expected `enum` `` | it is on a struct |

*More: [State](state.md).*

## composition

On the one function that lists the program's parts. It takes no arguments, and the function takes
none either.

```rust
#[velocity::composition]
pub fn composition() -> velocity::CompositionDescriptor {
    velocity::CompositionDescriptor::new("letters", &policies())
        .with::<Mailer<FakeMail>>()
        .with::<Desk<FakeMail>>()
        .with::<Envelope<FakeMail>>()
}
```

**It makes** a test named `velocity_composition`, which fails when the parts do not fit together
and is how `cargo velocity` finds out what they are. The function itself is left as you wrote it.

| You see | The mistake |
|---|---|
| `#[composition] takes no arguments` | as it says |
| `#[composition] goes on a function with no parameters that returns the composition` | the function has a parameter |
| `only one function in a package may be marked #[velocity::composition]` | there are two. Mark the one that tests use, not the production one |

## test

On a test function. Ask for a monitor, a session or both, in any order, by writing the parameter.

```rust
#[velocity::test(composition = composition(), policies = policies())]
fn a_letter_goes_out(monitor: &mut LocalTransitionMonitor, session: &mut Session) {
    assert_eq!(send_one(monitor, session), "queued for ada@example.test");
}
```

| Argument | Needed | Default |
|---|---|---|
| `composition` | no | `crate::composition::composition()` |
| `policies` | no | `velocity::policies!()` |

In a project made by `cargo velocity new` the defaults are right, and `#[velocity::test]` is all
you write. Each test has a fresh monitor, so no budget or state carries over.

An `async` test keeps its runtime's own attribute, below this one: `#[velocity::test]`, then
`#[tokio::test]`.

| You see | The mistake |
|---|---|
| ``#[velocity::test] hands over a `LocalTransitionMonitor` and a `Session`; build anything else in the test`` | a parameter of another type |
| `this is handed over once` | two parameters of one type |
| `an async test needs its runtime's test attribute below #[velocity::test], for example #[tokio::test]` | as it says |
| `valid composition and policies: ...`, as a panic | the program's parts do not fit. The rest of the line says which |

## fake

On a port trait. It makes `Fake<Trait>`, which answers each method with a closure the test gives.

```rust
#[velocity::fake(port = "clock.now")]
pub trait Clock {
    fn now(&self) -> Result<u64, String>;
}

#[test]
fn a_fake_answers_from_a_closure() {
    let clock = FakeClock::new().on_now(|| Ok(42));
    let now = velocity::outside_monitor("clock.now", || clock.now());
    assert_eq!(now, Ok(42));
}
```

| Argument | Needed | Default | Meaning |
|---|---|---|---|
| `port` | yes | | the port it answers |
| `name` | no | `Fake<Trait>` | the struct's name |
| `mode` | no | `fake` | the binding's mode |

For an `async` method the closure returns a boxed future: `|_| Box::pin(async { Ok(()) })`. Use it
in tests that stay on one thread. A method you gave no answer for returns an error, or panics
where it cannot:

```text
FakePay::charge was called but no answer was set; give it one with on_charge
```

## replay

On a port trait. It makes `Replay<Trait>`, which expects the calls you wrote down, in that order,
with those arguments, and refuses any other.

```rust
#[velocity::replay(port = "work.files")]
pub trait Files {
    fn save(&self, text: &str) -> Result<u64, String>;
}

#[test]
fn a_replay_keeps_to_its_script() {
    let files = ReplayFiles::new().on_save("hello", Ok(5));
    let saved = velocity::outside_monitor("work.files", || files.save("hello"));
    assert_eq!(saved, Ok(5));
    assert_eq!(files.remaining(), 0);
}
```

| Argument | Needed | Default | Meaning |
|---|---|---|---|
| `port` | yes | | the port it answers |
| `name` | no | `Replay<Trait>` | the struct's name |

Mark a parameter that cannot be compared with `#[replay(skip)]`. `remaining()` says how many
expected calls never came. A call off the script fails with both:

```text
replay diverged: recorded save {"text":"a"}, but save {"text":"b"} was asked
```

Both makers refuse what they cannot write for you:

| You see | The mistake |
|---|---|
| `#[fake] cannot generate a binding for a generic trait; write this one by hand` | the trait has a type parameter |
| `#[fake] cannot answer a method with generic parameters; write this binding by hand` | a method has one |
| ``#[fake] needs every required method to take `self` `` | a method without `&self` |
| ``expected `trait` `` | it is on a struct |

The texts for `#[replay]` are close to these. Methods with a body of their own are left as they are, and
need no answer. *More: [Test it](test-it.md).*

## policies!

`velocity::policies!()` reads every policy file in `velocity/policies/` of the package while it
compiles, and gives the list a composition and a monitor need:

```rust
pub fn policies() -> Vec<velocity::Policy> {
    velocity::policies!()
}
```

`velocity::policies!("rules")` reads another directory, from the package's own. One that is not
there stops the build: `policies! cannot read .../rules: No such file or directory (os error 2)`. A file
that is no valid policy stops it too, with the file's name and [what is wrong](policy-files.md#when-the-file-is-wrong).

Cargo does not notice a file added to the directory or taken from it. A project made with
`cargo velocity new` has a `build.rs` that tells it. In another project, write one:

```rust
fn main() {
    println!("cargo:rerun-if-changed=velocity/policies");
}
```

*More: [Pieces](pieces.md), [Policy files](policy-files.md), and the messages of a running
program in [Refusals](refusals.md).*
