# Go to production

The tests pass against a fake, and the record of every run is gone when the program ends. Before
a program runs where it matters, two things have to change: the real binding has to have worked
at least once under your eyes, and the record has to outlive the run. After this page both are
done, a second run cannot repeat the first, and you can read later what the program did.

The steps continue the `notices` program of [Your first program](first-program.md), which
already has two compositions: `composition()` with the fake, for tests, and `production()` with
`FileNotices`, for real. Work on a branch, `git switch -c ledger`, and delete a `board.txt` left from
an earlier run.

## 1. Exercise the real binding

No test so far has run `FileNotices`. A passing check says nothing about it: not that the path is
right, nor that the second notice lands after the first.

![Everything up to the port has been tested, with a fake in it. The real binding has not run, and a test of the binding alone reaches it](art/production-gap.svg)
*The same call, monitor and component, and one piece nobody has tried.*

Two ways to find out. The first is a test of the binding on its own, against something real but
yours, here a file in the temporary directory. Add it in `mod tests` of `src/notifier.rs`:

<!-- last-test: src/notifier.rs -->
```rust
    #[test]
    fn the_file_board_keeps_every_notice() {
        let path = std::env::temp_dir().join(format!("notices-{}", std::process::id()));
        velocity::outside_monitor(PORT, || {
            let board = FileNotices { path: path.clone() };
            assert_eq!(board.post("Lunch is at noon"), Ok(1));
            assert_eq!(board.post("Bring a chair"), Ok(2));
            let nowhere = FileNotices {
                path: path.join("below/a/file"),
            };
            assert!(nowhere.post("lost").is_err());
        });
        assert_eq!(
            std::fs::read_to_string(&path).expect("the board"),
            "Lunch is at noon\nBring a chair\n"
        );
        std::fs::remove_file(path).expect("clean up");
    }
```

`velocity::outside_monitor` lets a binding be called with no monitor in front of it. That is
right for a test of the binding and for nothing else. In the program itself the check reports
each use.

The second way is a rehearsal: run the program once against a test account, a local server or a
spare directory, and look at the result with your own eyes. For a service that costs money or
cannot be undone, this is the only way. [Use a crate](use-a-crate.md#7-try-the-real-one) has an
example.

## 2. Give it a ledger

`LocalTransitionMonitor` keeps its record in memory. `StoreTransitionMonitor` keeps it in a
directory, in the same form as the check's [store](store.md). That directory is the program's
**ledger**. Add the crate that opens it:

```sh
cargo add velocity-store --path="$checkout/crates/velocity-store"
```

`$checkout` is your copy of the Velocity repository. In `src/main.rs`, replace everything from
`mod composition;` down:

<!-- tail: src/main.rs -->
```rust
mod composition;
mod notifier;

use notifier::{FakeNotices, FileNotices, Notices, Notifier};
use velocity::{
    Acceptance, LocalTransitionMonitor, Session, StoreTransitionMonitor, TransitionMonitor,
};
use velocity_store::Store;

/// Posts each text through the monitor it is given, and returns how many were not posted.
fn post<N: Notices>(
    monitor: &mut impl TransitionMonitor,
    run: &str,
    notices: N,
    texts: &[String],
) -> usize {
    let mut session = Session::new(run, "notices@0.1.0");
    let notifier = Notifier { notices };
    let mut refused = 0;
    for text in texts {
        // Whoever runs this program is the editor. A real one would find out who is asking.
        let call = session.invocation(monitor, "notice").approved_by("editor");
        match notifier.notice_post(monitor, &call, text.clone()) {
            Ok(receipt) => println!("posted {text:?}. On the board: {}", receipt.output),
            Err(error) => {
                refused += 1;
                println!("not posted {text:?}: {error}");
            }
        }
    }
    refused
}

/// The ledger in this directory. The first run makes it.
fn open(ledger: &str) -> Result<StoreTransitionMonitor, String> {
    let store = Store::open(ledger).map_err(|error| error.to_string())?;
    let selected = store.read_ref("composition/current");
    if selected.map_err(|error| error.to_string())?.is_none() {
        composition::production().select(&store, None)?;
    }
    if let Some(change) = StoreTransitionMonitor::pending_change(ledger, composition::policies())? {
        return Err(format!(
            "the rules changed since {ledger} was written:\n{change}"
        ));
    }
    StoreTransitionMonitor::open(ledger, composition::policies())
}

/// A person accepts that this ledger goes on under the rules as they are now.
fn accept(ledger: &str, by: &str) -> Result<usize, String> {
    let acceptance = Acceptance {
        by: by.into(),
        reason: "accepted at the command line".into(),
        ..Acceptance::default()
    };
    StoreTransitionMonitor::carry_forward(ledger, composition::policies(), &acceptance)?;
    Ok(0)
}

fn setting(name: &str) -> Result<String, String> {
    std::env::var(name).map_err(|_| format!("set {name}"))
}

fn run() -> Result<usize, String> {
    let texts: Vec<String> = std::env::args().skip(1).collect();
    match texts.first().map(String::as_str) {
        Some("--dry-run") => {
            let mut monitor =
                LocalTransitionMonitor::new(&composition::composition(), composition::policies())?;
            Ok(post(&mut monitor, "dry", FakeNotices, &texts[1..]))
        }
        Some("--accept-rules") => accept(&setting("NOTICES_LEDGER")?, &setting("USER")?),
        _ => {
            let mut monitor = open(&setting("NOTICES_LEDGER")?)?;
            let board = FileNotices {
                path: "board.txt".into(),
            };
            Ok(post(&mut monitor, &setting("NOTICES_RUN")?, board, &texts))
        }
    }
}

fn main() {
    match run() {
        Ok(0) => {}
        Ok(_) => std::process::exit(1),
        Err(error) => {
            eprintln!("notices: {error}");
            std::process::exit(2);
        }
    }
}
```

What is new:

- **`post` takes any monitor.** `impl TransitionMonitor` is either kind, so a dry run and a real
  run go through the same code.
- **`open` selects the composition once.** A ledger has to know which composition it records, and
  a new one is told `production()`.
- **Each run has a name.** The caller gives it, in `NOTICES_RUN`. It begins every request ID, such
  as `monday/notice-1`.

```sh
cargo fmt
cargo velocity check
export NOTICES_LEDGER=ledger
NOTICES_RUN=monday cargo run -q -- "Lunch is at noon"
NOTICES_RUN=monday cargo run -q -- "Lunch is at noon"
```

```text
posted "Lunch is at noon". On the board: 1
not posted "Lunch is at noon": transition denied: IdempotencyConflict
```

The second command is what happens when a scheduler retries a job it thought had failed. The
ledger knows the request, and there is one notice on the board. So the name must be the same for
a retry and different for new work: a date, a job number, never a random value.

Keep ledgers out of Git: add `ledger*` to `.gitignore`.

## 3. One ledger, or one for each run

Carry on with the same ledger, one notice a day:

```sh
NOTICES_RUN=tuesday cargo run -q -- "Bring a chair"
NOTICES_RUN=wednesday cargo run -q -- "And a hat"
```

```text
posted "Bring a chair". On the board: 2
not posted "And a hat": transition denied: Budget
```

The limit is 2, and a budget belongs to the ledger. `window: run` in the policy means the life of
a ledger, and not a day or a start of the program. With a ledger for each run, as in
`NOTICES_LEDGER=ledgers/wednesday`, all three are posted.

![Three runs into one ledger, where the third is refused, and the same three each with a ledger of its own](art/production-ledgers.svg)
*Neither is the right one. They promise different things.*

| Choose | When |
|---|---|
| one ledger for each run | each run is a job of its own, and a limit should hold for one job. The name of the run can be the name of the directory, and then a retry finds its own ledger |
| one shared ledger | a limit or a [state](state.md) must hold from one run to the next: one payment for each order, a task that must be verified before it is finished |

Either way, one program at a time writes to a ledger. When another is in the middle of a call, or
has written since this one opened the ledger, a call is refused before it does anything, with
`monitor failure: the call did not run`.

## 4. Decide what happens when the rules change

A ledger is a history under certain rules. Raise the limit in `velocity/policies/notice.post.yaml`
from 2 to 5, and run again with the shared ledger:

<!-- replace: velocity/policies/notice.post.yaml ::         limit: 2 -->
```yaml
        limit: 5
```

```sh
NOTICES_RUN=wednesday cargo run -q -- "And a hat"
```

```text
notices: the rules changed since ledger was written:
policy changed: notice.post.v1
```

Nothing ran. The new rule came with the new program, and whoever started the program may not know
of it. That is what `--accept-rules` in the code above is for. The person who runs it says yes,
and the ledger records who did:

```sh
cargo run -q -- --accept-rules
NOTICES_RUN=wednesday cargo run -q -- "And a hat"
```

```text
posted "And a hat". On the board: 3
```

The two used calls still count, so two of the five are left. Ask in the same place where your
program asks people other things, and do not call `carry_forward` only to get past the refusal.

With a ledger for each run the question never comes up, since each is made under the rules of its
day.

## 5. Keep private values out of the record

A record is read by people, and copied into reports. Know what is in it:

| | Input | Output | Error text |
|---|---|---|---|
| a test's trace | in full | in full | in full |
| a test's trace, with `trace: hashes` | a hash | a hash | a hash |
| a ledger | a hash, always | in full, always | in full |

`trace: hashes` is one line in the policy:

<!-- after: velocity/policies/notice.post.yaml ::   - transition: notice.post.v1 -->
```yaml
    trace: hashes
```

```text
#1 notice.post.v1 on Notifier.notice.out [FakeNotices Fake] capability=notice.post approval=editor -> applied
    in  sha256:861e7e2668ca
    out sha256:6b86b273ff34
```

Adding the line is itself a change of rules, so a shared ledger asks again, as in step 4. Three
things the line does not do:

- **A ledger keeps error text.** So does whoever gets the error. No binding puts a password, a
  token or a customer's name in one.
- **A hash does not hide what can be guessed.** Whoever has a list of likely values can hash them
  all. That is fine for a letter and useless for a four-digit code.
- **A ledger keeps outputs.** It must, to answer a repeated request. Do not return a secret from
  a transition. Return a name for it, and let the next binding look it up.

A secret the binding itself needs, such as an API key, belongs in the binding's own field, as
`path` does in `FileNotices`. It is never an input, so it is never recorded.

## 6. Read what it did

`log`, `diff`, `inspect` and `report` read a ledger as they read a check's store:

```sh
cargo velocity inspect ledger
cargo velocity log ledger monitor-head
cargo velocity report ledger --out=ledger.html
```

```text
composition=notices
components=1
bindings=1
binding Notifier.notice.out -> FileNotices [notices@0.1.0 Production]
...
```

`Production` in the first is worth a look each time: a ledger that says `Fake` belongs to a
program that only pretended. The report shows used budgets and each call with its ending, which a
check's store cannot know. [Investigate](investigate.md) has the rest. To go back to the program
as other pages know it, commit this, `git switch -`, and delete `ledger` and `ledger.html`, which
that branch does not ignore.

## Before you call it ready

- Each `mode = "production"` binding has run at least once against something real.
- Each has its own limits: how long, how much, how often to try again.
- Each failure that might have happened anyway comes back as `PortFailure::Unknown`, as in
  [Use a crate](use-a-crate.md#2-ask-what-each-failure-means).
- `main` builds the monitor from the composition that names the binding it passes.
- `approved_by` comes from somebody who was asked. In this example it is a constant, and that is
  the first thing to replace.
- The name of a run is the same when it is retried.
- Ledgers are backed up like other data, while nothing writes to them.
- [`cargo velocity verify .velocity-store --full`](review-and-approve.md#6-accept-a-changed-composition)
  and [`cargo velocity secure`](release.md) pass.

## When it goes wrong

| You see | It means |
|---|---|
| `outside the monitor: ./src/main.rs:69 opens a port with no monitor in front of it` | the program uses `outside_monitor`. The check passes and tells you. Call the transition |
| `transition denied: IdempotencyConflict` on new work | the run has the name of an earlier one |
| `transition denied: Budget` on the first call | the ledger is shared and its limit is spent. See step 3 |
| `active policy object differs from requested policy. Carry the ledger forward to accept the change` | the rules changed, and the program opens the ledger without asking `pending_change` first |
| `monitor failure: the call did not run: another program is in the middle of a call on this ledger` | nothing has happened. Try again when the other is done |
| `monitor failure: the call did not run: another program has written to this ledger` | nothing has happened. Open the ledger again, which reads what the other wrote, and repeat the call |
| it was killed, and the ledger ends with `interrupted` | the call had begun and nobody saw it end. `monitor.interrupted()` gives it after `open`. Look outside before you repeat it |
| the power failed, and the ledger has no line for the last call | the same, and the note of the call was lost too. Look outside before you repeat it |
| the ledger says `Fake` | the component was built with the fake binding |

*More: [The monitor](monitor.md), [The store](store.md), [Policies](policies.md).*
