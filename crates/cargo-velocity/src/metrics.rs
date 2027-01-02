//! How long the development loop takes, read from the feedback history. Every `check` records
//! what it cost; this module only reads those records back.
// file-kw: timing performance statistics telemetry loop cost
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// What one check cost. Stored in its feedback revision and never compared by any verdict.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct Metrics {
    /// When the check finished, in seconds since the Unix epoch.
    pub at: u64,
    /// The whole check, from start to the report.
    pub elapsed_ms: u64,
    pub ran: usize,
    pub reused: usize,
    pub failed: usize,
    /// How long each test command took. A reused test ran nothing and is not listed.
    pub tests_ms: BTreeMap<String, u64>,
    /// Where the time went, by phase. `tests_build` and `tests_run` split the test commands
    /// and are present only when the test harness reported its own time. What no phase
    /// covers is `elapsed_ms` less their sum. Absent from checks recorded before phases were.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub phases_ms: BTreeMap<String, u64>,
}

impl Metrics {
    /// Adds the time since `started` to a phase.
    pub fn phase(&mut self, name: &str, started: std::time::Instant) {
        *self.phases_ms.entry(name.to_owned()).or_default() += started.elapsed().as_millis() as u64;
    }

    /// Splits one test command's time into building and running, from what the test harness
    /// printed. Leaves both out when the output holds no harness time.
    pub fn split_tests(&mut self, command_ms: u64, output: &[u8]) {
        let Some(run) = harness_ms(&String::from_utf8_lossy(output)) else {
            return;
        };
        let run = run.min(command_ms);
        *self.phases_ms.entry("tests_run".into()).or_default() += run;
        *self.phases_ms.entry("tests_build".into()).or_default() += command_ms - run;
    }
}

/// The time libtest reports on its `test result:` lines, summed over every test binary.
fn harness_ms(output: &str) -> Option<u64> {
    let mut total = None;
    for line in output
        .lines()
        .filter(|line| line.starts_with("test result:"))
    {
        let seconds = line.rsplit_once("finished in ")?.1.strip_suffix('s')?;
        let ms = (seconds.parse::<f64>().ok()? * 1000.0).round() as u64;
        total = Some(total.unwrap_or(0) + ms);
    }
    total
}

/// One check as the summary needs it, oldest first.
pub struct Sample {
    pub revision: String,
    pub passed: bool,
    pub metrics: Option<Metrics>,
}

fn median(mut values: Vec<u64>) -> Option<u64> {
    values.sort_unstable();
    let middle = values.len() / 2;
    match values.len() {
        0 => None,
        n if n % 2 == 1 => Some(values[middle]),
        _ => Some((values[middle - 1] + values[middle]) / 2),
    }
}

/// The loop's numbers over a history given oldest first.
pub fn summary(samples: &[Sample]) -> Value {
    let measured: Vec<(&Sample, &Metrics)> = samples
        .iter()
        .filter_map(|sample| Some((sample, sample.metrics.as_ref()?)))
        .collect();
    let of = |ran: bool| {
        measured
            .iter()
            .filter(|(_, m)| (m.ran > 0) == ran)
            .map(|(_, m)| m.elapsed_ms)
            .collect::<Vec<_>>()
    };
    let (ran, reused) = measured.iter().fold((0, 0), |(ran, reused), (_, m)| {
        (ran + m.ran, reused + m.reused)
    });
    // A repair is a run of failing checks ended by a passing one.
    let mut repairs = Vec::new();
    let mut failing: Option<(u64, u64)> = None;
    for (sample, metrics) in &measured {
        match (&mut failing, sample.passed) {
            (None, false) => failing = Some((metrics.at, 1)),
            (Some((_, checks)), false) => *checks += 1,
            (Some((since, checks)), true) => {
                repairs.push((*checks, metrics.at.saturating_sub(*since)));
                failing = None;
            }
            (None, true) => (),
        }
    }
    // Phases are compared over the checks that ran tests, since those are the ones that wait.
    let mut phases: BTreeMap<&str, Vec<u64>> = BTreeMap::new();
    let mut uncovered = Vec::new();
    for (_, m) in measured
        .iter()
        .filter(|(_, m)| m.ran > 0 && !m.phases_ms.is_empty())
    {
        for (name, ms) in &m.phases_ms {
            phases.entry(name).or_default().push(*ms);
        }
        // The two test phases are a split of `tests`, so only one of them counts.
        let covered: u64 = m
            .phases_ms
            .iter()
            .filter(|(name, _)| !matches!(name.as_str(), "tests_build" | "tests_run"))
            .map(|(_, ms)| ms)
            .sum();
        uncovered.push(m.elapsed_ms.saturating_sub(covered));
    }
    let mut phases: BTreeMap<&str, Option<u64>> = phases
        .into_iter()
        .map(|(name, values)| (name, median(values)))
        .collect();
    if !uncovered.is_empty() {
        phases.insert("uncovered", median(uncovered));
    }
    let gaps = measured
        .windows(2)
        .map(|pair| pair[1].1.at.saturating_sub(pair[0].1.at))
        .collect();
    json!({
        "checks": samples.len(),
        "measured": measured.len(),
        "passed": samples.iter().filter(|sample| sample.passed).count(),
        "failed": samples.iter().filter(|sample| !sample.passed).count(),
        "median_ms_when_tests_ran": median(of(true)),
        "median_ms_when_all_reused": median(of(false)),
        "median_phase_ms_when_tests_ran": phases,
        "tests_ran": ran,
        "tests_reused": reused,
        "reuse_rate": if ran + reused == 0 { Value::Null } else { json!(reused as f64 / (ran + reused) as f64) },
        "repairs": repairs.len(),
        "median_failing_checks_per_repair": median(repairs.iter().map(|(checks, _)| *checks).collect()),
        "median_seconds_to_repair": median(repairs.iter().map(|(_, seconds)| *seconds).collect()),
        "unrepaired_failing_checks": failing.map_or(0, |(_, checks)| checks),
        "median_seconds_between_checks": median(gaps),
    })
}

/// Each check as one row, oldest first.
pub fn rows(samples: &[Sample]) -> Vec<Value> {
    samples
        .iter()
        .map(|sample| {
            json!({
                "revision": sample.revision,
                "passed": sample.passed,
                "metrics": sample.metrics,
            })
        })
        .collect()
}

pub fn text(samples: &[Sample]) -> String {
    let mut out = String::new();
    for sample in samples {
        let short: String = sample.revision.chars().take(12).collect();
        let verdict = if sample.passed { "passed" } else { "failed" };
        let Some(m) = &sample.metrics else {
            out.push_str(&format!("{short} {verdict}  not measured\n"));
            continue;
        };
        out.push_str(&format!(
            "{short} {verdict} {:>7} ms  ran {} reused {} failed {}\n",
            m.elapsed_ms, m.ran, m.reused, m.failed
        ));
        if !m.phases_ms.is_empty() {
            let phases: Vec<String> = m
                .phases_ms
                .iter()
                .map(|(name, ms)| format!("{name} {ms}"))
                .collect();
            out.push_str(&format!("             {}\n", phases.join(", ")));
        }
    }
    let summary = summary(samples);
    if let Value::Object(fields) = &summary {
        out.push('\n');
        for (name, value) in fields {
            out.push_str(&format!("{name}: {value}\n"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(passed: bool, at: u64, elapsed_ms: u64, ran: usize, reused: usize) -> Sample {
        Sample {
            revision: format!("r{at}"),
            passed,
            metrics: Some(Metrics {
                at,
                elapsed_ms,
                ran,
                reused,
                failed: usize::from(!passed),
                tests_ms: BTreeMap::new(),
                phases_ms: BTreeMap::new(),
            }),
        }
    }

    #[test]
    fn the_summary_separates_checks_that_ran_tests_and_times_each_repair() {
        let history = [
            sample(true, 100, 900, 1, 0),
            sample(true, 130, 40, 0, 1),
            sample(false, 200, 800, 1, 0),
            sample(false, 260, 700, 1, 0),
            sample(true, 290, 1000, 1, 0),
            Sample {
                revision: "old".into(),
                passed: true,
                metrics: None,
            },
        ];
        let summary = summary(&history);
        assert_eq!(summary["checks"], 6);
        assert_eq!(summary["measured"], 5);
        assert_eq!(summary["median_ms_when_tests_ran"], 850);
        assert_eq!(summary["median_ms_when_all_reused"], 40);
        assert_eq!(summary["reuse_rate"], 0.2);
        assert_eq!(summary["repairs"], 1);
        assert_eq!(summary["median_failing_checks_per_repair"], 2);
        assert_eq!(summary["median_seconds_to_repair"], 90);
        assert_eq!(summary["unrepaired_failing_checks"], 0);
        assert_eq!(summary["median_seconds_between_checks"], 45);
        assert!(text(&history).contains("not measured"));
        assert_eq!(summary["median_phase_ms_when_tests_ran"], json!({}));
    }

    #[test]
    fn a_test_command_is_split_by_what_the_harness_reported() {
        let mut metrics = Metrics::default();
        let output = b"   Compiling app v0.1.0\n\ntest result: ok. 3 passed; 0 failed; finished in 0.25s\n\n\
            test result: ok. 1 passed; 0 failed; 0 ignored; finished in 0.05s\n";
        metrics.split_tests(1000, output);
        assert_eq!(metrics.phases_ms["tests_run"], 300);
        assert_eq!(metrics.phases_ms["tests_build"], 700);
        let mut silent = Metrics::default();
        silent.split_tests(1000, b"error: could not compile");
        assert!(silent.phases_ms.is_empty());
    }

    #[test]
    fn the_summary_reports_each_phase_and_what_none_covers() {
        let mut check = sample(true, 100, 1000, 1, 0);
        let metrics = check.metrics.as_mut().expect("metrics");
        metrics.phases_ms = [
            ("composition", 300),
            ("tests", 500),
            ("tests_build", 450),
            ("tests_run", 50),
        ]
        .into_iter()
        .map(|(name, ms)| (name.to_owned(), ms))
        .collect();
        let summary = summary(&[check]);
        let phases = &summary["median_phase_ms_when_tests_ran"];
        assert_eq!(phases["composition"], 300);
        assert_eq!(phases["tests_build"], 450);
        assert_eq!(phases["uncovered"], 200);
    }
}
