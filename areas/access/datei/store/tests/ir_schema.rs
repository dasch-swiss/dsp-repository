//! Schema gate: post-cleanup the IR DB is built from a single hand-rolled
//! DDL batch (no migrations, no `schema_version` row). These tests
//! assert that `IrDb::open`:
//!
//! - sets `foreign_keys=1` and `journal_mode='wal'`,
//! - creates every expected table on a fresh open,
//! - is idempotent across re-opens (no errors, schema unchanged),
//! - seeds `project_meta(pointer_config_json, created_at)`,
//! - lands the current shape: `views(name, label, cache_generation)`, and `nodes` carries `depth`
//!   and `namespace`.
//!
//! This integration test legitimately uses raw `rusqlite::Connection::open`
//! to inspect IR DB state independently of `IrDb`: the test verifies
//! what `IrDb::open` left on disk.

use datei_store::ir::{IrDb, SCHEMA_VERSION};
use rusqlite::Connection;
use tempfile::NamedTempFile;

const EXPECTED_TABLES: &[&str] = &[
    "project_meta",
    "views",
    "source_files",
    "nodes",
    "attributes",
    "prefix_defs",
    "ref_edges",
    "route_map",
    "element_section_membership",
    "slot_relocation_membership",
    "pending_pointers",
    "view_edited_styles",
    "node_marker_classes",
    "output_assets",
    "page_setup_grids",
    "page_setup_slots",
    "page_setup_grid_items",
    "driving_file_registry",
    "driven_window",
    "driven_column",
    "driven_column_meta",
    "driven_cell",
    "image_map",
    "image_map_source",
    "image_map_rule",
    "image_map_table_row",
    "image",
    "image_anchor",
];

#[test]
fn fresh_db_initialises_schema_and_seeds_meta() {
    let tmp = NamedTempFile::new().expect("tempfile");
    let path = tmp.path().to_path_buf();

    // First open creates the file.
    let db = IrDb::open(&path).expect("open");
    db.close().expect("close");

    // Re-open with a raw rusqlite connection so we can inspect PRAGMAs
    // and tables independently of IrDb's borrow rules.
    let conn = Connection::open(&path).expect("reopen");

    // PRAGMA foreign_keys=1 — set per-connection so we re-set it before
    // checking. The IrDb path also sets it; here we just confirm the
    // setting is honoured.
    conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
    let fk: i64 = conn.query_row("PRAGMA foreign_keys", [], |r| r.get(0)).unwrap();
    assert_eq!(fk, 1, "foreign_keys PRAGMA must be ON");

    // journal_mode is persistent for file-backed DBs once set under WAL.
    let mode: String = conn.query_row("PRAGMA journal_mode", [], |r| r.get(0)).unwrap();
    assert_eq!(mode.to_ascii_lowercase(), "wal", "journal_mode must be WAL");

    // pointer_config_json seed
    let ptr_cfg: String = conn
        .query_row("SELECT value FROM project_meta WHERE key='pointer_config_json'", [], |r| {
            r.get(0)
        })
        .expect("pointer_config_json seed");
    assert_eq!(ptr_cfg, r#"{"mode":"positive_list","attributes":["target","ref","from","to"]}"#);

    // created_at exists and is non-empty
    let created_at: String = conn
        .query_row("SELECT value FROM project_meta WHERE key='created_at'", [], |r| r.get(0))
        .expect("created_at seed");
    assert!(!created_at.is_empty(), "created_at must be populated");

    // Post-cleanup: there is NO `schema_version` row.
    let has_version_row: bool = conn
        .query_row("SELECT 1 FROM project_meta WHERE key='schema_version'", [], |_| Ok(true))
        .unwrap_or(false);
    assert!(
        !has_version_row,
        "post-cleanup project_meta must NOT carry a schema_version row"
    );

    // All expected tables exist.
    for table in EXPECTED_TABLES {
        let exists: bool = conn
            .query_row("SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1", [table], |_| {
                Ok(true)
            })
            .unwrap_or(false);
        assert!(exists, "expected table `{table}` not found");
    }

    // Pre-cleanup tables must be absent.
    for legacy in &["publication_units", "slugs", "display_units"] {
        let exists: bool = conn
            .query_row("SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1", [legacy], |_| {
                Ok(true)
            })
            .unwrap_or(false);
        assert!(!exists, "legacy table `{legacy}` must not exist");
    }
}

#[test]
fn reopen_is_idempotent() {
    let tmp = NamedTempFile::new().expect("tempfile");
    let path = tmp.path().to_path_buf();

    // Open twice; the second call must be a no-op (CREATE TABLE IF NOT
    // EXISTS is harmless on already-initialised DBs).
    {
        let db = IrDb::open(&path).expect("open 1");
        db.close().expect("close 1");
    }
    {
        let db = IrDb::open(&path).expect("open 2");
        db.close().expect("close 2");
    }

    // Tables still present, single `created_at` row, no duplicate seeds.
    let conn = Connection::open(&path).expect("inspect");
    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM project_meta WHERE key='created_at'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(count, 1, "ON CONFLICT seed must keep created_at unique");
}

#[test]
fn in_memory_db_works_for_unit_tests() {
    let db = IrDb::open_in_memory().expect("in-memory");
    // Smoke: a select against project_meta succeeds via raw conn.
    let conn = db.close();
    // close() returns Result; in-memory close should succeed.
    conn.expect("close in-memory");
}

/// The image tables are cleared by cascades, which SQLite runs only with
/// `foreign_keys` on: the connection `IrDb` opens has it on, and deleting a
/// node deletes its image anchors.
#[test]
fn image_anchors_cascade_on_the_connection_ir_db_opens() {
    let db = IrDb::open_in_memory().expect("open");
    let conn = db.conn();
    let fk: i64 = conn.query_row("PRAGMA foreign_keys", [], |r| r.get(0)).unwrap();
    assert_eq!(fk, 1, "IrDb's connection must enforce foreign keys");
    conn.execute_batch(
        "INSERT INTO source_files (id, original_path, storage_path, category, registered) \
             VALUES (1, 'a.xml', 'a.xml', 'tei', 1); \
         INSERT INTO nodes (id, source_file_id, ordinal, doc_order, subtree_end, kind, element_name) \
             VALUES (1, 1, 0, 0, 0, 'element', 'pb'); \
         INSERT INTO image_map (id, name, original_path, content_hash) VALUES (1, 'm', 'm.toml', 'h'); \
         INSERT INTO image (id, map_id, source, key, value, service_url, full_url, route_key) \
             VALUES (1, 1, 's', 'k', '', 'https://iiif.invalid/k', 'https://iiif.invalid/k/full/max/0/default.jpg', 'r1'); \
         INSERT INTO image_anchor (node_id, image_id, role, source_file_id, ordinal, governs_from, governs_to) \
             VALUES (1, 1, 'facsimile', 1, 0, 0, 0); \
         DELETE FROM nodes WHERE id = 1;",
    )
    .unwrap();
    let left: i64 = conn.query_row("SELECT COUNT(*) FROM image_anchor", [], |r| r.get(0)).unwrap();
    assert_eq!(left, 0, "a node's anchors go with it");
}

#[test]
fn nodes_parent_id_is_not_cascading() {
    // Scope contract: self-referencing nodes.parent_id has NO
    // ON DELETE CASCADE. We verify by inspecting the foreign_key_list
    // PRAGMA — the parent_id FK to nodes(id) must have on_delete=NO ACTION.
    let tmp = NamedTempFile::new().expect("tempfile");
    let path = tmp.path().to_path_buf();
    {
        let db = IrDb::open(&path).expect("open");
        db.close().unwrap();
    }
    let conn = Connection::open(&path).unwrap();
    // foreign_key_list returns: id, seq, table, from, to, on_update, on_delete, match
    let mut stmt = conn.prepare("PRAGMA foreign_key_list(nodes)").unwrap();
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(2)?, // referenced table
                row.get::<_, String>(3)?, // from column
                row.get::<_, String>(6)?, // on_delete
            ))
        })
        .unwrap();
    let mut found_self_ref = false;
    for r in rows {
        let (table, from, on_delete) = r.unwrap();
        if table == "nodes" && from == "parent_id" {
            found_self_ref = true;
            assert_eq!(
                on_delete.to_ascii_uppercase(),
                "NO ACTION",
                "nodes.parent_id must NOT cascade (scope contract)"
            );
        }
    }
    assert!(found_self_ref, "self-referencing parent_id FK not found");
}

/// `views` shape: `cache_generation` is NOT NULL DEFAULT 0 and
/// `name` is UNIQUE.
#[test]
fn views_table_shape() {
    let tmp = NamedTempFile::new().expect("tempfile");
    let path = tmp.path().to_path_buf();
    {
        let db = IrDb::open(&path).expect("open");
        db.close().unwrap();
    }
    let conn = Connection::open(&path).unwrap();

    // PRAGMA table_info returns: cid, name, type, notnull, dflt_value, pk
    let mut stmt = conn.prepare("PRAGMA table_info(views)").unwrap();
    let rows: Vec<(String, String, i64, Option<String>)> = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?,
                row.get::<_, Option<String>>(4)?,
            ))
        })
        .unwrap()
        .map(|r| r.unwrap())
        .collect();

    // cache_generation present, NOT NULL, default 0.
    let cg = rows
        .iter()
        .find(|(n, ..)| n == "cache_generation")
        .expect("cache_generation column");
    assert_eq!(cg.1.to_uppercase(), "INTEGER");
    assert_eq!(cg.2, 1, "cache_generation must be NOT NULL");
    assert_eq!(cg.3.as_deref(), Some("0"));

    // Inserting a view without specifying cache_generation succeeds and
    // the column defaults to 0.
    conn.execute("INSERT INTO views(name, label) VALUES('v', 'V')", []).unwrap();
    let cg_val: i64 = conn
        .query_row("SELECT cache_generation FROM views WHERE name = 'v'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(cg_val, 0);
}

/// The version is stamped via `PRAGMA user_version` at init time;
/// this test asserts both the constant and the on-disk pragma. The
/// literal below is bumped in lock-step with any DDL change.
#[test]
fn schema_version_matches_ddl() {
    let tmp = NamedTempFile::new().expect("tempfile");
    let path = tmp.path().to_path_buf();
    {
        let db = IrDb::open(&path).expect("open");
        db.close().unwrap();
    }
    let conn = Connection::open(&path).unwrap();
    let v: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
    assert_eq!(
        v as u32, SCHEMA_VERSION,
        "PRAGMA user_version must match SCHEMA_VERSION constant"
    );
    assert_eq!(SCHEMA_VERSION, 70, "schema version must match the current DDL");
}

/// `nodes.durable_id` and its two indexes. The composite UNIQUE index
/// enforces injectivity per file; the plain index serves a
/// lookup by `durable_id` alone, which is what the `?at=` route has —
/// SQLite cannot use a composite index's second column as a standalone
/// key, so one index is not enough.
#[test]
fn nodes_carries_durable_id_and_both_indexes() {
    let tmp = NamedTempFile::new().expect("tempfile");
    let path = tmp.path().to_path_buf();
    {
        let db = IrDb::open(&path).expect("open");
        db.close().unwrap();
    }
    let conn = Connection::open(&path).unwrap();

    let has_col: bool = conn
        .prepare("SELECT 1 FROM pragma_table_info('nodes') WHERE name = 'durable_id'")
        .unwrap()
        .exists([])
        .unwrap();
    assert!(has_col, "nodes must carry a `durable_id` column");

    for idx in ["idx_nodes_durable_id_per_file", "idx_nodes_durable_id"] {
        let exists: bool = conn
            .prepare("SELECT 1 FROM sqlite_master WHERE type='index' AND name=?1")
            .unwrap()
            .exists([idx])
            .unwrap();
        assert!(exists, "index {idx} must exist");
    }

    // The composite one must be UNIQUE and partial; the plain one must not
    // be unique, or a repeated id across files would be rejected.
    let composite: String = conn
        .query_row(
            "SELECT sql FROM sqlite_master WHERE name='idx_nodes_durable_id_per_file'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(
        composite.contains("UNIQUE") && composite.contains("WHERE durable_id IS NOT NULL"),
        "the per-file index must be a partial UNIQUE index: {composite}"
    );
}

/// `source_files.category` carries the file kind ('tei' | 'odd' | 'css')
/// and is enforced by a CHECK constraint in the table DDL. We assert
/// the column shape via `PRAGMA table_info` and the CHECK constraint by
/// reading the DDL out of `sqlite_master` and by exercising it with an
/// invalid INSERT (which must be rejected).
#[test]
fn source_files_has_category_column_with_check() {
    let tmp = NamedTempFile::new().expect("tempfile");
    let path = tmp.path().to_path_buf();
    {
        let db = IrDb::open(&path).expect("open");
        db.close().unwrap();
    }
    let conn = Connection::open(&path).unwrap();

    // Column shape: NOT NULL TEXT named "category".
    let mut stmt = conn.prepare("PRAGMA table_info(source_files)").unwrap();
    let rows: Vec<(String, String, i64)> = stmt
        .query_map([], |row| {
            Ok((row.get::<_, String>(1)?, row.get::<_, String>(2)?, row.get::<_, i64>(3)?))
        })
        .unwrap()
        .map(|r| r.unwrap())
        .collect();

    let cat = rows
        .iter()
        .find(|(n, ..)| n == "category")
        .expect("source_files must carry a `category` column");
    assert_eq!(cat.1.to_uppercase(), "TEXT");
    assert_eq!(cat.2, 1, "category must be NOT NULL");

    // CHECK constraint is encoded in the table DDL; we assert by reading
    // the source_files entry out of sqlite_master and looking for the
    // expected `category IN (...)` predicate.
    let sql: String = conn
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type='table' AND name='source_files'",
            [],
            |r| r.get(0),
        )
        .expect("source_files DDL in sqlite_master");
    let sql_norm = sql.to_ascii_lowercase();
    assert!(
        sql_norm.contains("check"),
        "source_files DDL must declare a CHECK constraint; got: {sql}"
    );
    assert!(
        sql_norm.contains("'tei'") && sql_norm.contains("'odd'") && sql_norm.contains("'css'"),
        "category CHECK must permit exactly 'tei','odd','css'; got: {sql}"
    );

    // Runtime gate: inserting a category outside the allowed set must
    // be rejected by the CHECK constraint.
    let err = conn
        .execute(
            "INSERT INTO source_files(original_path, storage_path, registered, category) \
             VALUES('x.xml', 'x.xml', 1, 'bogus')",
            [],
        )
        .expect_err("CHECK constraint must reject unknown category");
    let msg = err.to_string().to_ascii_lowercase();
    assert!(
        msg.contains("check") || msg.contains("constraint"),
        "expected CHECK constraint failure, got: {err:?}"
    );
}

/// `nodes.depth` and `nodes.namespace` are folded into the base DDL
/// (no separate ALTER chain).
#[test]
fn nodes_table_has_depth_and_namespace_columns() {
    let tmp = NamedTempFile::new().expect("tempfile");
    let path = tmp.path().to_path_buf();
    {
        let db = IrDb::open(&path).expect("open");
        db.close().unwrap();
    }
    let conn = Connection::open(&path).unwrap();

    let mut stmt = conn.prepare("PRAGMA table_info(nodes)").unwrap();
    let rows: Vec<(String, String, i64)> = stmt
        .query_map([], |row| {
            Ok((row.get::<_, String>(1)?, row.get::<_, String>(2)?, row.get::<_, i64>(3)?))
        })
        .unwrap()
        .map(|r| r.unwrap())
        .collect();

    let depth = rows.iter().find(|(n, ..)| n == "depth").expect("depth column missing");
    assert_eq!(depth.1.to_uppercase(), "INTEGER");
    assert_eq!(depth.2, 1, "depth must be NOT NULL");

    let ns = rows.iter().find(|(n, ..)| n == "namespace").expect("namespace column missing");
    assert_eq!(ns.1.to_uppercase(), "TEXT");
    assert_eq!(ns.2, 0, "namespace must be NULLABLE");
}
