//! One build of a package's tests, used for everything the check wants from it.
//!
//! `cargo test -p <package>` builds the package's tests and runs them. The check wants the
//! build once and the test binary twice: to ask it for the composition, and to run the tests.
//! So cargo is asked to run the tests with this program standing in as the runner. Cargo then
//! builds as it always does and hands each test binary to the runner, with the arguments, the
//! directory and the environment it would have given the binary itself. The runner runs nothing:
//! it writes down what it was handed and leaves. The check then starts the binary from that
//! record, as often as it needs to.
//!
//! This is only done for a package with no doc-tests, and only when cargo then hands over
//! exactly the test binaries it built for the package. Anything else is left to `cargo test`.
//!
//! Doc-tests stay with cargo for two reasons. Cargo hands them to the runner too, so one that
//! runs nothing would have every doc-test pass without running. And no build says which
//! files `rustdoc` read for them, so a pass could not be said to depend on the files it was
//! built from.
//!
//! The same build says which files it read, which is what a stored pass depends on. With
//! several binaries that is every file any of them was built from.
// file-kw: compile test binary cargo runner incremental cache dep-info fingerprint
use super::*;
use std::sync::{Arc, Mutex};

/// The command cargo runs in place of a test binary. It is no part of the command line a
/// person uses.
pub(super) const RECORD: &str = "__record-test";

/// How cargo would have started one test binary.
#[derive(Debug, Deserialize, Serialize)]
struct Start {
    program: String,
    args: Vec<String>,
    directory: String,
    environment: Vec<(String, String)>,
}

/// Writes down how this process was started, for the check that asked cargo to start it.
/// Something that cannot be written as text is recorded as nothing, which the check takes to
/// mean it cannot stand in for cargo.
pub(super) fn record(mut args: impl Iterator<Item = String>) -> ! {
    let wrote = (|| {
        let directory = PathBuf::from(args.next()?);
        let program = args.next()?;
        let environment: Option<Vec<(String, String)>> = env::vars_os()
            .map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
            .collect();
        let start = environment.map(|environment| Start {
            program,
            args: args.collect(),
            directory: env::current_dir()
                .ok()
                .and_then(|path| path.into_os_string().into_string().ok())
                .unwrap_or_default(),
            environment,
        });
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let name = format!("{}-{nanos}.json", std::process::id());
        fs::write(directory.join(name), serde_json::to_vec(&start).ok()?).ok()
    })();
    // A record that was not written must not read as a test binary that passed.
    std::process::exit(if wrote.is_some() { 0 } else { 1 })
}

/// One thing a build read, or was decided by.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Input {
    /// A file, by its path under the workspace root, or its whole path when it is elsewhere.
    File(String),
    /// A directory a build script watches: every file under it.
    Directory(String),
    /// A package whose build script does not say what it reads, so cargo runs it again when
    /// anything in the package changes.
    Sources(String),
    /// An environment variable the build read.
    Env(String),
    /// The places in a package where cargo finds a target nobody declared.
    Targets(String),
}

impl Input {
    /// The name a changed input is reported under, and what it holds now.
    pub(super) fn hashed(&self, root: &Path) -> (String, String) {
        let gone = |hash: Result<String, String>| hash.unwrap_or_else(|_| "missing".into());
        match self {
            Self::File(path) => {
                let file = root.join(path);
                let hash = if file.is_dir() {
                    "a directory".to_owned()
                } else {
                    gone(hash_path(&file, false))
                };
                (path.clone(), hash)
            }
            Self::Directory(path) => (path.clone(), gone(hash_path(&root.join(path), false))),
            Self::Sources(path) => (path.clone(), gone(hash_path(&root.join(path), true))),
            Self::Env(name) => (
                format!("env:{name}"),
                env::var_os(name).map_or_else(
                    || "unset".to_owned(),
                    |value| hash_bytes(value.as_encoded_bytes()),
                ),
            ),
            Self::Targets(path) => (format!("targets:{path}"), found_targets(&root.join(path))),
        }
    }
}

/// What cargo would find in a package directory without being told: a file added to one of
/// these places is a new target, and no existing file changes to say so.
pub(super) fn found_targets(package: &Path) -> String {
    let mut found = Vec::new();
    for file in ["src/lib.rs", "src/main.rs", "build.rs"] {
        if package.join(file).is_file() {
            found.push(file.to_owned());
        }
    }
    for directory in ["src/bin", "tests", "examples", "benches"] {
        for entry in fs::read_dir(package.join(directory))
            .into_iter()
            .flatten()
            .flatten()
        {
            let (path, name) = (entry.path(), entry.file_name());
            let name = name.to_string_lossy();
            if path.is_dir() {
                if path.join("main.rs").is_file() {
                    found.push(format!("{directory}/{name}/main.rs"));
                }
            } else if name.ends_with(".rs") {
                found.push(format!("{directory}/{name}"));
            }
        }
    }
    found.sort();
    hash_bytes(found.join("\n").as_bytes())
}

/// One test binary of a package, as cargo would have started it.
pub(super) struct Binary {
    program: String,
    args: Vec<String>,
    directory: String,
    environment: Vec<(String, String)>,
    /// What cargo calls it when it runs it: `unittests`, or the file of an integration test.
    shown: String,
    /// What `cargo test` is told to run this binary alone.
    only: String,
}

impl Binary {
    /// The test binary as cargo would have started it, with these arguments after cargo's own.
    pub(super) fn start(&self, more: &[&str]) -> Command {
        let mut process = Command::new(&self.program);
        process
            .args(&self.args)
            .args(more)
            .current_dir(&self.directory)
            .env_clear()
            .envs(self.environment.iter().map(|(name, value)| (name, value)));
        process
    }

    /// The line cargo prints before it runs a test binary.
    pub(super) fn running(&self) -> String {
        format!("     Running {} ({})\n", self.shown, self.program)
    }
}

/// A package's tests, built.
pub(super) struct Built {
    /// The test binaries, in the order cargo runs them. Never empty.
    pub binaries: Vec<Binary>,
    /// What the build read, when every part of it could be found.
    pub read: Option<Vec<Input>>,
    /// What cargo said while it built, when that was kept.
    pub said: Vec<u8>,
}

impl Built {
    /// What cargo says after a test binary failed. With one binary the package says it all.
    pub(super) fn failed(&self, binary: &Binary, package: &str) -> String {
        if self.binaries.len() == 1 {
            format!("error: test failed, to rerun pass `-p {package}`\n")
        } else {
            format!(
                "error: test failed, to rerun pass `-p {package} {}`\n",
                binary.only
            )
        }
    }
}

/// What came of asking for one build.
pub(super) enum Outcome {
    /// The package's tests are these binaries.
    One(Arc<Built>),
    /// Cargo built it, but what it would run is not the binaries it built for the package and
    /// nothing else. `cargo test` has to run it.
    Other,
    /// The build failed. Holds what cargo said, when that was captured.
    Failed(std::process::ExitStatus, Vec<u8>),
}

pub(super) fn workspace_root() -> PathBuf {
    PathBuf::from(workspace(false)["workspace_root"].as_str().unwrap_or(""))
}

/// What covers a path a test names: every file and directory in what a build read, and the
/// entry's own `inputs`, which are relative to where the check runs.
pub(super) fn covered(read: &[Input], inputs: &[String]) -> reads::Covered {
    let root = workspace_root();
    let here = env::current_dir().unwrap_or_default();
    let mut covered = reads::Covered {
        files: Vec::new(),
        directories: inputs
            .iter()
            .map(|input| straightened(&here.join(input)))
            .collect(),
    };
    for input in read {
        match input {
            Input::File(path) => covered.files.push(straightened(&root.join(path))),
            Input::Directory(path) | Input::Sources(path) => {
                covered.directories.push(straightened(&root.join(path)));
            }
            Input::Env(_) | Input::Targets(_) => {}
        }
    }
    covered
}

/// The paths the test code of a package names that neither its build nor the entry's `inputs`
/// covers.
pub(super) fn unlisted_reads(
    test: &TestConfig,
    package: &str,
    read: &[Input],
) -> Result<Vec<reads::Unlisted>, String> {
    let workspace = workspace(false);
    let entry = local_package(package);
    let (Some(directory), Some(target)) = (
        entry.as_ref().and_then(|entry| {
            Some(
                Path::new(entry["manifest_path"].as_str()?)
                    .parent()?
                    .to_path_buf(),
            )
        }),
        workspace["target_directory"].as_str(),
    ) else {
        return Ok(Vec::new());
    };
    // Where the package's integration tests are: `tests`, unless its manifest says otherwise.
    let mut tests = vec![PathBuf::from("tests")];
    for target in entry
        .iter()
        .flat_map(|entry| entry["targets"].as_array().into_iter().flatten())
    {
        if target["kind"] == serde_json::json!(["test"])
            && let Some(place) = target["src_path"]
                .as_str()
                .and_then(|path| Path::new(path).parent()?.strip_prefix(&directory).ok())
            && place != Path::new("")
        {
            // `tests/name/main.rs` is in `tests` too.
            tests.push(place.to_path_buf());
        }
    }
    tests.sort();
    tests.dedup();
    Ok(reads::unlisted(
        &test.id,
        &reads::in_package(&directory, &tests)?,
        &directory,
        &covered(read, &test.inputs),
        &workspace_root(),
        Path::new(target),
    ))
}

/// The local package with this name, as the workspace describes it.
fn local_package(package: &str) -> Option<serde_json::Value> {
    let find = |workspace: serde_json::Value| {
        workspace["packages"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|entry| entry["name"] == package)
            .cloned()
    };
    find(workspace(false))
}

/// Whether something asks cargo to start test binaries through a program of its own. The check
/// would start them without it, so it leaves such a project to cargo.
fn runner_configured() -> bool {
    if env::vars_os().any(|(name, _)| {
        let name = name.to_string_lossy();
        name.starts_with("CARGO_TARGET_") && name.ends_with("_RUNNER")
    }) {
        return true;
    }
    let mut directories: Vec<PathBuf> = env::current_dir()
        .map(|here| here.ancestors().map(|path| path.join(".cargo")).collect())
        .unwrap_or_default();
    directories.extend(
        env::var_os("CARGO_HOME")
            .map(PathBuf::from)
            .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".cargo"))),
    );
    directories.iter().any(|directory| {
        ["config.toml", "config"].iter().any(|name| {
            fs::read_to_string(directory.join(name)).is_ok_and(|text| text.contains("runner"))
        })
    })
}

/// Whether the check may build this package's tests itself and start the binaries: the
/// package has a target that is tested and none with doc-tests, and nothing configures a
/// runner.
pub(super) fn started_here(package: &str) -> bool {
    static KNOWN: Mutex<BTreeMap<String, bool>> = Mutex::new(BTreeMap::new());
    if let Some(known) = KNOWN.lock().expect("no panic holds this").get(package) {
        return *known;
    }
    let targets = local_package(package)
        .and_then(|entry| entry["targets"].as_array().cloned())
        .unwrap_or_default();
    let tested = targets.iter().filter(|t| t["test"] == true).count();
    // A target that does not say is taken to have doc-tests.
    let documented = targets.iter().any(|t| t["doctest"] != false);
    let one = tested >= 1 && !documented && !runner_configured();
    KNOWN
        .lock()
        .expect("no panic holds this")
        .insert(package.to_owned(), one);
    one
}

/// What each package's tests were built into by this process.
static DONE: Mutex<BTreeMap<String, Option<Arc<Built>>>> = Mutex::new(BTreeMap::new());

/// Forgets what was built, for a command that changes source files and then asks again.
pub(super) fn sources_changed() {
    DONE.lock().expect("no panic holds this").clear();
}

/// Builds the package's tests, once in this process however often it is asked. `capture` keeps
/// what cargo says for the report instead of showing it. Without it a person reads it as it
/// comes, and a check that reports in JSON keeps it as well.
pub(super) fn build(package: &str, capture: bool) -> Outcome {
    if let Some(done) = DONE.lock().expect("no panic holds this").get(package) {
        return done.clone().map_or(Outcome::Other, Outcome::One);
    }
    let outcome = build_now(package, capture);
    let kept = match &outcome {
        Outcome::One(built) => Some(Some(built.clone())),
        Outcome::Other => Some(None),
        Outcome::Failed(..) => None,
    };
    if let Some(kept) = kept {
        DONE.lock()
            .expect("no panic holds this")
            .insert(package.to_owned(), kept);
    }
    outcome
}

fn build_now(package: &str, capture: bool) -> Outcome {
    let records = env::temp_dir().join(format!(
        "cargo-velocity-{}-built-{}",
        std::process::id(),
        package.replace(|c: char| !c.is_ascii_alphanumeric(), "-")
    ));
    let _ = fs::remove_dir_all(&records);
    let prepared = fs::create_dir_all(&records).ok().and_then(|()| {
        let this = env::current_exe()
            .ok()?
            .into_os_string()
            .into_string()
            .ok()?;
        let records = records.clone().into_os_string().into_string().ok()?;
        // A JSON string is also a TOML string.
        let quoted = |text: &str| serde_json::to_string(text).ok();
        Some(format!(
            "target.'cfg(all())'.runner = [{}, {}, {}]",
            quoted(&this)?,
            quoted(RECORD)?,
            quoted(&records)?
        ))
    });
    let Some(runner) = prepared else {
        return Outcome::Other;
    };
    let mut cargo = Command::new("cargo");
    cargo
        .args(["test", "-p", package])
        .args(["--message-format=json-render-diagnostics", "--config"])
        .arg(runner);
    let output = if capture {
        cargo.output()
    } else {
        heard(&mut cargo)
    };
    // Cargo runs one binary after another, so the time a record was written is its place.
    let mut starts: Vec<(u128, Option<Start>)> = Vec::new();
    for entry in fs::read_dir(&records).into_iter().flatten().flatten() {
        let written = entry
            .file_name()
            .to_str()
            .and_then(|name| name.strip_suffix(".json")?.split_once('-')?.1.parse().ok());
        starts.push((
            written.unwrap_or(u128::MAX),
            fs::read(entry.path())
                .ok()
                .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                .flatten(),
        ));
    }
    starts.sort_by_key(|(written, _)| *written);
    let _ = fs::remove_dir_all(&records);
    let Ok(output) = output else {
        return Outcome::Other;
    };
    if !output.status.success() {
        return Outcome::Failed(output.status, output.stderr);
    }
    let messages: Vec<serde_json::Value> = output
        .stdout
        .split(|byte| *byte == b'\n')
        .filter_map(|line| serde_json::from_slice(line).ok())
        .collect();
    let id = local_package(package).map(|entry| entry["id"].clone());
    let manifest = local_package(package)
        .and_then(|entry| Some(PathBuf::from(entry["manifest_path"].as_str()?)));
    let directory = manifest.as_deref().and_then(Path::parent);
    // The test binaries cargo built for the package, each with what cargo calls it.
    let mut binaries: BTreeMap<&Path, (String, String)> = BTreeMap::new();
    for message in &messages {
        if message["reason"] != "compiler-artifact"
            || message["profile"]["test"] != true
            || Some(&message["package_id"]) != id.as_ref()
        {
            continue;
        }
        let Some(executable) = message["executable"].as_str() else {
            continue;
        };
        let target = &message["target"];
        let name = target["name"].as_str().unwrap_or_default();
        let source = target["src_path"].as_str().map(Path::new);
        let source = source
            .and_then(|path| path.strip_prefix(directory?).ok())
            .or(source)
            .map(|path| path.display().to_string())
            .unwrap_or_default();
        let kinds: Vec<&str> = target["kind"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|kind| kind.as_str())
            .collect();
        let named = match kinds.as_slice() {
            ["test"] => (source, format!("--test {name}")),
            ["bin"] => ("unittests".to_owned(), format!("--bin {name}")),
            ["example"] => (source, format!("--example {name}")),
            ["bench"] => (source, format!("--bench {name}")),
            _ => ("unittests".to_owned(), "--lib".to_owned()),
        };
        binaries.insert(Path::new(executable), named);
    }
    // Cargo must have handed over each binary it built for the package once, and nothing
    // else. A doc-test, or a binary of some other package, is not on that list.
    if starts.is_empty() || starts.len() != binaries.len() {
        return Outcome::Other;
    }
    let mut handed = Vec::new();
    for (_, start) in starts {
        let Some(start) = start else {
            return Outcome::Other;
        };
        let Some((shown, only)) = binaries.remove(Path::new(&start.program)) else {
            return Outcome::Other;
        };
        if !Path::new(&start.program).is_file() {
            return Outcome::Other;
        }
        handed.push(Binary {
            program: start.program,
            args: start.args,
            directory: start.directory,
            environment: start.environment,
            shown,
            only,
        });
    }
    Outcome::One(Arc::new(Built {
        read: read_by(&messages, package),
        binaries: handed,
        said: output.stderr,
    }))
}

/// The paths a dep-info file names as read, and the environment variables. The format is a
/// makefile's: `target: path path`, with a space inside a path written `\ `.
pub(super) fn dep_info(text: &str) -> (Vec<String>, Vec<String>) {
    let (mut paths, mut variables) = (Vec::new(), Vec::new());
    for line in text.lines() {
        if let Some(variable) = line.strip_prefix("# env-dep:") {
            variables.push(variable.split('=').next().unwrap_or(variable).to_owned());
            continue;
        }
        if line.starts_with('#') {
            continue;
        }
        let Some((_, read)) = line.split_once(": ") else {
            continue;
        };
        let mut path = String::new();
        let mut letters = read.chars().peekable();
        while let Some(letter) = letters.next() {
            match letter {
                '\\' if letters.peek() == Some(&' ') => {
                    path.push(' ');
                    letters.next();
                }
                ' ' => {
                    if !path.is_empty() {
                        paths.push(std::mem::take(&mut path));
                    }
                }
                letter => path.push(letter),
            }
        }
        if !path.is_empty() {
            paths.push(path);
        }
    }
    (paths, variables)
}

/// Whether cargo gives the compiler this variable itself, from the manifest and from where
/// things are. What it holds for the check is then beside the point: `cargo run` sets
/// `CARGO_PKG_NAME` to the name of whatever it ran.
fn set_by_cargo(variable: &str) -> bool {
    const EXACT: [&str; 9] = [
        "CARGO",
        "CARGO_MANIFEST_DIR",
        "CARGO_MANIFEST_PATH",
        "CARGO_CRATE_NAME",
        "CARGO_BIN_NAME",
        "CARGO_PRIMARY_PACKAGE",
        "CARGO_TARGET_TMPDIR",
        "CARGO_RUSTC_CURRENT_DIR",
        "OUT_DIR",
    ];
    EXACT.contains(&variable)
        || variable.starts_with("CARGO_PKG_")
        || variable.starts_with("CARGO_BIN_EXE_")
}

/// A path with each `..` taken with the directory before it, as `include_str!("../x")` leaves
/// them. Nothing is asked of the file system.
pub(super) fn straightened(path: &Path) -> PathBuf {
    let mut straight = PathBuf::new();
    for part in path.components() {
        match part {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir
                if matches!(
                    straight.components().next_back(),
                    Some(std::path::Component::Normal(_))
                ) =>
            {
                straight.pop();
            }
            part => straight.push(part),
        }
    }
    straight
}

/// The dep-info files beside what one compilation produced. None when there is none to find.
fn dep_info_files(message: &serde_json::Value) -> Option<Vec<PathBuf>> {
    let files: Vec<&Path> = message["filenames"]
        .as_array()?
        .iter()
        .filter_map(|file| file.as_str())
        .map(Path::new)
        .collect();
    /// The dep-info that shares a name with a file the compiler wrote.
    fn beside(file: &Path, found: &mut BTreeSet<PathBuf>) -> Option<()> {
        let (directory, name) = (file.parent()?, file.file_name()?.to_str()?);
        let cut = name.split_once('.').map_or(name, |(stem, _)| stem);
        for stem in [name, cut, cut.strip_prefix("lib").unwrap_or(cut)] {
            let candidate = directory.join(format!("{stem}.d"));
            if candidate.is_file() {
                found.insert(candidate);
            }
        }
        Some(())
    }
    let mut found = BTreeSet::new();
    for file in &files {
        let (directory, name) = (file.parent()?, file.file_name()?.to_str()?);
        // A build script is copied to a name its dep-info does not share.
        if name.starts_with("build-script-") || name.starts_with("build_script_") {
            for entry in fs::read_dir(directory).ok()?.flatten() {
                if entry.path().extension().is_some_and(|e| e == "d") {
                    found.insert(entry.path());
                }
            }
            continue;
        }
        beside(file, &mut found)?;
    }
    // A binary an integration test runs is reported where cargo puts it for a person to find,
    // beside no dep-info. It is the file cargo compiled under `deps`, by another name, and the
    // dep-info is beside that.
    if found.is_empty() {
        for file in &files {
            beside(&compiled_as(file)?, &mut found)?;
        }
    }
    (!found.is_empty()).then(|| found.into_iter().collect())
}

/// The file that this one is a link to or a copy of: what the compiler wrote, under the name it
/// wrote it. It is under `deps` or beside this one, and with cargo 1.101 in
/// `build/<package>/<hash>/out`. None when there is not exactly one.
fn compiled_as(file: &Path) -> Option<PathBuf> {
    let (directory, name) = (file.parent()?, file.file_name()?.to_str()?);
    // The compiler writes `-` in a crate's name as `_`, and most often puts a hash after it.
    let stem = name.split_once('.').map_or(name, |(stem, _)| stem);
    let stem = stem.replace('-', "_");
    let mut same = Vec::new();
    let mut places = vec![directory.join("deps"), directory.to_path_buf()];
    let inside = |directory: PathBuf| fs::read_dir(directory).into_iter().flatten().flatten();
    for package in inside(directory.join("build")) {
        places.extend(inside(package.path()).map(|unit| unit.path().join("out")));
    }
    for place in places {
        for entry in fs::read_dir(place).into_iter().flatten().flatten() {
            let path = entry.path();
            let written = entry.file_name();
            let written = written.to_string_lossy();
            let after = written.strip_prefix(&stem);
            if after.is_some_and(|after| after.is_empty() || after.starts_with('-'))
                && path != file
                && path.is_file()
                && same_file(file, &path)
            {
                same.push(path);
            }
        }
    }
    match same.as_slice() {
        [one] => Some(one.clone()),
        _ => None,
    }
}

/// What a build script printed, by the directory it was given to write in: `output` beside that
/// one, and with cargo 1.101 `run/stdout`.
fn build_script_said(out_dir: &Path) -> Option<String> {
    let unit = out_dir.parent()?;
    ["output", "run/stdout"]
        .iter()
        .find_map(|name| fs::read_to_string(unit.join(name)).ok())
}

/// Whether two paths hold the same bytes: one file under two names, or a copy.
fn same_file(one: &Path, other: &Path) -> bool {
    let (Ok(a), Ok(b)) = (fs::metadata(one), fs::metadata(other)) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if (a.dev(), a.ino()) == (b.dev(), b.ino()) {
            return true;
        }
    }
    a.len() == b.len()
        && fs::read(one)
            .ok()
            .zip(fs::read(other).ok())
            .is_some_and(|(a, b)| a == b)
}

/// What the build of a package's tests read: every file its own compilations and those of the
/// local packages it depends on name in their dep-info, what their build scripts watch, their
/// manifests and the lock file. None when any part cannot be found, which leaves the stored
/// pass depending on whole package directories as before.
fn read_by(messages: &[serde_json::Value], package: &str) -> Option<Vec<Input>> {
    let workspace = workspace(false);
    let root = workspace_root();
    let target = PathBuf::from(workspace["target_directory"].as_str()?);
    let name_of = |path: &Path| -> Option<String> {
        match path.strip_prefix(&root).unwrap_or(path).to_str()? {
            "" => Some(".".to_owned()),
            name => Some(name.to_owned()),
        }
    };
    // Local packages by id, with the directory each is in.
    let mut local: BTreeMap<&str, &Path> = BTreeMap::new();
    for entry in workspace["packages"].as_array()? {
        local.insert(
            entry["id"].as_str()?,
            Path::new(entry["manifest_path"].as_str()?).parent()?,
        );
    }
    let mut read = BTreeSet::new();
    for file in ["Cargo.toml", "Cargo.lock"] {
        read.insert(Input::File(file.to_owned()));
    }
    for (_, directory) in local_sources(package).ok()? {
        if directory.is_dir() {
            read.insert(Input::File(name_of(&directory.join("Cargo.toml"))?));
            read.insert(Input::Targets(name_of(&directory)?));
        }
    }
    for message in messages {
        let Some(directory) = message["package_id"].as_str().and_then(|id| local.get(id)) else {
            continue;
        };
        if message["reason"] == "compiler-artifact" {
            for file in dep_info_files(message)? {
                let (paths, variables) = dep_info(&fs::read_to_string(file).ok()?);
                for path in paths {
                    let path = straightened(&root.join(path));
                    // What a build script wrote follows from what the build script read.
                    if path.starts_with(&target) {
                        continue;
                    }
                    if !path.is_file() {
                        return None;
                    }
                    read.insert(Input::File(name_of(&path)?));
                }
                read.extend(
                    variables
                        .into_iter()
                        .filter(|name| !set_by_cargo(name))
                        .map(Input::Env),
                );
            }
        } else if message["reason"] == "build-script-executed" {
            let said = build_script_said(Path::new(message["out_dir"].as_str()?))?;
            let mut watches = false;
            for line in said.lines() {
                let Some(line) = line
                    .strip_prefix("cargo::")
                    .or_else(|| line.strip_prefix("cargo:"))
                else {
                    continue;
                };
                if let Some(path) = line.strip_prefix("rerun-if-changed=") {
                    watches = true;
                    let path = directory.join(path);
                    let name = name_of(&path)?;
                    read.insert(if path.is_dir() {
                        Input::Directory(name)
                    } else {
                        Input::File(name)
                    });
                } else if let Some(variable) = line.strip_prefix("rerun-if-env-changed=") {
                    watches = true;
                    read.insert(Input::Env(variable.to_owned()));
                }
            }
            if !watches {
                read.insert(Input::Sources(name_of(directory)?));
            }
        }
    }
    Some(read.into_iter().collect())
}

/// Each input with what it holds now, under the workspace root.
pub(super) fn hashed(read: &[Input]) -> Vec<(String, String)> {
    let root = workspace_root();
    read.iter().map(|input| input.hashed(&root)).collect()
}

/// At most this many changed inputs are named one by one.
const NAMED: usize = 20;

/// The changed inputs in order, with the tail counted when there are a great many.
pub(super) fn summarised(mut names: Vec<String>) -> Vec<String> {
    names.sort();
    if names.len() > NAMED {
        let more = names.len() - NAMED;
        names.truncate(NAMED);
        names.push(format!("and {more} more"));
    }
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dep_info_names_every_file_read_and_every_variable() {
        let text = "/t/debug/deps/app-1.d: src/main.rs src/a\\ b.rs /abs/notes.md\n\n\
                    /t/debug/deps/app-1: src/main.rs src/a\\ b.rs /abs/notes.md\n\n\
                    src/main.rs:\nsrc/a\\ b.rs:\n/abs/notes.md:\n\n\
                    # env-dep:CARGO_PKG_NAME=app\n# env-dep:UNSET\n# something else\n";
        let (mut paths, variables) = dep_info(text);
        paths.sort();
        paths.dedup();
        assert_eq!(paths, ["/abs/notes.md", "src/a b.rs", "src/main.rs"]);
        assert_eq!(variables, ["CARGO_PKG_NAME", "UNSET"]);
    }

    /// Cargo 1.101 moved what it builds. Both places are looked in, whichever cargo runs this.
    #[test]
    fn what_a_build_read_is_found_where_each_cargo_keeps_it() {
        for (compiled, out_dir, printed) in [
            (
                "debug/deps/the_app-1",
                "debug/build/app-2/out",
                "debug/build/app-2/output",
            ),
            (
                "debug/build/app/1/out/the_app",
                "debug/build/app/2/out",
                "debug/build/app/2/run/stdout",
            ),
        ] {
            let target = tempfile::tempdir().expect("a directory");
            let at = |name: &str| target.path().join(name);
            let write = |name: &str, text: &str| {
                fs::create_dir_all(at(name).parent().expect("a parent")).expect("create");
                fs::write(at(name), text).expect("write");
            };
            write(compiled, "a program");
            write(&format!("{compiled}.d"), "the_app-1: src/main.rs\n");
            write(printed, "cargo:rerun-if-changed=policies\n");
            fs::create_dir_all(at(out_dir)).expect("create");
            fs::hard_link(at(compiled), at("debug/the-app")).expect("link");

            let message = serde_json::json!({ "filenames": [at("debug/the-app")] });
            assert_eq!(
                dep_info_files(&message),
                Some(vec![at(&format!("{compiled}.d"))])
            );
            let said = build_script_said(&at(out_dir));
            assert_eq!(said.as_deref(), Some("cargo:rerun-if-changed=policies\n"));
        }
    }

    #[test]
    fn a_variable_cargo_sets_itself_is_not_one_the_build_took_from_outside() {
        for name in [
            "CARGO_PKG_NAME",
            "CARGO_MANIFEST_DIR",
            "OUT_DIR",
            "CARGO_BIN_EXE_app",
        ] {
            assert!(set_by_cargo(name), "{name}");
        }
        for name in ["CARGO_HOME", "API_URL", "CARGO_FEATURE_X", "PROFILE"] {
            assert!(!set_by_cargo(name), "{name}");
        }
    }

    #[test]
    fn a_path_is_straightened_without_reading_anything() {
        let straight = |path: &str| straightened(Path::new(path)).display().to_string();
        assert_eq!(straight("/w/app/src/../tests/./a.md"), "/w/app/tests/a.md");
        assert_eq!(straight("/w/app/src/../../notes.md"), "/w/notes.md");
        assert_eq!(straight("../a/../b"), "../b");
    }

    #[test]
    fn a_file_added_where_cargo_looks_for_targets_changes_what_is_found() {
        let root = tempfile::tempdir().expect("a directory");
        let at = |name: &str| root.path().join(name);
        fs::create_dir_all(at("src")).expect("create");
        fs::create_dir_all(at("tests/fixtures")).expect("create");
        fs::write(at("src/main.rs"), "").expect("write");
        let first = found_targets(root.path());
        // Not a target: a file that is not Rust, and a directory with no main.rs.
        fs::write(at("tests/notes.md"), "").expect("write");
        fs::write(at("tests/fixtures/data.rs"), "").expect("write");
        fs::write(at("src/other.rs"), "").expect("write");
        assert_eq!(first, found_targets(root.path()));
        for target in [
            "tests/more.rs",
            "tests/fixtures/main.rs",
            "src/lib.rs",
            "build.rs",
        ] {
            let before = found_targets(root.path());
            fs::write(at(target), "").expect("write");
            assert_ne!(before, found_targets(root.path()), "{target}");
        }
    }

    #[test]
    fn an_input_that_is_gone_or_changed_does_not_hash_as_it_did() {
        let root = tempfile::tempdir().expect("a directory");
        fs::create_dir_all(root.path().join("watched")).expect("create");
        fs::write(root.path().join("a.rs"), "one").expect("write");
        let (file, directory) = (
            Input::File("a.rs".into()),
            Input::Directory("watched".into()),
        );
        let first = (file.hashed(root.path()), directory.hashed(root.path()));
        assert_eq!(first.0.0, "a.rs");
        fs::write(root.path().join("watched/new.yaml"), "").expect("write");
        assert_ne!(first.1, directory.hashed(root.path()));
        fs::remove_file(root.path().join("a.rs")).expect("remove");
        assert_eq!(file.hashed(root.path()).1, "missing");
        let unset = Input::Env("CARGO_VELOCITY_NO_SUCH_VARIABLE".into());
        assert_eq!(
            unset.hashed(root.path()),
            ("env:CARGO_VELOCITY_NO_SUCH_VARIABLE".into(), "unset".into())
        );
    }

    #[test]
    fn a_great_many_changed_inputs_are_counted_not_listed() {
        let few = summarised(vec!["b".into(), "a".into()]);
        assert_eq!(few, ["a", "b"]);
        let many = summarised((0..NAMED + 5).map(|n| format!("f{n:03}")).collect());
        assert_eq!(many.len(), NAMED + 1);
        assert_eq!(many[0], "f000");
        assert_eq!(many[NAMED], "and 5 more");
    }
}
