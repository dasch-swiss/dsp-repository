//! A rollback-journal snapshot is opened `immutable=1` through a `file:`
//! URI; a path with a space, `?`, `#` and `%` must reach SQLite intact.

use datei_store_build::ir::db::backup_loaded_snapshot;
use datei_store_build::ir::output::upsert_output_asset_in_conn;
use datei_store_build::ir::readonly::{JournalMode, ReadDb, ReadModel};
use datei_store_build::ir::writes::*;
use datei_store_build::ir::IrDb;
use tempfile::TempDir;

#[tokio::test]
async fn a_snapshot_in_a_directory_with_reserved_characters_opens_immutable_and_reads() {
    let tmp = TempDir::new().expect("tempdir");
    let live = tmp.path().join("live.sqlite");
    let mut db = IrDb::open(&live).expect("open writer");
    db.with_lifecycle_tx(|tx| upsert_output_asset_in_conn(tx.conn(), "probe", None, b"body { }", "text/css"))
        .expect("seed asset");
    db.close().expect("close writer");

    let dir = tmp.path().join("a snapshot? dir#%41");
    std::fs::create_dir_all(&dir).expect("mkdir");
    let snapshot = dir.join(".tei-ir.sqlite");
    backup_loaded_snapshot(&live, &snapshot).expect("snapshot");

    let ro = ReadModel::open(&snapshot, JournalMode::Rollback).await.expect("open");
    assert!(ro.is_immutable());
    let asset = ro.read_output_asset("probe").await.expect("read").expect("the seeded row");
    assert_eq!(asset.bytes, b"body { }");
}

#[tokio::test]
async fn a_wal_database_opens_as_a_regular_read_only_database() {
    let tmp = TempDir::new().expect("tempdir");
    let live = tmp.path().join("live.sqlite");
    let mut db = IrDb::open(&live).expect("open writer");
    db.with_lifecycle_tx(|tx| upsert_output_asset_in_conn(tx.conn(), "probe", None, b"body { }", "text/css"))
        .expect("seed asset");

    let ro = ReadModel::open(&live, JournalMode::Wal).await.expect("open beside the writer");
    assert!(!ro.is_immutable());
    let asset = ro.read_output_asset("probe").await.expect("read").expect("the seeded row");
    assert_eq!(asset.bytes, b"body { }");
    db.close().expect("close writer");
}
