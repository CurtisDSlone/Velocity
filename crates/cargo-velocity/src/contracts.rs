//! Graph output is derived from the same validated composition used by the monitor.
// file-kw: state machine graph invariants explore command output
use crate::{CompositionDescriptor, DEFAULT_CONFIG, hash_bytes, load_config, option};
use serde_json::json;
use std::collections::BTreeMap;
use velocity_core::Contract;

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
    let machines: Vec<(&str, &Contract)> = composition
        .components
        .iter()
        .filter_map(|component| Some((component.id.as_str(), component.contract.as_ref()?)))
        .collect();
    if args.iter().any(|a| a == "--json") {
        let digests = hashes(&composition);
        let components: BTreeMap<&str, serde_json::Value> = machines
            .iter()
            .map(|(id, contract)| {
                let analysis = contract.analyze();
                let hash = &digests[*id];
                (
                    *id,
                    json!({"contract":contract,"hash":hash,"analysis":analysis}),
                )
            })
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(
                &json!({"application":composition.id,"components":components})
            )
            .map_err(|e| e.to_string())?
        );
    } else {
        println!("{}", drawn(&machines))
    }
    Ok(())
}

/// State graphs side by side, as Graphviz reads them.
pub fn drawn(machines: &[(&str, &Contract)]) -> String {
    let mut dot = String::from("digraph velocity {\n  rankdir=LR;\n");
    for (i, (id, contract)) in machines.iter().enumerate() {
        let label = |s: &str| json!(s).to_string();
        let node = |state: &str| {
            format!(
                "c{i}_s{}",
                contract.states.iter().position(|s| s == state).unwrap()
            )
        };
        dot.push_str(&format!("  subgraph cluster_{i} {{\n    label={};\n    start{i} [shape=point];\n    start{i} -> {};\n",label(id),node(&contract.initial)));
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
    }
    dot.push('}');
    dot
}
