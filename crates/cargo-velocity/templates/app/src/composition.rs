//! The composition root: which components, ports and bindings make up the app, and the policies
//! its monitor enforces. A component that is not added here is refused by the monitor.

use velocity::{CompositionDescriptor, Policy};

/// One line per component, naming the binding its port uses. Tests and replays use fakes; a
/// production composition names the real bindings instead. The attribute makes this the
/// composition `cargo velocity check` tracks.
#[velocity::composition]
pub fn composition() -> CompositionDescriptor {
    CompositionDescriptor::new("{{name}}", &policies())
        .with::<crate::{{module}}::{{Component}}<crate::{{module}}::Fake{{Port}}>>()
}

/// Every policy file in `velocity/policies/`.
pub fn policies() -> Vec<Policy> {
    velocity::policies!()
}
