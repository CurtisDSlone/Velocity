//! The Velocity application SDK: the transition monitor, composition descriptors and policies
//! from `velocity-core`, plus the `#[component]`, `#[transition]`, `#[binding]` and `#[replay]` attributes.
//!
//! Applications depend on this crate under the name `velocity`; the code the attributes generate
//! refers to it by that name.

pub use velocity_core::*;
pub use velocity_macros::{
    binding, component, composition, fake, policies, replay, state, test, transition,
};
