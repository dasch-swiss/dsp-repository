//! Behavioural gate for the stray-IR cleanup snippet.
//!
//! Any stray `.tei-ir.sqlite*` found outside the canonical project-root
//! location must be checkpointed (`PRAGMA wal_checkpoint(TRUNCATE)`)
//! before deletion, and the wal/shm sidecars must also be removed
//! ("wal/shm resurrection" risk). Without the checkpoint, a future
//! reader of the project DB could replay truncated WAL frames against
//! a missing main file.
//!
//! This test exercises the snippet end-to-end against a real SQLite
//! file forced into WAL mode and asserts the post-condition: zero
//! `*.sqlite*` files survive under the cleanup directory.

use std::fs;
use std::path::Path;

use rusqlite::Connection;
use tempfile::TempDir;

/// The cleanup snippet, lifted into a function so the test can
/// exercise it. Any change here must keep the
/// `wal_checkpoint(TRUNCATE)` BEFORE the file deletion.
///
/// `Connection::open` is normally banned project-wide in favour of
/// `IrDb::open` (which refuses a DB of another schema version and
/// asserts WAL). A stray DB is only drained of its WAL and removed,
/// whatever its version. The `#[allow]` is the documented exception
/// for this single cleanup path.
fn cleanup_stray_ir_db(path: &Path) -> rusqlite::Result<()> {
    // Drain WAL before deletion so future reads of the project DB
    // never replay truncated WAL frames against a missing main file.
    let conn = Connection::open(path)?;
    conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
    drop(conn);
    // Remove the main file plus any sidecars rusqlite may have
    // produced (`-wal`, `-shm`). `remove_file` errors are
    // intentionally swallowed for the sidecars: if the WAL was fully
    // drained the `-shm` file may or may not survive depending on
    // SQLite version.
    fs::remove_file(path).expect("remove main db");
    let _ = fs::remove_file(path.with_extension("sqlite-wal"));
    let _ = fs::remove_file(path.with_extension("sqlite-shm"));
    // Also try the more common naming where the suffix is appended
    // to the full filename, not the stem.
    let parent = path.parent().expect("parent dir");
    let file = path.file_name().expect("file name").to_string_lossy();
    let _ = fs::remove_file(parent.join(format!("{file}-wal")));
    let _ = fs::remove_file(parent.join(format!("{file}-shm")));
    Ok(())
}

#[test]
fn cleanup_snippet_leaves_no_sqlite_artifacts() {
    let temp = TempDir::new().unwrap();
    let dir = temp.path().to_path_buf();
    let db_path = dir.join(".tei-ir.sqlite");

    // Create a real SQLite DB in WAL mode and write a row so the
    // -wal and -shm sidecars actually materialise on disk. We bypass
    // `IrDb::open` here on purpose: the fixture must mimic a stray
    // DB without our schema, so raw `Connection::open` is the
    // appropriate primitive.
    {
        let conn = Connection::open(&db_path).expect("open db");
        conn.pragma_update(None, "journal_mode", "WAL").expect("force WAL");
        conn.execute_batch("CREATE TABLE t (id INTEGER); INSERT INTO t VALUES (1);")
            .expect("write row");
        // Drop the connection without an explicit checkpoint so the
        // WAL/shm files are present at the moment of cleanup. This
        // is the realistic shape of a stray DB.
    }

    // Sanity: the cleanup directory must contain at least the main
    // DB file before we start. The -wal / -shm files may or may not
    // exist depending on SQLite's autocheckpoint behaviour; the
    // important thing is that *some* SQLite artifact is present.
    let sqlite_artifacts_before = count_sqlite_files(&dir);
    assert!(
        sqlite_artifacts_before >= 1,
        "fixture must produce at least one *.sqlite* file before cleanup; got {}",
        sqlite_artifacts_before
    );

    cleanup_stray_ir_db(&db_path).expect("cleanup");

    // Post-condition: zero `*.sqlite*` files survive — the resulting
    // directory must contain exactly zero `*.sqlite*` files.
    let surviving = list_sqlite_files(&dir);
    assert!(
        surviving.is_empty(),
        "cleanup must remove all *.sqlite* files; survivors: {:?}",
        surviving
    );
}

fn list_sqlite_files(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(rd) = fs::read_dir(dir) {
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.contains(".sqlite") {
                out.push(name);
            }
        }
    }
    out.sort();
    out
}

fn count_sqlite_files(dir: &Path) -> usize {
    list_sqlite_files(dir).len()
}
