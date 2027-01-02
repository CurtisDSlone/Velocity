//! The web port: asking a server for a page over HTTPS. The production binding is the `ureq`
//! crate; the replay binding hands back recorded answers.

use serde::{Deserialize, Serialize};
use std::io::Read;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use velocity::binding;

pub const PORT: &str = "tools.web";

/// The most of a body that is read, in bytes.
pub const BODY_LIMIT: usize = 1 << 20;
/// How many redirects are followed. Each must lead to another `https://` address.
const REDIRECT_LIMIT: usize = 5;

/// What a server answered. Any status is a response, including 404.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Response {
    pub status: u16,
    pub body: String,
    /// The body was longer than [`BODY_LIMIT`] and `body` holds only its start. Code that
    /// decides something from the whole body must treat this as not knowing.
    pub truncated: bool,
}

pub trait Web {
    /// An error means no response was read.
    fn fetch(&self, url: &str) -> Result<Response, String>;
}

/// Fetches pages over HTTPS with `ureq`. Redirects are followed only to `https://` addresses.
#[binding(
    port = PORT,
    mode = "production",
    crate_name = "ureq",
    crate_version = "2"
)]
#[derive(Clone, Debug, Default)]
pub struct UreqWeb;

#[binding]
impl Web for UreqWeb {
    fn fetch(&self, url: &str) -> Result<Response, String> {
        let agent = ureq::AgentBuilder::new()
            .redirects(0)
            .timeout(Duration::from_secs(20))
            .build();
        let mut address = url.to_owned();
        for _ in 0..=REDIRECT_LIMIT {
            if !address.starts_with("https://") {
                return Err("only https:// addresses can be fetched".into());
            }
            let response = match agent.get(&address).call() {
                Ok(response) | Err(ureq::Error::Status(_, response)) => response,
                Err(error) => return Err(error.to_string()),
            };
            let status = response.status();
            if let (300..=399, Some(location)) = (status, response.header("location")) {
                address = redirected(&address, location)?;
                continue;
            }
            let mut bytes = Vec::new();
            response
                .into_reader()
                .take(BODY_LIMIT as u64 + 1)
                .read_to_end(&mut bytes)
                .map_err(|error| format!("could not read the response: {error}"))?;
            let truncated = bytes.len() > BODY_LIMIT;
            bytes.truncate(BODY_LIMIT);
            return Ok(Response {
                status,
                body: String::from_utf8_lossy(&bytes).into_owned(),
                truncated,
            });
        }
        Err(format!("{url}: more than {REDIRECT_LIMIT} redirects"))
    }
}

/// Where a redirect from `from` to `location` leads. Only an `https://` address, or a path on
/// the same host, is accepted, so a redirect cannot move a request to plain HTTP.
fn redirected(from: &str, location: &str) -> Result<String, String> {
    if location.starts_with("https://") {
        return Ok(location.to_owned());
    }
    if location.starts_with('/') && !location.starts_with("//") {
        let rest = &from["https://".len()..];
        let host = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
        return Ok(format!("https://{host}{location}"));
    }
    Err(format!("refused a redirect to {location:?}"))
}

/// Hands back recorded answers in order, with no network. Asking for anything other than the
/// next recorded address is an error.
#[binding(port = PORT, mode = "replay")]
#[derive(Debug)]
pub struct ReplayWeb {
    calls: Vec<(String, Result<Response, String>)>,
    next: AtomicUsize,
}

impl ReplayWeb {
    fn take(&self, url: &str) -> Result<Response, String> {
        let next = self.next.load(Ordering::Relaxed);
        let Some((recorded, result)) = self.calls.get(next) else {
            return Err(format!(
                "replay diverged: nothing more was recorded, but web {url:?} was asked"
            ));
        };
        if recorded != url {
            return Err(format!(
                "replay diverged: recorded web {recorded:?}, but web {url:?} was asked"
            ));
        }
        self.next.store(next + 1, Ordering::Relaxed);
        result.clone()
    }

    /// `calls` pairs each address with the answer recorded for it.
    pub fn new(calls: impl IntoIterator<Item = (String, Result<Response, String>)>) -> Self {
        Self {
            calls: calls.into_iter().collect(),
            next: AtomicUsize::new(0),
        }
    }
}

#[binding]
impl Web for ReplayWeb {
    fn fetch(&self, url: &str) -> Result<Response, String> {
        self.take(url)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_https_addresses_are_fetched() {
        // A test of the binding itself, with no monitor in front of it.
        velocity::outside_monitor("tools.web", || {
            assert!(UreqWeb.fetch("http://example.com").is_err());
            assert!(UreqWeb.fetch("file:///etc/passwd").is_err());
        });
    }

    #[test]
    fn a_redirect_stays_on_https() {
        let from = "https://example.com/a/b?c";
        assert_eq!(
            redirected(from, "/moved").as_deref(),
            Ok("https://example.com/moved")
        );
        assert_eq!(
            redirected(from, "https://other.example/x").as_deref(),
            Ok("https://other.example/x")
        );
        for location in ["http://example.com/", "//evil.example/", "moved", "ftp://x"] {
            assert!(redirected(from, location).is_err(), "{location}");
        }
    }

    #[test]
    fn a_replay_returns_its_recording_in_order_and_refuses_anything_else() {
        // A test of the binding itself, with no monitor in front of it.
        velocity::outside_monitor("tools.web", || {
            let answer = |url: &str| {
                let response = Response {
                    status: 200,
                    body: "page".into(),
                    truncated: false,
                };
                (url.to_owned(), Ok(response))
            };
            let web = ReplayWeb::new([answer("https://a.test/"), answer("https://b.test/")]);
            assert_eq!(web.fetch("https://a.test/").map(|r| r.status), Ok(200));
            assert!(
                web.fetch("https://c.test/")
                    .unwrap_err()
                    .contains("diverged")
            );
            assert!(web.fetch("https://b.test/").is_ok());
            assert!(
                web.fetch("https://b.test/")
                    .unwrap_err()
                    .contains("nothing more")
            );
        });
    }
}
