//! A read model stamped with another schema version is refused by both
//! `IrDb::open` and `ReadModel::open`; a new file is initialised.

use std::path::PathBuf;

use datei_store::ir::readonly::{JournalMode, ReadModel};
use datei_store::ir::{IrDb, IrError};
use rusqlite::Connection;
use tempfile::TempDir;

const OTHER_VERSION: u32 = 62;

/// A DB file created by `IrDb::open` and re-stamped to `OTHER_VERSION`.
fn restamped() -> (TempDir, PathBuf) {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join(".tei-ir.sqlite");
    IrDb::open(&path).unwrap().close().unwrap();
    let conn = Connection::open(&path).unwrap();
    conn.pragma_update(None, "user_version", OTHER_VERSION).unwrap();
    conn.close().map_err(|(_, e)| e).unwrap();
    (dir, path)
}

/// A plain SQLite file in rollback-journal mode, stamped `version`.
fn rollback_journal_file(version: i64) -> (TempDir, PathBuf) {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join(".tei-ir.sqlite");
    let conn = Connection::open(&path).unwrap();
    let mode: String = conn
        .pragma_update_and_check(None, "journal_mode", "DELETE", |r| r.get(0))
        .unwrap();
    assert_eq!(mode, "delete");
    conn.execute_batch("CREATE TABLE t (x INTEGER);").unwrap();
    conn.pragma_update(None, "user_version", version).unwrap();
    conn.close().map_err(|(_, e)| e).unwrap();
    (dir, path)
}

fn assert_refusal(err: IrError, path: &std::path::Path) {
    let msg = err.to_string();
    assert!(
        matches!(
            err,
            IrError::SchemaVersionMismatch { found: 62, expected, .. }
                if expected == IrDb::SCHEMA_VERSION
        ),
        "{msg}"
    );
    assert!(msg.contains("v62"), "{msg}");
    assert!(msg.contains(&format!("v{}", IrDb::SCHEMA_VERSION)), "{msg}");
    assert!(msg.contains("Rebuild"), "{msg}");
    assert!(msg.contains(&path.display().to_string()), "{msg}");
}

#[test]
fn ir_db_open_refuses_another_version_and_leaves_its_stamp() {
    let (_dir, path) = restamped();
    let err = IrDb::open(&path).err().expect("must refuse");
    assert_refusal(err, &path);
    let conn = Connection::open(&path).unwrap();
    let v: u32 = conn.pragma_query_value(None, "user_version", |r| r.get(0)).unwrap();
    assert_eq!(v, OTHER_VERSION);
}

#[tokio::test]
async fn read_only_open_refuses_another_version() {
    let (_dir, path) = restamped();
    let err = ReadModel::open(&path, JournalMode::Wal).await.err().expect("must refuse");
    assert_refusal(err, &path);
}

#[test]
fn a_new_file_opens_at_the_current_version() {
    let dir = TempDir::new().unwrap();
    let db = IrDb::open(&dir.path().join("new.sqlite")).unwrap();
    assert_eq!(db.schema_version().unwrap(), IrDb::SCHEMA_VERSION);
}

#[test]
fn ir_db_open_refuses_a_rollback_journal_file_without_converting_it() {
    let (dir, path) = rollback_journal_file(i64::from(OTHER_VERSION));
    let err = IrDb::open(&path).err().expect("must refuse");
    assert_refusal(err, &path);
    let header = std::fs::read(&path).unwrap();
    assert_eq!((header[18], header[19]), (1, 1), "journal mode must stay DELETE");
    assert!(!dir.path().join(".tei-ir.sqlite-wal").exists());
}

#[tokio::test]
async fn read_only_open_refuses_a_rollback_journal_file() {
    let (_dir, path) = rollback_journal_file(i64::from(OTHER_VERSION));
    let err = ReadModel::open(&path, JournalMode::Wal).await.err().expect("must refuse");
    assert_refusal(err, &path);
}

#[test]
fn a_negative_user_version_is_refused_as_is() {
    let (_dir, path) = rollback_journal_file(-1);
    let err = IrDb::open(&path).err().expect("must refuse");
    let msg = err.to_string();
    assert!(matches!(err, IrError::SchemaVersionMismatch { found: -1, .. }), "{msg}");
    assert!(msg.contains("v-1"), "{msg}");
}
