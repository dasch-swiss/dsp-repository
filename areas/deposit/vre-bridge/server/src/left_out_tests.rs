use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use shared_stand_in::{ReadyToken, FILE_MANIFEST, RIGHTS_RECORD_FILE, SNAPSHOT_FILE, TOKEN_FILE};
use tempfile::TempDir;
use tokio::time::Instant;
use vre_bridge_core::{Demand, Outcome, Settings};
use vre_bridge_lift::LeftOut;
use vre_bridge_store::history::{History, HISTORY_FILE};
use vre_bridge_store::Lock;

use crate::clock::FakeClock;
use crate::history::HistoryState;
use crate::refresh_tests::{dump_zip, dump_zip_of, page, MEMBERS_ONLY, PUBLIC};
use crate::test_support::{lines_of, logs, Dirs, FakeVre, Plays, Recording};
use crate::web_tests::{app, body, row, send, status_page};
use crate::{LeftOutCount, LeftOutOf, RefreshReport, Trigger, VreBridge};

pub(crate) const SC: &str = "0803";
const FLUSH: Duration = Duration::from_secs(10);

fn dump(hidden: usize) -> Vec<u8> {
    let others: String = (0..hidden)
        .map(|i| page(&format!("http://rdfh.ch/0803/HIDDEN{i}"), "HIDDEN", MEMBERS_ONLY))
        .collect();
    dump_zip(&(page("http://rdfh.ch/0803/SHOWN", "SHOWN", PUBLIC) + &others))
}

pub(crate) struct Site {
    pub(crate) dirs: Dirs,
    db: TempDir,
}

impl Site {
    pub(crate) fn new() -> Self {
        Self { dirs: Dirs::new(), db: tempfile::tempdir().unwrap() }
    }

    fn history(&self) -> History {
        History::open(&self.db.path().join(HISTORY_FILE), |body| body()).unwrap()
    }

    pub(crate) fn process(&self, allowlist: &str, script: impl FnOnce(FakeVre) -> FakeVre) -> Process {
        self.process_with(self.dirs.settings(allowlist), script)
    }

    fn process_with(&self, settings: Settings, script: impl FnOnce(FakeVre) -> FakeVre) -> Process {
        let history = self.history();
        let recording = Arc::new(Recording::default());
        let clock = Arc::new(FakeClock::at("2026-11-20T01:00:00Z"));
        let vre = Arc::new(script(FakeVre::new(Arc::clone(&clock))));
        let bridge = self.dirs.bridge_with(
            settings,
            vre.clone(),
            recording.clone(),
            clock,
            HistoryState::Kept(history.clone()),
        );
        Process {
            bridge,
            history,
            vre,
            recording,
            lock_file: self.dirs.lock_file(),
        }
    }

    async fn row_after_a_restart(&self) -> String {
        self.process("0803=prod", |vre| vre).row().await
    }

    pub(crate) fn online(&self, project: &str) -> ReadyToken {
        let token = self.dirs.sync.path().join(project).join(TOKEN_FILE);
        ReadyToken::parse(&std::fs::read(token).unwrap()).unwrap()
    }
}

pub(crate) struct Process {
    pub(crate) bridge: VreBridge,
    pub(crate) history: History,
    pub(crate) vre: Arc<FakeVre>,
    recording: Arc<Recording>,
    lock_file: std::path::PathBuf,
}

impl Process {
    pub(crate) async fn refresh(&self, demand: Demand) -> RefreshReport {
        let active = self.bridge.active();
        let lock = Arc::new(Lock::try_acquire(&self.lock_file).unwrap().unwrap());
        let entry = active.allowlist().entries()[0].clone();
        active
            .refresh_guarded(&lock, &entry, demand, Trigger::Nightly, None, Instant::now())
            .await
            .unwrap();
        assert!(self.history.flush(FLUSH));
        self.recording.reports().pop().unwrap()
    }

    pub(crate) async fn row(&self) -> String {
        row(&status_page(&self.bridge).await, SC).to_owned()
    }
}

pub(crate) fn with_dump(hidden: usize) -> impl FnOnce(FakeVre) -> FakeVre {
    move |vre| vre.plays(SC, Plays::Dump(dump(hidden)))
}

fn of(site: &Site, resources: usize) -> Option<LeftOutCount> {
    Some(LeftOutCount {
        of: LeftOutOf::Generation(site.online(SC).provenance.generation),
        left_out: LeftOut { resources, values: 0 },
    })
}

#[tokio::test]
async fn test_a_refresh_shows_what_it_left_out_also_after_a_restart() {
    let site = Site::new();
    let process = site.process("0803=prod", with_dump(2));
    assert!(process.row().await.contains("Nothing online"));

    let report = process.refresh(Demand::Always).await;

    assert_eq!((report.outcome, report.left_out), (Outcome::Refreshed, of(&site, 2)));
    let shown = process.row().await;
    assert!(shown.contains(">2 resources</td>"), "{shown}");
    let shown = site.row_after_a_restart().await;
    assert!(shown.contains(">2 resources</td>"), "{shown}");
}

#[tokio::test]
async fn test_a_project_published_whole_shows_none() {
    let site = Site::new();
    let process = site.process("0803=prod", with_dump(0));

    process.refresh(Demand::Always).await;

    let shown = process.row().await;
    assert!(shown.contains(">None</span></td>"), "{shown}");
}

#[tokio::test]
async fn test_an_unchanged_of_the_change_check_reports_no_count_and_keeps_the_shown_one() {
    let site = Site::new();
    site.process("0803=prod", with_dump(2)).refresh(Demand::Always).await;

    let process = site.process("0803=prod", |vre| with_dump(5)(vre).without_changes());
    let report = process.refresh(Demand::IfChanged).await;

    assert_eq!((report.outcome, report.left_out), (Outcome::Unchanged, None));
    let shown = process.row().await;
    assert!(shown.contains(">2 resources</td>"), "{shown}");
}

#[tokio::test]
async fn test_an_unchanged_of_the_weekly_export_takes_its_own_count() {
    let site = Site::new();
    site.process("0803=prod", with_dump(2)).refresh(Demand::Always).await;
    let before = site.online(SC);

    for hidden in [2, 1] {
        let process = site.process("0803=prod", with_dump(hidden));
        let report = process.refresh(Demand::IfOutputDiffers).await;

        assert_eq!((report.outcome, report.left_out), (Outcome::Unchanged, of(&site, hidden)));
        assert_eq!(site.online(SC), before);
        let shown = site.row_after_a_restart().await;
        let expected = if hidden == 1 {
            ">1 resource</td>"
        } else {
            ">2 resources</td>"
        };
        assert!(shown.contains(expected), "{shown}");
    }
}

#[tokio::test]
async fn test_the_count_of_another_generation_or_none_is_not_known() {
    let site = Site::new();
    let process = site.process("0803=prod", with_dump(2));
    process.refresh(Demand::Always).await;
    let known = process.history.left_out().unwrap().remove(0);

    process.history.set_left_out(vre_bridge_store::history::LeftOut {
        generation: "20260101T000000Z-0000000a".to_owned(),
        ..known
    });
    assert!(process.history.flush(FLUSH));
    let shown = process.row().await;
    assert!(shown.contains(">Not known</span>") && !shown.contains("resource"), "{shown}");

    process.history.forget_left_out(SC);
    assert!(process.history.flush(FLUSH));
    let shown = process.row().await;
    assert!(shown.contains(">Not known</span>"), "{shown}");
}

#[tokio::test]
async fn test_without_a_history_what_is_left_out_is_not_known() {
    let site = Site::new();
    site.process("0803=prod", with_dump(2)).refresh(Demand::Always).await;
    let clock = Arc::new(FakeClock::at("2026-11-20T01:00:00Z"));

    for history in [HistoryState::NotKept, HistoryState::Unavailable] {
        let bridge = site.dirs.bridge_with(
            site.dirs.settings("0803=prod"),
            Arc::new(FakeVre::new(Arc::clone(&clock))),
            Arc::new(Recording::default()),
            clock.clone(),
            history,
        );
        let page = status_page(&bridge).await;
        assert!(row(&page, SC).contains(">Not known</span>"), "{page}");
    }
}

#[tokio::test]
async fn test_an_unreadable_count_hides_no_activity_and_the_reverse() {
    for (table, activity, count) in [
        ("left_out", "Refreshed", ">Not known</span>"),
        ("events", "History unavailable.", ">2 resources</td>"),
    ] {
        let site = Site::new();
        let process = site.process("0803=prod", with_dump(2));
        process.refresh(Demand::Always).await;
        let db = rusqlite::Connection::open(site.db.path().join(HISTORY_FILE)).unwrap();
        db.execute_batch(&format!("DROP TABLE {table}")).unwrap();

        let page = status_page(&process.bridge).await;

        assert!(page.contains(activity), "{table}: {page}");
        assert!(row(&page, SC).contains(count), "{table}: {page}");
    }
}

#[tokio::test]
async fn test_a_withdrawal_deletes_the_count() {
    let site = Site::new();
    let process = site.process("0803=prod", with_dump(2));
    process.refresh(Demand::Always).await;
    assert_eq!(process.history.left_out().unwrap().len(), 1);

    let without = site.process("0804=prod", |vre| vre);
    without.bridge.active().nightly_run("2026-11-20".parse().unwrap()).await;

    assert!(without.history.flush(FLUSH));
    assert_eq!(without.history.left_out().unwrap(), []);
}

#[tokio::test]
async fn test_an_operators_refresh_in_another_process_shows_without_a_restart() {
    let site = Site::new();
    let server = site.process("0803=prod", with_dump(2));
    server.refresh(Demand::Always).await;

    let operator = site.process("0803=prod", with_dump(1));
    assert_eq!(operator.bridge.operator_refresh(SC).await, ExitCode::SUCCESS);

    let shown = server.row().await;
    assert!(shown.contains(">1 resource</td>"), "{shown}");
}

pub(crate) fn files_below(root: &Path) -> Vec<(String, String)> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(root).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files.extend(files_below(&path));
        } else {
            let content = String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned();
            files.push((path.display().to_string(), content));
        }
    }
    files
}

fn holds(text: &str, trace: &str) -> bool {
    let is_number = trace.bytes().all(|b| b.is_ascii_digit());
    let is_part = |c: char| c.is_ascii_digit() || c == '.';
    text.match_indices(trace)
        .any(|(at, _)| !(is_number && (text[..at].ends_with(is_part) || text[at + trace.len()..].starts_with(is_part))))
}

#[tokio::test]
async fn test_no_trace_of_a_left_out_item_is_in_a_published_file_the_log_or_a_page() {
    const PROJECT: &str = "0AF1";
    const KB: &str = "http://www.knora.org/ontology/knora-base#";
    let own = |text: &str| text.replace(SC, PROJECT);
    let fixture = left_out_fixture::left_out();
    let tei = "http://rdfh.ch/0803/PUBLICTEI";
    let text_file = format!(
        "<{tei}> <{KB}hasTextFileValue> <{tei}/values/file> <http://www.knora.org/data/0803/incunabula> .\n\
         <{tei}/values/file> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <{KB}TextFileValue> <http://www.knora.org/data/0803/incunabula> .\n\
         <{tei}/values/file> <{KB}valueHasUUID> \"PUBLICTEIAAAAAAAAAAAAA\" <http://www.knora.org/data/0803/incunabula> .\n\
         <{tei}/values/file> <{KB}internalFilename> \"PublicTei.xml\" <http://www.knora.org/data/0803/incunabula> .\n\
         <{tei}/values/file> <{KB}hasPermissions> \"{PUBLIC}\" <http://www.knora.org/data/0803/incunabula> .\n"
    );
    let data = own(&format!(
        "{}{}{text_file}",
        left_out_fixture::DATA,
        page(tei, "PUBLICTEI", PUBLIC)
    ));
    let dump = dump_zip_of(&data, &own(left_out_fixture::ONTOLOGY));

    let site = Site::new();
    let mut settings = site.dirs.settings("0AF1=prod");
    for server in settings.servers.values_mut() {
        server.iiif_base = Some("https://iiif.example.test".to_owned());
    }
    let inputs = site.dirs.inputs.path().join(PROJECT);
    std::fs::write(inputs.join("datei.toml"), "title = \"x\"\n").unwrap();
    let mapping = r#"{"format": "file-mapping", "version": 1, "files": [
        {"key": "tei.xml", "iri": "http://rdfh.ch/0AF1/PUBLICTEI"},
        {"key": "page.jpg", "iri": "http://rdfh.ch/0AF1/IFeBt5L8WhLXOZo6h2L6Pw"}
    ]}"#;
    std::fs::write(inputs.join("file-mapping.json"), mapping).unwrap();
    let process = site.process_with(settings, |vre| vre.plays(PROJECT, Plays::Dump(dump)).serves_files("<TEI/>"));

    let report = process.refresh(Demand::Always).await;

    assert_eq!(report.outcome, Outcome::Refreshed, "{:#?}", lines_of(PROJECT));
    let status = status_page(&process.bridge).await;
    let history = body(send(&app(&process.bridge), "GET", "/vre-bridge/history", "staff-only").await).await;
    assert!(history.contains("Refreshed"), "{history}");
    let mut searched = files_below(site.dirs.sync.path());
    searched.extend(files_below(site.dirs.media.path()));
    for name in [
        SNAPSHOT_FILE,
        FILE_MANIFEST,
        RIGHTS_RECORD_FILE,
        "PublicTei.xml",
        TOKEN_FILE,
    ] {
        assert!(
            searched.iter().any(|(path, _)| path.ends_with(&format!("/{name}"))),
            "{name} is not written"
        );
    }
    let log = lines_of(PROJECT).join("\n");
    searched.push(("the status page".to_owned(), status.clone()));
    searched.push(("the history page".to_owned(), history));
    searched.push(("the project's log lines".to_owned(), log.clone()));
    let whole_log = String::from_utf8(logs().lock().unwrap().clone()).unwrap();

    let mut leaked = Vec::new();
    for trace in fixture.traces.iter().map(|trace| own(trace)) {
        for (place, text) in &searched {
            if holds(text, &trace) {
                leaked.push(format!("{trace} in {place}"));
            }
        }
        if trace.contains(PROJECT) && whole_log.contains(&trace) {
            leaked.push(format!("{trace} in the log"));
        }
    }
    assert!(leaked.is_empty(), "{leaked:#?}");

    let (resources, values) = (fixture.resources, fixture.values);
    let shown = row(&status, PROJECT);
    assert!(
        shown.contains(&format!(">{resources} resources, {values} values</td>")),
        "{shown}"
    );
    let ended = log.lines().find(|line| line.contains("refresh ended")).unwrap();
    assert!(
        ended.contains(&format!("left_out_resources={resources} left_out_values={values}")),
        "{ended}"
    );
}
