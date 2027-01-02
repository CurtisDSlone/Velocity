//! The composition root: which components, ports and bindings make up the app, and the policies
//! its monitor enforces. A component that is not added here is refused by the monitor.

use crate::builder::{Builder, ProjectBuild, ReplayBuild};
use crate::desk_files::{Desk, DiskDesk, MemoryDesk};
use crate::preflight::{DirectoryIndex, Preflight};
use crate::publisher::{DirectoryRegistry, Publisher, ReplayRegistry};
use crate::release_reader::{DiskFiles, ReleaseReader, ReplayFiles};
use crate::signer::{KeyFileSigner, ReplaySigner, Signer};
use crate::test_runner::{ProjectShell, ReplayTests, TestRunner};
use crate::web::{ReplayWeb, UreqWeb};
use example_ui::{HeadlessHost, Shell};
use velocity::{Component, CompositionDescriptor, Policy};

/// Where a production run looks up published versions.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Index {
    Https,
    Directory,
}

/// Everything answered from a scenario, with the files the command line names held in memory.
/// This is what `cargo velocity check` tracks, read from the test binary.
#[velocity::composition]
pub fn replay() -> CompositionDescriptor {
    stages::<ReplayFiles, ReplayWeb, ReplayTests, ReplayBuild, ReplaySigner, ReplayRegistry>()
        .with::<Desk<MemoryDesk>>()
}

/// What reads the files the command line names, before any stage runs. A monitor held in
/// memory governs it.
pub fn desk() -> CompositionDescriptor {
    CompositionDescriptor::new("shipyard-desk", &policies()).with::<Desk<DiskDesk>>()
}

/// The real thing.
pub fn production(index: Index) -> CompositionDescriptor {
    match index {
        Index::Https => {
            stages::<DiskFiles, UreqWeb, ProjectShell, ProjectBuild, KeyFileSigner, DirectoryRegistry>(
            )
        }
        Index::Directory => stages::<
            DiskFiles,
            DirectoryIndex,
            ProjectShell,
            ProjectBuild,
            KeyFileSigner,
            DirectoryRegistry,
        >(),
    }
}

/// The six stages and the front end, each named with the binding its port uses.
fn stages<F, W, T, B, S, R>() -> CompositionDescriptor
where
    ReleaseReader<F>: Component,
    Preflight<W>: Component,
    TestRunner<T>: Component,
    Builder<B>: Component,
    Signer<S>: Component,
    Publisher<R>: Component,
{
    CompositionDescriptor::new("shipyard", &policies())
        .with::<ReleaseReader<F>>()
        .with::<Preflight<W>>()
        .with::<TestRunner<T>>()
        .with::<Builder<B>>()
        .with::<Signer<S>>()
        .with::<Publisher<R>>()
        // The front end. It has no window, so its host is the same whatever the stages use.
        .with::<Shell<HeadlessHost>>()
}

/// Every policy file in `velocity/policies/`.
pub fn policies() -> Vec<Policy> {
    velocity::policies!()
}

/// The monitor a replay runs under.
pub fn replay_monitor() -> velocity::LocalTransitionMonitor {
    velocity::LocalTransitionMonitor::new(&replay(), policies())
        .expect("valid composition and policies")
}
