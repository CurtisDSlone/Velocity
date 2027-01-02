//! Verification planning shares key construction with the executor.
// file-kw: incremental cache key skip unchanged tests impact plan
use super::*;
use serde_json::{Value, json};

pub(super) fn check_key(check: &CheckConfig, provenance: &Value) -> (String, bool) {
    let mut inputs: Vec<(String, String)> = Vec::new();
    for path in &check.inputs {
        let hash = hash_path(Path::new(path), false)
            .unwrap_or_else(|error| die(format!("check {} input {path}: {error}", check.id)));
        inputs.push((path.clone(), hash));
    }
    // Clippy also reads a configuration from the directory it runs in, which is no package's.
    if check.command.iter().any(|word| word == "clippy") {
        for name in ["clippy.toml", ".clippy.toml"] {
            if let Ok(hash) = hash_path(Path::new(name), false) {
                inputs.push((name.to_owned(), hash));
            }
        }
    }
    for package in command_packages(check.package.as_ref(), &check.command) {
        let sources = local_sources(&package)
            .unwrap_or_else(|error| die(format!("check {}: {error}", check.id)));
        for (name, path) in sources {
            let hash = hash_path(&path, true)
                .unwrap_or_else(|error| die(format!("check {} source {name}: {error}", check.id)));
            inputs.push((name, hash));
        }
    }
    let key = hash_bytes(
        &serde_json::to_vec(&serde_json::json!({
            "command": check.command,
            "build_provenance": provenance,
            "inputs": inputs,
        }))
        .unwrap_or_else(|error| die(error)),
    );
    (key, !inputs.is_empty())
}
pub(super) fn check_reuse(
    keys: &BTreeMap<String, String>,
    id: &str,
    key: &str,
    declared: bool,
) -> bool {
    declared && keys.get(id).is_some_and(|v| v == key)
}
pub(super) struct Prepared {
    pub command: Vec<String>,
    pub fixture_hash: String,
    pub fixture_kind: Option<String>,
    pub inputs: Vec<(String, String)>,
    pub declared_inputs: bool,
    pub key: String,
    pub scope: Vec<PathBuf>,
    /// The package directories as a whole, hashed, whichever inputs the key was made from. A
    /// run compares them before and after, to know nothing changed under it.
    pub whole: Vec<(String, String)>,
    listed: Vec<(String, String)>,
    governed: Vec<(String, String)>,
    rest: Value,
}
impl Prepared {
    /// The inputs and the key this test has when its sources are the files a build read.
    pub fn reading(&self, read: &[built::Input]) -> (Vec<(String, String)>, String) {
        let mut inputs = self.listed.clone();
        inputs.extend(built::hashed(read));
        inputs.extend(self.governed.iter().cloned());
        let key = key_of(&self.rest, 3, &inputs);
        (inputs, key)
    }
}
fn key_of(rest: &Value, version: u64, inputs: &[(String, String)]) -> String {
    let mut all = rest.clone();
    all["version"] = json!(version);
    all["inputs"] = json!(inputs);
    hash_bytes(&serde_json::to_vec(&all).unwrap_or_else(|error| die(error)))
}
/// Whether the check builds this test's binaries itself and so learns what the build read:
/// the entry gives no command of its own, and its package has no doc-tests.
pub(super) fn builds(test: &TestConfig) -> Option<&str> {
    test.package
        .as_deref()
        .filter(|package| test.command.is_empty() && built::started_here(package))
}
pub(super) struct Context<'a> {
    pub config: &'a VelocityConfig,
    pub composition: &'a CompositionDescriptor,
    pub policies: &'a [(String, String, String)],
    pub provenance_id: &'a ObjectId,
    pub contracts: &'a BTreeMap<String, String>,
}
/// `read` is what the build behind the stored result read, when that is known. The test's
/// sources are then those files; otherwise they are whole package directories.
pub(super) fn prepare(
    test: &TestConfig,
    context: &Context<'_>,
    read: Option<&[built::Input]>,
    sources_by_name: &mut BTreeMap<String, PathBuf>,
    timing: &mut metrics::Metrics,
) -> Prepared {
    let Context {
        config,
        composition,
        policies,
        provenance_id,
        contracts,
    } = *context;
    let fixture = test
        .fixture
        .as_ref()
        .and_then(|id| config.fixtures.iter().find(|fixture| fixture.id == *id));
    let fixture_hash = fixture
        .map(|fixture| hash_file(&fixture.path))
        .unwrap_or_else(|| "none".into());
    let binding = composition
        .bindings
        .iter()
        .find(|binding| format!("{}.{}", binding.component, binding.port) == test.binding);
    let governing: Vec<&str> = policies
        .iter()
        .filter(|(_, transition, _)| *transition == test.transition)
        .map(|(_, _, hash)| hash.as_str())
        .collect();
    let command = test.command().unwrap_or_else(|error| die(error));
    let mut phase = std::time::Instant::now();
    let mut inputs: Vec<(String, String)> = test
        .inputs
        .iter()
        .map(|path| {
            let hash = hash_path(Path::new(path), false)
                .unwrap_or_else(|error| die(format!("test {} input {path}: {error}", test.id)));
            (path.clone(), hash)
        })
        .collect();
    let listed = inputs.clone();
    let mut whole = Vec::new();
    let mut scope = Vec::new();
    scope.extend(
        test.inputs
            .iter()
            .filter_map(|path| fs::canonicalize(path).ok()),
    );
    for package in test.packages() {
        let asked = metadata_ms();
        let sources = local_sources(&package)
            .unwrap_or_else(|error| die(format!("test {}: {error}", test.id)));
        // Asking cargo is its own phase, so it does not count as reading inputs.
        phase += std::time::Duration::from_millis(metadata_ms() - asked);
        for (name, path) in sources {
            if path.is_dir() {
                sources_by_name.insert(name.clone(), path.clone());
                scope.push(path.join("src"));
            }
            let hash = hash_path(&path, true)
                .unwrap_or_else(|error| die(format!("test {} source {name}: {error}", test.id)));
            whole.push((name, hash));
        }
    }
    let read = read.filter(|_| builds(test).is_some());
    match read {
        Some(read) => inputs.extend(built::hashed(read)),
        None => inputs.extend(whole.iter().cloned()),
    }
    timing.phase("inputs", phase);
    // A contract can change which calls are reachable without changing a binding.
    // Preserve the existing rule that tests without declared source inputs always run.
    let declared_inputs = !inputs.is_empty();
    let sources = inputs.len();
    for component in &composition.components {
        if let Some(hash) = contracts.get(&component.id)
            && (component.transitions.contains(&test.transition)
                || binding.is_some_and(|b| b.component == component.id))
        {
            inputs.push((format!("contract:{}", component.id), hash.clone()));
            // A scenario can reach this transition through any edge on the same machine.
            for (id, transition, hash) in policies {
                if component.transitions.contains(transition) {
                    inputs.push((format!("policy:{id}"), hash.clone()));
                }
            }
        }
    }
    // Named in this order, which is the order the key has always been made in.
    let rest = json!({
        "version": 2,
        "id": test.id,
        "command": command,
        "transition": test.transition,
        "binding": binding,
        "policies": governing,
        "fixture": fixture_hash,
        "build_provenance": provenance_id.as_str(),
        "inputs": [],
    });
    let key = key_of(&rest, if read.is_some() { 3 } else { 2 }, &inputs);
    let governed = inputs[sources..].to_vec();
    Prepared {
        whole,
        listed,
        governed,
        rest,
        command,
        fixture_hash,
        fixture_kind: fixture.map(|item| item.kind.clone()),
        inputs,
        declared_inputs,
        key,
        scope,
    }
}

fn entry(id: &str, reused: bool, reason: &str, changed_inputs: Vec<String>) -> Value {
    json!({"id":id,"action":if reused{"reuse"}else{"run"},"reason":if reused{"matching_pass"}else{reason},"changed_inputs":changed_inputs})
}

pub fn run(args: &[String]) -> Result<(), String> {
    for arg in args {
        if arg == "--json" {
            continue;
        }
        let Some((flag, path)) = arg.split_once('=') else {
            return Err("expected plan [--config=<path>] [--store=<dir>] [--json]".into());
        };
        if !matches!(flag, "--config" | "--store")
            || path.is_empty()
            || args
                .iter()
                .filter(|s| s.starts_with(&format!("{flag}=")))
                .count()
                != 1
        {
            return Err(format!("invalid or repeated option {flag}"));
        }
    }
    let config = load_config(option(args, "config").unwrap_or(DEFAULT_CONFIG));
    let dir = option(args, "store")
        .map(PathBuf::from)
        .unwrap_or_else(|| config.directory.join(DEFAULT_STORE));
    let provenance = build_provenance(&config);
    let keys: BTreeMap<String, String> = fs::read(dir.join("cache/checks.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    let mut checks = Vec::new();
    for check in &config.checks {
        if check.command.is_empty() {
            return Err(format!("check {} needs a command", check.id));
        }
        let (key, declared) = check_key(check, &provenance);
        let why = if !declared {
            "no_declared_inputs"
        } else if keys.contains_key(&check.id) {
            "key_changed"
        } else {
            "no_cached_pass"
        };
        checks.push(entry(
            &check.id,
            check_reuse(&keys, &check.id, &key, declared),
            why,
            vec![],
        ));
    }
    let mut tests = vec![];
    if !config.checks_only() {
        let composition = config.composition()?;
        composition.validate()?;
        build_graph(&composition, Some(&config))?;
        let policies = compiled_policies(&config)?;
        let contracts = contracts::hashes(&composition);
        let provenance_id = Object {
            kind: ObjectKind::BuildProvenance,
            payload: serde_json::to_vec(&provenance).map_err(|e| e.to_string())?,
        }
        .id();
        let context = Context {
            config: &config,
            composition: &composition,
            policies: &policies,
            provenance_id: &provenance_id,
            contracts: &contracts,
        };
        let store = if dir.join("objects").is_dir() && dir.join("refs").is_dir() {
            Some(Store::open(&dir).map_err(|e| e.to_string())?)
        } else {
            None
        };
        let mut sources = BTreeMap::new();
        let mut timing = metrics::Metrics::default();
        for test in &config.tests {
            let previous = store.as_ref().and_then(|s| stored_result(s, &test.id));
            let read = match (&store, &previous) {
                (Some(store), Some((id, _))) => stored_read(store, id),
                _ => None,
            };
            let prepared = prepare(test, &context, read.as_deref(), &mut sources, &mut timing);
            let prior = previous.as_ref().map(|(_, v)| v);
            let diff = prior
                .map(|v| built::summarised(changed(&v.inputs, &prepared.inputs)))
                .unwrap_or_default();
            let why = match prior {
                _ if !prepared.declared_inputs => "no_declared_inputs",
                None => "no_stored_result",
                Some(v) if !v.passed => "previous_failure",
                Some(v) if !v.reusable => "previous_not_reusable",
                _ if !diff.is_empty() => "inputs_changed",
                _ => "key_changed",
            };
            tests.push(entry(
                &test.id,
                reuse(prior, &prepared.key, prepared.declared_inputs),
                why,
                diff,
            ));
        }
    }
    let reuse_count = tests
        .iter()
        .chain(&checks)
        .filter(|v| v["action"] == "reuse")
        .count();
    let run_count = tests.len() + checks.len() - reuse_count;
    if args.iter().any(|s| s == "--json") {
        println!(
            "{}",
            json!({"kind":"verification_plan","run":run_count,"reuse":reuse_count,"tests":tests,"checks":checks})
        );
    } else {
        println!("Planned commands · {run_count} run, {reuse_count} reuse");
        for (kind, list) in [("test", tests), ("check", checks)] {
            for item in list {
                println!(
                    "{kind} {}  {}  {}",
                    item["id"].as_str().unwrap(),
                    item["action"].as_str().unwrap(),
                    item["reason"].as_str().unwrap()
                )
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pass stored before the check learned what a build reads must still be found.
    #[test]
    fn the_key_over_whole_directories_is_the_one_it_always_was() {
        let inputs = vec![("app".to_owned(), "1".to_owned())];
        let always = hash_bytes(
            &serde_json::to_vec(&serde_json::json!({
                "version": 2,
                "id": "mail",
                "command": ["cargo", "test", "-p", "app"],
                "transition": "mail.send.v1",
                "binding": null,
                "policies": ["p"],
                "fixture": "none",
                "build_provenance": "b",
                "inputs": inputs,
            }))
            .expect("json"),
        );
        let rest = json!({
            "id": "mail",
            "command": ["cargo", "test", "-p", "app"],
            "transition": "mail.send.v1",
            "binding": null,
            "policies": ["p"],
            "fixture": "none",
            "build_provenance": "b",
        });
        assert_eq!(key_of(&rest, 2, &inputs), always);
        // The same inputs read as the files of a build are a different claim.
        assert_ne!(key_of(&rest, 3, &inputs), always);
    }

    #[test]
    fn a_result_is_written_as_before_unless_its_build_is_known() {
        let result = StoredResult {
            id: "mail".into(),
            transition: "mail.send.v1".into(),
            binding: "Mailer.mail".into(),
            fixture: "none".into(),
            fixture_kind: None,
            composition: "c".into(),
            build_provenance: "b".into(),
            inputs_key: "k".into(),
            inputs: vec![("app".into(), "1".into())],
            reusable: true,
            traces: BTreeMap::new(),
            passed: true,
        };
        let plain = serde_json::to_vec(&result).expect("json");
        let written = |read| {
            serde_json::to_vec(&WrittenResult {
                result: &result,
                read,
            })
            .expect("json")
        };
        assert_eq!(written(None), plain);
        let read = [built::Input::File("src/main.rs".into())];
        let with = written(Some(&read));
        assert_ne!(with, plain);
        // Either reads back as the result it is.
        for bytes in [&plain, &with] {
            let back: StoredResult = serde_json::from_slice(bytes).expect("reads");
            assert_eq!(back.inputs_key, "k");
        }
        let root = env::temp_dir().join(format!("cargo-velocity-read-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let store = Store::open(&root).expect("a store");
        let put = |payload: Vec<u8>| {
            store
                .put(&Object {
                    kind: ObjectKind::VerificationResult,
                    payload,
                })
                .expect("put")
        };
        assert_eq!(stored_read(&store, &put(plain)), None);
        assert_eq!(stored_read(&store, &put(with)), Some(read.to_vec()));
        fs::remove_dir_all(&root).expect("clean up");
    }
}
