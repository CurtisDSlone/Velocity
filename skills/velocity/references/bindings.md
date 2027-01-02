# Ports, bindings and compositions

Programs that show all of this: [notes.rs](../examples/src/notes.rs) and [composition.rs](../examples/src/composition.rs).

## Using a cargo crate

Velocity has no packages of its own. A capability from the ecosystem (an HTTP client, a database driver, a signing library) is an ordinary cargo dependency, and the application binds it to a port it owns:

```rust
pub const PORT: &str = "tools.web";

pub trait Web {
    fn get(&self, url: &str) -> Result<String, String>;
}

#[binding(port = PORT, mode = "production", crate_name = "ureq", crate_version = "2")]
pub struct UreqWeb;

#[binding]
impl Web for UreqWeb {
    fn get(&self, url: &str) -> Result<String, String> { /* call ureq */ }
}
```

`#[binding]` goes in both places: with arguments on the struct, and bare on the impl of the port trait. On the impl it makes each method refuse to run outside a transition on that port. Leaving it off the impl is a compile error that says where to put it. An implementation with no port trait marks its inherent impl block instead.

`#[binding]` also exempts what it marks from `clippy.toml`'s lists of forbidden calls, so the real call to a crate or the file system goes there with no `allow`. A helper function the binding calls is not marked: give it its own `#[allow(clippy::disallowed_methods)]`, which `check` accepts on a function a binding calls. Write such a helper as a free function at the top level of the binding's file and call it by name, `read(path)`. `check` does not follow a binding to a method of another struct, or to a function handed on as a value (`path.map(read)`: write a `match` that calls it), and fails both. A private struct may not carry an `allow` either: to keep an open file, hold `std::os::fd::OwnedFd` or `Box<dyn Read>`, and turn it into the `File` in a free function.

- Keep the port trait narrow: only what this application needs from the crate, in its own types. Components depend on the trait, never on the crate.
- `crate_name` and `crate_version` record which crate the binding selects, so a receipt and the composition show it.
- Write a replay or fake binding for the same port beside it, and use that in tests. Nothing in a test should reach the real crate.
- Put the limits the crate does not give you in the production binding: timeouts, size caps, allowed schemes. Say in the return type when an answer was cut short, so code cannot mistake a partial answer for a whole one.
- Use the crate in the binding and nowhere else, its types included, and `check` lists it under `crates.only_in_bindings` and asks nothing. Named anywhere else it is `unclassified` until a person accepts an `[[effect_free]]` entry for it, which is right only for a crate that has no effects.
- When the crate reaches the outside world, add the functions that open it to `clippy.toml`, so a use outside the binding fails the `lint` check. List whole paths, since clippy matches no wildcards: for `ureq` 2 that is `ureq::get`, `ureq::post`, `ureq::request`, `ureq::agent`, `ureq::Agent::new` and `ureq::AgentBuilder::new`, each as `{ path = "...", reason = "..." }`.
- `add component` generates the port trait, a fake and the component in one file. Replace the generated `call` method with the real one and add the production binding there.

## A replay or fake binding from the port trait

Do not write one by hand.

```rust
#[velocity::replay(port = PORT)]
pub trait Web {
    fn get(&self, url: &str) -> Result<String, String>;
}

let web = ReplayWeb::new()
    .on_get("https://a.test/", Ok("first".into()))
    .on_get("https://b.test/", Err("refused".into()));
```

The attribute leaves the trait as written and generates `Replay<Trait>`, a binding in `replay` mode with one `on_<method>` per port method. Each call to `on_<method>` records the next expected call: its arguments and the answer to hand back. A call that is not the next one recorded is a divergence: a method returning `Result<_, E>` returns `Err` (so `E: From<String>`), any other method panics. `remaining()` says how many recorded calls were never asked for.

- Arguments are compared as JSON, so they must be serializable. Mark one that is not, or that a test should not pin, with `#[replay(skip)]` on the parameter.
- An answer must be `Send + 'static`. `async fn` methods work.
- It records values only. For a binding that must do something while it answers, such as push pieces of a stream to a channel or wait to be cancelled, use `#[velocity::fake]`.
- It does not cover a generic trait or a method with type parameters.

`#[velocity::fake(port = PORT)]` generates `Fake<Trait>` instead, with one `on_<method>` per port method taking a closure with the method's own parameters:

```rust
let station = FakeStation::new()
    .on_reading(|place| if place == "oslo" { Ok(4) } else { Err("unknown place".into()) })
    .on_forecast(|place, days| Box::pin(async move { Ok(format!("{place}: {} days", days.len())) }));
```

- A closure may keep state between calls. For an `async` method it returns `Box::pin(async move { ... })`, and that future may await and borrow the arguments.
- A method with no answer set returns `Err` naming it (or panics when it cannot return one).
- `name = "..."` names the struct and `mode = "..."` sets another binding mode. The closures are not `Send`, so it is for single-threaded tests.

Use a replay when a test should pin the exact calls in order, and a fake when the answer depends on the arguments or must act while it answers.

## A component from another Velocity package

The component, its port and its fake come as Rust code. Its policy and its tests do not:

1. Depend on the package, which needs a library target that holds the component and the composition (`pub mod composition; pub mod greeter;` in `src/lib.rs`, and `use lender::{composition, greeter};` in `main.rs`). Both must take `velocity` from the same source, or the component does not implement `velocity::Component`.
2. Add `.with::<lender::greeter::Greeter<lender::greeter::FakeGreeterPort>>()` to `composition()`.
3. Put a policy file for each of its transitions in this application's own `velocity/policies/`. To share the package's file instead takes two settings, `[[policies]]` in `Velocity.toml` for `check` and the package's `policies()` joined to this application's for the program, and then each `#[velocity::test]` needs `policies = crate::composition::policies()`. Never both: two policies for one transition stop the program.
4. Add a `[[tests]]` entry with `package = "lender"` and a `transition` and `binding` of that component. Its tests then run as part of this check and count as evidence. They run under the package's own policy, so test here what this application's policy refuses. A package from git or a registry cannot be run this way: write a test that calls the transition.

## Production and replay compositions

A component is generic over its port, so the same component runs with a fake, a replay or a production binding. The composition names which binding is in use. The monitor records the one that ran, and does not refuse one the composition does not name: build the component with another and that one runs, and the trace and the receipt name it. So build the composition and the components from the same place.

- A composition is `CompositionDescriptor::new("app", &policies())` followed by one `.with::<Component<Binding>>()` per component. The type says which binding the port uses: `.with::<Mailer<FakeMail>>()` in the replay composition, `.with::<Mailer<SmtpMail>>()` in the production one. Nothing else is written: no port descriptor, no binding descriptor, no policy hash.
- When two compositions list the same components, write the list once as a function generic over the bindings, as `parts` does in [composition.rs](../examples/src/composition.rs).
- A component whose port field is not one of its type parameters (a concrete type or a `dyn` trait object) cannot be named this way. Add it with `.with_parts(Component::velocity_component(), vec![Binding::velocity_binding("ComponentId")])`.
- The composition records a hash of the policies. Once a person has accepted a composition, a changed policy file is reported as a composition change, like a changed binding.
- The composition `check` tracks is the one built by the function marked `#[velocity::composition]`, and it uses the fake or replay bindings. Mark exactly one function per package: no parameters, returning the `CompositionDescriptor`. `Velocity.toml` names the package with `[composition] package = "..."`. The attribute adds a test named `velocity_composition` that fails when the composition is not valid and hands it to `check`, so `check` builds only the test binary. While the files that binary was built from are unchanged, `check` reuses the composition it read last time and builds nothing.
- An older project may give `[composition] command = [...]`, a command that prints the composition. It still works, but `check` then builds twice, once for the command and once for the tests, and runs the command on every check. Move it to `#[velocity::composition]` and `package` when asked to speed the check up; the composition's ID does not change. `package` and `command` together are an error.
- The command that does real work builds the production composition, makes its own monitor from it, and constructs each component with the production binding. A scaffolded `main.rs` starts on the test composition with the fake; when a production binding exists, add a `production()` function beside `composition()` and build `main`'s monitor from it, as [main.rs](../examples/src/main.rs) does. From then on nothing outside tests calls `composition()`, so it takes `#[allow(dead_code)]`. That is the one `allow` this skill asks for; it switches off no rule about effects.

A pass does not check the production bindings. A replay can pass every test while the real one is wrong, so say so when you have changed a production binding and nothing has exercised it.
