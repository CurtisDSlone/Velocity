//! The web port: fetching a page over HTTPS. The production binding is the `ureq` crate; the
//! replay binding hands back recorded pages.

use std::io::Read;
use std::time::Duration;
use velocity::{binding, replay};

pub const PORT: &str = "tools.web";

/// The most text a page is returned as, in characters.
const TEXT_LIMIT: usize = 6000;
/// How many redirects are followed. Each must lead to another `https://` address.
const REDIRECT_LIMIT: usize = 5;

/// Fetches a page and returns `HTTP <status>` and then its body as text, cut at
/// [`TEXT_LIMIT`] characters with a note saying so.
///
/// `#[replay]` generates `ReplayWeb`, which hands back recorded pages in order with no network.
#[replay(port = PORT)]
pub trait Web {
    fn get(&self, url: &str) -> Result<String, String>;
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
    fn get(&self, url: &str) -> Result<String, String> {
        let agent = ureq::AgentBuilder::new()
            .redirects(0)
            .timeout(Duration::from_secs(20))
            .build();
        let mut address = url.to_owned();
        for _ in 0..=REDIRECT_LIMIT {
            if !address.starts_with("https://") {
                return Err("only https:// addresses can be fetched".into());
            }
            let response = agent
                .get(&address)
                .call()
                .map_err(|error| error.to_string())?;
            let status = response.status();
            if let (300..=399, Some(location)) = (status, response.header("location")) {
                address = redirected(&address, location)?;
                continue;
            }
            // A little past the limit in bytes is enough to know whether to cut.
            let mut bytes = Vec::new();
            response
                .into_reader()
                .take(4 * TEXT_LIMIT as u64 + 4)
                .read_to_end(&mut bytes)
                .map_err(|error| format!("could not read the response: {error}"))?;
            return Ok(format!(
                "HTTP {status}\n{}",
                clip(&String::from_utf8_lossy(&bytes))
            ));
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

fn clip(text: &str) -> String {
    match text.char_indices().nth(TEXT_LIMIT) {
        Some((end, _)) => format!("{}\n[output cut at {TEXT_LIMIT} characters]", &text[..end]),
        None => text.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_https_addresses_are_fetched() {
        // A test of the binding itself, with no monitor in front of it.
        velocity::outside_monitor("tools.web", || {
            assert!(UreqWeb.get("http://example.com").is_err());
            assert!(UreqWeb.get("file:///etc/passwd").is_err());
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
    fn long_pages_are_cut_on_a_character_boundary() {
        assert_eq!(clip("short"), "short");
        assert_eq!(
            clip(&"é".repeat(TEXT_LIMIT + 1)),
            format!(
                "{}\n[output cut at 6000 characters]",
                "é".repeat(TEXT_LIMIT)
            )
        );
    }

    #[test]
    fn a_replay_returns_its_recording_in_order_and_refuses_anything_else() {
        // A test of the binding itself, with no monitor in front of it.
        velocity::outside_monitor("tools.web", || {
            let page = || Ok("HTTP 200\npage".to_owned());
            let web = ReplayWeb::new()
                .on_get("https://a.test/", page())
                .on_get("https://b.test/", page());
            assert_eq!(web.get("https://a.test/").as_deref(), Ok("HTTP 200\npage"));
            assert!(web.get("https://c.test/").unwrap_err().contains("diverged"));
            assert!(web.get("https://b.test/").is_ok());
            assert!(
                web.get("https://b.test/")
                    .unwrap_err()
                    .contains("nothing more")
            );
        });
    }
}
