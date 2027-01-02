# Your first program

You will build a program that posts notices to a board, where only an editor may post and only
two notices fit in a run. By the end it writes a real file, its rules are in a file a person can
read, and it has a record of each thing it did and each thing it refused.

Every command below was run in the order given, and the output is what it printed.

![The notices program: a dry run and a real run take the same path through the monitor and the policy, and differ only in the binding at the end](art/notices.svg)
*The finished program. Both runs meet the same rules; only the last step differs.*

You need the project from [Install and create a project](install.md): a directory `notices` in
which `cargo velocity check` passes.

## The words you need

| Word | Means | Here |
|---|---|---|
| transition | one thing the program does to the outside world, by name | `notice.post.v1` |
| port | a trait for what the program needs from outside | `Notices` |
| binding | code that implements a port: a real one, or a fake for tests | `FileNotices`, `FakeNotices` |
| component | a struct that holds ports. Its transitions are the only code that calls them | `Notifier` |
| policy | a YAML file with the rules for a transition | `notice.post` |
| composition | the list of components, and the binding each one uses | `composition()` |
| monitor | what every transition passes through. It applies the rules and writes the record | built in `main` and in each test |

Everything else, such as calculations, parsing and data types, is ordinary Rust and needs none
of this. [The pieces](pieces.md) explains how these fit together.

## 1. Ask for the skeleton

```sh
cargo velocity add component Notifier --port=notice.out --transition=notice.post.v1 \
  --capability=notice.post --approval=editor --limit=2
```

```text
created ./src/notifier.rs
created ./velocity/policies/notice.post.yaml
next: add `mod notifier;` beside the other `mod` lines in src/main.rs
next: add `.with::<crate::notifier::Notifier<crate::notifier::FakeNotifierPort>>()` to the chain in `composition()` in src/composition.rs
...
```

It writes two files, edits nothing, and prints what is left for you. Look at the policy first:

```yaml
version: v1
policies:
  - transition: notice.post.v1
    requires:
      approvals: [editor]
    budgets:
      requests:
        limit: 2
        window: run
```

`--approval=editor` and `--limit=2` ended up here and not in the code. Someone can review who
may post, and how often, without reading Rust.

The other file, `src/notifier.rs`, is a working placeholder. The next three steps replace it.

## 2. Say what you need from outside

The program needs one thing from the world: somewhere to put a notice. That is a **port**, a
trait in your own words. Beside it goes a **fake**, a board that touches nothing, so that tests
can run anywhere.

Replace everything in `src/notifier.rs` with this:

<!-- file: src/notifier.rs -->
```rust
//! `Notifier`: posts a notice to the board, `notice.post.v1`.

// Nothing but the tests uses this yet. Step 6 removes the line.
#![allow(dead_code)]

use velocity::{binding, component};

pub const PORT: &str = "notice.out";
pub const NOTICE_POST: &str = "notice.post.v1";

/// Where notices go. Only what this program needs, in its own words.
pub trait Notices {
    /// Adds one notice and returns how many there are now.
    fn post(&self, text: &str) -> Result<usize, String>;
}

/// A board that touches nothing, for tests and a dry run.
#[binding(port = PORT, mode = "fake")]
pub struct FakeNotices;

#[binding]
impl Notices for FakeNotices {
    fn post(&self, _text: &str) -> Result<usize, String> {
        Ok(1)
    }
}
```

`#[binding]` does more than label the code. It shuts the port: a call to `post` that did not
come through a transition stops the program with a message naming the port.

## 3. Write the transition

Add the **component** at the end of the same file. This is where your decisions live: what
counts as a notice, and what to do about one that does not.

<!-- append: src/notifier.rs -->
```rust
#[component(id = "Notifier")]
pub struct Notifier<N> {
    #[port(PORT)]
    pub notices: N,
}

#[component]
impl<N: Notices> Notifier<N> {
    /// Posts one notice. An empty one, or one of several lines, is refused.
    #[transition(id = NOTICE_POST, port = PORT)]
    pub fn notice_post(&self, text: String) -> Result<usize, String> {
        if text.trim().is_empty() || text.contains('\n') {
            return Err("malformed: a notice is one line of text".into());
        }
        self.notices.post(&text)
    }
}
```

`Notifier` is generic over its port, so the same code runs with the fake and with the real
board. Nothing in it mentions editors or limits. Those are the policy's business.

## 4. Test what it does and what it refuses

Add the tests at the end of the file:

<!-- append: src/notifier.rs -->
```rust
#[cfg(test)]
mod tests {
    use super::*;
    use velocity::{Denial, LocalTransitionMonitor, Session, TransitionError};

    #[velocity::test]
    fn an_editor_posts_a_notice(monitor: &mut LocalTransitionMonitor, session: &mut Session) {
        let notifier = Notifier { notices: FakeNotices };
        let call = session.invocation(monitor, "post").approved_by("editor");
        let receipt = notifier
            .notice_post(monitor, &call, "Lunch is at noon".into())
            .expect("an editor may post");
        assert_eq!(receipt.output, 1);
    }

    #[velocity::test]
    fn nobody_else_does(monitor: &mut LocalTransitionMonitor, session: &mut Session) {
        let notifier = Notifier { notices: FakeNotices };
        let call = session.invocation(monitor, "post");
        let refused = notifier.notice_post(monitor, &call, "Free lunch".into());
        assert!(matches!(
            refused,
            Err(TransitionError::Denied { reason: Denial::Approval, .. })
        ));
    }

    #[velocity::test]
    fn an_empty_notice_is_rejected(monitor: &mut LocalTransitionMonitor, session: &mut Session) {
        let notifier = Notifier { notices: FakeNotices };
        let call = session.invocation(monitor, "post").approved_by("editor");
        assert!(notifier.notice_post(monitor, &call, " ".into()).is_err());
    }
}
```

Three things to notice:

- **You wrote `notice_post(&self, text)`, and the tests call it with a monitor and a call
  first.** `#[component]` adds those two. There is no way to run the transition without them.
- **The approval comes with the call.** `approved_by("editor")` says that an editor approved.
  Your program decides when that is true; the policy decides whether it is needed.
- **The answer is a receipt.** What your method returned is in `receipt.output`.

## 5. Connect it and check

Two lines are left from step 1. Until they are there, the check stops with `policy notice.post
governs notice.post.v1, which no component declares`. In `src/main.rs`, under `mod greeter;`:

<!-- after: src/main.rs :: mod greeter; -->
```rust
mod notifier;
```

In `src/composition.rs`, at the end of the chain in `composition()`:

<!-- after: src/composition.rs ::         .with::<crate::greeter::Greeter<crate::greeter::FakeGreeterPort>>() -->
```rust
        .with::<crate::notifier::Notifier<crate::notifier::FakeNotices>>()
```

Also name the new transition in `Velocity.toml`, in place of the sample's. These two lines say
what the group of tests is about, and the check stops if they name something that does not
exist:

<!-- velocity-toml -->
```toml
transition = "notice.post.v1"
binding = "Notifier.notice.out"
```

Then format and check:

```sh
cargo fmt
cargo velocity check
```

```text
...
check lint: passed
Greeter needs greeting.out
Notifier needs notice.out
verification=passed review=available
composition changed, not accepted yet:
  Notifier is new and needs notice.out
ran=1 reused=0 failed=0
next: continue
...
```

The check says what each component [needs](pieces.md), and what is new about that since the last one.
`ran=1` counts groups of tests, not tests; the `...` above it holds each test by name. Now look
at what the monitor wrote down while they ran:

```sh
cargo velocity show .velocity-store notices
```

```text
...
== monitor.notifier.tests.an_editor_posts_a_notice (not approved) 0b41b91736fd5c53...
#1 notice.post.v1 on Notifier.notice.out [FakeNotices Fake] capability=notice.post approval=editor -> applied
    in  {"text":"Lunch is at noon"}
    out 1
== monitor.notifier.tests.an_empty_notice_is_rejected (not approved) dfe9488b8e2ec29a...
#1 notice.post.v1 on Notifier.notice.out [FakeNotices Fake] capability=notice.post approval=editor -> rejected: malformed: a notice is one line of text
    in  {"text":" "}
== monitor.notifier.tests.nobody_else_does (not approved) 17686a09ad21ae20...
#1 notice.post.v1 on Notifier.notice.out [FakeNotices Fake] capability=notice.post approval=none -> denied: Approval
    in  {"text":"Free lunch"}
```

(The long ids are cut here, and the traces of the sample `Greeter` above these are left out.)

Each test left a **trace**: what was asked, with which approval, and how it ended. "Not
approved" means that no person has accepted this trace yet, which comes on the next page. A call
ends in one of four ways:

| Ends as | Means |
|---|---|
| applied | it ran and returned `Ok` |
| rejected | it ran and returned `Err` |
| denied | a rule refused it. Your method never ran |
| unknown | it was cut off, and nobody can say whether it took effect |

`rejected` is your code speaking and `denied` is the policy. Nothing in `src/notifier.rs`
refused the free lunch.

## 6. Do the real work

The rules hold and nothing real has happened yet. Three edits change that.

**A real board.** In `src/notifier.rs`, delete `#![allow(dead_code)]` and the comment above it,
and add a second binding above `#[component(id = "Notifier")]`:

<!-- before: src/notifier.rs :: #[component(id = "Notifier")] -->
```rust
/// The board as a file, one notice on a line.
#[binding(port = PORT, mode = "production")]
pub struct FileNotices {
    pub path: std::path::PathBuf,
}

#[binding]
impl Notices for FileNotices {
    fn post(&self, text: &str) -> Result<usize, String> {
        use std::io::Write;
        let failed = |error: std::io::Error| error.to_string();
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .map_err(failed)?;
        writeln!(file, "{text}").map_err(failed)?;
        let board = std::fs::read_to_string(&self.path).map_err(failed)?;
        Ok(board.lines().count())
    }
}
```

This is the only place in the program that may touch a file, and it decides nothing. Keep real
bindings that thin: what the component decides is tested, and what a binding decides is not.

**A second composition.** The sample `Greeter` has done its job, so leave it out. Replace all of
`src/composition.rs`:

<!-- file: src/composition.rs -->
```rust
//! The composition root: which components and bindings make up the app, and its policies.

use crate::notifier::{FakeNotices, FileNotices, Notifier};
use velocity::{CompositionDescriptor, Policy};

/// What tests and a dry run use. This is the one `cargo velocity check` tracks.
#[velocity::composition]
pub fn composition() -> CompositionDescriptor {
    CompositionDescriptor::new("notices", &policies()).with::<Notifier<FakeNotices>>()
}

/// What the program runs with.
pub fn production() -> CompositionDescriptor {
    CompositionDescriptor::new("notices", &policies()).with::<Notifier<FileNotices>>()
}

/// Every policy file in `velocity/policies/`.
pub fn policies() -> Vec<Policy> {
    velocity::policies!()
}
```

The record names the binding that ran. The monitor does not refuse one that the composition does
not name, so choose both in one place, as the program below does.

**The program.** In `src/main.rs`, keep the `cfg_attr` at the top and replace everything from
`mod composition;` down. Each argument is one notice:

<!-- tail: src/main.rs -->
```rust
mod composition;
mod notifier;

use notifier::{FakeNotices, FileNotices, Notices, Notifier};
use velocity::{CompositionDescriptor, LocalTransitionMonitor, Session};

/// Posts each text through one monitor, and returns how many were not posted.
fn post<N: Notices>(
    composition: CompositionDescriptor,
    notices: N,
    texts: &[String],
) -> Result<usize, String> {
    let mut monitor = LocalTransitionMonitor::new(&composition, composition::policies())?;
    let mut session = Session::new("run", "notices@0.1.0");
    let notifier = Notifier { notices };
    let mut refused = 0;
    for text in texts {
        // Whoever runs this program is the editor. A real one would find out who is asking.
        let call = session.invocation(&monitor, "notice").approved_by("editor");
        match notifier.notice_post(&mut monitor, &call, text.clone()) {
            Ok(receipt) => println!("posted {text:?}. On the board: {}", receipt.output),
            Err(error) => {
                refused += 1;
                println!("not posted {text:?}: {error}");
            }
        }
    }
    Ok(refused)
}

fn main() {
    let mut texts: Vec<String> = std::env::args().skip(1).collect();
    let dry = texts.first().is_some_and(|word| word == "--dry-run");
    let refused = if dry {
        texts.remove(0);
        post(composition::composition(), FakeNotices, &texts)
    } else {
        let board = FileNotices { path: "board.txt".into() };
        post(composition::production(), board, &texts)
    };
    match refused {
        Ok(0) => {}
        Ok(_) => std::process::exit(1),
        Err(error) => {
            eprintln!("notices: {error}");
            std::process::exit(2);
        }
    }
}
```

Remove the sample's files, and check again:

```sh
rm src/greeter.rs velocity/policies/greeting.send.yaml
cargo fmt
cargo velocity check
```

Now run it. The dry run first:

```sh
cargo run -q -- --dry-run "Lunch is at noon"
cargo run -q -- "Lunch is at noon" "Bring a chair" "And a hat"
cat board.txt
```

```text
posted "Lunch is at noon". On the board: 1
posted "Lunch is at noon". On the board: 1
posted "Bring a chair". On the board: 2
not posted "And a hat": transition denied: Budget
Lunch is at noon
Bring a chair
```

The first line is the dry run, which wrote nothing.

The third notice was refused while the program did real work, by the same monitor and the same
`limit: 2` that hold in a test. The refusal is an error your program handles like any other.

> **Note:** The limit counts for as long as this monitor lives, which here is one run. Run the
> program again and it starts from zero. A program that must remember keeps its record in a
> directory; see [Go to production](go-to-production.md#2-give-it-a-ledger).

## What you have now

![The file src/notifier.rs with its five parts marked, and who uses each: tests, the real run, the check](art/notifier-file.svg)
*`src/notifier.rs`, part by part. Decisions are in the middle, where every test passes through.*

- `velocity/policies/notice.post.yaml`: who may post and how often.
- `src/notifier.rs`: the port, its two bindings, the component and its tests.
- `src/composition.rs`: which binding goes with a test and which with a real run.
- `.velocity-store/`: the results and the traces.

**What is not shown: that `FileNotices` works.** No test ran it. The traces prove what the
program decides, with the fake in place; the file on your disk is the first evidence about the
real board. [Use a crate from cargo](use-a-crate.md) covers testing a real binding.

## Keep it in Git

The next pages change this program, each in its own direction. Commit it, so that you can come
back to it:

```sh
echo board.txt >> .gitignore
git init
git add .
git commit -m "The notices program"
```

Where a page asks for a branch, `git switch -c <name>` makes one and `git switch -` comes back. The
first check after a switch compares with the branch you left, so it may name differences that are
only that.

Do not copy the directory instead. The store in it belongs to the `Velocity.toml` it was made
with, and a check in the copy stops with `use a separate development store for each
Velocity.toml`.

Next, [change the program and see what the check makes of it](change-and-accept.md).

## When it goes wrong

| You see | Do this |
|---|---|
| `policy notice.post governs notice.post.v1, which no component declares` | add the `.with::<...>()` line to `composition()` |
| `method ... is never used` | `main` does not call what you built yet. Keep `#![allow(dead_code)]` until step 6 |
| a panic that names the port | a binding was called directly. Call the transition |
| `reaches the outside world with no port` | that call belongs in a binding |

[Refusals](refusals.md) lists the rest. Leave `.velocity-store/` alone when something
fails: it is where the answer is.
