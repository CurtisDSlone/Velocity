use velocity::{
    CompositionDescriptor, DispatchMode, Invocation, Lifecycle, PortDescriptor,
    StoreTransitionMonitor, ThreadSafety, compile_policy_yaml, component,
};
use velocity_store::Store;
use velocity_test::{KnownVectorSigner, SignInput, Signer};

#[component(id = "ReleaseService")]
struct ReleaseService<S> {
    #[port("crypto.signer")]
    signer: S,
}

#[component]
impl<S: Signer> ReleaseService<S> {
    fn new(signer: S) -> Self {
        Self { signer }
    }

    /// Signs a release artifact with the release key.
    #[transition(
        id = "release.sign.v1",
        port = "crypto.signer",
        policy = "release.sign",
        capability = "crypto.sign"
    )]
    fn sign_release(&self, artifact: &str) -> Result<String, String> {
        self.signer.execute(&SignInput {
            key: "release-key".into(),
            message: artifact.into(),
        })
    }
}

/// The composition root: which implementation each component port uses. `cargo velocity check`
/// reads it from the test binary.
#[velocity::composition]
fn composition() -> CompositionDescriptor {
    CompositionDescriptor {
        id: "bootstrap-release".into(),
        components: vec![ReleaseService::<KnownVectorSigner>::velocity_component()],
        ports: vec![PortDescriptor {
            id: "crypto.signer".into(),
            contract: "Signer".into(),
            dispatch: DispatchMode::Static,
            lifecycle: Lifecycle::Transient,
            thread_safety: ThreadSafety::SendSync,
        }],
        bindings: vec![KnownVectorSigner::velocity_binding(
            ReleaseService::<KnownVectorSigner>::VELOCITY_COMPONENT_ID,
        )],
        policy_hash: "release-sign-policy-v1".into(),
        guards: Vec::new(),
    }
}

/// The first release on a store. Running the app again retries the same request, so the monitor
/// replays the recorded receipt instead of signing twice.
fn first_release(approval: Option<&str>) -> Invocation {
    Invocation {
        request_id: "release-artifact-a".into(),
        idempotency_key: "release-artifact-a".into(),
        artifact: "artifact-a".into(),
        approval: approval.map(str::to_owned),
        expected_state_version: 0,
    }
}

fn main() {
    // The composition as JSON, for a person to read.
    if std::env::args().any(|arg| arg == "--composition") {
        println!("{}", composition().to_json());
        return;
    }
    let store_dir = std::env::args()
        .skip(1)
        .find_map(|arg| arg.strip_prefix("--store=").map(str::to_owned))
        .unwrap_or_else(|| ".velocity-store".into());
    let store = Store::open(&store_dir).expect("open Velocity store");
    let expected = store
        .read_ref("composition/current")
        .expect("read composition ref");
    composition()
        .select(&store, expected.as_ref())
        .expect("select composition");

    let compiled = compile_policy_yaml(include_str!("../../../policies/release.sign.yaml"))
        .expect("checked-in policy must compile");
    let mut monitor = StoreTransitionMonitor::open(&store_dir, vec![compiled.policy])
        .expect("open store-backed monitor");
    let releases = ReleaseService::new(KnownVectorSigner::ed25519_release_vector());
    let receipt = releases
        .sign_release(
            &mut monitor,
            &first_release(Some("release-manager")),
            "artifact-a",
        )
        .expect("sign release");
    monitor.verify_store().expect("verify transition evidence");
    println!(
        "signature={}\nbinding={}\nevidence_sequence={}\nevent_hash={}",
        receipt.output,
        receipt.binding.implementation,
        receipt.evidence.sequence,
        receipt.evidence.event_hash
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use velocity::{Denial, LocalTransitionMonitor, TransitionError};

    #[test]
    fn known_vector_signing_runs_only_after_approval() {
        let compiled = compile_policy_yaml(include_str!("../../../policies/release.sign.yaml"))
            .expect("checked-in policy must compile");
        let mut monitor = LocalTransitionMonitor::new(&composition(), vec![compiled.policy])
            .expect("valid composition and policy");
        let releases = ReleaseService::new(KnownVectorSigner::ed25519_release_vector());
        let mut unapproved = first_release(None);
        unapproved.request_id = "release-unapproved".into();
        unapproved.idempotency_key = "release-unapproved".into();
        assert!(matches!(
            releases.sign_release(&mut monitor, &unapproved, "artifact-a"),
            Err(TransitionError::Denied {
                reason: Denial::Approval,
                ..
            })
        ));
        let receipt = releases
            .sign_release(
                &mut monitor,
                &first_release(Some("release-manager")),
                "artifact-a",
            )
            .expect("approved signing");
        assert_eq!(receipt.output, "vector-signature-a");
        assert_eq!(receipt.binding.implementation, "KnownVectorSigner");
    }
}
