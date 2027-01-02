//! `[[outside]]` against what a person accepted.
//!
//! A place declared under `[[outside]]` in `Velocity.toml` may reach the outside world with no
//! port, and the check no longer fails for it. The file is one anybody can edit, so a
//! declaration alone settles nothing: what counts is the list a person accepted at a terminal
//! with `bootstrap`, which is kept in the store under [`ACCEPTED_REF`] beside the accepted
//! composition. A check compares the file with that list and reports every difference, on
//! every check, until a person accepts again. Until a person has accepted anything the check
//! follows the file and says so, as it does for a composition.
// file-kw: allowlist exception exempt side effect io accepted

use crate::VelocityConfig;
use velocity_store::{Object, ObjectId, ObjectKind, Store};

/// The `[[outside]]` declarations a person accepted at a terminal.
pub const ACCEPTED_REF: &str = "outside/accepted";

/// What the stored object says it is, so that it is not taken for another manifest.
const KIND: &str = "outside";

/// One declaration, as the file writes it: what it is about, and the reason.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Place {
    pub path: String,
    pub reason: String,
}

/// A list of entries in `Velocity.toml` that counts for what a person accepted: where the
/// accepted one is kept, and how the stored object names itself and what each entry is about.
pub struct List {
    pub reference: &'static str,
    pub kind: &'static str,
    pub subject: &'static str,
}

const OUTSIDE: List = List {
    reference: ACCEPTED_REF,
    kind: KIND,
    subject: "path",
};

impl List {
    /// The entries a person accepted for this store, or nothing when nobody has yet.
    pub fn accepted(&self, store: &Store) -> Result<Option<Vec<Place>>, String> {
        let Some(id) = store.read_ref(self.reference).map_err(text)? else {
            return Ok(None);
        };
        let object = store.get(&id).map_err(text)?;
        let held: serde_json::Value = serde_json::from_slice(&object.payload).map_err(text)?;
        let other = || format!("{} does not hold {} entries", self.reference, self.kind);
        if object.kind != ObjectKind::Manifest || held["kind"] != self.kind {
            return Err(other());
        }
        let entry = |entry: &serde_json::Value| {
            Some(Place {
                path: entry[self.subject].as_str()?.to_owned(),
                reason: entry["reason"].as_str()?.to_owned(),
            })
        };
        held[self.kind]
            .as_array()
            .and_then(|entries| entries.iter().map(entry).collect())
            .map(Some)
            .ok_or_else(other)
    }

    /// Records the entries as accepted. Only `bootstrap` calls this, and only for a person at
    /// a terminal.
    pub fn accept(&self, store: &Store, places: &[Place]) -> Result<ObjectId, String> {
        let entries: Vec<serde_json::Value> = places
            .iter()
            .map(|place| serde_json::json!({ self.subject: place.path, "reason": place.reason }))
            .collect();
        let held = serde_json::json!({ "kind": self.kind, self.kind: entries });
        let id = store
            .put(&Object {
                kind: ObjectKind::Manifest,
                payload: serde_json::to_vec(&held).map_err(text)?,
            })
            .map_err(text)?;
        let before = store.read_ref(self.reference).map_err(text)?;
        if before.as_ref() != Some(&id) {
            store
                .compare_and_swap_ref(self.reference, before.as_ref(), &id)
                .map_err(text)?;
        }
        Ok(id)
    }
}

/// What the file declares, in path order.
pub fn declared(config: &VelocityConfig) -> Vec<Place> {
    let mut places: Vec<Place> = config
        .outside
        .iter()
        .map(|outside| Place {
            path: outside.path.clone(),
            reason: outside.reason.trim().to_owned(),
        })
        .collect();
    places.sort();
    places.dedup();
    places
}

/// What a person accepted for this store, or nothing when nobody has yet.
pub fn accepted(store: &Store) -> Result<Option<Vec<Place>>, String> {
    OUTSIDE.accepted(store)
}

/// Records the declarations as accepted. Only `bootstrap` calls this, and only for a person at
/// a terminal.
pub fn accept(store: &Store, places: &[Place]) -> Result<ObjectId, String> {
    OUTSIDE.accept(store, places)
}

/// How the declarations differ from the accepted ones, one line for each place: `added`,
/// `removed`, or `changed` when only the reason differs.
pub fn change(accepted: &[Place], declared: &[Place]) -> Vec<String> {
    let reason = |places: &[Place], path: &str| {
        places
            .iter()
            .find(|place| place.path == path)
            .map(|place| place.reason.clone())
    };
    let mut lines = Vec::new();
    for place in declared {
        match reason(accepted, &place.path) {
            None => lines.push(format!("added {}: {}", place.path, place.reason)),
            Some(was) if was != place.reason => lines.push(format!(
                "changed {}: the reason was {was:?} and is {:?}",
                place.path, place.reason
            )),
            Some(_) => {}
        }
    }
    for place in accepted {
        if reason(declared, &place.path).is_none() {
            lines.push(format!("removed {}: {}", place.path, place.reason));
        }
    }
    lines
}

/// The step a check puts first when the file is not what a person accepted.
pub fn changed_step(lines: &[String], store_dir: &str, config_path: &str) -> String {
    format!(
        "[[outside]] in Velocity.toml is not what a person accepted ({}). Which code may reach the outside world with no port is a person's decision: if you changed it, put it back, put the effect behind a port called from a transition, and tell the person. Nothing an agent runs clears this; a person accepts the change at a terminal with `cargo velocity bootstrap {store_dir} {config_path}`",
        lines.join("; ")
    )
}

/// The step a check adds while the file declares places and no person has accepted any.
pub fn unaccepted_step(places: &[Place], store_dir: &str, config_path: &str) -> String {
    let paths: Vec<&str> = places.iter().map(|place| place.path.as_str()).collect();
    format!(
        "[[outside]] in Velocity.toml declares {} and no person has accepted that yet, so this check follows the file. Do not add a declaration yourself: name each to the person, who accepts them at a terminal with `cargo velocity bootstrap {store_dir} {config_path}`. After that every change to them is reported",
        paths.join(", ")
    )
}

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(path: &str, reason: &str) -> Place {
        Place {
            path: path.into(),
            reason: reason.into(),
        }
    }

    #[test]
    fn what_a_person_accepted_is_kept_and_every_difference_from_it_is_named() {
        let root = tempfile::tempdir().expect("directory");
        let store = Store::open(root.path().join("store")).expect("store");
        assert_eq!(accepted(&store), Ok(None));

        let config = |declarations: &str| {
            let path = root.path().join("Velocity.toml");
            std::fs::write(&path, declarations).expect("config");
            crate::load_config(path.to_str().expect("path"))
        };
        let host = "[[outside]]\npath = \"src/host.rs\"\nreason = \"draws on the terminal\"\n";
        let first = declared(&config(host));
        assert_eq!(first, [place("src/host.rs", "draws on the terminal")]);
        accept(&store, &first).expect("accept");
        // Accepting the same again is not a new value of the ref.
        accept(&store, &first).expect("accept again");
        assert_eq!(store.history(ACCEPTED_REF).expect("history").len(), 1);
        let held = accepted(&store).expect("read").expect("accepted");
        assert!(change(&held, &first).is_empty());

        // The order of the file is not a difference; a new place, a new reason and a missing
        // place each are.
        let now = declared(&config(&format!(
            "[[outside]]\npath = \"src/main.rs\"\nreason = \"it is fine\"\n{}",
            host.replace("draws on the terminal", "hosts")
        )));
        assert_eq!(
            change(&held, &now),
            [
                "changed src/host.rs: the reason was \"draws on the terminal\" and is \"hosts\"",
                "added src/main.rs: it is fine",
            ]
        );
        assert_eq!(
            change(&held, &[]),
            ["removed src/host.rs: draws on the terminal"]
        );
        let step = changed_step(&change(&held, &now), "store", "Velocity.toml");
        assert!(
            step.contains("added src/main.rs")
                && step.contains("a person's decision")
                && step.contains("cargo velocity bootstrap store Velocity.toml"),
            "{step}"
        );
    }
}
