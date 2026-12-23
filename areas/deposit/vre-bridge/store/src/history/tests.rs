use std::path::{Path, PathBuf};
use std::time::Duration;

use jiff::{SignedDuration, Timestamp};
use rusqlite::{Connection, TransactionBehavior};
use sha2::{Digest, Sha256};
use tempfile::TempDir;

use super::schema::{migrate, open_writer, MIGRATIONS};
use super::{
    End, Event, EventKey, EventSizes, History, HistoryError, Kind, LeftOut, OverrideDetail, Trigger, HISTORY_FILE,
    OUTCOMES,
};

const FLUSH: Duration = Duration::from_secs(10);

fn run(f: Box<dyn FnOnce() + Send>) {
    f();
}

fn utc(rfc3339: &str) -> Timestamp {
    rfc3339.parse().unwrap()
}

/// When the tests read: the rows they write, on 2026-12-15 and from 2026-11-15, are within the
/// retention.
fn now() -> Timestamp {
    utc("2026-12-15T12:00:00Z")
}

fn file(dir: &TempDir) -> PathBuf {
    dir.path().join(HISTORY_FILE)
}

fn opened(path: &Path) -> History {
    History::open(path, run).expect("the history opens")
}

fn user_version(conn: &Connection) -> i64 {
    conn.pragma_query_value(None, "user_version", |row| row.get(0)).unwrap()
}

fn refresh(project: &str, at: &str, outcome: &str) -> Event {
    Event {
        trigger: Some(Trigger::Nightly),
        project: Some(project.to_owned()),
        server: Some("prod".to_owned()),
        outcome: Some(outcome.to_owned()),
        ended_at: Some(utc(at) + SignedDuration::from_secs(30)),
        duration_ms: Some(30_000),
        ..Event::new(Kind::Refresh, utc(at))
    }
}

/// An open row of `kind`, by `trigger`, begun at `at`.
fn open_row(kind: Kind, trigger: Trigger, at: &str) -> (EventKey, Event) {
    let key = EventKey::new();
    let event = Event {
        event_key: Some(key.clone()),
        trigger: Some(trigger),
        ..Event::new(kind, utc(at))
    };
    (key, event)
}

#[test]
fn test_an_instant_is_stored_to_the_millisecond_cut_off_not_rounded() {
    let dir = tempfile::tempdir().unwrap();
    let history = opened(&file(&dir));
    for (at, stored) in [
        ("2026-12-15T06:00:00Z", "2026-12-15T06:00:00.000Z"),
        ("2026-12-15T06:00:01.5Z", "2026-12-15T06:00:01.500Z"),
        ("2026-12-15T06:00:02.999999999Z", "2026-12-15T06:00:02.999Z"),
    ] {
        history.append(Event::new(Kind::Withdrawn, utc(at)));
        assert!(history.flush(FLUSH));
        let text: String = Connection::open(file(&dir))
            .unwrap()
            .query_row("SELECT at FROM events ORDER BY id DESC LIMIT 1", [], |row| row.get(0))
            .unwrap();
        assert_eq!(text, stored);
        assert_eq!(history.recent(now(), 1).unwrap()[0].at, utc(stored));
    }
}

// ---------------------------------------------------------------- the schema

#[test]
fn test_migrations_apply_to_an_empty_database() {
    let dir = tempfile::tempdir().unwrap();
    let conn = open_writer(&file(&dir)).unwrap();

    let tables: Vec<(String, i64)> = conn
        .prepare(
            "SELECT name, strict FROM pragma_table_list WHERE schema = 'main' AND type = 'table' \
             AND name NOT LIKE 'sqlite_%' ORDER BY name",
        )
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(tables, [("events".to_owned(), 1), ("left_out".to_owned(), 1)]);
    assert_eq!(user_version(&conn), 3);
    let mode: String = conn.pragma_query_value(None, "journal_mode", |row| row.get(0)).unwrap();
    assert_eq!(mode, "wal");
}

#[test]
fn test_migrations_are_idempotent_on_re_run() {
    let dir = tempfile::tempdir().unwrap();
    let mut conn = open_writer(&file(&dir)).unwrap();

    assert_eq!(migrate(&mut conn, MIGRATIONS).unwrap(), 0);
    assert_eq!(migrate(&mut conn, MIGRATIONS).unwrap(), 0);
    drop(conn);
    assert_eq!(user_version(&open_writer(&file(&dir)).unwrap()), 3);
}

#[test]
fn test_open_applies_exactly_the_outstanding_migrations() {
    let dir = tempfile::tempdir().unwrap();
    let mut conn = Connection::open(file(&dir)).unwrap();
    let later = "CREATE TABLE later (id INTEGER PRIMARY KEY) STRICT;";

    assert_eq!(migrate(&mut conn, &MIGRATIONS[..1]).unwrap(), 1);
    assert_eq!(migrate(&mut conn, MIGRATIONS).unwrap(), 2);
    let with_later: Vec<&str> = MIGRATIONS.iter().copied().chain([later]).collect();
    assert_eq!(migrate(&mut conn, &with_later).unwrap(), 1);
    assert_eq!(user_version(&conn), 4);
}

fn raw_rows(conn: &Connection) -> Vec<Vec<rusqlite::types::Value>> {
    let mut select = conn.prepare("SELECT * FROM events ORDER BY id").unwrap();
    let columns = select.column_count();
    select
        .query_map([], |row| (0..columns).map(|i| row.get(i)).collect())
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

fn indexes(conn: &Connection) -> Vec<String> {
    conn.prepare("SELECT name FROM sqlite_schema WHERE type = 'index' AND sql IS NOT NULL ORDER BY name")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

#[test]
fn test_a_history_of_schema_1_keeps_its_rows_and_then_takes_the_trigger_start() {
    let dir = tempfile::tempdir().unwrap();
    let mut conn = Connection::open(file(&dir)).unwrap();
    migrate(&mut conn, &MIGRATIONS[..1]).unwrap();
    conn.execute_batch(
        "INSERT INTO events VALUES
            (3, 'key', '2026-12-15T06:00:00.000Z', '2026-12-15T06:00:30.000Z', 'refresh', 'page', '0803', 'prod',
             'failed', 'busy', 30000, 1, 2, 3, 4, 'account', 'detail'),
            (7, NULL, '2026-12-15T07:00:00.000Z', NULL, 'nightly_run', 'nightly', NULL, NULL,
             NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL);",
    )
    .unwrap();
    let before = (raw_rows(&conn), indexes(&conn));
    drop(conn);

    let history = opened(&file(&dir));

    let conn = Connection::open(file(&dir)).unwrap();
    assert_eq!(before.0.len(), 2);
    assert_eq!((raw_rows(&conn), indexes(&conn)), before);
    history.append(Event {
        trigger: Some(Trigger::Start),
        ..refresh("0804", "2026-12-15T09:00:00Z", "refreshed")
    });
    assert!(history.flush(FLUSH));
    assert_eq!(history.recent(now(), 1).unwrap()[0].trigger, Some(Trigger::Start));
}

#[test]
fn test_a_history_of_schema_2_keeps_its_rows_and_then_takes_the_outcome_empty() {
    let dir = tempfile::tempdir().unwrap();
    let mut conn = Connection::open(file(&dir)).unwrap();
    migrate(&mut conn, &MIGRATIONS[..2]).unwrap();
    conn.execute_batch(
        "INSERT INTO events VALUES
            (3, 'key', '2026-12-15T06:00:00.000Z', '2026-12-15T06:00:30.000Z', 'refresh', 'start', '0803', 'prod',
             'failed', 'busy', 30000, 1, 2, 3, 4, 'account', 'detail'),
            (7, NULL, '2026-12-15T07:00:00.000Z', NULL, 'nightly_run', 'nightly', NULL, NULL,
             NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL);",
    )
    .unwrap();
    let before = (raw_rows(&conn), indexes(&conn));
    drop(conn);

    let history = opened(&file(&dir));

    let conn = Connection::open(file(&dir)).unwrap();
    assert_eq!(before.0.len(), 2);
    assert_eq!((raw_rows(&conn), indexes(&conn)), before);
    history.append(refresh("0804", "2026-12-15T09:00:00Z", "empty"));
    assert!(history.flush(FLUSH));
    assert_eq!(history.recent(now(), 1).unwrap()[0].outcome.as_deref(), Some("empty"));
}

#[test]
fn test_merged_migrations_are_never_edited() {
    const MERGED: &[&str] = &[
        "60d17d287a74544eb98599207aaad29ff9006690a97d1bbff6bba099b5066251",
        "49de56943d4df0963204f0f7ef16ab542d0bed8056ebbd12989b7cd95d3edf8e",
        "c2ddf5360a05abcbbb514db72befe3374dc6f822bf10dfb7e3e9512b57d4b58e",
    ];

    for (i, (sql, pinned)) in MIGRATIONS.iter().zip(MERGED).enumerate() {
        assert_eq!(
            format!("{:x}", Sha256::digest(sql.as_bytes())),
            *pinned,
            "migration {:04} changed after it merged: revert it and make the change a new numbered migration",
            i + 1
        );
    }
    assert_eq!(
        MIGRATIONS.len(),
        MERGED.len(),
        "a new migration appends its `shasum -a 256` to MERGED"
    );
}

#[test]
fn test_a_database_at_a_newer_version_is_refused_as_unavailable() {
    let dir = tempfile::tempdir().unwrap();
    drop(opened(&file(&dir)));
    Connection::open(file(&dir))
        .unwrap()
        .pragma_update(None, "user_version", 7)
        .unwrap();

    let refused = History::open(&file(&dir), run).unwrap_err();

    assert!(matches!(refused, HistoryError::NewerSchema { found: 7, known: 3 }), "{refused}");
    assert_eq!(user_version(&Connection::open(file(&dir)).unwrap()), 7, "never migrated back");
}

// ---------------------------------------------------------------- the store

#[test]
fn test_each_kind_appended_reads_back_as_written() {
    let dir = tempfile::tempdir().unwrap();
    let history = opened(&file(&dir));
    let mut written: Vec<Event> = Kind::ALL
        .into_iter()
        .zip(1..)
        .map(|(kind, minute)| Event {
            ended_at: Some(utc(&format!("2026-12-15T10:{minute:02}:30Z"))),
            trigger: Some(Trigger::Page),
            project: Some("0803".to_owned()),
            server: Some("prod".to_owned()),
            outcome: Some("failed".to_owned()),
            reason: Some("unreachable".to_owned()),
            duration_ms: Some(30_000),
            sizes: Some(EventSizes { dump: 1, unpacked: 2, snapshot: 3, media: 4 }),
            account_id: Some("u1".to_owned()),
            detail: Some("add 0803=stage".to_owned()),
            ..Event::new(kind, utc(&format!("2026-12-15T10:{minute:02}:00Z")))
        })
        .collect();
    for event in &written {
        history.append(event.clone());
    }
    assert!(history.flush(FLUSH));

    written.reverse();
    assert_eq!(history.recent(now(), 10).unwrap(), written, "newest first");
}

#[test]
fn test_prune_deletes_the_rows_older_than_30_days_and_keeps_the_rest() {
    let dir = tempfile::tempdir().unwrap();
    let history = opened(&file(&dir));
    for at in ["2026-11-14T09:59:59Z", "2026-11-15T10:00:00Z", "2026-12-15T09:00:00Z"] {
        history.append(refresh("0803", at, "unchanged"));
    }

    history.prune(utc("2026-12-15T10:00:00Z"));
    assert!(history.flush(FLUSH));

    // Read as of the oldest row, so no row is hidden from the read.
    let left: Vec<_> = history
        .recent(utc("2026-11-14T09:59:59Z"), 10)
        .unwrap()
        .into_iter()
        .map(|e| e.at)
        .collect();
    assert_eq!(left, [utc("2026-12-15T09:00:00Z"), utc("2026-11-15T10:00:00Z")]);
}

#[test]
fn test_reads_leave_out_the_rows_older_than_30_days_before_now_unpruned() {
    let dir = tempfile::tempdir().unwrap();
    let history = opened(&file(&dir));
    history.append(refresh("0854", "2026-11-14T09:59:59Z", "unchanged"));
    history.append(refresh("0803", "2026-11-15T10:00:00Z", "unchanged"));
    history.append(refresh("0803", "2026-12-15T09:00:00Z", "unchanged"));
    assert!(history.flush(FLUSH));
    let now = utc("2026-12-15T10:00:00Z");

    let at = |events: Vec<Event>| -> Vec<Timestamp> { events.into_iter().map(|e| e.at).collect() };
    let kept = [utc("2026-12-15T09:00:00Z"), utc("2026-11-15T10:00:00Z")];
    assert_eq!(at(history.recent(now, 10).unwrap()), kept);
    assert_eq!(at(history.page(now, None, 0, 10).unwrap()), kept);
    assert!(history.page(now, Some("0854"), 0, 10).unwrap().is_empty());
    assert_eq!(history.projects(now).unwrap(), ["0803"]);
    assert_eq!(
        history.recent(utc("2026-12-14T09:59:59Z"), 10).unwrap().len(),
        3,
        "the rows are still in the file"
    );
}

#[test]
fn test_close_interrupted_closes_only_the_open_page_refreshes_and_nightly_runs_begun_before() {
    let dir = tempfile::tempdir().unwrap();
    let history = opened(&file(&dir));
    let (page, page_row) = open_row(Kind::Refresh, Trigger::Page, "2026-12-15T09:00:00Z");
    let (nightly, nightly_row) = open_row(Kind::NightlyRun, Trigger::Nightly, "2026-12-15T06:00:00Z");
    let (operator, operator_row) = open_row(Kind::Refresh, Trigger::Operator, "2026-12-15T09:00:00Z");
    let (later_page, later_page_row) = open_row(Kind::Refresh, Trigger::Page, "2026-12-15T10:00:01Z");
    let (later_nightly, later_nightly_row) = open_row(Kind::NightlyRun, Trigger::Nightly, "2026-12-15T10:00:01Z");
    for row in [page_row, nightly_row, operator_row, later_page_row, later_nightly_row] {
        history.append(row);
    }

    history.close_interrupted(utc("2026-12-15T10:00:00Z"));
    assert!(history.flush(FLUSH));

    for key in [&page, &nightly] {
        let row = history.by_key(key).unwrap().unwrap();
        assert_eq!(row.ended_at, Some(utc("2026-12-15T10:00:00Z")), "{row:?}");
        assert_eq!(
            (row.outcome.as_deref(), row.reason.as_deref()),
            (Some("interrupted"), Some("restart"))
        );
    }
    for key in [&operator, &later_page, &later_nightly] {
        let row = history.by_key(key).unwrap().unwrap();
        assert_eq!((row.ended_at, row.outcome.as_deref()), (None, None), "{row:?}");
    }
}

#[test]
fn test_end_by_its_key_closes_exactly_that_row() {
    let dir = tempfile::tempdir().unwrap();
    let history = opened(&file(&dir));
    let (one, one_row) = open_row(Kind::Refresh, Trigger::Page, "2026-12-15T09:00:00Z");
    let (other, other_row) = open_row(Kind::Refresh, Trigger::Page, "2026-12-15T09:01:00Z");
    history.append(one_row);
    history.append(other_row);
    let end = End {
        ended_at: utc("2026-12-15T09:05:00Z"),
        outcome: Some("refreshed".to_owned()),
        reason: None,
        duration_ms: Some(300_000),
        sizes: Some(EventSizes { dump: 10, unpacked: 20, snapshot: 30, media: 40 }),
    };

    history.end(&one, end.clone());
    // A second end of a closed row changes nothing.
    history.end(&one, End { outcome: Some("failed".to_owned()), ..end.clone() });
    assert!(history.flush(FLUSH));

    let closed = history.by_key(&one).unwrap().unwrap();
    assert_eq!(
        (closed.ended_at, closed.outcome.as_deref(), closed.duration_ms, closed.sizes),
        (Some(end.ended_at), Some("refreshed"), Some(300_000), end.sizes)
    );
    let open = history.by_key(&other).unwrap().unwrap();
    assert_eq!((open.ended_at, open.outcome.as_deref()), (None, None));
}

#[test]
fn test_flush_returns_once_every_sent_entry_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let history = opened(&file(&dir));
    for minute in 0..50 {
        history.append(refresh("0803", &format!("2026-12-15T09:{minute:02}:00Z"), "unchanged"));
    }

    assert!(history.flush(FLUSH));
    assert_eq!(history.recent(now(), 100).unwrap().len(), 50);
}

#[test]
fn test_last_checks_take_each_projects_latest_refreshed_or_unchanged_end() {
    let dir = tempfile::tempdir().unwrap();
    let history = opened(&file(&dir));
    history.append(refresh("0803", "2026-12-14T06:00:00Z", "refreshed"));
    history.append(refresh("0803", "2026-12-15T06:00:00Z", "unchanged"));
    history.append(refresh("0803", "2026-12-15T07:00:00Z", "failed"));
    history.append(refresh("0854", "2026-12-15T06:10:00Z", "refused"));
    assert!(history.flush(FLUSH));

    assert_eq!(
        history.last_checks().unwrap(),
        [("0803".to_owned(), utc("2026-12-15T06:00:30Z"))]
    );
}

fn left_out(project: &str, generation: &str, resources: u64, values: u64) -> LeftOut {
    LeftOut {
        project: project.to_owned(),
        generation: generation.to_owned(),
        resources,
        values,
    }
}

#[test]
fn test_left_out_holds_each_projects_last_count_until_it_is_forgotten() {
    let dir = tempfile::tempdir().unwrap();
    let history = opened(&file(&dir));
    assert!(history.left_out().unwrap().is_empty());
    history.set_left_out(left_out("0854", "gen-a", 0, 7));
    history.set_left_out(left_out("0803", "gen-a", 2, 5));
    history.set_left_out(left_out("0803", "gen-b", 1, 0));
    assert!(history.flush(FLUSH));
    assert_eq!(
        history.left_out().unwrap(),
        [left_out("0803", "gen-b", 1, 0), left_out("0854", "gen-a", 0, 7)]
    );

    history.forget_left_out("0803");
    assert!(history.flush(FLUSH));
    assert_eq!(history.left_out().unwrap(), [left_out("0854", "gen-a", 0, 7)]);
}

#[test]
fn test_prune_keeps_what_is_left_out() {
    let dir = tempfile::tempdir().unwrap();
    let history = opened(&file(&dir));
    history.append(refresh("0803", "2026-01-01T06:00:00Z", "refreshed"));
    history.set_left_out(left_out("0803", "gen-a", 2, 5));

    history.prune(utc("2030-01-01T00:00:00Z"));
    assert!(history.flush(FLUSH));

    assert!(history.recent(utc("2026-01-01T06:00:00Z"), 10).unwrap().is_empty());
    assert_eq!(history.left_out().unwrap(), [left_out("0803", "gen-a", 2, 5)]);
}

/// The quoted words of the last `<column> IN (…)` list in `sql`.
fn check_list(sql: &str, column: &str) -> Vec<String> {
    let start = sql.rfind(&format!("{column} IN (")).unwrap() + column.len() + 5;
    let end = start + sql[start..].find(')').unwrap();
    sql[start..end]
        .split(',')
        .map(|word| word.trim().trim_matches('\'').to_owned())
        .collect()
}

#[test]
fn test_the_schemas_check_lists_are_the_kinds_triggers_and_outcomes_the_code_names() {
    let sql = MIGRATIONS.join("\n");
    let kinds: Vec<&str> = Kind::ALL.iter().map(|kind| kind.as_str()).collect();
    let triggers = Trigger::ALL.map(Trigger::as_str);
    assert_eq!(check_list(&sql, "kind"), kinds);
    assert_eq!(check_list(&sql, "\"trigger\""), triggers);
    assert_eq!(check_list(&sql, "outcome"), OUTCOMES);
}

#[test]
fn test_page_skips_offset_and_filters_by_project_newest_first() {
    let dir = tempfile::tempdir().unwrap();
    let history = opened(&file(&dir));
    history.append(refresh("0803", "2026-12-15T06:00:00Z", "refreshed"));
    history.append(refresh("0854", "2026-12-15T06:01:00Z", "failed"));
    history.append(refresh("0803", "2026-12-15T06:02:00Z", "unchanged"));
    // Two rows at the same instant read in the order written, the later first.
    history.append(refresh("0803", "2026-12-15T06:03:00Z", "failed"));
    history.append(refresh("0803", "2026-12-15T06:03:00Z", "refused"));
    history.append(Event::new(Kind::NightlyRun, utc("2026-12-15T06:04:00Z")));
    assert!(history.flush(FLUSH));
    let shown = |events: Vec<Event>| -> Vec<(Option<String>, Option<String>)> {
        events.into_iter().map(|e| (e.project, e.outcome)).collect()
    };
    let row = |project: &str, outcome: &str| (Some(project.to_owned()), Some(outcome.to_owned()));

    assert_eq!(
        shown(history.page(now(), None, 1, 3).unwrap()),
        [row("0803", "refused"), row("0803", "failed"), row("0803", "unchanged")]
    );
    assert_eq!(
        shown(history.page(now(), Some("0803"), 2, 10).unwrap()),
        [row("0803", "unchanged"), row("0803", "refreshed")]
    );
    assert!(history.page(now(), Some("0803"), 4, 10).unwrap().is_empty());
    assert!(history.page(now(), Some("0999"), 0, 10).unwrap().is_empty());
    assert_eq!(history.recent(now(), 1).unwrap()[0].kind, Kind::NightlyRun);
}

#[test]
fn test_projects_lists_each_named_project_once_sorted() {
    let dir = tempfile::tempdir().unwrap();
    let history = opened(&file(&dir));
    history.append(refresh("0854", "2026-12-15T06:00:00Z", "refreshed"));
    history.append(refresh("0803", "2026-12-15T06:01:00Z", "failed"));
    history.append(refresh("0854", "2026-12-15T06:02:00Z", "unchanged"));
    history.append(Event::new(Kind::NightlyRun, utc("2026-12-15T06:04:00Z")));
    assert!(history.flush(FLUSH));

    assert_eq!(history.projects(now()).unwrap(), ["0803", "0854"]);
}

#[test]
fn test_an_override_detail_reads_back_as_written_and_other_text_as_none() {
    for change in [
        OverrideDetail::Add { shortcode: "0854", server: "rdu-31" },
        OverrideDetail::Remove { shortcode: "0854" },
        OverrideDetail::Server { shortcode: "0803", from: "stage", to: "rdu-31" },
    ] {
        let detail = change.to_detail();
        assert_eq!(OverrideDetail::parse(&detail), Some(change), "{detail}");
    }
    assert_eq!(
        OverrideDetail::Server { shortcode: "0803", from: "stage", to: "rdu-31" }.to_detail(),
        "server 0803=stage>rdu-31"
    );
    for other in ["server 0803=stage", "rename 0803", "add 0803", ""] {
        assert_eq!(OverrideDetail::parse(other), None, "{other}");
    }
}

#[test]
fn test_last_outcomes_take_each_projects_latest_ended_refresh() {
    let dir = tempfile::tempdir().unwrap();
    let history = opened(&file(&dir));
    history.append(refresh("0803", "2026-12-14T06:00:00Z", "refreshed"));
    history.append(Event {
        reason: Some("unreachable".to_owned()),
        ..refresh("0803", "2026-12-15T06:00:00Z", "failed")
    });
    // Begun later, ended earlier: the latest to end wins.
    history.append(Event {
        ended_at: Some(utc("2026-12-15T05:00:00Z")),
        ..refresh("0803", "2026-12-15T04:59:00Z", "unchanged")
    });
    history.append(refresh("0854", "2026-12-15T06:10:00Z", "unchanged"));
    let (_key, open) = open_row(Kind::Refresh, Trigger::Page, "2026-12-15T09:00:00Z");
    history.append(Event { project: Some("0854".to_owned()), ..open });
    history.append(Event::new(Kind::Withdrawn, utc("2026-12-15T07:00:00Z")));
    assert!(history.flush(FLUSH));

    let read: Vec<_> = history
        .last_outcomes()
        .unwrap()
        .into_iter()
        .map(|last| (last.project, last.outcome, last.reason))
        .collect();
    assert_eq!(
        read,
        [
            ("0803".to_owned(), Some("failed".to_owned()), Some("unreachable".to_owned())),
            ("0854".to_owned(), Some("unchanged".to_owned()), None),
        ]
    );
}

// ---------------------------------------------------------------- two writers

#[test]
fn test_two_connections_open_a_fresh_file_at_once_and_both_write() {
    let dir = tempfile::tempdir().unwrap();
    let path = file(&dir);
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    let writers: Vec<_> = ["0803", "0854"]
        .into_iter()
        .map(|project| {
            let (path, barrier) = (path.clone(), std::sync::Arc::clone(&barrier));
            std::thread::spawn(move || {
                barrier.wait();
                let history = opened(&path);
                history.append(refresh(project, "2026-12-15T09:00:00Z", "unchanged"));
                assert!(history.flush(FLUSH));
            })
        })
        .collect();
    for writer in writers {
        writer.join().unwrap();
    }

    let mut projects: Vec<_> = opened(&path)
        .recent(now(), 10)
        .unwrap()
        .into_iter()
        .filter_map(|event| event.project)
        .collect();
    projects.sort();
    assert_eq!(projects, ["0803", "0854"]);
}

#[test]
fn test_a_writer_blocked_past_its_busy_timeout_drops_the_entry_and_goes_on() {
    let dir = tempfile::tempdir().unwrap();
    let history = opened(&file(&dir));
    let mut other = Connection::open(file(&dir)).unwrap();
    let held = other.transaction_with_behavior(TransactionBehavior::Exclusive).unwrap();

    history.append(refresh("0803", "2026-12-15T09:00:00Z", "unchanged"));
    assert!(history.flush(FLUSH), "the blocked entry is dropped, not waited for");
    held.rollback().unwrap();
    history.append(refresh("0854", "2026-12-15T09:01:00Z", "unchanged"));
    assert!(history.flush(FLUSH));

    let projects: Vec<_> = history
        .recent(now(), 10)
        .unwrap()
        .into_iter()
        .filter_map(|e| e.project)
        .collect();
    assert_eq!(projects, ["0854"]);
}

#[test]
fn test_with_its_writer_thread_gone_an_entry_is_dropped_and_flush_returns_at_once() {
    let dir = tempfile::tempdir().unwrap();
    // The writer's body never runs, so its receiver is gone as a panicking writer's would be.
    let history = History::open(&file(&dir), |_body| {}).unwrap();
    history.append(Event::new(Kind::Refresh, utc("2026-11-20T01:00:00Z")));
    assert!(history.flush(FLUSH));
    assert!(history.recent(now(), 10).unwrap().is_empty());
}
