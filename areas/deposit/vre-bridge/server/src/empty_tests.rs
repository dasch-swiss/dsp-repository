use std::process::ExitCode;
use std::sync::Arc;

use tokio::time::Instant;
use vre_bridge_core::{Demand, EmptyRecord, FailureReason, Outcome, RefusalReason};
use vre_bridge_lift::{LeftOut, INTERIM_FORMAT_VERSION, TRANSFORMATION_VERSION};
use vre_bridge_store::{EmptyRecords, Lock};

use crate::history::HistoryState;
use crate::left_out_tests::{files_below, with_dump, Process, Site, SC};
use crate::refresh_tests::{dump_zip, page, refused_dump, MEMBERS_ONLY};
use crate::test_support::{FakeVre, Plays, FAKE_AS_OF};
use crate::web_tests::{app, body, row, send, status_page};
use crate::{LeftOutCount, LeftOutOf, Trigger};

const PROD: &str = "0803=prod";

fn hides_all(resources: usize) -> impl FnOnce(FakeVre) -> FakeVre {
    let pages: String = (0..resources)
        .map(|i| page(&format!("http://rdfh.ch/0803/HIDDEN{i}"), "HIDDEN", MEMBERS_ONLY))
        .collect();
    move |vre| vre.plays(SC, Plays::Dump(dump_zip(&pages)))
}

fn records(site: &Site) -> EmptyRecords {
    EmptyRecords::beside(&site.dirs.lock_file())
}

fn record(site: &Site) -> Option<EmptyRecord> {
    records(site).read(SC).map(|text| EmptyRecord::parse(&text).unwrap())
}

fn everything(resources: usize, already: bool) -> Option<LeftOutCount> {
    Some(LeftOutCount {
        of: LeftOutOf::Everything { already },
        left_out: LeftOut { resources, values: 0 },
    })
}

fn exports(process: &Process) -> usize {
    process.vre.calls_of("export").len()
}

async fn published(site: &Site) {
    let report = site.process(PROD, with_dump(2)).refresh(Demand::Always).await;
    assert_eq!(report.outcome, Outcome::Refreshed);
}

async fn emptied(site: &Site) {
    let report = site.process(PROD, hides_all(3)).refresh(Demand::Always).await;
    assert_eq!(report.outcome, Outcome::Empty);
}

async fn assert_empty(site: &Site, resources: usize) {
    assert_eq!(site.dirs.token_bytes(SC), (None, None));
    assert_eq!(record(site).unwrap().left_out_resources, resources as u64);
    let server = site.process(PROD, |vre| vre);
    let shown = server.row().await;
    assert!(shown.contains("</span>Empty</span>"), "{shown}");
    assert!(shown.contains("Nothing in the project is public"), "{shown}");
    assert!(shown.contains(&format!(">{resources} resources</td>")), "{shown}");
    let entry = server.bridge.active().entry(SC).unwrap();
    assert!(server.bridge.active().refresher.published_matches(&entry).await);
}

async fn assert_online(site: &Site) {
    assert_eq!(site.dirs.token_bytes(SC).0, site.dirs.token_bytes(SC).1);
    site.online(SC);
    let shown = site.process(PROD, |vre| vre).row().await;
    assert!(shown.contains("</span>Online</span>"), "{shown}");
    assert!(!shown.contains("Nothing in the project is public"), "{shown}");
}

async fn is_outdated(process: &Process, site: &Site) -> bool {
    let lock = Lock::try_acquire(&site.dirs.lock_file()).unwrap().unwrap();
    let active = process.bridge.active();
    active.refresher.is_outdated(&lock, &active.entry(SC).unwrap()).await
}

#[tokio::test]
async fn test_a_published_project_with_nothing_public_any_more_goes_offline_and_is_recorded() {
    let site = Site::new();
    published(&site).await;
    let digest = site.online(SC).provenance.inputs_digest;

    let process = site.process(PROD, hides_all(3));
    let report = process.refresh(Demand::IfChanged).await;

    assert_eq!((report.outcome, report.left_out), (Outcome::Empty, everything(3, false)));
    assert_eq!(report.sizes, None);
    assert_eq!(
        record(&site),
        Some(EmptyRecord {
            as_of: FAKE_AS_OF.to_owned(),
            server: "prod".to_owned(),
            interim_format_version: INTERIM_FORMAT_VERSION,
            transformation_version: TRANSFORMATION_VERSION,
            inputs_digest: digest,
            left_out_resources: 3,
            left_out_values: 0,
        })
    );
    let shown = process.row().await;
    assert!(!shown.contains("danger") && !shown.contains("Never"), "{shown}");
    assert_eq!(process.history.left_out().unwrap(), []);
    assert_empty(&site, 3).await;
    let history = body(send(&app(&process.bridge), "GET", "/vre-bridge/history", "staff-only").await).await;
    assert!(history.contains("Empty: nothing in the project is public"), "{history}");
    for root in [site.dirs.sync.path(), site.dirs.media.path()] {
        assert!(files_below(root).iter().all(|(path, _)| !path.contains("empty")));
    }
}

#[tokio::test]
async fn test_an_empty_project_is_shown_without_a_history() {
    let site = Site::new();
    emptied(&site).await;
    let clock = Arc::new(crate::clock::FakeClock::at("2026-11-20T01:00:00Z"));
    for history in [HistoryState::NotKept, HistoryState::Unavailable] {
        let bridge = site.dirs.bridge_with(
            site.dirs.settings(PROD),
            Arc::new(FakeVre::new(Arc::clone(&clock))),
            Arc::new(crate::test_support::Recording::default()),
            clock.clone(),
            history,
        );
        let page = status_page(&bridge).await;
        let shown = row(&page, SC);
        assert!(
            shown.contains("</span>Empty</span>") && shown.contains(">3 resources</td>"),
            "{shown}"
        );
    }
}

#[tokio::test]
async fn test_a_project_never_published_becomes_empty() {
    let site = Site::new();

    let report = site.process(PROD, hides_all(3)).refresh(Demand::IfChanged).await;

    assert_eq!((report.outcome, report.left_out), (Outcome::Empty, everything(3, false)));
    assert_empty(&site, 3).await;
}

#[tokio::test]
async fn test_an_empty_project_without_changes_is_not_exported() {
    let site = Site::new();
    emptied(&site).await;
    let before = record(&site);

    let process = site.process(PROD, |vre| hides_all(4)(vre).without_changes());
    assert!(!is_outdated(&process, &site).await);
    let report = process.refresh(Demand::IfChanged).await;

    assert_eq!((report.outcome, report.left_out), (Outcome::Unchanged, None));
    assert_eq!(exports(&process), 0);
    assert_eq!(record(&site), before);
    assert_empty(&site, 3).await;
}

#[tokio::test]
async fn test_an_empty_project_is_exported_on_a_change_and_on_sundays_and_counts_anew() {
    let site = Site::new();
    emptied(&site).await;
    for (demand, resources) in [(Demand::IfChanged, 4), (Demand::IfOutputDiffers, 5)] {
        let process = site.process(PROD, hides_all(resources));
        let report = process.refresh(demand).await;
        assert_eq!((report.outcome, report.left_out), (Outcome::Empty, everything(resources, true)));
        assert_eq!(exports(&process), 1);
        assert_empty(&site, resources).await;
    }
}

#[tokio::test]
async fn test_a_failed_or_refused_refresh_leaves_an_empty_project_empty() {
    let site = Site::new();
    emptied(&site).await;
    let before = record(&site);
    for (plays, outcome, line) in [
        (
            Plays::Fails,
            Outcome::Failed(FailureReason::Server),
            "Last refresh failed: server",
        ),
        (
            Plays::Dump(refused_dump(1)),
            Outcome::Refused(RefusalReason::PublicGuard),
            "Last refresh refused: public guard",
        ),
    ] {
        let process = site.process(PROD, |vre| vre.plays(SC, plays));
        assert_eq!(process.refresh(Demand::Always).await.outcome, outcome);
        assert_eq!(record(&site), before);
        let shown = process.row().await;
        assert!(shown.contains("</span>Empty</span>") && shown.contains(line), "{shown}");
        assert_empty(&site, 3).await;
    }
}

#[tokio::test]
async fn test_an_empty_project_public_again_is_published_and_its_record_is_gone() {
    for demand in [Demand::IfChanged, Demand::IfOutputDiffers, Demand::Always] {
        let site = Site::new();
        emptied(&site).await;

        let process = site.process(PROD, with_dump(2));
        let report = process.refresh(demand).await;

        assert_eq!(report.outcome, Outcome::Refreshed, "{demand:?}");
        assert_eq!(records(&site).read(SC), None);
        assert!(process.row().await.contains(">2 resources</td>"));
        assert_online(&site).await;
    }
}

#[tokio::test]
async fn test_an_empty_project_moved_to_another_server_is_exported_from_it() {
    let site = Site::new();
    emptied(&site).await;

    let process = site.process("0803=stage", |vre| hides_all(4)(vre).without_changes());
    assert!(is_outdated(&process, &site).await);
    let entry = process.bridge.active().entry(SC).unwrap();
    assert!(!process.bridge.active().refresher.published_matches(&entry).await);
    let report = process.refresh(Demand::IfChanged).await;

    assert_eq!((report.outcome, exports(&process)), (Outcome::Empty, 1));
    assert_eq!(record(&site).unwrap().server, "stage");
    assert!(!is_outdated(&process, &site).await);
}

#[tokio::test]
async fn test_an_operators_refresh_in_another_process_empties_and_publishes_without_a_restart() {
    let site = Site::new();
    let server = site.process(PROD, with_dump(2));
    server.refresh(Demand::Always).await;

    let operator = site.process(PROD, hides_all(3));
    assert_eq!(operator.bridge.operator_refresh(SC).await, ExitCode::SUCCESS);
    let shown = server.row().await;
    assert!(
        shown.contains("</span>Empty</span>") && shown.contains(">3 resources</td>"),
        "{shown}"
    );
    assert!(shown.contains(">Nothing online</span>"), "{shown}");
    assert_empty(&site, 3).await;

    let operator = site.process(PROD, with_dump(1));
    assert_eq!(operator.bridge.operator_refresh(SC).await, ExitCode::SUCCESS);
    let shown = server.row().await;
    assert!(
        shown.contains("</span>Online</span>") && shown.contains(">1 resource</td>"),
        "{shown}"
    );
}

#[tokio::test]
async fn test_a_crash_between_the_tokens_and_the_record_costs_one_export() {
    let site = Site::new();
    published(&site).await;
    std::fs::remove_file(site.dirs.sync.path().join(SC).join(".ready")).unwrap();
    for lone_token in [true, false] {
        records(&site).delete(SC).unwrap();
        if !lone_token {
            let _ = std::fs::remove_file(site.dirs.media.path().join(SC).join(".ready"));
        }
        assert_eq!(site.dirs.token_bytes(SC).1.is_some(), lone_token);
        for exported in [1, 0] {
            let process = site.process(PROD, |vre| hides_all(3)(vre).without_changes());
            process.refresh(Demand::IfChanged).await;
            assert_eq!(exports(&process), exported, "lone token: {lone_token}");
            assert_empty(&site, 3).await;
        }
    }
}

#[tokio::test]
async fn test_a_token_that_cannot_be_removed_fails_the_refresh_and_records_nothing() {
    let site = Site::new();
    published(&site).await;
    let media = site.dirs.media.path().join(SC).join(".ready");
    std::fs::remove_file(&media).unwrap();
    std::fs::create_dir(&media).unwrap();

    let report = site.process(PROD, hides_all(3)).refresh(Demand::Always).await;

    assert_eq!(report.outcome, Outcome::Failed(FailureReason::Store));
    assert!(
        !site.dirs.sync.path().join(SC).join(".ready").exists(),
        "sync's token goes first"
    );
    assert_eq!(records(&site).read(SC), None);
}

#[tokio::test]
async fn test_a_lone_token_is_exported_at_the_next_start_and_night_until_none_is_left() {
    for lone in ["sync", "media"] {
        let site = Site::new();
        published(&site).await;
        let gone = if lone == "sync" {
            &site.dirs.media
        } else {
            &site.dirs.sync
        };
        std::fs::remove_file(gone.path().join(SC).join(".ready")).unwrap();

        let process = site.process(PROD, |vre| hides_all(3)(vre).without_changes());
        assert!(is_outdated(&process, &site).await, "lone {lone} token");
        let report = process.refresh(Demand::IfChanged).await;

        assert_eq!((report.outcome, exports(&process)), (Outcome::Empty, 1), "lone {lone} token");
        assert_empty(&site, 3).await;
    }
}

#[tokio::test]
async fn test_a_record_that_cannot_be_deleted_fails_the_refresh_before_anything_is_published() {
    let site = Site::new();
    emptied(&site).await;
    let mut path = site.dirs.lock_file().into_os_string();
    path.push(".empty.0803");
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();

    let report = site.process(PROD, with_dump(2)).refresh(Demand::Always).await;

    assert_eq!(report.outcome, Outcome::Failed(FailureReason::Store));
    assert_eq!(site.dirs.token_bytes(SC), (None, None));

    std::fs::remove_dir(&path).unwrap();
    let report = site.process(PROD, with_dump(2)).refresh(Demand::IfChanged).await;
    assert_eq!(report.outcome, Outcome::Refreshed);
    assert_online(&site).await;
}

#[tokio::test]
async fn test_the_record_is_gone_before_the_tokens_are_written() {
    let site = Site::new();
    emptied(&site).await;
    std::fs::create_dir_all(site.dirs.media.path().join(SC).join(".ready")).unwrap();

    let report = site.process(PROD, with_dump(2)).refresh(Demand::Always).await;

    assert_eq!(report.outcome, Outcome::Failed(FailureReason::Store));
    assert_eq!(records(&site).read(SC), None);
}

#[tokio::test]
async fn test_tokens_win_over_a_record_and_a_lone_token_is_not_empty() {
    let site = Site::new();
    emptied(&site).await;
    let text = records(&site).read(SC).unwrap();
    site.process(PROD, with_dump(2)).refresh(Demand::Always).await;
    records(&site).write(SC, &text.replace("prod", "stage")).unwrap();

    assert_online(&site).await;
    let process = site.process(PROD, |vre| with_dump(2)(vre).without_changes());
    assert!(!is_outdated(&process, &site).await);

    records(&site).write(SC, &text).unwrap();
    std::fs::remove_file(site.dirs.sync.path().join(SC).join(".ready")).unwrap();
    let shown = process.row().await;
    assert!(shown.contains("</span>Offline</span>"), "{shown}");
    assert!(is_outdated(&process, &site).await);

    let media = site.dirs.media.path().join(SC).join(".ready");
    std::fs::write(&media, "{}").unwrap();
    let shown = process.row().await;
    assert!(shown.contains("</span>Unreadable</span>"), "{shown}");
    assert!(is_outdated(&process, &site).await);
}

#[tokio::test]
async fn test_an_unreadable_record_counts_as_none() {
    let site = Site::new();
    emptied(&site).await;
    records(&site).write(SC, "not a record").unwrap();

    let process = site.process(PROD, |vre| hides_all(3)(vre).without_changes());
    let shown = process.row().await;
    assert!(
        shown.contains("</span>Offline</span>") && shown.contains(">Nothing online</span>"),
        "{shown}"
    );
    assert!(is_outdated(&process, &site).await);
    process.refresh(Demand::IfChanged).await;

    assert_eq!(exports(&process), 1);
    assert_empty(&site, 3).await;
}

#[tokio::test]
async fn test_a_record_that_cannot_be_written_leaves_the_project_offline_and_the_outcome_empty() {
    let site = Site::new();
    published(&site).await;
    let mut path = site.dirs.lock_file().into_os_string();
    path.push(".empty.0803");
    std::fs::create_dir_all(std::path::Path::new(&path).join("in-the-way")).unwrap();

    let process = site.process(PROD, hides_all(3));

    assert_eq!(process.refresh(Demand::Always).await.outcome, Outcome::Empty);
    assert_eq!(site.dirs.token_bytes(SC), (None, None));
    assert!(process.row().await.contains("</span>Offline</span>"));
}

#[tokio::test]
async fn test_the_nightly_run_deletes_the_record_of_a_project_off_the_allowlist() {
    let site = Site::new();
    emptied(&site).await;
    let night = "2026-11-20".parse().unwrap();

    site.process("0803=prod,0804=prod", |vre| hides_all(3)(vre).without_changes())
        .bridge
        .active()
        .nightly_run(night)
        .await;
    assert!(record(&site).is_some());

    let without = site.process("0804=prod", |vre| vre);
    without.bridge.active().nightly_run(night.tomorrow().unwrap()).await;
    assert_eq!(records(&site).read(SC), None);
}

#[tokio::test]
async fn test_the_refresh_at_start_exports_an_empty_project_only_when_the_bridge_differs() {
    let site = Site::new();
    emptied(&site).await;
    let process = site.process(PROD, |vre| hides_all(3)(vre).without_changes());
    process.bridge.active().start_refresh().await;
    assert_eq!(exports(&process), 0);

    let mut older = record(&site).unwrap();
    older.transformation_version -= 1;
    records(&site).write(SC, &older.to_text().unwrap()).unwrap();
    process.bridge.active().start_refresh().await;

    assert_eq!(exports(&process), 1);
    assert_empty(&site, 3).await;
}

#[tokio::test]
async fn test_a_page_refresh_of_an_empty_project_is_forced() {
    let site = Site::new();
    emptied(&site).await;
    let process = site.process(PROD, |vre| hides_all(3)(vre).without_changes());
    let active = process.bridge.active();
    let lock = Arc::new(Lock::try_acquire(&site.dirs.lock_file()).unwrap().unwrap());
    let entry = active.entry(SC).unwrap();

    let outcome = active
        .refresh_guarded(&lock, &entry, Demand::Always, Trigger::Page, None, Instant::now())
        .await;

    assert_eq!((outcome, exports(&process)), (Ok(Outcome::Empty), 1));
}
