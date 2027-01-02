#![cfg(unix)]
//! The check builds a package's tests once and starts the test binary itself, and a stored pass
//! then depends on the files that build read. Neither may make the check weaker: the same
//! tests run, a failure still fails with its output, and anything the check cannot be sure of
//! is left to `cargo test` and to whole package directories.
//!
//! Each project here is a new application from `cargo velocity new`, built into one directory
//! under the workspace's `target` so that Velocity itself is compiled once.
use serde_json::Value;
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::Once,
};

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

/// Downloads what the lock file names and this machine does not have, once. `cargo metadata` wants
/// every crate, and a build fetches only those for the system it runs on.
fn every_crate_is_here() {
    static FETCHED: Once = Once::new();
    FETCHED.call_once(|| {
        let fetched = Command::new("cargo")
            .current_dir(workspace())
            .args(["fetch", "--locked"])
            .output()
            .unwrap();
        assert!(fetched.status.success(), "{fetched:?}");
    });
}

/// Writes a script that can be started at once. Another process makes the file that is started: one
/// open for writing here is open in whatever another test starts at that moment too, and a program
/// that is open for writing cannot be started ("Text file busy").
fn write_program(path: &Path, text: &str) {
    let written = path.with_extension("text");
    fs::write(&written, text).unwrap();
    let made = Command::new("install")
        .args(["-m", "755"])
        .args([&written, path])
        .status()
        .unwrap();
    assert!(made.success());
}

/// An application, and a `cargo` in front of the real one that writes down how it was called.
struct Project {
    root: tempfile::TempDir,
    /// The package's name. Cargo names what it builds after the package and not after where
    /// it is, so two projects that share a build directory must not share a name.
    name: String,
}

impl Project {
    /// A new application, changed by `prepare` before anything is built.
    fn new(name: &str, prepare: impl FnOnce(&Project)) -> Self {
        let project = Project {
            root: tempfile::tempdir().unwrap(),
            name: name.to_owned(),
        };
        let velocity = workspace().join("crates/velocity");
        let made = Command::new(env!("CARGO_BIN_EXE_cargo-velocity"))
            .current_dir(project.root.path())
            .args(["new", name])
            .arg(format!("--velocity={}", velocity.display()))
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
        // The workspace's lock file names every crate the application needs, so with those here
        // nothing is looked up.
        every_crate_is_here();
        fs::copy(workspace().join("Cargo.lock"), project.at("Cargo.lock")).unwrap();
        // The linter is not what is tested here, and it would build everything a second time.
        project.edit("Velocity.toml", |text| {
            let cut = text.find("# Commands that are not tests").unwrap();
            text[..cut].to_owned()
        });
        let real = std::env::split_paths(&std::env::var_os("PATH").unwrap())
            .map(|directory| directory.join("cargo"))
            .find(|program| program.is_file())
            .unwrap();
        let bin = project.root.path().join("bin");
        fs::create_dir_all(&bin).unwrap();
        write_program(
            &bin.join("cargo"),
            &format!(
                "#!/bin/sh\necho \"$*\" >> '{}'\nexec '{}' \"$@\"\n",
                project.log().display(),
                real.display()
            ),
        );
        prepare(&project);
        // One build before any check, so that the lock file is as cargo leaves it.
        let built = project.cargo(&["test", "-q", "-p", "app", "--no-run"]);
        assert!(built.status.success(), "{built:?}");
        project.forget_calls();
        project
    }

    fn at(&self, name: &str) -> PathBuf {
        self.root.path().join(&self.name).join(name)
    }

    /// Text written here about a package called `app`, about this one.
    fn named(&self, text: &str) -> String {
        text.replace("app", &self.name)
    }

    /// Gives the one group of tests a line more in `Velocity.toml`.
    fn configure(&self, line: &str) {
        let before = self.named("package = \"app\"\n\n# Who sets");
        let after = self.named(&format!("package = \"app\"\n{line}\n\n# Who sets"));
        self.edit("Velocity.toml", |text| {
            assert!(text.contains(&before), "{text}");
            text.replacen(&before, &after, 1)
        });
    }

    fn log(&self) -> PathBuf {
        self.root.path().join("cargo-calls")
    }

    fn write(&self, name: &str, text: &str) {
        let path = self.at(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, self.named(text)).unwrap();
    }

    fn edit(&self, name: &str, change: impl FnOnce(&str) -> String) {
        let text = fs::read_to_string(self.at(name)).unwrap();
        fs::write(self.at(name), change(&text)).unwrap();
    }

    fn append(&self, name: &str, text: &str) {
        self.edit(name, |before| format!("{before}{}", self.named(text)));
    }

    fn command(&self, program: &str) -> Command {
        let mut path = vec![self.root.path().join("bin")];
        path.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap()));
        let mut command = Command::new(program);
        command
            .current_dir(self.at(""))
            .env("PATH", std::env::join_paths(path).unwrap())
            .env("CARGO_TARGET_DIR", workspace().join("target/one-build"))
            .env("CARGO_NET_OFFLINE", "true")
            // What cargo says is compared here, and a CI asks for it in colour.
            .env_remove("CARGO_TERM_COLOR");
        command
    }

    fn cargo(&self, args: &[&str]) -> Output {
        self.command("cargo")
            .args(args.iter().map(|arg| self.named(arg)))
            .output()
            .unwrap()
    }

    fn velocity(&self, args: &[&str]) -> Output {
        self.command(env!("CARGO_BIN_EXE_cargo-velocity"))
            .args(args)
            .output()
            .unwrap()
    }

    fn json(&self, args: &[&str], expected: bool) -> Value {
        let out = self.velocity(args);
        assert_eq!(out.status.success(), expected, "{out:?}");
        let report: Value =
            serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e} {out:?}"));
        // No two phases count the same moment, so together they are no more than the whole.
        // The two test phases are a split of `tests` and count once.
        if let Some(phases) = report["metrics"]["phases_ms"].as_object() {
            let counted: u64 = phases
                .iter()
                .filter(|(name, _)| !matches!(name.as_str(), "tests_build" | "tests_run"))
                .map(|(_, ms)| ms.as_u64().unwrap())
                .sum();
            let whole = report["metrics"]["elapsed_ms"].as_u64().unwrap();
            assert!(counted <= whole, "{counted} > {whole}: {phases:?}");
        }
        report
    }

    /// How cargo was called since the calls were last forgotten: its arguments, one call a line.
    fn calls(&self) -> Vec<String> {
        fs::read_to_string(self.log())
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    /// The calls that build or run tests.
    fn test_calls(&self) -> Vec<String> {
        self.calls()
            .into_iter()
            .filter(|call| call.starts_with("test "))
            .collect()
    }

    fn forget_calls(&self) {
        let _ = fs::remove_file(self.log());
    }

    /// What `plan` says will happen and what `check` then does, which must be the same thing.
    /// Returns whether the test ran, and the inputs named as changed.
    fn step(&self, about: &str) -> (bool, Vec<String>) {
        let plan = self.json(&["plan", "--json"], true);
        let report = self.json(&["check", "--json"], true);
        let test = &report["tests"][0];
        let ran = report["ran"] == 1;
        assert_eq!(report["reused"] == 1, !ran, "{about}: {report}");
        assert_eq!(
            plan["tests"][0]["action"],
            if ran { "run" } else { "reuse" },
            "{about}: {plan}"
        );
        assert_eq!(
            plan["tests"][0]["changed_inputs"], test["changed_inputs"],
            "{about}"
        );
        let changed = test["changed_inputs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|name| name.as_str().unwrap().to_owned())
            .collect();
        (ran, changed)
    }
}

/// The tests a run names, each with how it ended, and the totals libtest prints.
fn tests_in(output: &[u8]) -> BTreeSet<String> {
    String::from_utf8_lossy(output)
        .lines()
        .filter(|line| line.starts_with("test ") && line.contains(" ... "))
        .map(str::to_owned)
        .chain(
            String::from_utf8_lossy(output)
                .lines()
                .filter(|line| line.starts_with("test result:"))
                .filter_map(|line| line.split(" finished in ").next())
                .map(str::to_owned),
        )
        .collect()
}

const A_TEST_OF_ITS_OWN: &str = "\n#[cfg(test)]\nmod more {\n    #[test]\n    fn notes_are_built_in() {\n        assert!(!include_str!(\"../notes.txt\").is_empty());\n        assert_eq!(dep_read::one(), 1);\n    }\n}\n";

#[test]
fn one_build_serves_the_composition_and_the_tests_and_runs_what_cargo_test_runs() {
    let project = Project::new("app_served", |_| {});
    let by_cargo = project.cargo(&["test", "-p", "app"]);
    let expected = tests_in(&by_cargo.stdout);
    assert!(expected.len() >= 3, "{by_cargo:?}");
    project.forget_calls();

    let checked = project.velocity(&["check"]);
    assert!(checked.status.success(), "{checked:?}");
    assert_eq!(tests_in(&checked.stdout), expected, "{checked:?}");
    // Cargo built once, and was not asked to run anything a second time.
    let calls = project.test_calls();
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert!(
        calls[0].starts_with(&project.named("test -p app --message-format=")),
        "{calls:?}"
    );

    // With nothing changed, nothing is built and nothing runs.
    project.forget_calls();
    let again = project.json(&["check", "--json"], true);
    assert_eq!((&again["ran"], &again["reused"]), (&0.into(), &1.into()));
    assert_eq!(project.test_calls(), [] as [String; 0]);
}

#[test]
fn a_failing_test_fails_the_check_with_its_output_and_so_does_a_build_that_fails() {
    let project = Project::new("app_failing", |_| {});
    project.append(
        "src/main.rs",
        "\n#[cfg(test)]\nmod broken {\n    #[test]\n    fn this_one_fails() {\n        panic!(\"the reason is here\");\n    }\n}\n",
    );
    let report = project.json(&["check", "--json"], false);
    let test = &report["tests"][0];
    assert_eq!(report["ok"], false);
    assert_eq!(test["status"], "failed");
    assert_eq!(
        test["command"],
        serde_json::json!(["cargo", "test", "-p", "app_failing"])
    );
    let output = test["output"].as_str().unwrap();
    for part in [
        "test broken::this_one_fails ... FAILED",
        "the reason is here",
        "test result: FAILED. 3 passed; 1 failed",
        "error: test failed, to rerun pass `-p app`",
    ] {
        assert!(output.contains(&project.named(part)), "{part}: {output}");
    }
    assert_eq!(project.test_calls().len(), 1, "{:?}", project.calls());
    // The failure is not reused: the same check runs the test again.
    assert_eq!(project.json(&["check", "--json"], false)["ran"], 1);

    project.append("src/main.rs", "\nfn unfinished( {\n");
    let stopped = project.velocity(&["check", "--json"]);
    assert!(!stopped.status.success(), "{stopped:?}");
    let said: Value = serde_json::from_slice(&stopped.stdout).unwrap();
    assert_eq!(said["ok"], false);
    // What the compiler said went to the terminal, as it did before.
    let shown = String::from_utf8_lossy(&stopped.stderr);
    assert!(shown.contains("unfinished"), "{shown}");
    // Whoever reads only the report has it too: the error and where it is, and no progress.
    let error = said["error"].as_str().unwrap();
    assert!(
        error.contains(": unfinished") || error.contains("fn unfinished( {"),
        "{error}"
    );
    assert!(
        error.contains("--> ") && error.contains("src/main.rs:"),
        "{error}"
    );
    assert!(!error.contains("Compiling"), "{error}");
    // A step is one line.
    let next = said["next"][0].as_str().unwrap();
    assert!(!next.contains('\n') && next.contains("`error`"), "{next}");

    // The report has the same words where cargo writes in colour, as it does in many a CI.
    let coloured = project
        .command(env!("CARGO_BIN_EXE_cargo-velocity"))
        .env("CARGO_TERM_COLOR", "always")
        .args(["check", "--json"])
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&coloured.stderr).contains("\x1b["));
    let coloured: Value = serde_json::from_slice(&coloured.stdout).unwrap();
    assert_eq!(coloured["error"], said["error"]);
}

/// Nothing failed when no entry is selected, and nothing was shown to pass.
#[test]
fn testing_what_no_entry_depends_on_says_that_nothing_ran() {
    let project = Project::new("app_unselected", |_| {});
    let added = project.velocity(&[
        "add",
        "component",
        "Mailer",
        "--port=mail.out",
        "--transition=mail.send.v1",
        "--capability=mail.send",
    ]);
    assert!(added.status.success(), "{added:?}");
    project.edit("src/main.rs", |text| {
        text.replacen("mod greeter;", "mod greeter;\nmod mailer;", 1)
    });
    project.edit("src/composition.rs", |text| {
        let greeter = ".with::<crate::greeter::Greeter<crate::greeter::FakeGreeterPort>>()";
        assert!(text.contains(greeter), "{text}");
        let mailer = ".with::<crate::mailer::Mailer<crate::mailer::FakeMailerPort>>()";
        text.replacen(greeter, &format!("{greeter}{mailer}"), 1)
    });
    project.json(&["check", "--json"], true);

    let test = |node| project.velocity(&["test", ".velocity-store", "--affected", node]);
    let ran = test("transition:greeting.send.v1");
    assert_eq!(ran.status.code(), Some(0), "{ran:?}");
    assert!(String::from_utf8_lossy(&ran.stdout).contains("verification=passed"));

    // The one entry names the other transition.
    let ran = test("transition:mail.send.v1");
    assert_eq!(ran.status.code(), Some(2), "{ran:?}");
    let shown = String::from_utf8_lossy(&ran.stdout);
    assert!(!shown.contains("passed"), "{shown}");
    let said = String::from_utf8_lossy(&ran.stderr);
    let nothing = "nothing ran: no [[tests]] entry depends on transition:mail.send.v1";
    assert!(said.contains(nothing), "{said}");
}

/// A file in `velocity/policies/` that is no policy stops the compiler, with the file's name, and
/// stops the check before it builds anything, with the same words in its report.
#[test]
fn a_policy_file_that_is_no_policy_stops_the_build_and_the_check_and_both_name_it() {
    let project = Project::new("app_policies", |_| {});
    project.append(
        "velocity/policies/greeting.send.yaml",
        "  - transition: greeting.recall.v1\n",
    );
    let wrong = "velocity/policies/greeting.send.yaml does not compile: a policy file holds exactly one policy entry, found 2";

    for args in [
        &["build", "-p", "app"][..],
        &["test", "-p", "app", "--no-run"],
    ] {
        let built = project.cargo(args);
        assert!(!built.status.success(), "{built:?}");
        let said = String::from_utf8_lossy(&built.stderr);
        assert_eq!(said.matches(wrong).count(), 1, "{said}");
        assert!(
            said.contains(&format!("error: policy file {wrong}")),
            "{said}"
        );
    }

    project.forget_calls();
    let stopped = project.velocity(&["check", "--json"]);
    assert!(!stopped.status.success(), "{stopped:?}");
    let said: Value = serde_json::from_slice(&stopped.stdout).unwrap();
    assert_eq!(said["ok"], false);
    assert!(said["error"].as_str().unwrap().ends_with(wrong), "{said}");
    assert_eq!(project.test_calls(), [] as [String; 0]);
}

#[test]
fn a_command_of_its_own_runs_as_written_and_keeps_whole_directories() {
    let project = Project::new("app_commanded", |project| {
        project.configure(
            "command = [\"cargo\", \"test\", \"-p\", \"app\", \"--\", \"--test-threads=1\"]",
        );
    });
    assert!(
        fs::read_to_string(project.at("Velocity.toml"))
            .unwrap()
            .contains("--test-threads=1")
    );
    let first = project.json(&["check", "--json"], true);
    assert_eq!(first["ran"], 1);
    let calls = project.test_calls();
    assert!(
        calls.contains(&project.named("test -p app -- --test-threads=1")),
        "{calls:?}"
    );
    assert_eq!(project.step("nothing changed"), (false, vec![]));
    // A file no build reads is still an input, because the whole directory is.
    project.append("README.md", "\nmore\n");
    assert_eq!(project.step("a README"), (true, vec![".".to_owned()]));
}

#[test]
fn a_package_with_more_than_one_test_binary_or_doc_tests_is_left_to_cargo() {
    let project = Project::new("app_several", |project| {
        project.write(
            "src/lib.rs",
            "/// ```\n/// assert_eq!(app::two(), 2);\n/// ```\npub fn two() -> u32 {\n    2\n}\n",
        );
        project.write(
            "tests/extra.rs",
            "#[test]\nfn the_extra_binary_runs() {\n    assert_eq!(app::two(), 2);\n}\n",
        );
    });
    let by_cargo = project.cargo(&["test", "-p", "app"]);
    let expected = tests_in(&by_cargo.stdout);
    let named = |part: &str| expected.iter().any(|line| line.contains(part));
    assert!(
        named("the_extra_binary_runs") && named("src/lib.rs - two"),
        "{expected:?}"
    );
    project.forget_calls();

    let checked = project.velocity(&["check"]);
    assert!(checked.status.success(), "{checked:?}");
    assert_eq!(tests_in(&checked.stdout), expected, "{checked:?}");
    assert_eq!(
        project.test_calls(),
        ["test -q -p app -- velocity_composition", "test -p app"].map(|call| project.named(call))
    );
    project.append("README.md", "\nmore\n");
    assert_eq!(project.step("a README"), (true, vec![".".to_owned()]));
}

#[test]
fn a_configured_runner_is_left_to_cargo_and_a_pass_stored_the_old_way_is_still_a_pass() {
    let project = Project::new("app_older", |_| {});
    // Cargo reads this name as a runner for a target nobody builds for, so nothing changes
    // for it. The check sees that a runner is configured and stands back.
    let first = project
        .command(env!("CARGO_BIN_EXE_cargo-velocity"))
        .env("CARGO_TARGET_NOWHERE_RUNNER", "unused")
        .args(["check", "--json"])
        .output()
        .unwrap();
    assert!(first.status.success(), "{first:?}");
    assert_eq!(
        project.test_calls(),
        ["test -q -p app -- velocity_composition", "test -p app"].map(|call| project.named(call))
    );
    // That pass was stored as every pass was before: against whole directories, with nothing
    // about what the build read. It is reused as it is.
    project.forget_calls();
    assert_eq!(project.step("an older pass"), (false, vec![]));
    // It still depends on everything in the package, so a README runs the test once more.
    project.append("README.md", "\nmore\n");
    assert_eq!(project.step("a README"), (true, vec![".".to_owned()]));
    // That run learned what the build reads, and a README is not part of it.
    project.append("README.md", "\nand more\n");
    assert_eq!(project.step("a README again"), (false, vec![]));
}

#[test]
fn a_pass_is_reused_until_something_the_build_read_changes() {
    let project = Project::new("app_reading", |project| {
        project.write(
            "dep/Cargo.toml",
            "[package]\nname = \"dep_read\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        );
        project.write("dep/src/lib.rs", "pub fn one() -> u32 {\n    1\n}\n");
        project.append("Cargo.toml", "dep_read = { path = \"dep\" }\n");
        project.write("notes.txt", "built in\n");
        project.write("data/fixture.txt", "read when the test runs\n");
        project.append("src/main.rs", A_TEST_OF_ITS_OWN);
        project.configure("inputs = [\"data/fixture.txt\"]");
    });
    let one = |name: &str| (true, vec![name.to_owned()]);
    assert!(project.step("the first check").0);
    assert_eq!(project.step("nothing changed"), (false, vec![]));

    // `cargo run` and `cargo velocity` set variables of their own, which the build of this
    // package never sees: cargo gives the compiler its own values for them.
    let under_cargo = project
        .command(env!("CARGO_BIN_EXE_cargo-velocity"))
        .env("CARGO_PKG_VERSION", "9.9.9")
        .env("CARGO_PKG_NAME", "something-else")
        .args(["check", "--json"])
        .output()
        .unwrap();
    let under_cargo: Value = serde_json::from_slice(&under_cargo.stdout).unwrap();
    assert_eq!(under_cargo["reused"], 1, "{under_cargo}");

    // Files no build read: a document, a file beside the sources that no module names, and
    // one in the local package the application depends on.
    project.append("README.md", "\nmore\n");
    project.write("docs/design.md", "a thought\n");
    project.write("src/unused.rs", "pub fn nobody_calls_this() {}\n");
    project.write("dep/NOTES.md", "a thought\n");
    assert_eq!(project.step("files no build read"), (false, vec![]));

    project.append("src/greeter.rs", "// a comment\n");
    assert_eq!(project.step("a source file"), one("src/greeter.rs"));

    project.append("notes.txt", "more\n");
    assert_eq!(project.step("an include_str! target"), one("notes.txt"));

    project.append("data/fixture.txt", "more\n");
    assert_eq!(project.step("a listed input"), one("data/fixture.txt"));

    project.append("Cargo.toml", "# a comment\n");
    assert_eq!(project.step("the manifest"), one("Cargo.toml"));

    project.append("dep/src/lib.rs", "// a comment\n");
    assert_eq!(
        project.step("a file in a local dependency"),
        one("dep/src/lib.rs")
    );

    // The build script watches the policy directory, so a policy is read twice over.
    project.append("velocity/policies/greeting.send.yaml", "# a comment\n");
    let (ran, changed) = project.step("a policy");
    assert!(ran);
    assert!(
        changed.contains(&"velocity/policies/greeting.send.yaml".to_owned()),
        "{changed:?}"
    );

    // A file added to a directory a build script watches changes no file the build read.
    project.write("velocity/policies/notes.txt", "not a policy\n");
    assert_eq!(
        project.step("a file added under a watched directory"),
        one("velocity/policies")
    );

    // A file added where cargo looks for targets is a second test binary. The pass is not
    // reused, and what runs is everything `cargo test` runs.
    project.write("tests/extra.rs", "#[test]\nfn the_extra_binary_runs() {}\n");
    project.forget_calls();
    let (ran, changed) = project.step("a new test target");
    assert!(ran, "{changed:?}");
    assert_eq!(changed, ["targets:."], "{:?}", project.calls());
    project.append("src/greeter.rs", "// another comment\n");
    let shown = project.velocity(&["check"]);
    let shown = String::from_utf8_lossy(&shown.stdout).into_owned();
    assert!(shown.contains("the_extra_binary_runs"), "{shown}");
}

const TESTS_THAT_READ: &str = r#"
#[cfg(test)]
mod reading {
    use std::path::Path;

    #[test]
    fn files_are_read_while_the_test_runs() {
        let package = Path::new(env!("CARGO_MANIFEST_DIR"));
        // Named from the package directory, and as a path from where the test runs.
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("data/fixture.txt");
        assert!(std::fs::read_to_string(fixture).is_ok());
        assert!(std::fs::read_to_string("notes/run.txt").is_ok());
        // Built in as well, so the build already answers for it.
        let built_in = Path::new(env!("CARGO_MANIFEST_DIR")).join("notes.txt");
        assert_eq!(std::fs::read_to_string(built_in).unwrap(), include_str!("../notes.txt"));
        // Made by the test, somewhere nobody can name beforehand.
        let made = std::env::temp_dir().join(format!("app-reading-{}", std::process::id()));
        std::fs::write(&made, "x").unwrap();
        assert_eq!(std::fs::read_to_string(&made).unwrap(), "x");
        std::fs::remove_file(&made).unwrap();
        // Not there, so no edit to it can be missed.
        assert!(std::fs::read_to_string("no/such/file.txt").is_err());
        assert!(package.is_dir());
    }
}
"#;

#[test]
fn a_file_a_test_reads_that_nothing_covers_is_named_and_fails_nothing() {
    let project = Project::new("app_unlisted", |project| {
        project.write("notes.txt", "built in\n");
        project.write("data/fixture.txt", "read when the test runs\n");
        project.write("notes/run.txt", "read when the test runs\n");
        project.append("src/main.rs", TESTS_THAT_READ);
    });
    let unlisted = |report: &Value| -> Vec<(String, String)> {
        report["unlisted_reads"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|read| {
                assert_eq!(read["test"], "app_unlisted", "{read}");
                (
                    read["at"].as_str().unwrap().to_owned(),
                    read["path"].as_str().unwrap().to_owned(),
                )
            })
            .collect()
    };
    let line = |text: &str| {
        let source = fs::read_to_string(project.at("src/main.rs")).unwrap();
        let at = source.lines().position(|line| line.contains(text)).unwrap();
        format!("src/main.rs:{}", at + 1)
    };
    let expected = vec![
        (
            line("join(\"data/fixture.txt\")"),
            "data/fixture.txt".to_owned(),
        ),
        (
            line("read_to_string(\"notes/run.txt\")"),
            "notes/run.txt".to_owned(),
        ),
    ];
    // The run that learns what the build read says it, and so does every reuse after it. The
    // check passes all the same.
    for about in ["the first check", "a reused pass"] {
        let report = project.json(&["check", "--json"], true);
        assert_eq!(report["ok"], true, "{about}");
        assert_eq!(unlisted(&report), expected, "{about}: {report}");
        let next = report["next"].to_string();
        assert!(
            next.contains("add \\\"data/fixture.txt\\\" to `inputs` in the [[tests]] entry"),
            "{about}: {next}"
        );
    }
    // The pass really is reused after the file changes, which is what the report warns of.
    project.append("data/fixture.txt", "changed\n");
    assert_eq!(project.json(&["check", "--json"], true)["reused"], 1);

    // Listed, by file or by a directory above it, nothing is said.
    project.configure("inputs = [\"data\", \"notes/run.txt\"]");
    let listed = project.json(&["check", "--json"], true);
    assert_eq!(listed["ran"], 1);
    assert!(listed.get("unlisted_reads").is_none(), "{listed}");
    project.append("data/fixture.txt", "changed again\n");
    assert_eq!(project.json(&["check", "--json"], true)["ran"], 1);

    // An entry with a command of its own depends on whole directories, which cover the lot.
    project.edit("Velocity.toml", |text| {
        text.replacen(
            "inputs = [\"data\", \"notes/run.txt\"]",
            &project.named("command = [\"cargo\", \"test\", \"-p\", \"app\"]"),
            1,
        )
    });
    let whole = project.json(&["check", "--json"], true);
    assert_eq!(whole["ran"], 1);
    assert!(whole.get("unlisted_reads").is_none(), "{whole}");
}

const AN_INTEGRATION_TEST: &str = r#"
use std::path::Path;

#[test]
fn the_extra_binary_runs_as_cargo_runs_it() {
    // Cargo starts a test binary in its package's directory and says where that is.
    let here = std::env::current_dir().unwrap();
    assert_eq!(here, Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()));
    assert_eq!(here, Path::new(env!("CARGO_MANIFEST_DIR")));
    // It builds the application for an integration test, and says where that is too.
    assert!(Path::new(env!("CARGO_BIN_EXE_app")).is_file());
    assert_eq!(include_str!("built_in.txt"), "built in\n");
    assert!(std::fs::read_to_string("tests/data/run.txt").is_ok());
}
"#;

/// A package with a second test binary and no doc-tests: the check builds once, starts each
/// binary as cargo would, in cargo's order, and a pass depends on what any of them was built
/// from.
#[test]
fn a_recovery_is_judged_by_the_files_it_put_back_and_not_by_the_build_before_them() {
    let project = Project::new("app_recovered", |_| {});
    project.json(&["checkpoint", "--json"], true);
    let good = fs::read_to_string(project.at("src/greeter.rs")).unwrap();
    project.edit("src/greeter.rs", |text| {
        assert!(text.contains("self.port.call(&input)"), "{text}");
        text.replace("self.port.call(&input)", "self.port.call(\"nobody\")")
    });
    let failed = project.json(&["check", "--json"], false);
    let revision = failed["revision"].as_str().unwrap();
    let report = project.json(
        &[
            "recover",
            ".velocity-store",
            "--apply",
            &format!("--from={revision}"),
            "--json",
        ],
        true,
    );
    assert_eq!(
        fs::read_to_string(project.at("src/greeter.rs")).unwrap(),
        good
    );
    assert_eq!(report["ok"], true, "{report}");
    assert!(report["recovery"].is_object(), "{report}");
    // Recovery names the configuration by its whole path. Its rules are the same rules.
    assert!(report.get("rules_loosened").is_none(), "{report}");
    let next = project.json(&["check", "--json"], true);
    assert!(next.get("rules_loosened").is_none(), "{next}");
}

#[test]
fn several_test_binaries_are_built_once_and_each_is_started_as_cargo_starts_it() {
    let project = Project::new("app_binaries", |project| {
        project.write("tests/extra.rs", AN_INTEGRATION_TEST);
        project.write("tests/built_in.txt", "built in\n");
        project.write("tests/data/run.txt", "read when the test runs\n");
    });
    let by_cargo = project.cargo(&["test", "-p", "app"]);
    assert!(by_cargo.status.success(), "{by_cargo:?}");
    let expected = tests_in(&by_cargo.stdout);
    assert!(
        expected
            .iter()
            .any(|line| line.contains("the_extra_binary_runs_as_cargo_runs_it ... ok")),
        "{expected:?}"
    );
    project.forget_calls();

    let checked = project.velocity(&["check"]);
    assert!(checked.status.success(), "{checked:?}");
    assert_eq!(tests_in(&checked.stdout), expected, "{checked:?}");
    let shown = String::from_utf8_lossy(&checked.stdout).into_owned();
    // The unit tests first and the integration test after, as cargo runs them.
    let (unit, extra) = (
        shown.find("     Running unittests (").unwrap(),
        shown.find("     Running tests/extra.rs (").unwrap(),
    );
    assert!(unit < extra, "{shown}");
    // Cargo built once, and was not asked to run anything a second time.
    let calls = project.test_calls();
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert!(
        calls[0].starts_with(&project.named("test -p app --message-format=")),
        "{calls:?}"
    );
    // With nothing changed, nothing is built and nothing runs.
    project.forget_calls();
    let again = project.json(&["check", "--json"], true);
    assert_eq!((&again["ran"], &again["reused"]), (&0.into(), &1.into()));
    assert_eq!(project.test_calls(), [] as [String; 0]);
    assert_eq!(project.step("nothing changed"), (false, vec![]));

    // The integration test reads a file while it runs, and that is said as it is for a unit
    // test: nothing covers it.
    let report = project.json(&["check", "--json"], true);
    let unlisted: Vec<&str> = report["unlisted_reads"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|read| read["path"].as_str().unwrap())
        .collect();
    assert_eq!(unlisted, ["tests/data/run.txt"], "{report}");
    project.configure("inputs = [\"tests/data\"]");
    let listed = project.json(&["check", "--json"], true);
    assert_eq!(listed["ran"], 1);
    assert!(listed.get("unlisted_reads").is_none(), "{listed}");

    // A pass depends on every file any of the binaries was built from, and on nothing else.
    let one = |name: &str| (true, vec![name.to_owned()]);
    project.append("README.md", "\nmore\n");
    assert_eq!(project.step("a README"), (false, vec![]));
    project.append("tests/extra.rs", "// a comment\n");
    assert_eq!(project.step("the integration test"), one("tests/extra.rs"));
    project.write("tests/built_in.txt", "built in\n");
    assert_eq!(project.step("the same text again"), (false, vec![]));
    project.append("src/greeter.rs", "// a comment\n");
    assert_eq!(project.step("a source file"), one("src/greeter.rs"));
    project.append("tests/data/run.txt", "more\n");
    assert_eq!(project.step("a listed input"), one("tests/data"));

    // A failure in the second binary fails the check with its output and cargo's last line.
    project.edit("tests/extra.rs", |text| {
        text.replacen("\"built in\\n\"", "\"something else\"", 1)
    });
    let report = project.json(&["check", "--json"], false);
    let output = report["tests"][0]["output"].as_str().unwrap();
    for part in [
        "     Running tests/extra.rs (",
        "test the_extra_binary_runs_as_cargo_runs_it ... FAILED",
        "error: test failed, to rerun pass `-p app --test extra`",
    ] {
        assert!(output.contains(&project.named(part)), "{part}: {output}");
    }
    assert_eq!(report["tests"][0]["status"], "failed");

    // Cargo stops at the first binary that fails, so the second is not started.
    project.append(
        "src/main.rs",
        "\n#[cfg(test)]\nmod broken {\n    #[test]\n    fn this_one_fails() {\n        panic!(\"the reason is here\");\n    }\n}\n",
    );
    let by_cargo = project.cargo(&["test", "-p", "app"]);
    assert!(!by_cargo.status.success());
    let expected = tests_in(&by_cargo.stdout);
    assert!(
        !expected
            .iter()
            .any(|line| line.contains("the_extra_binary")),
        "{expected:?}"
    );
    let checked = project.velocity(&["check"]);
    assert!(!checked.status.success(), "{checked:?}");
    assert_eq!(tests_in(&checked.stdout), expected, "{checked:?}");
    let report = project.json(&["check", "--json"], false);
    let output = report["tests"][0]["output"].as_str().unwrap();
    assert!(
        output.contains(&project.named("error: test failed, to rerun pass `-p app --bin app`")),
        "{output}"
    );
}

/// The applications in this repository whose tests the check starts itself. Terminal Velocity is
/// not in the public one.
#[test]
fn the_examples_run_the_same_tests_under_the_check_as_under_cargo_test() {
    for (config, package) in [
        (
            "examples/terminal-velocity/Velocity.toml",
            "terminal-velocity",
        ),
        ("examples/shipyard/Velocity.toml", "shipyard"),
        (
            "skills/velocity/examples/Velocity.toml",
            "velocity-skill-examples",
        ),
    ] {
        if package == "terminal-velocity" && !workspace().join(config).exists() {
            continue;
        }
        let by_cargo = Command::new("cargo")
            .current_dir(workspace())
            .args(["test", "-p", package])
            .output()
            .unwrap();
        let expected = tests_in(&by_cargo.stdout);
        assert!(by_cargo.status.success(), "{package}: {by_cargo:?}");
        assert!(expected.len() > 3, "{package}: {expected:?}");

        let store = tempfile::tempdir().unwrap();
        let checked = Command::new(env!("CARGO_BIN_EXE_cargo-velocity"))
            .current_dir(workspace())
            .arg("check")
            .arg(format!("--config={config}"))
            .arg(format!("--store={}", store.path().display()))
            .output()
            .unwrap();
        let shown = String::from_utf8_lossy(&checked.stdout);
        assert!(checked.status.success(), "{package}: {checked:?}");
        // The check started the binary itself: this is the line it prints when it does.
        assert!(
            shown.contains("     Running unittests ("),
            "{package}: {shown}"
        );
        assert_eq!(tests_in(&checked.stdout), expected, "{package}");
    }
}

/// An example that describes its composition from its test binary is built once: nothing is
/// run to print the composition, which would be a build of its own.
#[test]
fn an_example_that_names_its_package_for_the_composition_is_built_once() {
    let scratch = tempfile::tempdir().unwrap();
    let real = std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|directory| directory.join("cargo"))
        .find(|program| program.is_file())
        .unwrap();
    let (bin, log) = (scratch.path().join("bin"), scratch.path().join("calls"));
    fs::create_dir_all(&bin).unwrap();
    write_program(
        &bin.join("cargo"),
        &format!(
            "#!/bin/sh\necho \"$*\" >> '{}'\nexec '{}' \"$@\"\n",
            log.display(),
            real.display()
        ),
    );
    let mut path = vec![bin];
    path.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap()));
    let checked = Command::new(env!("CARGO_BIN_EXE_cargo-velocity"))
        .current_dir(workspace())
        .env("PATH", std::env::join_paths(path).unwrap())
        .args(["check", "--json", "--config=examples/fetcher/Velocity.toml"])
        .arg(format!(
            "--store={}",
            scratch.path().join("store").display()
        ))
        .output()
        .unwrap();
    assert!(checked.status.success(), "{checked:?}");
    let report: Value = serde_json::from_slice(&checked.stdout).unwrap();
    assert_eq!(report["ran"], 1, "{report}");
    let calls = fs::read_to_string(&log).unwrap();
    let builds: Vec<&str> = calls
        .lines()
        .filter(|call| {
            ["test ", "run ", "build "]
                .iter()
                .any(|verb| call.starts_with(verb))
        })
        .collect();
    assert_eq!(builds.len(), 1, "{builds:?}");
    assert!(
        builds[0].starts_with("test -p velocity-fetcher --message-format="),
        "{builds:?}"
    );
}
