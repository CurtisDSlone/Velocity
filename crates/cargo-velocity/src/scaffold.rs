//! The scaffolder. It creates files from the templates in `templates/` and does nothing else:
//! it never builds, runs or edits, and it refuses to write over a file that exists. Whatever
//! wiring is left is returned as next steps for the person or agent to do, and
//! `cargo velocity check` is what tells them whether they did it.
// file-kw: boilerplate generator bootstrap starter template new project add component

use crate::secure::scanners::deny_config;
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};

/// Where each app template file goes in a new project.
const APP: &[(&str, &str)] = &[
    // Not named Cargo.toml where it is kept: cargo reads every file of that name in a
    // repository it takes a dependency from, and reports this one as a broken package.
    (
        "Cargo.toml",
        include_str!("../templates/app/Cargo.toml.template"),
    ),
    ("build.rs", include_str!("../templates/app/build.rs")),
    ("clippy.toml", include_str!("../templates/app/clippy.toml")),
    (".gitignore", include_str!("../templates/app/gitignore")),
    (
        "Velocity.toml",
        include_str!("../templates/app/Velocity.toml"),
    ),
    ("README.md", include_str!("../templates/app/README.md")),
    ("src/main.rs", include_str!("../templates/app/src/main.rs")),
    (
        "src/composition.rs",
        include_str!("../templates/app/src/composition.rs"),
    ),
];
/// The licences a new project starts with. A workspace that has decided on its own keeps them:
/// cargo-deny reads the nearest file, and this one would be nearer.
const LICENCES: &[(&str, &str)] = &[("deny.toml", include_str!("../templates/app/deny.toml"))];
const COMPONENT_FILE: (&str, &str) = (
    "src/{{module}}.rs",
    include_str!("../templates/component/component.rs"),
);
const POLICY_FILE: (&str, &str) = (
    "velocity/policies/{{policy}}.yaml",
    include_str!("../templates/component/policy.yaml"),
);
/// What routes an agent to the skill: `AGENTS.md` for agents that read it, and a `CLAUDE.md`
/// that includes it. Written beside the skill, unless one of them is there already.
const ROUTERS: &[(&str, &str)] = &[
    ("AGENTS.md", include_str!("../templates/app/AGENTS.md")),
    ("CLAUDE.md", include_str!("../templates/app/CLAUDE.md")),
];

/// Where the skill goes in a project, and the file whose presence means it is already there.
pub const SKILL_DIR: &str = ".claude/skills/velocity";
const SKILL_PATH: &str = ".claude/skills/velocity/SKILL.md";

macro_rules! skill_file {
    ($path:literal) => {
        (
            $path,
            include_str!(concat!("../../../skills/velocity/", $path)),
        )
    };
}

/// The agent skill as it is in `skills/velocity/`: the entry file, the references it points
/// at, and the example programs. The examples' `Cargo.toml` and `build.rs` are left out, so the
/// copy in a project is read and never built. A test holds this list to the directory.
pub const SKILL: &[(&str, &str)] = &[
    skill_file!("SKILL.md"),
    skill_file!("references/report.md"),
    skill_file!("references/transitions.md"),
    skill_file!("references/bindings.md"),
    skill_file!("references/state.md"),
    skill_file!("references/testing.md"),
    skill_file!("references/refusals.md"),
    skill_file!("references/security.md"),
    skill_file!("references/specs.md"),
    skill_file!("examples/Velocity.toml"),
    skill_file!("examples/src/main.rs"),
    skill_file!("examples/src/composition.rs"),
    skill_file!("examples/src/mailer.rs"),
    skill_file!("examples/src/notes.rs"),
    skill_file!("examples/src/task.rs"),
    skill_file!("examples/velocity/policies/mail.send.yaml"),
    skill_file!("examples/velocity/policies/notes.load.yaml"),
    skill_file!("examples/velocity/policies/notes.save.yaml"),
    skill_file!("examples/velocity/policies/task.complete.yaml"),
    skill_file!("examples/velocity/policies/task.edit.yaml"),
    skill_file!("examples/velocity/policies/task.verify.yaml"),
    skill_file!("examples/velocity/specs/Mailer.yaml"),
    skill_file!("examples/velocity/specs/Task.yaml"),
    skill_file!("examples/velocity/specs/app.yaml"),
];

/// The skill's files as paths under a project's root.
pub fn skill_files() -> Vec<(String, String)> {
    SKILL
        .iter()
        .map(|(path, text)| (format!("{SKILL_DIR}/{path}"), (*text).to_owned()))
        .collect()
}

/// What a scaffolding command did and what is left to do by hand.
#[derive(Debug, Serialize)]
pub struct Created {
    pub created: Vec<String>,
    pub next: Vec<String>,
}

/// One governed action: a component with a port, a transition and the policy for it.
pub struct Action {
    pub component: String,
    pub port: String,
    pub transition: String,
    pub capability: String,
    pub policy: String,
    pub approval: Option<String>,
    /// How many calls a run may make. None writes no budget and no test of one.
    pub limit: Option<u64>,
}

impl Action {
    /// What `new` starts a project with.
    pub fn greeter() -> Self {
        Self {
            component: "Greeter".into(),
            port: "greeting.out".into(),
            transition: "greeting.send.v1".into(),
            capability: "greeting.send".into(),
            policy: "greeting.send".into(),
            approval: None,
            limit: Some(3),
        }
    }

    fn check(&self) -> Result<(), String> {
        let upper = |c: char| c.is_ascii_uppercase();
        let name = &self.component;
        if !name.starts_with(upper) || !name.chars().all(|c| c.is_ascii_alphanumeric()) {
            return Err(format!(
                "component name {name:?} must be letters and digits starting with a capital, such as Mailer"
            ));
        }
        for (what, id) in [
            ("port", &self.port),
            ("transition", &self.transition),
            ("capability", &self.capability),
            ("policy", &self.policy),
        ] {
            check_id(what, id)?;
        }
        if let Some(approval) = &self.approval {
            check_id("approval", approval)?;
        }
        Ok(())
    }

    fn values(&self) -> Vec<(&'static str, String)> {
        let approved = self
            .approval
            .as_ref()
            .map_or_else(String::new, |role| format!(".approved_by(\"{role}\")"));
        vec![
            ("Component", self.component.clone()),
            ("module", snake_case(&self.component)),
            ("Port", format!("{}Port", self.component)),
            ("port", self.port.clone()),
            ("transition", self.transition.clone()),
            ("method", method_name(&self.transition)),
            ("policy", self.policy.clone()),
            ("capability", self.capability.clone()),
            ("approvals", self.approval.clone().unwrap_or_default()),
            ("approved", approved),
            ("CONST", method_name(&self.transition).to_ascii_uppercase()),
            ("limit", self.limit.unwrap_or_default().to_string()),
            ("over", (self.limit.unwrap_or_default() + 1).to_string()),
        ]
    }

    /// Whether the policy and the capability are written out. They are left to default when
    /// both are the transition's ID without its version.
    fn named(&self) -> bool {
        let default = default_policy(&self.transition);
        self.policy != default || self.capability != default
    }

    /// Renders templates for this action, keeping only the parts that apply to it: an
    /// approval when there is one, a budget when there is a limit, and names where they differ
    /// from their defaults.
    fn files(&self, templates: &[(&str, &str)]) -> Result<Vec<(String, String)>, String> {
        let keep = [
            ("approval", self.approval.is_some()),
            ("budget", self.limit.is_some()),
            ("named", self.named()),
            ("unnamed", !self.named()),
        ];
        Ok(rendered(templates, &self.values())?
            .into_iter()
            .map(|(path, text)| (path, sections(&text, &keep)))
            .collect())
    }
}

/// Drops each marker line (`velocity:if <name>`, `velocity:end <name>`), and everything between
/// a pair whose name is not kept.
fn sections(text: &str, keep: &[(&str, bool)]) -> String {
    let mut out = String::new();
    let mut dropping: Option<&str> = None;
    for line in text.split_inclusive('\n') {
        let marker = |word: &str| {
            line.split_once(word)
                .map(|(_, name)| name.trim())
                .and_then(|name| keep.iter().find(|(kept, _)| *kept == name))
        };
        if let Some((name, kept)) = marker("velocity:if ") {
            if !kept && dropping.is_none() {
                dropping = Some(name);
            }
        } else if let Some((name, _)) = marker("velocity:end ") {
            if dropping == Some(name) {
                dropping = None;
            }
        } else if dropping.is_none() {
            out.push_str(line);
        }
    }
    out
}

impl Action {
    fn snippet(&self) -> String {
        let method = method_name(&self.transition);
        let names = match self.named() {
            true => format!(
                ", policy = \"{}\", capability = \"{}\"",
                self.policy, self.capability
            ),
            false => String::new(),
        };
        format!(
            "#[transition(id = \"{}\", port = \"{}\"{names})]\npub fn {method}(&self, input: String) -> Result<String, String> {{\n    todo!(\"call the port bound to {}\")\n}}",
            self.transition, self.port, self.port
        )
    }
}

/// IDs become file names and Rust string literals, so they are kept to a plain alphabet.
fn check_id(what: &str, id: &str) -> Result<(), String> {
    let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || "._-".contains(c);
    if id.starts_with(|c: char| c.is_ascii_lowercase()) && id.chars().all(plain) {
        Ok(())
    } else {
        Err(format!(
            "{what} {id:?} must be lower-case letters, digits, '.', '_' or '-', starting with a letter"
        ))
    }
}

/// The policy ID for a transition when none is given: the transition without its version.
pub fn default_policy(transition: &str) -> String {
    match transition.rsplit_once('.') {
        Some((rest, last)) if is_version(last) => rest.to_owned(),
        _ => transition.to_owned(),
    }
}

fn is_version(word: &str) -> bool {
    word.strip_prefix('v')
        .is_some_and(|rest| !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()))
}

/// The method name for a transition ID: its words joined with `_`, without the version.
pub fn method_name(transition: &str) -> String {
    let mut words: Vec<&str> = transition.split(['.', '-']).collect();
    if words.len() > 1 && words.last().is_some_and(|word| is_version(word)) {
        words.pop();
    }
    words.join("_")
}

fn snake_case(name: &str) -> String {
    let mut out = String::new();
    for (index, c) in name.chars().enumerate() {
        if c.is_ascii_uppercase() && index > 0 {
            out.push('_');
        }
        out.push(c.to_ascii_lowercase());
    }
    out
}

/// Replaces each `{{key}}`. A placeholder left over is a mistake in a template, not in the
/// caller's input, so it is an error and nothing is written.
fn render(template: &str, values: &[(&'static str, String)]) -> Result<String, String> {
    let mut text = template.to_owned();
    for (key, value) in values {
        text = text.replace(&format!("{{{{{key}}}}}"), value);
    }
    match text
        .find("{{")
        .and_then(|at| text[at..].find("}}").map(|end| &text[at..at + end + 2]))
    {
        Some(left) => Err(format!("template placeholder {left} has no value")),
        None => Ok(text),
    }
}

/// Writes every file, or none: if any of them exists already, nothing is written.
fn write_all(root: &Path, files: &[(String, String)]) -> Result<Vec<String>, String> {
    let paths: Vec<PathBuf> = files.iter().map(|(path, _)| root.join(path)).collect();
    if let Some(taken) = paths.iter().find(|path| path.exists()) {
        return Err(format!(
            "{} already exists; nothing was written",
            taken.display()
        ));
    }
    for (path, (_, content)) in paths.iter().zip(files) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        fs::write(path, content).map_err(|error| format!("{}: {error}", path.display()))?;
    }
    Ok(paths
        .iter()
        .map(|path| path.display().to_string())
        .collect())
}

fn rendered(
    files: &[(&str, &str)],
    values: &[(&'static str, String)],
) -> Result<Vec<(String, String)>, String> {
    files
        .iter()
        .map(|(path, template)| Ok((render(path, values)?, render(template, values)?)))
        .collect()
}

/// What `add component` puts at the top of the file it creates.
const UNUSED: &str = "
// Nothing outside this file's tests uses the component yet, and a binary's build reports that
// as dead code. Remove this line once something calls it.
#![allow(dead_code)]
";

/// Generated lines depend on the names given, so only rustfmt can lay them out.
const FORMAT: &str = "cargo fmt (names change line lengths, so generated files may need it)";

/// Where a new project gets the `velocity` crate from.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Source {
    /// A directory on this machine.
    Path(String),
    /// A git repository, at a tag when one is named.
    Git { url: String, tag: Option<String> },
}

impl Source {
    /// What `--velocity=<value>` names: a git URL when it looks like one, else a path.
    pub fn named(value: &str, tag: Option<&str>) -> Self {
        let remote = value.contains("://") || value.starts_with("git@");
        match remote {
            true => Self::Git {
                url: value.to_owned(),
                tag: tag.map(str::to_owned),
            },
            false => Self::Path(value.to_owned()),
        }
    }

    /// The dependency as `Cargo.toml` spells it.
    fn written(&self) -> String {
        // A TOML basic string: the two characters that would end or bend it are escaped.
        let quoted =
            |text: &str| format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""));
        match self {
            Self::Path(path) => format!("{{ path = {} }}", quoted(path)),
            Self::Git { url, tag: None } => format!("{{ git = {} }}", quoted(url)),
            Self::Git {
                url,
                tag: Some(tag),
            } => format!("{{ git = {}, tag = {} }}", quoted(url), quoted(tag)),
        }
    }
}

/// The `velocity` crate of the workspace a new project is created inside, when that workspace
/// is a checkout of Velocity itself.
pub fn velocity_beside(parent: &Path) -> Option<String> {
    let found = workspace_above(parent)?.join("crates/velocity");
    found
        .join("Cargo.toml")
        .exists()
        .then(|| found.display().to_string())
}

// kw: bootstrap boilerplate create project init
/// Creates `<parent>/<name>/`: a project that builds, passes its tests and passes
/// `cargo velocity check` as generated. Inside a cargo workspace with no agent skill it also
/// writes that, once, at the workspace's root.
pub fn new_app(parent: &Path, name: &str, velocity: &Source) -> Result<Created, String> {
    let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-';
    if !name.starts_with(|c: char| c.is_ascii_lowercase()) || !name.chars().all(plain) {
        return Err(format!(
            "project name {name:?} must be lower-case letters, digits, '_' or '-', starting with a letter"
        ));
    }
    let action = Action::greeter();
    let mut values = action.values();
    let root = parent.join(name);
    // Inside a cargo workspace the project has to be listed as a member, and paths should not
    // tie the workspace to this machine.
    let workspace = workspace_above(parent);
    let mut velocity = velocity.clone();
    if let (Some(workspace), Source::Path(path)) = (&workspace, &mut velocity) {
        let here = fs::canonicalize(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        if Path::new(path).starts_with(workspace) {
            *path = relative(&here.join(name), Path::new(path));
        }
    }
    values.push(("name", name.to_owned()));
    values.push(("velocity", velocity.written()));
    let mut files = rendered(APP, &values)?;
    if workspace.is_none() || deny_config(parent).is_none() {
        files.extend(rendered(LICENCES, &values)?);
    }
    files.extend(action.files(&[COMPONENT_FILE, POLICY_FILE])?);
    if root.exists() {
        return Err(format!(
            "{} already exists; nothing was written",
            root.display()
        ));
    }
    // The skill is prose with its own braces, so it is copied as it is. A workspace has one
    // copy at its root, which every project in it shares.
    let keep = [
        ("alone", workspace.is_none()),
        ("workspace", workspace.is_some()),
    ];
    let mut shared = Vec::new();
    let mut route = None;
    match &workspace {
        None => {
            files.extend(rendered(ROUTERS, &values)?);
            files.extend(skill_files());
        }
        Some(at) if at.join(SKILL_PATH).exists() => {}
        Some(at) if at.join("skills/velocity/SKILL.md").exists() => {}
        Some(at) => {
            shared = skill_files();
            match ROUTERS.iter().find(|(path, _)| at.join(path).exists()) {
                Some((path, _)) => {
                    route = Some(format!(
                        "point {} at {SKILL_PATH}, so an agent reads it first",
                        at.join(path).display()
                    ));
                }
                None => {
                    let name = at.file_name().unwrap_or_default().to_string_lossy();
                    shared.extend(rendered(ROUTERS, &[("name", name.into_owned())])?);
                }
            }
        }
    }
    for (_, text) in files.iter_mut().chain(&mut shared) {
        if text.contains("velocity:if ") {
            *text = sections(text, &keep);
        }
    }
    let mut created = match &workspace {
        Some(workspace) => write_all(workspace, &shared)?,
        None => Vec::new(),
    };
    created.extend(write_all(&root, &files)?);
    let mut next = match &workspace {
        Some(workspace) => {
            let here = fs::canonicalize(&root).map_err(|e| format!("{}: {e}", root.display()))?;
            let member = relative(workspace, &here);
            vec![
                format!(
                    "add \"{member}\" to `members` in {}",
                    workspace.join("Cargo.toml").display()
                ),
                format!(
                    "cargo velocity check --config={member}/Velocity.toml (from the workspace root)"
                ),
            ]
        }
        None => vec![
            format!("cd {}", root.display()),
            FORMAT.into(),
            "cargo velocity check".into(),
        ],
    };
    next.extend(route);
    Ok(Created { created, next })
}

/// The nearest directory at or above `start` whose `Cargo.toml` declares a workspace.
pub fn workspace_above(start: &Path) -> Option<PathBuf> {
    let start = fs::canonicalize(start).ok()?;
    start.ancestors().find_map(|directory| {
        let manifest = fs::read_to_string(directory.join("Cargo.toml")).ok()?;
        manifest
            .lines()
            .any(|line| line.trim() == "[workspace]")
            .then(|| directory.to_owned())
    })
}

/// The path from directory `from` to `to`, both absolute, written with `/`.
fn relative(from: &Path, to: &Path) -> String {
    let shared = from
        .components()
        .zip(to.components())
        .take_while(|(a, b)| a == b)
        .count();
    let up = from.components().skip(shared).map(|_| "..".to_owned());
    let down = to
        .components()
        .skip(shared)
        .map(|part| part.as_os_str().to_string_lossy().into_owned());
    let parts: Vec<String> = up.chain(down).collect();
    if parts.is_empty() {
        ".".into()
    } else {
        parts.join("/")
    }
}

/// Creates a component file and its policy in an existing project.
pub fn add_component(root: &Path, action: &Action) -> Result<Created, String> {
    action.check()?;
    in_project(root)?;
    let mut files = action.files(&[COMPONENT_FILE, POLICY_FILE])?;
    // Until something calls the new component, a binary's build reports it as dead code and
    // the project's lint check fails. The file says so itself, after its first doc line.
    let (doc, rest) = files[0].1.split_once('\n').unwrap_or_default();
    files[0].1 = format!("{doc}\n{UNUSED}{rest}");
    let module = snake_case(&action.component);
    Ok(Created {
        created: write_all(root, &files)?,
        next: vec![
            format!("add `mod {module};` beside the other `mod` lines in src/main.rs"),
            format!(
                "add `.with::<crate::{module}::{component}<crate::{module}::Fake{component}Port>>()` to the chain in `composition()` in src/composition.rs",
                component = action.component
            ),
            format!(
                "replace `{}Port::call` and the fake's answer in src/{module}.rs with the real capability",
                action.component
            ),
            FORMAT.into(),
            "cargo velocity check".into(),
            format!(
                "when something outside its tests calls it, remove `#![allow(dead_code)]` from src/{module}.rs"
            ),
        ],
    })
}

/// Creates the policy for a new transition on a component that already exists, and returns
/// the method to paste into that component.
pub fn add_transition(root: &Path, action: &Action) -> Result<Created, String> {
    action.check()?;
    in_project(root)?;
    let files = action.files(&[POLICY_FILE])?;
    let method = method_name(&action.transition);
    let snippet = action.snippet();
    Ok(Created {
        created: write_all(root, &files)?,
        next: vec![
            format!(
                "paste this method into the `#[component] impl` block of the component that calls port {}, and give it the real parameters and body. In a stateful component add `from = [..], to = ..`:\n{snippet}",
                action.port
            ),
            format!("add a test that calls `{method}` through a monitor"),
            "cargo velocity check".into(),
        ],
    })
}

fn in_project(root: &Path) -> Result<(), String> {
    if root.join("Velocity.toml").exists() {
        Ok(())
    } else {
        Err(format!(
            "{} has no Velocity.toml; run this in a Velocity project or pass --dir=<project>",
            root.display()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("velocity-scaffold-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("create");
        root
    }

    fn mailer() -> Action {
        Action {
            component: "MailSender".into(),
            port: "mail.out".into(),
            transition: "mail.send.v1".into(),
            capability: "mail.send".into(),
            policy: default_policy("mail.send.v1"),
            approval: Some("editor".into()),
            limit: Some(4),
        }
    }

    #[test]
    fn names_are_derived_from_the_transition_and_the_component() {
        assert_eq!(method_name("agent.shell.run.v1"), "agent_shell_run");
        assert_eq!(method_name("release-sign.v12"), "release_sign");
        assert_eq!(method_name("v1"), "v1");
        assert_eq!(default_policy("mail.send.v1"), "mail.send");
        assert_eq!(default_policy("mail.send"), "mail.send");
        assert_eq!(snake_case("MailSender"), "mail_sender");
    }

    #[test]
    fn a_new_project_has_every_file_with_no_placeholder_left() {
        let parent = scratch("new");
        let velocity = Source::Path("/src/velocity".into());
        let made = new_app(&parent, "demo-app", &velocity).expect("scaffold");
        assert_eq!(
            made.created.len(),
            APP.len() + LICENCES.len() + 2 + ROUTERS.len() + SKILL.len()
        );
        let root = parent.join("demo-app");
        for file in [
            "Cargo.toml",
            "build.rs",
            "deny.toml",
            ".gitignore",
            "Velocity.toml",
            "src/main.rs",
            "src/composition.rs",
            "src/greeter.rs",
            "velocity/policies/greeting.send.yaml",
            SKILL_PATH,
        ] {
            let text = fs::read_to_string(root.join(file)).expect(file);
            assert!(file == SKILL_PATH || !text.contains("{{"), "{file}");
        }
        for (file, text) in skill_files() {
            assert_eq!(fs::read_to_string(root.join(&file)).expect(&file), text);
        }
        // The routers name the project and point only at files the skill holds.
        let agents = fs::read_to_string(root.join("AGENTS.md")).expect("AGENTS.md");
        assert!(agents.starts_with("# demo-app\n"), "{agents}");
        for link in agents.split("](").skip(1) {
            let target = link.split(')').next().expect("target");
            assert!(root.join(target).is_file(), "AGENTS.md links to {target}");
        }
        assert_eq!(
            fs::read_to_string(root.join("CLAUDE.md")).expect("CLAUDE.md"),
            "@AGENTS.md\n"
        );
        let manifest = fs::read_to_string(root.join("Cargo.toml")).expect("manifest");
        assert!(manifest.contains("name = \"demo-app\""), "{manifest}");
        assert!(
            manifest.contains("velocity = { path = \"/src/velocity\" }"),
            "{manifest}"
        );
        let policy =
            fs::read_to_string(root.join("velocity/policies/greeting.send.yaml")).expect("policy");
        let compiled = velocity_core::compile_policy_yaml(&policy).expect("policy compiles");
        assert_eq!(compiled.policy.required_approval, None);

        assert!(new_app(&parent, "demo-app", &velocity).is_err());
        assert!(new_app(&parent, "Bad Name", &velocity).is_err());
        fs::remove_dir_all(&parent).expect("clean up");
    }

    #[test]
    fn no_template_is_a_manifest_cargo_would_find() {
        fn manifests(directory: &Path, found: &mut Vec<PathBuf>) {
            for entry in fs::read_dir(directory).expect("read").flatten() {
                let path = entry.path();
                if path.is_dir() {
                    manifests(&path, found);
                } else if path.file_name().is_some_and(|name| name == "Cargo.toml") {
                    found.push(path);
                }
            }
        }
        let mut found = Vec::new();
        let templates = Path::new(env!("CARGO_MANIFEST_DIR")).join("templates");
        manifests(&templates, &mut found);
        assert_eq!(found, Vec::<PathBuf>::new());
    }

    #[test]
    fn a_new_app_can_take_velocity_from_a_git_repository() {
        let url = "https://example.test/velocity.git";
        assert_eq!(
            Source::named(url, Some("v0.1.0")),
            Source::Git {
                url: url.into(),
                tag: Some("v0.1.0".into())
            }
        );
        assert_eq!(
            Source::named("git@example.test:velocity.git", None).written(),
            "{ git = \"git@example.test:velocity.git\" }"
        );
        assert_eq!(
            Source::named("../velocity", Some("ignored")),
            Source::Path("../velocity".into())
        );

        let parent = scratch("git");
        let made = new_app(&parent, "demo", &Source::named(url, Some("v0.1.0")));
        made.expect("scaffold");
        let manifest = fs::read_to_string(parent.join("demo/Cargo.toml")).expect("manifest");
        assert!(
            manifest.contains(
                "velocity = { git = \"https://example.test/velocity.git\", tag = \"v0.1.0\" }"
            ),
            "{manifest}"
        );
        // The manifest is still TOML with a quote or a backslash in the value.
        let odd = Source::Path("C:\\src\\a \"b\"".into()).written();
        let parsed: toml::Value = toml::from_str(&format!("velocity = {odd}")).expect("toml");
        assert_eq!(
            parsed["velocity"]["path"].as_str(),
            Some("C:\\src\\a \"b\"")
        );
        fs::remove_dir_all(&parent).expect("clean up");
    }

    #[test]
    fn a_new_app_inside_a_workspace_names_its_package_and_uses_relative_paths() {
        let workspace = fs::canonicalize(scratch("workspace")).expect("canonical");
        fs::write(workspace.join("Cargo.toml"), "[workspace]\nmembers = []\n").expect("write");
        fs::create_dir_all(workspace.join("crates/velocity")).expect("create");
        fs::create_dir_all(workspace.join("examples")).expect("create");
        fs::create_dir_all(workspace.join(".claude/skills/velocity")).expect("create");
        fs::write(workspace.join(SKILL_PATH), "").expect("write");
        fs::write(workspace.join("crates/velocity/Cargo.toml"), "").expect("write");
        let examples = workspace.join("examples");
        // A checkout of Velocity is found from inside it, and nowhere else.
        let beside = velocity_beside(&examples).expect("found");
        assert_eq!(Path::new(&beside), workspace.join("crates/velocity"));
        assert_eq!(velocity_beside(&std::env::temp_dir()), None);

        let made = new_app(&examples, "demo", &Source::Path(beside)).expect("new");
        let root = workspace.join("examples/demo");
        let config = fs::read_to_string(root.join("Velocity.toml")).expect("config");
        assert!(
            config.contains("[composition]\npackage = \"demo\""),
            "{config}"
        );
        let manifest = fs::read_to_string(root.join("Cargo.toml")).expect("manifest");
        assert!(manifest.contains("../../crates/velocity"), "{manifest}");
        assert!(!root.join(SKILL_PATH).exists());
        assert!(!root.join("AGENTS.md").exists() && !root.join("CLAUDE.md").exists());
        assert!(
            made.next[0].contains("add \"examples/demo\" to `members`"),
            "{:?}",
            made.next
        );
        fs::remove_dir_all(&workspace).expect("clean up");
    }

    #[test]
    fn a_workspace_gets_one_copy_of_the_skill_at_its_root() {
        let source = Source::Path("/velocity".into());
        let workspace = fs::canonicalize(scratch("one-skill")).expect("canonical");
        fs::write(workspace.join("Cargo.toml"), "[workspace]\nmembers = []\n").expect("write");
        let first = new_app(&workspace, "first", &source).expect("new");
        let second = new_app(&workspace, "second", &source).expect("new");
        for file in [SKILL_PATH, "AGENTS.md", "CLAUDE.md"] {
            let path = workspace.join(file).display().to_string();
            assert!(first.created.contains(&path), "{file}");
            for project in ["first", "second"] {
                assert!(!workspace.join(project).join(file).exists(), "{file}");
            }
        }
        assert!(second.created.iter().all(|path| path.contains("/second/")));

        // What it says is true of a workspace, and every file it links to is there.
        let agents = fs::read_to_string(workspace.join("AGENTS.md")).expect("routes");
        assert!(agents.contains("--config=<application>/Velocity.toml"));
        assert!(!agents.contains("velocity:"), "{agents}");
        for link in agents.split("](").skip(1) {
            let target = link.split(')').next().unwrap();
            assert!(workspace.join(target).exists(), "{target}");
        }
        let readme = fs::read_to_string(workspace.join("first/README.md")).expect("read");
        assert!(!readme.contains("AGENTS.md") && !readme.contains("velocity:if"));
        fs::remove_dir_all(&workspace).expect("clean up");

        // A workspace with its own AGENTS.md keeps it, and is told what to add.
        fs::create_dir_all(&workspace).expect("create");
        fs::write(workspace.join("Cargo.toml"), "[workspace]\nmembers = []\n").expect("write");
        fs::write(workspace.join("AGENTS.md"), "ours").expect("write");
        let made = new_app(&workspace, "first", &source).expect("new");
        assert_eq!(
            fs::read_to_string(workspace.join("AGENTS.md")).unwrap(),
            "ours"
        );
        assert!(!workspace.join("CLAUDE.md").exists());
        let last = made.next.last().unwrap();
        assert!(
            last.starts_with("point ") && last.contains(SKILL_PATH),
            "{last}"
        );
        fs::remove_dir_all(&workspace).expect("clean up");

        // On its own, a project has all three and no word of a workspace.
        let parent = scratch("own-skill");
        new_app(&parent, "alone", &source).expect("new");
        let root = parent.join("alone");
        let agents = fs::read_to_string(root.join("AGENTS.md")).expect("routes");
        assert!(!agents.contains("velocity:") && !agents.contains("<application>"));
        let readme = fs::read_to_string(root.join("README.md")).expect("read");
        assert!(readme.contains("AGENTS.md") && !readme.contains("velocity:if"));
        assert!(root.join(SKILL_PATH).exists());
        fs::remove_dir_all(&parent).expect("clean up");
    }

    #[test]
    fn a_new_app_starts_with_licences_unless_its_workspace_has_decided_on_some() {
        let source = Source::Path("/velocity".into());
        let parent = fs::canonicalize(scratch("licences")).expect("canonical");
        new_app(&parent, "alone", &source).expect("new");
        let file = fs::read_to_string(parent.join("alone/deny.toml")).expect("licences");
        let file: toml::Value = toml::from_str(&file).expect("toml");
        let allowed = file["licenses"]["allow"].as_array().expect("a list");
        assert_eq!(allowed.len(), 4, "a longer list is a person's decision");
        // The project's own crate has no licence yet. It is left out only while it is private.
        assert_eq!(file["licenses"]["private"]["ignore"].as_bool(), Some(true));
        let manifest = fs::read_to_string(parent.join("alone/Cargo.toml")).expect("manifest");
        let manifest: toml::Value = toml::from_str(&manifest).expect("toml");
        assert_eq!(manifest["package"]["publish"].as_bool(), Some(false));

        fs::write(parent.join("Cargo.toml"), "[workspace]\nmembers = []\n").expect("write");
        new_app(&parent, "undecided", &source).expect("new");
        assert!(parent.join("undecided/deny.toml").exists());
        fs::write(parent.join("deny.toml"), "").expect("write");
        new_app(&parent, "member", &source).expect("new");
        assert!(!parent.join("member/deny.toml").exists());
        fs::remove_dir_all(&parent).expect("clean up");
    }

    #[test]
    fn adding_creates_files_and_never_writes_over_one() {
        let root = scratch("add");
        assert!(
            add_component(&root, &mailer()).is_err(),
            "not a project yet"
        );
        fs::write(root.join("Velocity.toml"), "").expect("write");

        let made = add_component(&root, &mailer()).expect("add");
        assert_eq!(made.created.len(), 2);
        assert!(made.next[0].contains("mod mail_sender;"), "{:?}", made.next);
        let source = fs::read_to_string(root.join("src/mail_sender.rs")).expect("component");
        assert!(source.contains("pub struct MailSender<P>"));
        assert!(source.contains(".approved_by(\"editor\")"));
        assert!(source.contains("for call in 1..=5"));
        let policy =
            fs::read_to_string(root.join("velocity/policies/mail.send.yaml")).expect("policy");
        let compiled = velocity_core::compile_policy_yaml(&policy).expect("policy compiles");
        assert_eq!(compiled.policy.required_approval.as_deref(), Some("editor"));
        assert_eq!(compiled.policy.request_limit, Some(4));

        // A second run finds the component file and leaves both files as they are.
        fs::write(root.join("src/mail_sender.rs"), "edited").expect("edit");
        assert!(add_component(&root, &mailer()).is_err());
        assert_eq!(
            fs::read_to_string(root.join("src/mail_sender.rs")).expect("read"),
            "edited"
        );

        let mut second = mailer();
        second.transition = "mail.recall.v1".into();
        second.policy = default_policy(&second.transition);
        let made = add_transition(&root, &second).expect("add transition");
        assert_eq!(made.created.len(), 1);
        assert!(
            made.next[0].contains("pub fn mail_recall("),
            "{:?}",
            made.next
        );

        let mut bad = mailer();
        bad.port = "Mail Out".into();
        assert!(add_component(&root, &bad).is_err());
        fs::remove_dir_all(&root).expect("clean up");
    }
    /// Every file under `skills/velocity/`, as a path from there, except what is never copied.
    fn skill_on_disk(directory: &Path, prefix: &str, found: &mut Vec<String>) {
        for entry in fs::read_dir(directory).expect("read") {
            let entry = entry.expect("entry");
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = format!("{prefix}{name}");
            if entry.file_type().expect("type").is_dir() {
                if !matches!(name.as_str(), ".velocity-store" | "target") {
                    skill_on_disk(&entry.path(), &format!("{path}/"), found);
                }
            } else if !matches!(path.as_str(), "examples/Cargo.toml" | "examples/build.rs") {
                found.push(path);
            }
        }
    }

    #[test]
    fn the_skill_copied_into_a_project_is_the_whole_directory() {
        let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../skills/velocity");
        let mut on_disk = Vec::new();
        skill_on_disk(&directory, "", &mut on_disk);
        on_disk.sort();
        let mut listed: Vec<String> = SKILL.iter().map(|(path, _)| (*path).to_owned()).collect();
        listed.sort();
        assert_eq!(listed, on_disk, "add the file to SKILL in scaffold.rs");
    }

    #[test]
    fn the_skill_names_this_release_and_every_file_it_links_to_is_there() {
        let entry = SKILL[0].1;
        assert_eq!(SKILL[0].0, "SKILL.md");
        // The version, and the install line a project's agent is told to run.
        let version = env!("CARGO_PKG_VERSION");
        assert!(entry.contains(&format!("matches Velocity `{version}`")));
        assert!(entry.contains(&format!(
            "--git {} --tag v{version} cargo-velocity",
            env!("CARGO_PKG_REPOSITORY")
        )));

        let names: Vec<&str> = SKILL.iter().map(|(path, _)| *path).collect();
        for (file, text) in SKILL.iter().filter(|(path, _)| path.ends_with(".md")) {
            let folder = Path::new(file).parent().expect("parent");
            for link in text.split("](").skip(1) {
                let target = link.split([')', '#']).next().expect("target");
                if target.is_empty() || target.contains("://") {
                    continue;
                }
                // Resolve `..` by hand: these are names, not files on this machine.
                let joined = folder.join(target);
                let mut parts: Vec<&str> = Vec::new();
                for part in joined.iter().filter_map(|part| part.to_str()) {
                    match part {
                        ".." => drop(parts.pop()),
                        "." => {}
                        part => parts.push(part),
                    }
                }
                let resolved = parts.join("/");
                assert!(
                    names.contains(&resolved.as_str()),
                    "{file} links to {target}, which the skill does not hold"
                );
            }
        }
    }

    #[test]
    fn nothing_is_invented_for_an_action_with_no_approval_and_no_limit() {
        let root = scratch("plain");
        fs::write(root.join("Velocity.toml"), "").expect("write");
        let action = Action {
            approval: None,
            limit: None,
            policy: "mail.send".into(),
            capability: "mail.send".into(),
            ..mailer()
        };
        add_component(&root, &action).expect("add");
        // The policy is the short form: no approval, no budget, names left to default.
        let policy = fs::read_to_string(root.join("velocity/policies/mail.send.yaml")).expect("p");
        assert_eq!(
            policy,
            "version: v1\npolicies:\n  - transition: mail.send.v1\n"
        );
        let compiled = velocity_core::compile_policy_yaml(&policy).expect("compiles");
        assert_eq!(compiled.policy.required_approval, None);
        assert_eq!(compiled.policy.request_limit, None);
        let source = fs::read_to_string(root.join("src/mail_sender.rs")).expect("source");
        assert!(source.contains("#[transition(id = MAIL_SEND, port = PORT)]"));
        assert!(
            !source.contains("budget_is_spent") && !source.contains("velocity:if"),
            "{source}"
        );
        fs::remove_dir_all(&root).expect("clean up");
    }
}
