//! One native async Velocity transition, with a bounded preview stream.
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use velocity::{
    Binding, CompositionDescriptor, LocalTransitionMonitor, PortFailure, Session, binding,
    component,
};

type ResultStream = Result<String, PortFailure>;
trait Stream {
    fn run(&self, ui: &Ui) -> impl Future<Output = ResultStream> + Send;
}

struct Ui {
    progress: mpsc::Sender<String>,
    cancel: std::sync::Mutex<Option<oneshot::Receiver<()>>>,
}

impl Ui {
    // The terminal can disappear or cancel even while the progress queue is full.
    async fn drive(&self, io: impl Future<Output = ResultStream>) -> ResultStream {
        let mut cancel = self
            .cancel
            .lock()
            .unwrap()
            .take()
            .ok_or("already started")?;
        {
            tokio::select! {
                biased;
                _ = &mut cancel => Err("cancelled".into()),
                _ = tokio::time::sleep(Duration::from_secs(5)) => Err("deadline".into()),
                result = io => result,
            }
        }
    }
}

#[component(id = "Runner")]
struct Runner<S> {
    #[port("stream")]
    stream: S,
    ui: Ui,
}

#[component]
impl<S: Stream> Runner<S> {
    #[transition(
        id = "stream.run.v1",
        port = "stream",
        policy = "stream.run",
        capability = "stream.run"
    )]
    async fn run(&self) -> Result<String, PortFailure> {
        self.stream.run(&self.ui).await
    }
}

#[binding(port = "stream", mode = "replay")]
struct Tokens;

#[binding]
impl Stream for Tokens {
    async fn run(&self, ui: &Ui) -> ResultStream {
        ui.drive(async {
            let mut output = String::new();
            for token in ["one", " two", " three"] {
                ui.progress.send(token.into()).await.map_err(|_| "closed")?;
                output.push_str(token);
            }
            Ok(output)
        })
        .await
    }
}

fn composition<S: Stream + Binding>() -> CompositionDescriptor {
    CompositionDescriptor::new("streaming", &velocity::policies!()).with::<Runner<S>>()
}

/// What `cargo velocity check` tracks. `check` reads it from the test binary.
#[velocity::composition]
fn tracked() -> CompositionDescriptor {
    composition::<Tokens>()
}

type Worker = tokio::task::JoinHandle<(
    LocalTransitionMonitor,
    Result<String, velocity::TransitionError>,
)>;

fn start<S: Stream + Binding + Send + Sync + 'static>(
    stream: S,
) -> (mpsc::Receiver<String>, oneshot::Sender<()>, Worker) {
    let (progress, rx) = mpsc::channel(1);
    let (tx, cancel) = oneshot::channel();
    let worker = tokio::spawn(async move {
        let mut monitor =
            LocalTransitionMonitor::new(&composition::<S>(), velocity::policies!()).unwrap();
        let mut session = Session::new("demo", "streaming@1");
        let invocation = session.invocation(&monitor, "run");
        let runner = Runner {
            stream,
            ui: Ui {
                progress,
                cancel: std::sync::Mutex::new(Some(cancel)),
            },
        };
        let result = runner
            .run(&mut monitor, &invocation)
            .await
            .map(|r| r.output);
        (monitor, result)
    });
    (rx, tx, worker)
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    if std::env::args().nth(1).as_deref() == Some("--composition") {
        println!("{}", tracked().to_json());
        return;
    }
    let (mut chunks, _cancel, worker) = start(Tokens);
    while let Some(chunk) = chunks.recv().await {
        println!("preview {chunk:?}");
    }
    let (_monitor, result) = worker.await.unwrap();
    println!("settled {result:?}");
}

#[cfg(test)]
mod tests {
    use super::*;
    use velocity::{TransitionError, TransitionMonitor};

    #[tokio::test]
    async fn generated_stream_contract() {
        let c = composition::<Tokens>();
        let policies = velocity::policies!();
        let suite = velocity_test::Suite::new(&c, &policies, "Runner").unwrap();
        let coverage = suite
            .verify(
                || {
                    // Keep both ends alive and leave room for exactly one successful stream.
                    let (progress, rx) = mpsc::channel(3);
                    let (tx, cancel) = oneshot::channel();
                    (
                        Runner {
                            stream: Tokens,
                            ui: Ui {
                                progress,
                                cancel: std::sync::Mutex::new(Some(cancel)),
                            },
                        },
                        rx,
                        tx,
                    )
                },
                async |fixture, _, monitor, call| {
                    fixture.0.run(monitor, call).await.map(|r| r.evidence)
                },
            )
            .await
            .unwrap();
        assert_eq!(
            (coverage.applied, coverage.retries, coverage.budget),
            (1, 1, 1)
        );
    }

    #[binding(port = "stream", mode = "replay")]
    struct Script(velocity_test::ReplayStream);

    #[binding]
    impl Stream for Script {
        async fn run(&self, ui: &Ui) -> ResultStream {
            self.0
                .play(|text| async move {
                    ui.progress
                        .send(text)
                        .await
                        .map_err(|_| PortFailure::from("closed"))
                })
                .await
        }
    }

    #[tokio::test]
    async fn scripted_pause_is_cancelled_after_the_first_chunk() {
        let script = velocity_test::ReplayStream::default()
            .emit("prefix")
            .stall();
        let (progress, mut chunks) = mpsc::channel(1);
        let (_tx, rx) = oneshot::channel();
        let runner = Runner {
            stream: Script(script),
            ui: Ui {
                progress,
                cancel: std::sync::Mutex::new(Some(rx)),
            },
        };
        let mut monitor =
            LocalTransitionMonitor::new(&composition::<Script>(), velocity::policies!()).unwrap();
        let call = Session::new("script", "streaming@1").invocation(&monitor, "run");
        velocity_test::interrupt(runner.run(&mut monitor, &call)).unwrap();
        assert_eq!(chunks.try_recv().unwrap(), "prefix");
        assert!(matches!(
            monitor.events()[0].outcome,
            velocity::Outcome::Unknown { .. }
        ));
        assert!(matches!(
            runner.run(&mut monitor, &call).await,
            Err(TransitionError::Unknown { .. })
        ));
        assert_eq!(monitor.events().len(), 1);
        assert!(chunks.try_recv().is_err());
    }

    #[tokio::test]
    async fn partial_stream_disconnect_is_unknown() {
        let script = velocity_test::ReplayStream::default()
            .emit("partial")
            .fail(PortFailure::Unknown("disconnected".into()));
        let (mut chunks, _cancel, worker) = start(Script(script));
        assert_eq!(chunks.recv().await.as_deref(), Some("partial"));
        let (m, result) = worker.await.unwrap();
        assert!(matches!(result, Err(TransitionError::Unknown { .. })));
        assert_eq!(m.state_version(), 0);
    }

    #[cfg(unix)]
    #[binding(port = "stream", mode = "production")]
    struct Echo;

    #[cfg(unix)]
    #[binding]
    impl Stream for Echo {
        async fn run(&self, ui: &Ui) -> ResultStream {
            use std::process::Stdio;
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            // Keep the child outside the cancellable future so cleanup can be awaited.
            let mut running = None;
            let result = ui
                .drive(async {
                    let child = running.insert(
                        tokio::process::Command::new("/bin/cat")
                            .stdin(Stdio::piped())
                            .stdout(Stdio::piped())
                            .kill_on_drop(true)
                            .spawn()
                            .map_err(|e| e.to_string())?,
                    );
                    let input = child.stdin.as_mut().unwrap();
                    input.write_all(b"x").await.map_err(|e| e.to_string())?;
                    let byte = child
                        .stdout
                        .as_mut()
                        .unwrap()
                        .read_u8()
                        .await
                        .map_err(|e| e.to_string())?;
                    ui.progress
                        .send(char::from(byte).to_string())
                        .await
                        .map_err(|_| "closed")?;
                    // cat waits for more input until cancelled.
                    std::future::pending().await
                })
                .await;
            let Some(mut child) = running else {
                return result;
            };
            // This fixed command has no descendants or persistent side effects.
            match tokio::time::timeout(Duration::from_secs(2), child.kill()).await {
                Ok(Ok(())) if child.id().is_none() => result,
                _ => Err(PortFailure::Unknown("child exit unconfirmed".into())),
            }
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn cancel_reaps_child_before_settlement() {
        let (mut chunks, cancel, worker) = start(Echo);
        assert_eq!(chunks.recv().await.unwrap(), "x");
        cancel.send(()).unwrap();
        let (monitor, result) = worker.await.unwrap();
        assert!(matches!(result,Err(TransitionError::Rejected{reason,..}) if reason=="cancelled"));
        assert_eq!(monitor.state_version(), 0);
    }

    #[tokio::test]
    async fn stream_settles_once() {
        let (mut chunks, _cancel, worker) = start(Tokens);
        let mut preview = String::new();
        while let Some(chunk) = chunks.recv().await {
            preview.push_str(&chunk);
        }
        let (monitor, result) = worker.await.unwrap();
        assert_eq!(preview, "one two three");
        assert_eq!(result.unwrap(), preview);
        assert_eq!(monitor.state_version(), 1);
    }

    #[tokio::test]
    async fn cancellation_interrupts_backpressure() {
        let (mut chunks, cancel, worker) = start(Tokens);
        assert_eq!(chunks.recv().await.unwrap(), "one");
        cancel.send(()).unwrap();
        let (monitor, result) = worker.await.unwrap();
        assert!(matches!(result,Err(TransitionError::Rejected{reason,..}) if reason=="cancelled"));
        assert_eq!(monitor.state_version(), 0);
    }
}
