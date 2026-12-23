use std::path::Path;
use std::sync::atomic::AtomicUsize;
use std::sync::Arc;
use std::time::Duration;

use jiff::civil::Date;
use shared_stand_in::{Provenance, TOKEN_FILE};
use vre_bridge_core::{Applied, Delta, FailureReason, Outcome, RefusalReason};
use vre_bridge_store::history::{History, Kind};
use vre_bridge_store::Lock;

use crate::activity::Activity;
use crate::clock::FakeClock;
use crate::history::HistoryState;
use crate::overrides_tests::with_stage;
use crate::refresh_tests::{public_dump, refused_dump};
use crate::test_support::{logs, Dirs, FakeVre, Plays, Recording};
use crate::web_tests::{app, kept_history, location, principal, send, status_page};
use crate::{RefreshReport, Trigger, VreBridge};

const NOW: &str = "2026-11-20T12:00:00Z";
const OLD: &str = "20261119T010000Z-0000000a";
const FLUSH: Duration = Duration::from_secs(10);

struct Started {
    bridge: Arc<VreBridge>,
    vre: Arc<FakeVre>,
    recording: Arc<Recording>,
}

fn bridge(dirs: &Dirs, allowlist: &str, plays: Vec<(&str, Plays)>, clock: FakeClock, history: HistoryState) -> Started {
    let clock = Arc::new(clock);
    let vre = plays
        .into_iter()
        .fold(FakeVre::new(Arc::clone(&clock)), |vre, (sc, plays)| vre.plays(sc, plays));
    let vre = Arc::new(vre);
    let recording = Arc::new(Recording::default());
    let bridge = dirs.bridge_with(
        with_stage(dirs.settings(allowlist)),
        vre.clone(),
        recording.clone(),
        clock,
        history,
    );
    Started { bridge: Arc::new(bridge), vre, recording }
}

fn at_now(dirs: &Dirs, allowlist: &str, plays: Vec<(&str, Plays)>) -> Started {
    bridge(dirs, allowlist, plays, FakeClock::at(NOW), HistoryState::NotKept)
}

fn ended(recording: &Recording) -> Vec<(String, Outcome, Trigger)> {
    recording
        .reports()
        .into_iter()
        .map(|RefreshReport { project, outcome, trigger, .. }| (project, outcome, trigger))
        .collect()
}

fn of_0803(outcome: Outcome) -> Vec<(String, Outcome, Trigger)> {
    vec![("0803".to_owned(), outcome, Trigger::Start)]
}

async fn until(what: &str, holds: impl Fn() -> bool) {
    for _ in 0..1_000 {
        if holds() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("never: {what}");
}

fn rows(history: &History) -> Vec<(Kind, Option<String>, Option<Trigger>)> {
    assert!(history.flush(FLUSH));
    let rows = history.recent(NOW.parse().unwrap(), 100).unwrap();
    rows.into_iter().map(|row| (row.kind, row.project, row.trigger)).collect()
}

#[tokio::test]
async fn test_projects_whose_tokens_match_are_neither_asked_for_nor_reported() {
    let dirs = Dirs::new();
    let (_dir, history) = kept_history();
    for shortcode in ["0803", "0804"] {
        dirs.seed_matching(shortcode, OLD);
    }
    let started = bridge(
        &dirs,
        "0803=prod,0804=prod",
        vec![],
        FakeClock::at(NOW),
        HistoryState::Kept(history.clone()),
    );
    let before = dirs.token_bytes("0803");

    started.bridge.active().start_refresh().await;

    assert!(started.vre.calls().is_empty(), "{:?}", started.vre.calls());
    assert!(started.recording.reports().is_empty());
    assert!(rows(&history).is_empty());
    assert_eq!(dirs.token_bytes("0803"), before);
}

#[tokio::test]
async fn test_each_mismatch_refreshes_its_project_once_and_leaves_the_matching_one_alone() {
    type Change = fn(&mut Provenance);
    let changes: [(&str, Change); 4] = [
        ("transformation version", |p| p.transformation_version -= 1),
        ("format version", |p| p.interim_format_version += 1),
        ("inputs digest", |p| p.inputs_digest = format!("sha256:{}", "1".repeat(64))),
        ("server", |p| p.server = "stage".to_owned()),
    ];
    for (what, change) in changes {
        let dirs = Dirs::new();
        let (_dir, history) = kept_history();
        let started = bridge(
            &dirs,
            "0803=prod,0804=prod",
            vec![("0803", Plays::Dump(public_dump()))],
            FakeClock::at(NOW),
            HistoryState::Kept(history.clone()),
        );
        for root in [dirs.sync.path(), dirs.media.path()] {
            dirs.seed_with(root, "0803", OLD, change);
        }
        dirs.seed_matching("0804", OLD);

        started.bridge.active().start_refresh().await;

        assert_eq!(ended(&started.recording), of_0803(Outcome::Refreshed), "{what}");
        assert!(started.vre.calls().iter().all(|call| call.project == "0803"), "{what}");
        assert_eq!(
            rows(&history),
            [(Kind::Refresh, Some("0803".to_owned()), Some(Trigger::Start))],
            "{what}"
        );
        started.bridge.active().start_refresh().await;
        assert_eq!(started.recording.reports().len(), 1, "{what}: it matches now");
    }
}

#[tokio::test]
async fn test_a_missing_or_unreadable_token_refreshes_the_project() {
    let break_token = |root: &Path| std::fs::write(root.join("0803").join(TOKEN_FILE), "{").unwrap();
    let remove_token = |root: &Path| std::fs::remove_file(root.join("0803").join(TOKEN_FILE)).unwrap();
    for (what, damage) in [
        ("broken", &break_token as &dyn Fn(&Path)),
        ("missing in one", &remove_token),
    ] {
        let dirs = Dirs::new();
        let started = at_now(&dirs, "0803=prod", vec![("0803", Plays::Dump(public_dump()))]);
        dirs.seed_matching("0803", OLD);
        damage(dirs.sync.path());

        started.bridge.active().start_refresh().await;

        assert_eq!(ended(&started.recording), of_0803(Outcome::Refreshed), "{what}");
    }
}

#[tokio::test]
async fn test_a_project_never_refreshed_is_refreshed() {
    let dirs = Dirs::new();
    let started = at_now(&dirs, "0803=prod", vec![("0803", Plays::Dump(public_dump()))]);

    started.bridge.active().start_refresh().await;

    assert_eq!(ended(&started.recording), of_0803(Outcome::Refreshed));
    assert!(dirs.token_bytes("0803").0.is_some());
}

#[tokio::test]
async fn test_unreadable_inputs_count_as_outdated_so_the_failure_is_reported() {
    let dirs = Dirs::new();
    let started = at_now(&dirs, "0803=prod", vec![]);
    dirs.seed_matching("0803", OLD);
    std::fs::remove_dir_all(dirs.inputs.path()).unwrap();

    started.bridge.active().start_refresh().await;

    assert_eq!(ended(&started.recording), of_0803(Outcome::Failed(FailureReason::Inputs)));
    assert!(started.vre.calls().is_empty());
}

#[tokio::test]
async fn test_a_refused_or_failed_refresh_leaves_the_tokens_and_reports_its_outcome() {
    for (plays, outcome) in [
        (Plays::Dump(refused_dump(1)), Outcome::Refused(RefusalReason::PublicGuard)),
        (Plays::Fails, Outcome::Failed(FailureReason::Server)),
    ] {
        let dirs = Dirs::new();
        let started = at_now(&dirs, "0803=prod", vec![("0803", plays)]);
        for root in [dirs.sync.path(), dirs.media.path()] {
            dirs.seed_with(root, "0803", OLD, |p| p.transformation_version -= 1);
        }
        let before = dirs.token_bytes("0803");

        started.bridge.active().start_refresh().await;

        assert_eq!(ended(&started.recording), of_0803(outcome));
        assert_eq!(dirs.token_bytes("0803"), before);
        for root in [dirs.sync.path(), dirs.media.path()] {
            assert!(root.join("0803").join(OLD).is_dir());
        }
    }
}

#[tokio::test]
async fn test_a_busy_export_slot_is_retried_and_then_failed() {
    for (plays, exports, outcome) in [
        (Plays::BusyThenDump(AtomicUsize::new(1), public_dump()), 2, Outcome::Refreshed),
        (Plays::Busy, 4, Outcome::Failed(FailureReason::Busy)),
    ] {
        let dirs = Dirs::new();
        let started = at_now(&dirs, "0803=prod", vec![("0803", plays)]);

        started.bridge.active().start_refresh().await;

        let asked = started.vre.calls_of("export");
        assert_eq!(asked.len(), exports);
        assert_eq!(asked[1].1 - asked[0].1, jiff::SignedDuration::from_mins(20));
        assert_eq!(ended(&started.recording), of_0803(outcome));
    }
}

fn cut_short(dirs: &Dirs) -> u32 {
    Lock::try_acquire(&dirs.lock_file()).unwrap().unwrap().starts_cut_short()
}

async fn start_cut_short(dirs: &Dirs) -> usize {
    let (clock, mut sleeps) = FakeClock::gated(NOW);
    let started = bridge(dirs, "0803=prod", vec![("0803", Plays::Busy)], clock, HistoryState::NotKept);
    let run = tokio::spawn({
        let bridge = Arc::clone(&started.bridge);
        async move { bridge.active().start_refresh().await }
    });
    tokio::select! {
        slept = sleeps.recv() => { slept.expect("the run waits to retry"); }
        () = tokio::time::sleep(Duration::from_secs(10)) => panic!("the run never waited"),
    }
    run.abort();
    assert!(run.await.unwrap_err().is_cancelled());
    started.vre.calls_of("export").len()
}

#[tokio::test]
async fn test_after_three_runs_cut_short_one_is_skipped_and_the_next_tries_again() {
    let dirs = Dirs::new();
    for count in 1..=3 {
        assert_eq!(start_cut_short(&dirs).await, 1);
        assert_eq!(cut_short(&dirs), count);
    }

    let skipped = at_now(&dirs, "0803=prod", vec![("0803", Plays::Dump(public_dump()))]);
    skipped.bridge.active().start_refresh().await;

    assert!(skipped.vre.calls().is_empty());
    assert!(skipped.recording.reports().is_empty());
    assert_eq!(skipped.bridge.active().activity(), Activity::Idle);
    assert!(String::from_utf8_lossy(&logs().lock().unwrap()).contains("the refresh at start is skipped"));
    assert_eq!(cut_short(&dirs), 0);

    let again = at_now(&dirs, "0803=prod", vec![("0803", Plays::Dump(public_dump()))]);
    again.bridge.active().start_refresh().await;

    assert_eq!(ended(&again.recording), of_0803(Outcome::Refreshed));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_a_project_that_ends_every_run_does_not_keep_the_projects_after_it_from_being_refreshed() {
    let dirs = Dirs::new();
    let mut looked_up = Vec::new();
    for _ in 0..3 {
        let (ends_the_run, gate) = Plays::gated();
        let started = at_now(
            &dirs,
            "0801=prod,0802=prod,0803=prod",
            vec![
                ("0801", ends_the_run),
                ("0802", Plays::Dump(public_dump())),
                ("0803", Plays::Dump(public_dump())),
            ],
        );
        let run = tokio::spawn({
            let bridge = Arc::clone(&started.bridge);
            async move { bridge.active().start_refresh().await }
        });
        gate.reached();
        run.abort();
        assert!(run.await.unwrap_err().is_cancelled());
        gate.release();
        until("the project that ended the run let go of the lock", || {
            Lock::try_acquire(&dirs.lock_file()).unwrap().is_some()
        })
        .await;
        let lookups = started.vre.calls_of("lookup");
        looked_up.push(lookups.into_iter().map(|(project, _)| project).collect::<Vec<_>>());
    }

    assert_eq!(looked_up, [vec!["0801"], vec!["0802", "0803", "0801"], vec!["0801"]]);
    for refreshed in ["0802", "0803"] {
        assert!(dirs.token_bytes(refreshed).0.is_some(), "{refreshed}");
    }
}

#[tokio::test]
async fn test_a_run_that_ends_clears_the_count_whatever_its_outcomes() {
    for plays in [Plays::Dump(public_dump()), Plays::Fails] {
        let dirs = Dirs::new();
        start_cut_short(&dirs).await;
        start_cut_short(&dirs).await;
        let started = at_now(&dirs, "0803=prod", vec![("0803", plays)]);

        started.bridge.active().start_refresh().await;

        assert_eq!(started.recording.reports().len(), 1);
        assert_eq!(cut_short(&dirs), 0);
    }
}

#[tokio::test]
async fn test_a_start_with_nothing_to_refresh_clears_the_count() {
    let dirs = Dirs::new();
    start_cut_short(&dirs).await;
    dirs.seed_matching("0803", OLD);

    at_now(&dirs, "0803=prod", vec![]).bridge.active().start_refresh().await;

    assert_eq!(cut_short(&dirs), 0);
}

#[tokio::test]
async fn test_a_start_record_that_cannot_be_written_does_not_stop_the_run() {
    let dirs = Dirs::new();
    let mut record = dirs.lock_file().into_os_string();
    record.push(".start");
    std::fs::create_dir(&record).unwrap();
    let started = at_now(&dirs, "0803=prod", vec![("0803", Plays::Dump(public_dump()))]);

    started.bridge.active().start_refresh().await;

    assert_eq!(ended(&started.recording), of_0803(Outcome::Refreshed));
}

#[tokio::test]
async fn test_start_returns_with_the_lock_held_and_the_refresh_runs_after_the_release() {
    let dirs = Dirs::new();
    let (clock, mut sleeps) = FakeClock::gated(NOW);
    let plays = vec![("0803", Plays::Dump(public_dump()))];
    let started = bridge(&dirs, "0803=prod", plays, clock, HistoryState::NotKept);
    let held = Lock::try_acquire(&dirs.lock_file()).unwrap().unwrap();

    started.bridge.start();
    sleeps.recv().await.expect("the nightly run is scheduled meanwhile");
    assert!(started.vre.calls().is_empty());
    drop(held);
    until("a report", || !started.recording.reports().is_empty()).await;

    assert_eq!(ended(&started.recording), of_0803(Outcome::Refreshed));
}

#[tokio::test]
async fn test_a_project_its_holder_refreshed_meanwhile_is_left_alone() {
    let dirs = Dirs::new();
    let started = at_now(&dirs, "0803=prod", vec![]);
    let held = Lock::try_acquire(&dirs.lock_file()).unwrap().unwrap();
    let refresh = tokio::spawn({
        let bridge = Arc::clone(&started.bridge);
        async move { bridge.active().start_refresh().await }
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    dirs.seed_matching("0803", OLD);
    drop(held);

    refresh.await.unwrap();

    assert!(started.vre.calls().is_empty());
    assert!(started.recording.reports().is_empty());
}

#[tokio::test]
async fn test_the_allowlist_is_the_effective_one_when_the_lock_is_free() {
    let dirs = Dirs::new();
    let started = at_now(&dirs, "0803=prod", vec![("0803", Plays::Fails), ("0804", Plays::Fails)]);
    dirs.seed_matching("0803", OLD);
    let held = Lock::try_acquire(&dirs.lock_file()).unwrap().unwrap();
    let refresh = tokio::spawn({
        let bridge = Arc::clone(&started.bridge);
        async move { bridge.active().start_refresh().await }
    });
    let add = Delta::Add { shortcode: "0804".to_owned(), server: "prod".to_owned() };
    let applied = started.bridge.active().apply(&add, &principal("staff-only")).await;
    assert!(matches!(applied, Ok(Applied::Changed(_))));
    drop(held);

    refresh.await.unwrap();

    let reported: Vec<_> = started.recording.outcomes();
    assert_eq!(reported, [("0804".to_owned(), "failed")]);
}

#[tokio::test]
async fn test_a_nightly_run_due_while_the_refresh_at_start_retries_runs_after_it() {
    let dirs = Dirs::new();
    let night: Date = "2026-11-20".parse().unwrap();
    let (clock, mut sleeps) = FakeClock::gated("2026-11-20T00:50:00Z");
    let clock = Arc::new(clock);
    let plays = Plays::BusyThenDump(AtomicUsize::new(2), public_dump());
    let vre = Arc::new(FakeVre::new(Arc::clone(&clock)).plays("0803", plays));
    let recording = Arc::new(Recording::default());
    let mut settings = dirs.settings("0803=prod");
    settings.dump_retries = 1;
    let bridge = dirs.bridge(settings, vre, recording.clone(), clock.clone());

    bridge.start();
    let mut slept = [sleeps.recv().await.unwrap(), sleeps.recv().await.unwrap()].map(shared_instant::utc_millis);
    slept.sort();
    assert_eq!(slept, ["2026-11-20T01:00:00.000Z", "2026-11-20T01:10:00.000Z"]);
    clock.release(2);
    let next = sleeps.recv().await.unwrap();

    assert_eq!(shared_instant::utc_millis(next), "2026-11-21T01:00:00.000Z");
    assert_eq!(
        ended(&recording),
        [
            ("0803".to_owned(), Outcome::Failed(FailureReason::Busy), Trigger::Start),
            ("0803".to_owned(), Outcome::Refreshed, Trigger::Nightly),
        ]
    );
    let lock = Lock::try_acquire(&dirs.lock_file()).unwrap().unwrap();
    assert!(lock.nightly_done_on(night));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_the_status_page_shows_it_running_without_refresh_buttons_and_then_idle() {
    let dirs = Dirs::new();
    let (plays, gate) = Plays::gated();
    let started = at_now(&dirs, "0803=prod", vec![("0803", plays)]);
    let refresh = tokio::spawn({
        let bridge = Arc::clone(&started.bridge);
        async move { bridge.active().start_refresh().await }
    });

    gate.reached();
    let out = status_page(&started.bridge).await;
    let asked = send(&app(&started.bridge), "POST", "/vre-bridge/projects/0803/refresh", "staff-only").await;
    gate.release();
    refresh.await.unwrap();

    assert!(
        out.contains("Refresh after the bridge's start, running since 12:00 UTC, now at 0803."),
        "{out}"
    );
    assert!(out.contains("Refreshing"), "{out}");
    assert!(!out.contains(">Refresh</button>"), "{out}");
    assert_eq!(location(&asked), Some("/vre-bridge?notice=lock_held&project=0803"));
    assert_eq!(started.bridge.active().activity(), Activity::Idle);
}

const SKIPPED: &str = "The refresh at the bridge's start was skipped";

/// A bridge whose refresh at start was skipped, after three cut short.
async fn skipped(dirs: &Dirs, allowlist: &str, plays: Vec<(&str, Plays)>) -> Started {
    for _ in 0..3 {
        start_cut_short(dirs).await;
    }
    let skipped = at_now(dirs, allowlist, plays);
    skipped.bridge.active().start_refresh().await;
    assert!(skipped.vre.calls().is_empty());
    skipped
}

/// The status page's notice of a skipped refresh at start, `None` when it shows none.
async fn notice(bridge: &VreBridge) -> Option<String> {
    let out = status_page(bridge).await;
    let from = &out[out.find(SKIPPED)?..];
    Some(from[..from.find("</div>").unwrap()].to_owned())
}

#[tokio::test]
async fn test_a_skipped_run_shows_a_notice_naming_the_outdated_projects_and_what_to_do() {
    let dirs = Dirs::new();
    dirs.seed_matching("0804", OLD);
    let skipped = skipped(&dirs, "0803=prod,0804=prod,0805=prod", vec![]).await;
    let _held = Lock::try_acquire(&dirs.lock_file()).unwrap().unwrap();

    let shown = notice(&skipped.bridge).await.unwrap();

    assert!(shown.contains("0803, 0805"), "{shown}");
    assert!(!shown.contains("0804"), "{shown}");
    assert!(shown.contains("the last three did not finish"), "{shown}");
    assert!(shown.contains("wait for the nightly run"), "{shown}");
}

#[tokio::test]
async fn test_a_run_that_is_not_skipped_shows_no_notice_even_when_its_refresh_failed() {
    for plays in [Plays::Dump(public_dump()), Plays::Fails] {
        let dirs = Dirs::new();
        let started = at_now(&dirs, "0803=prod", vec![("0803", plays)]);

        started.bridge.active().start_refresh().await;

        assert_eq!(started.recording.reports().len(), 1);
        assert_eq!(notice(&started.bridge).await, None);
    }
}

#[tokio::test]
async fn test_the_notice_names_a_project_until_the_nightly_run_has_refreshed_it() {
    let dirs = Dirs::new();
    let plays = vec![("0803", Plays::Dump(public_dump())), ("0804", Plays::Fails)];
    let skipped = skipped(&dirs, "0803=prod,0804=prod", plays).await;

    skipped.bridge.active().nightly_run("2026-11-20".parse().unwrap()).await;

    assert_eq!(skipped.recording.reports().len(), 2);
    let shown = notice(&skipped.bridge).await.unwrap();
    assert!(shown.contains("0804") && !shown.contains("0803"), "{shown}");

    dirs.seed_matching("0804", OLD);
    assert_eq!(notice(&skipped.bridge).await, None);
}

#[tokio::test]
async fn test_a_page_refresh_or_the_operators_in_another_process_ends_the_notice() {
    for from_the_page in [true, false] {
        let dirs = Dirs::new();
        let skipped = skipped(&dirs, "0803=prod", vec![("0803", Plays::Dump(public_dump()))]).await;
        assert!(notice(&skipped.bridge).await.is_some());

        if from_the_page {
            let asked = send(&app(&skipped.bridge), "POST", "/vre-bridge/projects/0803/refresh", "staff-only").await;
            assert_eq!(location(&asked), Some("/vre-bridge"));
            until("a report", || !skipped.recording.reports().is_empty()).await;
        } else {
            let other_process = at_now(&dirs, "0803=prod", vec![("0803", Plays::Dump(public_dump()))]);
            other_process.bridge.operator_refresh("0803").await;
        }

        assert_eq!(notice(&skipped.bridge).await, None, "from the page: {from_the_page}");
    }
}

#[tokio::test]
async fn test_the_notice_does_not_name_a_project_taken_off_the_allowlist() {
    let dirs = Dirs::new();
    let skipped = skipped(&dirs, "0803=prod,0804=prod", vec![]).await;
    dirs.seed_matching("0804", OLD);
    assert!(notice(&skipped.bridge).await.is_some());

    let remove = Delta::Remove { shortcode: "0803".to_owned() };
    let applied = skipped.bridge.active().apply(&remove, &principal("staff-only")).await;

    assert!(matches!(applied, Ok(Applied::Changed(_))));
    assert_eq!(notice(&skipped.bridge).await, None);
}

#[tokio::test]
async fn test_a_project_refreshed_since_is_not_named_again_when_an_override_moves_it() {
    let dirs = Dirs::new();
    let skipped = skipped(&dirs, "0803=prod", vec![("0803", Plays::Dump(public_dump()))]).await;
    let active = skipped.bridge.active();
    active.nightly_run("2026-11-20".parse().unwrap()).await;
    assert_eq!(skipped.recording.outcomes(), [("0803".to_owned(), "refreshed")]);

    let to_stage = Delta::Server { shortcode: "0803".to_owned(), server: "stage".to_owned() };
    let applied = active.apply(&to_stage, &principal("staff-only")).await;

    assert!(matches!(applied, Ok(Applied::Changed(_))));
    assert_eq!(notice(&skipped.bridge).await, None);
}

#[tokio::test]
async fn test_the_start_after_a_skipped_one_shows_no_notice() {
    let dirs = Dirs::new();
    drop(skipped(&dirs, "0803=prod", vec![]).await);
    let next = at_now(&dirs, "0803=prod", vec![("0803", Plays::Fails)]);

    next.bridge.active().start_refresh().await;

    assert_eq!(ended(&next.recording), of_0803(Outcome::Failed(FailureReason::Server)));
    assert_eq!(notice(&next.bridge).await, None);
}
