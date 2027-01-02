//! The attributes, exercised the way an application uses them.

use serde::{Deserialize, Serialize};
use std::cell::Cell;
use velocity::{
    BindingMode, CompositionDescriptor, Denial, DispatchMode, Invocation, Lifecycle,
    LocalTransitionMonitor, Policy, PortDescriptor, PortFailure, ThreadSafety, TransitionError,
    TransitionSpec, binding, component,
};

#[binding(port = "ledger.writer", mode = "fake", features = "in-memory")]
struct MemoryLedger {
    writes: Cell<u64>,
}

#[binding(
    port = "ledger.writer",
    mode = "production",
    crate_name = "some-ledger-sdk",
    crate_version = "4.2.0",
    dispatch = "dynamic",
    lifecycle = "singleton",
    thread_safety = "send"
)]
struct SdkLedger;

// Inherent implementations are guarded just like trait implementations.
#[binding]
impl MemoryLedger {
    async fn wait_for_write(&self) {
        std::future::pending::<()>().await
    }
}

#[test]
#[should_panic(expected = "outside the monitor")]
fn suspended_binding_rechecks_authority_on_resume() {
    use std::task::{Context, Waker};
    let ledger = MemoryLedger {
        writes: Cell::new(0),
    };
    let mut write = std::pin::pin!(ledger.wait_for_write());
    let mut cx = Context::from_waker(Waker::noop());
    velocity::outside_monitor("ledger.writer", || {
        assert!(write.as_mut().poll(&mut cx).is_pending());
    });
    let _ = write.as_mut().poll(&mut cx);
}

#[binding]
impl SdkLedger {}

#[derive(Debug, Deserialize, PartialEq, Serialize)]
struct Posted {
    account: String,
    cents: u64,
}

#[component]
struct Ledger {
    #[port("ledger.writer")]
    writer: MemoryLedger,
    #[allow(dead_code)]
    label: String,
}

#[component]
impl Ledger {
    fn new() -> Self {
        Self {
            writer: MemoryLedger {
                writes: Cell::new(0),
            },
            label: "test".into(),
        }
    }

    /// Posts an amount to an account.
    #[transition(
        id = "ledger.post.v1",
        port = "ledger.writer",
        policy = "ledger.post",
        capability = "ledger.write"
    )]
    pub fn post(&self, account: String, cents: u64) -> Result<Posted, PortFailure> {
        if cents == 0 {
            return Err(PortFailure::Rejected("nothing to post".into()));
        }
        if account == "offline" {
            Err(PortFailure::Unknown("ledger timed out".into()))?;
        }
        self.writer.writes.set(self.writer.writes.get() + 1);
        // The body may consume its arguments: the input was recorded before it ran.
        Ok(Posted { account, cents })
    }

    #[velocity::transition(
        id = "ledger.close.v1",
        port = "ledger.writer",
        policy = "ledger.close",
        capability = "ledger.write"
    )]
    fn close(&self) -> Result<bool, String> {
        Ok(true)
    }
}

fn composition() -> CompositionDescriptor {
    CompositionDescriptor {
        id: "ledger-test".into(),
        components: vec![Ledger::velocity_component()],
        ports: vec![PortDescriptor {
            id: "ledger.writer".into(),
            contract: "LedgerWriter".into(),
            dispatch: DispatchMode::Static,
            lifecycle: Lifecycle::Transient,
            thread_safety: ThreadSafety::SendSync,
        }],
        bindings: vec![MemoryLedger::velocity_binding(
            Ledger::VELOCITY_COMPONENT_ID,
        )],
        policy_hash: "ledger-policy-v1".into(),
        guards: Vec::new(),
    }
}

fn monitor() -> LocalTransitionMonitor {
    LocalTransitionMonitor::new(
        &composition(),
        vec![Policy {
            id: "ledger.post".into(),
            transition: "ledger.post.v1".into(),
            capability: "ledger.write".into(),
            required_approval: Some("treasurer".into()),
            request_limit: Some(5),
            hashes_only: false,
            approval_unless: Vec::new(),
            denied_when: Vec::new(),
        }],
    )
    .expect("valid composition and policy")
}

fn invocation(key: &str, approval: Option<&str>, expected_state_version: u64) -> Invocation {
    Invocation {
        request_id: key.into(),
        idempotency_key: key.into(),
        artifact: "ledger-build-1".into(),
        approval: approval.map(str::to_owned),
        expected_state_version,
    }
}

#[test]
fn component_attributes_emit_descriptors() {
    assert_eq!(Ledger::VELOCITY_COMPONENT_ID, "Ledger");
    assert_eq!(Ledger::VELOCITY_PORTS, ["ledger.writer"]);
    assert_eq!(
        Ledger::VELOCITY_TRANSITION_POST,
        TransitionSpec {
            id: "ledger.post.v1",
            component: "Ledger",
            port: "ledger.writer",
            policy: "ledger.post",
            capability: "ledger.write",
        }
    );
    let descriptor = Ledger::velocity_component();
    assert_eq!(descriptor.required_ports, ["ledger.writer"]);
    assert_eq!(
        descriptor.transitions,
        ["ledger.post.v1", "ledger.close.v1"]
    );
}

#[test]
fn binding_attribute_records_the_implementation_and_its_crate() {
    let fake = MemoryLedger::velocity_binding("Ledger");
    assert_eq!(fake.component, "Ledger");
    assert_eq!(fake.port, "ledger.writer");
    assert_eq!(fake.implementation, "MemoryLedger");
    assert_eq!(fake.crate_name, env!("CARGO_PKG_NAME"));
    assert_eq!(fake.crate_version, env!("CARGO_PKG_VERSION"));
    assert_eq!(fake.feature_hash, "in-memory");
    assert_eq!(fake.mode, BindingMode::Fake);
    assert_eq!(fake.thread_safety, ThreadSafety::SendSync);

    let sdk = SdkLedger::velocity_binding("Ledger");
    assert_eq!(sdk.crate_name, "some-ledger-sdk");
    assert_eq!(sdk.crate_version, "4.2.0");
    assert_eq!(sdk.mode, BindingMode::Production);
    assert_eq!(sdk.dispatch, DispatchMode::Dynamic);
    assert_eq!(sdk.lifecycle, Lifecycle::Singleton);
    assert_eq!(sdk.thread_safety, ThreadSafety::Send);
}

#[test]
fn woven_transition_runs_its_body_only_when_the_monitor_allows_it() {
    let ledger = Ledger::new();
    let mut monitor = monitor();

    let denied = ledger.post(
        &mut monitor,
        &invocation("post-1", None, 0),
        "ops".into(),
        500,
    );
    assert!(matches!(
        denied,
        Err(TransitionError::Denied {
            reason: Denial::Approval,
            ..
        })
    ));
    assert_eq!(ledger.writer.writes.get(), 0);

    let approved = invocation("post-2", Some("treasurer"), 0);
    let receipt = ledger
        .post(&mut monitor, &approved, "ops".into(), 500)
        .expect("approved post applies");
    assert_eq!(
        receipt.output,
        Posted {
            account: "ops".into(),
            cents: 500
        }
    );
    assert_eq!(receipt.binding.implementation, "MemoryLedger");
    assert_eq!(receipt.evidence.state_version, 1);

    // The same request replays its receipt, decoding the recorded output.
    let replayed = ledger
        .post(&mut monitor, &approved, "ops".into(), 500)
        .expect("retry replays");
    assert_eq!(replayed, receipt);
    assert_eq!(ledger.writer.writes.get(), 1);
}

#[test]
fn woven_transition_binds_its_arguments_into_the_evidence() {
    let ledger = Ledger::new();
    let mut monitor = monitor();
    let request = invocation("post-1", Some("treasurer"), 0);
    let first = ledger
        .post(&mut monitor, &request, "ops".into(), 500)
        .expect("first post applies");
    // Same idempotency key, different amount: a conflict, not a replay.
    let changed = ledger.post(&mut monitor, &request, "ops".into(), 900);
    assert!(matches!(
        changed,
        Err(TransitionError::Denied {
            reason: Denial::IdempotencyConflict,
            ..
        })
    ));
    let second = ledger
        .post(
            &mut monitor,
            &invocation("post-2", Some("treasurer"), 1),
            "ops".into(),
            900,
        )
        .expect("second post applies");
    assert_ne!(first.input_hash, second.input_hash);
    assert_eq!(ledger.writer.writes.get(), 2);
}

#[test]
fn woven_transition_settles_early_returns_and_question_marks() {
    let ledger = Ledger::new();
    let mut monitor = monitor();
    let rejected = ledger.post(
        &mut monitor,
        &invocation("post-1", Some("treasurer"), 0),
        "ops".into(),
        0,
    );
    assert!(matches!(
        rejected,
        Err(TransitionError::Rejected { reason, .. }) if reason == "nothing to post"
    ));
    let unknown = ledger.post(
        &mut monitor,
        &invocation("post-2", Some("treasurer"), 0),
        "offline".into(),
        500,
    );
    assert!(matches!(unknown, Err(TransitionError::Unknown { .. })));
    assert_eq!(ledger.writer.writes.get(), 0);
    assert_eq!(monitor.events().len(), 2);
}

#[test]
fn transition_without_a_policy_is_denied() {
    let ledger = Ledger::new();
    let mut monitor = monitor();
    let closed = ledger.close(&mut monitor, &invocation("close-1", Some("treasurer"), 0));
    assert!(matches!(
        closed,
        Err(TransitionError::Denied {
            reason: Denial::UnknownTransition,
            ..
        })
    ));
}

/// Names declared once as constants, so nothing retypes them.
mod exported_names {
    pub const PORT: &str = "clock.source";
    pub const TRANSITION: &str = "clock.read.v1";
    pub const POLICY: &str = "clock.read";
    pub const CAPABILITY: &str = "clock.read";
}

#[binding(port = exported_names::PORT, mode = "fake")]
struct FixedClock;

#[binding]
impl FixedClock {}

#[component]
struct Timekeeper {
    #[port(exported_names::PORT)]
    #[allow(dead_code)]
    clock: FixedClock,
}

#[component]
impl Timekeeper {
    #[transition(
        id = exported_names::TRANSITION,
        port = exported_names::PORT,
        policy = exported_names::POLICY,
        capability = exported_names::CAPABILITY
    )]
    fn now(&self) -> Result<u64, String> {
        let _clock = &self.clock;
        Ok(42)
    }
}

#[component]
struct Wide {
    #[port(exported_names::PORT)]
    #[allow(dead_code)]
    clock: FixedClock,
}

#[component]
impl Wide {
    /// Six parameters and `self` are within Clippy's limit of seven as written. Weaving adds the
    /// monitor and the invocation, and `cargo clippy -- -D warnings` must still pass.
    #[transition(
        id = "clock.wide.v1",
        port = exported_names::PORT,
        policy = "clock.wide",
        capability = "clock.wide"
    )]
    fn sum(&self, a: u64, b: u64, c: u64, d: u64, e: u64, f: u64) -> Result<u64, String> {
        let _clock = &self.clock;
        Ok(a + b + c + d + e + f)
    }
}

#[test]
fn a_transition_within_the_argument_limit_as_written_stays_within_it_once_woven() {
    assert_eq!(Wide::velocity_component().transitions, ["clock.wide.v1"]);
}

#[test]
fn attribute_names_can_be_constants() {
    assert_eq!(Timekeeper::VELOCITY_PORTS, ["clock.source"]);
    let spec = Timekeeper::VELOCITY_TRANSITION_NOW;
    assert_eq!(
        (spec.id, spec.port, spec.policy, spec.capability),
        ("clock.read.v1", "clock.source", "clock.read", "clock.read")
    );
    assert_eq!(
        FixedClock::velocity_binding("Timekeeper").port,
        "clock.source"
    );
    assert_eq!(
        Timekeeper::velocity_component().transitions,
        ["clock.read.v1"]
    );
}

mod by_type {
    use velocity::{CompositionDescriptor, Policy, compile_policy_yaml};

    pub trait Mail {
        fn send(&self, to: &str) -> Result<String, String>;
    }

    #[velocity::binding(port = "mail.out", mode = "fake")]
    pub struct FakeMail;

    #[velocity::binding]
    impl Mail for FakeMail {
        fn send(&self, to: &str) -> Result<String, String> {
            Ok(format!("sent:{to}"))
        }
    }

    #[velocity::binding(port = "mail.out", mode = "production", lifecycle = "singleton")]
    pub struct RealMail;

    #[velocity::component]
    pub struct Mailer<M> {
        #[port("mail.out")]
        pub mail: M,
        pub retries: u8,
    }

    #[velocity::component]
    impl<M: Mail> Mailer<M> {
        #[velocity::transition(
            id = "mail.send.v1",
            port = "mail.out",
            policy = "mail.send",
            capability = "mail.send"
        )]
        pub fn send(&self, to: String) -> Result<String, String> {
            self.mail.send(&to)
        }
    }

    #[velocity::binding(port = "page.out", mode = "fake")]
    pub struct FakePage;

    #[velocity::binding]
    impl FakePage {
        fn ring(&self) -> bool {
            true
        }
    }

    /// Declares the page port, and also holds a mail binding it has no transition for.
    #[velocity::component]
    pub struct Pager<P> {
        #[port("page.out")]
        pub page: P,
        pub mail: FakeMail,
    }

    #[velocity::component]
    impl Pager<FakePage> {
        #[velocity::transition(
            id = "mail.send.v1",
            port = "page.out",
            policy = "mail.send",
            capability = "mail.send"
        )]
        pub fn page(&self, to: String) -> Result<String, String> {
            assert!(self.page.ring());
            self.mail.send(&to)
        }
    }

    #[velocity::binding]
    impl Mail for RealMail {
        fn send(&self, _to: &str) -> Result<String, String> {
            Err("no network in tests".into())
        }
    }

    fn policy(limit: u64) -> Policy {
        let yaml = format!(
            "version: v1\npolicies:\n  - id: mail.send\n    transition: mail.send.v1\n    capabilities: [mail.send]\n    requires:\n      approvals: []\n    budgets:\n      requests:\n        limit: {limit}\n        window: run\n"
        );
        compile_policy_yaml(&yaml).expect("compiles").policy
    }

    #[test]
    fn naming_a_component_with_its_binding_adds_it_to_a_composition() {
        let fake = CompositionDescriptor::new("mail", &[policy(3)]).with::<Mailer<FakeMail>>();
        fake.validate().expect("valid");
        assert_eq!(fake.components[0].id, "Mailer");
        assert_eq!(fake.components[0].transitions, ["mail.send.v1"]);
        assert_eq!(fake.ports.len(), 1);
        assert_eq!(fake.ports[0].id, "mail.out");
        assert_eq!(fake.bindings[0].implementation, "FakeMail");
        assert_eq!(fake.bindings[0].component, "Mailer");

        // The same component with another binding is another composition, and the port takes
        // its lifecycle from what is bound.
        let real = CompositionDescriptor::new("mail", &[policy(3)]).with::<Mailer<RealMail>>();
        real.validate().expect("valid");
        assert_eq!(real.bindings[0].implementation, "RealMail");
        assert_eq!(real.ports[0].lifecycle, velocity::Lifecycle::Singleton);
        assert_ne!(fake, real);
    }

    #[test]
    fn a_composition_built_by_type_governs_the_component() {
        let composition =
            CompositionDescriptor::new("mail", &[policy(1)]).with::<Mailer<FakeMail>>();
        let mut monitor =
            velocity::LocalTransitionMonitor::new(&composition, vec![policy(1)]).expect("valid");
        let mut session = velocity::Session::new("mail", "test");
        let mailer = Mailer {
            mail: FakeMail,
            retries: 0,
        };
        assert_eq!(mailer.retries, 0);
        let first = session.invocation(&monitor, "send");
        let sent = mailer
            .send(&mut monitor, &first, "ada".to_owned())
            .expect("allowed");
        assert_eq!(sent.output, "sent:ada");
        assert_eq!(sent.binding.implementation, "FakeMail");
        let second = session.invocation(&monitor, "send");
        assert!(
            mailer
                .send(&mut monitor, &second, "bob".to_owned())
                .is_err()
        );
    }

    /// Hands on to another binding of its own port.
    #[velocity::binding(port = "mail.out", mode = "production")]
    pub struct Stamped<M: Mail>(M);

    #[velocity::binding]
    impl<M: Mail> Mail for Stamped<M> {
        fn send(&self, to: &str) -> Result<String, String> {
            self.0.send(to).map(|sent| format!("{sent}, stamped"))
        }
    }

    #[test]
    fn the_record_names_the_binding_that_ran_and_not_the_one_the_composition_promised() {
        use velocity::TransitionMonitor;
        let composition =
            CompositionDescriptor::new("mail", &[policy(9)]).with::<Mailer<FakeMail>>();
        let mut monitor =
            velocity::LocalTransitionMonitor::new(&composition, vec![policy(9)]).expect("valid");
        let mut session = velocity::Session::new("mail", "test");
        let retries = 0;
        let (fake, stamped) = (
            Mailer {
                mail: FakeMail,
                retries,
            },
            Mailer {
                mail: Stamped(FakeMail),
                retries,
            },
        );
        let first = session.invocation(&monitor, "send");
        fake.send(&mut monitor, &first, "ada".into()).expect("sent");
        let second = session.invocation(&monitor, "send");
        let sent = stamped
            .send(&mut monitor, &second, "ada".into())
            .expect("sent");
        // The outer one is what the component was built with.
        assert_eq!(sent.output, "sent:ada, stamped");
        assert_eq!(
            sent.binding,
            Stamped::<FakeMail>::velocity_binding("Mailer")
        );
        // A retry runs nothing and is told the same.
        let again = stamped
            .send(&mut monitor, &second, "ada".into())
            .expect("replayed");
        assert_eq!(again, sent);
        // A call that failed names it as well.
        let real = Mailer {
            mail: RealMail,
            retries,
        };
        let third = session.invocation(&monitor, "send");
        assert!(real.send(&mut monitor, &third, "ada".into()).is_err());

        let hashes: Vec<_> = monitor
            .events()
            .iter()
            .map(|event| event.request.binding_hash.clone())
            .collect();
        assert_eq!(hashes.len(), 3);
        assert!(hashes[0] != hashes[1] && hashes[1] != hashes[2] && hashes[0] != hashes[2]);
        monitor.verify(&monitor.checkpoint()).expect("verifies");
        let trace = monitor.trace();
        let outline = trace["outline"].as_str().expect("text");
        let shown: Vec<&str> = outline
            .lines()
            .filter_map(|line| line.split_once('[')?.1.split_once(']'))
            .map(|(binding, _)| binding)
            .collect();
        assert_eq!(
            shown,
            ["FakeMail Fake", "Stamped Production", "RealMail Production"]
        );
    }

    #[test]
    #[should_panic(
        expected = "<FakeMail as Mail>::send was called outside the monitor: port mail.out"
    )]
    fn a_port_called_around_the_monitor_stops() {
        let mailer = Mailer {
            mail: FakeMail,
            retries: 0,
        };
        let _ = mailer.mail.send("ada");
    }

    #[test]
    fn a_port_can_be_opened_by_name_for_a_test_of_the_binding() {
        let sent = velocity::outside_monitor("mail.out", || FakeMail.send("ada"));
        assert_eq!(sent.expect("sent"), "sent:ada");
        // Opening one port opens no other, and nothing stays open afterwards.
        let other = std::panic::catch_unwind(|| {
            velocity::outside_monitor("some.other.port", || FakeMail.send("ada"))
        });
        assert!(other.is_err());
        assert!(std::panic::catch_unwind(|| FakeMail.send("ada")).is_err());
    }

    #[test]
    fn a_transition_opens_only_the_port_it_is_declared_on() {
        let composition = CompositionDescriptor::new("mail", &[policy(5)])
            .with::<Mailer<FakeMail>>()
            .with::<Pager<FakePage>>();
        let mut monitor =
            velocity::LocalTransitionMonitor::new(&composition, vec![policy(5)]).expect("valid");
        let mut session = velocity::Session::new("page", "test");
        let pager = Pager {
            page: FakePage,
            mail: FakeMail,
        };
        let invocation = session.invocation(&monitor, "page");
        // The body reaches for the mail port, which this transition was not let through on.
        let reached = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            pager.page(&mut monitor, &invocation, "ada".to_owned())
        }));
        assert!(reached.is_err());
    }

    #[test]
    fn a_changed_policy_changes_the_composition() {
        let before = CompositionDescriptor::new("mail", &[policy(3)]).with::<Mailer<FakeMail>>();
        let same = CompositionDescriptor::new("mail", &[policy(3)]).with::<Mailer<FakeMail>>();
        let loosened =
            CompositionDescriptor::new("mail", &[policy(300)]).with::<Mailer<FakeMail>>();
        assert_eq!(before, same);
        assert_ne!(before.policy_hash, loosened.policy_hash);
    }

    #[test]
    fn two_components_on_one_port_share_its_descriptor() {
        let composition = CompositionDescriptor::new("mail", &[])
            .with::<Mailer<FakeMail>>()
            .with_parts(
                velocity::ComponentDescriptor {
                    contract: None,
                    id: "Digest".into(),
                    required_ports: vec!["mail.out".into()],
                    transitions: Vec::new(),
                    reads: Vec::new(),
                },
                vec![<FakeMail as velocity::Binding>::velocity_binding("Digest")],
            );
        composition.validate().expect("valid");
        assert_eq!(composition.ports.len(), 1);
        assert_eq!(composition.bindings.len(), 2);
    }
}

mod marked_composition {
    /// The attribute adds a test named `velocity_composition` beside this function, which
    /// runs with the others here and fails if the composition is not valid.
    #[velocity::composition]
    fn described() -> velocity::CompositionDescriptor {
        velocity::CompositionDescriptor::new("described", &[])
    }

    #[test]
    fn a_marked_composition_function_is_left_as_written() {
        assert_eq!(described().id, "described");
    }
}

mod generated {
    //! Features that remove hand-written ceremony: a policy with nothing to say beyond its
    //! names, a transition that only reads, and a replay binding generated from the port trait.
    use velocity::{
        CompositionDescriptor, Denial, LocalTransitionMonitor, Policy, Session, TransitionError,
        TransitionMonitor, compile_policy_yaml,
    };

    pub const PORT: &str = "notes.store";

    #[velocity::replay(port = PORT)]
    pub trait Notes {
        fn load(&self, name: &str) -> Result<String, String>;
        fn save(&self, name: &str, #[replay(skip)] text: &str) -> Result<u32, String>;
        fn count(&self) -> usize;
    }

    #[velocity::state(initial = Open, terminal = [Closed])]
    pub enum Phase {
        Open,
        Closed,
    }

    #[velocity::component(id = "Notebook")]
    pub struct Notebook<N> {
        #[port(PORT)]
        pub notes: N,
    }

    #[velocity::component(state = Phase)]
    impl<N: Notes> Notebook<N> {
        #[velocity::transition(
            id = "notes.load.v1",
            port = PORT,
            policy = "notes.load",
            capability = "notes.load",
            kind = "read"
        )]
        pub fn load(&self, name: String) -> Result<String, String> {
            self.notes.load(&name)
        }

        #[velocity::transition(
            id = "notes.close.v1",
            port = PORT,
            policy = "notes.close",
            capability = "notes.close",
            from = [Open],
            to = Closed
        )]
        pub fn close(&self) -> Result<u32, String> {
            self.notes.save("last", "closed")
        }
    }

    /// The whole of a policy that asks for no approval and sets no limit.
    fn policy(name: &str) -> Policy {
        let yaml = format!(
            "version: v1\npolicies:\n  - id: notes.{name}\n    transition: notes.{name}.v1\n    capabilities: [notes.{name}]\n"
        );
        compile_policy_yaml(&yaml).expect("compiles").policy
    }

    fn monitor() -> LocalTransitionMonitor {
        let policies = [policy("load"), policy("close")];
        let composition =
            CompositionDescriptor::new("notes", &policies).with::<Notebook<ReplayNotes>>();
        LocalTransitionMonitor::new(&composition, policies.to_vec()).expect("valid composition")
    }

    #[test]
    fn a_policy_needs_neither_an_approval_nor_a_limit() {
        let policy = policy("load");
        assert_eq!(
            (policy.required_approval, policy.request_limit),
            (None, None)
        );
        let mut monitor = monitor();
        let mut notes = ReplayNotes::new();
        for _ in 0..50 {
            notes = notes.on_load("a", Ok("text".into()));
        }
        let book = Notebook { notes };
        let mut session = Session::new("many", "notes@1");
        for _ in 0..50 {
            let call = session.invocation(&monitor, "load");
            book.load(&mut monitor, &call, "a".into())
                .expect("no limit");
        }
    }

    #[test]
    fn a_limit_that_is_written_must_still_be_a_real_one() {
        let yaml = "version: v1\npolicies:\n  - id: a\n    transition: a.v1\n    capabilities: [a]\n    budgets:\n      requests:\n        limit: 0\n        window: run\n";
        assert!(compile_policy_yaml(yaml).unwrap_err().contains("greater"));
    }

    #[test]
    fn a_read_runs_in_any_state_and_changes_neither_state_nor_version() {
        let descriptor = Notebook::<ReplayNotes>::velocity_component();
        assert_eq!(descriptor.reads, ["notes.load.v1"]);
        // Only the transition that changes state is in the graph.
        assert_eq!(descriptor.contract.expect("stateful").rules.len(), 1);

        let mut monitor = monitor();
        let book = Notebook {
            notes: ReplayNotes::new()
                .on_load("a", Ok("first".into()))
                .on_save("last", Ok(1))
                .on_load("a", Err("gone".into())),
        };
        let mut session = Session::new("read", "notes@1");
        // Prepared before the read, and still current after it.
        let close = session.invocation(&monitor, "close");
        let read = session.invocation(&monitor, "load");
        let receipt = book.load(&mut monitor, &read, "a".into()).expect("read");
        assert_eq!(receipt.output, "first");
        assert_eq!(monitor.state_version(), 0);
        assert_eq!(monitor.component_state("Notebook"), Ok(Some("Open")));

        book.close(&mut monitor, &close).expect("not stale");
        assert_eq!(monitor.component_state("Notebook"), Ok(Some("Closed")));

        // A terminal state refuses every change and still allows a read, which is recorded.
        let again = session.invocation(&monitor, "close");
        assert!(matches!(
            book.close(&mut monitor, &again),
            Err(TransitionError::Denied {
                reason: Denial::InvalidState { .. },
                ..
            })
        ));
        let read = session.invocation(&monitor, "load");
        assert!(matches!(
            book.load(&mut monitor, &read, "a".into()),
            Err(TransitionError::Rejected { reason, .. }) if reason == "gone"
        ));
        assert_eq!(monitor.component_state("Notebook"), Ok(Some("Closed")));
        assert_eq!(monitor.events().len(), 4);
        monitor.verify(&monitor.checkpoint()).expect("chain holds");
        assert!(
            monitor.trace()["outline"]
                .as_str()
                .unwrap()
                .contains("notes.load.v1")
        );
    }

    #[test]
    fn a_generated_replay_hands_back_recorded_answers_in_order() {
        let notes = ReplayNotes::new()
            .on_load("a", Ok("one".into()))
            .on_save("a", Ok(7))
            .on_count(2);
        assert_eq!(ReplayNotes::velocity_binding("Notebook").port, PORT);
        assert_eq!(
            ReplayNotes::velocity_binding("Notebook").mode,
            velocity::BindingMode::Replay
        );
        velocity::outside_monitor(PORT, || {
            // Another argument, or another method, is not the next call recorded.
            let wrong = notes.load("b").unwrap_err();
            assert!(
                wrong.contains("replay diverged") && wrong.contains("\"b\""),
                "{wrong}"
            );
            assert!(notes.save("a", "x").unwrap_err().contains("recorded load"));
            assert_eq!(notes.remaining(), 3);

            assert_eq!(notes.load("a").unwrap(), "one");
            // A skipped argument is not compared.
            assert_eq!(notes.save("a", "anything").unwrap(), 7);
            assert_eq!(notes.count(), 2);
            assert!(notes.load("a").unwrap_err().contains("nothing more"));
        });
    }

    #[test]
    fn a_generated_replay_cannot_be_used_around_the_monitor() {
        let notes = ReplayNotes::new().on_load("a", Ok("one".into()));
        let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| notes.load("a")));
        assert!(refused.is_err());
        assert_eq!(notes.remaining(), 1);
    }
}

mod named {
    //! What is left out is named after the transition, and a test is handed its monitor.
    use velocity::{
        CompositionDescriptor, LocalTransitionMonitor, Policy, Session, compile_policy_yaml,
        transition_stem,
    };

    pub const PORT: &str = "letters.out";
    pub const RECALL: &str = "letters.recall.v2";

    #[velocity::replay(port = PORT)]
    pub trait Letters {
        fn post(&self, to: &str) -> Result<String, String>;
    }

    #[velocity::component(id = "Desk")]
    pub struct Desk<L> {
        #[port(PORT)]
        pub letters: L,
    }

    #[velocity::component]
    impl<L: Letters> Desk<L> {
        #[velocity::transition(id = "letters.send.v1", port = PORT)]
        pub fn send(&self, to: String) -> Result<String, String> {
            self.letters.post(&to)
        }

        #[velocity::transition(id = RECALL, port = PORT)]
        pub fn recall(&self, to: String) -> Result<String, String> {
            self.letters.post(&to)
        }
    }

    /// A policy file that says only which transition it governs.
    fn policies() -> Vec<Policy> {
        ["letters.send.v1", RECALL]
            .map(|transition| {
                let yaml = format!("version: v1\npolicies:\n  - transition: {transition}\n");
                compile_policy_yaml(&yaml).expect("compiles").policy
            })
            .to_vec()
    }

    fn composition() -> CompositionDescriptor {
        CompositionDescriptor::new("letters", &policies()).with::<Desk<ReplayLetters>>()
    }

    #[test]
    fn a_stem_is_the_id_without_its_version() {
        assert_eq!(transition_stem("letters.send.v1"), "letters.send");
        assert_eq!(transition_stem("letters.send.v12"), "letters.send");
        for whole in [
            "letters.send",
            "letters.send.v",
            "letters.send.vx1",
            "v1",
            "",
        ] {
            assert_eq!(transition_stem(whole), whole);
        }
        let policy = &policies()[1];
        assert_eq!(
            (policy.id.as_str(), policy.capability.as_str()),
            ("letters.recall", "letters.recall")
        );
    }

    #[velocity::test(composition = composition(), policies = policies())]
    fn names_left_out_agree_between_the_attribute_and_the_policy_file(
        monitor: &mut LocalTransitionMonitor,
        session: &mut Session,
    ) {
        let desk = Desk {
            letters: ReplayLetters::new()
                .on_post("ada", Ok("sent".into()))
                .on_post("ada", Ok("recalled".into())),
        };
        let invocation = session.invocation(monitor, "send");
        // The session is named after the test, so its requests are the same on every run.
        assert_eq!(
            invocation.request_id,
            "names_left_out_agree_between_the_attribute_and_the_policy_file/send-1"
        );
        let sent = desk
            .send(monitor, &invocation, "ada".into())
            .expect("allowed");
        assert_eq!(sent.output, "sent");
        let invocation = session.invocation(monitor, "recall");
        let recalled = desk
            .recall(monitor, &invocation, "ada".into())
            .expect("allowed");
        assert_eq!(recalled.output, "recalled");
        assert!(
            monitor.trace()["outline"]
                .as_str()
                .unwrap()
                .contains("capability=letters.recall")
        );
    }

    #[velocity::test(composition = composition(), policies = policies())]
    fn a_test_may_take_the_monitor_by_value_and_no_session(mut monitor: LocalTransitionMonitor) {
        let desk = Desk {
            letters: ReplayLetters::new().on_post("bo", Ok("sent".into())),
        };
        let invocation = Session::new("own", "test").invocation(&monitor, "send");
        desk.send(&mut monitor, &invocation, "bo".into())
            .expect("allowed");
        assert_eq!(monitor.events().len(), 1);
    }

    #[velocity::test]
    fn a_test_that_asks_for_nothing_is_an_ordinary_test() {
        assert_eq!(transition_stem(RECALL), "letters.recall");
    }
}

mod faked {
    //! A fake binding generated from the port trait: each method answers with a closure, and an
    //! async one may await and borrow its arguments while it answers.
    use std::cell::RefCell;
    use std::future::Future;
    use std::pin::pin;
    use std::rc::Rc;
    use std::task::{Context, Poll, Waker};
    use velocity::{
        BindingMode, CompositionDescriptor, LocalTransitionMonitor, Policy, Session,
        TransitionError, compile_policy_yaml,
    };

    pub const PORT: &str = "weather.station";

    #[velocity::fake(port = PORT)]
    pub trait Station {
        fn reading(&self, place: &str) -> Result<i32, String>;
        async fn forecast(&self, place: &str, days: &[u8]) -> Result<String, String>;
        fn serial(&self) -> u32;
        /// A provided method runs as written.
        fn label(&self) -> String {
            format!("station {}", self.serial())
        }
    }

    #[velocity::component(id = "Weather")]
    pub struct Weather<S> {
        #[port(PORT)]
        pub station: S,
    }

    #[velocity::component]
    impl<S: Station> Weather<S> {
        #[velocity::transition(id = "weather.read.v1", port = PORT)]
        pub fn read(&self, place: String) -> Result<i32, String> {
            self.station.reading(&place)
        }

        #[velocity::transition(id = "weather.forecast.v1", port = PORT)]
        pub async fn forecast(&self, place: String, days: Vec<u8>) -> Result<String, String> {
            self.station.forecast(&place, &days).await
        }

        #[velocity::transition(id = "weather.label.v1", port = PORT)]
        pub fn label(&self) -> Result<String, String> {
            Ok(self.station.label())
        }
    }

    fn policies() -> Vec<Policy> {
        ["weather.read.v1", "weather.forecast.v1", "weather.label.v1"]
            .map(|transition| {
                let yaml = format!("version: v1\npolicies:\n  - transition: {transition}\n");
                compile_policy_yaml(&yaml).expect("compiles").policy
            })
            .to_vec()
    }

    fn composition() -> CompositionDescriptor {
        CompositionDescriptor::new("weather", &policies()).with::<Weather<FakeStation>>()
    }

    /// Runs a future that never waits on anything outside itself.
    fn block_on<F: Future>(future: F) -> F::Output {
        let mut future = pin!(future);
        let mut context = Context::from_waker(Waker::noop());
        loop {
            if let Poll::Ready(output) = future.as_mut().poll(&mut context) {
                return output;
            }
        }
    }

    /// Answers a forecast on the second poll.
    #[velocity::binding(port = PORT, mode = "production")]
    pub struct Distant;

    #[velocity::binding]
    impl Station for Distant {
        fn reading(&self, _: &str) -> Result<i32, String> {
            Ok(0)
        }
        async fn forecast(&self, place: &str, _: &[u8]) -> Result<String, String> {
            let mut asked = false;
            std::future::poll_fn(|_| {
                if std::mem::replace(&mut asked, true) {
                    Poll::Ready(())
                } else {
                    Poll::Pending
                }
            })
            .await;
            Ok(format!("rain in {place}"))
        }
        fn serial(&self) -> u32 {
            7
        }
    }

    #[test]
    fn an_async_call_names_the_binding_that_ran_when_it_ends_and_when_it_is_dropped() {
        let mut monitor = LocalTransitionMonitor::new(&composition(), policies()).expect("valid");
        let mut session = Session::new("weather", "test");
        let weather = Weather { station: Distant };
        let first = session.invocation(&monitor, "forecast");
        let receipt = block_on(weather.forecast(&mut monitor, &first, "Oslo".into(), vec![1]))
            .expect("answered");
        assert_eq!(receipt.binding, Distant::velocity_binding("Weather"));

        let second = session.invocation(&monitor, "forecast");
        {
            let mut waiting = pin!(weather.forecast(&mut monitor, &second, "Oslo".into(), vec![1]));
            let mut context = Context::from_waker(Waker::noop());
            assert!(waiting.as_mut().poll(&mut context).is_pending());
        }
        let trace = monitor.trace();
        let outline = trace["outline"].as_str().expect("text");
        assert_eq!(
            outline.matches("[Distant Production]").count(),
            2,
            "{outline}"
        );
        assert!(outline.contains("-> unknown"), "{outline}");
    }

    #[test]
    fn the_generated_binding_is_a_fake_on_its_port() {
        let binding = FakeStation::velocity_binding("Weather");
        assert_eq!(binding.port, PORT);
        assert_eq!(binding.implementation, "FakeStation");
        assert_eq!(binding.mode, BindingMode::Fake);
        assert_eq!(format!("{:?}", FakeStation::new()), "FakeStation");
    }

    #[velocity::test(composition = composition(), policies = policies())]
    fn each_method_answers_with_the_closure_it_was_given(
        monitor: &mut LocalTransitionMonitor,
        session: &mut Session,
    ) {
        let asked = Rc::new(RefCell::new(Vec::new()));
        let seen = Rc::clone(&asked);
        let mut next = 10;
        let weather = Weather {
            station: FakeStation::new()
                .on_reading(move |place| {
                    seen.borrow_mut().push(place.to_owned());
                    next += 1;
                    if place == "nowhere" {
                        Err("unknown place".into())
                    } else {
                        Ok(next)
                    }
                })
                .on_serial(|| 7),
        };

        let call = session.invocation(monitor, "first");
        assert_eq!(
            weather.read(monitor, &call, "oslo".into()).unwrap().output,
            11
        );
        let call = session.invocation(monitor, "second");
        assert_eq!(
            weather.read(monitor, &call, "rome".into()).unwrap().output,
            12
        );
        let call = session.invocation(monitor, "third");
        assert!(matches!(
            weather.read(monitor, &call, "nowhere".into()),
            Err(TransitionError::Rejected { .. })
        ));
        assert_eq!(*asked.borrow(), ["oslo", "rome", "nowhere"]);

        let call = session.invocation(monitor, "label");
        assert_eq!(weather.label(monitor, &call).unwrap().output, "station 7");
    }

    #[velocity::test(composition = composition(), policies = policies())]
    fn an_async_answer_may_await_and_borrow_its_arguments(
        monitor: &mut LocalTransitionMonitor,
        session: &mut Session,
    ) {
        let weather = Weather {
            station: FakeStation::new().on_forecast(|place, days| {
                Box::pin(async move {
                    std::future::ready(()).await;
                    Ok(format!("{place}: {} days", days.len()))
                })
            }),
        };
        let call = session.invocation(monitor, "forecast");
        let receipt = block_on(weather.forecast(monitor, &call, "oslo".into(), vec![1, 2, 3]));
        assert_eq!(receipt.unwrap().output, "oslo: 3 days");
    }

    #[velocity::test(composition = composition(), policies = policies())]
    fn a_method_with_no_answer_set_is_rejected_by_name(
        monitor: &mut LocalTransitionMonitor,
        session: &mut Session,
    ) {
        let weather = Weather {
            station: FakeStation::new(),
        };
        let call = session.invocation(monitor, "read");
        let refused = weather.read(monitor, &call, "oslo".into()).unwrap_err();
        assert!(
            format!("{refused:?}")
                .contains("FakeStation::reading was called but no answer was set"),
            "{refused:?}"
        );
        let call = session.invocation(monitor, "forecast");
        let refused =
            block_on(weather.forecast(monitor, &call, "oslo".into(), vec![])).unwrap_err();
        assert!(
            format!("{refused:?}").contains("on_forecast"),
            "{refused:?}"
        );
    }

    #[test]
    #[should_panic(expected = "FakeStation::serial was called but no answer was set")]
    fn a_method_that_cannot_return_an_error_panics_when_unanswered() {
        velocity::outside_monitor(PORT, || FakeStation::new().serial());
    }
}

/// `#[component(call = "json")]`: transitions called by ID with JSON, and described by schema.
mod by_id {
    use velocity::{
        CallError, CompositionDescriptor, Denial, LocalTransitionMonitor, Policy, Session,
        TransitionError, compile_policy_yaml,
    };

    const PORT: &str = "shelf";

    #[velocity::fake(port = PORT)]
    pub trait Shelf {
        fn put(&self, title: &str, copies: u32) -> Result<u32, String>;
        async fn find(&self, words: &[String]) -> Result<Vec<String>, String>;
    }

    #[velocity::component(id = "Library")]
    pub struct Library<S> {
        #[port(PORT)]
        pub shelf: S,
    }

    #[velocity::component(call = "json")]
    impl<S: Shelf> Library<S> {
        /// Adds copies of a book.
        /// Says how many the shelf now holds.
        #[velocity::transition(id = "book.add.v1", port = PORT)]
        pub fn add(
            &self,
            /// The book's title, as printed.
            title: String,
            copies: Option<u32>,
            input: Vec<String>,
        ) -> Result<u32, String> {
            let _ = input;
            self.shelf.put(&title, copies.unwrap_or(1))
        }

        #[velocity::transition(id = "book.find.v1", port = PORT, kind = "read")]
        pub async fn find(&self, words: Vec<String>) -> Result<Vec<String>, String> {
            self.shelf.find(&words).await
        }

        #[velocity::transition(id = "book.count.v1", port = PORT, kind = "read")]
        pub fn count(&self) -> Result<u32, String> {
            self.shelf.put("", 0)
        }
    }

    fn policies() -> Vec<Policy> {
        let plain = |id: &str| format!("version: v1\npolicies:\n  - transition: {id}\n");
        let add = "version: v1\npolicies:\n  - transition: book.add.v1\n    requires:\n      approvals: [librarian]\n      unless:\n        - input: copies\n          equals: null\n";
        [
            add.to_owned(),
            plain("book.find.v1"),
            plain("book.count.v1"),
        ]
        .map(|yaml| compile_policy_yaml(&yaml).expect("compiles").policy)
        .to_vec()
    }

    fn composition() -> CompositionDescriptor {
        CompositionDescriptor::new("library", &policies()).with::<Library<FakeShelf>>()
    }

    fn library() -> Library<FakeShelf> {
        Library {
            shelf: FakeShelf::new()
                .on_put(|title, copies| match title {
                    "" => Ok(7),
                    _ => Ok(copies + 10),
                })
                .on_find(|words| Box::pin(async move { Ok(words.to_vec()) })),
        }
    }

    fn block_on<T>(future: impl Future<Output = T>) -> T {
        let mut future = std::pin::pin!(future);
        let mut context = std::task::Context::from_waker(std::task::Waker::noop());
        loop {
            if let std::task::Poll::Ready(output) = future.as_mut().poll(&mut context) {
                return output;
            }
        }
    }

    #[test]
    fn a_signature_is_the_method_as_written() {
        let signatures = Library::<FakeShelf>::velocity_signatures();
        let add = &signatures[0];
        assert_eq!(add.id, "book.add.v1");
        assert_eq!(
            add.description,
            "Adds copies of a book. Says how many the shelf now holds."
        );
        assert!(!add.asynchronous && !add.read);
        assert_eq!(
            add.input,
            serde_json::json!({
                "type": "object",
                "properties": {
                    "title": {"type": "string", "description": "The book's title, as printed."},
                    "copies": {"type": "integer", "minimum": 0},
                    "input": {"type": "array", "items": {"type": "string"}},
                },
                "required": ["title", "input"],
                "additionalProperties": false,
            })
        );
        let find = &signatures[1];
        assert!(find.asynchronous && find.read);
        assert_eq!(signatures[2].input["properties"], serde_json::json!({}));
    }

    #[velocity::test(composition = composition(), policies = policies())]
    fn a_call_by_id_is_governed_and_recorded_like_a_typed_one(
        monitor: &mut LocalTransitionMonitor,
        session: &mut Session,
    ) {
        let library = library();
        // A field left out is `null`, which the policy waives the approval for.
        let call = session.invocation(monitor, "add");
        let input = serde_json::json!({"title": "Dune", "input": []});
        let added = library.velocity_call(monitor, &call, "book.add.v1", input);
        assert_eq!(added.unwrap().output, serde_json::json!(11));

        let call = session.invocation(monitor, "add");
        let input = serde_json::json!({"title": "Dune", "copies": 3, "input": []});
        let denied = library.velocity_call(monitor, &call, "book.add.v1", input.clone());
        assert!(matches!(
            denied,
            Err(CallError::Transition(TransitionError::Denied {
                reason: Denial::Approval,
                ..
            }))
        ));
        let call = session.invocation(monitor, "add").approved_by("librarian");
        let added = library.velocity_call(monitor, &call, "book.add.v1", input);
        assert_eq!(added.unwrap().output, serde_json::json!(13));

        let call = session.invocation(monitor, "count");
        let counted =
            library.velocity_call(monitor, &call, "book.count.v1", serde_json::Value::Null);
        assert_eq!(counted.unwrap().output, serde_json::json!(7));

        // The async one is reached through the async call, which also takes the others.
        let call = session.invocation(monitor, "find");
        let words = serde_json::json!({"words": ["sand"]});
        let refused = library.velocity_call(monitor, &call, "book.find.v1", words.clone());
        assert!(matches!(refused, Err(CallError::Asynchronous { .. })));
        let found = block_on(library.velocity_call_async(monitor, &call, "book.find.v1", words));
        assert_eq!(found.unwrap().output, serde_json::json!(["sand"]));
        let call = session.invocation(monitor, "count");
        let none = serde_json::json!({});
        let counted = block_on(library.velocity_call_async(monitor, &call, "book.count.v1", none));
        assert_eq!(counted.unwrap().output, serde_json::json!(7));

        let outline = monitor.trace()["outline"].as_str().unwrap().to_string();
        assert!(
            outline.contains("in  {\"copies\":3,\"input\":[],\"title\":\"Dune\"}"),
            "{outline}"
        );
    }

    #[velocity::test(composition = composition(), policies = policies())]
    fn an_input_that_does_not_fit_is_refused_before_the_monitor_is_asked(
        monitor: &mut LocalTransitionMonitor,
        session: &mut Session,
    ) {
        let library = library();
        let call = session.invocation(monitor, "bad");
        for (transition, input, says) in [
            (
                "book.add.v1",
                serde_json::json!("Dune"),
                "book.add.v1 takes a JSON object",
            ),
            (
                "book.add.v1",
                serde_json::json!({"input": []}),
                "book.add.v1 needs `title`",
            ),
            (
                "book.add.v1",
                serde_json::json!({"title": "Dune", "input": [], "copies": "two"}),
                "book.add.v1 cannot read `copies`: invalid type: string \"two\", expected u32",
            ),
            (
                "book.add.v1",
                serde_json::json!({"title": "Dune", "input": [], "author": "x"}),
                "book.add.v1 has no `author`. It takes title, copies, input",
            ),
            (
                "book.count.v1",
                serde_json::json!({"x": 1}),
                "book.count.v1 takes nothing, and was given `x`",
            ),
            (
                "book.burn.v1",
                serde_json::json!({}),
                "there is no transition book.burn.v1",
            ),
        ] {
            let unfit = Library::<FakeShelf>::velocity_fits(transition, &input);
            assert_eq!(unfit.unwrap_err().to_string(), says);
            let refused = library.velocity_call(monitor, &call, transition, input);
            assert_eq!(refused.unwrap_err().to_string(), says);
        }
        assert!(monitor.events().is_empty());
        let fits = serde_json::json!({"title": "Dune", "input": []});
        assert_eq!(
            Library::<FakeShelf>::velocity_fits("book.add.v1", &fits),
            Ok(())
        );
    }
}
