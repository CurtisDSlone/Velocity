//! Running a scanner that is another program, and reading what it wrote.
//!
//! A program is started directly from an argument list: no shell ever sees the line, so
//! nothing in it is expanded or split. Its input is closed, it runs in the directory of
//! `Velocity.toml`, and it is killed when its time is up. What it prints is untrusted text:
//! it is read as SARIF 2.1.0 or as one JSON object a line, and anything else is an error,
//! never a pass.
// file-kw: external program cargo-deny sarif subprocess timeout
use std::collections::BTreeMap;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use velocity_core::security::{Severity, Subject};

/// The most results read from one tool. A tool that reports more has the rest counted.
const MOST_RESULTS: usize = 5_000;
/// The most characters kept of one message.
const MESSAGE_CHARS: usize = 2_000;

/// What became of starting a program.
pub enum Outcome {
    Ran {
        code: Option<i32>,
        stdout: Vec<u8>,
        stderr: Vec<u8>,
    },
    NotInstalled,
    Timeout,
    Failed(String),
}

/// Whether a program can be found: one written with a directory, as a file there (from
/// `directory` when it is relative); a bare name on the path, and for `cargo <name>` also as
/// `cargo-<name>` on the path or in cargo's own directory. Cargo's built-in commands are
/// always there.
pub fn installed(command: &[String], directory: &Path) -> bool {
    const BUILT_IN: [&str; 8] = [
        "build", "check", "test", "metadata", "tree", "clippy", "fmt", "run",
    ];
    let Some(program) = command.first() else {
        return false;
    };
    if Path::new(program).components().count() > 1 {
        return directory.join(program).is_file();
    }
    let mut directories: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).collect())
        .unwrap_or_default();
    let found = |name: &str, directories: &[PathBuf]| {
        directories
            .iter()
            .any(|directory| directory.join(name).is_file())
    };
    if !found(program, &directories) {
        return false;
    }
    let sub = command.get(1).filter(|_| program == "cargo");
    match sub {
        Some(sub) if !sub.starts_with('-') && !BUILT_IN.contains(&sub.as_str()) => {
            let home = std::env::var_os("CARGO_HOME")
                .map(PathBuf::from)
                .or_else(|| {
                    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cargo"))
                });
            directories.extend(home.map(|home| home.join("bin")));
            found(&format!("cargo-{sub}"), &directories)
        }
        _ => true,
    }
}

/// Starts `command` in `directory` and waits up to `timeout` for it.
pub fn run(command: &[String], directory: &Path, timeout: Duration) -> Outcome {
    let Some((program, arguments)) = command.split_first() else {
        return Outcome::Failed("the command is empty".into());
    };
    if !installed(command, directory) {
        return Outcome::NotInstalled;
    }
    let mut child = match Command::new(program)
        .args(arguments)
        .current_dir(directory)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Outcome::NotInstalled,
        Err(error) => return Outcome::Failed(format!("{program} could not be started: {error}")),
    };
    // Both pipes are drained as it runs, so a tool that writes a great deal never waits on us.
    let drain = |pipe: Option<Box<dyn std::io::Read + Send>>| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            if let Some(mut pipe) = pipe {
                let _ = pipe.read_to_end(&mut bytes);
            }
            bytes
        })
    };
    let out = drain(child.stdout.take().map(|pipe| Box::new(pipe) as _));
    let err = drain(child.stderr.take().map(|pipe| Box::new(pipe) as _));
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() >= timeout => {
                let _ = child.kill();
                let _ = child.wait();
                return Outcome::Timeout;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(error) => return Outcome::Failed(error.to_string()),
        }
    };
    Outcome::Ran {
        code: status.code(),
        stdout: out.join().unwrap_or_default(),
        stderr: err.join().unwrap_or_default(),
    }
}

/// One result as a tool reported it, before it is a finding.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Raw {
    pub rule: String,
    pub severity: Option<Severity>,
    pub title: Option<String>,
    pub message: String,
    pub file: Option<String>,
    pub line: Option<u64>,
    pub subject: Option<Subject>,
    /// What the tool says identifies the result across runs.
    pub fingerprints: BTreeMap<String, String>,
}

/// Everything read from one tool's output.
#[derive(Debug, Default, PartialEq)]
pub struct Read {
    /// The tool's name and version, as it gave them.
    pub tool: Option<String>,
    pub results: Vec<Raw>,
    /// Results the tool marked as suppressed by its own means.
    pub suppressed: Vec<String>,
    /// Results past the most that are read.
    pub dropped: usize,
}

fn cut(text: &str) -> String {
    text.chars().take(MESSAGE_CHARS).collect()
}

/// The severity of a SARIF level. A result with none is a `warning`, the schema's default.
fn of_level(level: Option<&str>) -> Severity {
    match level.unwrap_or("warning") {
        "error" => Severity::High,
        "note" => Severity::Low,
        "none" => Severity::Info,
        _ => Severity::Medium,
    }
}

/// `security-severity`, a number from 0 to 10 that code-scanning services read from a rule's
/// property bag. It is not part of SARIF. Tools write it as a number or as a string.
fn of_score(value: &serde_json::Value) -> Option<Severity> {
    let score = value
        .as_f64()
        .or_else(|| value.as_str().and_then(|text| text.trim().parse().ok()))?;
    Some(if score >= 9.0 {
        Severity::Critical
    } else if score >= 7.0 {
        Severity::High
    } else if score >= 4.0 {
        Severity::Medium
    } else if score > 0.0 {
        Severity::Low
    } else {
        Severity::Info
    })
}

/// A location's path as it is written from `base`, the directory the tool ran in: relative,
/// with `..` for each directory above it, so that a finding does not hold where on this
/// machine the project is. A path that is not absolute is left as the tool gave it.
fn place(uri: &str, base: &Path) -> String {
    let path = Path::new(uri.strip_prefix("file://").unwrap_or(uri));
    if !path.is_absolute() {
        return path.display().to_string();
    }
    let base = std::fs::canonicalize(base).unwrap_or_else(|_| base.to_path_buf());
    let (from, to): (Vec<_>, Vec<_>) = (base.components().collect(), path.components().collect());
    let shared = from
        .iter()
        .zip(&to)
        .take_while(|(left, right)| left == right)
        .count();
    // Nothing shared but the root: the file is somewhere else altogether.
    if shared <= 1 && base.is_absolute() {
        return path.display().to_string();
    }
    let mut parts: Vec<String> = vec!["..".to_owned(); from.len() - shared];
    parts.extend(
        to[shared..]
            .iter()
            .map(|part| part.as_os_str().to_string_lossy().into_owned()),
    );
    parts.join("/")
}

/// Reads a SARIF 2.1.0 log: the subset the gate uses. `base` is the directory the tool ran in.
pub fn sarif(bytes: &[u8], base: &Path) -> Result<Read, String> {
    let log: serde_json::Value = serde_json::from_slice(bytes)
        .map_err(|error| format!("the output is not JSON: {error}"))?;
    let runs = log["runs"]
        .as_array()
        .ok_or("the output is not a SARIF log: it has no `runs` list")?;
    let mut read = Read::default();
    for run in runs {
        let driver = &run["tool"]["driver"];
        let name = driver["name"]
            .as_str()
            .ok_or("the output is not a SARIF log: a run names no tool")?;
        if read.tool.is_none() {
            read.tool = Some(match driver["version"].as_str() {
                Some(version) => cut(&format!("{name} {version}")),
                None => cut(name),
            });
        }
        let rules: BTreeMap<&str, &serde_json::Value> = driver["rules"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|rule| Some((rule["id"].as_str()?, rule)))
            .collect();
        for result in run["results"].as_array().into_iter().flatten() {
            if matches!(
                result["kind"].as_str(),
                Some("pass" | "notApplicable" | "informational")
            ) {
                continue;
            }
            let id = result["ruleId"]
                .as_str()
                .or(result["rule"]["id"].as_str())
                .unwrap_or("unnamed");
            let message = result["message"]["text"]
                .as_str()
                .ok_or_else(|| format!("a result of rule {} has no message text", cut(id)))?;
            let location = &result["locations"][0]["physicalLocation"];
            let file = location["artifactLocation"]["uri"]
                .as_str()
                .map(|uri| cut(&place(uri, base)));
            let line = location["region"]["startLine"].as_u64();
            // Suppressed by the tool's own means, unless every suppression was turned down.
            let suppressions = result["suppressions"].as_array();
            if suppressions.is_some_and(|all| {
                !all.is_empty()
                    && all
                        .iter()
                        .any(|one| one["status"].as_str() != Some("rejected"))
            }) {
                let why = suppressions
                    .into_iter()
                    .flatten()
                    .filter_map(|one| one["justification"].as_str().or(one["kind"].as_str()))
                    .collect::<Vec<_>>()
                    .join("; ");
                read.suppressed.push(cut(&format!(
                    "{}{}: {}",
                    cut(id),
                    file.as_deref()
                        .map(|file| format!(" at {file}"))
                        .unwrap_or_default(),
                    if why.is_empty() { "suppressed" } else { &why }
                )));
                continue;
            }
            if read.results.len() == MOST_RESULTS {
                read.dropped += 1;
                continue;
            }
            let rule = rules.get(id);
            let level = result["level"]
                .as_str()
                .or_else(|| rule.and_then(|rule| rule["defaultConfiguration"]["level"].as_str()));
            let severity = rule
                .and_then(|rule| of_score(&rule["properties"]["security-severity"]))
                .or_else(|| of_score(&result["properties"]["security-severity"]))
                .unwrap_or_else(|| of_level(level));
            let mut fingerprints = BTreeMap::new();
            for bag in ["partialFingerprints", "fingerprints"] {
                for (key, value) in result[bag].as_object().into_iter().flatten() {
                    if let Some(value) = value.as_str() {
                        fingerprints.insert(cut(key), cut(value));
                    }
                }
            }
            read.results.push(Raw {
                rule: cut(id),
                severity: Some(severity),
                title: rule
                    .and_then(|rule| rule["shortDescription"]["text"].as_str())
                    .map(cut),
                message: cut(message),
                file,
                line,
                subject: None,
                fingerprints,
            });
        }
    }
    Ok(read)
}

/// A subject written as `kind:id`, such as `transition:mail.send.v1` or `dependency:serde`.
pub fn subject(text: &str) -> Option<Subject> {
    const KINDS: [&str; 9] = [
        "transition",
        "policy",
        "binding",
        "component",
        "dependency",
        "file",
        "trace",
        "profile",
        "project",
    ];
    let (kind, id) = text.split_once(':')?;
    (KINDS.contains(&kind) && !id.is_empty()).then(|| Subject {
        kind: kind.to_owned(),
        id: cut(id),
    })
}

/// Reads one JSON object a line: `rule` and `message`, and optionally `severity`, `title`,
/// `file`, `line`, `subject` and `fingerprint`. A line that is not such an object is an
/// error: a tool whose output cannot be read has shown nothing.
pub fn jsonl(bytes: &[u8]) -> Result<Read, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "the output is not UTF-8 text")?;
    let mut read = Read::default();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let number = index + 1;
        let object: serde_json::Value = serde_json::from_str(line)
            .map_err(|error| format!("line {number} is not JSON: {error}"))?;
        let field = |name: &str| {
            object[name]
                .as_str()
                .filter(|text| !text.is_empty())
                .ok_or_else(|| format!("line {number} has no `{name}`"))
        };
        if !object.is_object() {
            return Err(format!("line {number} is not a JSON object"));
        }
        let (rule, message) = (field("rule")?, field("message")?);
        let severity = match object["severity"].as_str() {
            None if object["severity"].is_null() => None,
            Some(word) => Some(Severity::parse(word).ok_or_else(|| {
                format!("line {number}: `severity` is not critical, high, medium, low or info")
            })?),
            None => return Err(format!("line {number}: `severity` is not a word")),
        };
        if read.results.len() == MOST_RESULTS {
            read.dropped += 1;
            continue;
        }
        read.results.push(Raw {
            rule: cut(rule),
            severity,
            title: object["title"].as_str().map(cut),
            message: cut(message),
            file: object["file"].as_str().map(cut),
            line: object["line"].as_u64(),
            subject: match object["subject"].as_str() {
                None => None,
                Some(text) => Some(subject(text).ok_or_else(|| {
                    format!(
                        "line {number}: `subject` is not `<kind>:<id>` with a kind the gate knows"
                    )
                })?),
            },
            fingerprints: object["fingerprint"]
                .as_str()
                .map(|print| BTreeMap::from([("fingerprint".to_owned(), cut(print))]))
                .unwrap_or_default(),
        });
    }
    Ok(read)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `cargo deny --format sarif check licenses` (0.22.3) printed for a crate whose
    /// licence its `deny.toml` did not allow, recorded on 2026-12-31 with the paths shortened.
    const DENY: &str = include_str!("fixtures/cargo-deny.sarif");

    #[test]
    fn a_log_cargo_deny_wrote_is_read_with_its_levels_places_and_fingerprints() {
        let read = sarif(DENY.as_bytes(), Path::new("/work/sample")).unwrap();
        assert_eq!(read.tool.as_deref(), Some("cargo-deny 0.22.3"));
        assert_eq!(read.results.len(), 2);
        let rejected = &read.results[0];
        assert_eq!(rejected.rule, "l:rejected");
        assert_eq!(rejected.severity, Some(Severity::High));
        assert_eq!(rejected.message, "failed to satisfy license requirements");
        assert_eq!(
            rejected.title.as_deref(),
            Some("A license was not explicitly accepted")
        );
        assert_eq!(
            (rejected.file.as_deref(), rejected.line),
            (Some("Cargo.toml"), Some(4))
        );
        assert_eq!(
            rejected.fingerprints["cargo-deny/krate"],
            "path+file:///work/sample#denysample@0.1.0"
        );
        assert_eq!(read.results[1].severity, Some(Severity::Medium));
        assert_eq!(read.results[1].file.as_deref(), Some("deny.toml"));
        assert!(read.suppressed.is_empty());
    }

    fn log(results: &str, rules: &str) -> String {
        format!(
            r#"{{"version":"2.1.0","runs":[{{"tool":{{"driver":{{"name":"t","rules":[{rules}]}}}},"results":[{results}]}}]}}"#
        )
    }

    #[test]
    fn levels_kinds_scores_and_suppressions_are_read_as_the_standard_says() {
        let results = r#"
            {"ruleId":"a","message":{"text":"no level"}},
            {"ruleId":"b","level":"note","message":{"text":"note"}},
            {"ruleId":"c","level":"none","message":{"text":"none"}},
            {"ruleId":"d","kind":"pass","message":{"text":"passed"}},
            {"ruleId":"e","kind":"informational","message":{"text":"told"}},
            {"ruleId":"scored","level":"note","message":{"text":"scored"}},
            {"ruleId":"byrule","message":{"text":"rule default"}},
            {"ruleId":"hushed","message":{"text":"x"},"suppressions":[{"kind":"inSource","justification":"known"}],
             "locations":[{"physicalLocation":{"artifactLocation":{"uri":"src/a.rs"}}}]},
            {"ruleId":"refused","message":{"text":"x"},"suppressions":[{"kind":"external","status":"rejected"}]}"#;
        let rules = r#"{"id":"scored","properties":{"security-severity":"9.1"}},
            {"id":"byrule","defaultConfiguration":{"level":"error"}}"#;
        let read = sarif(log(results, rules).as_bytes(), Path::new("/")).unwrap();
        let levels: Vec<(&str, Severity)> = read
            .results
            .iter()
            .map(|raw| (raw.rule.as_str(), raw.severity.unwrap()))
            .collect();
        assert_eq!(
            levels,
            [
                ("a", Severity::Medium),
                ("b", Severity::Low),
                ("c", Severity::Info),
                ("scored", Severity::Critical),
                ("byrule", Severity::High),
                ("refused", Severity::Medium),
            ]
        );
        assert_eq!(read.suppressed, ["hushed at src/a.rs: known"]);
        for (score, level) in [
            (7.0, Severity::High),
            (4.0, Severity::Medium),
            (0.1, Severity::Low),
        ] {
            assert_eq!(of_score(&serde_json::json!(score)), Some(level));
        }
    }

    #[test]
    fn output_that_is_not_a_log_is_an_error_and_never_a_clean_result() {
        for (hostile, said) in [
            ("", "not JSON"),
            ("<html>", "not JSON"),
            ("{}", "no `runs` list"),
            (r#"{"runs":{}}"#, "no `runs` list"),
            (r#"{"runs":[{}]}"#, "names no tool"),
            (
                r#"{"runs":[{"tool":{"driver":{"name":7}}}]}"#,
                "names no tool",
            ),
        ] {
            let error = sarif(hostile.as_bytes(), Path::new("/")).unwrap_err();
            assert!(error.contains(said), "{hostile}: {error}");
        }
        // Nested past what the reader allows, which is how a log is made to exhaust a stack.
        let deep = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
        assert!(sarif(deep.as_bytes(), Path::new("/")).is_err());
        let error = sarif(log(r#"{"ruleId":"a"}"#, "").as_bytes(), Path::new("/")).unwrap_err();
        assert!(error.contains("no message text"), "{error}");
        // Fields of the wrong type are no result's level, place or print, and stop nothing.
        let odd = r#"{"ruleId":"a","level":7,"message":{"text":"m"},"locations":"x","partialFingerprints":[1],"suppressions":"no"}"#;
        let read = sarif(log(odd, "").as_bytes(), Path::new("/")).unwrap();
        assert_eq!(read.results[0].severity, Some(Severity::Medium));
        assert_eq!(read.results[0].file, None);
        // Text of any length is cut, and results past the most are counted, not kept.
        let long = "m".repeat(MESSAGE_CHARS * 3);
        let one = format!(r#"{{"ruleId":"{long}","message":{{"text":"{long}"}}}}"#);
        let many = vec![one; MOST_RESULTS + 3].join(",");
        let read = sarif(log(&many, "").as_bytes(), Path::new("/")).unwrap();
        assert_eq!((read.results.len(), read.dropped), (MOST_RESULTS, 3));
        assert_eq!(read.results[0].message.len(), MESSAGE_CHARS);
        assert_eq!(read.results[0].rule.len(), MESSAGE_CHARS);
    }

    #[test]
    fn json_lines_are_read_and_a_line_that_is_not_one_is_an_error() {
        let read = jsonl(
            br#"{"rule":"weak-hash","message":"md5 for a session token","severity":"high","file":"src/session.rs","line":41,"subject":"transition:session.open.v1"}

{"rule":"other","message":"m","fingerprint":"abc","title":"T"}
"#,
        )
        .unwrap();
        assert_eq!(read.results.len(), 2);
        let first = &read.results[0];
        assert_eq!(first.severity, Some(Severity::High));
        assert_eq!(
            (first.file.as_deref(), first.line),
            (Some("src/session.rs"), Some(41))
        );
        assert_eq!(
            first.subject,
            Some(Subject {
                kind: "transition".into(),
                id: "session.open.v1".into()
            })
        );
        assert_eq!(
            read.results[1].severity, None,
            "absent, which the gate reads as medium"
        );
        assert_eq!(read.results[1].fingerprints["fingerprint"], "abc");
        for (bad, said) in [
            ("not json", "line 1 is not JSON"),
            ("[1]", "line 1 is not a JSON object"),
            (r#"{"rule":"r"}"#, "no `message`"),
            (r#"{"message":"m"}"#, "no `rule`"),
            (
                r#"{"rule":"r","message":"m","severity":"severe"}"#,
                "`severity` is not",
            ),
            (
                r#"{"rule":"r","message":"m","severity":3}"#,
                "`severity` is not a word",
            ),
            (
                r#"{"rule":"r","message":"m","subject":"nonsense"}"#,
                "`subject` is not",
            ),
            (
                "{\"rule\":\"r\",\"message\":\"m\"}\noops",
                "line 2 is not JSON",
            ),
        ] {
            let error = jsonl(bad.as_bytes()).unwrap_err();
            assert!(error.contains(said), "{bad}: {error}");
        }
        assert!(jsonl(&[0xff, 0xfe]).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_program_is_started_with_no_shell_and_killed_when_its_time_is_up() {
        let directory = tempfile::tempdir().unwrap();
        let command = |words: &[&str]| words.iter().map(|w| (*w).to_owned()).collect::<Vec<_>>();
        // What a shell would expand or split is handed over as it is written.
        let Outcome::Ran { code, stdout, .. } = run(
            &command(&["printf", "%s|", "$HOME", "a b", "; touch made", "`id`"]),
            directory.path(),
            Duration::from_secs(10),
        ) else {
            panic!("printf did not run");
        };
        assert_eq!(code, Some(0));
        assert_eq!(
            String::from_utf8(stdout).unwrap(),
            "$HOME|a b|; touch made|`id`|"
        );
        assert!(!directory.path().join("made").exists());
        // Its input is closed, so one that reads it does not wait.
        let Outcome::Ran { stdout, .. } = run(
            &command(&["cat"]),
            directory.path(),
            Duration::from_secs(10),
        ) else {
            panic!("cat did not run");
        };
        assert!(stdout.is_empty());
        let started = Instant::now();
        assert!(matches!(
            run(
                &command(&["sleep", "30"]),
                directory.path(),
                Duration::from_millis(100)
            ),
            Outcome::Timeout
        ));
        assert!(started.elapsed() < Duration::from_secs(5));
        assert!(matches!(
            run(
                &command(&["velocity-no-such-program"]),
                directory.path(),
                Duration::from_secs(1)
            ),
            Outcome::NotInstalled
        ));
        assert!(matches!(
            run(
                &command(&["cargo", "velocity-no-such-subcommand"]),
                directory.path(),
                Duration::from_secs(1)
            ),
            Outcome::NotInstalled
        ));
        assert!(matches!(
            run(&[], directory.path(), Duration::from_secs(1)),
            Outcome::Failed(_)
        ));
    }

    #[test]
    fn a_location_is_written_from_where_the_tool_ran_and_not_from_the_root_of_the_machine() {
        let root = tempfile::tempdir().expect("directory");
        let base = root.path().join("workspace/app");
        std::fs::create_dir_all(&base).expect("directory");
        let base = std::fs::canonicalize(&base).expect("path");
        let uri = |path: &Path| format!("file://{}", path.display());
        assert_eq!(place(&uri(&base.join("src/lib.rs")), &base), "src/lib.rs");
        assert_eq!(
            place(&uri(&base.parent().unwrap().join("deny.toml")), &base),
            "../deny.toml"
        );
        assert_eq!(place("src/lib.rs", &base), "src/lib.rs");
        // The directory the gate is given may be relative, as `--config` often is.
        assert_eq!(
            place(
                &uri(&std::env::current_dir().unwrap().join("Cargo.toml")),
                Path::new(".")
            ),
            "Cargo.toml"
        );
    }
}
