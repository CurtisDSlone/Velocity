//! Graph output is derived from the same validated composition used by the monitor.
use crate::{CompositionDescriptor, DEFAULT_CONFIG, hash_bytes, load_config, option};
use serde_json::json;
use std::collections::BTreeMap;

pub fn hashes(composition: &CompositionDescriptor) -> BTreeMap<String, String> {
    composition
        .components
        .iter()
        .filter_map(|component| {
            let contract = component.contract.as_ref()?;
            Some((
                component.id.clone(),
                hash_bytes(&serde_json::to_vec(contract).expect("plain contract data")),
            ))
        })
        .collect()
}

pub fn graph(args: &[String]) -> Result<(), String> {
    if args
        .iter()
        .any(|a| a != "--json" && !a.starts_with("--config="))
    {
        return Err("expected graph [--config=<Velocity.toml>] [--json]".into());
    }
    let composition =
        load_config(option(args, "config").unwrap_or(DEFAULT_CONFIG)).composition()?;
    composition.validate()?;
    let digests = hashes(&composition);
    let mut components = BTreeMap::new();
    let mut dot = String::from("digraph velocity {\n  rankdir=LR;\n");
    for (i, component) in composition.components.iter().enumerate() {
        let Some(contract) = &component.contract else {
            continue;
        };
        let label = |s: &str| json!(s).to_string();
        let node = |state: &str| {
            format!(
                "c{i}_s{}",
                contract.states.iter().position(|s| s == state).unwrap()
            )
        };
        dot.push_str(&format!("  subgraph cluster_{i} {{\n    label={};\n    start{i} [shape=point];\n    start{i} -> {};\n",label(&component.id),node(&contract.initial)));
        let analysis = contract.analyze();
        for state in &contract.states {
            let shape = if contract.terminal.contains(state) {
                "doublecircle"
            } else {
                "ellipse"
            };
            let color = if analysis.unreachable.contains(state) {
                "gray"
            } else if analysis.dead_ends.contains(state) || analysis.cannot_finish.contains(state) {
                "red"
            } else {
                "black"
            };
            dot.push_str(&format!(
                "    {} [label={},shape={shape},color={color}];\n",
                node(state),
                label(state)
            ));
        }
        for rule in &contract.rules {
            for from in &rule.from {
                dot.push_str(&format!(
                    "    {} -> {} [label={}];\n",
                    node(from),
                    node(&rule.to),
                    label(&rule.transition)
                ));
            }
        }
        dot.push_str("  }\n");
        components.insert(
            &component.id,
            json!({"contract":contract,"hash":digests[&component.id],"analysis":analysis}),
        );
    }
    dot.push('}');
    if args.iter().any(|a| a == "--json") {
        println!(
            "{}",
            serde_json::to_string_pretty(
                &json!({"application":composition.id,"components":components})
            )
            .map_err(|e| e.to_string())?
        );
    } else {
        println!("{dot}")
    }
    Ok(())
}
