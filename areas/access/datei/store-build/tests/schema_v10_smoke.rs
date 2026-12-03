//! Phase 0 acceptance gate for the IR-as-single-source-of-truth
//! refactor (schema v10).
//!
//! Asserts that the two new tables (`view_files`, `view_config`) are
//! present in a freshly-opened in-memory IR with the FK semantics
//! mandated by REQ-5.5:
//!
//! - `view_files.view_id` → `views(id)` ON DELETE CASCADE
//! - `view_files.source_file_id` → `source_files(id)` ON DELETE RESTRICT
//! - `view_config.view_id` → `views(id)` ON DELETE CASCADE
//!
//! Plus runtime gates: an FK violation when binding to a missing
//! source_file id, and cascade deletion of view-owned rows when the
//! parent view row is removed.
//!
//! All FK assertions match `PRAGMA foreign_key_list(...)` rows by
//! their `table` column (the parent-table name) rather than by ordinal
//! position — the column order in the pragma view is documented but
//! the row order is not, and matching by name keeps the test robust
//! against future DDL reorderings (review nice-to-have N-15).

use datei_store_build::ir::writes::*;
use datei_store_build::ir::{IrDb, IrError, SCHEMA_VERSION};
use rusqlite::params;

/// A `foreign_key_list` row, filtered to the columns this test needs.
#[derive(Debug, Clone)]
struct FkRow {
    /// Parent table (`views`, `source_files`, ...).
    table: String,
    /// `'CASCADE'`, `'RESTRICT'`, `'NO ACTION'`, etc.
    on_delete: String,
}

/// Open a fresh in-memory IR DB.
fn fresh_db() -> IrDb {
    IrDb::open_in_memory().expect("open in-memory IR")
}

/// Read FK rows for `child_table` via a lifecycle TX (the only way
/// for an integration test to get a borrowed `&Connection` without
/// poking the crate-private `IrDb::conn` accessor).
fn fk_rows(db: &mut IrDb, child_table: &str) -> Vec<FkRow> {
    let mut out = Vec::new();
    db.with_lifecycle_tx(|tx| {
        let conn = tx.conn();
        let mut stmt = conn.prepare(&format!("PRAGMA foreign_key_list('{child_table}')"))?;
        let rows = stmt
            .query_map([], |r| {
                // PRAGMA foreign_key_list columns:
                //   0:id 1:seq 2:table 3:from 4:to 5:on_update 6:on_delete 7:match
                Ok(FkRow {
                    table: r.get::<_, String>(2)?,
                    on_delete: r.get::<_, String>(6)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        out = rows;
        Ok::<(), IrError>(())
    })
    .expect("lifecycle tx for PRAGMA read");
    out
}

#[test]
fn schema_version_matches_the_ddl() {
    let db = fresh_db();
    assert_eq!(
        db.schema_version().expect("read user_version"),
        SCHEMA_VERSION,
        "PRAGMA user_version must be stamped by init_schema"
    );
    assert_eq!(SCHEMA_VERSION, 69, "schema version must match the current DDL");
}

#[test]
fn view_files_fk_semantics() {
    let mut db = fresh_db();
    let rows = fk_rows(&mut db, "view_files");
    assert_eq!(rows.len(), 2, "view_files must declare exactly 2 foreign keys, got {rows:?}");
    let to_views = rows
        .iter()
        .find(|r| r.table == "views")
        .expect("view_files must reference views by parent-table name");
    assert_eq!(
        to_views.on_delete.to_ascii_uppercase(),
        "CASCADE",
        "view_files.view_id → views must be ON DELETE CASCADE"
    );
    let to_sf = rows
        .iter()
        .find(|r| r.table == "source_files")
        .expect("view_files must reference source_files by parent-table name");
    assert_eq!(
        to_sf.on_delete.to_ascii_uppercase(),
        "RESTRICT",
        "view_files.source_file_id → source_files must be ON DELETE RESTRICT"
    );
}

#[test]
fn view_config_fk_semantics() {
    let mut db = fresh_db();
    let rows = fk_rows(&mut db, "view_config");
    assert_eq!(rows.len(), 1, "view_config must declare exactly 1 foreign key, got {rows:?}");
    let to_views = rows
        .iter()
        .find(|r| r.table == "views")
        .expect("view_config must reference views");
    assert_eq!(
        to_views.on_delete.to_ascii_uppercase(),
        "CASCADE",
        "view_config.view_id → views must be ON DELETE CASCADE"
    );
}

#[test]
fn inserting_view_files_with_missing_source_file_fails_fk() {
    // Create a valid view but no source_files row. An insert into
    // view_files that references a non-existent source_files.id must
    // be rejected by SQLite when foreign_keys=ON.
    let mut db = fresh_db();
    let view_id = db.ensure_view("vw").expect("create view");

    let err = db
        .with_lifecycle_tx(|tx| {
            tx.conn().execute(
                "INSERT INTO view_files(view_id, source_file_id, kind, sort_index) \
                 VALUES(?1, 9999, 'tei', 0)",
                params![view_id.0],
            )?;
            Ok::<(), IrError>(())
        })
        .expect_err("FK violation expected");

    let msg = err.to_string().to_ascii_lowercase();
    assert!(
        msg.contains("foreign key") || msg.contains("constraint"),
        "expected FK constraint error, got: {err:?}"
    );
}

#[test]
fn deleting_views_row_cascades_to_view_files_and_view_config() {
    // After binding a view to a source file and writing a couple of
    // KV rows, deleting the parent `views` row must remove the
    // children via ON DELETE CASCADE on both child tables.
    let mut db = fresh_db();
    let view_id = db.ensure_view("vw").expect("create view");

    db.with_lifecycle_tx(|tx| {
        let conn = tx.conn();
        // Register a source file inline so view_files has something to
        // bind to. Bypasses the public `register_source_file_in_conn`
        // helper to keep this test purely about the v9 schema.
        conn.execute(
            "INSERT INTO source_files(original_path, storage_path, registered, category) \
             VALUES('a.xml', 'storage/a.xml', 1, 'tei')",
            [],
        )?;
        let sf_id: i64 = conn.last_insert_rowid();

        conn.execute(
            "INSERT INTO view_files(view_id, source_file_id, kind, sort_index) \
             VALUES(?1, ?2, 'tei', 0)",
            params![view_id.0, sf_id],
        )?;
        conn.execute(
            "INSERT INTO view_config(view_id, key, value) VALUES(?1, 'view.title', 'Hello')",
            params![view_id.0],
        )?;
        conn.execute(
            "INSERT INTO view_config(view_id, key, value) VALUES(?1, 'view.subtitle', 'World')",
            params![view_id.0],
        )?;
        Ok::<(), IrError>(())
    })
    .expect("seed children");

    // Sanity check the children are present before deletion.
    db.with_lifecycle_tx(|tx| {
        let conn = tx.conn();
        let n_files: i64 =
            conn.query_row("SELECT COUNT(*) FROM view_files WHERE view_id = ?1", params![view_id.0], |r| {
                r.get(0)
            })?;
        let n_cfg: i64 =
            conn.query_row("SELECT COUNT(*) FROM view_config WHERE view_id = ?1", params![view_id.0], |r| {
                r.get(0)
            })?;
        assert_eq!(n_files, 1);
        // The two seeded rows plus the kind and chunking every view is
        // inserted with.
        assert_eq!(n_cfg, 4);
        Ok::<(), IrError>(())
    })
    .expect("seed sanity check");

    // Delete the parent view. CASCADE must remove view_files and
    // view_config children. The source_files row is NOT deleted by
    // this cascade — the RESTRICT on view_files.source_file_id only
    // applies when the child source_files row is being deleted; here
    // we're removing the parent view, and CASCADE removes the
    // view_files row atomically with the parent.
    db.with_lifecycle_tx(|tx| {
        tx.conn().execute("DELETE FROM views WHERE id = ?1", params![view_id.0])?;
        Ok::<(), IrError>(())
    })
    .expect("delete parent view");

    db.with_lifecycle_tx(|tx| {
        let conn = tx.conn();
        let n_files: i64 =
            conn.query_row("SELECT COUNT(*) FROM view_files WHERE view_id = ?1", params![view_id.0], |r| {
                r.get(0)
            })?;
        let n_cfg: i64 =
            conn.query_row("SELECT COUNT(*) FROM view_config WHERE view_id = ?1", params![view_id.0], |r| {
                r.get(0)
            })?;
        assert_eq!(n_files, 0, "view_files children must cascade-delete");
        assert_eq!(n_cfg, 0, "view_config children must cascade-delete");
        let n_sf: i64 = conn.query_row("SELECT COUNT(*) FROM source_files", [], |r| r.get(0))?;
        assert_eq!(n_sf, 1, "source_files row survives parent view delete");
        Ok::<(), IrError>(())
    })
    .expect("post-delete sanity check");
}

#[test]
fn source_files_row_with_live_view_files_binding_cannot_be_deleted() {
    // ON DELETE RESTRICT means deleting a `source_files` row that has
    // a live binding in `view_files` must fail. This is the
    // counterpart guarantee to the cascade test above: the view
    // owns the binding, but the source file is RESTRICT-protected
    // against accidental removal while bound.
    let mut db = fresh_db();
    let view_id = db.ensure_view("vw").expect("create view");

    let sf_id = db
        .with_lifecycle_tx(|tx| {
            let conn = tx.conn();
            conn.execute(
                "INSERT INTO source_files(original_path, storage_path, registered, category) \
                 VALUES('a.xml', 'storage/a.xml', 1, 'tei')",
                [],
            )?;
            let id: i64 = conn.last_insert_rowid();
            conn.execute(
                "INSERT INTO view_files(view_id, source_file_id, kind, sort_index) \
                 VALUES(?1, ?2, 'tei', 0)",
                params![view_id.0, id],
            )?;
            Ok::<i64, IrError>(id)
        })
        .expect("seed binding");

    let err = db
        .with_lifecycle_tx(|tx| {
            tx.conn().execute("DELETE FROM source_files WHERE id = ?1", params![sf_id])?;
            Ok::<(), IrError>(())
        })
        .expect_err("RESTRICT must block deletion of bound source_files row");

    let msg = err.to_string().to_ascii_lowercase();
    assert!(
        msg.contains("foreign key") || msg.contains("constraint"),
        "expected FK RESTRICT error, got: {err:?}"
    );
}
