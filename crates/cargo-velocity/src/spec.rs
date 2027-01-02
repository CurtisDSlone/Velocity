//! `cargo velocity spec`: reads the specs in `velocity/specs/`, explores them, and compares
//! them with the application and with what its last check recorded. `check` never runs this.
//!
//! `--context` prints what is known of one component, for whoever writes its spec or its code.
//! `--build` takes that code: see `build.rs`.
// file-kw: specification design requirements drift intended behavior
mod build;
mod context;

use crate::{DEFAULT_CONFIG, DEFAULT_STORE, VelocityConfig, load_config, option};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::io::Read;
use std::path::Path;
use velocity_core::spec::{APP, Example, Finding, Specs};
use velocity_core::{CompositionDescriptor, Contract, Policy};
use velocity_store::Store;

/// Where an application keeps its specs, beside its `Velocity.toml`.
const SPEC_DIR: &str = "velocity/specs";

/// One recorded trace: `test/scenario`, and each call in it as component, transition, outcome.
type Recorded = (String, Vec<(String, String, String)>);

fn read(directory: &Path, draft: Option<(&str, String)>) -> Result<Specs, String> {
    let place = directory.join(SPEC_DIR);
    let mut files: Vec<(String, String)> = Vec::new();
    if place.is_dir() {
        for entry in std::fs::read_dir(&place).map_err(|e| format!("{}: {e}", place.display()))? {
            let path = entry.map_err(|e| e.to_string())?.path();
            let yaml = matches!(
                path.extension().and_then(|e| e.to_str()),
                Some("yaml" | "yml")
            );
            let Some(name) = path.file_stem().and_then(|stem| stem.to_str()) else {
                continue;
            };
            if !yaml || draft.as_ref().is_some_and(|(draft, _)| *draft == name) {
                continue;
            }
            let source = std::fs::read_to_string(&path)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            files.push((name.to_owned(), source));
        }
    }
    files.extend(draft.map(|(name, source)| (name.to_owned(), source)));
    files.sort();
    let mut specs = Specs::default();
    for (name, source) in &files {
        specs
            .add(name, source)
            .map_err(|error| format!("{SPEC_DIR}/{name}.yaml: {error}"))?;
    }
    Ok(specs)
}

/// A name that can be a file's and nothing else: no separator, no dot.
fn is_name(name: &str) -> bool {
    name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// What the tests that passed in the last check recorded.
fn recorded(store: &Store) -> Result<Vec<Recorded>, String> {
    let mut found = Vec::new();
    for (name, _) in store.refs().map_err(|error| error.to_string())? {
        let Some(test) = name.strip_prefix("verification/") else {
            continue;
        };
        let Some((_, result)) = crate::stored_result(store, test) else {
            continue;
        };
        if !result.passed {
            continue;
        }
        for (scenario, id) in &result.traces {
            let trace = crate::trace_json(store, id)?;
            let Some(outline) = trace["outline"].as_str() else {
                continue;
            };
            let calls = crate::report::steps(outline)
                .into_iter()
                .filter_map(|step| {
                    Some((step.component?, step.transition, step.outcome.to_owned()))
                })
                .collect();
            found.push((format!("{test}/{scenario}"), calls));
        }
    }
    Ok(found)
}

/// Whether a trace starts with the calls of `example`, each settled as it says. Only calls on
/// the components the example names count, and a read it does not mention is passed over: it
/// changes nothing. So a test may go on after the example, and may use other components.
fn shows(
    example: &Example,
    specs: &Specs,
    composition: &CompositionDescriptor,
    calls: &[(String, String, String)],
) -> bool {
    let named: BTreeSet<&str> = example
        .calls()
        .filter_map(|(id, _)| {
            let owner = specs
                .components
                .iter()
                .find(|spec| spec.transitions.0.iter().any(|(known, _)| known == id))?;
            Some(owner.name.as_str())
        })
        .collect();
    let mentioned: BTreeSet<&str> = example.calls().map(|(id, _)| id).collect();
    let passing = |component: &str, id: &str| {
        !mentioned.contains(id)
            && composition
                .components
                .iter()
                .any(|c| c.id == component && c.reads.iter().any(|read| read == id))
    };
    let mut calls = calls
        .iter()
        .filter(|(component, id, _)| named.contains(component.as_str()) && !passing(component, id));
    example.calls().all(|(id, outcome)| {
        calls
            .next()
            .is_some_and(|(_, found, settled)| found == id && settled == outcome.word())
    })
}

/// What comparing with the application shows.
struct Comparison {
    differences: Vec<Finding>,
    notes: Vec<Finding>,
    /// Each example with the traces that show it.
    examples: Vec<(String, String, Vec<String>)>,
    without_spec: Vec<String>,
    /// Whether a check has recorded anything to look for the examples in.
    checked: bool,
}

fn compare(
    specs: &Specs,
    config: &VelocityConfig,
    composition: &CompositionDescriptor,
    store: &Path,
) -> Result<Comparison, String> {
    let policies: Vec<Policy> = crate::report::config_policies(config)?
        .into_values()
        .map(|(policy, _)| policy)
        .collect();
    let traces = match crate::cli::is_store(store) {
        true => recorded(&Store::open(store).map_err(|error| error.to_string())?)?,
        false => Vec::new(),
    };
    let examples = specs
        .examples()
        .map(|(spec, example)| {
            let by = traces
                .iter()
                .filter(|(_, calls)| shows(example, specs, composition, calls))
                .map(|(name, _)| name.clone())
                .collect();
            (spec.to_owned(), example.name.clone(), by)
        })
        .collect();
    let rules = specs
        .components
        .iter()
        .flat_map(|spec| spec.always.iter().map(|rule| (spec.name.as_str(), rule)))
        .chain(
            specs
                .app
                .iter()
                .flat_map(|app| app.always.iter().map(|rule| (APP, rule))),
        );
    let unheld = rules
        .filter(|(_, rule)| {
            config
                .invariants
                .iter()
                .all(|held| held.assertion != **rule)
        })
        .map(|(spec, rule)| Finding {
            spec: spec.to_owned(),
            text: format!(
                "no [[invariants]] entry says {}, so `check` does not hold the app to it",
                json!(rule)
            ),
        })
        .collect();
    Ok(Comparison {
        differences: specs.compare(composition, &policies)?,
        notes: unheld,
        examples,
        without_spec: composition
            .components
            .iter()
            .filter(|component| specs.component(&component.id).is_none())
            .map(|component| component.id.clone())
            .collect(),
        checked: !traces.is_empty(),
    })
}

/// A component's graph as text: each state, and what leaves it.
fn outline(name: &str, contract: &Contract) -> String {
    let mut text = format!("{name}\n");
    for state in &contract.states {
        let mut marks = Vec::new();
        if *state == contract.initial {
            marks.push("first");
        }
        if contract.terminal.contains(state) {
            marks.push("end");
        }
        let marks = match marks.is_empty() {
            true => String::new(),
            false => format!("  ({})", marks.join(", ")),
        };
        text.push_str(&format!("  {state}{marks}\n"));
        for rule in contract.rules.iter().filter(|r| r.from.contains(state)) {
            text.push_str(&format!("    --{}--> {}\n", rule.transition, rule.to));
        }
    }
    text
}

pub fn run(args: &[String]) -> Result<i32, String> {
    let flag = |name: &str| args.iter().any(|arg| arg == name);
    let only = args.iter().find(|arg| !arg.starts_with('-'));
    let exclusive = ["--context", "--build", "--dot"];
    if exclusive.iter().filter(|name| flag(name)).count() > 1
        || (option(args, "draft").is_some() && exclusive.iter().any(|name| flag(name)))
    {
        return Err("--context, --build, --dot and --draft are each used alone".into());
    }
    if flag("--save") && option(args, "draft").is_none() {
        return Err("--save writes the spec given with --draft=<name>".into());
    }
    if flag("--context") || flag("--build") {
        let Some(component) = only else {
            return Err("name the component: cargo velocity spec <component> --context".into());
        };
        return match flag("--build") {
            true => build::run(component, args),
            false => context::run(component, args),
        };
    }
    let config = load_config(option(args, "config").unwrap_or(DEFAULT_CONFIG));
    let draft = match option(args, "draft") {
        None => None,
        Some(name) => {
            let mut source = String::new();
            std::io::stdin()
                .read_to_string(&mut source)
                .map_err(|error| format!("standard input: {error}"))?;
            Some((name, source))
        }
    };
    if let Some((name, _)) = &draft
        && !is_name(name)
    {
        return Err(format!(
            "{name} is not a component's name: letters, digits and _"
        ));
    }
    let drafted = draft.clone().filter(|_| flag("--save"));
    let specs = read(&config.directory, draft)?;
    let mut names: Vec<&str> = specs.components.iter().map(|s| s.name.as_str()).collect();
    names.extend(specs.app.iter().map(|_| APP));
    if names.is_empty() {
        return Err(format!(
            "no specs in {}. A spec is {SPEC_DIR}/<Component>.yaml",
            config.directory.join(SPEC_DIR).display()
        ));
    }
    if let Some(only) = only.filter(|only| !names.contains(&only.as_str())) {
        return Err(format!("no spec of {only}; there are {}", names.join(", ")));
    }
    let wanted = |spec: &str| only.is_none_or(|only| only == spec);
    let contracts: Vec<(&str, Contract)> = specs
        .components
        .iter()
        .filter(|spec| wanted(&spec.name))
        .filter_map(|spec| Some((spec.name.as_str(), spec.contract()?)))
        .collect();
    let mut design = specs.design();
    if flag("--dot") {
        // A spec that is wrong may name states that are not there, which cannot be drawn.
        if let Some(problem) = design.problems.first() {
            return Err(format!("{}: {}", problem.spec, problem.text));
        }
        let machines: Vec<(&str, &Contract)> = contracts.iter().map(|(n, c)| (*n, c)).collect();
        println!("{}", crate::contracts::drawn(&machines));
        return Ok(0);
    }
    // Specs that do not hold together say nothing to compare an application with.
    let mut compared = match design.problems.is_empty() && !flag("--design") && drafted.is_none() {
        true => {
            let composition = config.composition()?;
            composition.validate()?;
            let store = option(args, "store")
                .map_or_else(|| config.directory.join(DEFAULT_STORE), Into::into);
            Some(compare(&specs, &config, &composition, &store)?)
        }
        false => None,
    };
    if let Some((name, source)) = drafted.filter(|_| design.problems.is_empty()) {
        let path = config.directory.join(SPEC_DIR).join(format!("{name}.yaml"));
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        build::replace(&path, &source)?;
        design.notes.push(Finding {
            spec: name.to_owned(),
            text: format!("saved as {}", path.display()),
        });
    }
    for list in [&mut design.problems, &mut design.notes, &mut design.holds] {
        list.retain(|finding| wanted(&finding.spec));
    }
    if let Some(compared) = &mut compared {
        compared.differences.retain(|finding| wanted(&finding.spec));
        compared.examples.retain(|(spec, _, _)| wanted(spec));
        compared.notes.retain(|finding| wanted(&finding.spec));
        design.notes.append(&mut compared.notes);
    }
    let unshown = compared
        .iter()
        .flat_map(|compared| &compared.examples)
        .filter(|(_, _, by)| by.is_empty())
        .count();
    let status = match &compared {
        _ if !design.problems.is_empty() => "problems",
        None => "sound",
        Some(compared) if !compared.differences.is_empty() => "differs",
        Some(_) if unshown > 0 => "not_shown",
        Some(_) => "matches",
    };
    let ok = matches!(status, "sound" | "matches");
    let next = match status {
        "problems" => "change the spec; nothing was compared with the app",
        "sound" => "the spec holds together. Without --design it is compared with the app",
        "differs" => "change the app to match the spec, or the spec if it is what is wrong",
        "not_shown" if !compared.as_ref().is_some_and(|c| c.checked) => {
            "run cargo velocity check, then this again: examples are looked for in its traces"
        }
        "not_shown" => {
            "write a test that makes the calls of each example not shown, run check, then this again"
        }
        _ => "the app has what the specs state. `intent` and `does` are compared with nothing",
    };
    if flag("--json") {
        let graph: serde_json::Map<String, Value> = contracts
            .iter()
            .filter(|_| design.problems.is_empty())
            .map(|(name, contract)| {
                let drawn = json!({"contract": contract, "analysis": contract.analyze()});
                ((*name).to_owned(), drawn)
            })
            .collect();
        let report = json!({
            "ok": ok,
            "status": status,
            "specs": names,
            "problems": design.problems,
            "differences": compared.as_ref().map(|c| &c.differences),
            "examples": compared.as_ref().map(|c| {
                c.examples
                    .iter()
                    .map(|(spec, name, by)| json!({"spec": spec, "name": name, "shown_by": by}))
                    .collect::<Vec<_>>()
            }),
            "without_spec": compared.as_ref().map(|c| &c.without_spec),
            "holds": design.holds,
            "notes": design.notes,
            "graph": graph,
            "next": [next],
        });
        println!("{report}");
        return Ok(i32::from(!ok));
    }
    if design.problems.is_empty() {
        for (name, contract) in &contracts {
            println!("{}", outline(name, contract));
        }
    }
    for (word, list) in [
        ("problem", &design.problems),
        ("holds", &design.holds),
        ("note", &design.notes),
    ] {
        for finding in list {
            println!("{word}: {}: {}", finding.spec, finding.text);
        }
    }
    if let Some(compared) = &compared {
        for finding in &compared.differences {
            println!("differs: {}: {}", finding.spec, finding.text);
        }
        for (spec, name, by) in &compared.examples {
            match by.first() {
                Some(first) => println!("shown: {spec}: example \"{name}\" by {first}"),
                None => println!("not shown: {spec}: example \"{name}\""),
            }
        }
        if !compared.without_spec.is_empty() {
            println!("no spec: {}", compared.without_spec.join(", "));
        }
    }
    println!("{status}. {next}");
    Ok(i32::from(!ok))
}
