//! Compare recorded observations. A failure boundary identifies candidates,
//! never a proof that a particular file caused the failure.
// file-kw: regression bisect diagnose undo revert restore broken
use super::{HEAD, Result, Revision, Trees, read, text};
use crate::{StoredResult, changed, compiled_policies, diff_json, hash_bytes};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
};
use velocity_store::{ObjectId, ObjectKind, Store};

#[derive(Clone, Serialize, Deserialize)]
pub struct Repair {
    pub from: ObjectId,
    baseline: ObjectId,
    paths: Vec<String>,
    pub tests: Vec<String>,
}

#[derive(Serialize)]
struct Failure {
    transition: String,
    binding: String,
    first_observed: ObjectId,
    preceding_pass: Option<ObjectId>,
    changed_inputs: Vec<String>,
    candidates: Vec<String>,
}

#[derive(Serialize)]
pub struct Diagnosis {
    invariants: crate::exploration::Findings,
    revision: ObjectId,
    classification: &'static str,
    baseline: Option<ObjectId>,
    failures: BTreeMap<String, Failure>,
    candidates: BTreeSet<String>,
    obligation_changes: Vec<String>,
    reason: Option<String>,
    actions: Vec<&'static str>,
}

fn result(store: &Store, r: &Revision, test: &str) -> Result<StoredResult> {
    let id = r
        .results
        .get(test)
        .ok_or_else(|| format!("missing test {test}"))?;
    let obj = store
        .get(&ObjectId::from_hex(id).map_err(text)?)
        .map_err(text)?;
    if obj.kind != ObjectKind::VerificationResult {
        return Err(format!("invalid result for {test}"));
    }
    let result: StoredResult = serde_json::from_slice(&obj.payload).map_err(text)?;
    if result.id != test {
        return Err(format!("test result identity mismatch: {test}"));
    }
    Ok(result)
}

fn obligations(store: &Store, r: &Revision) -> Result<serde_json::Value> {
    let id = ObjectId::from_hex(&r.composition).map_err(text)?;
    let object = store.get(&id).map_err(text)?;
    if object.kind != ObjectKind::Composition {
        return Err("invalid composition".into());
    }
    let composition: serde_json::Value = serde_json::from_slice(&object.payload).map_err(text)?;
    Ok(
        serde_json::json!({"configuration":r.contract,"policies":r.policies,"composition":composition,"contracts":r.contracts,"invariants":r.invariants.iter().map(|(id,f)|(id,(&f.component,&f.assertion))).collect::<BTreeMap<_,_>>()}),
    )
}

pub(super) fn diagnose(store: &Store, head: &ObjectId, current: &Revision) -> Result<Diagnosis> {
    let mut changes = Vec::new();
    if let Some(parent) = &current.parent {
        let previous = read(store, parent)?;
        if !current.compatible(&previous) {
            changes = diff_json(
                "",
                &obligations(store, &previous)?,
                &obligations(store, current)?,
            );
        }
    }
    let mut failures = BTreeMap::new();
    if !current.passed {
        for test in current.results.keys() {
            let now = result(store, current, test)?;
            if !now.passed {
                failures.insert(
                    test.clone(),
                    Failure {
                        transition: now.transition,
                        binding: now.binding,
                        first_observed: head.clone(),
                        preceding_pass: None,
                        changed_inputs: vec![],
                        candidates: vec![],
                    },
                );
            }
        }
    }
    let mut cursor = current.parent.clone();
    let mut baseline = None;
    // Stop on contract drift, even if a much older contract happens to match again.
    while !failures.is_empty()
        && let Some(id) = cursor
    {
        let prior = read(store, &id)?;
        if !current.compatible(&prior) {
            break;
        }
        for (test, failure) in &mut failures {
            if failure.preceding_pass.is_some() {
                continue;
            }
            let then = result(store, &prior, test)?;
            if then.passed {
                failure.preceding_pass = Some(id.clone());
                let first = read(store, &failure.first_observed)?;
                failure.changed_inputs =
                    changed(&then.inputs, &result(store, &first, test)?.inputs);
                if let (Some(before), Some(after)) = (&prior.source, &first.source) {
                    let scope = current.scopes.get(test);
                    failure.candidates = after
                        .modified(store, before)?
                        .into_iter()
                        .filter(|name| {
                            scope.is_some_and(|roots| {
                                roots
                                    .iter()
                                    .any(|root| after.root.join(name).starts_with(root))
                            })
                        })
                        .collect();
                }
            } else {
                failure.first_observed = id.clone()
            }
        }
        if prior.passed {
            if let (Some(from), Some(to)) = (&current.source, &prior.source)
                && from.native()
                && to.native()
                && from.root == to.root
            {
                baseline = Some(id);
                let changed = from.modified(store, to)?;
                for failure in failures.values_mut() {
                    failure.candidates.retain(|p| changed.contains(p))
                }
            }
            break;
        }
        cursor = prior.parent;
    }
    let candidates = if baseline.is_some() {
        failures
            .values()
            .flat_map(|f| f.candidates.iter().cloned())
            .collect::<BTreeSet<_>>()
    } else {
        BTreeSet::new()
    };
    let classification = if current
        .invariants
        .values()
        .any(|f| f.result.verdict == velocity_core::Verdict::Violated)
    {
        "invariant_violation"
    } else if !crate::exploration::verified(&current.invariants) {
        "invariant_inconclusive"
    } else if !changes.is_empty() {
        "obligations_changed"
    } else if current.passed && current.recovery.is_some() {
        "recovered"
    } else if current.passed {
        "passed"
    } else if failures.is_empty() {
        "configuration_failure"
    } else if failures.values().any(|f| f.preceding_pass.is_some()) {
        "observed_regression"
    } else {
        "failure_without_baseline"
    };
    let mut actions = if current.passed {
        vec!["continue"]
    } else {
        vec!["repair"]
    };
    if !changes.is_empty() {
        actions.push("review_obligations")
    }
    if !candidates.is_empty() {
        actions.push("recover")
    }
    Ok(Diagnosis {
        invariants: current.invariants.clone(),
        revision: head.clone(),
        classification,
        baseline,
        failures,
        candidates,
        obligation_changes: changes,
        reason: current.reason.clone(),
        actions,
    })
}

pub fn command(store: &Store, dir: &str, verb: &str, args: Vec<String>) -> Result<()> {
    let mut json = false;
    let mut apply = false;
    let mut expected = None;
    let mut selected = BTreeSet::new();
    for arg in &args {
        if arg == "--json" {
            json = true;
            continue;
        }
        if verb == "recover" {
            if arg == "--apply" {
                apply = true;
                continue;
            }
            if let Some(path) = arg.strip_prefix("--path=") {
                selected.insert(path.to_owned());
                continue;
            }
            if let Some(id) = arg.strip_prefix("--from=")
                && expected.is_none()
            {
                expected = Some(ObjectId::from_hex(id).map_err(text)?);
                continue;
            }
        }
        return Err(format!("unexpected option: {arg}"));
    }
    let head = store
        .read_ref(HEAD)
        .map_err(text)?
        .ok_or("no development history")?;
    if (apply || expected.is_some()) && expected.as_ref() != Some(&head) {
        return Err(format!(
            "expected --from={} for the current development revision. Refresh the diagnosis before applying",
            head.as_str()
        ));
    }
    let current = read(store, &head)?;
    let diagnosis = diagnose(store, &head, &current)?;
    if !selected.is_subset(&diagnosis.candidates) {
        return Err("selected path is outside the recovery candidates".into());
    }
    if selected.is_empty() && diagnosis.candidates.len() == 1 {
        selected = diagnosis.candidates.clone()
    }
    if !apply {
        let mut value = serde_json::to_value(diagnosis).map_err(text)?;
        if verb == "recover" {
            value["selected"] = serde_json::json!(selected);
            value["applied"] = false.into();
        }
        if json {
            println!("{value}")
        } else {
            println!("{}", serde_json::to_string_pretty(&value).map_err(text)?)
        }
        return Ok(());
    }
    if selected.is_empty() {
        return Err(
            "no unique recovery candidate. Select a listed --path or repair manually".into(),
        );
    }
    let baseline = diagnosis
        .baseline
        .ok_or("no compatible passing checkpoint")?;
    let good = read(store, &baseline)?;
    let cwd = std::env::current_dir()
        .map_err(text)?
        .canonicalize()
        .map_err(text)?;
    if current.cwd.as_ref() != Some(&cwd) || current.cwd != good.cwd {
        return Err("run recovery from the same working directory as the original checks".into());
    }
    let config_path = current
        .config
        .to_str()
        .ok_or("invalid configuration path")?;
    if hash_bytes(&fs::read(config_path).map_err(text)?) != current.contract {
        return Err("configuration changed since check".into());
    }
    let config = crate::load_config(config_path);
    if compiled_policies(&config)? != current.policies {
        return Err("policy changed since check".into());
    }
    let validate = || -> Result<()> {
        if hash_bytes(&fs::read(config_path).map_err(text)?) != current.contract
            || compiled_policies(&config)? != current.policies
        {
            return Err("configuration or policy changed during recovery".into());
        }
        let composition = config.composition()?;
        if composition.store(store)?.as_str() != current.composition {
            return Err("composition or state contracts differ from the failed check".into());
        }
        Ok(())
    };
    validate()?;
    let from = current.source.as_ref().ok_or("missing source")?;
    let to = good.source.as_ref().ok_or("missing baseline source")?;
    let trees = Trees::open(dir, current.config.parent().ok_or("invalid config path")?)?;
    let paths = selected.iter().map(String::as_str).collect::<Vec<_>>();
    for path in &paths {
        let absolute = from.root.join(path);
        if config
            .policies
            .iter()
            .any(|p| fs::canonicalize(&p.path).ok().as_ref() == Some(&absolute))
            || config
                .fixtures
                .iter()
                .any(|f| fs::canonicalize(&f.path).ok().as_ref() == Some(&absolute))
        {
            return Err(format!("cannot recover protected policy or fixture {path}"));
        }
    }
    trees.restore(store, from, to, false, &paths)?;
    if store.read_ref(HEAD).map_err(text)?.as_ref() != Some(&head) {
        return Err("recovery head changed".into());
    }
    let restored = trees.restore(store, from, to, true, &paths)?;
    // The composition was read from a build of the files that failed.
    crate::built::sources_changed();
    // A Rust file may itself declare a contract. Undo just the selected paths if
    // composing the proposed repair fails or would change the requirements.
    if let Err(error) = validate() {
        trees
            .restore(store, to, from, true, &paths)
            .map_err(|rollback| format!("{error}. Could not undo recovery: {rollback}"))?;
        return Err(format!("recovery undone: {error}"));
    }
    let repair = Repair {
        from: head,
        baseline,
        paths: restored,
        tests: diagnosis.failures.into_keys().collect(),
    };
    let mut args = vec![
        format!("--config={config_path}"),
        format!("--store={dir}"),
        "--reason=Restore failing inputs from compatible checkpoint".into(),
    ];
    if json {
        args.push("--json".into())
    }
    if let Some(objective) = current.objective {
        args.push(format!("--objective={objective}"))
    }
    crate::check(args, false, Some(repair))
}
