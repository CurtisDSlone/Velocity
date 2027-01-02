//! Fetches one page through the monitor. `web.rs` holds the port and its bindings: `ureq` in
//! production and a replay in tests. This file declares the transition and composes the app.

mod web;

use velocity::{Binding, CompositionDescriptor, LocalTransitionMonitor, Session, component};
use web::{ReplayWeb, UreqWeb, Web};

const TRANSITION: &str = "web.get.v1";

#[component(id = "Fetcher")]
struct Fetcher<W> {
    #[port(web::PORT)]
    web: W,
}

#[component]
impl<W: Web> Fetcher<W> {
    #[transition(
        id = TRANSITION,
        port = web::PORT,
        policy = "web.get",
        capability = "web.get"
    )]
    fn fetch(&self, url: String) -> Result<String, String> {
        self.web.get(&url)
    }
}

/// The app with `W` bound to its web port.
fn composition<W: Web + Binding>() -> CompositionDescriptor {
    CompositionDescriptor::new("fetcher", &velocity::policies!()).with::<Fetcher<W>>()
}

/// What `cargo velocity check` tracks: the app with the replay bound, so a check fetches
/// nothing. `check` reads it from the test binary, which it builds for the tests anyway.
#[velocity::composition]
fn tracked() -> CompositionDescriptor {
    composition::<ReplayWeb>()
}

fn monitor<W: Web + Binding>() -> LocalTransitionMonitor {
    LocalTransitionMonitor::new(&composition::<W>(), velocity::policies!())
        .expect("valid composition and policy")
}

fn main() {
    let Some(argument) = std::env::args().nth(1) else {
        eprintln!("usage: velocity-fetcher <https-url> | --composition");
        std::process::exit(2);
    };
    if argument == "--composition" {
        println!("{}", tracked().to_json());
        return;
    }
    // The ledger lives in memory and ends with the process.
    let mut monitor = monitor::<UreqWeb>();
    let mut session = Session::new("fetch", concat!("fetcher@", env!("CARGO_PKG_VERSION")));
    let invocation = session.invocation(&monitor, "get");
    match (Fetcher { web: UreqWeb }).fetch(&mut monitor, &invocation, argument) {
        Ok(receipt) => println!("{}", receipt.output),
        Err(error) => {
            eprintln!("velocity-fetcher: {error}");
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use velocity::{Denial, TransitionError};

    const URL: &str = "https://example.test/";

    /// The app with `pages` recorded fetches of [`URL`].
    fn replaying(pages: usize) -> (Fetcher<ReplayWeb>, LocalTransitionMonitor, Session) {
        let web = (0..pages).fold(ReplayWeb::new(), |web, _| {
            web.on_get(URL, Ok("HTTP 200\nhello".to_owned()))
        });
        (
            Fetcher { web },
            monitor::<ReplayWeb>(),
            Session::new("fetcher-test", "fetcher@test"),
        )
    }

    #[test]
    fn a_page_is_fetched_through_the_monitor() {
        let (fetcher, mut monitor, mut session) = replaying(1);
        let invocation = session.invocation(&monitor, "get");
        let receipt = fetcher
            .fetch(&mut monitor, &invocation, URL.into())
            .expect("allowed by the default policy");
        assert_eq!(receipt.output, "HTTP 200\nhello");
    }

    #[test]
    fn a_fetch_beyond_the_default_budget_is_refused() {
        let limit = velocity::policies!()[0]
            .request_limit
            .expect("the fetch policy sets a limit");
        // One page more than the budget, so only the policy can stop the last fetch.
        let (fetcher, mut monitor, mut session) = replaying(limit as usize + 1);
        for _ in 0..limit {
            let invocation = session.invocation(&monitor, "get");
            fetcher
                .fetch(&mut monitor, &invocation, URL.into())
                .expect("within budget");
        }
        let invocation = session.invocation(&monitor, "get");
        assert!(matches!(
            fetcher.fetch(&mut monitor, &invocation, URL.into()),
            Err(TransitionError::Denied {
                reason: Denial::Budget,
                ..
            })
        ));
    }
}
