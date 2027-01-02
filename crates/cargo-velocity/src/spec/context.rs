//! `cargo velocity spec <component> --context`: everything known of one component, as one text.
//! Whoever writes its spec or its code starts from the same facts, and those are read from the
//! project, not remembered: the specs around it, what the app has now, and the source.
// file-kw: prompt context facts agent code generation brief
use super::{APP, SPEC_DIR, is_name};
use crate::{DEFAULT_CONFIG, VelocityConfig, load_config, option};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use velocity_core::spec::{ComponentSpec, Specs};
use velocity_core::{CompositionDescriptor, GuardOn};

/// A source file of the package, as a path from its `Velocity.toml` and its text.
type Source = (PathBuf, String);

fn sources(directory: &Path) -> Vec<Source> {
    crate::modules::sources(directory)
        .unwrap_or_default()
        .into_iter()
        .map(|source| (Path::new("src").join(source.relative), source.text))
        .collect()
}

fn squeezed(text: &str) -> String {
    text.split_whitespace().collect()
}

/// The file that declares a component: `#[component(id = "Task")]`.
pub(super) fn declares(text: &str, component: &str) -> bool {
    squeezed(text).contains(&format!("component(id=\"{component}\""))
}

fn block(out: &mut String, title: &str, lang: &str, text: &str) {
    out.push_str(&format!(
        "## {title}\n\n```{lang}\n{}\n```\n\n",
        text.trim_end()
    ));
}

fn spec_file(directory: &Path, name: &str) -> Option<(String, String)> {
    ["yaml", "yml"].iter().find_map(|extension| {
        let path = format!("{SPEC_DIR}/{name}.{extension}");
        let text = std::fs::read_to_string(directory.join(&path)).ok()?;
        Some((path, text))
    })
}

/// The components a guard ties to this one, in the specs or in the app, whichever way it points.
fn connected(
    component: &str,
    specs: &Specs,
    composition: Option<&CompositionDescriptor>,
) -> BTreeSet<String> {
    let mut machines = specs.machines();
    let mut guards = specs.guards().unwrap_or_default();
    if let Some(composition) = composition {
        machines.extend(composition.machines());
        guards.extend(composition.guards.iter().cloned());
    }
    let owner = |id: &str| {
        machines
            .iter()
            .find(|machine| machine.transitions.iter().any(|known| known == id))
            .map(|machine| machine.id.clone())
    };
    let mut found = BTreeSet::new();
    for guard in &guards {
        let on = match &guard.on {
            GuardOn::Component(id) => Some(id.clone()),
            GuardOn::Transition(id) => owner(id),
        };
        let named: Vec<String> = guard
            .alternatives
            .iter()
            .map(|way| way.component.clone())
            .chain(on)
            .collect();
        if named.iter().any(|name| name == component) {
            found.extend(named);
        }
    }
    // A component that an example of this one calls is one it works with too.
    for (spec, example) in specs.examples() {
        let called: Vec<String> = example.calls().filter_map(|(id, _)| owner(id)).collect();
        if spec == component || called.iter().any(|name| name == component) {
            found.extend(called);
        }
    }
    found.remove(component);
    found
}

fn policies(config: &VelocityConfig, transitions: &BTreeSet<String>) -> Vec<(String, String)> {
    crate::discovered_policies(&config.directory)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|path| {
            let text = std::fs::read_to_string(&path).ok()?;
            let policy = velocity_core::compile_policy_yaml(&text).ok()?.policy;
            let shown = path.strip_prefix(&config.directory).unwrap_or(&path);
            transitions
                .contains(&policy.transition)
                .then(|| (shown.display().to_string(), text))
        })
        .collect()
}

pub fn run(component: &str, args: &[String]) -> Result<i32, String> {
    if !is_name(component) {
        return Err(format!(
            "{component} is not a component's name: letters, digits and _"
        ));
    }
    let config = load_config(option(args, "config").unwrap_or(DEFAULT_CONFIG));
    let directory = &config.directory;
    // A spec that cannot be read is shown as it is; here it is only not understood.
    let specs = super::read(directory, None);
    let read = specs.as_ref().cloned().unwrap_or_default();
    let composition = config.composition();
    let app = composition.as_ref().ok();
    let built = app.and_then(|c| c.components.iter().find(|c| c.id == component));
    let sources = sources(directory);
    let mut out = format!("# {component}\n\n");

    match spec_file(directory, component) {
        Some((path, text)) => block(&mut out, &format!("Its spec: {path}"), "yaml", &text),
        None => out.push_str(&format!("There is no spec of {component} yet.\n\n")),
    }
    if let Err(error) = &specs {
        out.push_str(&format!("A spec could not be read: {error}\n\n"));
    }
    if component != APP
        && let Some((path, text)) = spec_file(directory, APP)
    {
        block(
            &mut out,
            &format!("Rules between components: {path}"),
            "yaml",
            &text,
        );
    }
    // For the rules between components, every component counts.
    let others: BTreeSet<String> = match component == APP {
        true => read
            .components
            .iter()
            .map(|spec| spec.name.clone())
            .chain(
                app.iter()
                    .flat_map(|c| c.components.iter().map(|c| c.id.clone())),
            )
            .collect(),
        false => connected(component, &read, app),
    };
    for name in &others {
        match spec_file(directory, name) {
            Some((path, text)) => block(
                &mut out,
                &format!("It works with {name}: {path}"),
                "yaml",
                &text,
            ),
            None => {
                let known = app.and_then(|c| c.components.iter().find(|c| c.id == *name));
                let text = known.map(|c| serde_json::json!(c).to_string());
                block(
                    &mut out,
                    &format!("It works with {name}, which has no spec. In the app"),
                    "json",
                    &text.unwrap_or_else(|| "not there".into()),
                );
            }
        }
    }
    match (&composition, built) {
        (Err(error), _) => out.push_str(&format!(
            "The app could not describe itself, so what it has now is not known: {}\n\n",
            error.lines().next().unwrap_or_default()
        )),
        (Ok(_), None) if component != APP => out.push_str(&format!(
            "{component} is not in the app's composition yet.\n\n"
        )),
        (Ok(c), _) => {
            if let Some(built) = built {
                let text = serde_json::json!(built).to_string();
                block(&mut out, "In the app now", "json", &text);
            }
            if component == APP && !c.guards.is_empty() {
                let text: Vec<String> = c.guards.iter().map(ToString::to_string).collect();
                block(&mut out, "Guards in the app now", "text", &text.join("\n"));
            }
        }
    }
    let transitions: BTreeSet<String> = built
        .into_iter()
        .flat_map(|built| built.transitions.iter().cloned())
        .chain(
            read.component(component)
                .into_iter()
                .flat_map(|spec: &ComponentSpec| {
                    spec.transitions.0.iter().map(|(id, _)| id.clone())
                }),
        )
        .collect();
    for (path, text) in policies(&config, &transitions) {
        block(&mut out, &format!("Its policy: {path}"), "yaml", &text);
    }
    let own = sources.iter().find(|(_, text)| declares(text, component));
    let wiring = sources
        .iter()
        .find(|(_, text)| squeezed(text).contains("velocity::composition]"));
    let root = sources
        .iter()
        .find(|(path, _)| path.ends_with("main.rs") || path.ends_with("lib.rs"));
    // With nothing of its own to go by, another component shows how one is written here.
    if own.is_none()
        && component != APP
        && let Some((path, text)) = sources
            .iter()
            .filter(|(_, text)| squeezed(text).contains("component(id=\""))
            .min_by_key(|(_, text)| text.len())
    {
        block(
            &mut out,
            &format!(
                "How a component is written here, from another one: {}",
                path.display()
            ),
            "rust",
            text,
        );
    }
    for (title, source) in [
        (
            "The crate's root",
            root.filter(|_| own.is_none() && component != APP),
        ),
        ("The composition", wiring),
        ("Its source", own),
    ] {
        if let Some((path, text)) = source {
            block(
                &mut out,
                &format!("{title}: {}", path.display()),
                "rust",
                text,
            );
        }
    }
    print!("{out}");
    Ok(0)
}
