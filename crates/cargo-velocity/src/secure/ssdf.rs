//! The SSDF practice table, as data.
//!
//! Version 1.1 of NIST SP 800-218 has 4 groups, 19 practices and 42 tasks. The table is a file
//! beside this one, so another version is another file and not a change to the code. What the
//! gate says about a practice is which of its tasks a scanner that ran gives evidence for. It
//! never says a practice is met: most of the framework is about people and process, which no
//! tool shows.
// file-kw: compliance nist standard controls practices
use serde::Deserialize;
use std::collections::BTreeSet;
use velocity_core::security::Practice;

/// The version the gate reports against unless `[secure] ssdf` names another it knows.
pub const DEFAULT: &str = "1.1";

/// What the gate itself is evidence for, whichever scanners ran: its runs are stored
/// (PO.3.3), its threshold and scanner list are the criteria (PO.4.1), the stored runs and
/// waivers are the record (PO.4.2), every finding has an identity and a state (PW.7.2), and a
/// waiver is a recorded response with an owner and an end (RV.2.2).
pub const GATE: (&str, [&str; 5]) = ("gate", ["PO.3.3", "PO.4.1", "PO.4.2", "PW.7.2", "RV.2.2"]);

#[derive(Debug, Deserialize)]
pub struct Table {
    pub version: String,
    pub practices: Vec<Row>,
}

#[derive(Debug, Deserialize)]
pub struct Row {
    pub id: String,
    pub title: String,
    pub tasks: Vec<String>,
}

/// The table of one version, or an error naming the versions there are.
pub fn table(version: &str) -> Result<Table, String> {
    let text = match version {
        "1.1" => include_str!("ssdf-1.1.json"),
        other => {
            return Err(format!(
                "[secure] ssdf = {other:?}: the only version this cargo-velocity carries is 1.1"
            ));
        }
    };
    serde_json::from_str(text).map_err(|error| format!("the SSDF table {version}: {error}"))
}

impl Table {
    pub fn knows(&self, task: &str) -> bool {
        self.practices
            .iter()
            .any(|practice| practice.tasks.iter().any(|known| known == task))
    }

    /// Every practice with what this run gives for it. `mapped` is each scanner with the tasks
    /// it is evidence for and whether it ran. A practice is `evidence` when a scanner mapped
    /// to it ran, `gap` when one is mapped and none ran, and `organisational` when nothing the
    /// gate has maps to it.
    pub fn practices(&self, mapped: &[(String, Vec<String>, bool)]) -> Vec<Practice> {
        self.practices
            .iter()
            .map(|row| {
                let mut covered = BTreeSet::new();
                let mut from = BTreeSet::new();
                let mut any = false;
                for (scanner, tasks, ran) in mapped {
                    for task in tasks.iter().filter(|task| row.tasks.contains(task)) {
                        any = true;
                        if *ran {
                            covered.insert(task.clone());
                            from.insert(scanner.clone());
                        }
                    }
                }
                let status = match (any, covered.is_empty()) {
                    (false, _) => "organisational",
                    (true, true) => "gap",
                    (true, false) => "evidence",
                };
                Practice {
                    id: row.id.clone(),
                    title: row.title.clone(),
                    not_covered: row
                        .tasks
                        .iter()
                        .filter(|task| !covered.contains(*task))
                        .cloned()
                        .collect(),
                    tasks: covered.into_iter().collect(),
                    status: status.to_owned(),
                    from: from.into_iter().collect(),
                }
            })
            .collect()
    }
}

/// How many practices and tasks a table has, by group.
#[cfg(test)]
fn shape(table: &Table) -> std::collections::BTreeMap<String, (usize, usize)> {
    let mut groups = std::collections::BTreeMap::<String, (usize, usize)>::new();
    for row in &table.practices {
        let group = row.id.split('.').next().unwrap_or_default().to_owned();
        let entry = groups.entry(group).or_default();
        entry.0 += 1;
        entry.1 += row.tasks.len();
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_1_1_has_19_practices_and_42_tasks_and_no_pw_3() {
        let table = table("1.1").expect("table");
        assert_eq!(table.version, "1.1");
        let shape = shape(&table);
        assert_eq!(shape["PO"], (5, 13));
        assert_eq!(shape["PS"], (3, 4));
        assert_eq!(shape["PW"], (8, 16));
        assert_eq!(shape["RV"], (3, 9));
        assert!(!table.practices.iter().any(|row| row.id == "PW.3"));
        assert!(table.knows("PW.4.4") && !table.knows("PW.4.3") && !table.knows("PW.3.1"));
        assert!(super::table("1.2").unwrap_err().contains("1.1"));
        // Everything the gate itself stands for is a task of the table.
        assert!(GATE.1.iter().all(|task| table.knows(task)));
    }

    #[test]
    fn a_practice_is_evidence_only_when_a_scanner_mapped_to_it_ran() {
        let table = table("1.1").expect("table");
        let mapped = [
            (
                "advisories".to_owned(),
                vec!["RV.1.1".to_owned(), "PW.4.4".to_owned()],
                true,
            ),
            ("binaries".to_owned(), vec!["PS.2.1".to_owned()], false),
        ];
        let practices = table.practices(&mapped);
        let of = |id: &str| practices.iter().find(|p| p.id == id).expect("practice");
        assert_eq!(of("RV.1").status, "evidence");
        assert_eq!(of("RV.1").tasks, ["RV.1.1"]);
        assert_eq!(of("RV.1").not_covered, ["RV.1.2", "RV.1.3"]);
        assert_eq!(of("RV.1").from, ["advisories"]);
        assert_eq!(of("PS.2").status, "gap");
        assert!(of("PS.2").tasks.is_empty() && of("PS.2").from.is_empty());
        assert_eq!(of("PO.5").status, "organisational");
        assert_eq!(practices.len(), 19);
    }
}
