//! Reading and moving the store's history: `log`, `diff` and `rollback`.
//!
//! Every move of a ref is kept by the store. Anyone may read it. Moving a ref back is a
//! person's decision, like approving a trace, and the monitor's own chain is never moved back.
// file-kw: log diff rollback undo revert previous version

use crate::{ACCEPTED_REF, CURRENT_REF, needs, trace_text};
use serde_json::Value;
use velocity_store::{ObjectId, ObjectKind, Store};

/// The monitor's evidence chain and what it is bound to. These only move forward.
const MONITOR_REFS: [&str; 4] = [
    "monitor-head",
    "state-head",
    "idempotency-head",
    "active-policy",
];

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

/// One value a ref has held, and when it was given it, if that was recorded.
struct Held {
    id: ObjectId,
    at: Option<u64>,
}

/// Every value `name` has held, oldest first, ending with its current one.
fn held(store: &Store, name: &str) -> Result<Vec<Held>, String> {
    let history = store.history(name).map_err(text)?;
    let mut values = Vec::new();
    // History that begins part way: the value from before it was kept.
    if let Some(before) = history.first().and_then(|change| change.previous.clone()) {
        values.push(Held {
            id: before,
            at: None,
        });
    }
    values.extend(history.into_iter().map(|change| Held {
        id: change.next,
        at: Some(change.at),
    }));
    let current = store.read_ref(name).map_err(text)?;
    match (current, values.last()) {
        (None, _) => Err(format!("the store has no ref named {name}")),
        (Some(current), Some(last)) if last.id == current => Ok(values),
        // Moved before history was kept, or by something that did not record it.
        (Some(current), _) => {
            values.push(Held {
                id: current,
                at: None,
            });
            Ok(values)
        }
    }
}

/// A revision is a whole object id, a ref name, or `<ref>~<n>` for `n` moves back.
pub(crate) fn resolve(store: &Store, revision: &str) -> Result<ObjectId, String> {
    if let Ok(id) = ObjectId::from_hex(revision) {
        return Ok(id);
    }
    let (name, back) = match revision.rsplit_once('~') {
        Some((name, back)) => (
            name,
            back.parse::<usize>()
                .map_err(|_| format!("{revision}: expected a number after `~`"))?,
        ),
        None => (revision, 0),
    };
    let values = held(store, name)?;
    values
        .len()
        .checked_sub(back + 1)
        .map(|index| values[index].id.clone())
        .ok_or_else(|| {
            format!(
                "{name} has only {} earlier value(s) on record",
                values.len() - 1
            )
        })
}

/// An object as JSON to read or compare, with the traces it names put in place of their ids so
/// that a difference shows the behavior that changed.
fn expanded(store: &Store, id: &ObjectId) -> Result<(ObjectKind, Value), String> {
    let object = store.get(id).map_err(text)?;
    let Ok(mut value) = serde_json::from_slice::<Value>(&object.payload) else {
        return Ok((
            object.kind,
            serde_json::json!({ "bytes": object.payload.len() }),
        ));
    };
    let trace = |id: &Value| -> Option<Value> {
        let id = ObjectId::from_hex(id.as_str()?).ok()?;
        let payload = store.get(&id).ok()?.payload;
        Some(Value::String(trace_text(
            &serde_json::from_slice(&payload).ok()?,
        )))
    };
    match object.kind {
        ObjectKind::Trace => value = serde_json::json!({ "trace": trace_text(&value) }),
        ObjectKind::TraceApproval => {
            if let Some(shown) = trace(&value["trace"]) {
                value["trace"] = shown;
            }
        }
        ObjectKind::Checkpoint => {
            if let Some(tests) = value["traces"].as_object_mut() {
                for test in tests.values_mut() {
                    if let Some(traces) = test.as_object_mut() {
                        for id in traces.values_mut() {
                            if let Some(shown) = trace(id) {
                                *id = shown;
                            }
                        }
                    }
                }
            }
        }
        ObjectKind::VerificationResult => {
            if let Some(traces) = value["traces"].as_object_mut() {
                for held in traces.values_mut() {
                    if let Some(shown) = trace(held) {
                        *held = shown;
                    }
                }
            }
        }
        _ => {}
    }
    Ok((object.kind, value))
}

/// What an object is, in a few words.
fn summary(store: &Store, id: &ObjectId) -> String {
    let Ok((kind, value)) = expanded(store, id) else {
        return "missing from the store".into();
    };
    let count = |field: &str| value[field].as_array().map_or(0, Vec::len);
    match kind {
        ObjectKind::Composition => format!(
            "composition {}: {} components, {} bindings",
            value["id"].as_str().unwrap_or("?"),
            count("components"),
            count("bindings")
        ),
        ObjectKind::VerificationResult => format!(
            "result: {}, {} traces",
            if value["passed"] == true {
                "passed"
            } else {
                "failed"
            },
            value["traces"].as_object().map_or(0, |traces| traces.len())
        ),
        ObjectKind::TraceApproval if value["auto"].is_boolean() => format!(
            "automatic approval turned {} by {}",
            if value["auto"] == true { "on" } else { "off" },
            value["by"].as_str().unwrap_or("?")
        ),
        ObjectKind::TraceApproval if value["retired"] == true => format!(
            "baseline retired by {}",
            value["approver"].as_str().unwrap_or("?")
        ),
        ObjectKind::TraceApproval if value["automatic"] == true => format!(
            "approved automatically from check {}",
            value["check"].as_str().unwrap_or("?")
        ),
        ObjectKind::TraceApproval => {
            format!("approved by {}", value["approver"].as_str().unwrap_or("?"))
        }
        ObjectKind::Manifest if value["kind"] == "outside" => {
            format!("outside declarations: {} places", count("outside"))
        }
        ObjectKind::Manifest if value["kind"] == "effect_free" => {
            format!("crates free of effects: {}", count("effect_free"))
        }
        ObjectKind::Manifest if value["kind"] == "rules" => {
            format!("accepted rules: {}", count("rules"))
        }
        other => format!("{other:?}"),
    }
}

/// Seconds since the Unix epoch as `2026-12-28 14:03:11Z`.
fn timestamp(seconds: u64) -> String {
    let (days, rest) = (seconds / 86_400, seconds % 86_400);
    // Civil date from a day count, after Howard Hinnant's `civil_from_days`.
    let shifted = days + 719_468;
    let (era, day_of_era) = (shifted / 146_097, shifted % 146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + u64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}Z",
        rest / 3_600,
        rest % 3_600 / 60,
        rest % 60
    )
}

pub(crate) fn when(at: Option<u64>) -> String {
    at.map_or_else(|| "before history was kept".into(), timestamp)
}

/// Every ref with what it holds, or one ref's values with the newest first. `~n` is how a
/// value is named to `diff` and `rollback`.
pub fn log(store: &Store, name: Option<&str>) -> Result<Vec<String>, String> {
    let Some(name) = name else {
        return store
            .refs()
            .map_err(text)?
            .into_iter()
            .map(|(name, id)| {
                let values = held(store, &name)?;
                Ok(format!(
                    "{name}  {}  ({} earlier, last moved {})",
                    summary(store, &id),
                    values.len() - 1,
                    when(values.last().and_then(|value| value.at))
                ))
            })
            .collect();
    };
    Ok(held(store, name)?
        .iter()
        .rev()
        .enumerate()
        .map(|(back, value)| {
            format!(
                "{name}~{back}  {}  {}  {}",
                when(value.at),
                value.id.as_str(),
                summary(store, &value.id)
            )
        })
        .collect())
}

/// What changed from one revision to another, one line per difference.
pub fn diff(store: &Store, from: &str, to: &str) -> Result<Vec<String>, String> {
    let (old, new) = (resolve(store, from)?, resolve(store, to)?);
    if old == new {
        return Ok(Vec::new());
    }
    let ((old_kind, old), (new_kind, new)) = (expanded(store, &old)?, expanded(store, &new)?);
    if old_kind != new_kind {
        return Err(format!(
            "{from} is a {old_kind:?} and {to} is a {new_kind:?}; there is nothing to compare"
        ));
    }
    Ok(needs::difference(&old, &new))
}

/// Points `name` back at a value it held before: one move back, `~n`, or that value's id. The
/// move is recorded like any other, so it can itself be undone.
pub fn rollback(store: &Store, name: &str, target: Option<&str>) -> Result<Vec<String>, String> {
    if name == crate::checkpoint::HEAD || MONITOR_REFS.contains(&name) {
        return Err(format!(
            "{name} is part of the evidence chain, which only moves forward"
        ));
    }
    let values = held(store, name)?;
    let current = values.last().expect("a ref has a value").id.clone();
    let target = match target {
        None => resolve(store, &format!("{name}~1"))?,
        Some(back) if back.starts_with('~') => resolve(store, &format!("{name}{back}"))?,
        Some(id) => ObjectId::from_hex(id).map_err(text)?,
    };
    if values.iter().all(|value| value.id != target) {
        return Err(format!("{name} has never held {}", target.as_str()));
    }
    if target == current {
        return Err(format!("{name} already holds {}", target.as_str()));
    }
    // The accepted composition is a baseline only while it is also the selected one, so the
    // two move together.
    let mut names = vec![name];
    let accepted = store.read_ref(ACCEPTED_REF).map_err(text)?;
    if accepted.is_some() {
        match name {
            ACCEPTED_REF => names.push(CURRENT_REF),
            CURRENT_REF => names.push(ACCEPTED_REF),
            _ => {}
        }
    }
    let mut moved = Vec::new();
    for name in names {
        let from = store.read_ref(name).map_err(text)?;
        if from.as_ref() == Some(&target) {
            continue;
        }
        store
            .compare_and_swap_ref(name, from.as_ref(), &target)
            .map_err(text)?;
        moved.push(format!(
            "{name}: {} -> {}  ({})",
            from.as_ref().map_or("nothing", ObjectId::as_str),
            target.as_str(),
            summary(store, &target)
        ));
    }
    Ok(moved)
}

#[cfg(test)]
mod tests {
    use super::*;
    use velocity_store::Object;

    fn store(name: &str) -> (std::path::PathBuf, Store) {
        let root =
            std::env::temp_dir().join(format!("velocity-history-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let store = Store::open(&root).expect("open");
        (root, store)
    }

    fn put(store: &Store, kind: ObjectKind, value: &Value) -> ObjectId {
        store
            .put(&Object {
                kind,
                payload: serde_json::to_vec(value).expect("json"),
            })
            .expect("put")
    }

    fn composition(store: &Store, bindings: &[&str]) -> ObjectId {
        put(
            store,
            ObjectKind::Composition,
            &serde_json::json!({ "id": "app", "components": ["Mailer"], "bindings": bindings }),
        )
    }

    fn set(store: &Store, name: &str, id: &ObjectId) {
        let from = store.read_ref(name).expect("read");
        store
            .compare_and_swap_ref(name, from.as_ref(), id)
            .expect("move");
    }

    #[test]
    fn a_date_is_written_from_seconds() {
        assert_eq!(timestamp(0), "1970-01-01 00:00:00Z");
        assert_eq!(timestamp(951_782_400), "2000-02-29 00:00:00Z");
        assert_eq!(timestamp(1_798_466_591), "2026-12-28 14:03:11Z");
    }

    #[test]
    fn a_ref_is_listed_newest_first_and_revisions_name_its_values() {
        let (root, store) = store("log");
        let (first, second) = (
            composition(&store, &["Fake"]),
            composition(&store, &["Smtp"]),
        );
        set(&store, CURRENT_REF, &first);
        set(&store, CURRENT_REF, &second);
        let lines = log(&store, Some(CURRENT_REF)).expect("log");
        assert_eq!(lines.len(), 2);
        assert!(
            lines[0].starts_with("composition/current~0 ") && lines[0].contains(second.as_str())
        );
        assert!(lines[1].contains(first.as_str()) && lines[1].contains("1 components, 1 bindings"));
        assert_eq!(resolve(&store, "composition/current").expect("now"), second);
        assert_eq!(
            resolve(&store, "composition/current~1").expect("back"),
            first
        );
        assert_eq!(resolve(&store, first.as_str()).expect("id"), first);
        assert!(resolve(&store, "composition/current~2").is_err());
        assert!(resolve(&store, "no/such").is_err());
        let all = log(&store, None).expect("all refs");
        assert_eq!(all.len(), 1);
        assert!(all[0].contains("1 earlier"), "{}", all[0]);
        std::fs::remove_dir_all(root).expect("remove");
    }

    #[test]
    fn a_diff_shows_the_behavior_an_approval_changed() {
        let (root, store) = store("diff");
        let trace = |outline: &str| {
            put(
                &store,
                ObjectKind::Trace,
                &serde_json::json!({ "kind": "monitor", "outline": outline }),
            )
        };
        let approval = |trace: &ObjectId| {
            put(
                &store,
                ObjectKind::TraceApproval,
                &serde_json::json!({ "approver": "ada", "trace": trace.as_str() }),
            )
        };
        let before = approval(&trace("#1 mail.send.v1 -> denied: Approval\n"));
        let after = approval(&trace("#1 mail.send.v1 -> applied\n"));
        set(&store, "approved-trace/mail/send", &before);
        set(&store, "approved-trace/mail/send", &after);
        let lines = diff(
            &store,
            "approved-trace/mail/send~1",
            "approved-trace/mail/send",
        )
        .expect("diff");
        assert_eq!(
            lines,
            [
                "trace:",
                "  - #1 mail.send.v1 -> denied: Approval",
                "  + #1 mail.send.v1 -> applied"
            ]
        );
        assert!(
            diff(&store, before.as_str(), before.as_str())
                .expect("same")
                .is_empty()
        );
        let other = composition(&store, &[]);
        assert!(diff(&store, before.as_str(), other.as_str()).is_err());
        std::fs::remove_dir_all(root).expect("remove");
    }

    #[test]
    fn a_changed_value_is_shown_under_the_call_it_belongs_to() {
        let old = "#1 a.v1 -> applied\n    in  1\n    out 2\n#2 b.v1 -> applied\n    in  3\n    out 4\n#3 c.v1 -> applied\n    in  5\n";
        let new = "#1 a.v1 -> applied\n    in  1\n    out 2\n#2 b.v1 -> applied\n    in  3\n    out 9\n#3 c.v1 -> denied: Budget\n    in  5\n";
        assert_eq!(
            crate::diff_lines(old, new),
            [
                "  @ #2 b.v1 -> applied",
                "  - out 4",
                "  - #3 c.v1 -> applied",
                "  @ #2 b.v1 -> applied",
                "  + out 9",
                "  + #3 c.v1 -> denied: Budget"
            ]
        );
    }

    #[test]
    fn a_check_command_passes_fails_or_cannot_start_and_says_which() {
        let config = crate::VelocityConfig::parse(
            "[[checks]]\nid = \"fine\"\ncommand = [\"sh\", \"-c\", \"exit 0\"]\n\n[[checks]]\nid = \"lint\"\ncommand = [\"sh\", \"-c\", \"echo unused variable; exit 3\"]\n\n[[checks]]\nid = \"absent\"\ncommand = [\"velocity-no-such-program\"]\n",
        )
        .expect("config");
        let reports = crate::run_checks(&config, false, true);
        let seen: Vec<(&str, &str, bool)> = reports
            .iter()
            .map(|check| (check.id.as_str(), check.status, check.ok))
            .collect();
        assert_eq!(
            seen,
            [
                ("fine", "passed", true),
                ("lint", "failed", false),
                ("absent", "failed", false)
            ]
        );
        assert_eq!(reports[0].output, None);
        assert_eq!(reports[1].output.as_deref(), Some("unused variable"));
        assert!(
            reports[2]
                .output
                .as_deref()
                .is_some_and(|output| output.contains("could not be started"))
        );
    }

    #[test]
    fn a_check_names_its_packages_like_a_test_does() {
        let command = |words: &[&str]| words.iter().map(|w| w.to_string()).collect::<Vec<_>>();
        assert_eq!(
            crate::command_packages(
                None,
                &command(&["cargo", "clippy", "-p", "app", "--", "-D", "-p"])
            ),
            ["app"]
        );
        assert_eq!(
            crate::command_packages(Some(&"named".to_owned()), &command(&["sh", "lint.sh"])),
            ["named"]
        );
        assert!(crate::command_packages(None, &command(&["sh", "lint.sh"])).is_empty());
    }

    #[test]
    fn direct_effects_are_split_into_declared_and_not() {
        let root = tempfile::tempdir().expect("directory");
        let root = root.path();
        std::fs::create_dir_all(root.join("src")).expect("src");
        std::fs::create_dir_all(root.join("tests")).expect("tests");
        std::fs::write(root.join("Cargo.toml"), "[package]\nname = \"app\"\n").expect("manifest");
        let effect = "pub fn go() { let _ = std::fs::read(\"a\"); }\n";
        for file in ["src/host.rs", "src/desk.rs", "tests/it.rs", "build.rs"] {
            std::fs::write(root.join(file), effect).expect("source");
        }
        // An exemption stands in a declared file and nowhere else; one for a whole crate never.
        let exempt = "#[allow(clippy::disallowed_methods)]\nfn quiet() {}\n";
        for file in ["src/host.rs", "src/desk.rs"] {
            std::fs::write(root.join(file), format!("{effect}{exempt}")).expect("source");
        }
        std::fs::write(
            root.join("src/main.rs"),
            "#![allow(clippy::disallowed_types)]\nfn main() {}\n",
        )
        .expect("root");
        std::fs::write(
            root.join("Velocity.toml"),
            "[[outside]]\npath = \"src/host.rs\"\nreason = \"draws on the terminal\"\n\n[[outside]]\npath = \"src/gone.rs\"\nreason = \"was removed\"\n",
        )
        .expect("config");
        let config = crate::load_config(root.join("Velocity.toml").to_str().expect("path"));

        let found = crate::effects_in("app", root).expect("scan");
        let (undeclared, exemptions, declared) =
            crate::declared_outside(&config, found).expect("split");
        assert_eq!(undeclared, ["app/src/desk.rs:1 std::fs::read"]);
        assert_eq!(
            exemptions,
            [
                "app/src/desk.rs:2 #[allow(clippy::disallowed_methods)]",
                "app/src/main.rs:1 #![allow(clippy::disallowed_types)]"
            ]
        );
        let declared: Vec<(&str, usize)> = declared
            .iter()
            .map(|place| (place.path.as_str(), place.uses))
            .collect();
        assert_eq!(declared, [("src/host.rs", 2), ("src/gone.rs", 0)]);

        // A rule that was there at the last check and is gone is named once.
        let store = root.join("store");
        std::fs::create_dir_all(&store).expect("store");
        let store = store.to_str().expect("path");
        let listed = "disallowed-methods = [\n  \"std::fs::read\",\n  \"std::fs::write\",\n]\n";
        std::fs::write(root.join("clippy.toml"), listed).expect("lists");
        assert!(crate::rules_loosened(&config, store).is_empty());
        std::fs::write(
            root.join("clippy.toml"),
            listed.replace("  \"std::fs::write\",\n", ""),
        )
        .expect("lists");
        let gone = crate::rules_loosened(&config, store);
        assert_eq!(gone.len(), 1);
        assert!(
            gone[0].ends_with("clippy.toml: disallowed-methods std::fs::write"),
            "{gone:?}"
        );
        assert!(crate::rules_loosened(&config, store).is_empty());
    }

    #[test]
    fn uses_of_the_escape_hatch_outside_tests_are_found() {
        let root = std::env::temp_dir().join(format!("velocity-outside-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src")).expect("src");
        std::fs::create_dir_all(root.join("tests")).expect("tests");
        std::fs::write(root.join("Cargo.toml"), "[package]\nname = \"app\"\n").expect("manifest");
        std::fs::write(
            root.join("src/lib.rs"),
            "fn run() {\n    // velocity::outside_monitor(PORT, || ..) is explained here\n    velocity::outside_monitor(PORT, || port.call());\n}\n#[cfg(test)]\nmod tests {\n    fn t() { velocity::outside_monitor(PORT, || port.call()); }\n}\n",
        )
        .expect("lib");
        std::fs::write(
            root.join("tests/it.rs"),
            "fn t() { velocity::outside_monitor(PORT, || port.call()); }\n",
        )
        .expect("test");
        assert_eq!(
            crate::outside_monitor_uses("app", &root).expect("scan"),
            ["app/src/lib.rs:3"]
        );
        // Velocity's own packages define and document it.
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"velocity-core\"\n",
        )
        .expect("manifest");
        assert!(
            crate::outside_monitor_uses("core", &root)
                .expect("scan")
                .is_empty()
        );
        std::fs::remove_dir_all(root).expect("remove");
    }

    #[test]
    fn a_rollback_is_one_more_move_and_keeps_the_baseline_together() {
        let (root, store) = store("rollback");
        let (first, second) = (
            composition(&store, &["Fake"]),
            composition(&store, &["Smtp"]),
        );
        for id in [&first, &second] {
            set(&store, CURRENT_REF, id);
            set(&store, ACCEPTED_REF, id);
        }
        let moved = rollback(&store, ACCEPTED_REF, None).expect("rollback");
        assert_eq!(moved.len(), 2, "{moved:?}");
        assert_eq!(
            store.read_ref(ACCEPTED_REF).expect("read"),
            Some(first.clone())
        );
        assert_eq!(
            store.read_ref(CURRENT_REF).expect("read"),
            Some(first.clone())
        );
        // Nothing was erased: the value rolled back from is still on record, and reachable.
        assert_eq!(log(&store, Some(ACCEPTED_REF)).expect("log").len(), 3);
        rollback(&store, ACCEPTED_REF, Some(second.as_str())).expect("forward again");
        assert_eq!(
            store.read_ref(CURRENT_REF).expect("read"),
            Some(second.clone())
        );

        assert!(rollback(&store, ACCEPTED_REF, Some(second.as_str())).is_err());
        let stranger = composition(&store, &["Other"]);
        assert!(rollback(&store, ACCEPTED_REF, Some(stranger.as_str())).is_err());
        assert!(rollback(&store, "monitor-head", None).is_err());
        std::fs::remove_dir_all(root).expect("remove");
    }
}
