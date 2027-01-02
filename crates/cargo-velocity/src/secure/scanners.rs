//! The scanners the gate has built in.
//!
//! Each reads something Velocity already holds (the sources, `Cargo.lock`, the composition, the
//! policies, the stored traces) or runs one fixed command of a tool that exists for the job.
//! A tool that is not installed makes its scanner `not_run`; it is never a pass. No command
//! line here comes from a file a project can edit.
// file-kw: vulnerability license advisory dependency audit checks
use super::secrets;
use super::source;
use super::tools::{self, Outcome, Raw};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;
use velocity_core::security::{Binary, Evidence, Scanner, Severity, Subject};
use velocity_core::{BindingMode, CompositionDescriptor, Policy};

/// Every built-in scanner with the SSDF tasks it gives evidence for, in the order a report
/// lists them.
pub const BUILT_IN: [(&str, &[&str]); 11] = [
    ("advisories", &["RV.1.1", "RV.1.2", "PW.4.4"]),
    ("supply-chain", &["PW.4.1", "PW.4.4"]),
    ("sbom", &["PS.3.2", "PW.4.4"]),
    ("vet", &["PW.4.1"]),
    ("binaries", &["PS.2.1", "PS.3.2"]),
    ("secrets-source", &["PS.1.1", "PW.7.2"]),
    ("secrets-traces", &["PW.8.2"]),
    ("crypto", &["PW.4.1", "PW.5.1"]),
    ("unsafe", &["PW.5.1"]),
    ("profile", &["PW.6.1", "PW.6.2"]),
    ("posture", &["PW.1.2", "PW.2.1", "PW.9.1"]),
];

/// How long a built-in command may take.
const TIMEOUT: Duration = Duration::from_secs(300);

/// Crates that implement MD5, SHA-1, DES or RC4, by the names they have on crates.io (each
/// checked there on 2026-12-31).
const WEAK: [(&str, &str); 8] = [
    ("md5", "MD5"),
    ("md-5", "MD5"),
    ("md4", "MD4"),
    ("sha1", "SHA-1"),
    ("sha-1", "SHA-1"),
    ("sha1_smol", "SHA-1"),
    ("des", "DES"),
    ("rc4", "RC4"),
];

/// Crates that do cryptography. A binding naming one is listed in the crypto inventory, and
/// one the application depends on directly with no binding naming it is reported.
const CRYPTO: [&str; 28] = [
    "aes",
    "aes-gcm",
    "age",
    "argon2",
    "aws-lc-rs",
    "bcrypt",
    "blake2",
    "blake3",
    "chacha20poly1305",
    "ed25519-dalek",
    "hkdf",
    "hmac",
    "k256",
    "native-tls",
    "openssl",
    "orion",
    "p256",
    "pbkdf2",
    "ring",
    "rsa",
    "rustls",
    "scrypt",
    "sha2",
    "sha3",
    "sodiumoxide",
    "x25519-dalek",
    "md-5",
    "sha1",
];

/// One thing a scanner found, before it has an identity.
#[derive(Clone, Debug)]
pub struct Found {
    pub rule: String,
    pub severity: Severity,
    pub title: String,
    pub message: String,
    pub subject: Subject,
    pub at: Option<String>,
    pub version: Option<String>,
    /// What identifies it across runs. No line number and no dependency version.
    pub anchor: String,
    pub repair: String,
}

/// What one scanner did.
#[derive(Debug)]
pub struct Scanned {
    pub scanner: Scanner,
    pub found: Vec<Found>,
    pub suppressed: Vec<String>,
    pub evidence: Evidence,
    pub elapsed_ms: u64,
}

impl Scanned {
    pub fn new(id: &str, kind: &str, ssdf: Vec<String>) -> Self {
        Self {
            scanner: Scanner {
                id: id.to_owned(),
                kind: kind.to_owned(),
                status: "clean".to_owned(),
                why: None,
                tool: None,
                ssdf,
                command: None,
                note: None,
            },
            found: Vec::new(),
            suppressed: Vec::new(),
            evidence: Evidence::default(),
            elapsed_ms: 0,
        }
    }

    fn built_in(id: &str) -> Self {
        let tasks = BUILT_IN
            .iter()
            .find(|(known, _)| *known == id)
            .map(|(_, tasks)| tasks.iter().map(|task| (*task).to_owned()).collect())
            .unwrap_or_default();
        Self::new(id, "builtin", tasks)
    }

    pub fn not_run(mut self, why: &str, note: Option<String>) -> Self {
        self.scanner.status = "not_run".to_owned();
        self.scanner.why = Some(why.to_owned());
        self.scanner.note = note;
        self
    }

    pub fn error(mut self, note: String) -> Self {
        self.scanner.status = "error".to_owned();
        self.scanner.note = Some(note);
        self
    }

    /// `findings` when there are any, whatever their severity.
    pub fn settled(mut self) -> Self {
        if self.scanner.status == "clean" && !self.found.is_empty() {
            self.scanner.status = "findings".to_owned();
        }
        self
    }
}

/// One file the source scanners read.
pub struct SourceFile {
    /// Relative to the directory of `Velocity.toml`, with `/` between its parts.
    pub path: String,
    pub text: String,
    /// What the Rust rules found, for a `.rs` file that parses.
    pub rust: Option<source::Scanned>,
    pub test: bool,
}

/// One stored trace, as the text a person reviews.
pub struct Trace {
    pub test: String,
    pub name: String,
    pub text: String,
}

/// What the scanners are given. Everything is read before any of them starts.
pub struct Context<'a> {
    /// Where `Velocity.toml` is. Commands run here and paths are relative to it.
    pub directory: PathBuf,
    pub offline: bool,
    pub binaries: &'a [String],
    /// The `[[outside]]` paths.
    pub outside: Vec<String>,
    /// The `[[checks]]` and `[[tests]]` commands, by id.
    pub commands: Vec<(String, Vec<String>)>,
    pub files: Vec<SourceFile>,
    pub traces: Vec<Trace>,
    /// The composition selected in the store, with its object id.
    pub composition: Option<(String, CompositionDescriptor)>,
    pub composition_accepted: bool,
    /// Whether `[[outside]]` is what a person accepted.
    pub outside_accepted: bool,
    pub policies: Result<Vec<Policy>, String>,
}

fn words(command: &[&str]) -> Vec<String> {
    command.iter().map(|word| (*word).to_owned()).collect()
}

fn hash(bytes: &[u8]) -> String {
    crate::hash_bytes(bytes)
}

/// The files under `directory` the source scanners read: Rust, TOML, YAML, JSON and `.env`
/// files that git does not ignore. A hidden directory is never entered, nor one named
/// `target`, so a store, a `.git` or a directory of secrets is not read. `Cargo.lock` and a
/// file over a megabyte are left out.
pub fn files(directory: &Path) -> Vec<SourceFile> {
    const MOST: u64 = 1_000_000;
    let root = if directory.as_os_str().is_empty() {
        Path::new(".")
    } else {
        directory
    };
    let mut found = Vec::new();
    let walk = ignore::WalkBuilder::new(root)
        .hidden(false)
        .sort_by_file_name(|left, right| left.cmp(right))
        .filter_entry(|entry| {
            let name = entry.file_name().to_string_lossy();
            let directory = entry.file_type().is_some_and(|kind| kind.is_dir());
            if entry.depth() == 0 {
                return true;
            }
            name != ".secret" && !(directory && (name.starts_with('.') || name == "target"))
        })
        .build();
    for entry in walk.flatten() {
        let path = entry.path();
        if !entry.file_type().is_some_and(|kind| kind.is_file()) {
            continue;
        }
        let name = entry.file_name().to_string_lossy();
        let extension = path.extension().and_then(|extension| extension.to_str());
        let wanted = matches!(
            extension,
            Some("rs" | "toml" | "yaml" | "yml" | "json" | "env")
        ) || name.starts_with(".env");
        if !wanted || name == "Cargo.lock" {
            continue;
        }
        if entry.metadata().is_ok_and(|data| data.len() > MOST) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(path) else {
            continue;
        };
        let relative = path.strip_prefix(root).unwrap_or(path);
        let shown = relative
            .components()
            .map(|part| part.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/");
        found.push((path.to_path_buf(), shown, text, extension == Some("rs")));
    }
    // Which files are test code is a question about all of them at once: the attribute that
    // says so is on the `mod` line in another file.
    let parsed: Vec<Option<&'static syn::File>> = found
        .iter()
        .map(|(_, _, text, rust)| rust.then(|| crate::parsed::file(text).as_ref()).flatten())
        .collect();
    let listed: Vec<(&Path, Option<&syn::File>)> = found
        .iter()
        .zip(&parsed)
        .filter(|((_, _, _, rust), _)| *rust)
        .map(|((path, _, _, _), file)| (path.as_path(), *file))
        .collect();
    let mut tests = crate::effects::test_files(&listed).into_iter();
    found
        .iter()
        .zip(&parsed)
        .map(|((_, shown, text, rust), file)| {
            let declared_test = if *rust {
                tests.next().unwrap_or(false)
            } else {
                false
            };
            let in_tests = shown
                .split('/')
                .any(|part| matches!(part, "tests" | "benches"));
            SourceFile {
                path: shown.clone(),
                text: text.clone(),
                rust: file.map(source::scan),
                test: declared_test || in_tests,
            }
        })
        .collect()
}

/// `name@version` out of a cargo package id, which is written `source#name@version` or, for
/// a package named after its directory, `source/name#version`.
fn krate(id: &str) -> Option<(String, String)> {
    let (source, last) = id.rsplit_once('#')?;
    match last.split_once('@') {
        Some((name, version)) => Some((name.to_owned(), version.to_owned())),
        None => {
            let name = source.rsplit('/').next()?;
            Some((name.to_owned(), last.to_owned()))
        }
    }
}

/// A RustSec advisory id anywhere in a text.
fn advisory(text: &str) -> Option<String> {
    const PREFIX: &str = "RUSTSEC-";
    text.match_indices(PREFIX).find_map(|(start, _)| {
        let rest = &text.as_bytes()[start + PREFIX.len()..];
        let shaped = rest.len() >= 9
            && rest[..4].iter().all(u8::is_ascii_digit)
            && rest[4] == b'-'
            && rest[5..9].iter().all(u8::is_ascii_digit);
        shaped.then(|| text[start..start + PREFIX.len() + 9].to_owned())
    })
}

/// The trimmed text of one line of a file under `directory`, hashed, so that a result with no
/// fingerprint of its own keeps its identity while lines above it come and go.
fn line_hash(directory: &Path, file: &str, line: Option<u64>) -> Option<String> {
    let line = usize::try_from(line?).ok()?.checked_sub(1)?;
    let text = std::fs::read_to_string(directory.join(file)).ok()?;
    text.lines()
        .nth(line)
        .map(|line| hash(line.trim().as_bytes()))
}

/// A tool's result as a finding. `fixed` is a severity the entry sets for every result, and
/// `by_rule` one it sets for a rule.
pub fn of_raw(
    raw: Raw,
    directory: &Path,
    fixed: Option<Severity>,
    by_rule: &BTreeMap<String, Severity>,
) -> Found {
    let package = raw
        .fingerprints
        .get("cargo-deny/krate")
        .and_then(|id| krate(id));
    let said =
        advisory(&raw.message).or_else(|| raw.fingerprints.values().find_map(|v| advisory(v)));
    let rule = said.clone().unwrap_or_else(|| raw.rule.clone());
    let mut anchor: Vec<String> = Vec::new();
    for (key, value) in &raw.fingerprints {
        if key == "cargo-deny/krate" || key.ends_with("/loc") {
            continue;
        }
        anchor.push(format!("{key}={value}"));
    }
    anchor.extend(said);
    let (subject, version) = match (&raw.subject, &package) {
        (Some(subject), _) => (subject.clone(), None),
        (None, Some((name, version))) => {
            anchor.push(name.clone());
            (
                Subject {
                    kind: "dependency".to_owned(),
                    id: format!("{name}@{version}"),
                },
                Some(version.clone()),
            )
        }
        (None, None) => {
            let file = raw.file.clone().unwrap_or_default();
            anchor.push(file.clone());
            if raw
                .fingerprints
                .keys()
                .all(|key| key.ends_with("/loc") || key.ends_with("/id"))
            {
                anchor.extend(line_hash(directory, &file, raw.line));
            }
            let subject = if file.is_empty() {
                Subject {
                    kind: "project".to_owned(),
                    id: String::new(),
                }
            } else {
                Subject {
                    kind: "file".to_owned(),
                    id: file,
                }
            };
            (subject, None)
        }
    };
    if let Some(subject) = &raw.subject {
        anchor.push(format!("{}:{}", subject.kind, subject.id));
        anchor.extend(raw.file.clone());
    }
    let severity = by_rule
        .get(&raw.rule)
        .copied()
        .or(fixed)
        .or(raw.severity)
        .unwrap_or_default();
    let at = raw.file.as_ref().map(|file| match raw.line {
        Some(line) => format!("{file}:{line}"),
        None => file.clone(),
    });
    let repair = if subject.kind == "dependency" {
        "Update or replace the crate. If that cannot be done in this change, tell the person, who may waive the finding at a terminal."
    } else {
        "Fix what the tool reports. Do not silence it with an ignore comment or an ignore file. If it cannot be fixed in this change, tell the person, who may waive the finding at a terminal."
    };
    Found {
        title: raw.title.unwrap_or_else(|| rule.clone()),
        rule,
        severity,
        message: raw.message,
        subject,
        at,
        version,
        anchor: anchor.join("|"),
        repair: repair.to_owned(),
    }
}

/// Runs one fixed command whose standard output is SARIF.
fn sarif_command(mut scanned: Scanned, command: &[String], context: &Context) -> Scanned {
    scanned.scanner.command = Some(command.to_vec());
    if !tools::installed(command, &context.directory) {
        return scanned.not_run("not_installed", None);
    }
    match tools::run(command, &context.directory, TIMEOUT) {
        Outcome::NotInstalled => scanned.not_run("not_installed", None),
        Outcome::Timeout => scanned.not_run("timeout", None),
        Outcome::Failed(error) => scanned.error(error),
        Outcome::Ran { stdout, stderr, .. } => match tools::sarif(&stdout, &context.directory) {
            Ok(read) => {
                scanned.scanner.tool = read.tool;
                scanned.suppressed = read.suppressed;
                if read.dropped > 0 {
                    scanned.scanner.note =
                        Some(format!("{} further results were not read", read.dropped));
                }
                scanned.found = read
                    .results
                    .into_iter()
                    .map(|raw| of_raw(raw, &context.directory, None, &BTreeMap::new()))
                    .collect();
                scanned
            }
            Err(error) => {
                let said = String::from_utf8_lossy(&stderr);
                let last = said.lines().rev().find(|line| !line.trim().is_empty());
                scanned.error(match last {
                    Some(last) => format!("{error}; the tool said: {}", last.trim()),
                    None => error,
                })
            }
        },
    }
}

/// `cargo deny check <checks>`, read as SARIF so that each advisory, licence and ban is a
/// finding of its own. `deny.toml` stays the policy.
fn deny(id: &str, checks: &[&str], context: &Context) -> Scanned {
    let mut command = words(&["cargo", "deny"]);
    if context.offline {
        command.push("--offline".to_owned());
    }
    command.extend(words(&["--format", "sarif", "check"]));
    command.extend(words(checks));
    let mut scanned = sarif_command(Scanned::built_in(id), &command, context);
    if context.offline && id == "advisories" && scanned.scanner.note.is_none() {
        scanned.scanner.note =
            Some("run offline: the advisory database was not refreshed".to_owned());
    }
    if id == "advisories" {
        scanned.suppressed.extend(deny_ignores(&context.directory));
    }
    scanned
}

/// The file cargo-deny reads for a package in `directory`: the nearest, under any of the three
/// names it looks for.
pub fn deny_config(directory: &Path) -> Option<PathBuf> {
    nearest(directory, &["deny.toml", ".deny.toml", ".cargo/deny.toml"])
}

/// The advisories `deny.toml` tells cargo-deny to ignore. That is the tool's own suppression:
/// the gate cannot stop the file being edited, and it can make sure an entry is seen.
fn deny_ignores(directory: &Path) -> Vec<String> {
    let Some(path) = deny_config(directory) else {
        return Vec::new();
    };
    let Some(table) = std::fs::read_to_string(path)
        .ok()
        .and_then(|text| text.parse::<toml::Table>().ok())
    else {
        return Vec::new();
    };
    table
        .get("advisories")
        .and_then(|advisories| advisories.get("ignore"))
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            entry
                .as_str()
                .or_else(|| entry.get("id").and_then(toml::Value::as_str))
                .or_else(|| entry.get("crate").and_then(toml::Value::as_str))
        })
        .map(|id| format!("advisories: deny.toml ignores {id}"))
        .collect()
}

/// The nearest file of this name in `directory` or a directory above it.
pub fn upward(directory: &Path, name: &str) -> Option<PathBuf> {
    nearest(directory, &[name])
}

/// The first of these names in the nearest directory that has one.
fn nearest(directory: &Path, names: &[&str]) -> Option<PathBuf> {
    let start = std::fs::canonicalize(if directory.as_os_str().is_empty() {
        Path::new(".")
    } else {
        directory
    })
    .ok()?;
    start
        .ancestors()
        .flat_map(|directory| names.iter().map(|name| directory.join(name)))
        .find(|path| path.is_file())
}

/// The manifest of the workspace `directory` is in: the nearest `Cargo.toml` above it that has
/// a `[workspace]` table, or else the nearest one.
fn workspace_manifest(directory: &Path) -> Option<(PathBuf, toml::Table)> {
    let start = std::fs::canonicalize(if directory.as_os_str().is_empty() {
        Path::new(".")
    } else {
        directory
    })
    .ok()?;
    let mut nearest = None;
    for directory in start.ancestors() {
        let path = directory.join("Cargo.toml");
        let Some(table) = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| text.parse::<toml::Table>().ok())
        else {
            continue;
        };
        if table.contains_key("workspace") {
            return Some((path, table));
        }
        nearest.get_or_insert((path, table));
    }
    nearest
}

/// A CycloneDX bill of materials from `cargo cyclonedx`, kept as evidence. The tool writes a
/// file beside every `Cargo.toml` of the workspace; each is read, taken out of the tree
/// again, and stored without the two fields that differ on every run.
fn sbom(context: &Context) -> Scanned {
    // One fixed name, so the stored command is the same on every run. A file of this name is
    // the gate's own and is removed.
    let name = "velocity-secure-sbom";
    let command = words(&[
        "cargo",
        "cyclonedx",
        "--format",
        "json",
        "--spec-version",
        "1.5",
        "--override-filename",
        name,
    ]);
    let mut scanned = Scanned::built_in("sbom");
    scanned.scanner.command = Some(command.clone());
    if !tools::installed(&command, &context.directory) {
        return scanned.not_run("not_installed", None);
    }
    let outcome = tools::run(&command, &context.directory, TIMEOUT);
    // Whatever happened, nothing the tool wrote stays in the tree.
    let root = workspace_manifest(&context.directory)
        .and_then(|(path, _)| path.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| context.directory.clone());
    let wanted = format!("{name}.json");
    let mut documents = BTreeMap::new();
    let walk = ignore::WalkBuilder::new(&root)
        .standard_filters(false)
        .filter_entry(|entry| {
            let name = entry.file_name().to_string_lossy();
            entry.depth() == 0 || !(name.starts_with('.') || name == "target")
        })
        .build();
    for entry in walk.flatten() {
        if entry.file_name().to_string_lossy() != wanted {
            continue;
        }
        let bytes = std::fs::read(entry.path());
        let _ = std::fs::remove_file(entry.path());
        let Some(mut document) = bytes
            .ok()
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        else {
            continue;
        };
        if let Some(fields) = document.as_object_mut() {
            fields.remove("serialNumber");
        }
        if let Some(metadata) = document["metadata"].as_object_mut() {
            metadata.remove("timestamp");
        }
        let place = entry
            .path()
            .parent()
            .and_then(|parent| parent.strip_prefix(&root).ok())
            .map(|relative| relative.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default();
        documents.insert(place, document);
    }
    match outcome {
        Outcome::NotInstalled => scanned.not_run("not_installed", None),
        Outcome::Timeout => scanned.not_run("timeout", None),
        Outcome::Failed(error) => scanned.error(error),
        Outcome::Ran { code, stderr, .. } if code != Some(0) || documents.is_empty() => {
            let said = String::from_utf8_lossy(&stderr);
            let last = said.lines().rev().find(|line| !line.trim().is_empty());
            scanned.error(format!(
                "cargo cyclonedx wrote no bill of materials: {}",
                last.map_or("it said nothing", str::trim)
            ))
        }
        Outcome::Ran { .. } => {
            scanned.scanner.tool = documents
                .values()
                .find_map(|document| {
                    let tool = &document["metadata"]["tools"][0];
                    Some(format!(
                        "{} {}",
                        tool["name"].as_str()?,
                        tool["version"].as_str()?
                    ))
                })
                .or_else(|| Some("cargo-cyclonedx".to_owned()));
            scanned.scanner.note = Some(format!(
                "{} CycloneDX 1.5 documents, one for each package of the workspace",
                documents.len()
            ));
            // Its text, for the gate to store as an object.
            scanned.evidence.sbom = serde_json::to_string(&serde_json::json!({
                "kind": "security-sbom",
                "format": "CycloneDX 1.5 JSON",
                "packages": documents,
            }))
            .ok();
            scanned
        }
    }
}

/// `cargo vet`, where a person keeps a `supply-chain` directory. Only whether it passes is
/// read: nothing here reads its report.
fn vet(context: &Context) -> Scanned {
    let scanned = Scanned::built_in("vet");
    let kept = workspace_manifest(&context.directory)
        .and_then(|(path, _)| path.parent().map(|root| root.join("supply-chain")))
        .is_some_and(|directory| directory.is_dir());
    if !kept {
        return scanned.not_run(
            "not_applicable",
            Some("no supply-chain directory: nobody has run `cargo vet init` here".to_owned()),
        );
    }
    let command = words(&["cargo", "vet", "--locked"]);
    let mut scanned = scanned;
    scanned.scanner.command = Some(command.clone());
    if !tools::installed(&command, &context.directory) {
        return scanned.not_run("not_installed", None);
    }
    match tools::run(&command, &context.directory, TIMEOUT) {
        Outcome::NotInstalled => scanned.not_run("not_installed", None),
        Outcome::Timeout => scanned.not_run("timeout", None),
        Outcome::Failed(error) => scanned.error(error),
        Outcome::Ran { code: Some(0), .. } => scanned,
        Outcome::Ran { .. } => {
            scanned.found.push(Found {
                rule: "unvetted".to_owned(),
                severity: Severity::Medium,
                title: "cargo vet does not pass".to_owned(),
                message: "`cargo vet --locked` found crates nobody has audited or exempted. Run it to see which.".to_owned(),
                subject: Subject {
                    kind: "project".to_owned(),
                    id: String::new(),
                },
                at: None,
                version: None,
                anchor: "unvetted".to_owned(),
                repair: "An audit or an exemption is cargo-vet's own record and a person's decision: tell the person which crates `cargo vet` names.".to_owned(),
            });
            scanned
        }
    }
}

/// The hash of each binary `[secure] binaries` names, and whether it carries the dependency
/// list `cargo auditable` embeds. The gate does not build anything.
fn binaries(context: &Context) -> Scanned {
    let mut scanned = Scanned::built_in("binaries");
    if context.binaries.is_empty() {
        return scanned.not_run(
            "not_applicable",
            Some("[secure] binaries names none".to_owned()),
        );
    }
    for path in context.binaries {
        let project = |rule: &str, severity, title: &str, message: String, repair: &str| Found {
            rule: rule.to_owned(),
            severity,
            title: title.to_owned(),
            message,
            subject: Subject {
                kind: "file".to_owned(),
                id: path.clone(),
            },
            at: Some(path.clone()),
            version: None,
            anchor: format!("{rule}|{path}"),
            repair: repair.to_owned(),
        };
        match std::fs::read(context.directory.join(path)) {
            Err(error) => {
                scanned.found.push(project(
                    "binary-missing",
                    Severity::Medium,
                    "A named binary is not there",
                    format!("{path}: {error}. Its hash was not recorded."),
                    "Build it before the gate runs, or take it out of `[secure] binaries`.",
                ));
                scanned.evidence.binaries.push(Binary {
                    path: path.clone(),
                    sha256: None,
                    auditable: false,
                });
            }
            Ok(bytes) => {
                // The section's name is in the file's table of section names.
                let auditable = bytes.windows(7).any(|window| window == b".dep-v0");
                if !auditable {
                    scanned.found.push(project(
                        "not-auditable",
                        Severity::Info,
                        "A binary without its dependency list",
                        format!("{path} has no `.dep-v0` section, so a scanner given only the file cannot tell which crates are in it."),
                        "Build releases with `cargo auditable build --release` if the dependency list should travel inside the executable.",
                    ));
                }
                scanned.evidence.binaries.push(Binary {
                    path: path.clone(),
                    sha256: Some(hash(&bytes)),
                    auditable,
                });
            }
        }
    }
    scanned
}

fn secret_repair(trace: bool) -> &'static str {
    if trace {
        "Use a fixed, plainly fake value in the test. If the transition handles real secrets, tell the person it needs `trace: hashes` in its policy: changing a policy is theirs to ask for."
    } else {
        "Take the value out of the file and load it at run time through a port. A credential that was committed is compromised: tell the person, who revokes it."
    }
}

/// Credentials in the files of the project. The built-in reads the files as they are now; a
/// dedicated tool also reads the history.
fn secrets_source(context: &Context) -> Scanned {
    let mut scanned = Scanned::built_in("secrets-source");
    for file in &context.files {
        let bare = !matches!(file.path.rsplit('.').next(), Some("rs" | "json" | "toml"));
        for hit in secrets::scan(&file.text, bare) {
            let keyed = hit.rule == "keyed-secret";
            let line = secrets::line(&file.text, hit.start);
            scanned.found.push(Found {
                rule: hit.rule.to_owned(),
                // A token of a known provider's shape is one. A random-looking value under a
                // telling name is more often a test vector or a hash.
                severity: if keyed {
                    Severity::Medium
                } else {
                    Severity::High
                },
                title: hit.title.to_owned(),
                message: format!("{}:{line}: {}", file.path, hit.shown),
                subject: Subject {
                    kind: "file".to_owned(),
                    id: file.path.clone(),
                },
                at: Some(format!("{}:{line}", file.path)),
                version: None,
                anchor: format!(
                    "{}|{}|{}",
                    file.path,
                    hit.rule,
                    hit.key.as_deref().unwrap_or_default()
                ),
                repair: secret_repair(false).to_owned(),
            });
        }
    }
    scanned
}

/// One credential-shaped value in a trace.
pub struct TraceHit {
    pub transition: Option<String>,
    /// `in`, `out`, or `view` for a line that is neither.
    pub side: &'static str,
    pub line: usize,
    pub rule: &'static str,
    pub title: &'static str,
    pub shown: String,
    pub key: Option<String>,
}

/// Every credential-shaped value in a trace's text. A monitor trace names the transition on a
/// line starting `#` and gives its values on the `in` and `out` lines under it; a transition
/// whose policy says `trace: hashes` has only hashes there.
pub fn trace_hits(text: &str) -> Vec<TraceHit> {
    // The whole text is read once. Where a value is, is worked out only when there is one,
    // which is rare: a check pays for one pass and no more.
    let found = secrets::scan(text, false);
    if found.is_empty() {
        return Vec::new();
    }
    // For each line: where it starts, the transition it is under, and which side it is.
    let mut lines: Vec<(usize, Option<&str>, &'static str)> = Vec::new();
    let mut transition = None;
    let mut start = 0;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_start();
        let mut heading = false;
        if let Some(rest) = trimmed.strip_prefix('#') {
            let mut parts = rest.split_whitespace();
            let numbered = parts
                .next()
                .is_some_and(|number| number.bytes().all(|c| c.is_ascii_digit()));
            if let (true, Some(id)) = (numbered, parts.next()) {
                transition = Some(id);
                heading = true;
            }
        }
        let side = if heading {
            "view"
        } else if trimmed.starts_with("in ") {
            "in"
        } else if trimmed.starts_with("out ") {
            "out"
        } else {
            "view"
        };
        lines.push((start, transition, side));
        start += line.len();
    }
    found
        .into_iter()
        .map(|hit| {
            let index = lines
                .partition_point(|(start, _, _)| *start <= hit.start)
                .saturating_sub(1);
            let (_, transition, side) = lines.get(index).copied().unwrap_or((0, None, "view"));
            TraceHit {
                transition: transition.filter(|_| side != "view").map(str::to_owned),
                side,
                line: index + 1,
                rule: hit.rule,
                title: hit.title,
                shown: hit.shown,
                key: hit.key,
            }
        })
        .collect()
}

/// Credentials in the traces the store holds for each test's latest result. A trace is kept
/// and can become a baseline, so a value in one stays in the history.
fn secrets_traces(context: &Context) -> Scanned {
    let mut scanned = Scanned::built_in("secrets-traces");
    if context.traces.is_empty() {
        return scanned.not_run(
            "not_applicable",
            Some("the store holds no traces yet".to_owned()),
        );
    }
    for trace in &context.traces {
        for hit in trace_hits(&trace.text) {
            let place = match &hit.transition {
                Some(transition) => format!("{} of {transition}", hit.side),
                None => format!("line {}", hit.line),
            };
            scanned.found.push(Found {
                rule: hit.rule.to_owned(),
                severity: Severity::High,
                title: format!("{} in a recorded trace", hit.title),
                message: format!(
                    "trace {} of test {}, {place}: {}",
                    trace.name, trace.test, hit.shown
                ),
                subject: match &hit.transition {
                    Some(transition) => Subject {
                        kind: "transition".to_owned(),
                        id: transition.clone(),
                    },
                    None => Subject {
                        kind: "trace".to_owned(),
                        id: format!("{}/{}", trace.test, trace.name),
                    },
                },
                at: None,
                version: None,
                anchor: format!(
                    "{}|{}|{}|{}|{}|{}",
                    trace.test,
                    trace.name,
                    hit.transition.as_deref().unwrap_or_default(),
                    hit.side,
                    hit.rule,
                    hit.key.as_deref().unwrap_or_default()
                ),
                repair: secret_repair(true).to_owned(),
            });
        }
    }
    scanned
}

fn declared_outside(context: &Context, path: &str) -> bool {
    context.outside.iter().any(|place| {
        let place = place.trim_end_matches('/');
        path == place || path.starts_with(&format!("{place}/"))
    })
}

fn source_found(
    file: &SourceFile,
    found: &source::Found,
    severity: Severity,
    title: &str,
    message: String,
    repair: &str,
) -> Found {
    Found {
        rule: found.rule.to_owned(),
        severity,
        title: title.to_owned(),
        message,
        subject: Subject {
            kind: "file".to_owned(),
            id: file.path.clone(),
        },
        at: Some(format!("{}:{}", file.path, found.line)),
        version: None,
        anchor: format!(
            "{}|{}|{}|{}",
            file.path,
            found.item,
            found.rule,
            hash(found.what.as_bytes())
        ),
        repair: repair.to_owned(),
    }
}

/// Weak-algorithm crates in `Cargo.lock`, a key written into the source, random numbers taken
/// with no port, and which bindings do cryptography.
fn crypto(context: &Context) -> Scanned {
    let mut scanned = Scanned::built_in("crypto");
    let lock = upward(&context.directory, "Cargo.lock")
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|text| text.parse::<toml::Table>().ok());
    match &lock {
        None => {
            scanned.scanner.note = Some(
                "no Cargo.lock was found, so the crates in the build were not read".to_owned(),
            );
        }
        Some(lock) => {
            let packages = lock.get("package").and_then(toml::Value::as_array);
            for package in packages.into_iter().flatten() {
                let (Some(name), Some(version)) = (
                    package.get("name").and_then(toml::Value::as_str),
                    package.get("version").and_then(toml::Value::as_str),
                ) else {
                    continue;
                };
                let Some((_, algorithm)) = WEAK.iter().find(|(weak, _)| *weak == name) else {
                    continue;
                };
                scanned.found.push(Found {
                    rule: "weak-algorithm-crate".to_owned(),
                    severity: Severity::Medium,
                    title: format!("A crate that implements {algorithm}"),
                    message: format!("{name} {version} is in Cargo.lock. {algorithm} is broken for security uses; it has others, such as a checksum of public data, and it often arrives through another crate."),
                    subject: Subject {
                        kind: "dependency".to_owned(),
                        id: format!("{name}@{version}"),
                    },
                    at: None,
                    version: Some(version.to_owned()),
                    anchor: name.to_owned(),
                    repair: "Find what brings it in with `cargo tree -i`. Replace it where it protects anything; where it does not, tell the person, who may waive the finding with that reason.".to_owned(),
                });
            }
        }
    }
    for file in context.files.iter().filter(|file| !file.test) {
        for found in file.rust.iter().flat_map(|rust| &rust.found) {
            match found.rule {
                "hard-coded-key" => scanned.found.push(source_found(
                    file,
                    found,
                    Severity::Medium,
                    "A key written into the source",
                    format!("{} in {}: a key in the source is in every copy of the code and of the binary.", found.what, found.item),
                    "Load the key at run time through a port. A known-answer vector belongs in test code.",
                )),
                "randomness" if !found.in_binding && !declared_outside(context, &file.path) => {
                    scanned.found.push(source_found(
                        file,
                        found,
                        Severity::Medium,
                        "Random numbers taken with no port",
                        format!("{} in {}: random numbers are an outside effect, and here no policy governs them, no trace records them and no test can replace them. This reads names, not types: a local module of the same name is reported too.", found.what, if found.item.is_empty() { "the file" } else { &found.item }),
                        "Put it behind a port and call it from a transition, as for a file or the clock.",
                    ));
                }
                _ => {}
            }
        }
    }
    if let Some((_, composition)) = &context.composition {
        let mut bound = Vec::new();
        for binding in &composition.bindings {
            if CRYPTO.contains(&binding.crate_name.as_str())
                || WEAK.iter().any(|(weak, _)| *weak == binding.crate_name)
            {
                bound.push(binding.crate_name.clone());
                scanned.evidence.crypto.push(format!(
                    "{}.{} -> {} {} ({}, {:?})",
                    binding.component,
                    binding.port,
                    binding.crate_name,
                    binding.crate_version,
                    binding.implementation,
                    binding.mode
                ));
            }
        }
        scanned.evidence.crypto.sort();
        scanned.evidence.crypto.dedup();
        let manifest = std::fs::read_to_string(context.directory.join("Cargo.toml"))
            .ok()
            .and_then(|text| text.parse::<toml::Table>().ok());
        let direct = manifest
            .as_ref()
            .and_then(|manifest| manifest.get("dependencies"))
            .and_then(toml::Value::as_table);
        for name in direct.into_iter().flat_map(|table| table.keys()) {
            if CRYPTO.contains(&name.as_str()) && !bound.contains(name) {
                scanned.found.push(Found {
                    rule: "crypto-outside-port".to_owned(),
                    severity: Severity::Info,
                    title: "A crypto crate no binding names".to_owned(),
                    message: format!("{name} is a direct dependency and no binding in the composition names it, so what it does is not governed by a policy or recorded in a trace. Hashing for content addressing is not a security function; this is an inventory line, not a flaw."),
                    subject: Subject {
                        kind: "dependency".to_owned(),
                        id: name.clone(),
                    },
                    at: None,
                    version: None,
                    anchor: name.clone(),
                    repair: "If it protects something, use it through a binding that names it with `crate_name` and `crate_version`.".to_owned(),
                });
            }
        }
    }
    scanned
}

/// How much `unsafe` there is outside test code, by file, and each use of it that is in
/// neither a binding nor a place declared outside. The count is an inventory. It does not
/// measure safety.
fn unsafe_code(context: &Context) -> Scanned {
    let mut scanned = Scanned::built_in("unsafe");
    let mut forbidding = 0usize;
    for file in context.files.iter().filter(|file| !file.test) {
        let Some(rust) = &file.rust else { continue };
        forbidding += usize::from(rust.forbids_unsafe);
        let uses: Vec<&source::Found> = rust
            .found
            .iter()
            .filter(|found| found.rule == "unsafe")
            .collect();
        if uses.is_empty() {
            continue;
        }
        scanned
            .evidence
            .unsafe_code
            .insert(file.path.clone(), uses.len() as u64);
        if declared_outside(context, &file.path) {
            continue;
        }
        for found in uses.into_iter().filter(|found| !found.in_binding) {
            scanned.found.push(source_found(
                file,
                found,
                Severity::Medium,
                "unsafe outside a binding",
                format!("{} in {}", found.what, if found.item.is_empty() { "the file" } else { &found.item }),
                "Keep `unsafe` inside a binding, where the port's contract says what it must uphold, or remove it.",
            ));
        }
    }
    scanned.scanner.note = Some(format!(
        "{} files outside test code use unsafe; {} files say #![forbid(unsafe_code)]",
        scanned.evidence.unsafe_code.len(),
        forbidding
    ));
    scanned
}

/// The release profile and what the build is pinned to.
fn profile(context: &Context) -> Scanned {
    let mut scanned = Scanned::built_in("profile");
    let Some((manifest, table)) = workspace_manifest(&context.directory) else {
        return scanned.not_run(
            "not_applicable",
            Some("no Cargo.toml here or above".to_owned()),
        );
    };
    let root = manifest.parent().unwrap_or(Path::new(".")).to_path_buf();
    let finding = |rule: &str, severity, title: &str, message: String, repair: &str| Found {
        rule: rule.to_owned(),
        severity,
        title: title.to_owned(),
        message,
        subject: Subject {
            kind: "profile".to_owned(),
            id: "release".to_owned(),
        },
        at: None,
        version: None,
        anchor: rule.to_owned(),
        repair: repair.to_owned(),
    };
    let release = table
        .get("profile")
        .and_then(|profile| profile.get("release"));
    if release.and_then(|release| release.get("overflow-checks"))
        != Some(&toml::Value::Boolean(true))
    {
        scanned.found.push(finding(
            "overflow-checks",
            Severity::Low,
            "Release builds do not check integer overflow",
            "[profile.release] does not set overflow-checks = true, so arithmetic that overflows wraps silently in a release build.".to_owned(),
            "Set `overflow-checks = true` under `[profile.release]` in the workspace's Cargo.toml. It costs a little at run time, which is why a project may accept this.",
        ));
    }
    if release
        .and_then(|release| release.get("panic"))
        .and_then(toml::Value::as_str)
        == Some("abort")
    {
        scanned.found.push(finding(
            "panic-abort",
            Severity::Info,
            "A panic aborts the process",
            "[profile.release] sets panic = \"abort\". With a store-backed monitor, an abort in the middle of a transition leaves an outcome nobody knows, which blocks the component until a person settles it. A design note, not a flaw.".to_owned(),
            "Nothing, if that is intended.",
        ));
    }
    let lock = root.join("Cargo.lock");
    if !lock.is_file() {
        scanned.found.push(finding(
            "lock-file",
            Severity::Medium,
            "No Cargo.lock",
            "There is no Cargo.lock beside the workspace's Cargo.toml. Every finding about a dependency is about the versions it pins.".to_owned(),
            "Commit Cargo.lock.",
        ));
    } else {
        let tracked = tools::run(
            &words(&["git", "ls-files", "--error-unmatch", "Cargo.lock"]),
            &root,
            Duration::from_secs(20),
        );
        // Exit 1 is git saying the file is not in its index. Anything else (no git, not a
        // repository) says nothing about the file.
        if matches!(tracked, Outcome::Ran { code: Some(1), .. }) {
            scanned.found.push(finding(
                "lock-file",
                Severity::Medium,
                "Cargo.lock is not tracked",
                "Cargo.lock is there and git does not track it, so another checkout builds other versions than the ones scanned here.".to_owned(),
                "Commit Cargo.lock.",
            ));
        }
    }
    if !root.join("rust-toolchain.toml").is_file() && !root.join("rust-toolchain").is_file() {
        scanned.found.push(finding(
            "toolchain-file",
            Severity::Info,
            "No rust-toolchain.toml",
            "Nothing pins the toolchain. The one used is recorded with each check either way."
                .to_owned(),
            "Add a rust-toolchain.toml if every build should use one toolchain.",
        ));
    }
    for (id, command) in &context.commands {
        let cargo = command.first().is_some_and(|program| program == "cargo");
        let locked = command
            .iter()
            .any(|word| matches!(word.as_str(), "--locked" | "--frozen"));
        // The cargo commands that resolve dependencies and take the option.
        let reads_lock = command.get(1).is_some_and(|sub| {
            matches!(
                sub.as_str(),
                "build" | "check" | "test" | "clippy" | "run" | "doc" | "bench" | "tree"
            )
        });
        if cargo && reads_lock && !locked {
            let mut found = finding(
                "not-locked",
                Severity::Info,
                "A cargo command without --locked",
                format!(
                    "{id} runs `{}`, which may change Cargo.lock instead of failing when it is out of date.",
                    command.join(" ")
                ),
                "Add `--locked` to the command.",
            );
            found.anchor = format!("not-locked|{id}");
            found.subject = Subject {
                kind: "project".to_owned(),
                id: id.clone(),
            };
            scanned.found.push(found);
        }
    }
    scanned
}

/// Rules over the composition and the policies, and the composition itself as the surface
/// inventory.
fn posture(context: &Context) -> Scanned {
    let mut scanned = Scanned::built_in("posture");
    let Some((id, composition)) = &context.composition else {
        return scanned.not_run(
            "not_applicable",
            Some(
                "no composition is selected in this store: `cargo velocity check` selects one"
                    .to_owned(),
            ),
        );
    };
    let policies = match &context.policies {
        Ok(policies) => policies,
        Err(error) => return scanned.error(format!("the policies could not be read: {error}")),
    };
    scanned.evidence.surface = Some(id.clone());
    for component in &composition.components {
        let production = composition.bindings.iter().any(|binding| {
            binding.component == component.id && binding.mode == BindingMode::Production
        });
        if !production {
            continue;
        }
        for transition in component
            .transitions
            .iter()
            .filter(|transition| !component.reads.contains(transition))
        {
            let Some(policy) = policies
                .iter()
                .find(|policy| policy.transition == *transition)
            else {
                continue;
            };
            if policy.required_approval.is_none()
                && policy.denied_when.is_empty()
                && policy.request_limit.is_none()
            {
                scanned.found.push(Found {
                    rule: "open-write".to_owned(),
                    severity: Severity::Medium,
                    title: "A production write that nothing limits".to_owned(),
                    message: format!("{transition} changes something through a production binding of {}, and its policy {} asks for no approval, denies no input and sets no limit.", component.id, policy.id),
                    subject: Subject {
                        kind: "transition".to_owned(),
                        id: transition.clone(),
                    },
                    at: None,
                    version: None,
                    anchor: transition.clone(),
                    repair: "If the action should be open, that is a design statement for the person to confirm, with a waiver. If not, the policy needs an approval, a `denies` rule or a limit: changing a policy is theirs to ask for.".to_owned(),
                });
            }
        }
    }
    let project = |rule: &str, severity, title: &str, message: String, repair: &str| Found {
        rule: rule.to_owned(),
        severity,
        title: title.to_owned(),
        message,
        subject: Subject {
            kind: "project".to_owned(),
            id: composition.id.clone(),
        },
        at: None,
        version: None,
        anchor: rule.to_owned(),
        repair: repair.to_owned(),
    };
    if !context.composition_accepted {
        scanned.found.push(project(
            "composition-unaccepted",
            Severity::Low,
            "Nobody has accepted the composition",
            "The composition in this store is the one the application describes and no person has accepted it, so a change to its ports and bindings is followed, not reported.".to_owned(),
            "A person accepts it at a terminal with `cargo velocity bootstrap`. Do not run it.",
        ));
    }
    if !context.outside_accepted {
        scanned.found.push(project(
            "outside-unaccepted",
            Severity::Low,
            "[[outside]] is not what a person accepted",
            format!("Velocity.toml declares {} places that reach the outside world with no port, and they are not the ones a person accepted.", context.outside.len()),
            "A person accepts them at a terminal with `cargo velocity bootstrap`. Do not run it.",
        ));
    }
    for place in &context.outside {
        let mut found = project(
            "declared-outside",
            Severity::Info,
            "A place that reaches the outside world with no port",
            format!(
                "{place} is declared under [[outside]]: no policy governs what it does and no trace records it."
            ),
            "Nothing, while the person who accepted it still means it.",
        );
        found.anchor = format!("declared-outside|{place}");
        found.subject = Subject {
            kind: "file".to_owned(),
            id: place.clone(),
        };
        scanned.found.push(found);
    }
    scanned
}

/// Runs one built-in scanner that reads what the context already holds.
pub fn in_process(id: &str, context: &Context) -> Scanned {
    let started = std::time::Instant::now();
    let mut scanned = match id {
        "binaries" => binaries(context),
        "secrets-source" => secrets_source(context),
        "secrets-traces" => secrets_traces(context),
        "crypto" => crypto(context),
        "unsafe" => unsafe_code(context),
        "profile" => profile(context),
        _ => posture(context),
    }
    .settled();
    scanned.elapsed_ms = started.elapsed().as_millis() as u64;
    scanned
}

/// The built-in scanners that start a command. They are run beside each other.
pub const COMMANDS: [&str; 4] = ["advisories", "supply-chain", "sbom", "vet"];

/// Runs one built-in scanner that starts a command.
pub fn command(id: &str, context: &Context) -> Scanned {
    let started = std::time::Instant::now();
    let mut scanned = match id {
        "advisories" => deny(id, &["advisories"], context),
        "supply-chain" => deny(id, &["bans", "licenses", "sources"], context),
        "sbom" => sbom(context),
        _ => vet(context),
    }
    .settled();
    scanned.elapsed_ms = started.elapsed().as_millis() as u64;
    scanned
}

/// A skipped scanner, for `--only`.
pub fn skipped(id: &str) -> Scanned {
    Scanned::built_in(id).not_run("skipped", None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_cargo_deny_is_told_to_ignore_is_seen_under_each_name_its_file_may_have() {
        for name in ["deny.toml", ".deny.toml", ".cargo/deny.toml"] {
            let root = tempfile::tempdir().expect("directory");
            let path = root.path().join(name);
            std::fs::create_dir_all(path.parent().expect("parent")).expect("directory");
            std::fs::write(path, "[advisories]\nignore = [\"RUSTSEC-2099-0001\"]\n")
                .expect("write");
            assert_eq!(
                deny_ignores(root.path()),
                ["advisories: deny.toml ignores RUSTSEC-2099-0001"],
                "{name}"
            );
        }
    }

    #[test]
    fn a_result_of_cargo_deny_becomes_a_finding_on_the_crate_and_its_identity_has_no_version() {
        let log = include_bytes!("fixtures/cargo-deny.sarif");
        let read = tools::sarif(log, Path::new("/work/sample")).expect("sarif");
        let found: Vec<Found> = read
            .results
            .into_iter()
            .map(|raw| of_raw(raw, Path::new("/work/sample"), None, &BTreeMap::new()))
            .collect();
        // A rejected licence: about the crate, at the version the lock file has.
        let rejected = &found[0];
        assert_eq!(rejected.rule, "l:rejected");
        assert_eq!(rejected.severity, Severity::High);
        assert_eq!(
            (rejected.subject.kind.as_str(), rejected.subject.id.as_str()),
            ("dependency", "denysample@0.1.0")
        );
        assert_eq!(rejected.version.as_deref(), Some("0.1.0"));
        assert_eq!(rejected.at.as_deref(), Some("Cargo.toml:4"));
        assert!(!rejected.anchor.contains("0.1.0"), "{}", rejected.anchor);
        assert!(rejected.anchor.contains("denysample"));
        // A note about the tool's own configuration: about the file, with no crate.
        let unused = &found[1];
        assert_eq!(unused.severity, Severity::Medium);
        assert_eq!(
            (unused.subject.kind.as_str(), unused.subject.id.as_str()),
            ("file", "deny.toml")
        );
        assert!(
            !unused.anchor.contains("33..36"),
            "a byte offset is in the anchor"
        );
    }

    #[test]
    fn a_package_id_is_read_in_both_of_cargo_s_forms_and_an_advisory_is_named_by_its_id() {
        assert_eq!(
            krate("registry+https://example.invalid/index#serde@1.0.2"),
            Some(("serde".into(), "1.0.2".into()))
        );
        assert_eq!(
            krate("path+file:///work/sample#0.1.0"),
            Some(("sample".into(), "0.1.0".into()))
        );
        assert_eq!(krate("no hash"), None);
        assert_eq!(
            advisory("see RUSTSEC-2099-0001 for more").as_deref(),
            Some("RUSTSEC-2099-0001")
        );
        assert_eq!(advisory("RUSTSEC-20-1"), None);
        assert_eq!(advisory("RUSTSEC-"), None);
    }

    #[test]
    fn the_command_lines_of_the_built_in_scanners_are_fixed_and_their_tasks_are_real() {
        let table = super::super::ssdf::table("1.1").expect("table");
        for (id, tasks) in BUILT_IN {
            assert!(tasks.iter().all(|task| table.knows(task)), "{id}");
        }
        for id in COMMANDS {
            assert!(BUILT_IN.iter().any(|(known, _)| known == &id));
        }
    }
}
