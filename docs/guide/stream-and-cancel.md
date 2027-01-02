# Stream and cancel

Some calls take minutes, report as they go, and get stopped half way. This page builds one: a deploy
that shows each line as it arrives, stops on Ctrl-C, and leaves an honest record when nobody can say
how far it got. Then it shows what to do about that record.

![Three runs side by side. What the monitor recorded is the same for both stopped runs, but the version that is live is not](art/stream-timeline.svg)
*Two runs stopped by the same key. The record of both says `unknown`, because only the world knows which version is live.*

You need a project in which `cargo velocity check` passes. To follow along with the same files, make
one in a checkout of Velocity as [Install](install.md) shows, with the name `shipper`. The example
uses `sh`, and was tried on Linux.

Three words used below:

- A **stream** is an answer that arrives in pieces.
- **Applied**, **rejected** and **unknown** are the ways a call that ran can end: it worked, it
  failed and changed nothing, or nobody can say.
- To **reconcile** is to find out what an unknown call really did, and decide what happens next.

## 1. Set up the project

Add the component, the policy of a second transition, and the crates it uses. `$checkout` is the
directory of your Velocity checkout:

```sh
cargo velocity add component Deploy --port=deploy.host --transition=deploy.run.v1 --capability=deploy.run
cargo velocity add transition deploy.look.v1 --port=deploy.host --capability=deploy.look
cargo add --path "$checkout/crates/velocity-store"
cargo add --dev --path "$checkout/crates/velocity-test"
cargo add tokio --features macros,rt,sync,process,io-util,signal
```

The greeter that came with the project is not needed. Remove it, and point the test entry in
`Velocity.toml` at the new component:

```sh
rm src/greeter.rs velocity/policies/greeting.send.yaml
sed -i.bak -e 's/greeting.send.v1/deploy.run.v1/' -e 's/Greeter.greeting.out/Deploy.deploy.host/' Velocity.toml
rm Velocity.toml.bak
```

Then write the thing to be deployed with, as `deploy.sh`. It stands in for your real script:

```sh
echo "building $1"
sleep 1
echo "copying files"
sleep 1
echo "switching traffic"
echo "$1" > live.txt
sleep 1
echo "$1 is live"
```

The version goes live in the middle, at `live.txt`. A stop before that line and a stop after it leave
different worlds.

## 2. Give the call a way out and a way in

Replace all of `src/deploy.rs`, starting with this. Steps 3, 4 and 6 add to the end of it.

```rust
//! `Deploy`: one long transition that shows its progress and can be stopped.

use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::{mpsc, watch};
use velocity::{PortFailure, binding, component, state};

pub const PORT: &str = "deploy.host";
pub const RUN: &str = "deploy.run.v1";
pub const LOOK: &str = "deploy.look.v1";

/// How a running deploy reaches the person watching it: lines go out, a stop comes in.
pub struct Screen {
    pub lines: mpsc::Sender<String>,
    pub stop: watch::Receiver<bool>,
}

impl Screen {
    pub async fn show(&self, line: &str) -> Result<(), PortFailure> {
        let sent = self.lines.send(line.to_owned()).await;
        sent.map_err(|_| PortFailure::Unknown("nobody is watching any more".into()))
    }
}
```

`lines` carries progress out. `stop` carries one bit in. Both are fields of the component and not
parameters of the transition, for two reasons: parameters are recorded as the call's input, and a
channel is not input. What the person sees on the way is not in the record either. Only the final
answer is.

`lines` has room for eight. When it is full, `show` waits until somebody reads, so a slow reader
slows the work down and does not fill the memory.

## 3. Write the port and its binding

```rust
/// What the component needs from the machine it deploys to.
pub trait Host {
    fn deploy(
        &self,
        version: &str,
        screen: &Screen,
    ) -> impl Future<Output = Result<String, PortFailure>> + Send;
    fn live(&self) -> Result<String, String>;
}

/// Runs `sh <script> <version>`. Each line the script prints is progress; the last is the answer.
#[binding(port = PORT, mode = "production")]
pub struct ScriptHost {
    pub script: String,
}

#[binding]
impl Host for ScriptHost {
    async fn deploy(&self, version: &str, screen: &Screen) -> Result<String, PortFailure> {
        let mut stop = screen.stop.clone();
        if *stop.borrow() {
            // Nothing was started, so nothing can have changed.
            return Err(PortFailure::Rejected("stopped before it began".into()));
        }
        let mut child = tokio::process::Command::new("sh")
            .args([self.script.as_str(), version])
            .stdout(std::process::Stdio::piped())
            .kill_on_drop(true)
            // Ctrl-C in a terminal goes to the whole group: keep it for this program to handle.
            .process_group(0)
            .spawn()
            .map_err(|error| PortFailure::Rejected(error.to_string()))?;
        let mut output = BufReader::new(child.stdout.take().expect("piped")).lines();
        let mut last = String::new();
        // The child lives outside this future, so a stop leaves it here to be ended and waited for.
        let copying = async {
            while let Some(line) = output
                .next_line()
                .await
                .map_err(|error| PortFailure::Unknown(error.to_string()))?
            {
                screen.show(&line).await?;
                last = line;
            }
            Ok(())
        };
        let copied = tokio::select! {
            biased;
            _ = stop.wait_for(|stop| *stop) => {
                Err(PortFailure::Unknown("stopped while the script was running".into()))
            }
            copied = copying => copied,
        };
        if let Err(failure) = copied {
            let _ = child.kill().await;
            return Err(failure);
        }
        match child.wait().await {
            Ok(status) if status.success() => Ok(last),
            Ok(status) => Err(PortFailure::Unknown(format!(
                "the script ended with {status}"
            ))),
            Err(error) => Err(PortFailure::Unknown(error.to_string())),
        }
    }

    fn live(&self) -> Result<String, String> {
        std::fs::read_to_string("live.txt").map_err(|error| error.to_string())
    }
}
```

Every early return answers one question: **can anything have changed?**

| what happened | return | because |
|---|---|---|
| stopped before the script started | `PortFailure::Rejected` | nothing ran |
| the script could not be started | `PortFailure::Rejected` | nothing ran |
| stopped while it ran | `PortFailure::Unknown` | it may have switched already |
| it ended with an error | `PortFailure::Unknown` | it may have switched first |
| its output could not be read | `PortFailure::Unknown` | it may still have worked |

If you are not sure, answer `Unknown`. A wrong `Rejected` tells the next caller that it is safe to
try again.

> **Warning:** A plain `String` error counts as `Rejected`. A method that can be cut off half way
> needs `PortFailure` in its signature.

`stop` is watched around the whole of the work, reading and showing included. If it were checked only
between lines, a script that prints nothing could not be stopped.

> **Note:** `child.kill()` ends the `sh` process. A program that `sh` started can live on. That is one
> more reason a stop is `Unknown` and not "stopped".

## 4. Write the transition

```rust
#[state(initial = Idle)]
pub enum Phase {
    Idle,
    Live,
}

#[component(id = "Deploy")]
pub struct Deploy<H> {
    #[port(PORT)]
    pub host: H,
    pub screen: Screen,
}

#[component(state = Phase)]
impl<H: Host> Deploy<H> {
    #[transition(id = RUN, port = PORT, from = [Idle, Live], to = Live)]
    pub async fn run(&self, version: String) -> Result<String, PortFailure> {
        self.host.deploy(&version, &self.screen).await
    }
}

/// Reads what is live. It is a component of its own, so it can look while `Deploy` is unresolved.
#[component(id = "Probe")]
pub struct Probe<H> {
    #[port(PORT)]
    pub host: H,
}

#[component]
impl<H: Host> Probe<H> {
    #[transition(id = LOOK, port = PORT, kind = "read")]
    pub fn look(&self) -> Result<String, String> {
        self.host.live()
    }
}
```

An `async` method makes an asynchronous transition. The monitor decides before the first line of the
body runs and records the outcome after the last one, however long that takes.

> **Warning:** The outcome is written when the call settles. If the process is killed outright, by
> `kill -9`, nobody saw how the call ended. A ledger in a store then gets an entry for it at the next
> `open`, `interrupted`, and holds nothing back because of it. A power cut can lose that entry too.
> After such an end, look at the world before you run again.

`Deploy` has [states](state.md), and they matter here. After an unknown outcome the monitor does not
know which state the component is in, so it lets nothing more through. That hold covers one
component, reads included. `Probe` is a component of its own so that you can still look.

## 5. Run it and print at the same time

Replace `src/composition.rs`:

```rust
//! The composition root: which components, ports and bindings make up the app.

use crate::deploy::{Deploy, Host, Probe, ScriptHost};
use velocity::{Binding, CompositionDescriptor, Policy};

fn parts<H: Host + Binding>() -> CompositionDescriptor {
    CompositionDescriptor::new("shipper", &policies())
        .with::<Deploy<H>>()
        .with::<Probe<H>>()
}

/// What `main` runs.
pub fn production() -> CompositionDescriptor {
    parts::<ScriptHost>()
}

/// What tests build and `cargo velocity check` tracks.
#[cfg(test)]
#[velocity::composition]
pub fn composition() -> CompositionDescriptor {
    parts::<crate::deploy::tests::ScriptedHost>()
}

/// Every policy file in `velocity/policies/`.
pub fn policies() -> Vec<Policy> {
    velocity::policies!()
}
```

And `src/main.rs`:

```rust
#![cfg_attr(
    test,
    allow(
        clippy::disallowed_methods,
        clippy::disallowed_types,
        clippy::disallowed_macros
    )
)]

mod composition;
mod deploy;

use deploy::{Deploy, Probe, Screen, ScriptHost};
use tokio::sync::{mpsc, watch};
use velocity::{Session, StoreTransitionMonitor, TransitionMonitor};
use velocity_store::Store;

/// A monitor whose ledger is kept in `ledger/`, so the next run knows how this one ended.
fn open() -> Result<StoreTransitionMonitor, String> {
    let store = Store::open("ledger").map_err(|error| error.to_string())?;
    let current = store
        .read_ref("composition/current")
        .map_err(|error| error.to_string())?;
    composition::production().select(&store, current.as_ref())?;
    StoreTransitionMonitor::open("ledger", composition::policies())
}

fn host() -> ScriptHost {
    ScriptHost {
        script: "deploy.sh".into(),
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), String> {
    let version = std::env::args().nth(1).ok_or("give a version")?;
    let mut monitor = open()?;
    // Request IDs must not repeat on one ledger, so the session is named after its length.
    let id = format!("run-{}", monitor.checkpoint().sequence);
    let mut session = Session::new(id, concat!("shipper@", env!("CARGO_PKG_VERSION")));

    let (lines, mut shown) = mpsc::channel(8);
    let (stop, stopped) = watch::channel(false);
    let deploy = Deploy {
        host: host(),
        screen: Screen {
            lines,
            stop: stopped,
        },
    };
    let call = session.invocation(&monitor, "deploy");
    let result = {
        // One task does both: it runs the transition and prints what it sends.
        let running = deploy.run(&mut monitor, &call, version);
        tokio::pin!(running);
        loop {
            tokio::select! {
                Some(line) = shown.recv() => println!("  {line}"),
                _ = tokio::signal::ctrl_c() => {
                    let _ = stop.send(true);
                }
                result = &mut running => break result,
            }
        }
    };
    while let Ok(line) = shown.try_recv() {
        println!("  {line}");
    }
    match result {
        Ok(receipt) => println!("settled: {}", receipt.output),
        Err(error) => println!("settled: {error}"),
    }
    if let Some(unresolved) = monitor.unresolved("Deploy") {
        let look = session.invocation(&monitor, "look");
        println!("waiting on entry {}", unresolved.event.sequence);
        match (Probe { host: host() }).look(&mut monitor, &look) {
            Ok(receipt) => println!("live now: {}", receipt.output.trim()),
            Err(error) => println!("live now: {error}"),
        }
    }
    Ok(())
}
```

The loop in the middle is the part to copy. One task waits for three things at once: a line to print,
Ctrl-C, or the end of the transition. Ctrl-C does not end the loop. It asks the binding to stop, and
the loop goes on until the transition has settled and the record is written.

The ledger, which is the list of everything the monitor decided, is kept in `ledger/`. Add that line
to `.gitignore`.

The program builds now, but its tests do not: `composition()` names a test binding that the next step
writes.

## 6. Test it without running anything

A **replay stream** plays pieces you wrote down. `emit` sends one, `fail` ends with an error, and
`stall` stops and never answers. Add this at the end of `src/deploy.rs`:

```rust
#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use velocity::{Denial, LocalTransitionMonitor, Outcome, Session, TransitionError};
    use velocity_test::{ReplayStream, interrupt};

    /// Plays the lines a test wrote down instead of running anything.
    #[binding(port = PORT, mode = "replay")]
    pub struct ScriptedHost(ReplayStream);

    #[binding]
    impl Host for ScriptedHost {
        async fn deploy(&self, _version: &str, screen: &Screen) -> Result<String, PortFailure> {
            self.0
                .play(async |line: String| screen.show(&line).await)
                .await
        }

        fn live(&self) -> Result<String, String> {
            Ok("v2".into())
        }
    }

    fn deploy(script: ReplayStream) -> (Deploy<ScriptedHost>, mpsc::Receiver<String>) {
        let (lines, shown) = mpsc::channel(8);
        let (_, stop) = watch::channel(false);
        let deploy = Deploy {
            host: ScriptedHost(script),
            screen: Screen { lines, stop },
        };
        (deploy, shown)
    }

    #[velocity::test]
    #[tokio::test]
    async fn the_lines_are_shown_and_the_answer_is_recorded(
        monitor: &mut LocalTransitionMonitor,
        session: &mut Session,
    ) {
        let (deploy, mut shown) = deploy(ReplayStream::default().emit("copying. ").emit("done"));
        let call = session.invocation(monitor, "deploy");
        let receipt = deploy.run(monitor, &call, "v2".into()).await.expect("runs");
        assert_eq!(receipt.output, "copying. done");
        assert_eq!(shown.recv().await.as_deref(), Some("copying. "));
        assert_eq!(shown.recv().await.as_deref(), Some("done"));
    }

    #[velocity::test]
    #[tokio::test]
    async fn a_lost_connection_leaves_the_deploy_unresolved(
        monitor: &mut LocalTransitionMonitor,
        session: &mut Session,
    ) {
        let lost = PortFailure::Unknown("connection lost".into());
        let (deploy, _shown) = deploy(ReplayStream::default().emit("switching").fail(lost));
        let call = session.invocation(monitor, "deploy");
        let first = deploy.run(monitor, &call, "v2".into()).await;
        assert!(matches!(first, Err(TransitionError::Unknown { .. })));

        // The same request gets the same answer, and nothing runs again.
        let retry = deploy.run(monitor, &call, "v2".into()).await;
        assert_eq!(retry, first);
        assert_eq!(monitor.events().len(), 1);

        // A new request is refused until somebody finds out what happened.
        let again = session.invocation(monitor, "again");
        assert!(matches!(
            deploy.run(monitor, &again, "v2".into()).await,
            Err(TransitionError::Denied {
                reason: Denial::ReconciliationRequired,
                ..
            })
        ));
        // Looking is another component, so it still works. It settles nothing.
        let probe = Probe {
            host: ScriptedHost(ReplayStream::default()),
        };
        let look = session.invocation(monitor, "look");
        assert_eq!(probe.look(monitor, &look).expect("reads").output, "v2");
        assert!(monitor.unresolved("Deploy").is_some());
    }

    #[velocity::test]
    fn a_dropped_call_is_recorded_as_unknown(
        monitor: &mut LocalTransitionMonitor,
        session: &mut Session,
    ) {
        let (deploy, mut shown) = deploy(ReplayStream::default().emit("copying").stall());
        let call = session.invocation(monitor, "deploy");
        interrupt(deploy.run(monitor, &call, "v2".into())).expect("stops half way");
        assert_eq!(shown.try_recv().as_deref(), Ok("copying"));
        assert!(matches!(
            monitor.events()[0].outcome,
            Outcome::Unknown { .. }
        ));
    }

    /// The real binding, stopped before it starts anything.
    #[velocity::test(composition = crate::composition::production())]
    #[tokio::test]
    async fn a_stop_that_comes_first_changes_nothing(
        monitor: &mut LocalTransitionMonitor,
        session: &mut Session,
    ) {
        let (lines, _shown) = mpsc::channel(8);
        let (_sender, stop) = watch::channel(true);
        let deploy = Deploy {
            host: ScriptHost {
                script: "deploy.sh".into(),
            },
            screen: Screen { lines, stop },
        };
        let call = session.invocation(monitor, "deploy");
        let stopped = deploy.run(monitor, &call, "v2".into()).await;
        assert!(matches!(stopped, Err(TransitionError::Rejected { .. })));
        assert_eq!(monitor.component_state("Deploy"), Ok(Some("Idle")));
    }
}
```

The tests cover the four ways such a call ends: it finishes, the connection fails, the caller goes
away, and the stop comes first. `interrupt` starts a call, lets it run until it has to wait, and drops
it. The last test uses the real binding, and can, because that path starts no process.

```sh
cargo fmt
cargo velocity check
```

```text
...
running 5 tests
test composition::velocity_composition ... ok
test deploy::tests::a_dropped_call_is_recorded_as_unknown ... ok
test deploy::tests::the_lines_are_shown_and_the_answer_is_recorded ... ok
test deploy::tests::a_stop_that_comes_first_changes_nothing ... ok
test deploy::tests::a_lost_connection_leaves_the_deploy_unresolved ... ok
...
verification=passed review=available
...
ran=1 reused=0 failed=0
next: continue
...
```

The last lines name `tokio`: `main` uses it, and the check does not know what it does there. That is
only reported until you accept the project. [Use a crate](use-a-crate.md) says how to answer it.

Each test that calls the monitor is also recorded as a trace. Print them, and find the one with the
lost connection:

```sh
cargo velocity show .velocity-store shipper
```

```text
...
== monitor.deploy.tests.a_lost_connection_leaves_the_deploy_unresolved (not approved) b364096c559a3735426f78c5c92b1738a5a5404f34c5ed41b9bee3531ace8aa3
#1 deploy.run.v1 on Deploy.deploy.host [ScriptedHost Replay] capability=deploy.run approval=none -> unknown: connection lost
    state Idle -> ?
    in  {"version":"v2"}
#2 deploy.run.v1 on Deploy.deploy.host [ScriptedHost Replay] capability=deploy.run approval=none -> denied: ReconciliationRequired
    state ? -> ?
    in  {"version":"v2"}
#3 deploy.look.v1 on Probe.deploy.host [ScriptedHost Replay] capability=deploy.look approval=none -> applied
    in  {}
    out "v2"
...
```

`Idle -> ?` is the state after an unknown outcome. Entry 2 was refused because of it. Entry 3 went
through, because `Probe` is another component.

## 7. Run it, then stop it

```sh
cargo run -q -- v1
```

```text
  building v1
  copying files
  switching traffic
  v1 is live
settled: v1 is live
```

Now deploy `v2` and press Ctrl-C after the second line:

```sh
cargo run -q -- v2
```

```text
  building v2
  copying files
^Csettled: transition outcome unknown: stopped while the script was running
waiting on entry 2
live now: v1
```

This time it was stopped before the switch, and `v1` is still live. Try to go on as if nothing had
happened:

```sh
cargo run -q -- v3
```

```text
settled: transition denied: ReconciliationRequired
waiting on entry 2
live now: v1
```

No line of the script ran. Entry 2 is in the way, and it stays there after a restart, because the
ledger is on disk.

## 8. Reconcile

What a later call gets depends on which one it is:

| call | answer |
|---|---|
| the same request again, with the same request ID | the recorded `unknown`. Nothing runs |
| a new request to `Deploy` | denied: `ReconciliationRequired` |
| a request to another component | decided as usual |
| a request whose [guard](rules-between-components.md) asks about `Deploy` | denied, since no one knows its state |

There is no call that turns an unknown into a known one. Velocity cannot check the world for you, and
a program that could clear the entry itself would not be held by it. So a person does three things:

1. **Look.** Here `Probe` says `live now: v1`. Use something that reads the real system, not
   something the stopped call left behind. Looking is recorded, and it settles nothing.
2. **Put the world right,** if what you found is not what you want.
3. **Start a new ledger and keep the old one.** The new one starts in the initial state, here
   `Idle`. That is fine for `Deploy`, whose transition may start from either state. In a component
   where the initial state would not be true, bring the world back to it first.

```sh
mv ledger ledger-before
cargo run -q -- v2
```

```text
  building v2
  copying files
  switching traffic
  v2 is live
settled: v2 is live
```

Keep `ledger-before`. It is the only record of what was tried. When the rules of the program change as
well, a ledger can be
[carried forward](go-to-production.md#4-decide-what-happens-when-the-rules-change) instead of replaced.

> **Agent:** Do not delete or move a ledger to get past `ReconciliationRequired`. Report the entry
> and what the look found, and let a person decide.

## What goes wrong

**The call panics with "was called outside the monitor".** The binding was used from a task the
transition started with `tokio::spawn`. The port is open only while the transition itself is running.
Keep the work in the same future, with `select!` or `join!`, as `ScriptHost` does.

**A second run prints the first run's answer and runs nothing, or is denied with
`IdempotencyConflict`.** The request ID was used before. With the same input the monitor takes it for a
retry, and with another input it refuses. Name each session after something that changes, as `main`
does with the ledger's length.

**Ctrl-C ends the program at once.** The signal was not awaited in the loop. The ledger then has no
entry for that call, as after `kill -9`.

**The stop arrives only after a long wait.** Something in the work is not inside the `select!` that
watches `stop`. A call that blocks the thread, such as `std::thread::sleep`, has the same effect.

**The caller dropped the call and the record says `transition interrupted before settlement`.** That is
the record doing its job. A dropped call is unknown, and the component is held like after any other.
Prefer asking the work to stop: the binding then gets to say what it knows.

**A dropped call left no record.** It was dropped before it was ever awaited, so it never began.

## Next

- A larger program that streams from a provider and retries:
  [`examples/streaming`](../../examples/streaming/README.md).
- What states are and what the check finds in them: [State contracts](state.md).
- Where the ledger should live, and how it goes on when the rules change:
  [Go to production](go-to-production.md).
