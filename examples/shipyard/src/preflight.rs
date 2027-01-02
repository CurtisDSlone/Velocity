//! `Preflight`: asks the registry's index whether this version is already published.
//!
//! The port and its HTTPS and replay bindings are in `web.rs`. A registry that is a local
//! directory is a second production binding of the same port.

use crate::release_reader::{check_name, check_version};
use crate::web::{self, Response, Web};
use std::path::PathBuf;
use velocity::{binding, component};

pub const TRANSITION: &str = "release.preflight.v1";

/// The index address used when the registry is a local directory. It is never fetched.
pub const LOCAL_INDEX: &str = "https://registry.invalid";

/// Where a name's entry is, in the layout of a crates.io sparse index.
pub fn entry_url(index: &str, name: &str) -> String {
    let index = index.trim_end_matches('/');
    match name.len() {
        1 => format!("{index}/1/{name}"),
        2 => format!("{index}/2/{name}"),
        3 => format!("{index}/3/{}/{name}", &name[..1]),
        _ => format!("{index}/{}/{}/{name}", &name[..2], &name[2..4]),
    }
}

/// Decides from the index's answer. Anything that does not show the version to be free is an
/// error: an unreadable or shortened answer must not pass for "not published".
fn judge(answer: Result<Response, String>, name: &str, version: &str) -> Result<String, String> {
    let answer = answer.map_err(|error| format!("could not read the index: {error}"))?;
    match answer.status {
        200 => {}
        404 => return Ok(format!("{name} has never been published")),
        status => return Err(format!("unexpected answer from the index: HTTP {status}")),
    }
    let (body, cut) = (answer.body.as_str(), answer.truncated);
    let mut versions = Vec::new();
    let mut unreadable = false;
    for line in body.lines().filter(|line| !line.trim().is_empty()) {
        match serde_json::from_str::<serde_json::Value>(line) {
            Ok(entry) if entry["vers"].is_string() => {
                versions.push(entry["vers"].as_str().unwrap_or_default().to_owned());
            }
            _ => unreadable = true,
        }
    }
    if versions.iter().any(|published| published == version) {
        return Err(format!("{name} {version} is already published"));
    }
    if cut {
        return Err(
            "the index entry is too long to read in full, so the version may be published".into(),
        );
    }
    if unreadable {
        return Err("the index entry has lines that are not versions".into());
    }
    Ok(format!(
        "{name} {version} is not among the {} published versions",
        versions.len()
    ))
}

/// Answers as an index would, from a registry that is a local directory: each version is the
/// directory `<name>/<version>`.
#[binding(port = web::PORT, mode = "production")]
#[derive(Debug)]
pub struct DirectoryIndex {
    pub registry: PathBuf,
}

#[binding]
impl Web for DirectoryIndex {
    fn fetch(&self, url: &str) -> Result<Response, String> {
        let name = url.rsplit('/').next().unwrap_or_default();
        check_name(name)?;
        if !self.registry.is_dir() {
            return Err("the registry directory does not exist".into());
        }
        let directory = self.registry.join(name);
        let mut versions = Vec::new();
        if directory.exists() {
            for entry in std::fs::read_dir(directory).map_err(|error| error.to_string())? {
                let entry = entry.map_err(|error| error.to_string())?;
                let version = entry.file_name().to_string_lossy().into_owned();
                if check_version(&version).is_ok() {
                    versions.push(version);
                }
            }
        }
        versions.sort();
        let mut body = String::new();
        for version in versions {
            body.push_str(&format!("{}\n", serde_json::json!({ "vers": version })));
        }
        Ok(Response {
            status: 200,
            body,
            truncated: false,
        })
    }
}

#[component(id = "Preflight")]
pub struct Preflight<W> {
    #[port(web::PORT)]
    pub port: W,
}

#[component]
impl<W: Web> Preflight<W> {
    /// Succeeds only when the index shows that this version is not published.
    #[transition(
        id = TRANSITION,
        port = web::PORT,
        policy = "release.preflight",
        capability = "web.get"
    )]
    pub fn release_preflight(
        &self,
        index: String,
        name: String,
        version: String,
    ) -> Result<String, String> {
        judge(self.port.fetch(&entry_url(&index, &name)), &name, &version)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::composition::replay_monitor;
    use crate::shell::Scratch;
    use crate::web::ReplayWeb;
    use velocity::{Denial, Session, TransitionError};

    const URL: &str = "https://index.test/wi/dg/widget";

    #[test]
    fn the_index_is_asked_once_per_run() {
        let mut monitor = replay_monitor();
        let mut session = Session::new("preflight-budget", "test");
        let answer = (URL.to_owned(), answer(200, "{\"vers\":\"1.1.0\"}\n", false));
        let preflight = Preflight {
            port: ReplayWeb::new([answer.clone(), answer]),
        };
        let mut ask = || {
            let invocation = session.invocation(&monitor, "preflight");
            preflight.release_preflight(
                &mut monitor,
                &invocation,
                "https://index.test".into(),
                "widget".into(),
                "1.2.0".into(),
            )
        };
        assert_eq!(
            ask().expect("not published").output,
            "widget 1.2.0 is not among the 1 published versions"
        );
        assert!(matches!(
            ask(),
            Err(TransitionError::Denied {
                reason: Denial::Budget,
                ..
            })
        ));
    }

    fn answer(status: u16, body: &str, truncated: bool) -> Result<Response, String> {
        Ok(Response {
            status,
            body: body.to_owned(),
            truncated,
        })
    }

    #[test]
    fn a_version_is_free_only_when_the_answer_shows_it() {
        let judge = |answer| judge(answer, "widget", "1.2.0");
        assert!(judge(answer(200, "", false)).is_ok());
        assert_eq!(
            judge(answer(404, "", false)).as_deref(),
            Ok("widget has never been published")
        );
        assert_eq!(
            judge(answer(
                200,
                "{\"vers\":\"1.1.0\"}\n{\"vers\":\"1.2.0\"}",
                false
            ))
            .unwrap_err(),
            "widget 1.2.0 is already published"
        );
        assert_eq!(
            judge(answer(200, "{\"vers\":\"1.1.0\"}\n{\"ve", true)).unwrap_err(),
            "the index entry is too long to read in full, so the version may be published"
        );
        for unclear in [
            answer(503, "", false),
            Err("Network is unreachable".to_owned()),
            answer(204, "", false),
            answer(200, "<html>maintenance</html>", false),
        ] {
            assert!(judge(unclear.clone()).is_err(), "{unclear:?}");
        }
    }

    #[test]
    fn entries_follow_the_sparse_index_layout() {
        let paths = ["a", "ab", "abc", "abcd"].map(|name| entry_url("https://i.test/", name));
        assert_eq!(
            paths,
            [
                "https://i.test/1/a",
                "https://i.test/2/ab",
                "https://i.test/3/a/abc",
                "https://i.test/ab/cd/abcd"
            ]
        );
    }

    #[test]
    fn a_directory_registry_lists_its_versions() {
        // A test of the binding itself, with no monitor in front of it.
        velocity::outside_monitor("tools.web", || {
            let scratch = Scratch::new("index");
            let index = DirectoryIndex {
                registry: scratch.0.clone(),
            };
            assert_eq!(index.fetch(URL), answer(200, "", false));
            scratch.write("widget/1.0.0/release.json", "{}");
            scratch.write("widget/.staging-1.1.0/release.json", "{}");
            assert_eq!(
                index.fetch(URL),
                answer(200, "{\"vers\":\"1.0.0\"}\n", false)
            );
            let missing = DirectoryIndex {
                registry: scratch.0.join("absent"),
            };
            assert!(missing.fetch(URL).is_err());
        });
    }
}
