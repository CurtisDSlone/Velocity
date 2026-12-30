//! `{{Component}}`: one governed action, `{{transition}}`.

use velocity::{binding, component};

// Each name is declared once and used everywhere, so a misspelt one does not compile.
pub const PORT: &str = "{{port}}";
pub const {{CONST}}: &str = "{{transition}}";

/// The outside capability this component uses. Each binding implements it, in an impl block
/// marked `#[binding]`, which makes the port unusable except through a transition.
pub trait {{Port}} {
    fn call(&self, input: &str) -> Result<String, String>;
}

/// Stands in for the real thing in tests. Answers predictably and touches nothing.
#[binding(port = PORT, mode = "fake")]
pub struct Fake{{Port}};

#[binding]
impl {{Port}} for Fake{{Port}} {
    fn call(&self, input: &str) -> Result<String, String> {
        Ok(format!("fake:{input}"))
    }
}

#[component(id = "{{Component}}")]
pub struct {{Component}}<P> {
    #[port(PORT)]
    pub port: P,
}

#[component]
impl<P: {{Port}}> {{Component}}<P> {
    /// The only code that may call the port.
// velocity:if named
    #[transition(
        id = {{CONST}},
        port = PORT,
        policy = "{{policy}}",
        capability = "{{capability}}"
    )]
// velocity:end named
// velocity:if unnamed
    // The policy and the capability default to `{{policy}}`, the ID without its version.
    #[transition(id = {{CONST}}, port = PORT)]
// velocity:end unnamed
    pub fn {{method}}(&self, input: String) -> Result<String, String> {
        self.port.call(&input)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use velocity::{LocalTransitionMonitor, Session};

    // `#[velocity::test]` hands each test a monitor over the app's composition and policies,
    // and a session named after the test. Under `cargo velocity check` the monitor records
    // what it decided, so these produce evidence without asserting on it. Keep inputs fixed.

    #[velocity::test]
    fn {{method}}_runs_through_the_monitor(
        monitor: &mut LocalTransitionMonitor,
        session: &mut Session,
    ) {
        let component = {{Component}} { port: Fake{{Port}} };
        let invocation = session.invocation(monitor, "{{method}}"){{approved}};
        let receipt = component
            .{{method}}(monitor, &invocation, "hello".to_owned())
            .expect("policy {{policy}} allows it");
        assert_eq!(receipt.output, "fake:hello");
    }
// velocity:if budget

    #[velocity::test]
    fn {{method}}_is_refused_once_its_budget_is_spent(
        monitor: &mut LocalTransitionMonitor,
        session: &mut Session,
    ) {
        use velocity::{Denial, TransitionError};

        let component = {{Component}} { port: Fake{{Port}} };
        let mut outcomes = Vec::new();
        for call in 1..={{over}} {
            let invocation = session.invocation(monitor, "{{method}}"){{approved}};
            outcomes.push(component.{{method}}(monitor, &invocation, format!("call {call}")));
        }
        let refused = outcomes.pop().expect("one call past the limit");
        assert!(outcomes.iter().all(Result::is_ok));
        assert!(matches!(
            refused,
            Err(TransitionError::Denied {
                reason: Denial::Budget,
                ..
            })
        ));
    }
// velocity:end budget
}
