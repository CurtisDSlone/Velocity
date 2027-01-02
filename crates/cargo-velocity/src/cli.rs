//! The shape of every command, checked before anything is read, opened or created.
//!
//! An argument that starts with `-` is an option and must be one the command takes. A command
//! that names a store takes it first, as a word, so an option can never become a directory.
// file-kw: command line arguments flags options parser usage help
use std::path::Path;

/// What a command does with the store it names.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StoreUse {
    /// The command names no store as a word.
    None,
    /// The store must already be there. The command does not create one.
    Existing,
    /// The command may create the store.
    Creates,
}

pub struct Shape {
    pub usage: &'static str,
    /// Options written alone, such as `--json`.
    flags: &'static [&'static str],
    /// Options written `--name=value`, at most once each.
    values: &'static [&'static str],
    /// Options written `--name=value` that may repeat.
    many: &'static [&'static str],
    /// Values that may be empty.
    may_be_empty: &'static [&'static str],
    /// The fewest and the most words.
    words: (usize, usize),
    /// A word that must be this literal, counted from zero.
    marker: Option<(usize, &'static str)>,
    /// Options come after every word.
    options_last: bool,
    pub store: StoreUse,
}

const NO: &[&str] = &[];
const JSON: &[&str] = &["--json"];

const fn plain(usage: &'static str, min: usize, max: usize) -> Shape {
    Shape {
        usage,
        flags: NO,
        values: NO,
        many: NO,
        may_be_empty: NO,
        words: (min, max),
        marker: None,
        options_last: false,
        store: StoreUse::None,
    }
}

const fn stored(usage: &'static str, min: usize, max: usize) -> Shape {
    Shape {
        store: StoreUse::Existing,
        ..plain(usage, min, max)
    }
}

pub fn shape(command: &str) -> Option<Shape> {
    Some(match command {
        "--version" | "-V" => plain("cargo-velocity --version", 0, 0),
        "explore" | "counterexample" => Shape {
            flags: JSON,
            values: &["config", "depth"],
            ..plain(
                "cargo-velocity explore|counterexample [--depth=N] [--config=<file>] [--json]",
                0,
                0,
            )
        },
        "invariants" => Shape {
            flags: JSON,
            values: &["config"],
            ..plain("cargo-velocity invariants [--config=<file>] [--json]", 0, 0)
        },
        "spec" => Shape {
            flags: &[
                "--json",
                "--design",
                "--dot",
                "--save",
                "--context",
                "--build",
            ],
            values: &["config", "store", "draft"],
            ..plain(
                "cargo-velocity spec [<component>|app] [--design] [--draft=<name> [--save]] [--context|--build|--dot] [--config=<Velocity.toml>] [--store=<dir>] [--json]",
                0,
                1,
            )
        },
        "modules" => Shape {
            flags: JSON,
            values: &["config"],
            ..plain(
                "cargo-velocity modules [--config=<Velocity.toml>] [--json]",
                0,
                0,
            )
        },
        "find" => Shape {
            flags: &["--json", "--explain"],
            values: &["in", "scope", "limit", "callers", "uses", "impact", "depth"],
            ..plain(
                "cargo-velocity find <words...> [--explain] [--in=<path>] [--scope=code|docs|all] [--limit=<n>] [--json]\n       cargo-velocity find --callers=<name> | --uses=<name> | --impact=<name> [--depth=<n>] [--in=<path>] [--limit=<n>] [--json]",
                0,
                usize::MAX,
            )
        },
        "graph" => Shape {
            flags: JSON,
            values: &["config"],
            ..plain(
                "cargo-velocity graph [--config=<Velocity.toml>] [--json]",
                0,
                0,
            )
        },
        "plan" => Shape {
            flags: JSON,
            values: &["config", "store"],
            ..plain(
                "cargo-velocity plan [--config=<Velocity.toml>] [--store=<dir>] [--json]",
                0,
                0,
            )
        },
        "describe" => Shape {
            flags: JSON,
            values: &["config"],
            ..plain(
                "cargo-velocity describe [component <id>|transition <id>] [--config=<Velocity.toml>] [--json]",
                0,
                2,
            )
        },
        "dependencies" | "impact" => Shape {
            flags: JSON,
            values: &["config"],
            ..plain(
                "cargo-velocity <dependencies|impact> <node> [--config=<Velocity.toml>] [--json]",
                1,
                2,
            )
        },
        "check" | "checkpoint" => Shape {
            flags: JSON,
            values: &["reason", "objective", "store", "config"],
            may_be_empty: &["reason", "objective"],
            ..plain(
                "cargo-velocity check|checkpoint [--reason=<text>] [--store=<dir>] [--config=<Velocity.toml>] [--objective=<text>] [--json]",
                0,
                0,
            )
        },
        "new" => Shape {
            flags: JSON,
            values: &["dir", "velocity", "tag"],
            ..plain(
                "cargo-velocity new <name> [--dir=<parent>] [--velocity=<path or git URL> [--tag=<tag>]] [--json]",
                1,
                1,
            )
        },
        "add" => Shape {
            flags: JSON,
            values: &[
                "port",
                "transition",
                "capability",
                "policy",
                "approval",
                "limit",
                "dir",
            ],
            ..plain(
                "cargo-velocity add component <Name> --transition=<id> | transition <id>  --port=<id> --capability=<id> [--policy=<id>] [--approval=<role>] [--limit=<n>] [--dir=<project>] [--json]",
                2,
                2,
            )
        },
        "skill" => plain("cargo-velocity skill [project-dir]", 0, 1),
        "init" => plain("cargo-velocity init [Velocity.toml]", 0, 1),
        "diagnose" => Shape {
            flags: JSON,
            ..stored("cargo-velocity diagnose <store-dir> [--json]", 1, 1)
        },
        "recover" => Shape {
            flags: &["--json", "--apply"],
            values: &["from"],
            many: &["path"],
            ..stored(
                "cargo-velocity recover <store-dir> [--path=<file>] [--apply --from=<revision>] [--json]",
                1,
                1,
            )
        },
        "history" | "metrics" | "last-good" => Shape {
            flags: JSON,
            ..stored(
                "cargo-velocity history|metrics|last-good <store-dir> [--json]",
                1,
                1,
            )
        },
        "restore" => Shape {
            flags: &["--json", "--apply"],
            many: &["path"],
            ..stored(
                "cargo-velocity restore <store-dir> <revision> [--path=<file>] [--apply] [--json]",
                2,
                2,
            )
        },
        "inspect" => stored("cargo-velocity inspect <store-dir>", 1, 1),
        "bootstrap" => Shape {
            store: StoreUse::Creates,
            ..plain("cargo-velocity bootstrap <store-dir> <Velocity.toml>", 2, 2)
        },
        "affected" => stored(
            "cargo-velocity affected <store-dir> <changed-node> [Velocity.toml]",
            2,
            3,
        ),
        "test" => Shape {
            marker: Some((1, "--affected")),
            ..stored(
                "cargo-velocity test <store-dir> --affected <changed-node> [Velocity.toml]",
                3,
                4,
            )
        },
        "verify" => Shape {
            marker: Some((1, "--full")),
            ..stored(
                "cargo-velocity verify <store-dir> --full [Velocity.toml]",
                2,
                3,
            )
        },
        "show" => stored(
            "cargo-velocity show <store-dir> <test-id> [trace-name]",
            2,
            3,
        ),
        "approve" => Shape {
            marker: Some((2, "--by")),
            ..stored(
                "cargo-velocity approve <store-dir> <test-id> --by <approver> [trace-name...]",
                4,
                usize::MAX,
            )
        },
        "approvals" => Shape {
            flags: JSON,
            values: &["auto", "by", "retire"],
            ..stored(
                "cargo-velocity approvals <store-dir> [--json] | approvals <store-dir> --auto=on|off --by=<name> | approvals <store-dir> --retire=<test-id>[/<trace-name>] --by=<name>",
                1,
                1,
            )
        },
        "secure" => Shape {
            flags: &["--json", "--offline", "--strict"],
            values: &["config", "store", "only", "sarif"],
            ..plain(
                "cargo-velocity secure [--config=<Velocity.toml>] [--store=<dir>] [--only=<id,...>] [--offline] [--strict] [--sarif=<file>] [--json]",
                0,
                0,
            )
        },
        "findings" => Shape {
            flags: &["--json", "--all"],
            ..stored("cargo-velocity findings <store-dir> [--all] [--json]", 1, 1)
        },
        "waive" => Shape {
            flags: &["--revoke"],
            values: &["by", "reason", "until"],
            ..stored(
                "cargo-velocity waive <store-dir> <finding> --by=<name> --reason=<text> --until=<date|Nd|Nh> | waive <store-dir> <finding> --revoke --by=<name> [--reason=<text>]",
                2,
                2,
            )
        },
        "log" => stored("cargo-velocity log <store-dir> [ref]", 1, 2),
        "report" => Shape {
            flags: &["--json", "--stamp"],
            values: &["out", "config", "limit"],
            ..stored(
                "cargo-velocity report <store-dir> [--out=<file>] [--config=<Velocity.toml>] [--limit=<n>] [--stamp] [--json]",
                1,
                1,
            )
        },
        "diff" => Shape {
            flags: JSON,
            options_last: true,
            ..stored(
                "cargo-velocity diff <store-dir> <revision> <revision> [--json]",
                3,
                3,
            )
        },
        "rollback" => stored(
            "cargo-velocity rollback <store-dir> <ref> [~<n> | <object-id>]",
            2,
            3,
        ),
        _ => return None,
    })
}

/// Checks `args` against the command's shape. Reads and writes nothing.
pub fn validate(shape: &Shape, args: &[String]) -> Result<(), String> {
    let mut words = 0usize;
    let mut seen: Vec<&str> = Vec::new();
    let mut option_seen = false;
    for arg in args {
        if shape.marker == Some((words, arg.as_str())) {
            words += 1;
            continue;
        }
        if !arg.starts_with('-') {
            if arg.is_empty() {
                return Err("an argument is empty".into());
            }
            if shape.options_last && option_seen {
                return Err(format!("{arg} comes after an option; options come last"));
            }
            words += 1;
            continue;
        }
        if shape.store != StoreUse::None && words == 0 {
            return Err(format!(
                "the store directory comes first, and {arg} is an option. A directory whose \
                 name starts with - is written ./{arg}"
            ));
        }
        option_seen = true;
        if shape.flags.contains(&arg.as_str()) {
            if seen.contains(&arg.as_str()) {
                return Err(format!("{arg} is given twice"));
            }
            seen.push(arg);
            continue;
        }
        let named = arg
            .strip_prefix("--")
            .and_then(|option| option.split_once('='));
        let Some((name, value)) =
            named.filter(|(name, _)| shape.values.contains(name) || shape.many.contains(name))
        else {
            return Err(format!("unknown option {arg}"));
        };
        if value.is_empty() && !shape.may_be_empty.contains(&name) {
            return Err(format!("--{name}= needs a value"));
        }
        if shape.values.contains(&name) {
            if seen.contains(&name) {
                return Err(format!("--{name} is given twice"));
            }
            seen.push(name);
        }
    }
    if let Some((at, marker)) = shape.marker {
        let found = args
            .iter()
            .filter(|arg| !arg.starts_with('-') || arg.as_str() == marker)
            .nth(at);
        if found.map(String::as_str) != Some(marker) {
            return Err(format!("expected {marker} as argument {}", at + 1));
        }
    }
    let (min, max) = shape.words;
    if words < min {
        return Err("an argument is missing".into());
    }
    if words > max {
        return Err("too many arguments".into());
    }
    Ok(())
}

/// Whether `directory` holds a store. Looking does not create one.
pub fn is_store(directory: &Path) -> bool {
    directory.join("objects").is_dir() && directory.join("refs").is_dir()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(command: &str, args: &[&str]) -> Result<(), String> {
        let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
        validate(&shape(command).expect("a known command"), &args)
    }

    #[test]
    fn an_option_is_never_taken_for_the_store() {
        for command in [
            "metrics",
            "history",
            "last-good",
            "diagnose",
            "recover",
            "inspect",
            "log",
            "bootstrap",
            "affected",
            "show",
            "diff",
            "rollback",
            "restore",
            "test",
            "verify",
            "approve",
        ] {
            for first in ["--json", "--config=examples/app/Velocity.toml", "-x"] {
                assert!(
                    check(command, &[first, "a", "b", "c"]).is_err(),
                    "{command} {first}"
                );
            }
        }
    }

    #[test]
    fn the_documented_forms_are_accepted() {
        let accepted: &[(&str, &[&str])] = &[
            ("check", &[]),
            (
                "check",
                &["--json", "--config=a/Velocity.toml", "--reason="],
            ),
            ("checkpoint", &["--objective=first", "--store=s"]),
            ("plan", &["--store=s", "--json"]),
            ("explore", &["--depth=4"]),
            ("describe", &[]),
            ("describe", &["transition", "stream.run.v1", "--json"]),
            ("impact", &["component:Runner", "--json"]),
            ("new", &["app", "--dir=parent"]),
            (
                "add",
                &[
                    "component",
                    "Mailer",
                    "--port=mail",
                    "--capability=mail.send",
                ],
            ),
            ("init", &[]),
            ("skill", &["project"]),
            ("history", &["store", "--json"]),
            (
                "restore",
                &["store", "current~1", "--path=a", "--path=b", "--apply"],
            ),
            ("recover", &["store", "--apply", "--from=abc", "--json"]),
            ("inspect", &["store"]),
            ("bootstrap", &["store", "Velocity.toml"]),
            ("affected", &["store", "component:A"]),
            (
                "test",
                &["store", "--affected", "component:A", "Velocity.toml"],
            ),
            ("verify", &["store", "--full"]),
            ("show", &["store", "test", "trace"]),
            (
                "approve",
                &["store", "test", "--by", "someone", "one", "two"],
            ),
            ("log", &["store", "composition/current"]),
            (
                "report",
                &[
                    "store",
                    "--out=r.html",
                    "--limit=5",
                    "--stamp",
                    "--config=V.toml",
                ],
            ),
            ("report", &["store", "--json"]),
            ("diff", &["store", "a", "b~1", "--json"]),
            ("rollback", &["store", "composition/current", "~2"]),
        ];
        for (command, args) in accepted {
            assert_eq!(check(command, args), Ok(()), "{command} {args:?}");
        }
    }

    #[test]
    fn a_wrong_count_an_unknown_option_and_a_repeat_are_refused() {
        let refused: &[(&str, &[&str])] = &[
            ("check", &["extra"]),
            ("check", &["--stroe=s"]),
            ("check", &["--store="]),
            ("check", &["--store=a", "--store=b"]),
            ("check", &["--json", "--json"]),
            ("plan", &["--config"]),
            ("init", &["--json"]),
            ("init", &["a", "b"]),
            ("skill", &["--dir=x"]),
            ("new", &[]),
            ("new", &["app", "--unknown=1"]),
            ("add", &["component"]),
            ("history", &[]),
            ("history", &["store", "extra"]),
            ("history", &["store", "--apply"]),
            ("restore", &["store"]),
            ("inspect", &["store", "--json"]),
            ("bootstrap", &["store"]),
            ("test", &["store", "component:A"]),
            ("test", &["store", "--full", "component:A"]),
            ("verify", &["store"]),
            ("approve", &["store", "test", "someone"]),
            ("approve", &["store", "test", "--by"]),
            ("diff", &["store", "a"]),
            ("diff", &["store", "--json", "a", "b"]),
            ("log", &["store", "ref", "extra"]),
            ("impact", &[]),
            ("explore", &["--depth="]),
            ("invariants", &["--depth=2"]),
        ];
        for (command, args) in refused {
            assert!(check(command, args).is_err(), "{command} {args:?}");
        }
    }

    #[test]
    fn listing_approvals_names_a_store_first_and_takes_only_json() {
        assert_eq!(check("approvals", &["store"]), Ok(()));
        assert_eq!(check("approvals", &["store", "--json"]), Ok(()));
        assert_eq!(
            check("approvals", &["store", "--auto=on", "--by=someone"]),
            Ok(())
        );
        assert_eq!(
            check(
                "approvals",
                &["store", "--retire=mail/send", "--by=someone"]
            ),
            Ok(())
        );
        assert!(check("approvals", &["store", "--retire=", "--by=someone"]).is_err());
        assert!(check("approvals", &["--retire=mail", "store"]).is_err());
        for refused in [
            &[][..],
            &["--json"],
            &["--json", "store"],
            &["store", "extra"],
            &["store", "--mode=auto"],
            &["store", "--auto="],
            &["store", "--auto=on", "--by="],
            &["store", "--auto=on", "--auto=off", "--by=someone"],
        ] {
            assert!(check("approvals", refused).is_err(), "{refused:?}");
        }
        // The check takes no option that could stand in for `[approval]` in the file.
        for option in ["--approval=auto", "--mode=auto", "--auto", "--approve"] {
            assert!(check("check", &[option]).is_err(), "{option}");
        }
    }

    #[test]
    fn a_command_nobody_defined_has_no_shape() {
        assert!(shape("--json").is_none());
        assert!(shape("metrcs").is_none());
    }

    #[test]
    fn the_gate_s_commands_take_their_documented_forms_and_no_other() {
        let accepted: &[(&str, &[&str])] = &[
            ("secure", &[]),
            (
                "secure",
                &[
                    "--json",
                    "--config=a/Velocity.toml",
                    "--store=s",
                    "--only=advisories,sbom",
                    "--offline",
                    "--strict",
                    "--sarif=out.sarif",
                ],
            ),
            ("findings", &["store"]),
            ("findings", &["store", "--all", "--json"]),
            (
                "waive",
                &[
                    "store",
                    "f3a91c0d52e87b14",
                    "--by=curtis",
                    "--reason=replay only",
                    "--until=30d",
                ],
            ),
            (
                "waive",
                &["store", "f3a91c0d52e87b14", "--revoke", "--by=curtis"],
            ),
        ];
        for (command, args) in accepted {
            assert_eq!(check(command, args), Ok(()), "{command} {args:?}");
        }
        let refused: &[(&str, &[&str])] = &[
            ("secure", &["store"]),
            ("secure", &["--waive=all"]),
            ("secure", &["--fail-on=low"]),
            ("secure", &["--only="]),
            ("secure", &["--strict", "--strict"]),
            ("findings", &[]),
            ("findings", &["--json", "store"]),
            ("findings", &["store", "--strict"]),
            ("waive", &["store"]),
            ("waive", &["store", "id", "extra"]),
            ("waive", &["--by=curtis", "store", "id"]),
            ("waive", &["store", "id", "--by=a", "--by=b"]),
            ("waive", &["store", "id", "--reason="]),
            ("waive", &["store", "id", "--force"]),
        ];
        for (command, args) in refused {
            assert!(check(command, args).is_err(), "{command} {args:?}");
        }
        // The gate may make its store; the other two read one that is there.
        assert!(shape("secure").unwrap().store == StoreUse::None);
        assert!(shape("findings").unwrap().store == StoreUse::Existing);
        assert!(shape("waive").unwrap().store == StoreUse::Existing);
    }
}
