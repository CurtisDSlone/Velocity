# Pieces

A Velocity program is ordinary Rust with five kinds of piece in it: ports, bindings,
components, transitions and a composition. This page builds one small program from all five, says
why each is there, and shows how the same code runs with a fake in a test and with the real
thing in production. After it you can read any Velocity program and say where its effects are.

The program sends a letter. Each block below is part of a file, and
[the end of the page](#run-it-yourself) has the rest, so you can run it.

## Port: what you need from outside

A **port** is a trait for one thing the program needs from the outside world. It says what you
want in your own words, not how it is done:

```rust
//! `Mailer`: one governed action, `mail.send.v1`.

use std::path::PathBuf;
use velocity::{binding, component};

pub const PORT: &str = "mail.out";
pub const SEND: &str = "mail.send.v1";

/// The port: what this program needs from the outside world.
pub trait Mail {
    fn send(&self, to: &str, text: &str) -> Result<String, String>;
}
```

A port and a transition each have a name that appears in policies and records. Each name is a
constant, so a misspelt one does not compile. The `.v1` at the end belongs to the transition's
name: when an action comes to mean something else, it becomes `mail.send.v2`.

Keep a port narrow. `send(to, text)` can be faked in one line and read in a record. A port that
hands out a whole mail library can do neither.

## Component: who may use it

A **component** is a struct that holds ports. Its **transitions** are the methods that use them:

```rust
/// The component: it holds something that can send mail, whatever that is.
#[component]
pub struct Mailer<M> {
    #[port(PORT)]
    pub mail: M,
}

#[component]
impl<M: Mail> Mailer<M> {
    /// The transition: the only code that may call the port.
    #[transition(id = SEND, port = PORT)]
    pub fn send(&self, to: String, text: String) -> Result<String, String> {
        self.mail.send(&to, &text)
    }
}
```

`M` is a type the component does not choose. It says only "whatever I am given can send mail".
That is how the outside world is swapped later without touching this code.

The method you wrote is not quite the one callers get. `#[transition]` wraps it:

![A cut through the method callers get: note the input, ask the monitor, run your body, record it and return a receipt](art/pieces-woven.svg)
*Your body is step 3. It cannot be reached without step 2, because there is no other way in.*

So a caller passes two more arguments: the [monitor](monitor.md), and an **invocation**, which is
what one call carries with it, such as its approval. A session makes the invocation. Instead of the
bare output the caller gets a **receipt**, which holds the output and where the call is in the
record:

```rust
let call = session.invocation(monitor, "send").approved_by("editor");
let receipt = mailer
    .send(monitor, &call, "ada@example.test".into(), "Hello".into())
    .expect("allowed");
assert_eq!(receipt.output, "queued for ada@example.test");
```

Put in a transition only what touches the outside. Working out the text of the letter,
checking an address and choosing a template are plain functions and need none of this.

## Binding: what is really there

A **binding** is an implementation of a port. There are at least two, a real one and one for
tests:

```rust
/// The binding the program uses: each letter becomes a file in a folder.
#[binding(port = PORT, mode = "production")]
pub struct FolderMail {
    pub folder: PathBuf,
}

#[binding]
impl Mail for FolderMail {
    fn send(&self, to: &str, text: &str) -> Result<String, String> {
        std::fs::create_dir_all(&self.folder).map_err(|e| e.to_string())?;
        let file = self.folder.join(format!("{to}.txt"));
        std::fs::write(file, text).map_err(|e| e.to_string())?;
        Ok(format!("written for {to}"))
    }
}

/// The binding the tests use: it touches nothing.
#[binding(port = PORT, mode = "fake")]
pub struct FakeMail;

#[binding]
impl Mail for FakeMail {
    fn send(&self, to: &str, _text: &str) -> Result<String, String> {
        Ok(format!("queued for {to}"))
    }
}
```

`#[binding]` appears twice for each. On the struct it records which port this is for and what
kind of binding it is. On the `impl` it puts a check in front of every method, so the method
panics unless the monitor is running a transition on that port.

A binding is the one place where `std::fs`, a network client or any other crate belongs.
Velocity ships no bindings of its own: [Use a crate](use-a-crate.md) shows how to wrap one.
You do not have to write the fakes either, see [Test it](test-it.md).

## Composition: what is plugged into what

The **composition** lists the components and the binding each one uses. It is the whole
application on one screen:

```rust
//! Which components the application has, and which binding each port uses.

use crate::mailer::{FakeMail, FolderMail, Mailer};
use velocity::{CompositionDescriptor, Policy};

/// What the tests run against, and what `cargo velocity check` follows.
#[velocity::composition]
#[allow(dead_code)]
pub fn composition() -> CompositionDescriptor {
    CompositionDescriptor::new("mailroom", &policies()).with::<Mailer<FakeMail>>()
}

/// What the program runs with.
pub fn production() -> CompositionDescriptor {
    CompositionDescriptor::new("mailroom", &policies()).with::<Mailer<FolderMail>>()
}

/// Every policy file in `velocity/policies/`.
pub fn policies() -> Vec<Policy> {
    velocity::policies!()
}
```

`Mailer<FakeMail>` names a component and its binding in one type, so that line is all the wiring
there is. The monitor is built from a composition and refuses what is not in it. Because a
composition is plain data, a tool can read it too. This is part of what
`cargo velocity describe component Mailer` prints:

```text
...
      "implementation": "FakeMail",
      "lifecycle": "Transient",
      "mode": "Fake",
      "port": "mail.out",
...
```

It also holds a hash of every policy and the [rules between components](rules-between-components.md),
so a change to any of them shows up as a change to the composition.

## One component, several bindings

![The component Mailer has a socket, the port. Three bindings are plugs that fit it and a fourth, made for another port, does not](art/pieces-socket.svg)
*The component is the same in a test and in production. Only the plug changes, and the
composition says which one is in.*

This is **dependency injection**: a piece is given what it needs instead of fetching it. In
Velocity the type parameter does the work, when the program is compiled. There is no container
and no registry to ask at run time.

It buys a test that runs all your own code. In the test only the last step is different, so the
transition, the policy and the record are the ones production uses. What the test does not run
is `FolderMail`. A pass says nothing about it, which is why
[Go to production](go-to-production.md) has you try it separately.

> **Warning:** The monitor knows the binding from the composition, not from the value you hand
> it. Give `Mailer { mail: FolderMail { .. } }` to a monitor built from `composition()` and the
> letter is written to disk while the record says `[FakeMail Fake]`. The compiler does not
> notice, because both are valid on their own.

Where a program builds its monitor by hand, one generic function rules that mistake out, since
`M` is the same type in both places:

```rust
/// The monitor and the component, made for the same binding.
fn start<M: mailer::Mail + velocity::Binding>(
    mail: M,
) -> (LocalTransitionMonitor, mailer::Mailer<M>) {
    let wired = velocity::CompositionDescriptor::new("mailroom", &composition::policies())
        .with::<mailer::Mailer<M>>();
    let monitor = LocalTransitionMonitor::new(&wired, composition::policies())
        .expect("valid composition and policies");
    (monitor, mailer::Mailer { mail })
}
```

## What the compiler holds you to

Many wiring mistakes do not get as far as a test:

| Mistake | What you see |
|---|---|
| a binding whose `impl` is not marked | an error that ends: the impl of its port trait is not marked `#[binding]` |
| a binding plugged into another port | the trait bound `FakeLetters: mailer::Mail` is not satisfied |
| a transition on a port the component does not hold | `transition SEND uses port mail.owt, which Mailer<M> does not declare with #[port]`. It comes from `cargo build` and `cargo test`, not from `cargo check` |
| a policy for a component nobody added | `policy mail.send governs mail.send.v1, which no component declares`, from `cargo velocity check` |

The reverse of the last one, a transition with no policy, fails the check too. What no tool
knows is an effect made with no port at all. [Checking](checking.md#what-a-pass-does-not-show)
says how much of that is caught.

## Run it yourself

1. Create a project and remove the example in it:

   ```sh
   cargo velocity new mailroom
   cd mailroom
   rm src/greeter.rs velocity/policies/greeting.send.yaml
   ```

2. Put the blocks for the port, the component and the bindings in `src/mailer.rs`, and the
   composition in `src/composition.rs`. Add a test at the end of `src/mailer.rs`:

   ```rust
   #[cfg(test)]
   mod tests {
       use super::*;
       use velocity::{LocalTransitionMonitor, Session};

       #[velocity::test]
       fn a_letter_is_sent(monitor: &mut LocalTransitionMonitor, session: &mut Session) {
           let mailer = Mailer { mail: FakeMail };
           let call = session.invocation(monitor, "send").approved_by("editor");
           let receipt = mailer
               .send(monitor, &call, "ada@example.test".into(), "Hello".into())
               .expect("allowed");
           assert_eq!(receipt.output, "queued for ada@example.test");
       }
   }
   ```

3. Write the policy, `velocity/policies/mail.send.yaml`:

   ```yaml
   version: v1
   policies:
     - transition: mail.send.v1
       requires:
         approvals: [editor]
   ```

4. In `Velocity.toml`, name what the tests cover:

   ```toml
   [[tests]]
   id = "mailroom"
   transition = "mail.send.v1"
   binding = "Mailer.mail.out"
   package = "mailroom"
   ```

5. In `src/main.rs`, keep the `#![cfg_attr(..)]` block at the top and replace the rest:

   ```rust
   mod composition;
   mod mailer;

   use velocity::{LocalTransitionMonitor, Session};

   fn main() {
       let mut monitor =
           LocalTransitionMonitor::new(&composition::production(), composition::policies())
               .expect("valid composition and policies");
       let mut session = Session::new("run", "mailroom@0.1.0");
       let mailer = mailer::Mailer {
           mail: mailer::FolderMail {
               folder: "outbox".into(),
           },
       };

       // Here a real program asks a person. This one takes a word on the command line.
       let mut call = session.invocation(&monitor, "send");
       if let Some(role) = std::env::args().nth(1) {
           call = call.approved_by(role);
       }
       match mailer.send(
           &mut monitor,
           &call,
           "ada@example.test".into(),
           "Hello".into(),
       ) {
           Ok(receipt) => println!("{}", receipt.output),
           Err(error) => println!("{error}"),
       }
   }
   ```

6. Check it, then run it without an approval and with one:

   ```sh
   cargo velocity check
   cargo run -q
   cargo run -q -- editor
   ```

   The check ends with `verification=passed`. The two runs print:

   ```text
   transition denied: Approval
   written for ada@example.test
   ```

   The second one leaves `outbox/ada@example.test.txt`.

*More: every argument these attributes take is in [Attributes](attributes.md). Next, what a
policy can say: [Policies](policies.md).*
