use velocity::{BindingMode, CompositionDescriptor, Policy, component};
use velocity_test::{FakeSigner, ReplayStream, SignInput, Signer, Suite, interrupt};

#[component(id = "Desk")]
struct Desk<S> {
    #[port("crypto.signer")]
    signer: S,
}
#[component]
impl<S: Signer> Desk<S> {
    #[transition(
        id = "sign.v1",
        port = "crypto.signer",
        capability = "sign",
        policy = "sign"
    )]
    fn sign(&self, input: SignInput) -> Result<String, String> {
        self.signer.execute(&input)
    }
}

fn policy() -> Policy {
    Policy {
        id: "sign".into(),
        transition: "sign.v1".into(),
        capability: "sign".into(),
        required_approval: Some("editor".into()),
        request_limit: Some(3),
        hashes_only: true,
        approval_unless: Vec::new(),
        denied_when: Vec::new(),
    }
}

#[tokio::test]
async fn derives_approval_and_real_limit_from_fixture_policy() {
    let policies = [policy()];
    let c = CompositionDescriptor::new("desk", &policies).with::<Desk<FakeSigner>>();
    let suite = Suite::new(&c, &policies, "Desk")
        .unwrap()
        .with_budget_steps(2);
    let counts = suite
        .verify(
            || Desk { signer: FakeSigner },
            async |app, _, monitor, call| {
                app.sign(
                    monitor,
                    call,
                    SignInput {
                        key: "fixture".into(),
                        message: "example".into(),
                    },
                )
                .map(|r| r.evidence)
            },
        )
        .await
        .unwrap();
    assert_eq!((counts.approval, counts.stale, counts.applied), (1, 1, 1));
    assert_eq!((counts.budget_setup_calls, counts.budget), (2, 1));
}

#[test]
fn refuses_production_and_missing_policies() {
    let mut c = CompositionDescriptor::new("desk", &[policy()]).with::<Desk<FakeSigner>>();
    assert!(Suite::new(&c, &[], "Desk").is_err());
    c.bindings[0].mode = BindingMode::Production;
    assert!(Suite::new(&c, &[policy()], "Desk").is_err());
}

#[tokio::test]
async fn replay_is_repeatable_and_a_ready_future_is_not_cancellation() {
    let script = ReplayStream::default().emit("a").emit("b");
    for _ in 0..2 {
        assert_eq!(script.play(|_| async { Ok(()) }).await.unwrap(), "ab");
    }
    assert!(interrupt(script.play(|_| async { Ok(()) })).is_err());
}

mod reads {
    use velocity::{CompositionDescriptor, binding, compile_policy_yaml, component, state};
    use velocity_test::Suite;

    pub trait Shelf {
        fn look(&self) -> Result<u32, String>;
        fn put(&self) -> Result<(), String>;
    }

    #[binding(port = "shelf", mode = "fake")]
    pub struct FakeShelf;

    #[binding]
    impl Shelf for FakeShelf {
        fn look(&self) -> Result<u32, String> {
            Ok(3)
        }
        fn put(&self) -> Result<(), String> {
            Ok(())
        }
    }

    #[state(initial = Empty)]
    pub enum Phase {
        Empty,
        Full,
    }

    #[component(id = "Stock")]
    pub struct Stock<S> {
        #[port("shelf")]
        shelf: S,
    }

    #[component(state = Phase)]
    impl<S: Shelf> Stock<S> {
        #[transition(
            id = "look.v1",
            port = "shelf",
            policy = "look",
            capability = "look",
            kind = "read"
        )]
        fn look(&self) -> Result<u32, String> {
            self.shelf.look()
        }

        #[transition(id = "fill.v1", port = "shelf", policy = "fill", capability = "fill", from = [Empty], to = Full)]
        fn fill(&self) -> Result<(), String> {
            self.shelf.put()
        }

        #[transition(id = "clear.v1", port = "shelf", policy = "clear", capability = "clear", from = [Full], to = Empty)]
        fn clear(&self) -> Result<(), String> {
            self.shelf.put()
        }
    }

    #[tokio::test]
    async fn a_read_is_expected_to_apply_in_every_state_without_a_version_advance() {
        let policies: Vec<_> = ["look", "fill", "clear"]
            .iter()
            .map(|name| {
                let yaml = format!(
                    "version: v1\npolicies:\n  - id: {name}\n    transition: {name}.v1\n    capabilities: [{name}]\n"
                );
                compile_policy_yaml(&yaml).unwrap().policy
            })
            .collect();
        let composition = CompositionDescriptor::new("stock", &policies).with::<Stock<FakeShelf>>();
        let suite = Suite::new(&composition, &policies, "Stock").unwrap();
        // Two states by three transitions; the read applies in both.
        let applied = suite
            .cases()
            .iter()
            .filter(|case| case.expected.is_ok())
            .count();
        assert_eq!((suite.cases().len(), applied), (6, 4));
        let counts = suite
            .verify(
                || Stock { shelf: FakeShelf },
                async |app, id, monitor, call| match id {
                    "look.v1" => app.look(monitor, call).map(|r| r.evidence),
                    "fill.v1" => app.fill(monitor, call).map(|r| r.evidence),
                    _ => app.clear(monitor, call).map(|r| r.evidence),
                },
            )
            .await
            .unwrap();
        // No policy sets a limit, so there is no budget to probe.
        assert_eq!(
            (counts.applied, counts.invalid_state, counts.budget),
            (4, 2, 0)
        );
        assert_eq!((counts.stale, counts.retries, counts.conflicts), (6, 4, 4));
    }
}
