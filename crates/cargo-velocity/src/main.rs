// file-kw: cli entry point check verify approve config cache reuse report

use serde::{Deserialize, Serialize};
mod approval;
mod built;
mod checkpoint;
mod cli;
mod contracts;
mod crates;
mod diagnostics;
mod effects;
mod exploration;
mod history;
mod metrics;
mod modules;
mod needs;
mod outside;
mod parsed;
mod planning;
mod query;
mod reads;
mod report;
mod rules;
mod scaffold;
mod secure;
mod spec;

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::Command;
use velocity_core::{
    BindingDescriptor, BindingMode, COMPOSITION_OUT_VAR, ComponentDescriptor,
    CompositionDescriptor, DispatchMode, Lifecycle, PortDescriptor, TRACE_DIR_VAR, ThreadSafety,
    VerificationGraph, compile_policy_yaml,
};
use velocity_store::{Object, ObjectId, ObjectKind, Store};

const DEFAULT_CONFIG: &str = "Velocity.toml";

fn main() {
    let mut args = env::args().skip(1).peekable();
    // Invoked as `cargo velocity ...`, cargo passes the subcommand name first.
    if args.peek().map(String::as_str) == Some("velocity") {
        args.next();
    }
    let Some(command) = args.next() else { usage() };
    // Cargo starts this in place of a test binary, when the check asked it to.
    if command == built::RECORD {
        built::record(args)
    }
    let mut args = {
        // The whole command line is checked before anything is read, opened or created.
        let rest: Vec<String> = args.collect();
        let Some(shape) = cli::shape(&command) else {
            eprintln!("cargo-velocity: unknown command {command}");
            usage()
        };
        let store = rest.first().filter(|_| shape.store != cli::StoreUse::None);
        let checked = cli::validate(&shape, &rest).and_then(|()| match store {
            Some(dir)
                if shape.store == cli::StoreUse::Existing && !cli::is_store(Path::new(dir)) =>
            {
                Err(format!(
                    "there is no store at {dir}, and {command} does not create one"
                ))
            }
            _ => Ok(()),
        });
        if let Err(error) = checked {
            eprintln!("cargo-velocity: {error}\nusage: {}", shape.usage);
            if rest.iter().any(|arg| arg == "--json") {
                // Whoever reads the report reads standard output, and must not find it empty.
                println!("{}", stopped(&error));
            }
            std::process::exit(2);
        }
        rest.into_iter().peekable()
    };
    if matches!(command.as_str(), "--version" | "-V") {
        println!("cargo-velocity {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if matches!(
        command.as_str(),
        "explore" | "counterexample" | "invariants"
    ) {
        std::process::exit(
            exploration::run(&command, &args.collect::<Vec<_>>()).unwrap_or_else(|e| die(e)),
        );
    }
    if command == "modules" {
        print_modules(&args.collect::<Vec<_>>()).unwrap_or_else(|e| die(e));
        return;
    }
    if command == "find" {
        let rest = args.collect::<Vec<_>>();
        REPORT_ERRORS_AS_JSON.store(
            rest.iter().any(|arg| arg == "--json"),
            std::sync::atomic::Ordering::Relaxed,
        );
        std::process::exit(velocity_find::run(&rest).unwrap_or_else(|error| die(error)));
    }
    if command == "plan" {
        let rest = args.collect::<Vec<_>>();
        REPORT_ERRORS_AS_JSON.store(
            rest.iter().any(|arg| arg == "--json"),
            std::sync::atomic::Ordering::Relaxed,
        );
        planning::run(&rest).unwrap_or_else(|error| die(error));
        return;
    }
    if matches!(command.as_str(), "describe" | "impact" | "dependencies") {
        let rest = args.collect::<Vec<_>>();
        REPORT_ERRORS_AS_JSON.store(
            rest.iter().any(|a| a == "--json"),
            std::sync::atomic::Ordering::Relaxed,
        );
        query::run(&command, &rest).unwrap_or_else(|e| die(e));
        return;
    }
    if command == "spec" {
        let rest = args.collect::<Vec<_>>();
        REPORT_ERRORS_AS_JSON.store(
            rest.iter().any(|a| a == "--json"),
            std::sync::atomic::Ordering::Relaxed,
        );
        std::process::exit(spec::run(&rest).unwrap_or_else(|e| die(e)));
    }
    if command == "graph" {
        contracts::graph(&args.collect::<Vec<_>>()).unwrap_or_else(|e| die(e));
        return;
    }
    if command == "init" {
        let path = args.next().unwrap_or_else(|| DEFAULT_CONFIG.into());
        write_new(Path::new(&path), TEMPLATE).unwrap_or_else(|error| die(error));
        println!("created {path}");
        return;
    }
    if command == "check" || command == "checkpoint" {
        check(args.collect(), command == "checkpoint", None);
    }
    if command == "secure" {
        secure::command(&args.collect::<Vec<_>>());
    }
    if command == "new" || command == "add" {
        let rest: Vec<String> = args.collect();
        let made = scaffolded(&command, &rest).unwrap_or_else(|error| die(error));
        if rest.iter().any(|arg| arg == "--json") {
            println!(
                "{}",
                serde_json::to_string_pretty(&made).unwrap_or_else(|error| die(error))
            );
        } else {
            for path in &made.created {
                println!("created {path}");
            }
            for step in &made.next {
                println!("next: {step}");
            }
        }
        return;
    }
    if command == "skill" {
        let root = args.next().unwrap_or_else(|| ".".into());
        // Checked first, so a project that has part of the skill gets nothing written over.
        let files = scaffold::skill_files();
        if let Some((held, _)) = files
            .iter()
            .find(|(path, _)| Path::new(&root).join(path).exists())
        {
            die(format!(
                "{} already exists; nothing was written",
                Path::new(&root).join(held).display()
            ));
        }
        for (file, text) in &files {
            let path = Path::new(&root).join(file);
            write_new(&path, text).unwrap_or_else(|error| die(error));
            println!("created {}", path.display());
        }
        println!(
            "next: point this project's AGENTS.md or CLAUDE.md at {}/SKILL.md, so an agent reads it first",
            scaffold::SKILL_DIR
        );
        return;
    }
    if command == "report" {
        // Reads the store and writes one page beside it. It opens nothing for writing.
        report::run(&args.collect::<Vec<_>>()).unwrap_or_else(|error| die(error));
        return;
    }
    let Some(store_dir) = args.next() else {
        usage()
    };
    let store = Store::open(&store_dir).unwrap_or_else(|error| die(error));
    match command.as_str() {
        "diagnose" | "recover" => {
            checkpoint::recovery::command(&store, &store_dir, &command, args.collect())
                .unwrap_or_else(|e| die(e));
        }
        "history" | "last-good" | "restore" | "metrics" => {
            checkpoint::command(&store, &store_dir, &command, args.collect())
                .unwrap_or_else(|e| die(e));
        }
        "inspect" => {
            let composition = load_composition(&store);
            println!(
                "composition={}\ncomponents={}\nbindings={}",
                composition.id,
                composition.components.len(),
                composition.bindings.len()
            );
            for binding in composition.bindings {
                println!(
                    "binding {}.{} -> {} [{}@{} {:?}]",
                    binding.component,
                    binding.port,
                    binding.implementation,
                    binding.crate_name,
                    binding.crate_version,
                    binding.mode
                );
            }
        }
        "affected" => {
            let Some(changed) = args.next() else { usage() };
            let composition = load_composition(&store);
            // Without a Velocity.toml the graph still covers the selected composition.
            let config = match args.next() {
                Some(path) => Some(load_config(&path)),
                None if Path::new(DEFAULT_CONFIG).exists() => Some(load_config(DEFAULT_CONFIG)),
                None => None,
            };
            if let Some(config) = &config {
                check_selected(config, &composition);
            }
            let graph = build_graph(&composition, config.as_ref()).unwrap_or_else(|e| die(e));
            for node in graph.affected_from(&changed).unwrap_or_else(|e| die(e)) {
                println!("{node}");
            }
        }
        "bootstrap" => {
            let Some(config_path) = args.next() else {
                usage()
            };
            let config = load_config(&config_path);
            config.secure.validate().unwrap_or_else(|error| die(error));
            let person = std::io::stdin().is_terminal();
            // What the security gate runs and fails on is accepted here too, by the same
            // person at the same terminal, and never for anyone else.
            let accept_secure = || {
                let table = config.secure.declared();
                secure::accept(&store, &table).unwrap_or_else(|error| die(error));
                println!("accepted [secure]: fail_on = {}", table.fail_on.word());
                for (rule, severity) in &table.severity {
                    println!("accepted severity: {rule} = {}", severity.word());
                }
                for tool in &table.tools {
                    println!("accepted tool: {}: {}", tool.id, tool.command.join(" "));
                }
            };
            if config.checks_only() {
                // A file of checks describes no composition, so the gate's table is all there
                // is to accept.
                if !person {
                    die(
                        "this Velocity.toml describes no composition, so bootstrap has only \
                         [secure] to accept, which a person must do at a terminal",
                    );
                }
                accept_secure();
                return;
            }
            let composition = config.composition().unwrap_or_else(|error| die(error));
            build_graph(&composition, Some(&config)).unwrap_or_else(|error| die(error));
            let expected = store
                .read_ref("composition/current")
                .unwrap_or_else(|error| die(error));
            // Replacing a composition a person accepted is a person's decision, as approving a
            // trace is. One that nobody accepted yet can be replaced by anyone.
            let accepted = store
                .read_ref(ACCEPTED_REF)
                .unwrap_or_else(|error| die(error));
            let replaces = expected.is_some()
                && accepted == expected
                && load_composition(&store) != composition;
            if replaces && !person {
                die(
                    "bootstrap would replace the composition a person accepted, which a person \
                     must do at a terminal: show them the change from `cargo velocity check`",
                );
            }
            let id = composition
                .select(&store, expected.as_ref())
                .unwrap_or_else(|error| die(error));
            if person {
                store
                    .compare_and_swap_ref(ACCEPTED_REF, accepted.as_ref(), &id)
                    .unwrap_or_else(|error| die(error));
                println!("accepted as the baseline");
                // The places allowed to reach the outside world with no port are accepted with
                // the composition, by the same person at the same terminal.
                let places = outside::declared(&config);
                outside::accept(&store, &places).unwrap_or_else(|error| die(error));
                for place in &places {
                    println!("accepted outside: {}: {}", place.path, place.reason);
                }
                // So are the crates declared free of effects.
                let free = crates::declared(&config.effect_free).unwrap_or_else(|e| die(e));
                crates::ACCEPTED
                    .accept(&store, &free)
                    .unwrap_or_else(|error| die(error));
                for entry in &free {
                    println!("accepted effect free: {}: {}", entry.path, entry.reason);
                }
                println!(
                    "from now on a crate that is used outside a binding and is not under [[effect_free]] fails the check"
                );
                // And the rules in `clippy.toml` and `[[checks]]`.
                let held = rules::accept(&store, &rules::read(&config));
                for line in held.unwrap_or_else(|error| die(error)) {
                    println!("{line}");
                }
                accept_secure();
            }
            println!("composition={}", id.as_str());
        }
        "test" => {
            let Some(mode) = args.next() else { usage() };
            if mode != "--affected" {
                usage()
            }
            let Some(changed) = args.next() else { usage() };
            let config = load_config(&args.next().unwrap_or_else(|| DEFAULT_CONFIG.into()));
            let composition = load_composition(&store);
            check_selected(&config, &composition);
            let graph = build_graph(&composition, Some(&config)).unwrap_or_else(|e| die(e));
            let affected = graph.affected_from(&changed).unwrap_or_else(|e| die(e));
            let selected = |test: &TestConfig| affected.contains(&format!("test:{}", test.id));
            if !config.tests.iter().any(selected) {
                // Nothing failed, and nothing was shown to pass either.
                eprintln!(
                    "cargo-velocity: nothing ran: no [[tests]] entry depends on {changed}. An \
                     entry is selected by the `transition` and the `binding` it names, and may \
                     cross others. `cargo velocity check` runs every entry whose inputs changed"
                );
                std::process::exit(2);
            }
            run_tests(
                &store,
                &store_dir,
                &config,
                &composition,
                Selection::Affected(&affected),
                false,
                None,
            )
            .finish(false);
        }
        "show" => {
            let Some(test) = args.next() else { usage() };
            let name = args.next();
            show(&store, &test, name.as_deref()).unwrap_or_else(|error| die(error));
        }
        "approve" => {
            let Some(test) = args.next() else { usage() };
            let rest: Vec<String> = args.collect();
            let (approver, names) = match rest.split_first() {
                Some((flag, [approver, names @ ..])) if flag == "--by" => (approver, names),
                _ => usage(),
            };
            // Accepting behavior is a person's decision. An agent's shell has no terminal on
            // its input, so this keeps an agent from approving what it just wrote.
            if !std::io::stdin().is_terminal() {
                die(
                    "approve must be run by a person at a terminal: show them the traces or \
                     the diff from `cargo velocity check`, and let them run this command",
                );
            }
            approve(&store, &test, approver, names).unwrap_or_else(|error| die(error));
        }
        "approvals" => {
            let rest: Vec<String> = args.collect();
            let json = rest.iter().any(|arg| arg == "--json");
            if let Some(switch) = option(&rest, "auto") {
                if option(&rest, "retire").is_some() {
                    die("--auto and --retire are two decisions: give one at a time")
                }
                let (false, Some(by)) = (json, option(&rest, "by")) else {
                    die("turning automatic approval on or off takes --by=<name> and no --json")
                };
                if switch != "on" && switch != "off" {
                    die(format!("--auto={switch}: expected on or off"))
                }
                // Whether checks may set baselines is a person's decision, in both
                // directions, for the same reason approving a trace is.
                if !std::io::stdin().is_terminal() {
                    die(
                        "turning automatic approval on or off must be done by a person at a \
                         terminal: show them this command, and let them run it",
                    );
                }
                println!(
                    "{}",
                    approval::set_auto(&store, switch == "on", by).unwrap_or_else(|e| die(e))
                );
                return;
            }
            if let Some(named) = option(&rest, "retire") {
                let (false, Some(by)) = (json, option(&rest, "by")) else {
                    die("retiring a baseline takes --by=<name> and no --json")
                };
                // Removing what a test is held to is a person's decision, as setting it is.
                if !std::io::stdin().is_terminal() {
                    die(
                        "retiring a baseline must be done by a person at a terminal: show \
                         them the missing trace and this command, and let them run it",
                    );
                }
                for line in
                    approval::retire(&store, &store_dir, named, by).unwrap_or_else(|e| die(e))
                {
                    println!("{line}");
                }
                return;
            }
            if option(&rest, "by").is_some() {
                die("--by goes with --auto=on, --auto=off or --retire=<test>[/<trace>]")
            }
            for line in approval::listed(&store, &store_dir, json).unwrap_or_else(|e| die(e)) {
                println!("{line}");
            }
        }
        "findings" => {
            secure::findings(&store, &store_dir, &args.collect::<Vec<_>>())
                .unwrap_or_else(|error| die(error));
        }
        "waive" => {
            let Some(finding) = args.next() else { usage() };
            let rest: Vec<String> = args.collect();
            // Saying a finding is acceptable is a person's decision. An agent's shell has no
            // terminal on its input, so this keeps an agent from waiving what stands between
            // it and a passing gate.
            if !std::io::stdin().is_terminal() {
                die(
                    "waive must be run by a person at a terminal: show them the finding from \
                     `cargo velocity findings`, and let them run this command",
                );
            }
            let Some(by) = option(&rest, "by") else {
                die("waive takes --by=<name>")
            };
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |since| since.as_secs());
            let lines = if rest.iter().any(|arg| arg == "--revoke") {
                if option(&rest, "until").is_some() {
                    die("--revoke ends a waiver now and takes no --until")
                }
                secure::waiver::revoke(&store, &finding, by, option(&rest, "reason"), now)
            } else {
                let (Some(reason), Some(until)) = (option(&rest, "reason"), option(&rest, "until"))
                else {
                    die("a waiver takes --reason=<text> and --until=<date|Nd|Nh>")
                };
                secure::waiver::record(&store, &finding, by, reason, until, now)
            };
            for line in lines.unwrap_or_else(|error| die(error)) {
                println!("{line}");
            }
        }
        "log" => {
            let name = args.next();
            for line in history::log(&store, name.as_deref()).unwrap_or_else(|error| die(error)) {
                println!("{line}");
            }
        }
        "diff" => {
            let (Some(from), Some(to)) = (args.next(), args.next()) else {
                usage()
            };
            let lines = history::diff(&store, &from, &to).unwrap_or_else(|error| die(error));
            if args.next().as_deref() == Some("--json") {
                println!("{}", serde_json::json!({"from":from,"to":to,"diff":lines}));
                return;
            }
            if lines.is_empty() {
                println!("no difference");
            }
            for line in lines {
                println!("{line}");
            }
        }
        "rollback" => {
            let Some(name) = args.next() else { usage() };
            let target = args.next();
            // Undoing an approval, an acceptance or a result is a person's decision, for the
            // same reason making one is.
            if !std::io::stdin().is_terminal() {
                die(
                    "rollback must be run by a person at a terminal: show them `cargo velocity \
                     log` and `diff`, and let them run this command",
                );
            }
            let moved = history::rollback(&store, &name, target.as_deref())
                .unwrap_or_else(|error| die(error));
            for line in moved {
                println!("{line}");
            }
        }
        "verify" => {
            let Some(mode) = args.next() else { usage() };
            if mode != "--full" {
                usage()
            }
            let config = load_config(&args.next().unwrap_or_else(|| DEFAULT_CONFIG.into()));
            let composition = load_composition(&store);
            // A full verification vouches for the composition as well as the tests, so the one
            // it runs against must be one a person accepted.
            let current = store
                .read_ref("composition/current")
                .unwrap_or_else(|error| die(error));
            let accepted = store
                .read_ref(ACCEPTED_REF)
                .unwrap_or_else(|error| die(error));
            if accepted.is_none() || accepted != current {
                die(format!(
                    "nobody has accepted the selected composition: a person accepts it at a terminal with `cargo velocity bootstrap {store_dir} <Velocity.toml>`, and a full verification runs after that"
                ));
            }
            check_selected(&config, &composition);
            // The same for the places declared outside the monitor: the ones in the file must
            // be the ones a person accepted.
            let places = outside::declared(&config);
            let held = outside::accepted(&store).unwrap_or_else(|error| die(error));
            let differs = outside::change(held.as_deref().unwrap_or_default(), &places);
            if !differs.is_empty() {
                die(format!(
                    "[[outside]] in Velocity.toml is not what a person accepted ({}): a person accepts it at a terminal with `cargo velocity bootstrap {store_dir} <Velocity.toml>`, and a full verification runs after that",
                    differs.join("; ")
                ));
            }
            // And for the crates declared free of effects.
            let free = crates::declared(&config.effect_free).unwrap_or_else(|e| die(e));
            let held = crates::ACCEPTED
                .accepted(&store)
                .unwrap_or_else(|error| die(error));
            let differs = outside::change(held.as_deref().unwrap_or_default(), &free);
            if !differs.is_empty() {
                die(format!(
                    "[[effect_free]] in Velocity.toml is not what a person accepted ({}): a person accepts it at a terminal with `cargo velocity bootstrap {store_dir} <Velocity.toml>`, and a full verification runs after that",
                    differs.join("; ")
                ));
            }
            // And for the rules, where a person has accepted any.
            if let Some(held) = rules::accepted(&store).unwrap_or_else(|error| die(error)) {
                let loosened = rules::loosened(&held, &rules::read(&config));
                if !loosened.is_empty() {
                    die(rules::step(&loosened, true, &store_dir));
                }
            }
            build_graph(&composition, Some(&config)).unwrap_or_else(|error| die(error));
            store.verify_refs().unwrap_or_else(|error| die(error));
            run_tests(
                &store,
                &store_dir,
                &config,
                &composition,
                Selection::Full,
                false,
                None,
            )
            .finish(false);
        }
        _ => usage(),
    }
}

fn usage() -> ! {
    eprintln!(
        "usage:\n  cargo-velocity explore|counterexample [--depth=N] [--config=<file>] [--json]\n  cargo-velocity invariants [--config=<file>] [--json]\n  cargo-velocity diagnose <store-dir> [--json]\n  cargo-velocity recover <store-dir> [--path=<file>] [--apply --from=<revision>] [--json]\n  cargo-velocity plan [--config=<Velocity.toml>] [--store=<dir>] [--json]\n  cargo-velocity describe [component <id>|transition <id>] [--config=<Velocity.toml>] [--json]\n  cargo-velocity <dependencies|impact> <node> [--config=<Velocity.toml>] [--json]\n  cargo-velocity graph [--config=<Velocity.toml>] [--json]\n  cargo-velocity spec [<component>|app] [--design] [--draft=<name> [--save]] [--context|--build|--dot] [--config=<Velocity.toml>] [--store=<dir>] [--json]\n  cargo-velocity modules [--config=<Velocity.toml>] [--json]\n  cargo-velocity find <words...> [--in=<path>] [--scope=code|docs|all] [--limit=<n>] [--json]\n  cargo-velocity checkpoint [--reason=<text>] [--store=<dir>] [--config=<Velocity.toml>] [--objective=<text>] [--json]\n  cargo-velocity history <store-dir> [--json]\n  cargo-velocity metrics <store-dir> [--json]\n  cargo-velocity last-good <store-dir> [--json]\n  cargo-velocity restore <store-dir> <revision> [--path=<file>] [--apply] [--json]\n  cargo-velocity check [--reason=<text>] [--store=<dir>] [--config=<Velocity.toml>] [--objective=<text>] [--json]\n  cargo-velocity secure [--config=<Velocity.toml>] [--store=<dir>] [--only=<id,...>] [--offline] [--strict] [--sarif=<file>] [--json]\n  cargo-velocity findings <store-dir> [--all] [--json]\n  cargo-velocity waive <store-dir> <finding> --by=<name> --reason=<text> --until=<date|Nd|Nh>\n  cargo-velocity waive <store-dir> <finding> --revoke --by=<name> [--reason=<text>]\n  cargo-velocity new <name> [--dir=<parent>] [--velocity=<path or git URL> [--tag=<tag>]] [--json]\n  cargo-velocity add component <Name> --port=<id> --transition=<id> --capability=<id> [--policy=<id>] [--approval=<role>] [--limit=<n>] [--dir=<project>] [--json]\n  cargo-velocity add transition <id> --port=<id> --capability=<id> [--policy=<id>] [--approval=<role>] [--limit=<n>] [--dir=<project>] [--json]\n  cargo-velocity skill [project-dir]\n  cargo-velocity init [Velocity.toml]\n  cargo-velocity inspect <store-dir>\n  cargo-velocity bootstrap <store-dir> <Velocity.toml>\n  cargo-velocity affected <store-dir> <changed-node> [Velocity.toml]\n  cargo-velocity test <store-dir> --affected <changed-node> [Velocity.toml]\n  cargo-velocity verify <store-dir> --full [Velocity.toml]\n  cargo-velocity show <store-dir> <test-id> [trace-name]\n  cargo-velocity approve <store-dir> <test-id> --by <approver> [trace-name...]\n  cargo-velocity approvals <store-dir> [--json]\n  cargo-velocity approvals <store-dir> --auto=on|off --by=<name>\n  cargo-velocity approvals <store-dir> --retire=<test-id>[/<trace-name>] --by=<name>\n  cargo-velocity log <store-dir> [ref]\n  cargo-velocity report <store-dir> [--out=<file>] [--config=<Velocity.toml>] [--limit=<n>] [--stamp] [--json]\n  cargo-velocity diff <store-dir> <revision> <revision> [--json]\n  cargo-velocity rollback <store-dir> <ref> [~<n> | <object-id>]\n  cargo-velocity --version\n\nrevisions: <ref>  <ref>~<n> (n moves back)  <object-id>\n\nnodes: contract:<component>  binding:<component>.<port>  component:<id>  transition:<id>  policy:<id>  fixture:<id>  test:<id>"
    );
    std::process::exit(2);
}

/// The `velocity` crate beside this one in the checkout this binary was built from.
const VELOCITY_CRATE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../velocity");

/// The repository this tool's manifest names, and the tag of the release it was built as.
/// Empty until the workspace manifest sets `repository`.
const VELOCITY_REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");
const VELOCITY_TAG: &str = concat!("v", env!("CARGO_PKG_VERSION"));

/// Where a new project gets `velocity` when `--velocity` does not say. Inside a checkout of
/// Velocity it is the crate there. Otherwise it is the repository this tool was released from,
/// at this tool's own version, so the crate and the tool agree. A build with no repository
/// named falls back to the checkout it was built beside.
fn velocity_source(parent: &Path) -> Result<scaffold::Source, String> {
    if let Some(beside) = scaffold::velocity_beside(parent) {
        return Ok(scaffold::Source::Path(beside));
    }
    if !VELOCITY_REPOSITORY.is_empty() {
        return Ok(scaffold::Source::Git {
            url: VELOCITY_REPOSITORY.to_owned(),
            tag: Some(VELOCITY_TAG.to_owned()),
        });
    }
    let built_beside = fs::canonicalize(VELOCITY_CRATE).map_err(|_| {
        "the velocity crate this tool was built beside is gone; pass \
         --velocity=<path to crates/velocity, or a git URL>"
            .to_owned()
    })?;
    Ok(scaffold::Source::Path(built_beside.display().to_string()))
}

/// `new` and `add`: create files from templates. Nothing here builds, runs or edits.
fn scaffolded(command: &str, args: &[String]) -> Result<scaffold::Created, String> {
    let directory = Path::new(option(args, "dir").unwrap_or("."));
    let words: Vec<&String> = args.iter().filter(|arg| !arg.starts_with("--")).collect();
    if command == "new" {
        let [name] = words[..] else { usage() };
        let velocity = match option(args, "velocity") {
            Some(named) => scaffold::Source::named(named, option(args, "tag")),
            None => velocity_source(directory)?,
        };
        return scaffold::new_app(directory, name, &velocity);
    }
    let [kind, name] = words[..] else { usage() };
    let need = |key: &str| {
        option(args, key)
            .map(str::to_owned)
            .ok_or_else(|| format!("add {kind} needs --{key}=<value>"))
    };
    let transition = if kind == "transition" {
        name.clone()
    } else {
        need("transition")?
    };
    let action = scaffold::Action {
        component: if kind == "component" {
            name.clone()
        } else {
            "Component".into()
        },
        port: need("port")?,
        capability: need("capability")?,
        policy: option(args, "policy")
            .map_or_else(|| scaffold::default_policy(&transition), str::to_owned),
        approval: option(args, "approval").map(str::to_owned),
        limit: option(args, "limit")
            .map(str::parse)
            .transpose()
            .map_err(|_| "--limit must be a whole number".to_owned())?,
        transition,
    };
    match kind.as_str() {
        "component" => scaffold::add_component(directory, &action),
        "transition" => scaffold::add_transition(directory, &action),
        _ => usage(),
    }
}
/// The composition a person accepted at a terminal. `composition/current` may be ahead of it.
const ACCEPTED_REF: &str = "composition/accepted";
const CURRENT_REF: &str = "composition/current";
const DEFAULT_STORE: &str = ".velocity-store";

/// Writes a file that must not already exist, creating its directory.
fn write_new(path: &Path, content: &str) -> Result<(), String> {
    if path.exists() {
        return Err(format!(
            "{} already exists; not overwriting it",
            path.display()
        ));
    }
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent).map_err(|error| format!("{}: {error}", parent.display()))?;
    }
    fs::write(path, content).map_err(|error| format!("{}: {error}", path.display()))
}

/// The value of `--name=value` among `args`.
fn option<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    let prefix = format!("--{name}=");
    args.iter()
        .find_map(|arg| arg.strip_prefix(prefix.as_str()))
}

/// The whole feedback loop in one command: take the composition from the application, run every
/// test whose inputs changed, judge behavior against what was approved, and say what has no
/// evidence. A first run on an empty store selects the composition.
fn check(args: Vec<String>, checkpoint: bool, recovery: Option<checkpoint::recovery::Repair>) -> ! {
    let known = |arg: &String| {
        arg == "--json"
            || arg.starts_with("--reason=")
            || arg.starts_with("--objective=")
            || arg.starts_with("--store=")
            || arg.starts_with("--config=")
    };
    if !args.iter().all(known) {
        usage()
    }
    let started = std::time::Instant::now();
    // What `recover` asked of cargo before this check is not this check's time.
    METADATA_MS.store(0, std::sync::atomic::Ordering::Relaxed);
    let json = args.iter().any(|arg| arg == "--json");
    REPORT_ERRORS_AS_JSON.store(json, std::sync::atomic::Ordering::Relaxed);
    let config_path = option(&args, "config").unwrap_or(DEFAULT_CONFIG);
    let config = load_config(config_path);
    // Each application keeps its store beside its own Velocity.toml, so two applications in
    // one workspace do not select over each other.
    let store_dir = option(&args, "store").map_or_else(
        || config.directory.join(DEFAULT_STORE).display().to_string(),
        str::to_owned,
    );
    if config.checks_only() {
        gate(&config, &store_dir, json, started)
    }
    // A build would stop at a broken policy file too, but the report only says that it stopped.
    compiled_policies(&config).unwrap_or_else(|error| die(error));
    let mut early = metrics::Metrics::default();
    let phase = std::time::Instant::now();
    let store = Store::open(&store_dir).unwrap_or_else(|error| die(error));
    let previous = store.read_ref(checkpoint::HEAD).unwrap_or_else(|e| die(e));
    if let Some(repair) = &recovery
        && previous.as_ref() != Some(&repair.from)
    {
        die("recovery head changed before recheck")
    }
    let capture = checkpoint::Capture::begin(
        &store,
        previous.as_ref(),
        &store_dir,
        config_path,
        checkpoint,
    )
    .unwrap_or_else(|e| die(e));
    early.phase("snapshot", phase);
    let _ = CACHE_DIR.set(Path::new(&store_dir).join("cache"));
    // The checks start before anything is built, so they work through all of it.
    let phase = std::time::Instant::now();
    let checks = start_checks(&config, false, json);
    early.phase("checks", phase);
    let phase = std::time::Instant::now();
    let declared = config.composition().unwrap_or_else(|error| die(error));
    // Asking cargo for the workspace is its own phase.
    early.phase(
        "composition",
        phase + std::time::Duration::from_millis(metadata_ms()),
    );
    let phase = std::time::Instant::now();
    declared.validate().unwrap_or_else(|error| die(error));
    build_graph(&declared, Some(&config)).unwrap_or_else(|error| die(error));
    let current = store
        .read_ref("composition/current")
        .unwrap_or_else(|error| die(error));
    // A composition is a baseline only once a person has accepted it with `bootstrap`. Until
    // then `check` follows whatever the application describes, so the scaffold's composition
    // does not become something an agent can never move on from.
    let accepted = store
        .read_ref(ACCEPTED_REF)
        .unwrap_or_else(|error| die(error));
    let baseline = current.is_some() && accepted == current;
    let mut change = Vec::new();
    if !baseline {
        let followed = current.as_ref().map(|_| load_composition(&store));
        if followed.as_ref() != Some(&declared) {
            // With nothing accepted to compare with, what the components need is compared with
            // the last check's, and said once.
            if let Some(followed) = &followed {
                change = needs::changes(followed, &declared);
            }
            let id = declared
                .select(&store, current.as_ref())
                .unwrap_or_else(|error| die(error));
            eprintln!(
                "following composition {}, which nobody has accepted yet",
                id.as_str()
            );
        }
    } else {
        let selected = load_composition(&store);
        if selected != declared {
            let as_json = |composition: &CompositionDescriptor| {
                serde_json::to_value(composition).unwrap_or_else(|error| die(error))
            };
            change = needs::difference(&as_json(&selected), &as_json(&declared));
        }
    }
    // A changed composition does not stop the loop: the tests run against what the application
    // now describes, and the change is reported for a person to accept, as a new trace is.
    let selection = recovery
        .as_ref()
        .map_or(Selection::All, |repair| Selection::Recovery(&repair.tests));
    early.phase("selection", phase);
    let mut report = run_tests(
        &store,
        &store_dir,
        &config,
        &declared,
        selection,
        json,
        Some(checks),
    );
    for (name, ms) in early.phases_ms {
        *report.metrics.phases_ms.entry(name).or_default() += ms;
    }
    report.recovery = recovery;
    report.reason = option(&args, "reason")
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_owned);
    report.composition_change = change;
    if !report.composition_change.is_empty() {
        report.next.push(match baseline {
            true => "Inspect composition changes. Continue development when intended. Full verification requires a matching accepted composition.".into(),
            false => format!(
                "What the components need is not what it was at the last check: {}. Undo what you did not mean. Otherwise go on, and name it to the person: nobody has accepted a composition here, so this is said once",
                report.composition_change.join("; ")
            ),
        });
    }
    // `Velocity.toml` is a file anybody can edit, so a declaration under `[[outside]]` counts
    // for what a person accepted and is reported wherever it differs. Nothing here clears it.
    let places = outside::declared(&config);
    match outside::accepted(&store).unwrap_or_else(|error| die(error)) {
        Some(held) => {
            report.outside_accepted = true;
            report.outside_change = outside::change(&held, &places);
            if !report.outside_change.is_empty() {
                report.review = "available";
                report
                    .diagnostics
                    .extend(diagnostics::outside_change(&report.outside_change));
                report.next.insert(
                    0,
                    outside::changed_step(&report.outside_change, &store_dir, config_path),
                );
            }
        }
        None if !places.is_empty() => {
            report.review = "available";
            report
                .next
                .push(outside::unaccepted_step(&places, &store_dir, config_path));
        }
        None => {}
    }
    // The same for a crate declared free of effects.
    let (first, steps) = report
        .crates
        .steps(&report.direct_dependencies, &store_dir, config_path);
    report.next.splice(0..0, first);
    report.next.extend(steps);
    // The security gate is its own command. A check only points at its last run.
    report.security = secure::pointer(&config, &store);
    if let Some(pointer) = &report.security {
        report
            .next
            .extend(secure::pointer_steps(pointer, &store_dir));
    }
    report.previous = previous.as_ref().map(|id| id.as_str().to_owned());
    // What the file asks for takes effect only where a person turned it on, at a terminal. No
    // option and no variable stands in for either.
    report.approval =
        approval::Summary::begin(&store, config.approval.mode).unwrap_or_else(|e| die(e));
    report.metrics.ran = report.ran;
    report.metrics.reused = report.reused;
    report.metrics.failed = report.failed + report.checks.iter().filter(|check| !check.ok).count();
    report.metrics.at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    report.metrics.elapsed_ms = started.elapsed().as_millis() as u64;
    let revision = checkpoint::record(
        &store,
        &config,
        config_path,
        &mut report,
        capture,
        option(&args, "objective"),
    )
    .unwrap_or_else(|e| die(e));
    store
        .compare_and_swap_ref(checkpoint::HEAD, previous.as_ref(), &revision)
        .unwrap_or_else(|e| die(e));
    report.revision = Some(revision.as_str().to_owned());
    // Only now is it known that the run stands and which check it was.
    approval::settle(&store, &store_dir, &revision, &mut report).unwrap_or_else(|e| die(e));
    report.finish(json)
}

/// Set by `check --json`, so that a check that stops before it has a report still prints one.
static REPORT_ERRORS_AS_JSON: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

fn die(error: impl std::fmt::Display) -> ! {
    eprintln!("cargo-velocity: {error}");
    if REPORT_ERRORS_AS_JSON.load(std::sync::atomic::Ordering::Relaxed) {
        // Whoever reads the report reads standard output, and must not find it empty.
        println!("{}", stopped(&error.to_string()));
    }
    std::process::exit(1);
}

/// Runs a command whose standard error a person reads as it comes. Where the error goes into a
/// report too, what was said is also in the output.
fn heard(command: &mut Command) -> std::io::Result<std::process::Output> {
    use std::io::{Read, Write};
    use std::process::Stdio;
    if !REPORT_ERRORS_AS_JSON.load(std::sync::atomic::Ordering::Relaxed) {
        return command.stderr(Stdio::inherit()).output();
    }
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut said = child.stderr.take().expect("a pipe was asked for");
    let copied = std::thread::spawn(move || {
        let (mut kept, mut part) = (Vec::new(), [0; 8192]);
        loop {
            match said.read(&mut part) {
                Ok(0) => break,
                Ok(read) => {
                    let _ = std::io::stderr().write_all(&part[..read]);
                    kept.extend_from_slice(&part[..read]);
                }
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
        kept
    });
    let mut output = child.wait_with_output()?;
    output.stderr = copied.join().unwrap_or_default();
    Ok(output)
}

/// What the compiler said was wrong, to follow a sentence that says the build failed. Nothing
/// when that was shown and not kept.
fn compiler_said(said: &[u8]) -> String {
    compiler_errors(&uncoloured(&String::from_utf8_lossy(said)))
        .map_or_else(String::new, |errors| format!(":\n{errors}"))
}

/// The text without the colours a terminal shows it in. Cargo writes them to a pipe too where
/// `CARGO_TERM_COLOR` is `always`, as it often is in CI.
fn uncoloured(text: &str) -> String {
    let mut plain = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("\x1b[") {
        plain.push_str(before);
        // The sequence ends with its first letter.
        let end = after.find(|c: char| ('@'..='~').contains(&c));
        rest = end.map_or("", |end| &after[end + 1..]);
    }
    plain.push_str(rest);
    plain
}

/// The compiler's errors, from the first one on. What comes before is progress and warnings.
fn compiler_errors(said: &str) -> Option<String> {
    let from = said.lines().position(|line| line.starts_with("error"))?;
    let errors: Vec<&str> = said.lines().skip(from).take(80).collect();
    Some(errors.join("\n"))
}

/// What `check --json` prints when it could not get as far as running anything. A step is one
/// line, so an error of several is left to `error`.
fn stopped(error: &str) -> String {
    let next = match error.split_once('\n') {
        None => format!("fix this, then run check again: {error}"),
        Some((first, _)) => format!(
            "fix what `error` says, then run check again: {}",
            first.trim_end_matches(':')
        ),
    };
    serde_json::json!({
        "ok": false,
        "error": error,
        "next": [next],
    })
    .to_string()
}

fn load_composition(store: &Store) -> CompositionDescriptor {
    let Some(id) = store
        .read_ref("composition/current")
        .unwrap_or_else(|error| die(error))
    else {
        die("no composition/current ref; run `cargo-velocity bootstrap` first");
    };
    let object = store.get(&id).unwrap_or_else(|error| die(error));
    if object.kind != ObjectKind::Composition {
        die("composition/current has wrong object kind");
    }
    serde_json::from_slice(&object.payload).unwrap_or_else(|error| die(error))
}

/// Tests are selected and keyed from Velocity.toml, so it must describe what is selected.
fn check_selected(config: &VelocityConfig, selected: &CompositionDescriptor) {
    let declared = config.composition().unwrap_or_else(|error| die(error));
    if declared != *selected {
        die(
            "Velocity.toml does not describe the composition selected in this store; \
             run `cargo-velocity bootstrap` to select it",
        );
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VelocityConfig {
    #[serde(default)]
    invariants: Vec<exploration::Invariant>,
    /// Where the composition comes from when the application describes itself. Without it the
    /// composition is written out below in `project`, `policy`, `components`, `ports` and
    /// `bindings`.
    composition: Option<CompositionSource>,
    project: Option<ProjectConfig>,
    policy: Option<PolicyConfig>,
    #[serde(default)]
    components: Vec<ComponentConfig>,
    #[serde(default)]
    ports: Vec<PortConfig>,
    #[serde(default)]
    bindings: Vec<BindingConfig>,
    build: Option<BuildConfig>,
    #[serde(default)]
    policies: Vec<PolicyFileConfig>,
    #[serde(default)]
    fixtures: Vec<FixtureConfig>,
    #[serde(default)]
    tests: Vec<TestConfig>,
    /// Commands that are not tests but must pass, such as a linter.
    #[serde(default)]
    checks: Vec<CheckConfig>,
    /// Files or directories that reach the outside world with no port, on purpose.
    #[serde(default)]
    outside: Vec<OutsideConfig>,
    /// Crates a person says have no effect on the outside world. See `crates.rs`.
    #[serde(default)]
    effect_free: Vec<crates::Entry>,
    /// What each module of the package beside this file may name. See `modules.rs`.
    #[serde(default)]
    modules: Vec<modules::Declared>,
    /// Whether a passing check sets trace baselines itself. Off unless this file turns it on.
    #[serde(default)]
    approval: approval::Config,
    /// What the security gate runs and fails on. See `secure.rs`.
    #[serde(default)]
    secure: secure::Config,
    /// The directory holding this file. Policies are discovered under it.
    #[serde(skip)]
    directory: PathBuf,
}
/// A command that prints the application's composition as JSON, so the descriptors its
/// macros generate are not typed a second time.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CompositionSource {
    /// A command that prints the composition on stdout.
    #[serde(default)]
    command: Vec<String>,
    /// The package whose composition function is marked `#[velocity::composition]`. Its test
    /// binary describes it, so nothing but the tests is built.
    package: Option<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProjectConfig {
    id: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PolicyConfig {
    hash: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ComponentConfig {
    contract: Option<velocity_core::Contract>,
    id: String,
    required_ports: Vec<String>,
    transitions: Vec<String>,
    #[serde(default)]
    reads: Vec<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PortConfig {
    id: String,
    contract: String,
    dispatch: String,
    lifecycle: String,
    thread_safety: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BindingConfig {
    component: String,
    port: String,
    implementation: String,
    crate_name: String,
    crate_version: String,
    feature_hash: String,
    mode: String,
    dispatch: String,
    lifecycle: String,
    thread_safety: String,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct BuildConfig {
    profile: Option<String>,
    target: Option<String>,
    features: Option<Vec<String>>,
    rustflags: Option<Vec<String>>,
}
/// A policy file. The transition it governs is read from the file itself.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PolicyFileConfig {
    id: String,
    path: String,
}
/// Code that is meant to reach the outside world with no port, such as the module that draws
/// on the terminal. A person reads the reason; `check` then lists the place apart from the
/// ones nobody has declared.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OutsideConfig {
    /// A file or directory, relative to `Velocity.toml`.
    path: String,
    reason: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FixtureConfig {
    id: String,
    path: String,
    kind: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TestConfig {
    id: String,
    transition: String,
    binding: String,
    fixture: Option<String>,
    /// The cargo package the test belongs to. Its sources, and those of every workspace
    /// package it depends on, are the test's inputs. When omitted it is read from `-p` in a
    /// `cargo` command.
    package: Option<String>,
    /// Defaults to `cargo test -p <package>`.
    #[serde(default)]
    command: Vec<String>,
    /// Further files and directories the outcome depends on, beyond the package sources. A
    /// stored pass is reused only while every input is unchanged; a test with no package and
    /// no inputs always runs.
    #[serde(default)]
    inputs: Vec<String>,
}

/// A command that must succeed but is not a test: a linter, a formatter, an audit. It leaves no
/// evidence and is tied to no transition. A pass is reused while its inputs are unchanged.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CheckConfig {
    id: String,
    /// The cargo package it reads. Its sources, and those of every workspace package it depends
    /// on, are the inputs. When omitted it is read from `-p` in a `cargo` command.
    package: Option<String>,
    command: Vec<String>,
    /// Further files and directories the outcome depends on. A check with no package and no
    /// inputs always runs.
    #[serde(default)]
    inputs: Vec<String>,
    /// Build a cargo command into the workspace's own build directory. It then waits for the
    /// test build instead of running beside it, and uses no disk of its own.
    #[serde(default)]
    shared_target: bool,
}

/// The cargo packages a command is built from: the one named, or those after `-p`.
fn command_packages(package: Option<&String>, command: &[String]) -> Vec<String> {
    if let Some(package) = package {
        return vec![package.clone()];
    }
    if command.first().map(String::as_str) != Some("cargo") {
        return Vec::new();
    }
    let mut packages = Vec::new();
    let mut args = command.iter().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--" {
            break;
        }
        if arg == "-p" || arg == "--package" {
            packages.extend(args.next().cloned());
        } else if let Some(name) = arg.strip_prefix("--package=") {
            packages.push(name.to_owned());
        } else if let Some(name) = arg.strip_prefix("-p").filter(|name| !name.is_empty()) {
            packages.push(name.to_owned());
        }
    }
    packages
}

impl TestConfig {
    fn command(&self) -> Result<Vec<String>, String> {
        match (&self.package, self.command.is_empty()) {
            (_, false) => Ok(self.command.clone()),
            (Some(package), true) => Ok(["cargo", "test", "-p", package.as_str()]
                .map(str::to_owned)
                .to_vec()),
            (None, true) => Err(format!("test {} needs a `package` or a `command`", self.id)),
        }
    }

    /// The cargo packages whose sources this test is built from.
    fn packages(&self) -> Vec<String> {
        command_packages(self.package.as_ref(), &self.command)
    }
}

impl VelocityConfig {
    fn parse(source: &str) -> Result<Self, String> {
        toml::from_str(source).map_err(|error| error.to_string())
    }

    /// Whether the file holds `[[checks]]` and nothing an application would: no composition,
    /// no test, no invariant.
    fn checks_only(&self) -> bool {
        !self.checks.is_empty()
            && self.composition.is_none()
            && self.project.is_none()
            && self.policy.is_none()
            && self.components.is_empty()
            && self.ports.is_empty()
            && self.bindings.is_empty()
            && self.tests.is_empty()
            && self.invariants.is_empty()
    }

    /// The composition this configuration describes: the one the application prints when
    /// `[composition]` names a command, otherwise the one written out in the file.
    fn composition(&self) -> Result<CompositionDescriptor, String> {
        let written = self.project.is_some()
            || self.policy.is_some()
            || !self.components.is_empty()
            || !self.ports.is_empty()
            || !self.bindings.is_empty();
        if let Some(source) = &self.composition {
            if written {
                return Err(
                    "[composition] reads the composition from the application, so remove \
                     [project], [policy], [[components]], [[ports]] and [[bindings]]"
                        .into(),
                );
            }
            return match (&source.package, source.command.is_empty()) {
                (Some(package), true) => self.package_composition(package),
                (None, false) => described_composition(&source.command),
                _ => Err("[composition] needs either `package` or `command`, not both".into()),
            };
        }
        let (Some(project), Some(policy)) = (&self.project, &self.policy) else {
            return Err(
                "no composition: add `[composition] command = [...]`, a command that prints \
                 the application's composition as JSON, or write out [project] and [policy]"
                    .into(),
            );
        };
        Ok(CompositionDescriptor {
            id: project.id.clone(),
            components: self
                .components
                .iter()
                .map(|v| ComponentDescriptor {
                    contract: v.contract.clone(),
                    id: v.id.clone(),
                    required_ports: v.required_ports.clone(),
                    transitions: v.transitions.clone(),
                    reads: v.reads.clone(),
                })
                .collect(),
            ports: self
                .ports
                .iter()
                .map(|v| {
                    Ok(PortDescriptor {
                        id: v.id.clone(),
                        contract: v.contract.clone(),
                        dispatch: parse_dispatch(&v.dispatch)?,
                        lifecycle: parse_lifecycle(&v.lifecycle)?,
                        thread_safety: parse_thread_safety(&v.thread_safety)?,
                    })
                })
                .collect::<Result<_, String>>()?,
            bindings: self
                .bindings
                .iter()
                .map(|v| {
                    Ok(BindingDescriptor {
                        component: v.component.clone(),
                        port: v.port.clone(),
                        implementation: v.implementation.clone(),
                        crate_name: v.crate_name.clone(),
                        crate_version: v.crate_version.clone(),
                        feature_hash: v.feature_hash.clone(),
                        mode: parse_mode(&v.mode)?,
                        dispatch: parse_dispatch(&v.dispatch)?,
                        lifecycle: parse_lifecycle(&v.lifecycle)?,
                        thread_safety: parse_thread_safety(&v.thread_safety)?,
                    })
                })
                .collect::<Result<_, String>>()?,
            policy_hash: policy.hash.clone(),
            guards: Vec::new(),
        })
    }
}

impl VelocityConfig {
    /// The composition a package's test binary describes. While what that binary was built
    /// from is what it was when it was last asked, the stored answer is used and nothing is
    /// built.
    fn package_composition(&self, package: &str) -> Result<CompositionDescriptor, String> {
        let key = || -> Result<String, String> {
            let sources: Vec<(String, String)> = local_sources(package)?
                .into_iter()
                .map(|(name, path)| Ok((name, hash_path(&path, true)?)))
                .collect::<Result<_, String>>()?;
            Ok(hash_bytes(
                &serde_json::to_vec(&serde_json::json!({
                    "package": package,
                    "sources": sources,
                    "lock": workspace(false)["workspace_root"]
                        .as_str()
                        .and_then(|root| optional_hash(&format!("{root}/Cargo.lock"))),
                    "build": self.build,
                }))
                .map_err(|error| error.to_string())?,
            ))
        };
        // What the build read, each with what it held, under everything else the answer
        // depends on. The same build gives the same binary, and so the same answer.
        let read_key = |read: &[(built::Input, String)]| serde_json::json!({ "package": package, "build": self.build, "read": read });
        let before = key()?;
        let cache = cache_file("composition.json");
        let stored = cache
            .as_ref()
            .and_then(|path| fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
            .filter(|stored| {
                stored["key"] == before.as_str()
                    || (built::started_here(package)
                        && serde_json::from_value::<Vec<(built::Input, String)>>(
                            stored["read"]["read"].clone(),
                        )
                        .is_ok_and(|read| {
                            let inputs: Vec<built::Input> =
                                read.iter().map(|(input, _)| input.clone()).collect();
                            let now: Vec<(built::Input, String)> = inputs
                                .iter()
                                .cloned()
                                .zip(built::hashed(&inputs).into_iter().map(|(_, hash)| hash))
                                .collect();
                            !read.is_empty() && stored["read"] == read_key(&now)
                        }))
            })
            .and_then(|stored| serde_json::from_value(stored["composition"].clone()).ok());
        if let Some(composition) = stored {
            return Ok(composition);
        }
        let out =
            env::temp_dir().join(format!("cargo-velocity-{}-composition", std::process::id()));
        let _ = fs::remove_file(&out);
        // One build serves this and the tests, where the check starts the test binaries.
        let built = if built::started_here(package) {
            match built::build(package, false) {
                built::Outcome::One(built) => Some(built),
                built::Outcome::Other => None,
                built::Outcome::Failed(status, said) => {
                    return Err(format!(
                        "`cargo test -p {package}` failed ({status}){}",
                        compiler_said(&said)
                    ));
                }
            }
        } else {
            None
        };
        let (shown, output) = match &built {
            // What `cargo test -q -p <package> -- velocity_composition` gives each binary, one
            // after another until one fails.
            Some(built) => {
                let mut last = None;
                for binary in &built.binaries {
                    let output = heard(
                        binary
                            .start(&["--quiet", "velocity_composition"])
                            .env(COMPOSITION_OUT_VAR, &out),
                    );
                    let stop = !output.as_ref().is_ok_and(|output| output.status.success());
                    last = Some(output);
                    if stop {
                        break;
                    }
                }
                (
                    format!("the test binary of {package}, asked for velocity_composition"),
                    last.expect("a build has a binary"),
                )
            }
            None => (
                format!("cargo test -q -p {package} -- velocity_composition"),
                heard(
                    Command::new("cargo")
                        .args(["test", "-q", "-p", package, "--", "velocity_composition"])
                        .env(COMPOSITION_OUT_VAR, &out),
                ),
            ),
        };
        let output = output.map_err(|error| format!("`{shown}`: {error}"))?;
        let written = fs::read(&out);
        let _ = fs::remove_file(&out);
        if !output.status.success() {
            return Err(format!(
                "`{shown}` failed ({}){}:\n{}",
                output.status,
                compiler_said(&output.stderr),
                tail(&output.stdout, 40)
            ));
        }
        let written = written.map_err(|_| {
            format!(
                "package {package} did not describe a composition; mark the function that \
                 builds it with #[velocity::composition]"
            )
        })?;
        let composition = parse_composition(&written)?;
        if let Some(path) = cache {
            // What the build read is kept only when nothing changed while it was built.
            let read = built
                .as_ref()
                .and_then(|built| built.read.as_ref())
                .filter(|_| key().is_ok_and(|after| after == before))
                .map(|read| {
                    let now: Vec<(built::Input, String)> = read
                        .iter()
                        .cloned()
                        .zip(built::hashed(read).into_iter().map(|(_, hash)| hash))
                        .collect();
                    read_key(&now)
                });
            let stored =
                serde_json::json!({ "key": before, "read": read, "composition": composition });
            // The cache only saves time, so failing to write it is not an error.
            let _ = fs::create_dir_all(path.parent().expect("a cache file has a directory"))
                .and_then(|()| fs::write(path, stored.to_string()));
        }
        Ok(composition)
    }
}

/// Runs the command an application provides to describe itself and reads the composition it
/// prints. The application builds that value from the descriptors its macros generate.
fn described_composition(command: &[String]) -> Result<CompositionDescriptor, String> {
    let Some((program, args)) = command.split_first() else {
        return Err("[composition] command is empty".into());
    };
    let shown = command.join(" ");
    let output = heard(Command::new(program).args(args))
        .map_err(|error| format!("composition command `{shown}`: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "composition command `{shown}` failed ({}){}",
            output.status,
            compiler_said(&output.stderr)
        ));
    }
    parse_composition(&output.stdout).map_err(|error| {
        format!(
            "composition command `{shown}` did not print a composition: {error}; \
             print `CompositionDescriptor::to_json()` and nothing else on stdout"
        )
    })
}

fn parse_composition(json: &[u8]) -> Result<CompositionDescriptor, String> {
    serde_json::from_slice(json).map_err(|error| error.to_string())
}

// kw: parse Velocity.toml settings
fn load_config(path: &str) -> VelocityConfig {
    let source = fs::read_to_string(path).unwrap_or_else(|error| die(format!("{path}: {error}")));
    let mut config =
        VelocityConfig::parse(&source).unwrap_or_else(|error| die(format!("{path}: {error}")));
    config.directory = Path::new(path)
        .parent()
        .unwrap_or(Path::new(""))
        .to_path_buf();
    config
}

/// Where an application keeps its policies, beside its `Velocity.toml`. Every YAML file here is
/// a policy; nothing lists them.
const POLICY_DIR: &str = "velocity/policies";

/// The YAML files in a project's policy directory, in name order. No directory means none.
fn discovered_policies(directory: &Path) -> Result<Vec<PathBuf>, String> {
    let policies = directory.join(POLICY_DIR);
    if !policies.is_dir() {
        return Ok(Vec::new());
    }
    let mut files = Vec::new();
    for entry in fs::read_dir(&policies).map_err(|e| format!("{}: {e}", policies.display()))? {
        let path = entry.map_err(|error| error.to_string())?.path();
        let yaml = matches!(
            path.extension().and_then(|extension| extension.to_str()),
            Some("yaml" | "yml")
        );
        if yaml && path.is_file() {
            files.push(path);
        }
    }
    files.sort();
    Ok(files)
}

/// What depends on what. A node is affected when anything it depends on changed.
struct Graph {
    graph: VerificationGraph,
    nodes: BTreeSet<String>,
}

impl Graph {
    fn link(&mut self, node: String, dependency: String) {
        self.nodes.insert(node.clone());
        self.nodes.insert(dependency.clone());
        self.graph.link(node, dependency);
    }

    /// Everything affected by a change to `changed`. Naming a node that is not in the graph
    /// is an error: selecting nothing would look exactly like a pass.
    fn affected_from(&self, changed: &str) -> Result<BTreeSet<String>, String> {
        if !self.nodes.contains(changed) {
            let known: Vec<&str> = self.nodes.iter().map(String::as_str).collect();
            return Err(format!(
                "unknown node {changed:?}; known nodes:\n  {}",
                known.join("\n  ")
            ));
        }
        Ok(self.graph.affected_from(changed))
    }
}

/// Reads the policy files, returning for each its id, the transition it governs and its hash.
/// They are the files in the project's policy directory, plus any listed under `[[policies]]`
/// for policies kept elsewhere, such as one several applications share.
fn compiled_policies(config: &VelocityConfig) -> Result<Vec<(String, String, String)>, String> {
    let mut policies = Vec::new();
    for path in discovered_policies(&config.directory)? {
        let shown = path.display();
        let source = fs::read_to_string(&path).map_err(|error| format!("{shown}: {error}"))?;
        let compiled = compile_policy_yaml(&source)
            .map_err(|error| format!("policy file {shown} does not compile: {error}"))?;
        policies.push((
            compiled.policy.id.clone(),
            compiled.policy.transition,
            compiled.hash,
        ));
    }
    for file in &config.policies {
        let source = fs::read_to_string(&file.path)
            .map_err(|error| format!("policy {}: {}: {error}", file.id, file.path))?;
        let compiled = compile_policy_yaml(&source)
            .map_err(|error| format!("policy file {} does not compile: {error}", file.path))?;
        if policies.iter().any(|(id, _, _)| *id == file.id) {
            return Err(format!(
                "policy {} is listed in Velocity.toml and also found in {POLICY_DIR}",
                file.id
            ));
        }
        policies.push((file.id.clone(), compiled.policy.transition, compiled.hash));
    }
    Ok(policies)
}

fn build_graph(
    composition: &CompositionDescriptor,
    config: Option<&VelocityConfig>,
) -> Result<Graph, String> {
    let policies = match config {
        Some(config) => compiled_policies(config)?,
        None => Vec::new(),
    };
    let governed: Vec<(String, String)> = policies
        .into_iter()
        .map(|(id, transition, _)| (id, transition))
        .collect();
    graph_from(composition, config, &governed)
}

/// `policies` pairs each policy id with the transition it governs.
fn graph_from(
    composition: &CompositionDescriptor,
    config: Option<&VelocityConfig>,
    policies: &[(String, String)],
) -> Result<Graph, String> {
    let mut graph = Graph {
        graph: VerificationGraph::default(),
        nodes: BTreeSet::new(),
    };
    for component in &composition.components {
        let component_node = format!("component:{}", component.id);
        graph.nodes.insert(component_node.clone());
        if component.contract.is_some() {
            graph.link(component_node.clone(), format!("contract:{}", component.id));
        }
        for transition in &component.transitions {
            graph.link(format!("transition:{transition}"), component_node.clone());
        }
    }
    for binding in &composition.bindings {
        graph.link(
            format!("component:{}", binding.component),
            format!("binding:{}.{}", binding.component, binding.port),
        );
    }
    let Some(config) = config else {
        return Ok(graph);
    };
    for (id, transition) in policies {
        let transition_node = format!("transition:{transition}");
        if !graph.nodes.contains(&transition_node) {
            return Err(format!(
                "policy {id} governs {transition}, which no component declares: add the component that declares it to the composition, or remove the policy file"
            ));
        }
        graph.link(transition_node, format!("policy:{id}"));
        for component in &composition.components {
            if component.contract.is_some() && component.transitions.contains(transition) {
                graph.link(
                    format!("component:{}", component.id),
                    format!("policy:{id}"),
                );
            }
        }
    }
    for fixture in &config.fixtures {
        graph.nodes.insert(format!("fixture:{}", fixture.id));
    }
    for test in &config.tests {
        let test_node = format!("test:{}", test.id);
        if graph.nodes.contains(&test_node) {
            return Err(format!("test {} is declared twice", test.id));
        }
        let mut dependencies = vec![
            format!("transition:{}", test.transition),
            format!("binding:{}", test.binding),
        ];
        if let Some(fixture) = &test.fixture {
            dependencies.push(format!("fixture:{fixture}"));
        }
        for dependency in dependencies {
            if !graph.nodes.contains(&dependency) {
                return Err(format!(
                    "test {} names {dependency}, which is not declared: in Velocity.toml, set that `[[tests]]` entry's `transition` and `binding` (written `<Component>.<port>`) to ones the composition has",
                    test.id
                ));
            }
            graph.link(test_node.clone(), dependency);
        }
    }
    Ok(graph)
}

enum Selection<'a> {
    /// Every test, reusing stored passes.
    All,
    Affected(&'a BTreeSet<String>),
    /// Re-run the failing groups even if another command populated a cache entry.
    Recovery(&'a [String]),
    /// Run everything and compare against what is stored.
    Full,
}

#[derive(Deserialize, Serialize)]
struct StoredResult {
    id: String,
    transition: String,
    binding: String,
    fixture: String,
    fixture_kind: Option<String>,
    composition: String,
    build_provenance: String,
    /// Hash of everything the outcome was taken to depend on.
    inputs_key: String,
    /// Each input by name with its hash, so a later run can say which of them changed.
    #[serde(default)]
    inputs: Vec<(String, String)>,
    /// False when the test declared no inputs, so the key cannot stand for its sources.
    reusable: bool,
    /// UI traces the test exported, by name.
    traces: BTreeMap<String, String>,
    passed: bool,
}

fn result_ref(test: &str) -> String {
    format!("verification/{test}")
}

fn stored_result(store: &Store, test: &str) -> Option<(ObjectId, StoredResult)> {
    let id = store
        .read_ref(&result_ref(test))
        .unwrap_or_else(|error| die(error))?;
    let object = store.get(&id).unwrap_or_else(|error| die(error));
    // A result written in an older shape is treated as absent, not as an error.
    let result = serde_json::from_slice(&object.payload).ok()?;
    Some((id, result))
}

/// What the build behind a stored result read, when the check built the test binary itself.
/// It is kept in the result's own object. A result written before it was kept has none, and
/// goes on depending on whole package directories until the test next runs.
fn stored_read(store: &Store, id: &ObjectId) -> Option<Vec<built::Input>> {
    #[derive(Deserialize)]
    struct Read {
        #[serde(default)]
        read: Option<Vec<built::Input>>,
    }
    let object = store.get(id).ok()?;
    serde_json::from_slice::<Read>(&object.payload).ok()?.read
}

/// A result as it is written: itself, and what its build read when that is known.
#[derive(Serialize)]
struct WrittenResult<'a> {
    #[serde(flatten)]
    result: &'a StoredResult,
    #[serde(skip_serializing_if = "Option::is_none")]
    read: Option<&'a [built::Input]>,
}

// kw: cache hit skip unchanged
/// Whether a stored result can stand in for running the test again.
fn reuse(stored: Option<&StoredResult>, key: &str, declared_inputs: bool) -> bool {
    declared_inputs
        && stored.is_some_and(|result| result.reusable && result.passed && result.inputs_key == key)
}

/// What a full verification concludes when a rerun and a stored result share a key.
fn disagreement(stored: Option<&StoredResult>, key: &str, passed: bool) -> Option<String> {
    let stored = stored.filter(|result| result.reusable && result.inputs_key == key)?;
    (stored.passed != passed).then(|| {
        format!(
            "stored result says {} but this run {} with the same declared inputs: \
             the test is flaky or its `inputs` are incomplete",
            outcome_word(stored.passed),
            outcome_word(passed)
        )
    })
}

fn outcome_word(passed: bool) -> &'static str {
    if passed { "passed" } else { "failed" }
}

/// What one invocation found, for a person to read or, with `--json`, for an agent to parse.
#[derive(Default, Serialize)]
struct Report {
    #[serde(skip)]
    scopes: BTreeMap<String, Vec<PathBuf>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    recovery: Option<checkpoint::recovery::Repair>,
    #[serde(skip_serializing_if = "Option::is_none")]
    diagnosis: Option<checkpoint::recovery::Diagnosis>,
    invariants: exploration::Findings,
    /// What the composition's guards do to each group of components they connect.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    guards: Vec<exploration::GuardFinding>,
    contracts: BTreeMap<String, String>,
    verification: &'static str,
    review: &'static str,
    behavioral_changes: usize,
    behavior_diff: Vec<checkpoint::Difference>,
    revision: Option<String>,
    previous: Option<String>,
    checkpoint: Option<String>,
    last_good: Option<String>,
    ok: bool,
    composition: String,
    /// Each component, with the ports it needs and what is bound to each.
    needs: needs::Needs,
    /// How the composition the application describes differs from the one a person selected in
    /// the store: what its components need first, in words, then every difference by path. The
    /// tests ran against the application's; the change awaits acceptance. Where nobody has
    /// accepted one, only how what the components need differs from the last check.
    composition_change: Vec<String>,
    /// How `[[outside]]` in `Velocity.toml` differs from the declarations a person accepted
    /// with `bootstrap`: `added`, `removed` or `changed`, one line for each place. Empty until
    /// a person has accepted, and reported on every check until a person accepts again.
    outside_change: Vec<String>,
    /// Whether a person has accepted this store's `[[outside]]` declarations. Until then the
    /// check follows the file.
    outside_accepted: bool,
    tests: Vec<TestReport>,
    /// Commands from `[[checks]]`: a linter and the like. A failed one fails the run.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    checks: Vec<CheckReport>,
    ran: usize,
    reused: usize,
    failed: usize,
    /// Declared transitions that no policy file governs. The monitor refuses these, and a
    /// policy change could not select their tests.
    transitions_without_policy: Vec<String>,
    /// Declared transitions that no stored monitor trace has crossed.
    transitions_without_evidence: Vec<String>,
    /// The transitions among those that another local package may have tests for, each with
    /// that package. Only for what `next` says.
    #[serde(skip)]
    tested_elsewhere: BTreeMap<String, String>,
    /// What to write instead at a place of `effects_without_port` or
    /// `exemptions_outside_bindings` that a binding names in a way the scan does not follow.
    /// For the advice in `next`.
    #[serde(skip)]
    unfollowed: BTreeMap<String, String>,
    evidence_gap_diff: Option<checkpoint::GapDiff>,
    diagnostics: Vec<diagnostics::Diagnostic>,
    /// Tests whose latest result recorded no trace at all.
    tests_without_evidence: Vec<String>,
    /// Places outside test code that open a port with `velocity::outside_monitor`, as
    /// `file:line`. What runs there is not governed and leaves no evidence.
    outside_monitor: Vec<String>,
    /// Places outside test code and bindings that use the file system, the network, a child
    /// process or the clock directly, as `file:line path`. No port stands in front of them, so
    /// no policy governs them, no trace records them and no test can replace them. Any fails
    /// the check.
    effects_without_port: Vec<String>,
    /// The same, for places `[[outside]]` in `Velocity.toml` declares deliberate.
    effects_declared_outside: Vec<DeclaredOutside>,
    /// The application's direct dependencies: used only in bindings, declared free of effects
    /// under `[[effect_free]]`, or neither, with every place outside a binding that names one.
    /// It fails nothing.
    crates: crates::Findings,
    #[serde(skip)]
    direct_dependencies: BTreeSet<String>,
    /// Places outside test code and bindings that switch off Clippy's `disallowed-*` lists, as
    /// `file:line attribute`. The lists are what forbid a direct effect, so an exemption nobody
    /// declared fails the check. One covering a whole crate fails it wherever it is.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    exemptions_outside_bindings: Vec<String>,
    /// How the package's modules stand against `[[modules]]` in `Velocity.toml`. Absent when
    /// nothing is declared. A module naming something it does not list fails the check.
    #[serde(skip_serializing_if = "Option::is_none")]
    modules: Option<modules::Findings>,
    /// Lines of a `clippy.toml` or of `[[checks]]` that are gone, and what switches the lists of
    /// forbidden calls off from another file or the environment. Against what a person accepted
    /// with `bootstrap`, on every check; where nobody has, a line that is gone is said once.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    rules_loosened: Vec<String>,
    /// Whether a person has accepted this store's rules.
    rules_accepted: bool,
    /// Lines the `[[checks]]` table has and did not have at the last check. Each is a command,
    /// and it ran in this check. Said so that a person hears of it; it fails nothing.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    checks_added: Vec<String>,
    /// Values shaped like a credential in the traces this check collected: where each is,
    /// never what it is. A trace is stored and can become a baseline. It fails nothing.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    secrets_in_traces: Vec<TraceSecret>,
    /// The last run of the security gate, `cargo velocity secure`, on this store: a pointer,
    /// so a gate nobody ran lately is seen. Absent until the gate has run. It runs nothing
    /// and changes no verdict.
    #[serde(skip_serializing_if = "Option::is_none")]
    security: Option<secure::Pointer>,
    /// Files and directories of the project that test code names to read while it runs, which
    /// neither the build of the test binary read nor the `[[tests]]` entry lists under
    /// `inputs`. A pass is reused after one changes. Only for an entry whose pass depends on
    /// what its build read. It fails nothing.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    unlisted_reads: Vec<reads::Unlisted>,
    /// The approval mode `Velocity.toml` sets, the baselines this check set under it, and how
    /// many automatic baselines no person has confirmed.
    approval: approval::Summary,
    /// What to do about it, most pressing first.
    next: Vec<String>,
    /// What this check cost. `cargo velocity metrics` reads these back over the history.
    metrics: metrics::Metrics,
}

/// One credential-shaped value a trace recorded.
#[derive(Serialize)]
struct TraceSecret {
    test: String,
    trace: String,
    /// The transition whose values it is among, when the trace says.
    transition: Option<String>,
    /// `in`, `out`, or `view` for a line of a trace that is neither.
    side: &'static str,
    rule: &'static str,
    /// What may be shown of it: the rule's prefix and a length.
    shown: String,
}

#[derive(Serialize)]
struct TestReport {
    id: String,
    /// `passed`, `failed` or `reused`.
    status: &'static str,
    ok: bool,
    result: String,
    command: Vec<String>,
    /// Inputs whose content differs from the stored result this run replaced.
    changed_inputs: Vec<String>,
    traces: Vec<TraceReport>,
    problem: Option<String>,
    /// The end of the command's output, kept when it was captured and the test failed.
    output: Option<String>,
}

#[derive(Serialize)]
struct CheckReport {
    id: String,
    /// `passed`, `failed` or `reused`.
    status: &'static str,
    ok: bool,
    command: Vec<String>,
    /// The end of the command's output, kept when it was captured and the check failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    output: Option<String>,
}

/// The `[[checks]]` commands of one run. Those that have to run were started when this was made
/// and carry on while the tests are built and run; `finish` waits for them.
struct Checks {
    cache: Option<PathBuf>,
    passed_keys: BTreeMap<String, String>,
    started: Vec<StartedCheck>,
}

struct StartedCheck {
    id: String,
    command: Vec<String>,
    key: String,
    /// The command at work, or nothing when its last pass is reused.
    running: Option<std::thread::JoinHandle<Result<std::process::Output, String>>>,
}

// kw: parallel run commands
/// Starts the `[[checks]]` commands, reusing a pass while a check's inputs are unchanged. The
/// passes are remembered in the store's cache directory, which only `check` has, so every other
/// command runs them all.
///
/// Cargo lets one build at a time into a build directory, so a cargo command started beside the
/// test build would only wait for it. Each one is given a build directory of its own,
/// `velocity-checks` under the workspace's, unless its entry says `shared_target = true`.
fn start_checks(config: &VelocityConfig, full: bool, quiet: bool) -> Checks {
    let provenance = build_provenance(config);
    let cache = cache_file("checks.json");
    let passed_keys: BTreeMap<String, String> = cache
        .as_ref()
        .and_then(|path| fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    let mut started = Vec::new();
    for check in &config.checks {
        let Some((program, args)) = check.command.split_first() else {
            die(format!("check {} needs a `command`", check.id))
        };
        let (key, declared) = planning::check_key(check, &provenance);
        let reused = !full && planning::check_reuse(&passed_keys, &check.id, &key, declared);
        let running = (!reused).then(|| {
            let mut process = Command::new(program);
            process.args(args).stdin(std::process::Stdio::null());
            if program == "cargo"
                && !check.shared_target
                && let Some(target) = workspace(false)["target_directory"].as_str()
            {
                process.env("CARGO_TARGET_DIR", checks_target(Path::new(target)));
            }
            if quiet {
                eprintln!("running {}: {}", check.id, check.command.join(" "));
            } else {
                println!("running {}: {}", check.id, check.command.join(" "));
            }
            let program = program.clone();
            std::thread::spawn(move || {
                process
                    .output()
                    .map_err(|error| format!("{program} could not be started: {error}"))
            })
        });
        started.push(StartedCheck {
            id: check.id.clone(),
            command: check.command.clone(),
            key,
            running,
        });
    }
    Checks {
        cache,
        passed_keys,
        started,
    }
}

/// The build directory of the checks, under the workspace's, made here before anything is
/// started. Cargo makes a missing one under another name and moves it into place, so where the
/// test build and a check both find no `target/`, one can move the other's away while it is at
/// work, and the check fails for no reason of its own. Where this cannot be made, cargo says so.
fn checks_target(target: &Path) -> PathBuf {
    let checks = target.join("velocity-checks");
    let new = !target.exists();
    if fs::create_dir_all(&checks).is_ok() && new {
        // What cargo writes in a directory it makes: a backup leaves one with this file out.
        let _ = fs::write(
            target.join("CACHEDIR.TAG"),
            "Signature: 8a477f597d28d172789f06886806bc55\n# This file is a cache directory tag created by cargo velocity.\n# For information about cache directory tags see https://bford.info/cachedir/\n",
        );
    }
    checks
}

impl Checks {
    /// Waits for each command and says how it went, in the order `Velocity.toml` lists them.
    fn finish(mut self, quiet: bool) -> Vec<CheckReport> {
        let mut reports = Vec::new();
        for check in self.started {
            let Some(running) = check.running else {
                if !quiet {
                    println!("check {}: reused", check.id);
                }
                reports.push(CheckReport {
                    id: check.id,
                    status: "reused",
                    ok: true,
                    command: check.command,
                    output: None,
                });
                continue;
            };
            let (passed, all) = match running.join() {
                Ok(Ok(output)) => {
                    let mut all = output.stdout;
                    all.extend_from_slice(&output.stderr);
                    (output.status.success(), all)
                }
                Ok(Err(error)) => (false, error.into_bytes()),
                Err(_) => (false, b"the check could not be waited for".to_vec()),
            };
            if passed {
                self.passed_keys.insert(check.id.clone(), check.key);
            } else {
                self.passed_keys.remove(&check.id);
            }
            if !quiet {
                print!("{}", String::from_utf8_lossy(&all));
                if !all.is_empty() && !all.ends_with(b"\n") {
                    println!();
                }
                println!("check {}: {}", check.id, outcome_word(passed));
            }
            reports.push(CheckReport {
                id: check.id,
                status: if passed { "passed" } else { "failed" },
                ok: passed,
                command: check.command,
                output: (quiet && !passed).then(|| tail(&all, 60)),
            });
        }
        if let Some(path) = &self.cache
            && let Ok(bytes) = serde_json::to_vec(&self.passed_keys)
        {
            let _ = fs::create_dir_all(path.parent().expect("cache directory"))
                .and_then(|_| fs::write(path, bytes));
        }
        reports
    }
}

/// `check` for a `Velocity.toml` that holds nothing but `[[checks]]`: a workspace with no
/// application of its own, gating on commands such as a licence or advisory audit. The commands
/// run, a pass is reused as in any check, and the exit code is the verdict. There is no
/// composition, so nothing is traced and no revision is published.
fn gate(config: &VelocityConfig, store_dir: &str, json: bool, started: std::time::Instant) -> ! {
    let cache = Path::new(store_dir).join("cache");
    fs::create_dir_all(&cache).unwrap_or_else(|error| die(format!("{}: {error}", cache.display())));
    let _ = CACHE_DIR.set(cache);
    let checks = start_checks(config, false, json).finish(json);
    let ok = checks.iter().all(|check| check.ok);
    let mut next: Vec<String> = Vec::new();
    for check in checks.iter().filter(|check| !check.ok) {
        next.push(format!(
            "fix what the check {} reports (`{}`); its output is in this report",
            check.id,
            check.command.join(" ")
        ));
    }
    if next.is_empty() {
        next.push("continue".into());
    }
    if json {
        let report = serde_json::json!({
            "ok": ok,
            "diagnostics":diagnostics::checks(&checks),
            "checks": checks,
            "next": next,
            "elapsed_ms": started.elapsed().as_millis() as u64,
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&report).unwrap_or_else(|error| die(error))
        );
    } else {
        println!("verification={}", outcome_word(ok));
        for step in &next {
            println!("next: {step}");
        }
    }
    std::process::exit(if ok { 0 } else { 1 })
}

/// Runs the `[[checks]]` commands and waits for them.
#[cfg(test)]
fn run_checks(config: &VelocityConfig, full: bool, quiet: bool) -> Vec<CheckReport> {
    start_checks(config, full, quiet).finish(quiet)
}

#[derive(Serialize)]
struct TraceReport {
    name: String,
    /// `unchanged`, `unapproved`, `changed` or `missing`.
    verdict: &'static str,
    trace: Option<String>,
    approved: Option<String>,
    approver: Option<String>,
    /// Who set the baseline this trace was judged against: `person` or `auto`. Absent when
    /// there is none.
    baseline: Option<&'static str>,
    diff: Vec<String>,
    /// What the trace records, as text, when nobody has approved one for this scenario yet:
    /// the thing a person is being asked to accept.
    content: Option<String>,
}

/// A trace as text a person can review. A monitor trace is its decisions, one per line. A UI
/// trace is the view after each step.
fn trace_text(trace: &serde_json::Value) -> String {
    if let Some(outline) = trace["outline"].as_str() {
        return outline.to_owned();
    }
    let mut text = String::new();
    if let Some(start) = trace["initial_outline"].as_str() {
        text.push_str(&format!("at the start:\n{start}\n"));
    }
    for (index, step) in trace["steps"].as_array().into_iter().flatten().enumerate() {
        text.push_str(&format!(
            "step {} {}:\n{}\n",
            index + 1,
            canonical(&step["action"]),
            step["outline"].as_str().unwrap_or("")
        ));
    }
    if text.is_empty() {
        // Not a shape this tool knows; show it whole instead of showing nothing.
        return serde_json::to_string_pretty(trace).unwrap_or_default();
    }
    text
}

/// Prints the traces of a test's latest result, or the one named.
fn show(store: &Store, test: &str, name: Option<&str>) -> Result<(), String> {
    let (_, result) =
        stored_result(store, test).ok_or_else(|| format!("no stored result for test {test}"))?;
    if let Some(name) = name.filter(|name| !result.traces.contains_key(*name)) {
        let known: Vec<&str> = result.traces.keys().map(String::as_str).collect();
        return Err(format!(
            "{test} has no trace named {name}; it has: {}",
            known.join(", ")
        ));
    }
    let approved = approvals(store, test)?;
    for (trace, id) in &result.traces {
        if name.is_some_and(|name| name != trace) {
            continue;
        }
        let state = match approved.get(trace) {
            Some((_, approval)) if approval.trace == *id && approval.automatic => {
                "approved automatically, not confirmed by a person".to_owned()
            }
            Some((_, approval)) if approval.trace == *id => {
                format!("approved by {}", approval.approver)
            }
            Some((_, approval)) => format!("differs from the one {} approved", approval.approver),
            None => "not approved".to_owned(),
        };
        println!("== {trace} ({state}) {id}");
        println!("{}", trace_text(&trace_json(store, id)?).trim_end());
    }
    Ok(())
}

impl TestReport {
    fn print(&self) {
        match self.status {
            "reused" => println!("reused {}: result={} passed=true", self.id, self.result),
            _ => {
                if !self.changed_inputs.is_empty() {
                    println!("  changed: {}", self.changed_inputs.join(", "));
                }
                println!("result={} passed={}", self.result, self.status == "passed");
            }
        }
        for trace in &self.traces {
            let name = &trace.name;
            let id = trace.trace.as_deref().unwrap_or("");
            match trace.verdict {
                "unchanged" => println!("  trace {name}: unchanged ({id})"),
                "unapproved" => println!("  trace {name}: not approved yet ({id})"),
                "missing" => println!("  trace {name}: MISSING; approved but not produced"),
                _ => {
                    println!(
                        "  trace {name}: CHANGED from {} (approved by {}) to {id}",
                        trace.approved.as_deref().unwrap_or(""),
                        trace.approver.as_deref().unwrap_or("")
                    );
                    for line in &trace.diff {
                        println!("    {line}");
                    }
                }
            }
        }
        if let Some(problem) = &self.problem {
            eprintln!("cargo-velocity: {}: {problem}", self.id);
        }
    }
}

impl Report {
    fn print_summary(&self) {
        for line in needs::lines(&self.needs) {
            println!("{line}");
        }
        println!("verification={} review={}", self.verification, self.review);
        if let Some(id) = &self.checkpoint {
            println!("checkpoint={id}");
        }
        if let Some(id) = &self.last_good {
            println!("last-good={id}");
        }
        if !self.composition_change.is_empty() {
            println!("composition changed, not accepted yet:");
        }
        for line in &self.composition_change {
            println!("  {line}");
        }
        if !self.outside_change.is_empty() {
            println!("[[outside]] changed, not accepted by a person:");
        }
        for line in &self.outside_change {
            println!("  {line}");
        }
        for transition in &self.transitions_without_policy {
            println!("no policy: transition {transition} is governed by no policy file");
        }
        for transition in &self.transitions_without_evidence {
            println!("no evidence: transition {transition} is not crossed by any test");
        }
        for test in &self.tests_without_evidence {
            println!("no evidence: test {test} recorded no trace");
        }
        for place in &self.outside_monitor {
            println!("outside the monitor: {place} opens a port with no monitor in front of it");
        }
        for place in &self.effects_without_port {
            println!("no port: {place} reaches the outside world with no port");
        }
        for place in &self.exemptions_outside_bindings {
            println!("exemption: {place} switches off a rule against direct effects");
        }
        for line in &self.rules_loosened {
            println!("rule loosened: {line}");
        }
        for read in &self.unlisted_reads {
            println!(
                "unlisted read: {} names {}, which test {} does not list under inputs",
                read.at, read.path, read.test
            );
        }
        for place in &self.effects_declared_outside {
            println!(
                "declared outside: {} ({} direct effects): {}",
                place.path, place.uses, place.reason
            );
        }
        for line in self.crates.lines() {
            println!("{line}");
        }
        for line in self.approval.lines() {
            println!("{line}");
        }
        println!(
            "ran={} reused={} failed={}",
            self.ran, self.reused, self.failed
        );
        for step in &self.next {
            println!("next: {step}");
        }
    }

    /// Prints the JSON form when asked, then ends the process with the verdict.
    fn finish(self, json: bool) -> ! {
        if json {
            println!(
                "{}",
                serde_json::to_string_pretty(&self).unwrap_or_else(|error| die(error))
            );
        } else {
            self.print_summary();
        }
        std::process::exit(if self.ok { 0 } else { 1 });
    }
}

/// The last `lines` lines of a command's output.
fn tail(output: &[u8], lines: usize) -> String {
    let text = String::from_utf8_lossy(output);
    let all: Vec<&str> = text.lines().collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}

/// Runs the selected tests, reusing stored passes where nothing they depend on changed.
/// `quiet` captures each command's output for the report; otherwise it goes to the terminal
/// and each test's findings are printed as it finishes.
fn run_tests(
    store: &Store,
    store_dir: &str,
    config: &VelocityConfig,
    composition: &CompositionDescriptor,
    selection: Selection,
    quiet: bool,
    started: Option<Checks>,
) -> Report {
    let mut timing = metrics::Metrics::default();
    let phase = std::time::Instant::now();
    let provenance = build_provenance(config);
    let provenance_id = put_json(store, ObjectKind::BuildProvenance, &provenance);
    timing.phase("provenance", phase);
    let phase = std::time::Instant::now();
    // The composition the tests run against, which `check` allows to be ahead of the selected one.
    let composition_id = composition.store(store).unwrap_or_else(|error| die(error));
    let policies = compiled_policies(config).unwrap_or_else(|error| die(error));
    let full = matches!(selection, Selection::Full);
    let mut source_directories: BTreeMap<String, PathBuf> = BTreeMap::new();
    let mut report = Report {
        composition: composition_id.as_str().into(),
        needs: needs::of(composition),
        contracts: contracts::hashes(composition),
        invariants: exploration::evaluate(config, composition, None).unwrap_or_else(|e| die(e)),
        guards: exploration::guards(composition).unwrap_or_else(|e| die(e)),
        ..Report::default()
    };
    timing.phase("invariants", phase);
    // A linter and the like run with the whole application, not with a slice of its tests. They
    // are started here and work while the tests are built and run.
    let phase = std::time::Instant::now();
    let checks = match started {
        Some(started) => Some(started),
        None if matches!(selection, Selection::Affected(_)) => None,
        None => Some(start_checks(config, full, quiet)),
    };
    timing.phase("checks", phase);
    // The entries whose pass depends on what a build read, each with what that was.
    let mut reading: Vec<(&TestConfig, &str, Vec<built::Input>)> = Vec::new();
    for test in &config.tests {
        if let Selection::Affected(affected) = selection
            && !affected.contains(&format!("test:{}", test.id))
        {
            continue;
        }
        let previous = stored_result(store, &test.id);
        let read = previous.as_ref().and_then(|(id, _)| stored_read(store, id));
        let context = planning::Context {
            config,
            composition,
            policies: &policies,
            provenance_id: &provenance_id,
            contracts: &report.contracts,
        };
        let prepared = planning::prepare(
            test,
            &context,
            read.as_deref(),
            &mut source_directories,
            &mut timing,
        );
        let (command, declared_inputs) = (prepared.command.clone(), prepared.declared_inputs);
        let (inputs, key) = (prepared.inputs.clone(), prepared.key.clone());
        report
            .scopes
            .insert(test.id.clone(), prepared.scope.clone());
        let stored = previous.as_ref().map(|(_, result)| result);
        let force = matches!(selection,Selection::Recovery(ids) if ids.contains(&test.id));
        if !full && !force && reuse(stored, &key, declared_inputs) {
            let (id, result) = previous.as_ref().expect("reuse implies a stored result");
            let phase = std::time::Instant::now();
            let (traces, behaves) = judge_traces(store, &test.id, &result.traces, full);
            timing.phase("traces", phase);
            let entry = TestReport {
                id: test.id.clone(),
                status: "reused",
                ok: behaves,
                result: id.as_str().into(),
                command,
                changed_inputs: Vec::new(),
                traces,
                problem: None,
                output: None,
            };
            report.reused += 1;
            report.failed += usize::from(!entry.ok);
            if !quiet {
                entry.print();
            }
            report.tests.push(entry);
            if let (Some(package), Some(read)) = (planning::builds(test), read) {
                reading.push((test, package, read));
            }
            continue;
        }
        let changed_inputs = stored.map_or_else(Vec::new, |stored| {
            built::summarised(changed(&stored.inputs, &inputs))
        });
        let (program, args) = command
            .split_first()
            .expect("a test command is never empty");
        let trace_dir = env::temp_dir().join(format!(
            "cargo-velocity-{}-{}",
            std::process::id(),
            test.id.replace(|c: char| !c.is_ascii_alphanumeric(), "-")
        ));
        let _ = fs::remove_dir_all(&trace_dir);
        fs::create_dir_all(&trace_dir).unwrap_or_else(|error| die(error));
        let test_started = std::time::Instant::now();
        if quiet {
            eprintln!("running {}: {}", test.id, command.join(" "));
        } else {
            println!("running {}: {}", test.id, command.join(" "));
        }
        // Where the entry leaves the command to the check and the package's tests are one
        // binary, that binary is built once, or was already for the composition, and started
        // as cargo would start it. Anything else is the command as written.
        let (built, failed) = match planning::builds(test).map(|p| (p, built::build(p, quiet))) {
            Some((_, built::Outcome::One(built))) => (Some(built), None),
            Some((_, built::Outcome::Failed(_, said))) => (None, Some(said)),
            Some((_, built::Outcome::Other)) | None => (None, None),
        };
        // Cargo runs a package's test binaries one after another and stops at the first that
        // fails. So does this.
        let mut processes: Vec<(Option<&built::Binary>, Command)> = match &built {
            Some(built) => built
                .binaries
                .iter()
                .map(|binary| (Some(binary), binary.start(&[])))
                .collect(),
            None => {
                let mut process = Command::new(program);
                process.args(args);
                vec![(None, process)]
            }
        };
        for (_, process) in &mut processes {
            process.env(TRACE_DIR_VAR, &trace_dir);
        }
        let (passed, output) = if let Some(said) = failed {
            // The build failed, and what cargo said is the output.
            (false, quiet.then(|| tail(&said, 60)))
        } else if quiet {
            let mut all = Vec::new();
            if let Some(built) = &built {
                all.extend_from_slice(&built.said);
            }
            let mut passed = true;
            for (binary, process) in &mut processes {
                if let Some(binary) = binary {
                    all.extend_from_slice(binary.running().as_bytes());
                }
                let output = process.output().unwrap_or_else(|error| die(error));
                all.extend_from_slice(&output.stdout);
                all.extend_from_slice(&output.stderr);
                if !output.status.success() {
                    if let (Some(built), Some(binary)) = (&built, binary) {
                        all.extend_from_slice(built.failed(binary, &test.packages()[0]).as_bytes());
                    }
                    passed = false;
                    break;
                }
            }
            timing.split_tests(test_started.elapsed().as_millis() as u64, &all);
            (passed, Some(tail(&all, 60)))
        } else {
            let mut passed = true;
            for (binary, process) in &mut processes {
                if let Some(binary) = binary {
                    print!("{}", binary.running());
                }
                if !process
                    .status()
                    .unwrap_or_else(|error| die(error))
                    .success()
                {
                    passed = false;
                    break;
                }
            }
            (passed, None)
        };
        // What the build read stands for the test's sources from now on, when nothing the
        // test depended on changed while it was built and run. Otherwise the result is stored
        // as it was keyed, and a later check that finds a difference runs the test again.
        let read = built
            .as_ref()
            .and_then(|built| built.read.as_deref())
            .filter(|_| {
                let after = planning::prepare(
                    test,
                    &context,
                    read.as_deref(),
                    &mut source_directories,
                    &mut metrics::Metrics::default(),
                );
                after.inputs == inputs && after.whole == prepared.whole
            });
        let (inputs, stored_key) = match read {
            Some(read) => prepared.reading(read),
            None => (inputs, key.clone()),
        };
        if let (Some(package), Some(read)) = (planning::builds(test), read) {
            reading.push((test, package, read.to_vec()));
        }
        report
            .metrics
            .tests_ms
            .insert(test.id.clone(), test_started.elapsed().as_millis() as u64);
        timing.phase("tests", test_started);
        let phase = std::time::Instant::now();
        let mut collected = Vec::new();
        let traces =
            collect_traces(store, &trace_dir, &mut collected).unwrap_or_else(|error| die(error));
        let _ = fs::remove_dir_all(&trace_dir);
        // A trace is about to become history, and under automatic approval a baseline.
        for (name, value) in &collected {
            for hit in secure::scanners::trace_hits(&trace_text(value)) {
                report.secrets_in_traces.push(TraceSecret {
                    test: test.id.clone(),
                    trace: name.clone(),
                    transition: hit.transition,
                    side: hit.side,
                    rule: hit.rule,
                    shown: hit.shown,
                });
            }
        }
        report.ran += 1;
        let result = StoredResult {
            id: test.id.clone(),
            transition: test.transition.clone(),
            binding: test.binding.clone(),
            fixture: prepared.fixture_hash.clone(),
            fixture_kind: prepared.fixture_kind.clone(),
            composition: composition_id.as_str().into(),
            build_provenance: provenance_id.as_str().into(),
            inputs_key: stored_key,
            inputs,
            reusable: declared_inputs,
            traces,
            passed,
        };
        let id = put_json(
            store,
            ObjectKind::VerificationResult,
            &WrittenResult {
                result: &result,
                read,
            },
        );
        store
            .compare_and_swap_ref(
                &result_ref(&test.id),
                previous.as_ref().map(|(id, _)| id),
                &id,
            )
            .unwrap_or_else(|error| die(error));
        let (traces, behaves) = judge_traces(store, &test.id, &result.traces, full);
        timing.phase("traces", phase);
        let problem = disagreement(stored, &key, passed).filter(|_| full);
        let entry = TestReport {
            id: test.id.clone(),
            status: if passed { "passed" } else { "failed" },
            ok: passed && behaves && problem.is_none(),
            result: id.as_str().into(),
            command,
            changed_inputs,
            traces,
            problem,
            output: output.filter(|_| !passed),
        };
        report.failed += usize::from(!entry.ok);
        if !quiet {
            entry.print();
        }
        report.tests.push(entry);
    }
    // What is left of the checks once the tests are done.
    if let Some(checks) = checks {
        let phase = std::time::Instant::now();
        report.checks = checks.finish(quiet);
        timing.phase("checks", phase);
    }
    let declared: BTreeSet<String> = composition
        .components
        .iter()
        .flat_map(|component| component.transitions.iter().cloned())
        .collect();
    let governed: BTreeSet<String> = policies
        .iter()
        .map(|(_, transition, _)| transition.clone())
        .collect();
    report.transitions_without_policy = declared.difference(&governed).cloned().collect();
    report.ok = exploration::verified(&report.invariants)
        && report.guards.iter().all(exploration::GuardFinding::ok)
        && report.failed == 0
        && report.checks.iter().all(|check| check.ok)
        && report.transitions_without_policy.is_empty();
    let phase = std::time::Instant::now();
    let (crossed, silent) = evidence(store, config).unwrap_or_else(|error| die(error));
    report.transitions_without_evidence = declared.difference(&crossed).cloned().collect();
    report.tested_elsewhere = lenders(config, composition, &package_names(&source_directories));
    report.tests_without_evidence = silent;
    for (name, directory) in &source_directories {
        let found = outside_monitor_uses(name, directory).unwrap_or_else(|error| die(error));
        report.outside_monitor.extend(found);
    }
    timing.phase("evidence", phase);
    // The three scans of the source share one parse of each file, which whichever of them
    // misses its cache first pays for. That time is a phase of its own and is left out of
    // theirs, so no two phases count the same moment.
    let scan = |timing: &mut metrics::Metrics, name: &str, started, parsing| {
        timing.phase(name, started + (parsed::spent() - parsing));
    };
    let (phase, parsing) = (std::time::Instant::now(), parsed::spent());
    let mut effects = Vec::new();
    let mut named = Vec::new();
    for (name, directory) in &source_directories {
        let dependencies = direct_dependencies(directory, &source_directories);
        let found = scanned_in(name, directory, &dependencies).unwrap_or_else(|error| die(error));
        effects.extend(found.effects);
        report.unfollowed.extend(found.hints);
        named.extend(found.crates);
        report
            .direct_dependencies
            .extend(dependencies.into_values());
    }
    let free = crates::declared(&config.effect_free).unwrap_or_else(|error| die(error));
    let held = crates::ACCEPTED
        .accepted(store)
        .unwrap_or_else(|error| die(error));
    report.crates = crates::classified(&report.direct_dependencies, &named, &free, held.as_deref());
    (
        report.effects_without_port,
        report.exemptions_outside_bindings,
        report.effects_declared_outside,
    ) = declared_outside(config, effects).unwrap_or_else(|error| die(error));
    let held = rules::accepted(store).unwrap_or_else(|error| die(error));
    let change = rules::changed(&rules::read(config), held.as_ref(), store_dir);
    report.rules_accepted = held.is_some();
    (report.rules_loosened, report.checks_added) = (change.loosened, change.added);
    // An effect with no port goes round the monitor, and an exemption switches off the rule
    // against one. Either fails the run; only a place a person declared is let through. So does
    // a crate that is not in the list a person accepted, where a person has accepted one.
    report.ok = report.ok
        && !report.crates.fails()
        && report.exemptions_outside_bindings.is_empty()
        && report.effects_without_port.is_empty();
    scan(&mut timing, "effects", phase, parsing);
    // Said, and nothing more: what a test reads while it runs is the application's to list.
    // A full verification runs everything whatever was listed, so it has nothing to say here.
    if !full {
        let (phase, parsing) = (std::time::Instant::now(), parsed::spent());
        for (test, package, read) in &reading {
            let found = built::unlisted_reads(test, package, read).unwrap_or_else(|e| die(e));
            report.unlisted_reads.extend(found);
        }
        scan(&mut timing, "reads", phase, parsing);
    }
    let (phase, parsing) = (std::time::Instant::now(), parsed::spent());
    report.modules = module_findings(config).unwrap_or_else(|error| die(error));
    report.ok = report.ok && report.modules.as_ref().is_none_or(modules::Findings::ok);
    scan(&mut timing, "modules", phase, parsing);
    if !parsed::spent().is_zero() {
        timing
            .phases_ms
            .insert("parse".into(), parsed::spent().as_millis() as u64);
    }
    report.metrics.phases_ms = timing.phases_ms;
    report
        .metrics
        .phases_ms
        .insert("metadata".into(), metadata_ms());
    report.verification = if report.ok { "passed" } else { "failed" };
    let pinned_drift = report
        .tests
        .iter()
        .flat_map(|t| &t.traces)
        .any(|t| matches!(t.verdict, "changed" | "missing"));
    report.review = if pinned_drift
        || !exploration::verified(&report.invariants)
        || !report.guards.iter().all(exploration::GuardFinding::ok)
        || !report.outside_monitor.is_empty()
        || !report.effects_without_port.is_empty()
        || report.crates.review()
        || !report.rules_loosened.is_empty()
        || !report.checks_added.is_empty()
        || !report.secrets_in_traces.is_empty()
        || !report.tests_without_evidence.is_empty()
        || !report.transitions_without_evidence.is_empty()
    {
        "available"
    } else {
        "clear"
    };
    report.diagnostics = diagnostics::collect(&report);
    report.next = next_steps(&report, store_dir);
    report
}

/// The names of the inputs that differ between a stored result and this run.
fn changed(before: &[(String, String)], now: &[(String, String)]) -> Vec<String> {
    let before: BTreeMap<&String, &String> =
        before.iter().map(|(name, hash)| (name, hash)).collect();
    let now: BTreeMap<&String, &String> = now.iter().map(|(name, hash)| (name, hash)).collect();
    let names: BTreeSet<&String> = before.keys().chain(now.keys()).copied().collect();
    names
        .into_iter()
        .filter(|name| before.get(name) != now.get(name))
        .cloned()
        .collect()
}

/// The transitions of components whose binding comes from another local package, each with that
/// package, where no `[[tests]]` entry runs its tests. The library's own tests cross them, and
/// an entry is all it takes for that evidence to be this application's too.
fn lenders(
    config: &VelocityConfig,
    composition: &CompositionDescriptor,
    local: &BTreeSet<String>,
) -> BTreeMap<String, String> {
    let tested: BTreeSet<String> = config
        .tests
        .iter()
        .flat_map(|test| command_packages(test.package.as_ref(), &test.command))
        .collect();
    let mut lenders = BTreeMap::new();
    for binding in &composition.bindings {
        let package = &binding.crate_name;
        if !local.contains(package)
            || tested.contains(package)
            || FRAMEWORK_PACKAGES.contains(&package.as_str())
        {
            continue;
        }
        let owner = composition
            .components
            .iter()
            .filter(|component| component.id == binding.component);
        for transition in owner.flat_map(|component| &component.transitions) {
            lenders.insert(transition.clone(), package.clone());
        }
    }
    lenders
}

/// What the stored results prove was exercised: the transitions crossed in any test's monitor
/// traces, and the tests whose latest result has no trace of any kind. A test that has never
/// run is not listed; it has no result to be silent in.
fn evidence(
    store: &Store,
    config: &VelocityConfig,
) -> Result<(BTreeSet<String>, Vec<String>), String> {
    let (mut crossed, mut silent) = (BTreeSet::new(), Vec::new());
    for test in &config.tests {
        let Some((_, result)) = stored_result(store, &test.id) else {
            continue;
        };
        if result.traces.is_empty() {
            silent.push(test.id.clone());
        }
        for id in result.traces.values() {
            let trace = trace_json(store, id)?;
            if trace["kind"] != "monitor" {
                continue;
            }
            for transition in trace["transitions"].as_array().into_iter().flatten() {
                crossed.extend(transition.as_str().map(str::to_owned));
            }
        }
    }
    Ok((crossed, silent))
}

/// How the step for an unapproved trace ends. Left out where a check sets baselines itself.
const NO_APPROVAL_NEEDED: &str = "No approval is needed to continue development.";

/// What to write at those of these places a binding names in a way the scan does not follow,
/// each answer once.
fn unfollowed(report: &Report, places: &[String]) -> String {
    let hints: BTreeSet<&String> = places
        .iter()
        .filter_map(|place| report.unfollowed.get(place))
        .collect();
    hints.iter().map(|hint| format!(" {hint}.")).collect()
}

// kw: hints what to do suggestions
/// What to do about a report, most pressing first.
fn next_steps(report: &Report, store_dir: &str) -> Vec<String> {
    let mut steps = Vec::new();
    for (id, f) in &report.invariants {
        if f.result.verdict != velocity_core::Verdict::Verified {
            steps.push(exploration::describe(id, f))
        }
    }
    for finding in &report.guards {
        steps.extend(exploration::describe_guards(finding));
    }
    let with = |verdict: &str| -> Vec<&TestReport> {
        report
            .tests
            .iter()
            .filter(|test| test.traces.iter().any(|trace| trace.verdict == verdict))
            .collect()
    };
    for test in report.tests.iter().filter(|test| test.status == "failed") {
        steps.push(format!(
            "fix the failing test {}; its output is in this report",
            test.id
        ));
    }
    for check in report.checks.iter().filter(|check| !check.ok) {
        steps.push(format!(
            "fix what the check {} reports (`{}`); its output is in this report",
            check.id,
            check.command.join(" ")
        ));
    }
    for test in with("changed").into_iter().chain(with("missing")) {
        steps.push(format!("{} differs from what was approved. Inspect the diff and repair unintended changes. Intended changes can proceed in development.",test.id));
    }
    for test in with("missing") {
        for trace in test.traces.iter().filter(|t| t.verdict == "missing") {
            steps.push(format!(
                "{}/{} has a baseline and this run produced no such trace. Restore the test if you did not mean to remove or rename it. If you did, tell the person, who retires the baseline at a terminal with `{}`. Do not run it yourself",
                test.id,
                trace.name,
                approval::retire_command(store_dir, &test.id, &trace.name)
            ));
        }
    }
    for test in with("unapproved") {
        steps.push(format!(
            "Review new behavior with `cargo velocity show {store_dir} {}`. {NO_APPROVAL_NEEDED}",
            test.id
        ));
    }
    for transition in &report.transitions_without_policy {
        steps.push(format!(
            "no policy file governs transition {transition}: put one in velocity/policies/ (`cargo velocity add transition {transition} --port=<id> --capability=<id>` creates it), or list a policy kept elsewhere under [[policies]] in Velocity.toml and have your policies() load that file too"
        ));
    }
    for transition in &report.transitions_without_evidence {
        let own = format!("add a test that crosses transition {transition}");
        steps.push(match report.tested_elsewhere.get(transition) {
            Some(package) => format!(
                "{own}, or, if the tests of package {package} do, have them run here: add a [[tests]] entry to Velocity.toml with package = \"{package}\""
            ),
            None => own,
        });
    }
    for test in &report.tests_without_evidence {
        steps.push(format!(
            "test {test} never reached a monitor: make it call a transition, or remove it from Velocity.toml"
        ));
    }
    if !report.outside_monitor.is_empty() {
        steps.push(format!(
            "code outside tests opens a port with `velocity::outside_monitor` at {}: what runs there is not governed and leaves no evidence. If you added one, call the transition instead; otherwise name them to the person, who decides whether each stays",
            report.outside_monitor.join(", ")
        ));
    }
    if !report.effects_without_port.is_empty() {
        let given = |place: &String| {
            let used = place.rsplit(' ').next().unwrap_or_default();
            effects::given(used)
        };
        let hint = match report.effects_without_port.iter().any(given) {
            true => {
                " What the program is started with, an environment variable or standard input, is read in `main.rs` and handed on as a value, or where a binding is made, in an `impl` block of its struct."
            }
            false => "",
        };
        steps.push(format!(
            "code reaches the outside world with no port at {}: no policy governs it, no trace records it and no test can stand in for it, so this fails the check. Put each behind a port, in a binding, and call it from a transition; or remove the effect. Do not declare it under [[outside]] in Velocity.toml yourself: that is a person's decision. If one is meant to stay, such as code that hosts the application or runs before a monitor can exist, name it to the person, who may declare it there with a reason.{hint}{}",
            report.effects_without_port.join(", "),
            unfollowed(report, &report.effects_without_port)
        ));
    }
    if let Some(found) = report.modules.as_ref().filter(|found| !found.ok()) {
        let mut said = Vec::new();
        if !found.violations.is_empty() {
            said.push(format!(
                "a module names something [[modules]] in Velocity.toml does not list for it: {}. Use what the module already may, or move the code to a module that may name it. Adding to a module's list changes the design: do it only when asked, and say so",
                found.violations.join("; ")
            ));
        }
        if !found.undeclared.is_empty() {
            said.push(format!(
                "no [[modules]] entry for: {}. `cargo velocity modules` prints one for each module as the code stands",
                found.undeclared.join(", ")
            ));
        }
        if !found.unknown.is_empty() {
            said.push(found.unknown.join("; "));
        }
        steps.push(said.join(". "));
    }
    if !report.exemptions_outside_bindings.is_empty() {
        steps.push(format!(
            "an `allow` switches off a rule against direct effects at {}: remove it and put the effect behind a port, called from a transition. A binding needs none, because #[binding] carries its own, and a free function a binding calls may have one. Otherwise only a file a person declared under [[outside]] in Velocity.toml may carry one, and never for a whole crate.{}",
            report.exemptions_outside_bindings.join(", "),
            unfollowed(report, &report.exemptions_outside_bindings)
        ));
    }
    for read in &report.unlisted_reads {
        steps.push(format!(
            "a test names {} at {} to read while it runs, and neither the build of the test binary nor `inputs` covers it, so a pass is reused after it changes: add \"{}\" to `inputs` in the [[tests]] entry {} of Velocity.toml",
            read.path, read.at, read.path, read.test
        ));
    }
    if !report.rules_loosened.is_empty() {
        let step = rules::step(&report.rules_loosened, report.rules_accepted, store_dir);
        steps.insert(0, step);
    }
    if !report.checks_added.is_empty() {
        steps.push(format!(
            "[[checks]] in Velocity.toml has a command it did not have at the last check ({}), and it ran in this one: if you added it, name it to the person and say why",
            report.checks_added.join("; ")
        ));
    }
    if !report.secrets_in_traces.is_empty() {
        let places: Vec<String> = report
            .secrets_in_traces
            .iter()
            .map(|secret| format!("{}/{} ({})", secret.test, secret.trace, secret.rule))
            .collect();
        steps.push(format!(
            "a value shaped like a credential was recorded in a trace ({}), which is stored and can become a baseline: use a fixed, plainly fake value in the test, or tell the person the transition needs `trace: hashes` in its policy. Changing a policy is theirs to ask for",
            places.join("; ")
        ));
    }
    for place in &report.effects_declared_outside {
        if place.uses == 0 {
            steps.push(format!(
                "[[outside]] {} in Velocity.toml no longer matches any direct effect or exemption: remove it, and name the removal to the person, who accepts the shorter list",
                place.path
            ));
        }
    }
    steps
}

/// A person's acceptance of one trace as the expected behavior of a scenario. Each approval
/// names the one it replaces, so the history of what was accepted, and by whom, is kept.
#[derive(Deserialize, Serialize)]
struct TraceApproval {
    test: String,
    name: String,
    trace: String,
    approver: String,
    previous: Option<String>,
    /// Set by a passing check under `[approval] mode = "auto"`, never by `approve`. An approval
    /// written before this field existed is a person's.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    automatic: bool,
    /// The check this baseline was taken from, as its feedback revision. Automatic ones only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    check: Option<String>,
    /// Set when a person retired the baseline: `trace` is the baseline that was retired,
    /// `approver` who retired it and `check` the check that showed it missing. The scenario has
    /// no baseline while its ref holds one of these, and `rollback` brings the baseline back.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    retired: bool,
}

impl TraceApproval {
    /// Who set it, as the report says it.
    fn origin(&self) -> &'static str {
        if self.automatic { "auto" } else { "person" }
    }
}

fn approval_ref(test: &str, name: &str) -> String {
    format!("approved-trace/{test}/{name}")
}

/// What a new approval of a scenario replaces: the approval in force, or what its ref holds
/// when that is a retirement.
fn replaced(
    store: &Store,
    name: &str,
    previous: Option<&(ObjectId, TraceApproval)>,
) -> Result<Option<ObjectId>, String> {
    match previous {
        Some((id, _)) => Ok(Some(id.clone())),
        None => store.read_ref(name).map_err(|error| error.to_string()),
    }
}

/// The current approval for each of a test's scenarios, with the approval object's id. A
/// scenario whose baseline a person retired has none.
fn approvals(
    store: &Store,
    test: &str,
) -> Result<BTreeMap<String, (ObjectId, TraceApproval)>, String> {
    let prefix = approval_ref(test, "");
    let mut found = BTreeMap::new();
    for (name, id) in store.refs().map_err(|error| error.to_string())? {
        let Some(scenario) = name.strip_prefix(&prefix) else {
            continue;
        };
        let object = store.get(&id).map_err(|error| error.to_string())?;
        if object.kind != ObjectKind::TraceApproval {
            return Err(format!("ref {name} does not point at a trace approval"));
        }
        let approval: TraceApproval =
            serde_json::from_slice(&object.payload).map_err(|e| e.to_string())?;
        if !approval.retired {
            found.insert(scenario.to_owned(), (id, approval));
        }
    }
    Ok(found)
}

/// How one scenario's trace from this run stands against what was approved.
#[derive(Debug, Eq, PartialEq)]
enum Behavior {
    Unchanged,
    /// Nobody has accepted a trace for this scenario yet.
    Unapproved,
    /// The run produced a different trace from the approved one, whose id this carries.
    Changed(String),
    /// A trace is approved for this scenario but the run did not produce one.
    Missing,
}

// kw: snapshot golden diff expected actual
fn compare_traces(
    produced: &BTreeMap<String, String>,
    approved: &BTreeMap<String, String>,
) -> BTreeMap<String, Behavior> {
    let mut verdicts = BTreeMap::new();
    for (name, trace) in produced {
        let verdict = match approved.get(name) {
            None => Behavior::Unapproved,
            Some(accepted) if accepted == trace => Behavior::Unchanged,
            Some(accepted) => Behavior::Changed(accepted.clone()),
        };
        verdicts.insert(name.clone(), verdict);
    }
    for name in approved.keys() {
        verdicts.entry(name.clone()).or_insert(Behavior::Missing);
    }
    verdicts
}

/// Development reports differences for review. Full verification requires exact baselines.
fn behavior_holds(verdicts: &BTreeMap<String, Behavior>, full: bool) -> bool {
    !full || verdicts.values().all(|v| matches!(v, Behavior::Unchanged))
}

/// Judges each scenario against its approved trace and says whether the run stands.
fn judge_traces(
    store: &Store,
    test: &str,
    produced: &BTreeMap<String, String>,
    full: bool,
) -> (Vec<TraceReport>, bool) {
    let approved = approvals(store, test).unwrap_or_else(|error| die(error));
    let accepted: BTreeMap<String, String> = approved
        .iter()
        .map(|(name, (_, approval))| (name.clone(), approval.trace.clone()))
        .collect();
    let verdicts = compare_traces(produced, &accepted);
    let reports = verdicts
        .iter()
        .map(|(name, verdict)| {
            let (word, diff) = match verdict {
                Behavior::Unchanged => ("unchanged", Vec::new()),
                Behavior::Unapproved => ("unapproved", Vec::new()),
                Behavior::Missing => ("missing", Vec::new()),
                Behavior::Changed(was) => {
                    let lines = trace_json(store, was)
                        .and_then(|old| {
                            Ok(diff_json("", &old, &trace_json(store, &produced[name])?))
                        })
                        .unwrap_or_else(|error| die(error));
                    ("changed", lines)
                }
            };
            TraceReport {
                name: name.clone(),
                verdict: word,
                trace: produced.get(name).cloned(),
                approved: accepted.get(name).cloned(),
                approver: approved
                    .get(name)
                    .map(|(_, approval)| approval.approver.clone()),
                baseline: approved.get(name).map(|(_, approval)| approval.origin()),
                diff,
                content: (word == "unapproved").then(|| {
                    trace_json(store, &produced[name])
                        .map(|trace| trace_text(&trace))
                        .unwrap_or_else(|error| die(error))
                }),
            }
        })
        .collect();
    (reports, behavior_holds(&verdicts, full))
}

fn trace_json(store: &Store, id: &str) -> Result<serde_json::Value, String> {
    let id = ObjectId::from_hex(id).map_err(|error| error.to_string())?;
    let object = store.get(&id).map_err(|error| error.to_string())?;
    serde_json::from_slice(&object.payload).map_err(|error| error.to_string())
}

// kw: accept snapshot golden baseline update
/// Accepts traces from a test's latest result as its expected behavior.
fn approve(store: &Store, test: &str, approver: &str, names: &[String]) -> Result<(), String> {
    if approver == approval::AUTO {
        return Err(format!(
            "`{}` is the name automatic approvals carry; approve under your own",
            approval::AUTO
        ));
    }
    let (result_id, result) =
        stored_result(store, test).ok_or_else(|| format!("no stored result for test {test}"))?;
    if !result.passed {
        return Err(format!(
            "the latest run of {test} failed; only traces from a passing run can be approved"
        ));
    }
    let chosen: Vec<&String> = if names.is_empty() {
        result.traces.keys().collect()
    } else {
        names.iter().collect()
    };
    if chosen.is_empty() {
        return Err(format!("the latest run of {test} produced no traces"));
    }
    let current = approvals(store, test)?;
    for name in chosen {
        let trace = result.traces.get(name).ok_or_else(|| {
            let known: Vec<&str> = result.traces.keys().map(String::as_str).collect();
            format!(
                "{test} produced no trace named {name}; it produced: {}",
                known.join(", ")
            )
        })?;
        let previous = current.get(name);
        // The same trace again is nothing new, unless only a check has accepted it so far: a
        // person's approval over an automatic baseline confirms it.
        let confirms =
            previous.is_some_and(|(_, approval)| approval.trace == *trace && approval.automatic);
        if !confirms && previous.is_some_and(|(_, approval)| approval.trace == *trace) {
            println!("{name}: already approved ({trace})");
            continue;
        }
        let replaces = replaced(store, &approval_ref(test, name), previous)?;
        let approval = TraceApproval {
            test: test.to_owned(),
            name: name.clone(),
            trace: trace.clone(),
            approver: approver.to_owned(),
            previous: replaces.as_ref().map(|id| id.as_str().to_owned()),
            automatic: false,
            check: None,
            retired: false,
        };
        let id = put_json(store, ObjectKind::TraceApproval, &approval);
        store
            .compare_and_swap_ref(&approval_ref(test, name), replaces.as_ref(), &id)
            .map_err(|error| error.to_string())?;
        println!(
            "{name}: {} {trace} by {approver} (approval={}, from result {})",
            if confirms {
                "confirmed the automatic baseline"
            } else {
                "approved"
            },
            id.as_str(),
            result_id.as_str()
        );
    }
    Ok(())
}

/// A JSON value as text with object keys in sorted order, whatever order it was built in.
fn canonical(value: &serde_json::Value) -> String {
    use serde_json::Value;
    match value {
        Value::Object(fields) => {
            let sorted: BTreeMap<&String, &Value> = fields.iter().collect();
            let parts: Vec<String> = sorted
                .into_iter()
                .map(|(key, value)| format!("{}:{}", Value::from(key.as_str()), canonical(value)))
                .collect();
            format!("{{{}}}", parts.join(","))
        }
        Value::Array(items) => {
            let parts: Vec<String> = items.iter().map(canonical).collect();
            format!("[{}]", parts.join(","))
        }
        other => other.to_string(),
    }
}

/// The differences between two JSON values, one line each, addressed by path. Multi-line
/// strings are compared line by line.
fn diff_json(path: &str, old: &serde_json::Value, new: &serde_json::Value) -> Vec<String> {
    use serde_json::Value;
    if old == new {
        return Vec::new();
    }
    let at = |key: &str| {
        if path.is_empty() {
            key.to_owned()
        } else {
            format!("{path}.{key}")
        }
    };
    match (old, new) {
        (Value::Object(left), Value::Object(right)) => {
            let keys: BTreeSet<&String> = left.keys().chain(right.keys()).collect();
            keys.into_iter()
                .flat_map(|key| match (left.get(key), right.get(key)) {
                    (Some(a), Some(b)) => diff_json(&at(key), a, b),
                    (Some(a), None) => vec![format!("- {}: {}", at(key), canonical(a))],
                    (None, Some(b)) => vec![format!("+ {}: {}", at(key), canonical(b))],
                    (None, None) => Vec::new(),
                })
                .collect()
        }
        (Value::Array(left), Value::Array(right)) => (0..left.len().max(right.len()))
            .flat_map(|index| {
                let here = format!("{path}[{index}]");
                match (left.get(index), right.get(index)) {
                    (Some(a), Some(b)) => diff_json(&here, a, b),
                    (Some(a), None) => vec![format!("- {here}: {}", canonical(a))],
                    (None, Some(b)) => vec![format!("+ {here}: {}", canonical(b))],
                    (None, None) => Vec::new(),
                }
            })
            .collect(),
        (Value::String(left), Value::String(right))
            if left.contains('\n') || right.contains('\n') =>
        {
            let mut lines = vec![format!("{path}:")];
            lines.extend(diff_lines(left, right));
            lines
        }
        _ => vec![format!("{path}: {} -> {}", canonical(old), canonical(new))],
    }
}

/// The lines only in `old` (`-`) and only in `new` (`+`), in order.
fn diff_lines<'a>(old: &'a str, new: &'a str) -> Vec<String> {
    let (a, b): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    // common[i][j] is the length of the longest common subsequence of a[i..] and b[j..].
    let mut common = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            common[i][j] = if a[i] == b[j] {
                common[i + 1][j + 1] + 1
            } else {
                common[i + 1][j].max(common[i][j + 1])
            };
        }
    }
    let (mut i, mut j, mut out) = (0, 0, Vec::new());
    // An indented line belongs to the nearest less indented line above it, such as a call's
    // values under the call. A change is shown under that line, marked `@`, so it says what it
    // is in.
    let parent = |lines: &[&'a str], index: usize| -> Option<&'a str> {
        let indent = |line: &str| line.len() - line.trim_start().len();
        lines[..index]
            .iter()
            .rev()
            .find(|line| indent(line) < indent(lines[index]))
            .map(|line| line.trim_start())
    };
    let mut shown = None;
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            i += 1;
            j += 1;
            continue;
        }
        let (sign, line, heading) =
            if j == b.len() || (i < a.len() && common[i + 1][j] >= common[i][j + 1]) {
                i += 1;
                ('-', a[i - 1], parent(&a, i - 1))
            } else {
                j += 1;
                ('+', b[j - 1], parent(&b, j - 1))
            };
        if let Some(heading) = heading
            && shown != Some(heading)
        {
            out.push(format!("  @ {heading}"));
        }
        shown = heading;
        out.push(format!("  {sign} {}", line.trim_start()));
    }
    out
}

/// Stores every trace the test exported and returns their ids by name. Each trace as it was
/// read is left in `collected`, by name, for whoever wants to look at it without reading the
/// store again.
fn collect_traces(
    store: &Store,
    directory: &Path,
    collected: &mut Vec<(String, serde_json::Value)>,
) -> Result<BTreeMap<String, String>, String> {
    let mut traces = BTreeMap::new();
    for entry in fs::read_dir(directory).map_err(|error| error.to_string())? {
        let path = entry.map_err(|error| error.to_string())?.path();
        if path.extension().and_then(|extension| extension.to_str()) != Some("json") {
            continue;
        }
        let Some(name) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        let payload = fs::read(&path).map_err(|error| error.to_string())?;
        let value = serde_json::from_slice::<serde_json::Value>(&payload)
            .map_err(|error| format!("trace {name} is not JSON: {error}"))?;
        collected.push((name.to_owned(), value));
        let id = store
            .put(&Object {
                kind: ObjectKind::Trace,
                payload,
            })
            .map_err(|error| error.to_string())?;
        traces.insert(name.to_owned(), id.as_str().to_owned());
    }
    Ok(traces)
}

fn build_provenance(config: &VelocityConfig) -> serde_json::Value {
    // Asking rustc and cargo who they are takes a moment, and one run has one configuration.
    static KNOWN: std::sync::OnceLock<serde_json::Value> = std::sync::OnceLock::new();
    KNOWN.get_or_init(|| provenance_of(config)).clone()
}

fn provenance_of(config: &VelocityConfig) -> serde_json::Value {
    let build = config.build.as_ref();
    // Both are asked every time, since nothing cheaper says for certain which toolchain a
    // name on the path stands for today. They are asked at once and not one after the other.
    let [rustc, cargo] = ["rustc", "cargo"].map(|program| {
        Command::new(program)
            .arg("--version")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap_or_else(|error| die(error))
    });
    let said = |asked: std::process::Child| -> String {
        let output = asked.wait_with_output().unwrap_or_else(|error| die(error));
        String::from_utf8_lossy(&output.stdout).trim().into()
    };
    serde_json::json!({
        "rustc": said(rustc),
        "cargo": said(cargo),
        "profile": build.and_then(|build| build.profile.clone()).unwrap_or_else(|| "dev".into()),
        "target": build.and_then(|build| build.target.clone()),
        "features": build.and_then(|build| build.features.clone()).unwrap_or_default(),
        "rustflags": build.and_then(|build| build.rustflags.clone()).unwrap_or_default(),
        "cargo_lock": optional_hash("Cargo.lock"),
        "toolchain": optional_hash("rust-toolchain.toml"),
        "cargo_config": optional_hash(".cargo/config.toml"),
    })
}

fn optional_hash(path: &str) -> Option<String> {
    fs::read(path).ok().map(|bytes| hash_bytes(&bytes))
}
fn hash_file(path: &str) -> String {
    hash_bytes(&fs::read(path).unwrap_or_else(|error| die(format!("{path}: {error}"))))
}
fn hash_bytes(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Where `check` keeps answers it can reuse, inside its store. Unset for every other command,
/// which then ask afresh.
static CACHE_DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

fn cache_file(name: &str) -> Option<PathBuf> {
    CACHE_DIR.get().map(|directory| directory.join(name))
}

/// The workspace as this process knows it, whether it came from the cache, and how long cargo
/// took when it was asked.
static WORKSPACE: std::sync::Mutex<Option<(serde_json::Value, bool)>> = std::sync::Mutex::new(None);
static METADATA_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn metadata_ms() -> u64 {
    METADATA_MS.load(std::sync::atomic::Ordering::Relaxed)
}

/// What a stored workspace description depends on: the workspace manifest, the lock file, the
/// manifest of every local package, and the places in each where cargo finds a target.
fn workspace_files(workspace: &serde_json::Value) -> Vec<(String, Option<String>)> {
    let root = Path::new(workspace["workspace_root"].as_str().unwrap_or(""));
    let mut files = vec![root.join("Cargo.toml"), root.join("Cargo.lock")];
    for package in workspace["packages"].as_array().into_iter().flatten() {
        files.extend(package["manifest_path"].as_str().map(PathBuf::from));
    }
    files.sort();
    files.dedup();
    let mut held: Vec<(String, Option<String>)> = files
        .iter()
        .map(|path| {
            let name = path.display().to_string();
            let hash = optional_hash(&name);
            (name, hash)
        })
        .collect();
    // A target can be added with no manifest changing: cargo finds a new file under `tests`.
    for manifest in files.iter().filter(|path| path.ends_with("Cargo.toml")) {
        if let Some(package) = manifest.parent() {
            held.push((
                format!("targets:{}", package.display()),
                Some(built::found_targets(package)),
            ));
        }
    }
    held
}

/// The crates the code of a local package that ships may name: its dependencies that are
/// neither only for tests nor only for its build script, on any target, with those a feature
/// that is off would bring in.
fn direct_crates(
    metadata: &serde_json::Value,
    node: &serde_json::Value,
) -> Vec<crates::Dependency> {
    let list = |value: &serde_json::Value| value.as_array().cloned().unwrap_or_default();
    let packages = metadata["packages"].as_array();
    let package = |id: &serde_json::Value| {
        packages
            .into_iter()
            .flatten()
            .find(|package| package["id"] == *id)
    };
    let text = |value: &serde_json::Value| value.as_str().unwrap_or_default().to_owned();
    let mut found = Vec::new();
    for dependency in list(&node["deps"]) {
        let ships = list(&dependency["dep_kinds"])
            .iter()
            .any(|kind| kind["kind"].is_null());
        let Some(package) = package(&dependency["pkg"]).filter(|_| ships) else {
            continue;
        };
        found.push(crates::Dependency {
            name: text(&dependency["name"]),
            package: text(&package["name"]),
            directory: package["source"]
                .is_null()
                .then(|| text(&package["manifest_path"]))
                .and_then(|manifest| Path::new(&manifest).parent().map(Path::to_path_buf)),
        });
    }
    // One no feature in use turns on is in the manifest alone.
    for dependency in package(&node["id"])
        .map(|package| list(&package["dependencies"]))
        .unwrap_or_default()
    {
        let own = text(&dependency["name"]);
        let called = match dependency["rename"].as_str() {
            Some(rename) => rename.replace('-', "_"),
            None => own.replace('-', "_"),
        };
        let known = found.iter().any(|known| {
            known.name == called || (dependency["rename"].is_null() && known.package == own)
        });
        if dependency["kind"].is_null() && !known {
            found.push(crates::Dependency {
                name: called,
                package: own,
                directory: dependency["path"].as_str().map(PathBuf::from),
            });
        }
    }
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found
}

/// What the code in a directory calls each crate it depends on, and the crate that is. Left out
/// are Velocity's own and the local packages this check reads like the application itself: what
/// those reach is found in their own source, and what they depend on is asked of them.
fn direct_dependencies(
    directory: &Path,
    read: &BTreeMap<String, PathBuf>,
) -> BTreeMap<String, String> {
    let workspace = workspace(false);
    let of = |list: &str| workspace[list].as_array().cloned().unwrap_or_default();
    let Some(package) = of("packages").into_iter().find(|package| {
        package["manifest_path"]
            .as_str()
            .is_some_and(|manifest| Path::new(manifest).parent() == Some(directory))
    }) else {
        return BTreeMap::new();
    };
    if FRAMEWORK_PACKAGES.contains(&package["name"].as_str().unwrap_or_default()) {
        return BTreeMap::new();
    }
    let nodes = workspace["resolve"]["nodes"].as_array();
    nodes
        .into_iter()
        .flatten()
        .find(|node| node["id"] == package["id"])
        .and_then(|node| {
            serde_json::from_value::<Vec<crates::Dependency>>(node["crates"].clone()).ok()
        })
        .unwrap_or_default()
        .into_iter()
        .filter(|dependency| {
            !FRAMEWORK_PACKAGES.contains(&dependency.package.as_str())
                && !dependency
                    .directory
                    .as_ref()
                    .is_some_and(|at| read.values().any(|directory| directory == at))
        })
        .map(|dependency| (dependency.name, dependency.package))
        .collect()
}

/// The names of the packages in these directories, which are kept by path. Cargo has been asked
/// about the workspace by the time there are any.
fn package_names(directories: &BTreeMap<String, PathBuf>) -> BTreeSet<String> {
    if directories.is_empty() {
        return BTreeSet::new();
    }
    let workspace = workspace(false);
    let packages = workspace["packages"].as_array();
    packages
        .into_iter()
        .flatten()
        .filter(|package| {
            let manifest = package["manifest_path"].as_str().map(Path::new);
            let directory = manifest.and_then(Path::parent);
            directory.is_some_and(|at| directories.values().any(|known| known == at))
        })
        .filter_map(|package| package["name"].as_str().map(str::to_owned))
        .collect()
}

/// Only what `package_sources` and `direct_dependencies` read: the local packages and which of them each depends on.
fn local_workspace(metadata: &serde_json::Value) -> serde_json::Value {
    let packages: Vec<&serde_json::Value> = metadata["packages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|package| package["source"].is_null())
        .collect();
    let local: BTreeSet<&str> = packages
        .iter()
        .filter_map(|package| package["id"].as_str())
        .collect();
    let nodes: Vec<serde_json::Value> = metadata["resolve"]["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|node| node["id"].as_str().is_some_and(|id| local.contains(id)))
        .map(|node| {
            let needs: Vec<&str> = node["dependencies"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|id| id.as_str())
                .filter(|id| local.contains(id))
                .collect();
            serde_json::json!({
                "id": node["id"],
                "dependencies": needs,
                "crates": direct_crates(metadata, node),
            })
        })
        .collect();
    serde_json::json!({
        "workspace_root": metadata["workspace_root"],
        "target_directory": metadata["target_directory"],
        "packages": packages
            .iter()
            .map(|package| serde_json::json!({
                "id": package["id"],
                "name": package["name"],
                "manifest_path": package["manifest_path"],
                "source": null,
                // What `cargo test` would build and run for it.
                "targets": package["targets"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|target| serde_json::json!({
                        "kind": target["kind"],
                        "test": target["test"],
                        "doctest": target["doctest"],
                    }))
                    .collect::<Vec<_>>(),
            }))
            .collect::<Vec<_>>(),
        "resolve": { "nodes": nodes },
    })
}

/// The workspace's local packages. Cargo is asked once per process, and not at all while the
/// manifests and the lock file are what they were when `check` last asked.
fn workspace(refresh: bool) -> serde_json::Value {
    let mut known = WORKSPACE
        .lock()
        .expect("no thread panics holding the workspace");
    if !refresh && let Some((workspace, _)) = known.as_ref() {
        return workspace.clone();
    }
    let here = env::current_dir()
        .map(|path| path.display().to_string())
        .ok();
    let cache = cache_file("workspace.json");
    if !refresh
        && let Some(stored) = cache
            .as_ref()
            .and_then(|path| fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        && stored["directory"].as_str() == here.as_deref()
        && stored["files"] == serde_json::json!(workspace_files(&stored["workspace"]))
        && stored["workspace"]["target_directory"].is_string()
        && stored["workspace"]["packages"]
            .as_array()
            .is_some_and(|all| all.iter().all(|package| package["targets"].is_array()))
        && stored["workspace"]["resolve"]["nodes"]
            .as_array()
            .is_some_and(|all| all.iter().all(|node| node["crates"].is_array()))
    {
        *known = Some((stored["workspace"].clone(), true));
        return stored["workspace"].clone();
    }
    let asked = std::time::Instant::now();
    let workspace = local_workspace(&cargo_metadata());
    METADATA_MS.fetch_add(
        asked.elapsed().as_millis() as u64,
        std::sync::atomic::Ordering::Relaxed,
    );
    if let Some(path) = cache {
        let stored = serde_json::json!({
            "directory": here,
            "files": workspace_files(&workspace),
            "workspace": workspace,
        });
        // The cache only saves time, so failing to write it is not an error.
        let _ = fs::create_dir_all(path.parent().expect("a cache file has a directory"))
            .and_then(|()| fs::write(path, stored.to_string()));
    }
    *known = Some((workspace.clone(), false));
    workspace
}

/// `package_sources` over the workspace. A package the stored description does not know may
/// have been added without touching any manifest it lists, so cargo is asked again.
fn local_sources(package: &str) -> Result<Vec<(String, PathBuf)>, String> {
    let found = package_sources(&workspace(false), package);
    let from_cache = WORKSPACE
        .lock()
        .expect("no thread panics holding the workspace")
        .as_ref()
        .is_some_and(|(_, cached)| *cached);
    match found {
        Err(_) if from_cache => package_sources(&workspace(true), package),
        found => found,
    }
}

fn cargo_metadata() -> serde_json::Value {
    let output = Command::new("cargo")
        .args(["metadata", "--format-version", "1"])
        .stderr(std::process::Stdio::inherit())
        .output()
        .unwrap_or_else(|error| die(format!("cargo metadata: {error}")));
    if !output.status.success() {
        die(format!("cargo metadata failed ({})", output.status));
    }
    serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|error| die(format!("cargo metadata: {error}")))
}

/// What a test of `package` is built from: the directory of that package and of every package
/// it depends on that lives on this machine rather than in a registry, plus the workspace
/// manifest. Each is named by its path under the workspace root. Registry packages are pinned
/// by `Cargo.lock`, which the build provenance records.
fn package_sources(
    metadata: &serde_json::Value,
    package: &str,
) -> Result<Vec<(String, PathBuf)>, String> {
    let malformed = || "cargo metadata is not in the expected shape".to_owned();
    let root = Path::new(metadata["workspace_root"].as_str().ok_or_else(malformed)?);
    // Local packages by id: those with no registry or git source.
    let mut local: BTreeMap<&str, (&str, &Path)> = BTreeMap::new();
    for entry in metadata["packages"].as_array().ok_or_else(malformed)? {
        if !entry["source"].is_null() {
            continue;
        }
        let id = entry["id"].as_str().ok_or_else(malformed)?;
        let name = entry["name"].as_str().ok_or_else(malformed)?;
        let manifest = Path::new(entry["manifest_path"].as_str().ok_or_else(malformed)?);
        local.insert(id, (name, manifest.parent().ok_or_else(malformed)?));
    }
    let start = local
        .iter()
        .find(|(_, (name, _))| *name == package)
        .map(|(id, _)| *id)
        .ok_or_else(|| {
            let known: BTreeSet<&str> = local.values().map(|(name, _)| *name).collect();
            format!(
                "no package {package:?} in this workspace; it has: {}",
                known.into_iter().collect::<Vec<_>>().join(", ")
            )
        })?;
    let mut dependencies: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for node in metadata["resolve"]["nodes"]
        .as_array()
        .ok_or_else(malformed)?
    {
        let id = node["id"].as_str().ok_or_else(malformed)?;
        let needs = node["dependencies"].as_array().ok_or_else(malformed)?;
        dependencies.insert(id, needs.iter().filter_map(|id| id.as_str()).collect());
    }
    let (mut reached, mut pending) = (BTreeSet::from([start]), vec![start]);
    while let Some(id) = pending.pop() {
        for dependency in dependencies.get(id).into_iter().flatten() {
            if local.contains_key(dependency) && reached.insert(dependency) {
                pending.push(dependency);
            }
        }
    }
    let name_of = |path: &Path| {
        let relative = path.strip_prefix(root).unwrap_or(path);
        match relative.to_string_lossy().into_owned() {
            name if name.is_empty() => ".".to_owned(),
            name => name,
        }
    };
    let mut sources: Vec<(String, PathBuf)> = reached
        .into_iter()
        .map(|id| (name_of(local[id].1), local[id].1.to_path_buf()))
        .collect();
    let manifest = root.join("Cargo.toml");
    sources.push((name_of(&manifest), manifest));
    sources.sort();
    sources.dedup();
    Ok(sources)
}

/// A place `Velocity.toml` declares is meant to reach the outside world with no port.
#[derive(Clone, Debug, Default, Serialize)]
struct DeclaredOutside {
    path: String,
    reason: String,
    /// How many direct effects and exemptions were found there. Zero means the declaration is
    /// stale.
    uses: usize,
}

/// What the scans find in each source file of a package: the line and path of every effect it
/// makes, and every place it names a crate.
#[derive(Clone, Default, Deserialize, Serialize)]
struct Found {
    effects: Vec<Vec<effects::Use>>,
    crates: Vec<Vec<crates::Use>>,
}

/// The same with each place written out.
#[derive(Default)]
struct Scanned {
    /// Where code apart from tests and bindings makes an effect with no port. Each is
    /// `(file, <name>/<file>:<line> <path used>)`.
    effects: Vec<(PathBuf, String)>,
    /// What to write instead at those of them a binding names in a way the scan does not follow.
    hints: BTreeMap<String, String>,
    /// Where code apart from tests names a crate, as `(<name>/<file>, use)`.
    crates: Vec<(String, crates::Use)>,
}

/// The effects of a package alone.
#[cfg(test)]
fn effects_in(name: &str, directory: &Path) -> Result<Vec<(PathBuf, String)>, String> {
    scanned_in(name, directory, &BTreeMap::new()).map(|scanned| scanned.effects)
}

/// Reads a package's source for effects with no port and for the crates it names.
/// `dependencies` gives the crate behind each name its code may use.
fn scanned_in(
    name: &str,
    directory: &Path,
    dependencies: &BTreeMap<String, String>,
) -> Result<Scanned, String> {
    let manifest = fs::read_to_string(directory.join("Cargo.toml")).unwrap_or_default();
    let package = manifest
        .parse::<toml::Table>()
        .ok()
        .and_then(|table| Some(table.get("package")?.get("name")?.as_str()?.to_owned()));
    if package.is_some_and(|package| FRAMEWORK_PACKAGES.contains(&package.as_str())) {
        return Ok(Scanned::default());
    }
    let mut files = Vec::new();
    collect_files(directory, true, &mut files)?;
    files.sort();
    let mut sources = Vec::new();
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    // What the scan looks for is part of the answer: a cache from an older scan is not reused.
    hasher.update(b"effects, exemptions and crates, 3\0");
    hasher.update(serde_json::to_vec(dependencies).unwrap_or_default());
    for file in files {
        let relative = file.strip_prefix(directory).unwrap_or(&file).to_owned();
        let skipped = relative.components().any(|part| {
            matches!(
                part.as_os_str().to_str(),
                Some("tests" | "benches" | "examples")
            )
        }) || relative == Path::new("build.rs");
        if skipped || file.extension().is_none_or(|extension| extension != "rs") {
            continue;
        }
        let Ok(text) = fs::read_to_string(&file) else {
            continue;
        };
        hasher.update(relative.to_string_lossy().as_bytes());
        hasher.update([0]);
        hasher.update(text.as_bytes());
        hasher.update([0]);
        sources.push((file, relative, text));
    }
    // Reading the source again is the slow part, so the answer is kept while no file changes.
    let key = format!("{:x}", hasher.finalize());
    let cache = cache_file("effects.json");
    let mut cached: BTreeMap<String, (String, Found)> = cache
        .as_ref()
        .and_then(|path| fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    let found = match cached.get(name) {
        Some((stored, found)) if *stored == key && found.effects.len() == sources.len() => {
            found.clone()
        }
        _ => {
            let modules: Vec<(String, String)> = sources
                .iter()
                .map(|(_, relative, text)| (module_name(relative), text.clone()))
                .collect();
            let places: Vec<PathBuf> = sources
                .iter()
                .map(|(_, relative, _)| relative.clone())
                .collect();
            let found = Found {
                effects: effects::scan_placed(&modules, &places),
                crates: crates::scan(&modules, &places, dependencies),
            };
            cached.insert(name.to_owned(), (key, found.clone()));
            if let Some(path) = &cache
                && let Ok(bytes) = serde_json::to_vec(&cached)
            {
                let _ = fs::write(path, bytes);
            }
            found
        }
    };
    let mut scanned = Scanned::default();
    for (((file, relative, _), effects), crates) in
        sources.into_iter().zip(found.effects).zip(found.crates)
    {
        let place = Path::new(name).join(relative).display().to_string();
        for effects::Use { line, path, hint } in effects {
            let used = format!("{place}:{line} {path}");
            if let Some(hint) = hint {
                scanned.hints.insert(used.clone(), hint);
            }
            scanned.effects.push((file.clone(), used));
        }
        scanned
            .crates
            .extend(crates.into_iter().map(|used| (place.clone(), used)));
    }
    Ok(scanned)
}

/// The package beside a `Velocity.toml`: its name, the crates it depends on and its sources.
fn module_package(
    config: &VelocityConfig,
) -> Result<(String, BTreeSet<String>, Vec<modules::Source>), String> {
    let manifest_path = config.directory.join("Cargo.toml");
    let manifest = fs::read_to_string(&manifest_path)
        .map_err(|error| format!("[[modules]] needs {}: {error}", manifest_path.display()))?;
    let name = manifest
        .parse::<toml::Table>()
        .ok()
        .and_then(|table| Some(table.get("package")?.get("name")?.as_str()?.to_owned()))
        .unwrap_or_default();
    Ok((
        name,
        modules::dependencies(&manifest),
        modules::sources(&config.directory)?,
    ))
}

/// How the package's modules stand against what is declared, when anything is.
///
/// Reading the sources for what each module names is the slow part, so `check` keeps the
/// answer in `<store>/cache/modules.json` while everything it follows from is unchanged. That
/// is three things, and the key is a hash of all of them: the package's `Cargo.toml`, which
/// gives the name put in front of each finding and the crates a module may name; every Rust
/// file under `src/` apart from `src/bin`, by its path there and its text; and the
/// `[[modules]]` entries as `Velocity.toml` holds them, in their order. The scan reads nothing
/// else.
fn module_findings(config: &VelocityConfig) -> Result<Option<modules::Findings>, String> {
    if config.modules.is_empty() {
        return Ok(None);
    }
    let manifest_path = config.directory.join("Cargo.toml");
    let manifest = fs::read_to_string(&manifest_path)
        .map_err(|error| format!("[[modules]] needs {}: {error}", manifest_path.display()))?;
    let sources = modules::sources(&config.directory)?;
    let key = modules_key(&manifest, &sources, &config.modules);
    let name = config.directory.display().to_string();
    let cache = cache_file("modules.json");
    let mut kept: BTreeMap<String, (String, modules::Findings)> = cache
        .as_ref()
        .and_then(|path| fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    if let Some((stored, findings)) = kept.get(&name)
        && *stored == key
    {
        return Ok(Some(findings.clone()));
    }
    let findings = modules_scanned(&manifest, &sources, &config.modules);
    kept.insert(name, (key, findings.clone()));
    if let Some(path) = &cache
        && let Ok(bytes) = serde_json::to_vec(&kept)
    {
        // The cache only saves time, so failing to write it is not an error.
        let _ = fs::write(path, bytes);
    }
    Ok(Some(findings))
}

/// The findings a fresh reading of the sources gives.
fn modules_scanned(
    manifest: &str,
    sources: &[modules::Source],
    declared: &[modules::Declared],
) -> modules::Findings {
    let name = manifest
        .parse::<toml::Table>()
        .ok()
        .and_then(|table| Some(table.get("package")?.get("name")?.as_str()?.to_owned()))
        .unwrap_or_default();
    let crates = modules::dependencies(manifest);
    modules::check(&name, declared, &modules::graph(sources, &crates), &crates)
}

/// A hash of everything `modules_scanned` is given, and of what the scan looks for.
fn modules_key(
    manifest: &str,
    sources: &[modules::Source],
    declared: &[modules::Declared],
) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    // Each part is given with its length, so no two sets of parts read as the same bytes.
    let mut part = |bytes: &[u8]| {
        hasher.update((bytes.len() as u64).to_le_bytes());
        hasher.update(bytes);
    };
    // A cache from a scan that looked for something else is not reused.
    part(b"module dependencies, 1");
    part(manifest.as_bytes());
    part(&serde_json::to_vec(declared).unwrap_or_default());
    part(&(sources.len() as u64).to_le_bytes());
    for source in sources {
        part(source.relative.to_string_lossy().as_bytes());
        part(source.text.as_bytes());
    }
    format!("{:x}", hasher.finalize())
}

/// `cargo velocity modules`: the `[[modules]]` entries that describe the code as it stands.
fn print_modules(args: &[String]) -> Result<(), String> {
    let path = args
        .iter()
        .find_map(|arg| arg.strip_prefix("--config="))
        .unwrap_or(DEFAULT_CONFIG);
    let config = load_config(path);
    let (_, crates, sources) = module_package(&config)?;
    let graph = modules::graph(&sources, &crates);
    #[derive(Serialize)]
    struct Entries {
        modules: Vec<modules::Declared>,
    }
    let entries = Entries {
        modules: modules::declarations(&graph),
    };
    if args.iter().any(|arg| arg == "--json") {
        println!(
            "{}",
            serde_json::to_string_pretty(&entries).map_err(|e| e.to_string())?
        );
    } else {
        print!("{}", toml::to_string(&entries).map_err(|e| e.to_string())?);
    }
    Ok(())
}

/// The module a source file is: its name, or its directory's for `mod.rs`. The crate root is
/// `crate`.
fn module_name(relative: &Path) -> String {
    let stem = relative
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or_default();
    match stem {
        "main" | "lib" => "crate".to_owned(),
        "mod" => relative
            .parent()
            .and_then(|parent| parent.file_name())
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_owned(),
        other => other.to_owned(),
    }
}

/// Splits what was found into the effects nobody declared, the exemptions that do not stand,
/// and a count for each declaration. An exemption stands only in a declared place, and never
/// when it covers a whole crate.
#[allow(clippy::type_complexity)]
fn declared_outside(
    config: &VelocityConfig,
    found: Vec<(PathBuf, String)>,
) -> Result<(Vec<String>, Vec<String>, Vec<DeclaredOutside>), String> {
    let mut declared = Vec::new();
    for outside in &config.outside {
        if outside.reason.trim().is_empty() {
            return Err(format!(
                "[[outside]] {} needs a reason a person can read",
                outside.path
            ));
        }
        let place = config.directory.join(&outside.path);
        declared.push((
            fs::canonicalize(&place).unwrap_or(place),
            DeclaredOutside {
                path: outside.path.clone(),
                reason: outside.reason.clone(),
                uses: 0,
            },
        ));
    }
    let (mut undeclared, mut exemptions) = (Vec::new(), Vec::new());
    for (file, line) in found {
        let file = fs::canonicalize(&file).unwrap_or(file);
        let used = line.split_once(' ').map_or("", |(_, used)| used);
        let exemption = used.starts_with('#');
        let whole_crate = used.starts_with("#![")
            && file
                .file_stem()
                .is_some_and(|stem| stem == "main" || stem == "lib");
        match declared
            .iter_mut()
            .find(|(place, _)| file.starts_with(place))
        {
            _ if whole_crate => exemptions.push(line),
            Some((_, entry)) => entry.uses += 1,
            None if exemption => exemptions.push(line),
            None => undeclared.push(line),
        }
    }
    Ok((
        undeclared,
        exemptions,
        declared.into_iter().map(|(_, entry)| entry).collect(),
    ))
}

/// What the rules had at the last check of this store and no longer have.
#[cfg(test)]
fn rules_loosened(config: &VelocityConfig, store_dir: &str) -> Vec<String> {
    rules_changed(config, store_dir).0
}

/// [`rules_loosened`], and with it the `[[checks]]` lines that are there now and were not.
#[cfg(test)]
fn rules_changed(config: &VelocityConfig, store_dir: &str) -> (Vec<String>, Vec<String>) {
    let change = rules::changed(&rules::read(config), None, store_dir);
    (change.loosened, change.added)
}

/// The packages that make up Velocity itself. They define and document `outside_monitor`; an
/// application uses it.
const FRAMEWORK_PACKAGES: [&str; 7] = [
    "velocity",
    "velocity-contract",
    "velocity-core",
    "velocity-macros",
    "velocity-store",
    "velocity-test",
    "cargo-velocity",
];

/// Where a package's code, apart from its tests, opens a port with `velocity::outside_monitor`,
/// as `<name>/<file>:<line>`. Test code is taken to be a `tests` directory and whatever
/// follows `#[cfg(test)]` in a file, which is where a test module conventionally sits.
fn outside_monitor_uses(name: &str, directory: &Path) -> Result<Vec<String>, String> {
    let manifest = fs::read_to_string(directory.join("Cargo.toml")).unwrap_or_default();
    let package = manifest
        .parse::<toml::Table>()
        .ok()
        .and_then(|table| Some(table.get("package")?.get("name")?.as_str()?.to_owned()));
    if package.is_some_and(|package| FRAMEWORK_PACKAGES.contains(&package.as_str())) {
        return Ok(Vec::new());
    }
    let mut files = Vec::new();
    collect_files(directory, true, &mut files)?;
    files.sort();
    let mut uses = Vec::new();
    for file in files {
        let relative = file.strip_prefix(directory).unwrap_or(&file);
        let in_tests = relative
            .components()
            .any(|part| part.as_os_str() == "tests");
        if in_tests || file.extension().is_none_or(|extension| extension != "rs") {
            continue;
        }
        let Ok(text) = fs::read_to_string(&file) else {
            continue;
        };
        for (index, line) in text.lines().enumerate() {
            let line = line.trim_start();
            if line.starts_with("#[cfg(test)]") {
                break;
            }
            if line.contains("outside_monitor(") && !line.starts_with("//") {
                uses.push(format!(
                    "{}:{}",
                    Path::new(name).join(relative).display(),
                    index + 1
                ));
            }
        }
    }
    Ok(uses)
}

/// Hashes a file, or every file under a directory with its relative name. `sources_only`
/// leaves out build output and hidden directories, for hashing a whole package directory.
fn hash_path(path: &Path, sources_only: bool) -> Result<String, String> {
    if !path.is_dir() {
        return fs::read(path)
            .map(|bytes| hash_bytes(&bytes))
            .map_err(|error| error.to_string());
    }
    let mut files = Vec::new();
    collect_files(path, sources_only, &mut files)?;
    files.sort();
    let mut listing = Vec::new();
    for file in files {
        let relative = file.strip_prefix(path).unwrap_or(&file);
        let bytes = fs::read(&file).map_err(|error| format!("{}: {error}", file.display()))?;
        listing.push((relative.to_string_lossy().into_owned(), hash_bytes(&bytes)));
    }
    serde_json::to_vec(&listing)
        .map(|bytes| hash_bytes(&bytes))
        .map_err(|error| error.to_string())
}

fn collect_files(
    directory: &Path,
    sources_only: bool,
    files: &mut Vec<PathBuf>,
) -> Result<(), String> {
    let entries = fs::read_dir(directory).map_err(|e| format!("{}: {e}", directory.display()))?;
    for entry in entries {
        let path = entry.map_err(|error| error.to_string())?.path();
        if path.is_dir() {
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("");
            if sources_only && (name == "target" || name.starts_with('.')) {
                continue;
            }
            collect_files(&path, sources_only, files)?;
        } else {
            files.push(path);
        }
    }
    Ok(())
}

fn put_json(store: &Store, kind: ObjectKind, value: &impl Serialize) -> ObjectId {
    let payload = serde_json::to_vec(value).unwrap_or_else(|error| die(error));
    store
        .put(&Object { kind, payload })
        .unwrap_or_else(|error| die(error))
}

fn parse_mode(mode: &str) -> Result<BindingMode, String> {
    match mode {
        "production" => Ok(BindingMode::Production),
        "fake" => Ok(BindingMode::Fake),
        "known-vector" => Ok(BindingMode::KnownVector),
        "replay" => Ok(BindingMode::Replay),
        "fault-injecting" => Ok(BindingMode::FaultInjecting),
        _ => Err(format!("unknown binding mode {mode:?}")),
    }
}

fn parse_dispatch(value: &str) -> Result<DispatchMode, String> {
    match value {
        "static" => Ok(DispatchMode::Static),
        "dynamic" => Ok(DispatchMode::Dynamic),
        _ => Err(format!("unknown dispatch mode {value:?}")),
    }
}

fn parse_lifecycle(value: &str) -> Result<Lifecycle, String> {
    match value {
        "transient" => Ok(Lifecycle::Transient),
        "singleton" => Ok(Lifecycle::Singleton),
        _ => Err(format!("unknown lifecycle {value:?}")),
    }
}

fn parse_thread_safety(value: &str) -> Result<ThreadSafety, String> {
    match value {
        "local" => Ok(ThreadSafety::Local),
        "send" => Ok(ThreadSafety::Send),
        "send-sync" => Ok(ThreadSafety::SendSync),
        _ => Err(format!("unknown thread safety {value:?}")),
    }
}

const TEMPLATE: &str = r#"# The application describes its own composition, built from the descriptors that
# #[component] and #[binding] generate. Mark the function that builds it:
#
#     #[velocity::composition]
#     pub fn composition() -> CompositionDescriptor { ... }
#
# and name its package here. A `command = [...]` that prints `composition().to_json()` works
# in place of `package` when the composition cannot come from a test binary.
[composition]
package = "my-crate"

# A policy file. The transition it governs is read from the file, so changing the policy
# selects that transition's tests.
# [[policies]]
# id = "release.sign"
# path = "policies/release.sign.yaml"

# A test runs `cargo test -p <package>` unless it gives a `command`. Its inputs are the
# sources of that package and of every workspace package it depends on; a stored pass is
# reused while they are unchanged. List files outside those packages under `inputs`.
# [[tests]]
# id = "release-sign"
# transition = "release.sign.v1"
# binding = "ReleaseService.crypto.signer"
# package = "my-crate"
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_with_only_checks_is_a_gate_and_anything_else_is_an_application() {
        let checks = "[[checks]]\nid = \"audit\"\ncommand = [\"true\"]\n";
        assert!(VelocityConfig::parse(checks).unwrap().checks_only());
        assert!(!VelocityConfig::parse("").unwrap().checks_only());
        let app = format!("[composition]\npackage = \"app\"\n\n{checks}");
        assert!(!VelocityConfig::parse(&app).unwrap().checks_only());
    }

    const CONFIG: &str = r#"
[project]
id = "app"
[policy]
hash = "p"
[[components]]
id = "Desk"
required_ports = ["out"]
transitions = ["publish.v1", "retract.v1"]
[[components]]
id = "Shell"
required_ports = ["host"]
transitions = []
[[ports]]
id = "out"
contract = "Out"
dispatch = "static"
lifecycle = "transient"
thread_safety = "local"
[[ports]]
id = "host"
contract = "Host"
dispatch = "static"
lifecycle = "transient"
thread_safety = "local"
[[bindings]]
component = "Desk"
port = "out"
implementation = "FakeOut"
crate_name = "app"
crate_version = "0.1.0"
feature_hash = "none"
mode = "fake"
dispatch = "static"
lifecycle = "transient"
thread_safety = "local"
[[bindings]]
component = "Shell"
port = "host"
implementation = "Headless"
crate_name = "app"
crate_version = "0.1.0"
feature_hash = "none"
mode = "replay"
dispatch = "static"
lifecycle = "transient"
thread_safety = "local"
[[fixtures]]
id = "vectors"
path = "vectors.json"
kind = "known-vector"
[[tests]]
id = "publish"
transition = "publish.v1"
binding = "Desk.out"
fixture = "vectors"
command = ["true"]
[[tests]]
id = "retract"
transition = "retract.v1"
binding = "Desk.out"
command = ["true"]
"#;

    fn graph(source: &str) -> Result<Graph, String> {
        let config = VelocityConfig::parse(source)?;
        let policies = [("publish".to_owned(), "publish.v1".to_owned())];
        graph_from(&config.composition()?, Some(&config), &policies)
    }

    #[test]
    fn focused_queries_distinguish_prerequisites_from_impact() {
        let mut c = VelocityConfig::parse(CONFIG)
            .unwrap()
            .composition()
            .unwrap();
        c.guards
            .push(velocity_core::Guard::on("publish.v1").while_in("Shell", ["Ready"]));
        let mut g = graph(CONFIG).unwrap();
        query::add_guards(&mut g, &c);
        let ask = |cmd: &str, node: &str| query::report(cmd, Some(node), &c, &g);
        let one = ask("describe", "transition:publish.v1").unwrap();
        assert_eq!(one["component"]["id"], "Desk");
        assert_eq!(one["guards"].as_array().unwrap().len(), 1);
        assert_eq!(
            one["dependencies"],
            serde_json::json!(["component:Desk", "component:Shell", "policy:publish"])
        );
        assert_eq!(
            ask("impact", "component:Shell").unwrap()["tests"],
            serde_json::json!(["publish"])
        );
        assert_eq!(
            ask("impact", "component:Desk").unwrap()["tests"],
            serde_json::json!(["publish", "retract"])
        );
        assert_eq!(
            ask("dependencies", "test:publish").unwrap()["dependencies"],
            serde_json::json!([
                "binding:Desk.out",
                "fixture:vectors",
                "transition:publish.v1"
            ])
        );
        assert!(ask("impact", "transition:typo").is_err());
        assert!(ask("describe", "test:publish").is_err());
        assert_eq!(
            query::report("describe", None, &c, &g).unwrap()["components"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
    }

    fn tests_affected(changed: &str) -> Vec<String> {
        graph(CONFIG)
            .expect("valid config")
            .affected_from(changed)
            .expect("known node")
            .into_iter()
            .filter(|node| node.starts_with("test:"))
            .collect()
    }

    #[test]
    fn the_init_template_asks_the_application_for_its_composition() {
        let config = VelocityConfig::parse(TEMPLATE).expect("template parses");
        let source = config.composition.expect("template names a package");
        assert_eq!(source.package.as_deref(), Some("my-crate"));
        assert!(source.command.is_empty());
        assert!(config.project.is_none() && config.bindings.is_empty());
    }

    #[test]
    fn a_key_the_configuration_does_not_know_is_an_error_that_names_it() {
        let check = "[[checks]]\nid = \"lint\"\ncommand = [\"true\"]\n";
        let test = "[[tests]]\nid = \"a\"\ntransition = \"b.c.v1\"\nbinding = \"D\"\n";
        for (source, key) in [
            ("colour = \"red\"\n".to_owned(), "colour"),
            ("[[invariant]]\nid = \"a\"\n".to_owned(), "invariant"),
            ("[secuer]\nfail_on = \"low\"\n".to_owned(), "secuer"),
            (format!("{test}imputs = [\"data.txt\"]\n"), "imputs"),
            (format!("{check}input = [\"data.txt\"]\n"), "input"),
            ("[composition]\npackge = \"app\"\n".to_owned(), "packge"),
            ("[build]\nprofle = \"release\"\n".to_owned(), "profle"),
        ] {
            let error = VelocityConfig::parse(&source).err().expect("refused");
            assert!(error.contains(&format!("unknown field `{key}`")), "{error}");
        }
    }

    #[test]
    fn a_composition_comes_from_a_package_or_a_command_and_not_both() {
        for source in [
            "[composition]\n",
            "[composition]\npackage = \"app\"\ncommand = [\"true\"]\n",
        ] {
            let error = VelocityConfig::parse(source)
                .expect("parses")
                .composition()
                .expect_err("not exactly one source");
            assert!(error.contains("either `package` or `command`"), "{error}");
        }
    }

    #[test]
    fn a_configuration_gives_its_composition_one_way_only() {
        let both = format!("[composition]\ncommand = [\"true\"]\n{CONFIG}");
        let error = VelocityConfig::parse(&both)
            .expect("parses")
            .composition()
            .expect_err("two sources");
        assert!(error.contains("remove"), "{error}");

        let neither = VelocityConfig::parse("").expect("parses").composition();
        assert!(neither.expect_err("no source").contains("[composition]"));
    }

    #[test]
    fn a_composition_the_application_prints_is_read_back_unchanged() {
        let written = VelocityConfig::parse(CONFIG)
            .expect("parses")
            .composition()
            .expect("valid");
        let printed = written.to_json();
        assert_eq!(parse_composition(printed.as_bytes()), Ok(written));
        assert!(parse_composition(b"Compiling app v0.1.0").is_err());
    }

    fn test_config(fields: &str) -> TestConfig {
        let source = format!("id = \"t\"\ntransition = \"x\"\nbinding = \"y\"\n{fields}");
        toml::from_str(&source).expect("test config parses")
    }

    #[test]
    fn a_test_takes_its_package_from_the_field_or_from_its_cargo_command() {
        let named = test_config("package = \"app\"");
        assert_eq!(named.packages(), ["app"]);
        assert_eq!(
            named.command().expect("default"),
            ["cargo", "test", "-p", "app"]
        );

        let flags = test_config(
            "command = [\"cargo\", \"test\", \"-p\", \"a\", \"--package=b\", \"-pc\", \"--\", \"-p\", \"d\"]",
        );
        assert_eq!(flags.packages(), ["a", "b", "c"]);

        let other = test_config("command = [\"make\", \"-p\", \"a\"]");
        assert!(other.packages().is_empty());
        assert!(test_config("").command().is_err());
    }

    #[test]
    fn a_package_s_sources_are_the_local_packages_it_depends_on() {
        let metadata = serde_json::json!({
            "workspace_root": "/w",
            "packages": [
                {"name": "app", "id": "app 0.1", "source": null, "manifest_path": "/w/app/Cargo.toml"},
                {"name": "ui", "id": "ui 0.1", "source": null, "manifest_path": "/w/crates/ui/Cargo.toml"},
                {"name": "core", "id": "core 0.1", "source": null, "manifest_path": "/w/crates/core/Cargo.toml"},
                {"name": "unused", "id": "unused 0.1", "source": null, "manifest_path": "/w/unused/Cargo.toml"},
                {"name": "serde", "id": "serde 1.0", "source": "registry+x", "manifest_path": "/r/serde/Cargo.toml"},
            ],
            "resolve": {"nodes": [
                {"id": "app 0.1", "dependencies": ["ui 0.1", "serde 1.0"]},
                {"id": "ui 0.1", "dependencies": ["core 0.1"]},
                {"id": "core 0.1", "dependencies": ["serde 1.0"]},
                {"id": "unused 0.1", "dependencies": ["core 0.1"]},
                {"id": "serde 1.0", "dependencies": []},
            ]},
        });
        let names: Vec<String> = package_sources(&metadata, "app")
            .expect("known package")
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        assert_eq!(names, ["Cargo.toml", "app", "crates/core", "crates/ui"]);

        let error = package_sources(&metadata, "serde").expect_err("not local");
        assert!(error.contains("app, core, ui, unused"), "{error}");

        // What is kept between checks answers the same and holds nothing from a registry.
        let kept = local_workspace(&metadata);
        assert_eq!(
            package_sources(&kept, "app"),
            package_sources(&metadata, "app")
        );
        assert!(!kept.to_string().contains("serde"), "{kept}");
        let files: Vec<String> = workspace_files(&kept)
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        assert!(files.contains(&"/w/Cargo.lock".to_owned()), "{files:?}");
        assert!(
            files.contains(&"/w/crates/ui/Cargo.toml".to_owned()),
            "{files:?}"
        );
    }

    #[test]
    fn an_unknown_node_is_an_error_that_lists_the_known_nodes() {
        let error = graph(CONFIG)
            .expect("valid config")
            .affected_from("transition:publish.v2")
            .expect_err("no such node");
        assert!(error.contains("unknown node \"transition:publish.v2\""));
        assert!(error.contains("transition:publish.v1"));
        assert!(error.contains("test:publish"));
    }

    #[test]
    fn a_policy_change_selects_only_the_tests_of_the_transition_it_governs() {
        assert_eq!(tests_affected("policy:publish"), ["test:publish"]);
    }

    #[test]
    fn a_fixture_change_selects_only_the_tests_that_use_it() {
        assert_eq!(tests_affected("fixture:vectors"), ["test:publish"]);
    }

    #[test]
    fn a_binding_change_selects_every_test_of_its_component() {
        assert_eq!(
            tests_affected("binding:Desk.out"),
            ["test:publish", "test:retract"]
        );
        assert!(tests_affected("binding:Shell.host").is_empty());
    }

    #[test]
    fn a_test_node_selects_itself() {
        assert_eq!(tests_affected("test:retract"), ["test:retract"]);
    }

    #[test]
    fn a_test_naming_an_undeclared_binding_is_rejected() {
        let error = graph(&CONFIG.replace(
            "binding = \"Desk.out\"\nfixture",
            "binding = \"Desk.in\"\nfixture",
        ))
        .err()
        .expect("undeclared binding");
        assert_eq!(
            error,
            "test publish names binding:Desk.in, which is not declared: in Velocity.toml, set that `[[tests]]` entry's `transition` and `binding` (written `<Component>.<port>`) to ones the composition has"
        );
    }

    #[test]
    fn a_policy_for_an_undeclared_transition_is_rejected() {
        let config = VelocityConfig::parse(CONFIG).expect("parses");
        let policies = [("old".to_owned(), "gone.v1".to_owned())];
        let error = graph_from(
            &config.composition().expect("valid"),
            Some(&config),
            &policies,
        )
        .err()
        .expect("undeclared transition");
        assert_eq!(
            error,
            "policy old governs gone.v1, which no component declares: add the component that declares it to the composition, or remove the policy file"
        );
    }

    fn stored(key: &str, reusable: bool, passed: bool) -> StoredResult {
        StoredResult {
            id: "publish".into(),
            transition: "publish.v1".into(),
            binding: "Desk.out".into(),
            fixture: "none".into(),
            fixture_kind: None,
            composition: "c".into(),
            build_provenance: "b".into(),
            inputs_key: key.into(),
            inputs: Vec::new(),
            reusable,
            traces: BTreeMap::new(),
            passed,
        }
    }

    #[test]
    fn only_a_pass_with_the_same_key_and_declared_inputs_is_reused() {
        assert!(reuse(Some(&stored("k", true, true)), "k", true));
        assert!(!reuse(Some(&stored("k", true, true)), "other", true));
        assert!(!reuse(Some(&stored("k", true, false)), "k", true));
        // Stored before inputs were declared, or inputs since removed.
        assert!(!reuse(Some(&stored("k", false, true)), "k", true));
        assert!(!reuse(Some(&stored("k", true, true)), "k", false));
        assert!(!reuse(None, "k", true));
    }

    #[test]
    fn a_rerun_that_contradicts_a_stored_result_with_the_same_key_is_reported() {
        assert!(disagreement(Some(&stored("k", true, false)), "k", true).is_some());
        assert!(disagreement(Some(&stored("k", true, true)), "k", false).is_some());
        assert!(disagreement(Some(&stored("k", true, true)), "k", true).is_none());
        // Different inputs, or none declared: nothing to contradict.
        assert!(disagreement(Some(&stored("old", true, false)), "k", true).is_none());
        assert!(disagreement(Some(&stored("k", false, false)), "k", true).is_none());
        assert!(disagreement(None, "k", true).is_none());
    }

    fn ids(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(name, id)| (name.to_string(), id.to_string()))
            .collect()
    }

    #[test]
    fn each_scenario_is_judged_against_its_approved_trace() {
        let verdicts = compare_traces(
            &ids(&[("same", "t1"), ("edited", "t3"), ("new", "t4")]),
            &ids(&[("same", "t1"), ("edited", "t2"), ("gone", "t5")]),
        );
        assert_eq!(verdicts["same"], Behavior::Unchanged);
        assert_eq!(verdicts["edited"], Behavior::Changed("t2".into()));
        assert_eq!(verdicts["new"], Behavior::Unapproved);
        assert_eq!(verdicts["gone"], Behavior::Missing);
    }

    #[test]
    fn development_reports_differences_and_full_verification_enforces_baselines() {
        let verdicts = |produced, approved| compare_traces(&ids(produced), &ids(approved));
        let unchanged = verdicts(&[("a", "t1")], &[("a", "t1")]);
        assert!(behavior_holds(&unchanged, false) && behavior_holds(&unchanged, true));
        let unapproved = verdicts(&[("a", "t1")], &[]);
        assert!(behavior_holds(&unapproved, false));
        assert!(!behavior_holds(&unapproved, true));
        for differences in [
            verdicts(&[("a", "t2")], &[("a", "t1")]),
            verdicts(&[], &[("a", "t1")]),
        ] {
            assert!(behavior_holds(&differences, false));
            assert!(!behavior_holds(&differences, true));
        }
    }

    #[test]
    fn a_trace_diff_names_the_step_and_the_lines_that_changed() {
        let step = |outline: &str, sequence: u64| serde_json::json!({"outline": outline, "ledger": {"sequence": sequence}});
        let old = serde_json::json!({"steps": [
            step("col root\n  text status \"out\"\n  button publish \"Published\"\n", 1),
        ]});
        let new = serde_json::json!({"steps": [
            step("col root\n  text status \"denied\"\n  button publish \"Published\"\n", 0),
            step("col root\n", 0),
        ]});
        assert_eq!(
            diff_json("", &old, &new),
            [
                "steps[0].ledger.sequence: 1 -> 0",
                "steps[0].outline:",
                "  @ col root",
                "  - text status \"out\"",
                "  + text status \"denied\"",
                "+ steps[1]: {\"ledger\":{\"sequence\":0},\"outline\":\"col root\\n\"}",
            ]
        );
        assert!(diff_json("", &old, &old).is_empty());
    }

    #[test]
    fn approving_records_who_accepted_which_trace_and_what_it_replaced() {
        let root = env::temp_dir().join(format!("cargo-velocity-approve-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let store = Store::open(&root).expect("open store");
        let record = |trace: &str, passed: bool| {
            let mut result = stored("k", true, passed);
            result.traces = ids(&[("publish", trace)]);
            let id = put_json(&store, ObjectKind::VerificationResult, &result);
            let previous = store.read_ref(&result_ref("publish")).expect("read");
            store
                .compare_and_swap_ref(&result_ref("publish"), previous.as_ref(), &id)
                .expect("advance");
        };
        assert!(
            approve(&store, "publish", "ana", &[]).is_err(),
            "no result yet"
        );

        record("t1", true);
        assert!(approve(&store, "publish", "ana", &["other".into()]).is_err());
        approve(&store, "publish", "ana", &[]).expect("approve first");
        let first = approvals(&store, "publish").expect("read approvals");
        assert_eq!(first["publish"].1.trace, "t1");
        assert_eq!(first["publish"].1.previous, None);

        record("t2", false);
        assert!(
            approve(&store, "publish", "ana", &[]).is_err(),
            "failing run"
        );
        record("t2", true);
        approve(&store, "publish", "ben", &[]).expect("approve replacement");
        let second = approvals(&store, "publish").expect("read approvals");
        assert_eq!(second["publish"].1.trace, "t2");
        assert_eq!(second["publish"].1.approver, "ben");
        assert_eq!(
            second["publish"].1.previous.as_deref(),
            Some(first["publish"].0.as_str())
        );
        fs::remove_dir_all(&root).expect("clean up");
    }

    #[test]
    fn a_changed_trace_is_reported_with_its_diff_and_what_to_do_next() {
        let root = env::temp_dir().join(format!("cargo-velocity-report-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let store = Store::open(&root).expect("open store");
        let trace = |outline: &str| {
            let value = serde_json::json!({
                "kind": "monitor",
                "transitions": ["publish.v1"],
                "outline": outline,
            });
            put_json(&store, ObjectKind::Trace, &value)
                .as_str()
                .to_owned()
        };
        let before = trace("#1 publish.v1 -> applied\n#2 publish.v1 -> denied: Budget\n");
        let after = trace("#1 publish.v1 -> applied\n#2 publish.v1 -> applied\n");
        let mut result = stored("k", true, true);
        result.traces = ids(&[("monitor.publish", &before)]);
        let id = put_json(&store, ObjectKind::VerificationResult, &result);
        store
            .compare_and_swap_ref(&result_ref("publish"), None, &id)
            .expect("record result");
        approve(&store, "publish", "ana", &[]).expect("approve");

        let produced = ids(&[("monitor.publish", &after), ("monitor.other", &after)]);
        let (traces, holds) = judge_traces(&store, "publish", &produced, false);
        assert!(holds);
        let changed = traces
            .iter()
            .find(|trace| trace.name == "monitor.publish")
            .expect("judged");
        assert_eq!(changed.verdict, "changed");
        assert_eq!(changed.approver.as_deref(), Some("ana"));
        assert_eq!(
            changed.diff,
            [
                "outline:",
                "  - #2 publish.v1 -> denied: Budget",
                "  + #2 publish.v1 -> applied"
            ]
        );

        let config = VelocityConfig::parse(CONFIG).expect("parses");
        let (crossed, silent) = evidence(&store, &config).expect("evidence");
        assert_eq!(crossed, BTreeSet::from(["publish.v1".to_owned()]));
        assert!(silent.is_empty());

        let report = Report {
            tests: vec![TestReport {
                id: "publish".into(),
                status: "passed",
                ok: false,
                result: id.as_str().into(),
                command: vec!["true".into()],
                changed_inputs: Vec::new(),
                traces,
                problem: None,
                output: None,
            }],
            transitions_without_evidence: vec!["retract.v1".into()],
            ..Report::default()
        };
        let next = next_steps(&report, "store");
        assert_eq!(next.len(), 3, "{next:?}");
        assert!(
            next[0].contains("differs from what was approved"),
            "{next:?}"
        );
        assert!(
            next[1].contains("cargo velocity show store publish"),
            "{next:?}"
        );
        assert_eq!(next[2], "add a test that crosses transition retract.v1");
        fs::remove_dir_all(&root).expect("clean up");
    }

    #[test]
    fn changed_inputs_are_named() {
        let pair = |name: &str, hash: &str| (name.to_owned(), hash.to_owned());
        let before = [pair("app", "1"), pair("core", "1"), pair("gone", "1")];
        let now = [pair("app", "2"), pair("core", "1"), pair("new", "1")];
        assert_eq!(changed(&before, &now), ["app", "gone", "new"]);
    }

    #[test]
    fn a_directory_hash_changes_with_content_and_with_file_names() {
        let root = env::temp_dir().join(format!("cargo-velocity-hash-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("src/nested")).expect("create");
        fs::write(root.join("src/a.rs"), "one").expect("write");
        fs::write(root.join("src/nested/b.rs"), "two").expect("write");
        let first = hash_path(&root.join("src"), false).expect("hash");
        assert_eq!(first, hash_path(&root.join("src"), false).expect("hash"));

        fs::write(root.join("src/nested/b.rs"), "three").expect("write");
        let edited = hash_path(&root.join("src"), false).expect("hash");
        assert_ne!(first, edited);

        fs::rename(root.join("src/a.rs"), root.join("src/c.rs")).expect("rename");
        assert_ne!(edited, hash_path(&root.join("src"), false).expect("hash"));
        assert!(hash_path(&root.join("missing"), false).is_err());

        // Hashing a package directory leaves out build output and hidden directories.
        let sources = hash_path(&root, true).expect("hash");
        fs::create_dir_all(root.join("target/debug")).expect("create");
        fs::write(root.join("target/debug/app"), "binary").expect("write");
        fs::create_dir_all(root.join(".velocity-store")).expect("create");
        fs::write(root.join(".velocity-store/ref"), "object").expect("write");
        assert_eq!(sources, hash_path(&root, true).expect("hash"));
        assert_ne!(sources, hash_path(&root, false).expect("hash"));
        fs::remove_dir_all(&root).expect("clean up");
    }

    #[test]
    fn the_generated_configuration_leaves_the_composition_and_inputs_to_the_tools() {
        let path = "templates/app/Velocity.toml";
        let source = fs::read_to_string(path).expect(path);
        let config = VelocityConfig::parse(&source).expect(path);
        // The composition comes from the application; nothing of it is retyped here.
        assert!(config.composition.is_some() && config.project.is_none());
        for test in &config.tests {
            test.command().expect(path);
            assert!(!test.packages().is_empty(), "{}", test.id);
        }
    }
}
