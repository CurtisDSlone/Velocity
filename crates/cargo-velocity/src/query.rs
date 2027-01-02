//! Inspect the current declaration without selecting or updating a ledger.
// file-kw: describe introspect inspect dependencies impact callers
use crate::{CompositionDescriptor, DEFAULT_CONFIG, Graph, build_graph, load_config, option};
use serde_json::{Value, json};
use velocity_core::GuardOn;

pub fn run(command: &str, args: &[String]) -> Result<(), String> {
    let mut words = Vec::new();
    let mut config_seen = false;
    for arg in args {
        if arg == "--json" {
            continue;
        }
        if let Some(path) = arg.strip_prefix("--config=") {
            if config_seen || path.is_empty() {
                return Err("expected one nonempty --config path".into());
            }
            config_seen = true;
        } else if arg.starts_with('-') {
            return Err(format!("unknown option {arg}"));
        } else {
            words.push(arg.as_str())
        }
    }
    let node = match words.as_slice() {
        [] if command == "describe" => None,
        [id] if id.contains(':') => Some(id.to_string()),
        [kind, id] if !id.is_empty() => Some(format!("{kind}:{id}")),
        _ => {
            return Err(format!(
                "expected {command} <kind>:<id> [--config=<path>] [--json]"
            ));
        }
    };
    let config = load_config(option(args, "config").unwrap_or(DEFAULT_CONFIG));
    let c = config.composition()?;
    c.validate()?;
    let mut graph = build_graph(&c, Some(&config))?;
    add_guards(&mut graph, &c);
    let result = report(command, node.as_deref(), &c, &graph)?;
    if args.iter().any(|s| s == "--json") {
        println!("{result}")
    } else {
        println!(
            "{}",
            serde_json::to_string_pretty(&result).map_err(|e| e.to_string())?
        )
    }
    Ok(())
}

// These edges explain possible impact. Keep them independent of cache selection.
pub(super) fn add_guards(g: &mut Graph, c: &CompositionDescriptor) {
    for guard in &c.guards {
        let target = match &guard.on {
            GuardOn::Component(id) => format!("component:{id}"),
            GuardOn::Transition(id) => format!("transition:{id}"),
        };
        for condition in &guard.alternatives {
            g.link(target.clone(), format!("component:{}", condition.component));
        }
    }
}

pub(super) fn report(
    command: &str,
    node: Option<&str>,
    c: &CompositionDescriptor,
    g: &Graph,
) -> Result<Value, String> {
    let Some(node) = node else {
        return Ok(
            json!({"composition":c.id,"components":c.components,"ports":c.ports,"bindings":c.bindings,"guards":c.guards,"nodes":g.nodes}),
        );
    };
    if !g.nodes.contains(node) {
        return Err(format!(
            "unknown node {node:?}. Use describe to list declared nodes"
        ));
    }
    let mut result = json!({"composition":c.id,"node":node});
    if command == "impact" {
        let mut affected = g.affected_from(node)?;
        result["tests"] = json!(
            affected
                .iter()
                .filter_map(|n| n.strip_prefix("test:"))
                .collect::<Vec<_>>()
        );
        affected.remove(node);
        result["dependents"] = json!(affected);
        result["scope"] = json!("declared dependencies and guards only");
        return Ok(result);
    }
    result["dependencies"] = json!(g.graph.dependencies_of(node).collect::<Vec<_>>());
    if command == "dependencies" {
        return Ok(result);
    }
    let component = c
        .components
        .iter()
        .find(|item| {
            node.strip_prefix("component:") == Some(&item.id)
                || item
                    .transitions
                    .iter()
                    .any(|t| node.strip_prefix("transition:") == Some(t))
        })
        .ok_or("describe expects a component or transition")?;
    let transition = node.strip_prefix("transition:");
    let guards = c
        .guards
        .iter()
        .filter(|guard| match &guard.on {
            GuardOn::Component(id) => id == &component.id,
            GuardOn::Transition(id) => {
                transition.map_or_else(|| component.transitions.contains(id), |t| id == t)
            }
        })
        .collect::<Vec<_>>();
    result["component"] = json!(component);
    result["guards"] = json!(guards);
    result["bindings"] = json!(
        c.bindings
            .iter()
            .filter(|b| b.component == component.id)
            .collect::<Vec<_>>()
    );
    if let Some(id) = transition {
        result["read_only"] = json!(component.reads.iter().any(|t| t == id))
    }
    Ok(result)
}
