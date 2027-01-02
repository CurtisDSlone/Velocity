use super::{drivers::*, *};

type Driver = fn(&mut Host) -> Result<End, End>;
const DRIVERS: [Driver; 3] = [handwritten, contract, reducer];

fn compare(
    files: &[&str],
    fault: Fault,
    setup: impl Fn(&mut Host),
    expected: End,
    check: impl Fn(&Host),
) {
    let mut baseline = None;
    for driver in DRIVERS {
        let mut h = Host::new(files, fault);
        setup(&mut h);
        let end = driver(&mut h).unwrap_or_else(|e| e);
        assert_eq!(end, expected);
        h.monitor.verify(&h.monitor.checkpoint()).unwrap();
        check(&h);
        let mut replay = Cursor::default();
        for (visit, &(call, step)) in h.visits.iter().enumerate() {
            assert!(replay.accept(visit, call, step));
            assert!(!replay.accept(visit, call, step));
        }
        assert_eq!(replay.end(), Some(expected));
        let record = (
            h.visits.clone(),
            h.results.clone(),
            h.monitor.events().to_vec(),
        );
        assert_eq!(baseline.get_or_insert_with(|| record.clone()), &record);
    }
}
#[test]
fn partial_batch() {
    compare(
        &[" car ", " ", "cat"],
        Fault::None,
        |_| {},
        End::PartiallyFailed,
        |h| {
            let d = h.disk.borrow();
            assert_eq!(d.reads, [0, 1, 2]);
            assert_eq!(d.writes, [0, 2]);
            assert_eq!(
                d.destinations,
                [Some("CAR".into()), None, Some("CAT".into())]
            );
            assert_eq!(
                d.reports,
                [vec![Status::Saved, Status::Invalid, Status::Saved]]
            );
        },
    );
}
#[test]
fn boundaries() {
    compare(
        &[],
        Fault::None,
        |_| {},
        End::Succeeded,
        |h| assert_eq!(h.disk.borrow().reports.len(), 1),
    );
    compare(
        &["a"; LIMIT + 1],
        Fault::None,
        |_| {},
        End::Failed,
        |h| assert!(h.disk.borrow().reads.is_empty()),
    );
    compare(
        &["x"; 5],
        Fault::None,
        |_| {},
        End::Exhausted,
        |h| assert_eq!(h.disk.borrow().writes, [0, 1, 2, 3]),
    );
    compare(
        &["x", "y"],
        Fault::None,
        |h| h.limit = 4,
        End::Exhausted,
        |h| {
            assert_eq!(h.results, [Status::Saved, Status::Pending]);
            assert_eq!(h.monitor.events().len(), 4);
        },
    );
    compare(
        &["x"],
        Fault::None,
        |h| h.cancel_at = Some(3),
        End::Cancelled,
        |h| {
            assert!(h.disk.borrow().writes.is_empty());
            assert_eq!(h.monitor.events().len(), 3);
        },
    );
}
#[test]
fn faults_stop_the_batch() {
    for fault in [Fault::Deny, Fault::Reject, Fault::Edit, Fault::Unknown] {
        let unknown = matches!(fault, Fault::Unknown);
        compare(
            &["x", "y"],
            fault,
            |_| {},
            if unknown { End::Suspended } else { End::Failed },
            |h| {
                let d = h.disk.borrow();
                assert_eq!(d.reads, [0]);
                assert!(d.reports.is_empty());
                assert_eq!(d.writes.len(), usize::from(!matches!(fault, Fault::Deny)));
                assert_eq!(
                    d.destinations[0].as_deref(),
                    match fault {
                        Fault::Edit => Some("human edit"),
                        Fault::Unknown => Some("X"),
                        _ => None,
                    }
                );
                assert_eq!(h.monitor.component_state("Item").is_err(), unknown);
            },
        );
    }
}
#[test]
fn matching_output_is_not_rewritten() {
    compare(
        &["aa", "bb", "cc"],
        Fault::None,
        |h| h.disk.borrow_mut().destinations = vec![Some("AA".into()), Some("BB".into()), None],
        End::Succeeded,
        |h| {
            assert_eq!(h.disk.borrow().writes, [2]);
            assert_eq!(
                h.results,
                [Status::Unchanged, Status::Unchanged, Status::Saved]
            );
        },
    )
}

#[test]
fn invalid_dispatch_cannot_write() {
    let mut h = Host::new(&["abc"], Fault::None);
    assert_eq!(h.invoke(Call::Read), Err(Stop::Denied));
    assert!(h.disk.borrow().reads.is_empty());
    h.invoke(Call::Open).unwrap();
    assert_eq!(h.invoke(Call::Report), Err(Stop::Denied));
    assert!(h.disk.borrow().reports.is_empty());
    h.invoke(Call::Read).unwrap();
    assert_eq!(h.invoke(Call::Save), Err(Stop::Denied));
    assert!(h.disk.borrow().writes.is_empty());
}
#[test]
fn stale_payload_is_rejected_before_the_port() {
    let mut h = Host::new(&["abc"], Fault::None);
    for c in [Call::Open, Call::Read, Call::Validate] {
        h.invoke(c).unwrap();
    }
    h.artifact.as_mut().unwrap().transformed.push('!');
    assert_eq!(h.invoke(Call::Save), Err(Stop::Rejected));
    assert!(h.disk.borrow().writes.is_empty());
}
#[test]
fn wrong_or_late_event_cannot_advance() {
    let mut c = Cursor::default();
    assert!(!c.accept(0, Call::Open, Ok(Reply::Loaded)));
    assert!(!c.accept(1, Call::Open, Ok(Reply::Opened(1))));
    assert!(c.accept(0, Call::Open, Err(Stop::Cancelled)));
    assert!(!c.accept(0, Call::Open, Ok(Reply::Opened(1))));
    assert_eq!(c.end(), Some(End::Cancelled));
}

#[test]
fn every_interruption_prefix_preserves_completed_effects() {
    // Open, read, validate, save, read, validate, save, close, report.
    for stop in 0..9 {
        compare(
            &["a", "b"],
            Fault::None,
            |h| h.cancel_at = Some(stop),
            End::Cancelled,
            |h| {
                assert_eq!(h.monitor.events().len(), stop);
                let count = usize::from(stop >= 4) + usize::from(stop >= 7);
                assert_eq!(h.disk.borrow().writes.len(), count);
                assert!(h.disk.borrow().reports.is_empty());
            },
        );
    }
}

#[test]
fn applied_invalid_verdict_never_authorizes_a_write() {
    let mut h = Host::new(&[" "], Fault::None);
    h.invoke(Call::Open).unwrap();
    h.invoke(Call::Read).unwrap();
    assert_eq!(h.invoke(Call::Validate), Ok(Reply::Checked(false)));
    assert_eq!(h.invoke(Call::Save), Err(Stop::Rejected));
    assert!(h.disk.borrow().writes.is_empty());
}

#[test]
#[ignore = "local timing experiment, run outside trace capture"]
fn timing() {
    use std::time::Instant;
    let mut times: [Vec<u128>; 3] = Default::default();
    for round in 0..110 {
        for offset in 0..3 {
            let i = (round + offset) % 3;
            let mut h = Host::new(&[" car ", " ", "cat"], Fault::None);
            let start = Instant::now();
            let end = DRIVERS[i](&mut h).unwrap();
            let ns = start.elapsed().as_nanos();
            assert_eq!(end, End::PartiallyFailed);
            assert_eq!(h.monitor.events().len(), 12);
            if round >= 10 {
                times[i].push(ns);
            }
        }
    }
    for (label, mut t) in ["handwritten", "contract", "reducer"]
        .into_iter()
        .zip(times)
    {
        t.sort();
        println!(
            "{label} min/median/max ns: {} {} {}",
            t[0],
            (t[49] + t[50]) / 2,
            t[99]
        );
    }
}
