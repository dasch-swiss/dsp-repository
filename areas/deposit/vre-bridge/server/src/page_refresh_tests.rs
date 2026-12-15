//! A member's refresh from the page: what the `POST` answers, what runs, what the status page
//! shows meanwhile, and what the history, the log and the metrics get.

use std::sync::Arc;
use std::time::Duration;

use axum::http::StatusCode;
use opentelemetry::metrics::MeterProvider as _;
use vre_bridge_core::{FailureReason, Outcome};
use vre_bridge_store::history::{Event, History, Kind};
use vre_bridge_store::{Lock, Online, OnlineSizes, Space};

use crate::activity::Activity;
use crate::clock::FakeClock;
use crate::history::HistoryState;
use crate::ledger::{Ledgered, ProjectLedger};
use crate::page_refresh::lacks_space;
use crate::report::{OtelReport, METER_SCOPE};
use crate::test_support::{logs, Dirs, FakeVre, Plays, Recording};
use crate::web_tests::{app, body, inactive, kept_history, location, online, row, send, status_page};
use crate::{Report, Trigger, VreBridge};

const NOW: &str = "2026-12-15T10:42:00Z";
const REFRESH_0803: &str = "/vre-bridge/projects/0803/refresh";
const FLUSH: Duration = Duration::from_secs(10);

/// An active bridge over `dirs` with `allowlist`, its clock at [`NOW`].
fn bridge(
    dirs: &Dirs,
    allowlist: &str,
    plays: Vec<(&str, Plays)>,
    report: Arc<dyn Report>,
    history: HistoryState,
) -> (Arc<VreBridge>, Arc<FakeVre>) {
    let clock = Arc::new(FakeClock::at(NOW));
    let vre = plays
        .into_iter()
        .fold(FakeVre::new(Arc::clone(&clock)), |vre, (sc, plays)| vre.plays(sc, plays));
    let vre = Arc::new(vre);
    let bridge = dirs.bridge_with(dirs.settings(allowlist), vre.clone(), report, clock, history);
    (Arc::new(bridge), vre)
}

/// Returns once the bridge's activity reads idle again.
async fn idle(bridge: &VreBridge) {
    for _ in 0..1_000 {
        if bridge.active().activity() == Activity::Idle {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the activity never read idle");
}

/// Returns once a nightly run has logged that it waits for the lock.
async fn waits_for_the_lock() {
    const WAITS: &str = "the lock is held; the nightly run waits for it";
    for _ in 0..1_000 {
        if String::from_utf8_lossy(&logs().lock().unwrap()).contains(WAITS) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("no nightly run waited for the lock");
}

/// Every row, read as of a year before [`NOW`], so the read leaves out none that is still in the
/// file.
fn rows(history: &History) -> Vec<Event> {
    assert!(history.flush(FLUSH));
    let now: chrono::DateTime<chrono::Utc> = NOW.parse().unwrap();
    history.recent(now - chrono::TimeDelta::days(365), 100).unwrap()
}

/// Asks for 0803's refresh as `staff-only`; the answer's status and location.
async fn post(bridge: &VreBridge, uri: &str) -> (StatusCode, Option<String>) {
    let response = send(&app(bridge), "POST", uri, "staff-only").await;
    (response.status(), location(&response).map(str::to_owned))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_a_post_answers_at_once_and_the_page_shows_the_refresh_running_until_it_ends() {
    let dirs = Dirs::new();
    online(&dirs, "081C");
    let (plays, gate) = Plays::gated();
    let recording = Arc::new(Recording::default());
    let (bridge, vre) = bridge(
        &dirs,
        "0803=stage,081C=stage",
        vec![("0803", plays)],
        recording.clone(),
        HistoryState::NotKept,
    );

    let answer = post(&bridge, REFRESH_0803).await;
    gate.reached();
    let out = status_page(&bridge).await;
    gate.release();
    idle(&bridge).await;

    assert_eq!(answer, (StatusCode::SEE_OTHER, Some("/vre-bridge".to_owned())));
    assert!(
        out.contains("Refreshing 0803 since 10:42 UTC (Name of staff-only). Refresh is available again when it ends."),
        "{out}"
    );
    assert!(row(&out, "0803").contains("Refreshing"), "{out}");
    assert!(row(&out, "081C").contains("Online"), "{out}");
    assert!(!out.contains(r#"/refresh""#), "no Refresh button while it runs: {out}");
    assert_eq!(vre.calls_of("lookup").len(), 1);
    assert_eq!(recording.outcomes(), [("0803".to_owned(), "failed")]);
    assert_eq!(recording.reports()[0].trigger, Trigger::Page);
    let after = status_page(&bridge).await;
    assert!(!after.contains("Refreshing 0803"), "{after}");
    assert!(after.contains(REFRESH_0803), "the buttons are back: {after}");
}

#[tokio::test]
async fn test_idle_each_row_has_a_refresh_button_and_an_inactive_bridge_none() {
    let dirs = Dirs::new();
    let (bridge, _) = bridge(
        &dirs,
        "0803=stage,081C=stage",
        vec![],
        Arc::new(Recording::default()),
        HistoryState::NotKept,
    );

    let out = status_page(&bridge).await;

    for shortcode in ["0803", "081C"] {
        let action = format!(r#"action="/vre-bridge/projects/{shortcode}/refresh""#);
        assert!(row(&out, shortcode).contains(&action), "{shortcode}: {out}");
    }
    let out = status_page(&inactive()).await;
    assert!(!out.contains(r#"/refresh""#), "{out}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_a_nightly_run_due_during_a_page_refresh_waits_for_the_lock_then_runs_once() {
    let dirs = Dirs::new();
    let (_dir, history) = kept_history();
    let (plays, gate) = Plays::gated();
    let (bridge, vre) = bridge(
        &dirs,
        "0803=stage",
        vec![("0803", plays)],
        Arc::new(Recording::default()),
        HistoryState::Kept(history.clone()),
    );
    post(&bridge, REFRESH_0803).await;
    gate.reached();

    let run = tokio::spawn({
        let bridge = Arc::clone(&bridge);
        async move { bridge.active().nightly_run("2026-12-15".parse().unwrap()).await }
    });
    waits_for_the_lock().await;
    let waiting = bridge.active().activity();
    let nightly_rows = rows(&history).iter().filter(|row| row.kind == Kind::NightlyRun).count();
    // The page's lookup, then the run's.
    gate.release();
    gate.release();
    run.await.unwrap();

    assert!(matches!(waiting, Activity::Page { .. }), "{waiting:?}");
    assert_eq!(nightly_rows, 0, "no nightly row before the run holds the lock");
    let rows = rows(&history);
    assert_eq!(rows.iter().filter(|row| row.kind == Kind::NightlyRun).count(), 1);
    let lookups: Vec<_> = vre.calls_of("lookup");
    assert_eq!(lookups.len(), 2, "the page's and the run's: {lookups:?}");
    assert_eq!(bridge.active().activity(), Activity::Idle);
}

#[tokio::test]
async fn test_with_the_lock_held_nothing_starts_and_the_page_shows_one_notice() {
    let dirs = Dirs::new();
    let (bridge, vre) = bridge(
        &dirs,
        "0868=stage",
        vec![],
        Arc::new(Recording::default()),
        HistoryState::NotKept,
    );
    let held = Lock::try_acquire(&dirs.lock_file()).unwrap().unwrap();

    let answer = post(&bridge, "/vre-bridge/projects/0868/refresh").await;
    drop(held);

    let to = "/vre-bridge?notice=lock_held&project=0868";
    assert_eq!(answer, (StatusCode::SEE_OTHER, Some(to.to_owned())));
    assert!(vre.calls().is_empty(), "{:?}", vre.calls());
    assert_eq!(bridge.active().activity(), Activity::Idle);
    let out = body(send(&app(&bridge), "GET", to, "staff-only").await).await;
    let line = "Refresh of 0868 not started: a nightly run or another refresh is running.";
    assert_eq!(out.matches(line).count(), 1, "{out}");
    assert!(out.find(line).unwrap() < out.find("projects-h").unwrap(), "{out}");
}

#[tokio::test]
async fn test_an_unknown_notice_shows_nothing_and_a_malformed_project_is_never_echoed() {
    let dirs = Dirs::new();
    let (bridge, _) = bridge(
        &dirs,
        "0803=stage",
        vec![],
        Arc::new(Recording::default()),
        HistoryState::NotKept,
    );
    let app = app(&bridge);

    let unknown = body(send(&app, "GET", "/vre-bridge?notice=other&project=0803", "staff-only").await).await;
    let script = "/vre-bridge?notice=lock_held&project=%3Cscript%3E";
    let malformed = body(send(&app, "GET", script, "staff-only").await).await;

    assert!(!unknown.contains("alert-info"), "{unknown}");
    assert!(!unknown.contains("not started"), "{unknown}");
    assert!(
        malformed.contains("Refresh not started: a nightly run or another refresh is running."),
        "{malformed}"
    );
    assert!(!malformed.contains("<script>"), "{malformed}");
    assert!(!malformed.contains("&lt;script"), "{malformed}");
}

#[tokio::test]
async fn test_while_a_nightly_run_holds_the_lock_no_row_has_a_refresh_button() {
    let dirs = Dirs::new();
    let (bridge, _) = bridge(
        &dirs,
        "0803=stage",
        vec![],
        Arc::new(Recording::default()),
        HistoryState::NotKept,
    );
    let lock = Arc::new(Lock::try_acquire(&dirs.lock_file()).unwrap().unwrap());
    let held = bridge.active().nightly_running(lock);

    let out = status_page(&bridge).await;
    drop(held);

    assert!(
        out.contains("Nightly run since 10:42 UTC. Refresh is available again when it ends."),
        "{out}"
    );
    assert!(!out.contains(r#"/refresh""#), "{out}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_once_a_page_refresh_reads_idle_its_lock_is_free() {
    let dirs = Dirs::new();
    let (bridge, _) = bridge(
        &dirs,
        "0803=stage",
        vec![],
        Arc::new(Recording::default()),
        HistoryState::NotKept,
    );

    for _ in 0..20 {
        assert_eq!(
            post(&bridge, REFRESH_0803).await,
            (StatusCode::SEE_OTHER, Some("/vre-bridge".to_owned()))
        );
        idle(&bridge).await;
    }
}

#[tokio::test]
async fn test_a_busy_dump_slot_fails_the_page_refresh_at_once_and_closes_its_row() {
    let dirs = Dirs::new();
    online(&dirs, "0803");
    let (_dir, history) = kept_history();
    let recording = Arc::new(Recording::default());
    let (bridge, vre) = bridge(
        &dirs,
        "0803=stage",
        vec![("0803", Plays::Busy)],
        recording.clone(),
        HistoryState::Kept(history.clone()),
    );

    post(&bridge, REFRESH_0803).await;
    idle(&bridge).await;

    assert_eq!(recording.outcomes(), [("0803".to_owned(), "failed")]);
    assert_eq!(recording.reports()[0].outcome, Outcome::Failed(FailureReason::Busy));
    assert_eq!(vre.calls_of("export").len(), 1, "no retry");
    let rows = rows(&history);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(
        (rows[0].kind, rows[0].outcome.as_deref(), rows[0].reason.as_deref()),
        (Kind::Refresh, Some("failed"), Some("busy"))
    );
    assert!(rows[0].ended_at.is_some());
}

#[tokio::test]
async fn test_an_inactive_bridge_or_an_unlisted_project_starts_nothing_and_a_malformed_one_is_404() {
    let dirs = Dirs::new();
    let (bridge, vre) = bridge(
        &dirs,
        "0803=stage",
        vec![],
        Arc::new(Recording::default()),
        HistoryState::NotKept,
    );

    let on_inactive = post(&inactive(), REFRESH_0803).await;
    let unlisted = post(&bridge, "/vre-bridge/projects/0868/refresh").await;
    let malformed = post(&bridge, "/vre-bridge/projects/0803x/refresh").await;

    assert_eq!(on_inactive, (StatusCode::SEE_OTHER, Some("/vre-bridge".to_owned())));
    let to = "/vre-bridge?notice=not_allowlisted&project=0868";
    assert_eq!(unlisted, (StatusCode::SEE_OTHER, Some(to.to_owned())));
    assert_eq!(malformed.0, StatusCode::NOT_FOUND);
    assert!(vre.calls().is_empty(), "{:?}", vre.calls());
    let out = body(send(&app(&bridge), "GET", to, "staff-only").await).await;
    assert!(
        out.contains("Refresh of 0868 not started: it is not on the allowlist."),
        "{out}"
    );
}

#[tokio::test]
async fn test_a_panicking_page_refresh_fails_internal_frees_the_lock_and_closes_its_row() {
    let dirs = Dirs::new();
    let (_dir, history) = kept_history();
    let recording = Arc::new(Recording::default());
    let (bridge, _) = bridge(
        &dirs,
        "0803=stage",
        vec![("0803", Plays::Panics)],
        recording.clone(),
        HistoryState::Kept(history.clone()),
    );

    post(&bridge, REFRESH_0803).await;
    idle(&bridge).await;

    assert_eq!(recording.reports()[0].outcome, Outcome::Failed(FailureReason::Internal));
    assert!(Lock::try_acquire(&dirs.lock_file()).unwrap().is_some(), "the lock is free");
    let rows = rows(&history);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(
        (rows[0].outcome.as_deref(), rows[0].reason.as_deref()),
        (Some("failed"), Some("internal"))
    );
}

#[tokio::test]
async fn test_the_request_line_and_the_outcome_name_the_page_trigger_and_no_address() {
    const CANARY: &str = "canary-addr@example.invalid";
    let dirs = Dirs::new();
    let (provider, exported) = crate::report_tests::provider();
    let ledger = ProjectLedger::default();
    let report = Arc::new(Ledgered {
        ledger: ledger.clone(),
        inner: Arc::new(OtelReport::new(&provider.meter(METER_SCOPE), &ledger)),
    });
    let (bridge, _) = bridge(&dirs, "0C11=stage", vec![], report, HistoryState::NotKept);
    let fake = crate::web_tests::authenticator();
    fake.insert_session(
        "canary",
        vre_bridge_ports::Principal {
            account_id: "account-canary".to_owned(),
            display_name: CANARY.to_owned(),
            groups: [vre_bridge_ports::Group::Staff].into_iter().collect(),
            signed_out_at: std::time::SystemTime::now() + Duration::from_secs(3600),
        },
    );
    let app = bridge.router(crate::BridgeWeb {
        authenticator: Arc::new(fake),
        directory: Arc::new(vre_bridge_ports::FakeDirectory::new()),
        css_href: "/assets/app.css".to_owned(),
        traceparent: || None,
    });

    send(&app, "POST", "/vre-bridge/projects/0C11/refresh", "canary").await;
    idle(&bridge).await;
    provider.force_flush().unwrap();

    let text = String::from_utf8(logs().lock().unwrap().clone()).unwrap();
    let request = text
        .lines()
        .find(|line| line.contains("a refresh was asked for from the page") && line.contains("project=0C11"))
        .unwrap_or_else(|| panic!("no request line: {text}"));
    for field in [
        r#"vre_bridge.trigger="page""#,
        "auth.subject=account-canary",
        r#"vre_bridge.result="started""#,
    ] {
        assert!(request.contains(field), "{field}: {request}");
    }
    let ended = text
        .lines()
        .find(|line| line.contains("refresh ended") && line.contains("project=0C11"))
        .unwrap_or_else(|| panic!("no outcome line: {text}"));
    assert!(ended.contains(r#"vre_bridge.trigger="page""#), "{ended}");
    assert!(!text.contains(CANARY), "the name reached the log");
    let counted = exported.points("vre_bridge.refresh.outcomes");
    assert!(
        counted
            .iter()
            .any(|p| p.attributes.get("project").map(String::as_str) == Some("0C11")
                && p.attributes.get("trigger").map(String::as_str) == Some("page")
                && p.value == 1.0),
        "{counted:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_the_history_gets_one_row_opened_with_the_account_and_closed_by_the_report() {
    let dirs = Dirs::new();
    let (_dir, history) = kept_history();
    let (plays, gate) = Plays::gated();
    let (bridge, _) = bridge(
        &dirs,
        "0803=stage",
        vec![("0803", plays)],
        Arc::new(Recording::default()),
        HistoryState::Kept(history.clone()),
    );

    post(&bridge, REFRESH_0803).await;
    gate.reached();
    let open = rows(&history);
    gate.release();
    idle(&bridge).await;
    let closed = rows(&history);

    assert_eq!(open.len(), 1, "{open:?}");
    assert_eq!(
        (
            open[0].kind,
            open[0].trigger,
            open[0].project.as_deref(),
            open[0].account_id.as_deref(),
            open[0].ended_at
        ),
        (
            Kind::Refresh,
            Some(Trigger::Page),
            Some("0803"),
            Some("account-staff-only"),
            None
        )
    );
    assert_eq!(closed.len(), 1, "never a second row: {closed:?}");
    assert_eq!(closed[0].event_key, open[0].event_key);
    assert_eq!(
        (closed[0].outcome.as_deref(), closed[0].reason.as_deref()),
        (Some("failed"), Some("server"))
    );
    assert!(closed[0].ended_at.is_some());
}

#[tokio::test]
async fn test_a_refused_request_writes_one_refused_row_with_the_account() {
    let dirs = Dirs::new();
    let (_dir, history) = kept_history();
    let (bridge, _) = bridge(
        &dirs,
        "0803=stage",
        vec![],
        Arc::new(Recording::default()),
        HistoryState::Kept(history.clone()),
    );
    let held = Lock::try_acquire(&dirs.lock_file()).unwrap().unwrap();

    post(&bridge, REFRESH_0803).await;
    drop(held);
    post(&bridge, "/vre-bridge/projects/0868/refresh").await;

    let rows = rows(&history);
    let refused: Vec<_> = rows
        .iter()
        .map(|row| {
            (
                row.kind,
                row.project.as_deref(),
                row.reason.as_deref(),
                row.account_id.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        refused,
        [
            (
                Kind::RefreshRefused,
                Some("0868"),
                Some("not_allowlisted"),
                Some("account-staff-only")
            ),
            (
                Kind::RefreshRefused,
                Some("0803"),
                Some("lock_held"),
                Some("account-staff-only")
            ),
        ]
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_a_bridge_rebuilt_over_an_open_page_row_closes_it_as_interrupted() {
    let dirs = Dirs::new();
    let (_dir, history) = kept_history();
    let (plays, gate) = Plays::gated();
    let (first, _) = bridge(
        &dirs,
        "0803=stage",
        vec![("0803", plays)],
        Arc::new(Recording::default()),
        HistoryState::Kept(history.clone()),
    );
    post(&first, REFRESH_0803).await;
    gate.reached();
    let key = rows(&history)[0].event_key.clone().unwrap();

    let clock = Arc::new(FakeClock::at("2026-12-15T11:00:00Z"));
    let rebuilt = dirs.bridge_with(
        dirs.settings("0803=stage"),
        Arc::new(FakeVre::new(Arc::clone(&clock))),
        Arc::new(Recording::default()),
        clock,
        HistoryState::Kept(history.clone()),
    );
    rebuilt.active().start_history().await;
    assert!(history.flush(FLUSH));
    let row = history.by_key(&key).unwrap().unwrap();
    gate.release();
    idle(&first).await;

    assert_eq!(
        (row.outcome.as_deref(), row.reason.as_deref()),
        (Some("interrupted"), Some("restart"))
    );
}

#[tokio::test]
async fn test_without_a_history_the_page_refresh_runs_and_reports_the_same() {
    let dirs = Dirs::new();
    let recording = Arc::new(Recording::default());
    let (bridge, _) = bridge(&dirs, "0803=stage", vec![], recording.clone(), HistoryState::NotKept);

    post(&bridge, REFRESH_0803).await;
    idle(&bridge).await;

    let reports = recording.reports();
    assert_eq!(reports.len(), 1, "{reports:?}");
    assert_eq!(
        (reports[0].trigger, reports[0].outcome, reports[0].event_key.is_none()),
        (Trigger::Page, Outcome::Failed(FailureReason::Server), true)
    );
}

#[tokio::test]
async fn test_a_holder_dropped_after_the_next_one_took_over_leaves_its_activity() {
    let dirs = Dirs::new();
    let (bridge, _) = bridge(
        &dirs,
        "0803=stage,081C=stage",
        vec![],
        Arc::new(Recording::default()),
        HistoryState::NotKept,
    );
    let active = bridge.active();
    let lock = Arc::new(Lock::try_acquire(&dirs.lock_file()).unwrap().unwrap());
    let first = active.page_running(Arc::clone(&lock), "0803", "Lea Meier");
    let second = active.page_running(lock, "081C", "Jonas Frei");

    drop(first);
    let after_first = active.activity();
    drop(second);

    assert!(
        matches!(&after_first, Activity::Page { project, .. } if project == "081C"),
        "{after_first:?}"
    );
    assert_eq!(active.activity(), Activity::Idle);
}

// ---------------------------------------------------------------- free space and a lock that
// cannot be taken

/// Puts 0803's last write into the ledger, `sync` and `media` bytes.
fn last_write(bridge: &VreBridge, sync: u64, media: u64) {
    let sizes = Some(OnlineSizes { sync, media });
    bridge
        .active()
        .ledger
        .online("0803", Some(Online { written_at: std::time::SystemTime::now(), sizes }));
}

#[tokio::test]
async fn test_with_less_free_space_than_the_last_write_nothing_starts_and_the_page_says_why() {
    let dirs = Dirs::new();
    let (_dir, history) = kept_history();
    let (bridge, vre) = bridge(
        &dirs,
        "0803=stage",
        vec![],
        Arc::new(Recording::default()),
        HistoryState::Kept(history.clone()),
    );
    last_write(&bridge, 1, u64::MAX / 4);

    let answer = post(&bridge, REFRESH_0803).await;

    let to = "/vre-bridge?notice=no_space&project=0803";
    assert_eq!(answer, (StatusCode::SEE_OTHER, Some(to.to_owned())));
    assert!(vre.calls().is_empty(), "{:?}", vre.calls());
    assert!(Lock::try_acquire(&dirs.lock_file()).unwrap().is_some(), "the lock is free");
    let rows = rows(&history);
    let row: Vec<_> = rows
        .iter()
        .map(|row| (row.kind, row.reason.as_deref(), row.account_id.as_deref()))
        .collect();
    assert_eq!(row, [(Kind::RefreshRefused, Some("no_space"), Some("account-staff-only"))]);
    let out = body(send(&app(&bridge), "GET", to, "staff-only").await).await;
    let line = "Refresh of 0803 not started: there is not enough free space for a new copy of the project. \
                Replaced copies are deleted about an hour after a refresh; try again later.";
    assert_eq!(out.matches(line).count(), 1, "{out}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_with_room_for_the_last_write_the_refresh_starts() {
    let dirs = Dirs::new();
    let (bridge, vre) = bridge(
        &dirs,
        "0803=stage",
        vec![("0803", Plays::Fails)],
        Arc::new(Recording::default()),
        HistoryState::NotKept,
    );
    last_write(&bridge, 1, 1);

    let answer = post(&bridge, REFRESH_0803).await;
    idle(&bridge).await;

    assert_eq!(answer, (StatusCode::SEE_OTHER, Some("/vre-bridge".to_owned())));
    assert_eq!(vre.calls_of("lookup").len(), 1, "{:?}", vre.calls());
}

#[test]
fn test_lacks_space_checks_each_location_or_one_file_system_for_both() {
    let space = |free, device| Some(Space { free, total: 1_000, device });
    let last = OnlineSizes { sync: 300, media: 500 };
    for (sync, media, lacks) in [
        (space(400, 1), space(600, 2), false),
        (space(299, 1), space(600, 2), true),
        (space(400, 1), space(499, 2), true),
        // One file system takes both: 800 bytes.
        (space(799, 1), space(799, 1), true),
        (space(800, 1), space(800, 1), false),
        // A location that cannot be read is not checked.
        (None, space(600, 2), false),
        (None, None, false),
        (None, space(499, 2), true),
    ] {
        assert_eq!(lacks_space(sync, media, last), lacks, "{sync:?} {media:?}");
    }
}

#[tokio::test]
async fn test_a_lock_that_cannot_be_taken_fails_the_refresh_and_the_page_says_so() {
    let dirs = Dirs::new();
    let recording = Arc::new(Recording::default());
    let (bridge, vre) = bridge(&dirs, "0803=stage", vec![], recording.clone(), HistoryState::NotKept);
    // A directory where the lock file belongs cannot be opened for writing.
    std::fs::create_dir(dirs.lock_file()).unwrap();

    let answer = post(&bridge, REFRESH_0803).await;

    let to = "/vre-bridge?notice=failed&project=0803";
    assert_eq!(answer, (StatusCode::SEE_OTHER, Some(to.to_owned())));
    assert!(vre.calls().is_empty(), "{:?}", vre.calls());
    assert_eq!(recording.reports()[0].outcome, Outcome::Failed(FailureReason::Store));
    let out = body(send(&app(&bridge), "GET", to, "staff-only").await).await;
    let line = "Refresh of 0803 could not start. Try again in a minute; if it fails again, the operator finds \
                the cause in the log.";
    assert_eq!(out.matches(line).count(), 1, "{out}");
}
