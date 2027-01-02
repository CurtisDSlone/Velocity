# Use a crate

![A row of signal-box levers. One is pulled, and the bar it moves has locked five others where they stand](art/cover-howto.svg)

An HTTP client, a database driver, a signing library: each is an ordinary crate from crates.io,
added with `cargo add`. What Velocity asks is where you put it. It goes behind a **port**, a
trait you own, in a **binding** that carries the limits the crate does not set for you. After
this page one of your ports does its work through a crate, your tests still run with no network,
and every failure says whether the thing may have happened.

The steps start from the `notices` program of [Your first program](first-program.md), which
posts to a file. Here it posts to a web service, with the crate `ureq`. Work on a branch, because
other pages go on with the file:

```sh
git switch -c web
```

**There are no Velocity packages to look for.** No `velocity-http`, no `velocity-postgres`. A
wrapper would have to guess which part of the crate you need and which limits you want, and your
component would then depend on its idea of a web client. You write about forty lines instead, in
your own words, and a reviewer can read all of them.

## 1. Add the crate

```sh
cargo add ureq@2
```

The code below is for version 2 of `ureq`. It blocks until the answer is there, which suits a
program that does one thing at a time. An `async` crate works the same way, behind a port with
`async fn` methods.

## 2. Ask what each failure means

A file is written or it is not. A request over a network has a third ending: you sent it and
heard nothing. Trying again might post the notice twice.

![One post to a web service as a line in time, with the failures before and after the first byte is sent](art/crate-line.svg)
*The same five seconds can run out on either side of the line, and it makes all the difference.*

So the port needs two kinds of failure, and `velocity::PortFailure` has them:

| The binding returns | It says | The record says |
|---|---|---|
| `PortFailure::Rejected(why)` | it did not happen | `rejected` |
| `PortFailure::Unknown(why)` | it may have happened | `unknown` |

A plain `String` turns into `Rejected`, so a port that only ever returns `Result<_, String>`
can never say "I do not know". That was right for the file. It is wrong here.

## 3. Write the binding

In `src/notifier.rs`, replace everything above `#[component(id = "Notifier")]`. The port and the
fake stay, with the new error type. `WebNotices` takes the place of `FileNotices`.

<!-- head: src/notifier.rs :: #[component(id = "Notifier")] -->
```rust
//! `Notifier`: posts a notice to the board, `notice.post.v1`.

use std::io::Read;
use std::time::Duration;
use velocity::{PortFailure, binding, component};

pub const PORT: &str = "notice.out";
pub const NOTICE_POST: &str = "notice.post.v1";

/// Where notices go. Only what this program needs, in its own words.
pub trait Notices {
    /// Adds one notice and returns how many there are now.
    fn post(&self, text: &str) -> Result<usize, PortFailure>;
}

/// A board that touches nothing, for tests and a dry run.
#[binding(port = PORT, mode = "fake")]
pub struct FakeNotices;

#[binding]
impl Notices for FakeNotices {
    fn post(&self, _text: &str) -> Result<usize, PortFailure> {
        Ok(1)
    }
}

/// How long one post may take, from connecting to the last byte of the answer.
const TIMEOUT: Duration = Duration::from_secs(5);
/// The most bytes read of an answer, which should be one number.
const ANSWER_LIMIT: u64 = 20;

/// The board behind a web service: POST a notice, get back how many there are.
#[binding(port = PORT, mode = "production", crate_name = "ureq", crate_version = "2")]
pub struct WebNotices {
    pub address: String,
}

#[binding]
impl Notices for WebNotices {
    fn post(&self, text: &str) -> Result<usize, PortFailure> {
        allowed(&self.address)?;
        let agent = ureq::AgentBuilder::new()
            .timeout(TIMEOUT)
            .redirects(0)
            .build();
        let response = agent
            .post(&self.address)
            .send_string(text)
            .map_err(failure)?;
        if !(200..300).contains(&response.status()) {
            return Err(format!("the board answered {}", response.status()).into());
        }
        let mut answer = String::new();
        response
            .into_reader()
            .take(ANSWER_LIMIT)
            .read_to_string(&mut answer)
            .map_err(|error| PortFailure::Unknown(format!("posted, but no answer: {error}")))?;
        answer.trim().parse().map_err(|_| {
            PortFailure::Unknown(format!("posted, but the answer is no number: {answer:?}"))
        })
    }
}

/// HTTPS anywhere, or plain HTTP to this machine, for trying it out.
fn allowed(address: &str) -> Result<(), String> {
    if address.starts_with("https://") || address.starts_with("http://127.0.0.1:") {
        return Ok(());
    }
    Err("the board's address must start with https://".into())
}

/// Did it happen? `Rejected` says no. `Unknown` says nobody can tell.
fn failure(error: ureq::Error) -> PortFailure {
    use ureq::ErrorKind::{ConnectionFailed, Dns, InvalidUrl};
    match error {
        ureq::Error::Status(code @ 400..=499, _) => {
            PortFailure::Rejected(format!("the board refused it with {code}"))
        }
        ureq::Error::Status(code, _) => {
            PortFailure::Unknown(format!("the board failed with {code}"))
        }
        ureq::Error::Transport(error) => match error.kind() {
            // Nothing was sent yet.
            ConnectionFailed | Dns | InvalidUrl => {
                PortFailure::Rejected("could not reach the board".into())
            }
            _ => PortFailure::Unknown("the board stopped answering".into()),
        },
    }
}

```

Further down, give the transition the same error type:

<!-- replace: src/notifier.rs ::     pub fn notice_post(&self, text: String) -> Result<usize, String> { -->
```rust
    pub fn notice_post(&self, text: String) -> Result<usize, PortFailure> {
```

What to take from this to your own crate:

- **`crate_name` and `crate_version`** go into the composition, so the record and the
  [report](investigate.md#6-put-it-on-one-page) name the crate that did the work. They are what
  you write, not read from `Cargo.lock`.
- **Every limit is here.** How long it may take, how much is read, which addresses are allowed,
  how many redirects are followed (none: a redirected POST is a surprise). Most crates leave at
  least one of these open.
- **The return type is yours.** The component sees a number. Nothing outside this block knows
  that `ureq` exists.
- **Error text is one line and says nothing secret.** It is kept in the record as it is, even
  under a policy that [hides values](go-to-production.md#5-keep-private-values-out-of-the-record).
- **A cut answer says so.** Here 20 bytes that are not a number become an error. When a binding
  returns text, put a note in it when it was cut, so that nobody takes a part for the whole.

## 4. Connect it

In `src/composition.rs` and `src/main.rs` the new binding takes the old one's name:

```sh
sed -i 's/FileNotices/WebNotices/' src/composition.rs src/main.rs
```

On macOS write `sed -i ''`. In `main`, the binding now needs an address and not a
path. Replace the statement that starts with `let board =`:

<!-- replace-re: src/main.rs ::         let board = WebNotices \{.*?\}; -->
```rust
        let address = std::env::var("NOTICES_URL").unwrap_or_default();
        let board = WebNotices { address };
```

Outside a binding, `main.rs` is the one file that may read an environment variable. Anywhere else
the check fails on it, because nobody could see that the program depends on it. So read it there and hand on the value.

`composition()`, which the tests and the check use, still names `FakeNotices`. Only
`production()` changed.

> **Warning:** Build the monitor from the composition that names the binding you pass. Nothing
> stops a program that hands over `WebNotices` under a composition naming `FakeNotices`: it posts
> for real. Its record says that `WebNotices` did it, and by then it is done. Keep the pair on one
> line, as `main` does.

## 5. Close the other way in

The check stops a direct call to the standard library for files, the network, processes and the clock. It
has never heard of `ureq`. While only the binding uses the crate there is nothing to say. A call
from anywhere else is named. It fails the check once you have accepted the project with
[`bootstrap`](commands.md#bootstrap), and is only reported before that. To have it refused from the
start, and with a reason of your own, name the functions that open the crate in `clippy.toml`, at the
top of `disallowed-methods`:

<!-- after: clippy.toml :: disallowed-methods = [ -->
```toml
  { path = "ureq::get", reason = "use the board's port, inside a transition" },
  { path = "ureq::post", reason = "use the board's port, inside a transition" },
  { path = "ureq::request", reason = "use the board's port, inside a transition" },
  { path = "ureq::agent", reason = "use the board's port, inside a transition" },
  { path = "ureq::Agent::new", reason = "use the board's port, inside a transition" },
  { path = "ureq::AgentBuilder::new", reason = "use the board's port, inside a transition" },
```

Clippy knows no wildcards, so each one is listed. The code you marked with `#[binding]` is
exempt. Anywhere else, the check fails:

```text
error: use of a disallowed method `ureq::post`
   --> src/notifier.rs:106:17
    |
106 |         let _ = ureq::post("https://log.example/").send_string(&text);
    |                 ^^^^^^^^^^
    |
    = note: use the board's port, inside a transition
...
check lint: failed
Notifier needs notice.out
verification=failed review=available
unclassified crate: ureq is used outside a binding at ./src/notifier.rs:106 ureq::post
```

## 6. Test what needs no network

Tests of the component keep using the fake. The binding itself has one decision worth a test,
and it touches nothing. Add it as the last test in `src/notifier.rs`:

<!-- last-test: src/notifier.rs -->
```rust
    #[test]
    fn only_https_leaves_this_machine() {
        // A test of the binding itself, with no monitor in front of it.
        velocity::outside_monitor(PORT, || {
            let board = WebNotices { address: "http://board.example/".into() };
            assert!(matches!(board.post("hi"), Err(PortFailure::Rejected(_))));
        });
    }
```

`outside_monitor` opens the port for code that calls a binding directly. In a test that is what
it is for. Then:

```sh
cargo fmt
cargo velocity check
```

```text
...
check lint: passed
Notifier needs notice.out
verification=passed review=available
ran=1 reused=0 failed=0
next: continue
...
```

The check passes and has told you nothing about `WebNotices`. That is the next step.

## 7. Try the real one

Try it against something that misbehaves on request. This stand-in is a board that refuses,
talks nonsense or falls asleep, depending on the notice. Save it as `board.py`:

<!-- file: board.py -->
```python
import http.server, time

class Board(http.server.BaseHTTPRequestHandler):
    notices = []

    def do_POST(self):
        text = self.rfile.read(int(self.headers["Content-Length"])).decode()
        if text == "refuse":
            return self.answer(403, "no")
        self.notices.append(text)
        if text == "slow":
            time.sleep(10)
        self.answer(200, "<html>" * 9 if text == "odd" else str(len(self.notices)))

    def answer(self, code, body):
        self.send_response(code)
        self.end_headers()
        self.wfile.write(body.encode())

http.server.ThreadingHTTPServer(("127.0.0.1", 8077), Board).serve_forever()
```

Start it with `python3 board.py` in one terminal. In another, two notices to a run, since that
is the policy's limit:

```sh
export NOTICES_URL=http://127.0.0.1:8077/
cargo run -q -- "Lunch is at noon" refuse
cargo run -q -- odd slow
```

```text
posted "Lunch is at noon". On the board: 1
not posted "refuse": transition rejected: the board refused it with 403
not posted "odd": transition outcome unknown: posted, but the answer is no number: "<html><html><html><h"
not posted "slow": transition outcome unknown: the board stopped answering
```

Now stop the stand-in and post once more, and once to an address that is not allowed:

```sh
cargo run -q -- "Anyone there?"
NOTICES_URL=http://board.example/ cargo run -q -- "Anyone there?"
```

```text
not posted "Anyone there?": transition rejected: could not reach the board
not posted "Anyone there?": transition rejected: the board's address must start with https://
```

Each line is an ending from the drawing. The two that say `outcome unknown` are on the board,
though the program never heard so. This is why you do not post them again without looking.

To go back to the board in a file, commit this and leave the branch:

```sh
git add .
git commit -m "Post to a web service"
git switch -
```

## Take a component from another Velocity project

The crate may be a Velocity project of your own, with a component you want in a second program.
Say `lender` has a `Greeter` and `borrower` wants it. The component, its port and its stand-in
come along as Rust code. Its rules and its tests do not, so each takes a step:

1. **Make `lender` a library.** Move its two `mod` lines from `src/main.rs` to a new `src/lib.rs`,
   as `pub mod composition;` and `pub mod greeter;`, and have `main.rs` say
   `use lender::{composition, greeter};`. Then, in `borrower`, run
   `cargo add lender --path ../lender`. Both must take `velocity` from the same
   place, or the compiler says that `Greeter` is no `velocity::Component`.
2. **Add the component** to the list in `borrower`'s `composition()`:

   ```rust
       .with::<lender::greeter::Greeter<lender::greeter::FakeGreeterPort>>()
   ```

3. **Give it a policy of your own.** Write `velocity/policies/greeting.send.yaml` in `borrower`,
   or copy `lender`'s and read it. A policy says what this program allows, which may be less than
   `lender` allows itself.
4. **Run its tests here too,** with one more entry in `borrower`'s `Velocity.toml`:

   ```toml
   [[tests]]
   id = "lender"
   transition = "greeting.send.v1"
   binding = "Greeter.greeting.out"
   package = "lender"
   ```

Until step 4 the check passes and asks for what is missing:

```text
verification=passed review=available
no evidence: transition greeting.send.v1 is not crossed by any test
...
next: add a test that crosses transition greeting.send.v1, or, if the tests of package lender do, have them run here: add a [[tests]] entry to Velocity.toml with package = "lender"
```

After it, `lender`'s tests run as a group of `borrower`'s check, and a pass is reused until
`lender` changes.

> **Note:** Those tests run under `lender`'s policy. They show that the component works, and not
> what your policy refuses. Where yours differs, write a test of your own as well.

**From git or crates.io,** step 4 does not work: cargo does not test a package that is not on your
machine as a project, and the check says `no package "lender" in this workspace`. Write one test of
your own that calls the transition.

**To share one policy file** rather than keep two, have `borrower`'s `policies()` add
`lender::composition::policies()` to its own, and name the file for the check under
[`[[policies]]`](configuration.md#policies). It takes both: one tells your program, the other the
check. A `#[velocity::test]` then needs `policies = crate::composition::policies()`, since by itself it
reads only `velocity/policies/`. Do not keep a copy as well: two policies for one action stop
the check and the program.

## When it goes wrong

| You see | Do this |
|---|---|
| `WebNotices is bound to a port, but the impl of its port trait is not marked #[binding]` | `#[binding]` goes in both places: with arguments on the struct, bare on the `impl` |
| `use of a disallowed method`, in a helper the binding calls | a free function is not exempt by itself. Put `#[allow(clippy::disallowed_methods)]` on that function; the check accepts it where a binding calls it by name, as in `read(path)`. It does not follow a binding to a method of another struct, or to a function handed on as a value, and then says what to write |
| `... was called outside the monitor: port notice.out may only be used from a #[transition] method` | something called the binding directly. Call the transition |
| `the trait bound PortFailure: From<...> is not satisfied` | the method returns an error type of the crate. Turn it into `PortFailure` in the binding |
| a method is `never used` | nothing in the program uses the new binding yet. Finish step 4 |
| `cargo velocity secure` fails on `l:rejected` | the crate brought licences nobody has allowed. [Release](release.md) shows what to do |

For a crate that answers bit by bit, see [Stream and cancel](stream-and-cancel.md). Before the
program runs somewhere that matters, read [Go to production](go-to-production.md).

*More: [Test it](test-it.md), [The pieces](pieces.md), [the example `fetcher`](../../examples/fetcher/README.md).*
