//! One nightly run over a fake `Vre` and a fake clock: once per local date, its order, the busy
//! projects' retries, removal, and one project's failure leaving the others.

use std::process::ExitCode;
use std::sync::Arc;

use jiff::civil::Date;
use jiff::{SignedDuration, Timestamp};
use vre_bridge_core::{Applied, Delta, FailureReason, Outcome};
use vre_bridge_ports::{Groups, Principal};

use crate::clock::FakeClock;
use crate::refresh_tests::public_dump;
use crate::test_support::{lines_of, Dirs, FakeVre, Plays, Recording};
use crate::{VreBridge, EXIT_LOCKED};

const NOW: &str = "2026-11-20T01:00:00Z";
const OLD: &str = "20261119T010000Z-0000000a";
const OLDER: &str = "20261118T010000Z-0000000b";

fn utc(rfc3339: &str) -> Timestamp {
    rfc3339.parse().unwrap()
}

fn minutes(n: i64) -> Timestamp {
    utc(NOW) + SignedDuration::from_mins(n)
}

/// The local date of [`NOW`] in Zurich.
fn today() -> Date {
    "2026-11-20".parse().unwrap()
}

fn tomorrow() -> Date {
    "2026-11-21".parse().unwrap()
}

fn add(shortcode: &str, server: &str) -> Delta {
    Delta::Add { shortcode: shortcode.to_owned(), server: server.to_owned() }
}

fn remove(shortcode: &str) -> Delta {
    Delta::Remove { shortcode: shortcode.to_owned() }
}

fn member() -> Principal {
    Principal {
        account_id: "account-staff".to_owned(),
        display_name: "A Member".to_owned(),
        groups: Groups::default(),
        signed_out_at: std::time::SystemTime::now(),
    }
}

/// The projects looked up, in order.
fn looked_up(vre: &FakeVre) -> Vec<String> {
    vre.calls_of("lookup").into_iter().map(|(project, _)| project).collect()
}

/// A bridge over `dirs` with `allowlist`, a free-running clock at [`NOW`] and the fake VRE
/// `vre(clock)` builds.
fn bridge(
    dirs: &Dirs,
    allowlist: &str,
    vre: impl FnOnce(Arc<FakeClock>) -> FakeVre,
) -> (VreBridge, Arc<FakeVre>, Arc<FakeClock>, Arc<Recording>) {
    let clock = Arc::new(FakeClock::at(NOW));
    let vre = Arc::new(vre(Arc::clone(&clock)));
    let recording = Arc::new(Recording::default());
    let bridge = dirs.bridge(dirs.settings(allowlist), vre.clone(), recording.clone(), clock.clone());
    (bridge, vre, clock, recording)
}

#[tokio::test]
async fn test_two_runs_on_one_local_date_make_one_run() {
    let dirs = Dirs::new();
    let (bridge, vre, _, recording) = bridge(&dirs, "0803=prod", FakeVre::new);

    bridge.active().nightly_run(today()).await;
    bridge.active().nightly_run(today()).await;

    assert_eq!(vre.calls_of("lookup").len(), 1);
    assert_eq!(recording.outcomes(), [("0803".to_owned(), "failed")]);
}

#[tokio::test]
async fn test_the_run_sweeps_recovers_and_removes_before_the_first_project() {
    let dirs = Dirs::new();
    // A dump directory a killed process left.
    let leftover = dirs.work.path().join("vre-bridge-dump-x");
    std::fs::create_dir(&leftover).unwrap();
    std::fs::write(leftover.join("dump.zip"), "admin.nq").unwrap();
    // 0804's tokens diverge, as a refresh cut short between its two renames leaves them.
    dirs.seed(dirs.sync.path(), "0804", OLD);
    dirs.seed(dirs.media.path(), "0804", OLDER);
    // 0A01 left the allowlist with tokens, 0A02 without.
    dirs.seed(dirs.sync.path(), "0A01", OLD);
    dirs.seed(dirs.media.path(), "0A01", OLD);
    std::fs::create_dir_all(dirs.sync.path().join("0A02").join(OLD)).unwrap();

    let check = {
        let (sync, media) = (dirs.sync.path().to_owned(), dirs.media.path().to_owned());
        let leftover = leftover.clone();
        move || {
            assert!(!leftover.exists(), "not swept");
            let token = |root: &std::path::Path, sc: &str| std::fs::read(root.join(sc).join(".ready")).ok();
            assert_eq!(token(&media, "0804"), token(&sync, "0804"), "not recovered");
            assert!(
                token(&sync, "0A01").is_none() && token(&media, "0A01").is_none(),
                "not withdrawn"
            );
            assert!(!sync.join("0A02").exists(), "not deleted");
        }
    };
    let (bridge, vre, _, recording) = bridge(&dirs, "0803=prod,0804=prod", |clock| {
        FakeVre::new(clock).plays("0803", Plays::Checks(Box::new(check)))
    });

    bridge.active().nightly_run(today()).await;

    assert_eq!(vre.calls_of("lookup")[0].0, "0803");
    assert_eq!(
        recording.outcomes(),
        [
            ("0A01".to_owned(), "removed"),
            ("0803".to_owned(), "failed"),
            ("0804".to_owned(), "failed"),
        ]
    );
}

#[tokio::test]
async fn test_a_busy_project_is_retried_after_the_wait_then_failed() {
    let dirs = Dirs::new();
    let (bridge, vre, clock, recording) =
        bridge(&dirs, "0803=prod", |clock| FakeVre::new(clock).plays("0803", Plays::Busy));

    bridge.active().nightly_run(today()).await;

    // The defaults: 3 retries, 20 minutes apart.
    let exports: Vec<_> = vre.calls_of("export").into_iter().map(|(_, at)| at).collect();
    assert_eq!(exports, [minutes(0), minutes(20), minutes(40), minutes(60)]);
    assert_eq!(clock.slept(), [minutes(20), minutes(40), minutes(60)]);
    let reports = recording.reports();
    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0].outcome, Outcome::Failed(FailureReason::Busy));
    assert_eq!(reports[0].trigger, crate::Trigger::Nightly);
}

#[tokio::test]
async fn test_the_retry_queue_sleeps_to_the_earliest_and_retries_only_the_projects_due() {
    let dirs = Dirs::new();
    let mut settings = dirs.settings("0803=prod,0804=prod");
    settings.dump_retries = 2;
    let clock = Arc::new(FakeClock::at(NOW));
    // Each lookup of 0804 takes 10 minutes, so the two projects fall due at different times.
    let vre = Arc::new(
        FakeVre::new(Arc::clone(&clock))
            .plays("0803", Plays::Busy)
            .plays("0804", Plays::Busy)
            .lookup_takes("0804", SignedDuration::from_mins(10)),
    );
    let recording = Arc::new(Recording::default());
    let bridge = dirs.bridge(settings, vre.clone(), recording.clone(), clock.clone());

    bridge.active().nightly_run(today()).await;

    let exports = vre.calls_of("export");
    let expected = [
        ("0803", minutes(0)),
        ("0804", minutes(10)),
        ("0803", minutes(20)),
        ("0804", minutes(40)),
        ("0803", minutes(40)),
        ("0804", minutes(70)),
    ];
    assert_eq!(exports, expected.map(|(sc, at)| (sc.to_owned(), at)));
    // At 40 minutes 0803 is due without a sleep: 0804's lookup moved the clock there.
    assert_eq!(clock.slept(), [minutes(20), minutes(30), minutes(60)]);
    assert_eq!(
        recording.outcomes(),
        [("0803".to_owned(), "failed"), ("0804".to_owned(), "failed")]
    );
}

#[tokio::test]
async fn test_an_operator_refresh_between_retries_finds_the_lock_held() {
    let dirs = Dirs::new();
    let mut settings = dirs.settings("0803=prod");
    settings.dump_retries = 1;
    let (clock, mut sleeps) = FakeClock::gated(NOW);
    let clock = Arc::new(clock);
    let vre = Arc::new(FakeVre::new(Arc::clone(&clock)).plays("0803", Plays::Busy));
    let recording = Arc::new(Recording::default());
    let bridge = Arc::new(dirs.bridge(settings, vre.clone(), recording.clone(), clock.clone()));
    let run = tokio::spawn({
        let bridge = Arc::clone(&bridge);
        async move { bridge.active().nightly_run(today()).await }
    });

    assert_eq!(sleeps.recv().await, Some(minutes(20)));
    assert_eq!(bridge.operator_refresh("0803").await, ExitCode::from(EXIT_LOCKED));
    clock.release(1);
    run.await.unwrap();

    assert_eq!(vre.calls_of("export").len(), 2);
    assert_eq!(recording.outcomes(), [("0803".to_owned(), "failed")]);
}

#[tokio::test]
async fn test_one_project_failing_leaves_the_next_one_refreshed() {
    let dirs = Dirs::new();
    let (bridge, _, _, recording) = bridge(&dirs, "0802=prod,0803=prod", |clock| {
        FakeVre::new(clock)
            .plays("0802", Plays::Fails)
            .plays("0803", Plays::Dump(public_dump()))
    });

    bridge.active().nightly_run(today()).await;

    assert_eq!(
        recording.outcomes(),
        [("0802".to_owned(), "failed"), ("0803".to_owned(), "refreshed")]
    );
    let (sync, media) = dirs.token_bytes("0803");
    assert!(sync.is_some() && sync == media);
}

#[tokio::test]
async fn test_a_panicking_refresh_fails_its_project_and_the_next_one_is_refreshed() {
    let dirs = Dirs::new();
    let (bridge, _, _, recording) = bridge(&dirs, "0802=prod,0803=prod", |clock| {
        FakeVre::new(clock)
            .plays("0802", Plays::Panics)
            .plays("0803", Plays::Dump(public_dump()))
    });

    bridge.active().nightly_run(today()).await;

    let reports = recording.reports();
    assert_eq!(reports.len(), 2);
    assert_eq!(reports[0].outcome, Outcome::Failed(FailureReason::Internal));
    assert!(reports.iter().all(|r| r.trigger == crate::Trigger::Nightly), "{reports:?}");
    assert_eq!((reports[1].project.as_str(), reports[1].outcome), ("0803", Outcome::Refreshed));
}

#[tokio::test]
async fn test_a_removal_is_reported_as_removed_and_logged_at_warning_level() {
    let dirs = Dirs::new();
    dirs.seed(dirs.sync.path(), "0A11", OLD);
    dirs.seed(dirs.media.path(), "0A11", OLD);
    let (bridge, vre, _, recording) = bridge(&dirs, "0803=prod", FakeVre::new);

    bridge.active().nightly_run(today()).await;

    let removed: Vec<_> = recording.reports().into_iter().filter(|r| r.project == "0A11").collect();
    assert_eq!(removed.len(), 1);
    assert_eq!((removed[0].outcome, removed[0].server.as_ref()), (Outcome::Removed, None));
    assert_eq!(removed[0].trigger, crate::Trigger::Nightly);
    assert_eq!(dirs.token_bytes("0A11"), (None, None));
    assert!(dirs.sync.path().join("0A11").join(OLD).exists(), "the data goes in a later run");
    let lines = lines_of("0A11");
    assert!(
        lines
            .iter()
            .any(|l| l.contains("WARN") && l.contains("withdrawn") && l.contains("outcome=\"removed\"")),
        "{lines:#?}"
    );
    // A shortcode not on the allowlist is never asked for.
    assert!(vre.calls().iter().all(|call| call.project == "0803"));
}

#[tokio::test]
async fn test_the_run_reports_what_is_online_after_recovery() {
    let dirs = Dirs::new();
    dirs.seed(dirs.sync.path(), "0803", OLD);
    dirs.seed(dirs.media.path(), "0803", OLD);
    let (bridge, _, _, recording) = bridge(&dirs, "0803=prod", FakeVre::new);

    bridge.active().nightly_run(today()).await;

    assert_eq!(recording.online_reports(), [("0803".to_owned(), true)]);
}

#[tokio::test]
async fn test_a_failed_removal_is_reported_as_failed_with_no_server() {
    use std::os::unix::fs::PermissionsExt as _;
    let dirs = Dirs::new();
    dirs.seed(dirs.sync.path(), "0A11", OLD);
    dirs.seed(dirs.media.path(), "0A11", OLD);
    let project = dirs.sync.path().join("0A11");
    std::fs::set_permissions(&project, std::fs::Permissions::from_mode(0o555)).unwrap();
    let (bridge, _, _, recording) = bridge(&dirs, "0803=prod", FakeVre::new);

    bridge.active().nightly_run(today()).await;

    std::fs::set_permissions(&project, std::fs::Permissions::from_mode(0o755)).unwrap();
    let removed: Vec<_> = recording.reports().into_iter().filter(|r| r.project == "0A11").collect();
    assert_eq!(removed.len(), 1);
    assert_eq!(
        (removed[0].outcome, removed[0].server.as_ref()),
        (Outcome::Failed(FailureReason::Store), None)
    );
    assert!(dirs.token_bytes("0A11").0.is_some(), "the token stays");
}

#[tokio::test]
async fn test_an_empty_allowlist_removes_nothing() {
    let dirs = Dirs::new();
    dirs.seed(dirs.sync.path(), "0A12", OLD);
    dirs.seed(dirs.media.path(), "0A12", OLD);
    let before = dirs.token_bytes("0A12");
    let (bridge, vre, _, recording) = bridge(&dirs, "", FakeVre::new);

    bridge.active().nightly_run(today()).await;

    assert_eq!(dirs.token_bytes("0A12"), before);
    assert!(vre.calls().is_empty());
    assert!(recording.reports().is_empty());
}

#[tokio::test]
async fn test_an_override_applied_mid_run_acts_at_the_next_run() {
    let dirs = Dirs::new();
    let mut settings = dirs.settings("0803=prod");
    settings.dump_retries = 1;
    let (clock, mut sleeps) = FakeClock::gated(NOW);
    let clock = Arc::new(clock);
    let vre = Arc::new(FakeVre::new(Arc::clone(&clock)).plays("0803", Plays::Busy));
    let bridge = Arc::new(dirs.bridge(settings, vre.clone(), Arc::new(Recording::default()), clock.clone()));
    let run = tokio::spawn({
        let bridge = Arc::clone(&bridge);
        async move { bridge.active().nightly_run(today()).await }
    });

    assert_eq!(sleeps.recv().await, Some(minutes(20)));
    let active = bridge.active();
    assert!(matches!(
        active.apply(&add("0854", "prod"), &member()).await,
        Ok(Applied::Changed(_))
    ));
    assert!(matches!(
        active.apply(&remove("0803"), &member()).await,
        Ok(Applied::Changed(_))
    ));
    clock.release(1);
    run.await.unwrap();

    // The running one retried 0803 and never asked for 0854.
    assert_eq!(looked_up(&vre), ["0803", "0803"]);
    active.nightly_run(tomorrow()).await;
    assert_eq!(looked_up(&vre), ["0803", "0803", "0854"]);
}

#[tokio::test]
async fn test_a_project_removed_by_override_leaves_the_ledger_at_the_next_run() {
    let dirs = Dirs::new();
    // 0854 has nothing online, so its removal withdraws nothing and reports no `removed`.
    let (bridge, _, _, _) = bridge(&dirs, "0803=prod,0854=prod", FakeVre::new);
    let active = bridge.active();
    active.nightly_run(today()).await;
    assert!(active.ledger.get("0854").is_some());

    assert!(matches!(
        active.apply(&remove("0854"), &member()).await,
        Ok(Applied::Changed(_))
    ));
    active.nightly_run(tomorrow()).await;

    assert_eq!(active.ledger.get("0854"), None);
    assert!(active.ledger.get("0803").is_some());
}

#[tokio::test]
async fn test_a_listed_change_without_another_output_is_written_on_every_day_but_a_sunday() {
    let dirs = Dirs::new();
    let (bridge, vre, _, recording) = bridge(&dirs, "0803=prod", |clock| {
        FakeVre::new(clock).plays("0803", Plays::Dump(public_dump()))
    });
    for (date, outcome) in [
        ("2026-11-22", "refreshed"),
        ("2026-11-28", "refreshed"),
        ("2026-11-29", "unchanged"),
        ("2026-11-30", "refreshed"),
    ] {
        let before = dirs.token_bytes("0803");
        let exports = vre.calls_of("export").len();

        bridge.active().nightly_run(date.parse().unwrap()).await;

        assert_eq!(recording.outcomes().last().unwrap().1, outcome, "{date}");
        assert_eq!(dirs.token_bytes("0803") == before, outcome == "unchanged", "{date}");
        assert_eq!(vre.calls_of("export").len(), exports + 1, "{date}");
    }
}

#[tokio::test]
async fn test_a_page_or_operators_refresh_on_a_sunday_writes_the_same_output_again() {
    let dirs = Dirs::new();
    let clock = Arc::new(FakeClock::at("2026-11-22T12:00:00Z"));
    let vre = Arc::new(FakeVre::new(Arc::clone(&clock)).plays("0803", Plays::Dump(public_dump())));
    let recording = Arc::new(Recording::default());
    let bridge = dirs.bridge(dirs.settings("0803=prod"), vre, recording.clone(), clock);
    bridge.active().nightly_run("2026-11-22".parse().unwrap()).await;
    let first = dirs.token_bytes("0803");

    assert_eq!(bridge.operator_refresh("0803").await, ExitCode::SUCCESS);
    let second = dirs.token_bytes("0803");
    let uri = "/vre-bridge/projects/0803/refresh";
    crate::web_tests::send(&crate::web_tests::app(&bridge), "POST", uri, "staff-only").await;
    for _ in 0..1_000 {
        if recording.reports().len() == 3 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }

    assert_eq!(recording.outcomes(), vec![("0803".to_owned(), "refreshed"); 3]);
    assert_ne!(second, first);
    assert_ne!(dirs.token_bytes("0803"), second);
}
