//! Waivers: a person's recorded decision that a finding is acceptable, for a reason, until a
//! time.
//!
//! A waiver is a ref in the store, `security/waiver/<finding id>`, holding a `Manifest` object
//! tagged with its kind, the way `outside/accepted` is. A ref is never deleted: extending and
//! revoking are new values, so `log`, `diff` and `rollback` work on a waiver as on an approval.
//! Nothing here checks for a terminal. The command does, before it calls in.
// file-kw: suppress ignore exception exempt accept risk expiry
use velocity_core::security::{
    Finding, RUN_KIND, RUN_REF, Run, Severity, Snapshot, WAIVER_KIND, WAIVER_REFS, Waiver,
    WaiverState,
};
use velocity_store::{Object, ObjectId, ObjectKind, Store};

/// The longest a waiver may stand.
pub const MOST_DAYS: u64 = 180;
/// A standing waiver this close to its end is named in `next`.
pub const SOON: u64 = 7 * 86_400;

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

pub fn reference(finding: &str) -> String {
    format!("{WAIVER_REFS}{finding}")
}

/// The latest gate run in a store, with its object id.
pub fn latest_run(store: &Store) -> Result<Option<(ObjectId, Run)>, String> {
    let Some(id) = store.read_ref(RUN_REF).map_err(text)? else {
        return Ok(None);
    };
    let object = store.get(&id).map_err(text)?;
    let run: Run = serde_json::from_slice(&object.payload)
        .map_err(|error| format!("{RUN_REF} does not hold a gate run: {error}"))?;
    if object.kind != ObjectKind::Manifest || run.kind != RUN_KIND {
        return Err(format!("{RUN_REF} does not hold a gate run"));
    }
    Ok(Some((id, run)))
}

fn held(store: &Store, id: &ObjectId) -> Result<Waiver, String> {
    let object = store.get(id).map_err(text)?;
    let waiver: Waiver = serde_json::from_slice(&object.payload).map_err(text)?;
    if object.kind != ObjectKind::Manifest || waiver.kind != WAIVER_KIND {
        return Err(format!("{} does not hold a waiver", id.as_str()));
    }
    Ok(waiver)
}

/// The waiver of one finding as it stands now, with its object id.
pub fn read(store: &Store, finding: &str) -> Result<Option<(ObjectId, Waiver)>, String> {
    let Some(id) = store.read_ref(&reference(finding)).map_err(text)? else {
        return Ok(None);
    };
    let waiver = held(store, &id)?;
    Ok(Some((id, waiver)))
}

/// Every waiver in the store as it stands now, by finding id.
pub fn all(store: &Store) -> Result<Vec<(String, ObjectId, Waiver)>, String> {
    let mut waivers = Vec::new();
    for (name, id) in store.refs().map_err(text)? {
        let Some(finding) = name.strip_prefix(WAIVER_REFS) else {
            continue;
        };
        waivers.push((finding.to_owned(), id.clone(), held(store, &id)?));
    }
    Ok(waivers)
}

/// One value a waiver's ref has held.
pub struct Entry {
    pub at: u64,
    /// `recorded`, `extended`, `revoked` or `rolled_back`.
    pub action: &'static str,
    pub object: String,
    pub waiver: Waiver,
}

/// Every value a waiver's ref has held, oldest first. A value that does not name the one
/// before it as `previous` was put there by `rollback`.
pub fn history(store: &Store, finding: &str) -> Result<Vec<Entry>, String> {
    let mut entries = Vec::new();
    let mut before: Option<(ObjectId, Waiver)> = None;
    for change in store.history(&reference(finding)).map_err(text)? {
        let waiver = held(store, &change.next)?;
        let follows = waiver.previous.as_deref() == before.as_ref().map(|(id, _)| id.as_str());
        let action = match &before {
            _ if !follows => "rolled_back",
            _ if waiver.revoked => "revoked",
            Some((_, earlier)) if !earlier.revoked => "extended",
            _ => "recorded",
        };
        entries.push(Entry {
            at: change.at,
            action,
            object: change.next.as_str().to_owned(),
            waiver: waiver.clone(),
        });
        before = Some((change.next, waiver));
    }
    Ok(entries)
}

/// Seconds since the epoch at the start of a day written `YYYY-MM-DD`, after Howard Hinnant's
/// `days_from_civil`.
fn day_start(date: &str) -> Option<u64> {
    let mut parts = date.split('-');
    let (year, month, day) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() || year.len() != 4 || month.len() != 2 || day.len() != 2 {
        return None;
    }
    let (year, month, day): (u64, u64, u64) =
        (year.parse().ok()?, month.parse().ok()?, day.parse().ok()?);
    if year < 1970 || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let year = if month <= 2 { year - 1 } else { year };
    let (era, year_of_era) = (year / 400, year % 400);
    let shifted_month = if month > 2 { month - 3 } else { month + 9 };
    let day_of_year = (153 * shifted_month + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    (era * 146_097 + day_of_era)
        .checked_sub(719_468)
        .map(|days| days * 86_400)
}

/// When a waiver ends, from what `--until` was given: a span (`30d`, `12h`), a date
/// (`2027-03-01`, through the end of that day, UTC) or `never`. It must end after `now` and no
/// later than [`MOST_DAYS`] from it. `never` is for a finding of medium severity or lower.
pub fn until(given: &str, now: u64, severity: Severity) -> Result<Option<u64>, String> {
    let most = now + MOST_DAYS * 86_400;
    if given == "never" {
        if severity >= Severity::High {
            return Err(format!(
                "--until=never is refused for a {} finding: give a date or a span of at most {MOST_DAYS} days",
                severity.word()
            ));
        }
        return Ok(None);
    }
    let span = |unit: char, seconds: u64| {
        given
            .strip_suffix(unit)
            .and_then(|count| count.parse::<u64>().ok())
            .map(|count| now.saturating_add(count.saturating_mul(seconds)))
    };
    let end = span('d', 86_400)
        .or_else(|| span('h', 3_600))
        .or_else(|| day_start(given).map(|start| start + 86_400))
        .ok_or_else(|| {
            format!("--until={given}: expected a span such as 30d or 12h, a date such as 2027-03-01, or never")
        })?;
    if end <= now {
        return Err(format!("--until={given} is not after now"));
    }
    if end > most {
        return Err(format!(
            "--until={given} is more than {MOST_DAYS} days away, the longest a waiver may stand: give a shorter one and extend it when it ends"
        ));
    }
    Ok(Some(end))
}

fn named(by: &str) -> Result<&str, String> {
    let by = by.trim();
    if by.is_empty() {
        return Err("--by needs the name of the person deciding".into());
    }
    if by == crate::approval::AUTO {
        return Err(format!(
            "`{}` is the name automatic approvals carry; waive under your own",
            crate::approval::AUTO
        ));
    }
    Ok(by)
}

fn put(
    store: &Store,
    finding: &str,
    waiver: &Waiver,
    before: Option<&ObjectId>,
) -> Result<ObjectId, String> {
    let id = store
        .put(&Object {
            kind: ObjectKind::Manifest,
            payload: serde_json::to_vec(waiver).map_err(text)?,
        })
        .map_err(text)?;
    store
        .compare_and_swap_ref(&reference(finding), before, &id)
        .map_err(text)?;
    Ok(id)
}

/// Records a waiver of a finding the latest gate run reported, or extends the one it has.
/// Only the `waive` command calls this, and only for a person at a terminal.
pub fn record(
    store: &Store,
    finding: &str,
    by: &str,
    reason: &str,
    given: &str,
    now: u64,
) -> Result<Vec<String>, String> {
    let by = named(by)?;
    let reason = reason.trim();
    if reason.is_empty() {
        return Err("--reason needs to say why the finding is acceptable".into());
    }
    let Some((_, run)) = latest_run(store)? else {
        return Err("this store holds no gate run: `cargo velocity secure` makes one, and only a finding it reported can be waived".into());
    };
    let Some(reported) = run.findings.iter().find(|known| known.id == finding) else {
        return Err(format!(
            "the latest gate run reported no finding {finding}: `cargo velocity findings` lists the ones it did"
        ));
    };
    let valid_thru = until(given, now, reported.severity)?;
    let before = read(store, finding)?;
    let waiver = Waiver {
        kind: WAIVER_KIND.to_owned(),
        finding: Snapshot::of(reported),
        by: by.to_owned(),
        reason: reason.to_owned(),
        valid_thru,
        recorded: now,
        previous: before.as_ref().map(|(id, _)| id.as_str().to_owned()),
        revoked: false,
    };
    let id = put(store, finding, &waiver, before.as_ref().map(|(id, _)| id))?;
    Ok(vec![
        format!(
            "waived {finding} ({} {}: {}) by {by} until {}",
            reported.severity.word(),
            reported.scanner,
            reported.rule,
            valid_thru.map_or_else(
                || "it is revoked".to_owned(),
                |end| crate::history::when(Some(end))
            )
        ),
        format!("{}={}", reference(finding), id.as_str()),
        "the next `cargo velocity secure` counts it".to_owned(),
    ])
}

/// Revokes the waiver a finding has. The finding counts again from the next run.
pub fn revoke(
    store: &Store,
    finding: &str,
    by: &str,
    reason: Option<&str>,
    now: u64,
) -> Result<Vec<String>, String> {
    let by = named(by)?;
    let Some((before, standing)) = read(store, finding)? else {
        return Err(format!("there is no waiver of {finding} to revoke"));
    };
    if standing.revoked {
        return Err(format!("the waiver of {finding} is already revoked"));
    }
    let waiver = Waiver {
        by: by.to_owned(),
        reason: reason.map(str::trim).unwrap_or_default().to_owned(),
        recorded: now,
        previous: Some(before.as_str().to_owned()),
        revoked: true,
        ..standing
    };
    let id = put(store, finding, &waiver, Some(&before))?;
    Ok(vec![
        format!("revoked the waiver of {finding} by {by}"),
        format!("{}={}", reference(finding), id.as_str()),
    ])
}

/// How a waiver stands against the findings of a run, in the words a report uses, and why
/// when it no longer covers its finding.
pub fn standing(
    waiver: &Waiver,
    finding: Option<&Finding>,
    now: u64,
) -> (WaiverState, Option<String>) {
    let state = waiver.state(finding, now);
    let why = match (state, finding) {
        (WaiverState::Void, Some(finding)) if finding.severity > waiver.finding.severity => {
            Some(format!(
                "it was given at {} and the finding is now {}",
                waiver.finding.severity.word(),
                finding.severity.word()
            ))
        }
        (WaiverState::Void, Some(finding)) => Some(format!(
            "it was given for version {} and the dependency is now at {}",
            waiver.finding.version.as_deref().unwrap_or("?"),
            finding.version.as_deref().unwrap_or("?")
        )),
        (WaiverState::Expired, _) => Some(format!(
            "it ended {}",
            crate::history::when(waiver.valid_thru)
        )),
        _ => None,
    };
    (state, why)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: u64 = 86_400;

    #[test]
    fn until_takes_a_span_or_a_date_and_holds_to_the_cap() {
        // 2027-01-01 00:00:00 UTC.
        let now = 1_798_761_600;
        assert_eq!(day_start("2027-01-01"), Some(now));
        assert_eq!(day_start("1970-01-01"), Some(0));
        assert_eq!(day_start("2024-02-29"), Some(1_709_164_800));
        assert_eq!(until("30d", now, Severity::High), Ok(Some(now + 30 * DAY)));
        assert_eq!(
            until("12h", now, Severity::High),
            Ok(Some(now + 12 * 3_600))
        );
        // A date holds through the end of its day.
        assert_eq!(
            until("2027-01-31", now, Severity::High),
            Ok(Some(now + 31 * DAY))
        );
        assert_eq!(
            until("180d", now, Severity::Critical),
            Ok(Some(now + 180 * DAY))
        );
        assert!(
            until("181d", now, Severity::Low)
                .unwrap_err()
                .contains("180 days")
        );
        assert!(
            until("2028-01-01", now, Severity::Low)
                .unwrap_err()
                .contains("180 days")
        );
        assert!(
            until("0d", now, Severity::Low)
                .unwrap_err()
                .contains("not after now")
        );
        assert!(
            until("2026-12-01", now, Severity::Low)
                .unwrap_err()
                .contains("not after now")
        );
        for word in [
            "soon",
            "",
            "30",
            "d",
            "-3d",
            "2027-1-1",
            "2027-13-01",
            "30 d",
        ] {
            assert!(until(word, now, Severity::Low).is_err(), "{word}");
        }
        // No end at all is for what would not fail the gate at its default threshold.
        assert_eq!(until("never", now, Severity::Medium), Ok(None));
        assert_eq!(until("never", now, Severity::Info), Ok(None));
        assert!(
            until("never", now, Severity::High)
                .unwrap_err()
                .contains("refused")
        );
        assert!(
            until("never", now, Severity::Critical)
                .unwrap_err()
                .contains("refused")
        );
    }
}
