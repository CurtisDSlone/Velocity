//! What each component needs, read from the composition, and how that changed.
//!
//! A component needs the ports it requires. The composition has them already, among everything
//! else it says: this is the part a person asks for first, in words, such as `Mailer needs
//! mail.out`. Between two compositions it is what goes before the rest of the difference.
// file-kw: needs ports requires gained lost rebound wiring effects component

use crate::diff_json;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use velocity_core::{BindingDescriptor, ComponentDescriptor, CompositionDescriptor};

/// Each component, with the ports it needs and what is bound to each.
pub type Needs = BTreeMap<String, BTreeMap<String, String>>;

fn bound<'c>(
    composition: &'c CompositionDescriptor,
    component: &str,
    port: &str,
) -> Option<&'c BindingDescriptor> {
    composition
        .bindings
        .iter()
        .find(|binding| binding.component == component && binding.port == port)
}

pub fn of(composition: &CompositionDescriptor) -> Needs {
    composition
        .components
        .iter()
        .map(|component| {
            let ports = component.required_ports.iter().map(|port| {
                let binding = bound(composition, &component.id, port);
                let name = binding.map(|binding| binding.implementation.clone());
                (port.clone(), name.unwrap_or_default())
            });
            (component.id.clone(), ports.collect())
        })
        .collect()
}

/// `a`, `a and b`, `a, b and c`, and `no port` for none.
fn listed<'p>(ports: impl IntoIterator<Item = &'p String>) -> String {
    let ports: Vec<&str> = ports.into_iter().map(String::as_str).collect();
    match &ports[..] {
        [] => "no port".into(),
        [one] => (*one).into(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

/// One line for each component.
pub fn lines(needs: &Needs) -> Vec<String> {
    needs
        .iter()
        .map(|(component, ports)| format!("{component} needs {}", listed(ports.keys())))
        .collect()
}

/// How what the components need differs, in words: what is needed now and was not first, then
/// what is bound differently, then what is not needed any more.
pub fn changes(old: &CompositionDescriptor, new: &CompositionDescriptor) -> Vec<String> {
    let by_name = |composition: &CompositionDescriptor| -> BTreeMap<String, ComponentDescriptor> {
        let named = composition.components.iter();
        named.map(|c| (c.id.clone(), c.clone())).collect()
    };
    let (before, now) = (by_name(old), by_name(new));
    let (mut gained, mut rebound, mut lost) = (Vec::new(), Vec::new(), Vec::new());
    for (id, component) in &now {
        let Some(was) = before.get(id) else {
            let ports = listed(&component.required_ports);
            gained.push(format!("{id} is new and needs {ports}"));
            continue;
        };
        let had: BTreeSet<&String> = was.required_ports.iter().collect();
        let has: BTreeSet<&String> = component.required_ports.iter().collect();
        for port in has.difference(&had) {
            gained.push(format!("{id} now needs {port}"));
        }
        for port in had.difference(&has) {
            lost.push(format!("{id} no longer needs {port}"));
        }
        for port in has.intersection(&had) {
            let (Some(a), Some(b)) = (bound(old, id, port), bound(new, id, port)) else {
                continue;
            };
            // The version is left to the rest of the difference: it moves with every release
            // of the application itself.
            if (&a.implementation, &a.crate_name, &a.mode)
                != (&b.implementation, &b.crate_name, &b.mode)
            {
                rebound.push(format!(
                    "{port} of {id} is now bound to {}, before to {}",
                    told(b),
                    told(a)
                ));
            }
        }
    }
    for (id, component) in &before {
        if !now.contains_key(id) {
            let ports = listed(&component.required_ports);
            lost.push(format!("{id} is gone, which needed {ports}"));
        }
    }
    [gained, rebound, lost].concat()
}

/// A binding as `SmtpMail (Production, from lettre)`.
fn told(binding: &BindingDescriptor) -> String {
    format!(
        "{} ({:?}, from {})",
        binding.implementation, binding.mode, binding.crate_name
    )
}

/// The whole difference between two objects of a store: for two compositions what the
/// components need goes first, and every line by path follows as for anything else.
pub fn difference(old: &Value, new: &Value) -> Vec<String> {
    let composition =
        |value: &Value| serde_json::from_value::<CompositionDescriptor>(value.clone()).ok();
    let mut lines = match (composition(old), composition(new)) {
        (Some(old), Some(new)) => changes(&old, &new),
        _ => Vec::new(),
    };
    lines.extend(diff_json("", old, new));
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Each entry is a component, with its ports and what is bound to each.
    fn composition(components: &[(&str, &[(&str, &str)])]) -> CompositionDescriptor {
        let ports = |ports: &[(&str, &str)]| -> Vec<String> {
            ports.iter().map(|(port, _)| (*port).to_owned()).collect()
        };
        let parts: Vec<Value> = components
            .iter()
            .map(|(id, bound)| json!({"id": id, "required_ports": ports(bound), "transitions": []}))
            .collect();
        let bindings: Vec<Value> = components
            .iter()
            .flat_map(|(id, bound)| {
                bound.iter().map(move |(port, name)| {
                    json!({
                        "component": id, "port": port, "implementation": name,
                        "crate_name": "app", "crate_version": "1", "feature_hash": "none",
                        "mode": "Replay", "dispatch": "Static", "lifecycle": "Transient",
                        "thread_safety": "Local",
                    })
                })
            })
            .collect();
        serde_json::from_value(json!({
            "id": "app", "components": parts, "ports": [], "bindings": bindings,
            "policy_hash": "p",
        }))
        .unwrap()
    }

    #[test]
    fn each_component_is_said_with_what_it_needs() {
        let app = composition(&[
            ("Pricing", &[]),
            ("Mailer", &[("mail.out", "FakeMail")]),
            (
                "Desk",
                &[("files", "Disk"), ("clock", "Wall"), ("web", "Get")],
            ),
        ]);
        let needs = of(&app);
        assert_eq!(
            lines(&needs),
            [
                "Desk needs clock, files and web",
                "Mailer needs mail.out",
                "Pricing needs no port",
            ]
        );
        assert_eq!(needs["Mailer"]["mail.out"], "FakeMail");
    }

    #[test]
    fn a_gained_port_comes_first_whatever_else_changed_and_wherever_it_is() {
        let old = composition(&[
            ("Archive", &[("disk", "Files")]),
            ("Mailer", &[("mail.out", "FakeMail"), ("log", "Memory")]),
            ("Pricing", &[("rates", "Fixed")]),
        ]);
        let mut new = composition(&[
            ("Clerk", &[("desk", "Paper")]),
            ("Mailer", &[("mail.out", "Smtp")]),
            ("Pricing", &[("rates", "Fixed"), ("files.in", "Disk")]),
        ]);
        assert_eq!(
            changes(&old, &new),
            [
                "Clerk is new and needs desk",
                "Pricing now needs files.in",
                "mail.out of Mailer is now bound to Smtp (Replay, from app), before to FakeMail (Replay, from app)",
                "Mailer no longer needs log",
                "Archive is gone, which needed disk",
            ]
        );
        // The same parts in another order, and a new version of the application, need nothing new.
        new.components.reverse();
        new.bindings.reverse();
        let mut later = new.clone();
        later.components.reverse();
        later.bindings[0].crate_version = "2".into();
        assert!(changes(&new, &later).is_empty());
    }

    #[test]
    fn the_rest_of_the_difference_follows_and_anything_else_is_compared_as_it_was() {
        let old = composition(&[("Pricing", &[])]);
        let new = composition(&[("Pricing", &[("files.in", "Disk")])]);
        let (old, new) = (
            serde_json::to_value(&old).unwrap(),
            serde_json::to_value(&new).unwrap(),
        );
        let lines = difference(&old, &new);
        assert_eq!(lines[0], "Pricing now needs files.in");
        assert_eq!(lines[1..], diff_json("", &old, &new));
        assert!(lines.len() > 1);
        let (a, b) = (json!({"a": 1}), json!({"a": 2}));
        assert_eq!(difference(&a, &b), diff_json("", &a, &b));
    }
}
