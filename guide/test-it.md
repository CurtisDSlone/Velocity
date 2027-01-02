# Test it

A test in a Velocity program does two jobs. It asserts what you thought of, and it leaves a
**trace**, the monitor's record of every call, which catches what you did not think of. After
this page your tests cover each way a call can end, you can script the awkward answers of the
outside world, a generated suite checks the rules for you, and nothing in your traces changes by
itself.

The steps add tests to the `notices` program of [Your first program](first-program.md). A test
goes at the end of `mod tests`, in `src/notifier.rs`. Work on a branch, since other pages start
from the program without these tests: `git switch -c tests`.

## 1. Assert how it ended, not only that it failed

A call that fails can fail for the wrong reason. `an_empty_notice_is_rejected` from the first
program asks for `is_err()`, and that would still pass if the editor's approval went missing.
Replace its last line, and ask for the ending you mean:

<!-- replace: src/notifier.rs ::         assert!(notifier.notice_post(monitor, &call, " ".into()).is_err()); -->
```rust
        assert!(matches!(
            notifier.notice_post(monitor, &call, " ".into()),
            Err(TransitionError::Rejected { .. })
        ));
```

| To say | Match |
|---|---|
| your code refused it | `Err(TransitionError::Rejected { reason, .. })` |
| a rule refused it, and your code never ran | `Err(TransitionError::Denied { reason: Denial::Approval, .. })` |
| nobody can tell whether it happened | `Err(TransitionError::Unknown { .. })` |
| it ran | `Ok(receipt)`, and then look at `receipt.output` |

The reasons under `Denied` are listed in [Refusals](refusals.md).

## 2. Spend the budget

The policy says `limit: 2`, and nothing tests it. So somebody can raise it and every test will
still pass. One call past the limit pins it down:

<!-- last-test: src/notifier.rs -->
```rust
    #[velocity::test]
    fn the_third_notice_is_past_the_limit(
        monitor: &mut LocalTransitionMonitor,
        session: &mut Session,
    ) {
        let notifier = Notifier { notices: FakeNotices };
        for text in ["one", "two"] {
            let call = session.invocation(monitor, "post").approved_by("editor");
            notifier.notice_post(monitor, &call, text.into()).expect("within the limit");
        }
        let call = session.invocation(monitor, "post").approved_by("editor");
        assert!(matches!(
            notifier.notice_post(monitor, &call, "three".into()),
            Err(TransitionError::Denied { reason: Denial::Budget, .. })
        ));
    }
```

As a rule of thumb, write one test for each line you would want a reviewer to read: the call that
works, the missing approval, the spent budget, a step from the wrong [state](state.md), a guard
that is not met, and each `Err` your own code returns.

## 3. Script what the outside world answers

`FakeNotices` always says 1. To see what the program does when the board is full, record the
answer. Put `#[replay]` on the port trait, above `pub trait Notices`:

<!-- before: src/notifier.rs :: pub trait Notices { -->
```rust
#[velocity::replay(port = PORT)]
```

That generates a third binding, `ReplayNotices`, with one `on_<method>` for each method of the
trait. Each call to it records the next call to expect and the answer to give. In `mod tests`,
make its imports these:

<!-- replace: src/notifier.rs ::     use velocity::{Denial, LocalTransitionMonitor, Session, TransitionError}; -->
```rust
    use crate::composition::policies;
    use velocity::{
        CompositionDescriptor, Denial, LocalTransitionMonitor, Session, TransitionError,
    };
```

Then add a composition that uses the replay, and a test on it:

<!-- last-test: src/notifier.rs -->
```rust
    /// The same application, answering from a recording.
    fn replayed() -> CompositionDescriptor {
        CompositionDescriptor::new("notices", &policies()).with::<Notifier<ReplayNotices>>()
    }

    #[velocity::test(composition = replayed())]
    fn a_full_board_is_reported(monitor: &mut LocalTransitionMonitor, session: &mut Session) {
        let notifier = Notifier {
            notices: ReplayNotices::new()
                .on_post("Lunch is at noon", Ok(7))
                .on_post("Bring a chair", Err("the board is full".into())),
        };
        let call = session.invocation(monitor, "post").approved_by("editor");
        let first = notifier.notice_post(monitor, &call, "Lunch is at noon".into());
        assert_eq!(first.expect("posted").output, 7);

        let call = session.invocation(monitor, "post").approved_by("editor");
        let second = notifier.notice_post(monitor, &call, "Bring a chair".into());
        assert!(matches!(
            second,
            Err(TransitionError::Rejected { reason, .. }) if reason == "the board is full"
        ));
        assert_eq!(notifier.notices.remaining(), 0);
    }
```

![A replay binding drawn as a tape under a reading head, with one call that matches and one that does not](art/test-tape.svg)
*The tape pins the calls, their arguments and their order. Anything else is refused.*

`remaining()` is the number of recorded calls nobody asked for. Without that last line, a program
that stopped after the first post would pass.

Which stand-in to use:

| Use | When |
|---|---|
| a fake you write, like `FakeNotices` | one plain answer will do. Also for a dry run of the program |
| `#[velocity::replay]` | the test should pin the exact calls in order |
| `#[velocity::fake(port = PORT)]` | the answer depends on the arguments, or the binding must do something while it answers, such as [send pieces of a stream](stream-and-cancel.md). It generates `FakeNotices::new().on_post(\|text\| ..)` from closures, so it replaces a fake of that name |

[Attributes](attributes.md) has the details of both.

## 4. Let the rules test themselves

The composition and the policies already say which calls are allowed. `velocity-test` reads them
and makes the calls for you. Add it, with a runtime, because the suite is `async`:

```sh
cargo add --dev velocity-test --path="$checkout/crates/velocity-test"
cargo add --dev tokio --features macros,rt
```

`$checkout` is your copy of the Velocity repository, as in [Install](install.md). Then:

<!-- last-test: src/notifier.rs -->
```rust
    #[tokio::test]
    async fn the_rules_hold_for_every_call() {
        let composition = crate::composition::composition();
        let policies = policies();
        let suite = velocity_test::Suite::new(&composition, &policies, "Notifier")
            .expect("a composition with no production binding")
            .with_budget_steps(2);
        let coverage = suite
            .verify(
                || Notifier { notices: FakeNotices },
                async |notifier, id, monitor, call| match id {
                    NOTICE_POST => notifier
                        .notice_post(monitor, call, "generated".into())
                        .map(|receipt| receipt.evidence),
                    _ => panic!("no call written for {id}"),
                },
            )
            .await
            .expect("the policy and the states hold");
        assert_eq!((coverage.applied, coverage.approval, coverage.budget), (1, 1, 1));
    }
```

You supply two things: a fresh component, and a `match` from each transition's ID to the method
that runs it, with fixed inputs. The suite supplies the rest.

![The seven calls the suite makes for one case, with the line each left in the trace](art/test-suite.svg)
*Seven calls, six lines. The exact repeat got the first receipt back, so nothing ran and nothing was written.*

- **Assert the counts.** They are how you know that a case was tried and not skipped.
- **`with_budget_steps(n)`** lets the suite make up to `n` more calls to reach a limit. With the
  default, 0, a limit of 2 is never reached and `coverage.budget` stays 0.
- **States multiply.** A component with four states and three transitions gets twelve cases,
  each reached by the shortest path. `coverage.unreachable` lists states no path reaches.
- **It does not know what your program is for.** It checks that calls are allowed and refused as
  written, and nothing about the answer. Keep your own tests for that.

## 5. Keep the trace still

Traces are compared byte for byte. Anything that differs from run to run looks like changed
behavior, and after a few of those nobody reads the diff any more. This is one process ID in a
notice, after an edit somewhere else entirely:

```text
  - in  {"text":"Lunch, from process 3754408"}
  + in  {"text":"Lunch, from process 3754724"}
```

| Source of noise | What to do |
|---|---|
| request IDs | nothing: `#[velocity::test]` gives the session the test's name. A session you make yourself needs a fixed ID |
| the time, a random value, a new ID | take it through a port, and let the fake answer with a constant |
| a temporary directory | keep the path in the binding, as `FileNotices` does, and not in what goes into a transition or comes out |
| the order of a `HashMap` | sort it, or use a `BTreeMap` |
| an error text with a path or number in it | make the binding say it in your own words |

And do not sleep in a test. Every check that changes something runs them all.

## 6. Say which files a test reads

The check reuses a pass until something changes that the test was built from. A file that a test
opens while it runs is not part of the build. Make one, and a test that reads it:

```sh
mkdir fixtures
printf 'Lunch is at noon\nBring a chair\n' > fixtures/notices.txt
```

<!-- last-test: src/notifier.rs -->
```rust
    #[velocity::test]
    fn every_notice_in_the_file_can_be_posted(
        monitor: &mut LocalTransitionMonitor,
        session: &mut Session,
    ) {
        let notifier = Notifier { notices: FakeNotices };
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/notices.txt");
        for line in std::fs::read_to_string(path).expect("the fixture").lines() {
            let call = session.invocation(monitor, "post").approved_by("editor");
            notifier.notice_post(monitor, &call, line.into()).expect("may be posted");
        }
    }
```

Run `cargo fmt` and `cargo velocity check` once, so that the pass is stored. Now add a third
line to the file, which is one more than the policy allows, and check again:

```sh
echo "Free cake" >> fixtures/notices.txt
cargo velocity check
```

```text
...
verification=passed review=clear
unlisted read: src/notifier.rs:199 names fixtures/notices.txt, which test notices does not list under inputs
ran=0 reused=1 failed=0
...
```

It passes, and it should not: nothing was run. `cargo test` fails on the same file. The
`unlisted read` line is the check telling you why. Do what it says, in the `[[tests]]` entry of
`Velocity.toml`:

<!-- after: Velocity.toml :: binding = "Notifier.notice.out" -->
```toml
inputs = ["fixtures"]
```

```text
...
test result: FAILED. 7 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s

  changed: fixtures
...
verification=failed review=available
```

Take the third line out again and it passes. The check finds such reads by looking at the text
of your tests, and it misses a path that is put together at run time. So list what you know.

## 7. Read what they left

```sh
cargo velocity check
cargo velocity show .velocity-store notices
```

Read the traces once, as a stranger would. A missing refusal is easier to see there than in the
test file. When they show what you want, [approve them](review-and-approve.md), and from then on
any difference is reported against your approval. To follow the other pages, commit this on its
branch first and go back with `git switch -`.

Two lists in `cargo velocity check --json` say what you forgot: `transitions_without_evidence`,
which no test crosses, and `tests_without_evidence`, which never reached a monitor.

## What a pass does not show

- **That a real binding works.** Every test here used a stand-in.
  [Go to production](go-to-production.md#1-exercise-the-real-binding) deals with that.
- **That an unapproved trace is right.** Without a baseline, "passed" means that your assertions
  held.

## When it goes wrong

| You see | It means |
|---|---|
| `replay diverged: recorded post ..., but post ... was asked` | the program made another call than the next one recorded. The two are printed: decide which is right |
| `replay diverged: nothing more was recorded` | the program made one call too many |
| `... was called outside the monitor: port notice.out may only be used from a #[transition] method` | a test called a binding directly. Call the transition, or for a test of the binding itself wrap it in `velocity::outside_monitor(PORT, \|\| ..)` |
| `denied: StateConflict` in a test | the invocation was made before another call changed the state. Make each one just before its call |
| `use a test composition without production bindings` | `Suite::new` was given `production()` |
| a trace that is `CHANGED` on every check | see [step 5](#5-keep-the-trace-still) |
| the trace names `FakeNotices`, and the test used something else | the composition names the fake. Give the test its own with `#[velocity::test(composition = ..)]` |

*More: [Traces](traces.md), [Checking](checking.md), [Attributes](attributes.md).*
