//! Schema regression — combines the Phase 3 v13 acceptance (ODD-to-CSS
//! priority-preserving translation:
//! `docs/specs/2026-06-30-feat-odd-to-css-priority-preserving-translation-plan.md`)
//! with the v14 bump from the three-layer CSS separation refactor
//! (`docs/architecture/css-layers.md`, plan
//! `docs/specs/2026-06-30-extracted-vs-user-css-separation-plan.md`).
//!
//! Verifies five things, each one row of the schema acceptance contract:
//!
//! 1. `node_marker_classes` exists with the expected columns and PK (introduced in v13).
//! 2. `node_marker_classes` carries no secondary index — its `WITHOUT ROWID` primary key serves the
//!    renderer's bulk load.
//! 3. `ON DELETE CASCADE` from `nodes` -> `node_marker_classes` fires (v13).
//! 4. `view_edited_styles.origin` column does NOT exist — dropped in v14 as part of the three-layer
//!    separation refactor.
//! 5. `IrDb::SCHEMA_VERSION` matches the constant this build declares (compile-time + runtime).
//!
//! Tests open a raw `rusqlite::Connection` and call the public
//! [`init_schema`] entry point. This avoids the higher-level `IrDb`
//! API which keeps its `Connection` `pub(crate)` — exactly what the
//! integration boundary should respect. `PRAGMA foreign_keys = ON`
//! is set explicitly because CASCADE requires it (FK enforcement is
//! per-connection, not stored in the file).

use datei_store::ir::{init_schema, IrDb};
use rusqlite::{params, Connection};
use tempfile::NamedTempFile;

/// Open a fresh on-disk SQLite DB, run [`init_schema`], and enable
/// foreign keys. Returns the open connection + tempfile guard.
fn fresh_db() -> (Connection, NamedTempFile) {
    let tmp = NamedTempFile::new().expect("tempfile");
    let mut conn = Connection::open(tmp.path()).expect("open sqlite");
    conn.pragma_update(None, "foreign_keys", "ON").expect("enable FKs");
    init_schema(&mut conn).expect("init_schema");
    (conn, tmp)
}

/// (1) The `node_marker_classes` table exists with the expected
/// columns and composite primary key on `(node_id, class_name)`.
#[test]
fn node_marker_classes_table_has_expected_shape() {
    let (conn, _tmp) = fresh_db();

    // PRAGMA table_info returns rows of (cid, name, type, notnull, dflt_value, pk).
    let mut stmt = conn
        .prepare("PRAGMA table_info(node_marker_classes)")
        .expect("prepare PRAGMA table_info");
    let cols: Vec<(String, String, i64, i64)> = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(1)?, // name
                row.get::<_, String>(2)?, // type
                row.get::<_, i64>(3)?,    // notnull
                row.get::<_, i64>(5)?,    // pk position
            ))
        })
        .expect("query PRAGMA table_info")
        .collect::<Result<_, _>>()
        .expect("collect rows");

    assert_eq!(cols.len(), 2, "node_marker_classes should have 2 columns; got: {cols:?}");

    let node_id_col = cols.iter().find(|c| c.0 == "node_id").expect("node_id col");
    assert_eq!(node_id_col.1.to_uppercase(), "INTEGER");
    assert_eq!(node_id_col.2, 1, "node_id NOT NULL");
    assert!(node_id_col.3 > 0, "node_id is part of PK");

    let class_col = cols.iter().find(|c| c.0 == "class_name").expect("class_name col");
    assert_eq!(class_col.1.to_uppercase(), "TEXT");
    assert_eq!(class_col.2, 1, "class_name NOT NULL");
    assert!(class_col.3 > 0, "class_name is part of PK");
}

/// (2) `node_marker_classes` carries no secondary index: the table is
/// `WITHOUT ROWID` with `PRIMARY KEY (node_id, class_name)`, so the PK
/// B-tree already indexes `node_id` as its leading column and serves the
/// renderer's `node_id IN (…)` bulk load in PK order. A secondary index
/// on `node_id` would duplicate it, one row per marker.
#[test]
fn node_marker_classes_has_no_redundant_secondary_index() {
    let (conn, _tmp) = fresh_db();

    let named: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master
             WHERE type = 'index'
               AND tbl_name = 'node_marker_classes'
               AND sql IS NOT NULL",
            [],
            |r| r.get(0),
        )
        .expect("query sqlite_master");
    assert_eq!(
        named, 0,
        "node_marker_classes must carry no explicitly-created index; \
         its WITHOUT ROWID primary key is the index"
    );

    // And the PK genuinely serves a node_id-only lookup.
    let plan: Vec<String> = {
        let mut stmt = conn
            .prepare(
                "EXPLAIN QUERY PLAN \
                 SELECT class_name FROM node_marker_classes \
                  WHERE node_id IN (1, 2, 3) \
                  ORDER BY node_id, class_name",
            )
            .expect("prepare EXPLAIN");
        stmt.query_map([], |r| r.get::<_, String>(3))
            .expect("query plan")
            .collect::<Result<_, _>>()
            .expect("collect plan")
    };
    let plan = plan.join(" | ");
    assert!(
        plan.contains("PRIMARY KEY"),
        "the node_id bulk load must be served by the primary key; plan was: {plan}"
    );
    assert!(
        !plan.contains("SCAN"),
        "the node_id bulk load must not degrade to a scan; plan was: {plan}"
    );
}

/// (3) Inserting a node + a marker row, then deleting the node, must
/// cascade and clear the marker row. This also exercises the
/// FK-enforcement prerequisite (`PRAGMA foreign_keys = ON`) that DD-1
/// depends on.
#[test]
fn delete_cascades_from_nodes_to_node_marker_classes() {
    let (conn, _tmp) = fresh_db();

    // Minimal node row needs a `source_files` parent (nodes references
    // source_files with ON DELETE CASCADE). Insert one in the same tx.
    conn.execute(
        "INSERT INTO source_files (id, original_path, storage_path, category, registered)
         VALUES (1, 'fixture.xml', 'fixture.xml', 'tei', 1)",
        [],
    )
    .expect("insert source_files");
    conn.execute(
        "INSERT INTO nodes (id, source_file_id, parent_id, ordinal, doc_order, subtree_end,
                            kind, element_name, depth)
         VALUES (1, 1, NULL, 0, 0, 0, 'element', 'hi', 0)",
        [],
    )
    .expect("insert nodes");

    conn.execute(
        "INSERT INTO node_marker_classes (node_id, class_name) VALUES (?1, ?2)",
        params![1_i64, "datei-no-rend"],
    )
    .expect("insert marker");

    let pre: i64 = conn
        .query_row("SELECT COUNT(*) FROM node_marker_classes WHERE node_id = 1", [], |r| r.get(0))
        .expect("count pre");
    assert_eq!(pre, 1, "marker row inserted");

    conn.execute("DELETE FROM nodes WHERE id = 1", []).expect("delete node");

    let post: i64 = conn
        .query_row("SELECT COUNT(*) FROM node_marker_classes WHERE node_id = 1", [], |r| r.get(0))
        .expect("count post");
    assert_eq!(post, 0, "CASCADE must clear marker row after node delete");
}

/// (4) The `view_edited_styles.origin` column does NOT exist.
///
/// Three-layer CSS separation refactor (2026-06-30): the `origin`
/// column was deleted because the user copy in `view_edited_styles`
/// is conceptually unified — there is no "user" vs "preset_marker"
/// distinction at the storage layer. Everything in the table is the
/// user's editable copy. See `docs/architecture/css-layers.md`.
#[test]
fn view_edited_styles_has_no_origin_column() {
    let (conn, _tmp) = fresh_db();

    let mut stmt = conn
        .prepare("PRAGMA table_info(view_edited_styles)")
        .expect("prepare PRAGMA table_info");
    let has_origin = stmt
        .query_map([], |row| {
            let name: String = row.get(1)?;
            Ok(name)
        })
        .expect("query")
        .filter_map(Result::ok)
        .any(|n| n == "origin");
    assert!(
        !has_origin,
        "view_edited_styles.origin must NOT exist post-three-layer-separation"
    );
}

/// (5) `IrDb::SCHEMA_VERSION` is the version this build declares.
/// Mechanically catches drift if someone re-types the constant.
#[test]
fn schema_version_matches_constant() {
    // Compile-time type assertion.
    let _: u32 = IrDb::SCHEMA_VERSION;
    assert_eq!(IrDb::SCHEMA_VERSION, 69_u32);

    // Runtime: a fresh DB reports the current version via PRAGMA user_version.
    let tmp = NamedTempFile::new().expect("tempfile");
    let db = IrDb::open(tmp.path()).expect("open fresh db");
    let on_disk = db.schema_version().expect("read user_version");
    assert_eq!(on_disk, IrDb::SCHEMA_VERSION, "PRAGMA user_version after fresh open");
}
