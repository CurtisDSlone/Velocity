//! The composition root: which components, ports and bindings make up the app, and the policies
//! its monitor enforces. A component that is not added here is refused by the monitor.

use crate::mailer::{FakeMail, Mail, Mailer, SEND};
use crate::notes::{DiskNotes, Notebook, Notes, ReplayNotes};
use crate::task::Task;
use velocity::{Binding, CompositionDescriptor, Guard, Policy};

/// The components, written once and generic over their bindings, so the replay and production
/// compositions cannot drift apart.
fn parts<M, N>(composition: CompositionDescriptor) -> CompositionDescriptor
where
    M: Mail + Binding,
    N: Notes + Binding,
{
    composition
        .with::<Mailer<M>>()
        .with::<Notebook<N>>()
        .with::<Task<N>>()
        // A rule about two components is a guard, not code in the caller: mail goes out only
        // for work that has been verified. The monitor denies it otherwise as `GuardNotMet`.
        .guard(Guard::on(SEND).while_in("Task", ["Verified", "Completed"]))
}

/// What tests build and what `cargo velocity check` tracks: bindings that touch nothing.
/// `main` runs the production one, so outside tests nothing calls this.
#[velocity::composition]
#[allow(dead_code)]
pub fn composition() -> CompositionDescriptor {
    parts::<FakeMail, ReplayNotes>(CompositionDescriptor::new("examples", &policies()))
}

/// What `main` runs. There is no real mail binding here, so the fake stands in.
pub fn production() -> CompositionDescriptor {
    parts::<FakeMail, DiskNotes>(CompositionDescriptor::new("examples", &policies()))
}

/// Every policy file in `velocity/policies/`.
pub fn policies() -> Vec<Policy> {
    velocity::policies!()
}
