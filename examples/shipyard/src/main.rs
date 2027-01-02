//! Shipyard: takes a project directory and releases it through governed stages.

mod app;
mod builder;
mod composition;
mod desk_files;
mod pipeline;
mod preflight;
mod production;
mod publisher;
mod release_reader;
mod scenario;
mod shell;
mod signer;
mod tape;
mod test_runner;
mod web;

use composition::{policies, replay_monitor};
use example_ui::{HeadlessHost, Shell};
use pipeline::{Run, Stage, StageReport, outline, succeeded};
use scenario::{BUNDLED, Scenario};
use shell::Allowlist;

const USAGE: &str = "\
usage: shipyard <command>

  plan                      print the stages and what each requires
  replay <name|file.json>   run a scenario with nothing real behind it
  desk <name|file.json> [--clicks=<a,b,...>]
                            the front end over a scenario: click these paths, print the view
  release --project=<dir> --registry=<dir> --key=<file> [options]
                            release a project for real
  --composition             print the replay composition as JSON

release options:
  --approval=<role>         the approval to present when publishing (policy: release-manager)
  --allow=<command>         also allow this exact test or build command; may be repeated
  --index=<https url>       check a sparse registry index over HTTPS instead of --registry
  --evidence=<dir>          keep the run's ledger here; must be a new or empty directory

A project has a shipyard.toml (name, version, test, build, artifact) and a CHANGELOG.md with an
entry for that version. A key file holds 64 hexadecimal digits (openssl rand -hex 32).
The exit code is 0 when every stage ran, 1 when one was refused or failed, 2 for bad usage.";

fn fail(message: impl std::fmt::Display) -> ! {
    eprintln!("shipyard: {message}");
    std::process::exit(2);
}

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
    match words[..] {
        // What `cargo velocity check` tracks, as JSON, for a person to read.
        ["--composition"] => println!("{}", composition::replay().to_json()),
        ["plan"] => print!("{}", plan()),
        ["replay", scenario] => {
            let scenario = load(scenario);
            println!("{}", scenario.about);
            let pipeline = scenario.run(&mut replay_monitor());
            finish(&pipeline.report());
        }
        ["desk", scenario] => desk(&load(scenario), ""),
        ["desk", scenario, clicks] if clicks.starts_with("--clicks=") => {
            desk(&load(scenario), &clicks["--clicks=".len()..]);
        }
        ["release", ..] => {
            let order = production::Order::parse(&arguments[1..]).unwrap_or_else(|e| fail(e));
            finish(&order.run().unwrap_or_else(|error| fail(error)));
        }
        ["--help" | "help"] => println!("{USAGE}"),
        _ => {
            eprintln!("{USAGE}");
            std::process::exit(2);
        }
    }
}

fn load(scenario: &str) -> Scenario {
    if let Some(bundled) = Scenario::bundled(scenario) {
        return bundled;
    }
    let names: Vec<&str> = BUNDLED.iter().map(|(name, _)| *name).collect();
    // A file the command line named is read through a port, under a monitor of its own: the
    // replay's monitor is for what the scenario then does.
    let files = desk_files::Desk {
        files: desk_files::DiskDesk,
    };
    let mut monitor = velocity::LocalTransitionMonitor::new(&composition::desk(), policies())
        .unwrap_or_else(|error| fail(error));
    let call = velocity::Session::new("load", "shipyard").invocation(&monitor, "scenario");
    files
        .scenario(&mut monitor, &call, scenario.to_owned())
        .map(|read| read.output)
        .map_err(desk_files::reason)
        .map_err(|error| format!("{scenario}: {error}; bundled: {}", names.join(", ")))
        .and_then(|json| Scenario::parse(&json))
        .unwrap_or_else(|error| fail(error))
}

fn desk(scenario: &Scenario, clicks: &str) {
    let host = HeadlessHost::new(clicks.split(',').filter(|path| !path.is_empty()));
    let done = Shell::new(host)
        .run(app::Desk::new(scenario.pipeline()), replay_monitor())
        .unwrap_or_else(|error| fail(error));
    print!("{}", done.frame().outline());
    for path in done.frame().clickable() {
        println!("clickable: {path}");
    }
}

fn finish(report: &[StageReport]) -> ! {
    print!("{}", outline(report));
    std::process::exit(i32::from(!succeeded(report)));
}

/// The stages in order, with what the policies in force require of each.
fn plan() -> String {
    let policies = policies();
    let mut text = String::new();
    for stage in Stage::ALL {
        let policy = policies
            .iter()
            .find(|policy| policy.transition == stage.transition())
            .expect("every stage has a policy");
        text.push_str(&format!(
            "{:<10} {:<21} approval: {:<16} {}\n",
            stage.name(),
            stage.transition(),
            policy.required_approval.as_deref().unwrap_or("none"),
            policy.request_limit.map_or_else(
                || "no limit".to_owned(),
                |limit| format!("at most {limit} per run")
            )
        ));
    }
    text.push_str("\ntest and build run only these commands, plus any given with --allow:\n");
    for command in Allowlist::standard([]).commands() {
        text.push_str(&format!("  {command}\n"));
    }
    text
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_plan_states_what_the_policies_require() {
        let plan = super::plan();
        let approvals = plan
            .lines()
            .filter(|l| l.contains("approval: release-manager"));
        assert_eq!(approvals.count(), 1, "{plan}");
        assert_eq!(plan.matches("at most 1 per run").count(), 6, "{plan}");
    }
}
