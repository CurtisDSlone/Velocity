//! The Velocity application SDK: the transition monitor, composition descriptors and policies
//! from `velocity-core`, plus the attributes of `velocity-macros`.
//!
//! Applications depend on this crate under the name `velocity`; the code the attributes generate
//! refers to it by that name.
// file-kw: sdk prelude facade public api

pub use velocity_core::*;
pub use velocity_macros::{
    binding, component, composition, fake, policies, replay, state, test, transition,
};
