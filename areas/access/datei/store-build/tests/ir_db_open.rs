//! Canonical `IrDb::open` test surface (post-cleanup).
//!
//! Covers:
//! - **Idempotency**: opening the same project DB twice is a no-op on the second call (the static
//!   `CREATE TABLE IF NOT EXISTS` batch is harmless on already-initialised DBs).
//! - **R5 — WAL must apply**: smoke that opening a fresh project DB on the local filesystem leaves
//!   `journal_mode=WAL`.
//! - **R6 — corruption**: truncating the DB header surfaces `IrError::Corrupt` with the remediation
//!   message, not a raw rusqlite error.
//!
//! Schema-version refusal is covered by `schema_version_refusal.rs`.
//!
//! Some tests in this file drive a raw `rusqlite::Connection` to set up
//! corrupt state.

use std::io::{Seek, SeekFrom, Write};

use datei_store_build::ir::writes::*;
use datei_store_build::ir::{IrDb, IrError};
use rusqlite::Connection;
use tempfile::NamedTempFile;

/// `IrDb::open` is idempotent — opening twice is a no-op on the second
/// call. The seed `project_meta` rows (`pointer_config_json`,
/// `created_at`) keep their original values across reopens.
#[test]
fn open_is_idempotent() {
    let tmp = NamedTempFile::new().expect("tempfile");
    let path = tmp.path().to_path_buf();

    // First open creates and seeds.
    IrDb::open(&path).expect("open 1").close().expect("close 1");
    // Second open is a no-op.
    IrDb::open(&path).expect("open 2").close().expect("close 2");

    // Inspect raw state to confirm seeds are unique (ON CONFLICT DO
    // NOTHING). Allowed: the IR public API has no read accessor for
    // `project_meta` seed rows by design.
    let conn = Connection::open(&path).expect("inspect");
    let n: i64 = conn
        .query_row("SELECT COUNT(*) FROM project_meta WHERE key='created_at'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 1, "ON CONFLICT seed must keep created_at unique");
}

/// `IrDb::ensure_initialized` is the same idempotent open + close,
/// surfaced as a one-shot helper used by `ProjectState::new`.
#[test]
fn ensure_initialized_creates_and_returns() {
    let tmp = NamedTempFile::new().expect("tempfile");
    let path = tmp.path().to_path_buf();

    IrDb::ensure_initialized(&path).expect("first call creates");
    IrDb::ensure_initialized(&path).expect("second call is a no-op");

    // The file exists and is a valid IR DB — IrDb::open succeeds.
    let db = IrDb::open(&path).expect("post-ensure open");
    db.close().expect("close");
}

/// R5 mitigation surface: a fresh DB on the local POSIX filesystem
/// must have `journal_mode = WAL` after `IrDb::open` returns.
#[test]
fn fresh_db_has_journal_mode_wal() {
    let tmp = NamedTempFile::new().expect("tempfile");
    let path = tmp.path().to_path_buf();
    IrDb::open(&path).expect("open").close().expect("close");

    // Allowed: this test peeks at PRAGMA state via a raw connection
    // to assert the WAL contract holds across the close/reopen
    // boundary, not just within the IrDb that ran the assertion.
    let conn = Connection::open(&path).expect("inspect");
    let mode: String = conn.query_row("PRAGMA journal_mode", [], |r| r.get(0)).expect("journal_mode");
    assert_eq!(mode.to_ascii_lowercase(), "wal");
}

/// R6 mitigation surface: corrupting the DB header — overwriting the
/// SQLite magic string — surfaces `IrError::Corrupt` with the
/// remediation message.
#[test]
fn corrupt_db_header_surfaces_irerror_corrupt() {
    let tmp = NamedTempFile::new().expect("tempfile");
    let path = tmp.path().to_path_buf();

    // First create a valid DB so the file has SQLite contents to
    // corrupt; otherwise SQLite happily creates a new DB on top of an
    // empty file and we never exercise the corruption path.
    IrDb::open(&path).expect("create").close().expect("close");

    // Stomp the SQLite magic string at offset 0 with garbage.
    {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .expect("open file for write");
        f.seek(SeekFrom::Start(0)).expect("seek");
        f.write_all(b"NOT-A-DB-XXXXXXX").expect("write garbage");
        f.flush().expect("flush");
    }

    let err = match IrDb::open(&path) {
        Ok(_) => panic!("must error on corrupt header"),
        Err(e) => e,
    };
    match &err {
        IrError::Corrupt { .. } => {
            let msg = err.to_string();
            assert!(
                msg.contains("Delete the project DB and reload"),
                "expected R6 remediation message, got: {msg}"
            );
        }
        other => panic!("expected IrError::Corrupt, got {other:?}"),
    }
}

/// Post-v8 each call to `IrDb::ensure_view` creates a new row. Two
/// calls with the same label produce two distinct view ids, both
/// carrying that label. The internal `views.name` column is set to a
/// deterministic `view-{rowid}` id-string so downstream joins
/// (output_assets) keep working.
#[test]
fn ensure_view_always_creates_new_row() {
    let tmp = NamedTempFile::new().expect("tempfile");
    let path = tmp.path().to_path_buf();

    let mut db = IrDb::open(&path).expect("open for ensure_view");
    let v1 = db.ensure_view("vw").expect("first insert");
    let v2 = db.ensure_view("vw").expect("second insert creates a new row");
    assert_ne!(v1, v2, "post-v8 each ensure_view creates a new row");

    // Different label -> different row (obviously).
    let v3 = db.ensure_view("vw2").expect("new label");
    assert_ne!(v1, v3);
    assert_ne!(v2, v3);

    // `list_views()` returns all three rows.
    let views = db.list_views().expect("list views");
    assert_eq!(views.len(), 3);
}
