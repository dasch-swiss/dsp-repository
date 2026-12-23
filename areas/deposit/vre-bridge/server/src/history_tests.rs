//! What the bridge writes to its history: a row per event with its trigger, the nightly run's own
//! row, the sweep of rows a previous process left open, the retention, and the last checks it
//! seeds after a restart.

use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use jiff::civil::Date;
use jiff::{SignedDuration, Timestamp};
use tempfile::TempDir;
use vre_bridge_store::history::{Event, EventKey, History, Kind, HISTORY_FILE};
use vre_bridge_store::Lock;

use crate::clock::FakeClock;
use crate::history::HistoryState;
use crate::refresh_tests::public_dump;
use crate::test_support::{Dirs, FakeVre, Plays, Recording};
use crate::{Trigger, VreBridge};

const NOW: &str = "2026-11-20T01:00:00Z";
const OLD: &str = "20261119T010000Z-0000000a";
const FLUSH: Duration = Duration::from_secs(10);

fn utc(rfc3339: &str) -> Timestamp {
    rfc3339.parse().unwrap()
}

fn today() -> Date {
    "2026-11-20".parse().unwrap()
}

fn open(dir: &TempDir) -> History {
    History::open(&dir.path().join(HISTORY_FILE), |body| body()).unwrap()
}

/// A bridge over `dirs` with `allowlist`, writing to `history`, its clock free-running at [`NOW`].
fn bridge(dirs: &Dirs, allowlist: &str, plays: Vec<(&str, Plays)>, history: &History) -> VreBridge {
    let clock = Arc::new(FakeClock::at(NOW));
    let vre = plays
        .into_iter()
        .fold(FakeVre::new(Arc::clone(&clock)), |vre, (sc, plays)| vre.plays(sc, plays));
    dirs.bridge_with(
        dirs.settings(allowlist),
        Arc::new(vre),
        Arc::new(Recording::default()),
        clock,
        HistoryState::Kept(history.clone()),
    )
}

/// Every row, read as of a year before [`NOW`], so the read leaves out none that is still in the
/// file.
fn rows(history: &History) -> Vec<Event> {
    assert!(history.flush(FLUSH));
    history.recent(utc(NOW) - SignedDuration::from_hours(365 * 24), 100).unwrap()
}

fn of_kind(rows: &[Event], kind: Kind) -> Vec<Event> {
    rows.iter().filter(|row| row.kind == kind).cloned().collect()
}

fn open_row(trigger: Trigger, kind: Kind, at: Timestamp) -> (EventKey, Event) {
    let key = EventKey::new();
    (
        key.clone(),
        Event {
            event_key: Some(key),
            trigger: Some(trigger),
            ..Event::new(kind, at)
        },
    )
}

#[tokio::test]
async fn test_a_nightly_run_writes_its_own_row_and_one_per_refresh_withdrawal_and_failed_removal() {
    use std::os::unix::fs::PermissionsExt as _;
    let (dirs, dir) = (Dirs::new(), tempfile::tempdir().unwrap());
    let history = open(&dir);
    dirs.seed(dirs.sync.path(), "0A11", OLD);
    dirs.seed(dirs.media.path(), "0A11", OLD);
    dirs.seed(dirs.sync.path(), "0A12", OLD);
    dirs.seed(dirs.media.path(), "0A12", OLD);
    let stuck = dirs.sync.path().join("0A12");
    std::fs::set_permissions(&stuck, std::fs::Permissions::from_mode(0o555)).unwrap();
    let plays = vec![("0802", Plays::Fails), ("0803", Plays::Dump(public_dump()))];
    let bridge = bridge(&dirs, "0802=prod,0803=prod", plays, &history);

    bridge.active().nightly_run(today()).await;

    std::fs::set_permissions(&stuck, std::fs::Permissions::from_mode(0o755)).unwrap();
    let rows = rows(&history);
    let run = of_kind(&rows, Kind::NightlyRun);
    assert_eq!(run.len(), 1, "{rows:#?}");
    assert_eq!((run[0].trigger, run[0].at), (Some(Trigger::Nightly), utc(NOW)));
    assert!(run[0].ended_at.is_some() && run[0].outcome.is_none(), "{:?}", run[0]);
    let mut refreshes: Vec<_> = of_kind(&rows, Kind::Refresh)
        .into_iter()
        .map(|r| (r.project.unwrap(), r.server.unwrap(), r.outcome.unwrap(), r.trigger))
        .collect();
    refreshes.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        refreshes,
        [
            (
                "0802".to_owned(),
                "prod".to_owned(),
                "failed".to_owned(),
                Some(Trigger::Nightly)
            ),
            (
                "0803".to_owned(),
                "prod".to_owned(),
                "refreshed".to_owned(),
                Some(Trigger::Nightly)
            ),
        ]
    );
    let withdrawn = of_kind(&rows, Kind::Withdrawn);
    assert_eq!(withdrawn.len(), 1, "{rows:#?}");
    assert_eq!(
        (
            withdrawn[0].project.as_deref(),
            withdrawn[0].trigger,
            withdrawn[0].server.as_deref()
        ),
        (Some("0A11"), Some(Trigger::Nightly), None)
    );
    let failed = of_kind(&rows, Kind::RemovalFailed);
    assert_eq!(failed.len(), 1, "{rows:#?}");
    assert_eq!(
        (
            failed[0].project.as_deref(),
            failed[0].outcome.as_deref(),
            failed[0].reason.as_deref()
        ),
        (Some("0A12"), Some("failed"), Some("store"))
    );
    assert_eq!(failed[0].trigger, Some(Trigger::Nightly));
    assert!(rows.iter().all(|row| row.account_id.is_none()), "{rows:#?}");
}

#[tokio::test]
async fn test_a_nightly_run_cut_short_after_its_row_still_ends_it() {
    let (dirs, dir) = (Dirs::new(), tempfile::tempdir().unwrap());
    let history = open(&dir);
    let bridge = bridge(&dirs, "0803=prod", Vec::new(), &history);

    drop(bridge.active().nightly_row());

    let run = of_kind(&rows(&history), Kind::NightlyRun);
    assert_eq!(run.len(), 1);
    assert_eq!(
        (run[0].ended_at, run[0].outcome.as_deref()),
        (Some(utc(NOW)), Some("interrupted"))
    );
}

#[tokio::test]
async fn test_a_nightly_run_deletes_the_entries_older_than_30_days() {
    let (dirs, dir) = (Dirs::new(), tempfile::tempdir().unwrap());
    let history = open(&dir);
    for days in [31, 29] {
        let at = utc(NOW) - SignedDuration::from_hours(days * 24);
        history.append(Event {
            project: Some(format!("08{days}")),
            ended_at: Some(at),
            ..Event::new(Kind::Withdrawn, at)
        });
    }
    let bridge = bridge(&dirs, "0803=prod", Vec::new(), &history);

    bridge.active().nightly_run(today()).await;

    let projects: Vec<_> = rows(&history).into_iter().filter_map(|row| row.project).collect();
    assert!(projects.contains(&"0829".to_owned()), "{projects:?}");
    assert!(!projects.contains(&"0831".to_owned()), "{projects:?}");
}

#[tokio::test]
async fn test_a_started_bridge_deletes_the_entries_older_than_30_days() {
    let (dirs, dir) = (Dirs::new(), tempfile::tempdir().unwrap());
    let history = open(&dir);
    for days in [31, 29] {
        let at = utc(NOW) - SignedDuration::from_hours(days * 24);
        history.append(Event {
            project: Some(format!("08{days}")),
            ended_at: Some(at),
            ..Event::new(Kind::Withdrawn, at)
        });
    }
    let bridge = bridge(&dirs, "0803=prod", Vec::new(), &history);

    bridge.active().start_history().await;

    let projects: Vec<_> = rows(&history).into_iter().filter_map(|row| row.project).collect();
    assert!(projects.contains(&"0829".to_owned()), "{projects:?}");
    assert!(!projects.contains(&"0831".to_owned()), "{projects:?}");
}

#[tokio::test]
async fn test_a_started_inactive_bridge_deletes_the_entries_older_than_30_days() {
    let dir = tempfile::tempdir().unwrap();
    let history = open(&dir);
    // An inactive bridge has no clock of its own: it prunes by the system's.
    let now = Timestamp::now();
    for days in [31, 29] {
        let at = now - SignedDuration::from_hours(days * 24);
        history.append(Event {
            project: Some(format!("08{days}")),
            ended_at: Some(at),
            ..Event::new(Kind::Withdrawn, at)
        });
    }
    assert!(history.flush(FLUSH));
    let bridge = VreBridge::from_raw(
        crate::RawSettings::default(),
        &opentelemetry::global::meter("test"),
        Some(dir.path().join(HISTORY_FILE)),
    );
    assert!(!bridge.is_active());

    bridge.start();

    assert!(bridge.history.history().unwrap().flush(FLUSH));
    let projects: Vec<_> = history
        .recent(now - SignedDuration::from_hours(365 * 24), 100)
        .unwrap()
        .into_iter()
        .filter_map(|row| row.project)
        .collect();
    assert_eq!(projects, ["0829"]);
}

#[tokio::test]
async fn test_an_operator_refresh_on_a_second_bridge_leaves_the_open_page_row_open() {
    let (dirs, dir) = (Dirs::new(), tempfile::tempdir().unwrap());
    let server_history = open(&dir);
    let (page, page_row) = open_row(Trigger::Page, Kind::Refresh, utc(NOW) - SignedDuration::from_mins(5));
    server_history.append(page_row);
    assert!(server_history.flush(FLUSH));
    // The operator's process opens the same file with a writer of its own.
    let operator_history = open(&dir);
    let operator = bridge(&dirs, "0803=prod", vec![("0803", Plays::Fails)], &operator_history);

    assert_eq!(operator.operator_refresh("0803").await, ExitCode::from(1));

    let rows = rows(&server_history);
    let page_row = server_history.by_key(&page).unwrap().unwrap();
    assert_eq!((page_row.ended_at, page_row.outcome), (None, None));
    let refreshes: Vec<_> = of_kind(&rows, Kind::Refresh)
        .into_iter()
        .filter(|row| row.event_key.is_none())
        .collect();
    assert_eq!(refreshes.len(), 1, "{rows:#?}");
    assert_eq!(
        (
            refreshes[0].trigger,
            refreshes[0].outcome.as_deref(),
            refreshes[0].account_id.as_deref()
        ),
        (Some(Trigger::Operator), Some("failed"), None)
    );
}

#[tokio::test(flavor = "current_thread")]
async fn test_a_bridge_started_while_the_lock_is_held_closes_the_rows_begun_before_it_was_built() {
    let (dirs, dir) = (Dirs::new(), tempfile::tempdir().unwrap());
    let history = open(&dir);
    let (before, before_row) = open_row(Trigger::Page, Kind::Refresh, utc(NOW) - SignedDuration::from_mins(1));
    let (nightly, nightly_row) = open_row(Trigger::Nightly, Kind::NightlyRun, utc(NOW) - SignedDuration::from_hours(1));
    let (after, after_row) = open_row(Trigger::Page, Kind::Refresh, utc(NOW) + SignedDuration::from_mins(1));
    for row in [before_row, nightly_row, after_row] {
        history.append(row);
    }
    let held = Lock::try_acquire(&dirs.lock_file()).unwrap().unwrap();
    let (clock, mut sleeps) = FakeClock::gated(NOW);
    let clock = Arc::new(clock);
    let vre = Arc::new(FakeVre::new(Arc::clone(&clock)));
    let bridge = dirs.bridge_with(
        dirs.settings("0803=prod"),
        vre,
        Arc::new(Recording::default()),
        clock,
        HistoryState::Kept(history.clone()),
    );

    bridge.start();
    sleeps.recv().await.unwrap();

    assert!(history.flush(FLUSH));
    for key in [&before, &nightly] {
        let row = history.by_key(key).unwrap().unwrap();
        assert_eq!(
            (row.ended_at, row.outcome.as_deref(), row.reason.as_deref()),
            (Some(utc(NOW)), Some("interrupted"), Some("restart"))
        );
    }
    let row = history.by_key(&after).unwrap().unwrap();
    assert_eq!((row.ended_at, row.outcome), (None, None));
    drop(held);
}

#[tokio::test(flavor = "current_thread")]
async fn test_last_check_after_a_rebuilt_bridge_comes_from_the_history_when_later_than_the_token() {
    let (dirs, dir) = (Dirs::new(), tempfile::tempdir().unwrap());
    let history = open(&dir);
    for sc in ["0803", "0804"] {
        dirs.seed(dirs.sync.path(), sc, OLD);
        dirs.seed(dirs.media.path(), sc, OLD);
    }
    // The tokens are written now, by the wall clock: a day later is later, 2020 earlier.
    let later = Timestamp::now() + SignedDuration::from_hours(24);
    for (sc, ended) in [("0803", later), ("0804", utc("2020-01-01T00:00:00Z"))] {
        history.append(Event {
            trigger: Some(Trigger::Nightly),
            project: Some(sc.to_owned()),
            outcome: Some("unchanged".to_owned()),
            ended_at: Some(ended),
            ..Event::new(Kind::Refresh, ended)
        });
    }
    assert!(history.flush(FLUSH));
    let (clock, mut sleeps) = FakeClock::gated(NOW);
    let clock = Arc::new(clock);
    let vre = Arc::new(FakeVre::new(Arc::clone(&clock)));
    let bridge = dirs.bridge_with(
        dirs.settings("0803=prod,0804=prod"),
        vre,
        Arc::new(Recording::default()),
        clock,
        HistoryState::Kept(history),
    );

    bridge.start();
    sleeps.recv().await.unwrap();

    let ledger = &bridge.active().ledger;
    let secs = |t: Timestamp| u64::try_from(t.as_second()).unwrap();
    assert_eq!(ledger.get("0803").unwrap().last_check, Some(secs(later)));
    let token_time = ledger.get("0804").unwrap().last_check.unwrap();
    assert!(
        token_time > secs(utc("2025-01-01T00:00:00Z")),
        "the token's write time: {token_time}"
    );
}

#[test]
fn test_every_outcome_a_report_carries_is_stored() {
    use vre_bridge_core::{FailureReason, Outcome, RefusalReason, ServerId};

    use crate::history::HistoryReport;
    use crate::{RefreshReport, Report};

    let dir = tempfile::tempdir().unwrap();
    let history = open(&dir);
    let report = HistoryReport(history.clone());
    let outcomes = [
        Outcome::Unchanged,
        Outcome::Refreshed,
        Outcome::Empty,
        Outcome::Refused(RefusalReason::PublicGuard),
        Outcome::Failed(FailureReason::Busy),
        Outcome::Removed,
    ];
    for outcome in outcomes {
        report.refresh(&RefreshReport {
            project: "0803".to_owned(),
            server: (outcome != Outcome::Removed).then(|| ServerId::parse("prod").unwrap()),
            outcome,
            duration: Duration::from_secs(1),
            ended_at: utc(NOW),
            sizes: None,
            left_out: None,
            trigger: Trigger::Nightly,
            event_key: None,
        });
    }
    assert!(history.flush(FLUSH));

    let mut stored: Vec<_> = history
        .recent(utc(NOW), 10)
        .unwrap()
        .into_iter()
        .map(|row| (row.kind, row.outcome))
        .collect();
    stored.reverse();
    assert_eq!(
        stored,
        [
            (Kind::Refresh, Some("unchanged".to_owned())),
            (Kind::Refresh, Some("refreshed".to_owned())),
            (Kind::Refresh, Some("empty".to_owned())),
            (Kind::Refresh, Some("refused".to_owned())),
            (Kind::Refresh, Some("failed".to_owned())),
            (Kind::Withdrawn, None),
        ],
        "a row the schema refuses is dropped: an outcome word it does not list goes into its CHECK"
    );
}
