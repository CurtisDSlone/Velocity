//! Deterministic dependency bindings for Velocity component tests.
// file-kw: mock fake stub replay stream test double

use serde::Serialize;
use velocity::{BoundPort, binding};

#[derive(Clone, Debug, Serialize)]
pub struct SignInput {
    pub key: String,
    pub message: String,
}

pub trait Signer: BoundPort<SignInput, String, String> {}

impl<T: BoundPort<SignInput, String, String>> Signer for T {}

#[binding(port = "crypto.signer", mode = "fake")]
pub struct FakeSigner;

#[binding]
impl BoundPort<SignInput, String, String> for FakeSigner {
    fn execute(&self, input: &SignInput) -> Result<String, String> {
        Ok(format!("fake-signature:{}:{}", input.key, input.message))
    }
}

#[binding(
    port = "crypto.signer",
    mode = "known-vector",
    features = "ed25519-release-vector-v1"
)]
pub struct KnownVectorSigner {
    key: String,
    message: String,
    signature: String,
}

impl KnownVectorSigner {
    pub fn ed25519_release_vector() -> Self {
        Self {
            key: "release-key".into(),
            message: "artifact-a".into(),
            signature: "vector-signature-a".into(),
        }
    }
}

#[binding]
impl BoundPort<SignInput, String, String> for KnownVectorSigner {
    fn execute(&self, input: &SignInput) -> Result<String, String> {
        if input.key == self.key && input.message == self.message {
            Ok(self.signature.clone())
        } else {
            Err("known-vector mismatch".into())
        }
    }
}

mod scenarios;
pub use scenarios::{Case, Coverage, Suite};

/// A deterministic stream. The end can succeed, fail after a prefix, or wait
/// until the caller cancels. No task, clock, transport or runtime is required.
#[derive(Clone, Debug, Default)]
pub struct ReplayStream {
    chunks: Vec<String>,
    end: End,
}

#[derive(Clone, Debug, Default)]
enum End {
    #[default]
    Complete,
    Fail(velocity::PortFailure),
    Stall,
}

impl ReplayStream {
    #[must_use]
    pub fn emit(mut self, chunk: impl Into<String>) -> Self {
        self.chunks.push(chunk.into());
        self
    }

    #[must_use]
    pub fn fail(mut self, error: velocity::PortFailure) -> Self {
        self.end = End::Fail(error);
        self
    }

    #[must_use]
    pub fn stall(mut self) -> Self {
        self.end = End::Stall;
        self
    }

    pub async fn play<F: Future<Output = Result<(), velocity::PortFailure>>>(
        &self,
        mut send: impl FnMut(String) -> F,
    ) -> Result<String, velocity::PortFailure> {
        let mut output = String::new();
        for chunk in &self.chunks {
            send(chunk.clone()).await?;
            output.push_str(chunk);
        }
        match &self.end {
            End::Complete => Ok(output),
            End::Fail(error) => Err(error.clone()),
            End::Stall => std::future::pending().await,
        }
    }
}

/// Poll exactly once and drop the owned future while suspended. Use a controlled
/// fixture that must suspend. A ready result means cancellation was never tested.
pub fn interrupt<F: Future>(future: F) -> Result<(), String> {
    use std::task::{Context, Waker};
    let mut future = std::pin::pin!(future);
    if future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
        .is_ready()
    {
        return Err("expected suspension before cancellation, but the operation completed".into());
    }
    Ok(())
}
