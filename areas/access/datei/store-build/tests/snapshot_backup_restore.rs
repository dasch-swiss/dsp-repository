//! Binary snapshot backup (`VACUUM INTO`).
//!
//! - a snapshot opens as a valid DB at the current schema version;
//! - a backup captures only committed state;
//! - a WAL checkpoint leaves the DB openable.
//!
//! Uses raw `rusqlite::Connection` to read back rows independently of
//! `IrDb`.

use datei_store_build::ir::db::{self as ir_db, insert_view_in_conn};
use datei_store_build::ir::writes::*;
use datei_store_build::ir::IrDb;
use datei_store_build_testing::support::copy_read_model;
use rusqlite::Connection;
use tempfile::TempDir;

/// Create a project IR DB at `path` containing one recognisable view,
/// and return that view's label.
fn seed_project(path: &std::path::Path) -> String {
    let mut db = IrDb::open(path).expect("open project db");
    let label = "Snapshot Fixture View".to_string();
    db.with_lifecycle_tx(|tx| insert_view_in_conn(tx.conn(), &label))
        .expect("insert view");
    db.close().expect("close");
    label
}

/// Count views carrying `label` in the DB at `path`, via a bare
/// connection (independent of `IrDb`).
fn count_views_with_label(path: &std::path::Path, label: &str) -> i64 {
    let conn = Connection::open(path).expect("open for read");
    let n: i64 = conn
        .query_row("SELECT COUNT(1) FROM views WHERE label = ?1", [label], |r| r.get(0))
        .expect("count views");
    conn.close().expect("close read conn");
    n
}

#[test]
fn snapshot_is_valid_db_at_current_schema_version() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join(".tei-ir.sqlite");
    seed_project(&db_path);

    let snap = dir.path().join("snapshot.sqlite");
    copy_read_model(&db_path, &snap).expect("backup");

    // The snapshot opens cleanly and reports the current schema version.
    let conn = Connection::open(&snap).expect("open snapshot");
    let v: i64 = conn
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .expect("user_version");
    assert_eq!(v as u32, IrDb::SCHEMA_VERSION);
    conn.close().unwrap();
}

/// "backup captures only committed state": a row written in another
/// connection's still-open transaction is not in the snapshot.
#[test]
fn backup_captures_only_committed_state() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join(".tei-ir.sqlite");
    let committed = seed_project(&db_path); // one committed view

    // Hold an uncommitted write in a second connection: insert a view
    // inside a transaction that we deliberately never commit.
    let mut holder = Connection::open(&db_path).expect("holder conn");
    holder
        .execute_batch("PRAGMA journal_mode=WAL; PRAGMA busy_timeout=5000;")
        .unwrap();
    let tx = holder.transaction().expect("begin");
    tx.execute("INSERT INTO views(name, label) VALUES('uncommitted', 'UNCOMMITTED VIEW')", [])
        .expect("insert uncommitted");
    // tx is still open (not committed) while we take the snapshot.

    let snap = dir.path().join("snapshot.sqlite");
    copy_read_model(&db_path, &snap).expect("backup");

    drop(tx); // rolls back the uncommitted write
    holder.close().unwrap();

    assert_eq!(
        count_views_with_label(&snap, &committed),
        1,
        "committed view is in the snapshot"
    );
    assert_eq!(
        count_views_with_label(&snap, "UNCOMMITTED VIEW"),
        0,
        "uncommitted view must NOT be in the snapshot"
    );
}

#[test]
fn checkpoint_wal_leaves_db_openable() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join(".tei-ir.sqlite");
    seed_project(&db_path);

    ir_db::checkpoint_wal(&db_path).expect("checkpoint");
    IrDb::open(&db_path).expect("open after checkpoint").close().unwrap();
}
