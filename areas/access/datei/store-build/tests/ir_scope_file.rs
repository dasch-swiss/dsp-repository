//! Scoped per-file rebuild leaves untouched files' rows untouched.
//!
//! Two synthetic files A and B share an `xml:id`-based
//! cross-reference (B's `target="A.xml#a1"` points at A). After both are
//! loaded + resolved, we snapshot B's `nodes.id` set and the resolved
//! `ref_edges`. We then reload A only (deliberately keeping A's
//! source bytes unchanged so reload is idempotent in the
//! "same content, fresh rows" sense).
//!
//! Invariants:
//! - B's `nodes.id` set is unchanged after A's reload. Reload only deletes rows for the targeted
//!   `source_file_id`.
//! - The B→A `ref_edges` still resolves after a second `resolve_references`. The target node id may
//!   change (A's rows were deleted and re-inserted), so we assert "edge present, resolved, points
//!   at the *new* id of the xml:id='a1' element in A" — not the absolute id value.
//!
//! Uses raw `rusqlite::Connection::open` to inspect IR DB state independently
//! of `IrDb`.

use std::collections::BTreeSet;
use std::path::PathBuf;

use datei_store_build::ir::writes::*;
use datei_store_build::ir::IrDb;
use rusqlite::Connection;
use tempfile::NamedTempFile;

const FILE_A: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body>
<p xml:id="a1">A's anchor.</p>
<p xml:id="a2">Another paragraph.</p>
</body></text>
</TEI>"#;

const FILE_B: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body>
<p xml:id="b1">B refers to <ref target="A.xml#a1">A's anchor</ref>.</p>
</body></text>
</TEI>"#;

fn fresh_db() -> (NamedTempFile, PathBuf, IrDb) {
    let tmp = NamedTempFile::new().unwrap();
    let path = tmp.path().to_path_buf();
    let db = IrDb::open(&path).unwrap();
    (tmp, path, db)
}

fn b_node_ids(conn: &Connection, b_sf: i64) -> BTreeSet<i64> {
    let mut stmt = conn
        .prepare("SELECT id FROM nodes WHERE source_file_id = ?1 ORDER BY id")
        .unwrap();
    let rows = stmt
        .query_map([b_sf], |r| r.get::<_, i64>(0))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    rows.into_iter().collect()
}

fn a1_node_id(conn: &Connection, a_sf: i64) -> i64 {
    conn.query_row(
        "SELECT id FROM nodes WHERE source_file_id = ?1 AND xml_id = 'a1'",
        [a_sf],
        |r| r.get(0),
    )
    .unwrap()
}

fn b_ref_target(conn: &Connection, b_sf: i64) -> Option<i64> {
    conn.query_row(
        "SELECT target_node_id FROM ref_edges \
         WHERE attr_name = 'target' \
           AND source_node_id IN (SELECT id FROM nodes WHERE source_file_id = ?1)",
        [b_sf],
        |r| r.get::<_, Option<i64>>(0),
    )
    .unwrap()
}

#[test]
fn reload_a_keeps_b_node_ids_and_re_resolves_cross_ref() {
    let (_tmp, path, mut db) = fresh_db();

    // Pointer config: "all" so <ref target="…"> is captured at load
    // (plan §4 step 3).
    let cfg = datei_store_build::ir::PointerConfig::All;
    db.set_pointer_config(&cfg).unwrap();

    let sf_a = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("A.xml").unwrap(),
            "A.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    let sf_b = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("B.xml").unwrap(),
            "B.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();

    db.load_source_file(sf_a, FILE_A, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    db.load_source_file(sf_b, FILE_B, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    db.resolve_references().unwrap();

    // Snapshot before reload.
    let conn = Connection::open(&path).unwrap();
    let b_ids_before = b_node_ids(&conn, sf_b.0);
    let a1_before = a1_node_id(&conn, sf_a.0);
    let b_target_before = b_ref_target(&conn, sf_b.0);
    drop(conn);

    assert!(!b_ids_before.is_empty(), "B has nodes after load");
    assert_eq!(b_target_before, Some(a1_before), "initial resolve points at a1");

    // Reload A with the same bytes. Plan §4 step 1: per-file DELETE
    // of A's rows, then bulk re-INSERT. B's rows must be untouched.
    // The pre-flight also deletes B→A `ref_edges` via the
    // `target_node_id` clause, so we need a full pointer-config rebuild
    // (plan §5.1) to repopulate `pending_pointers` from B's still-extant
    // `attributes` rows and re-resolve them.
    db.load_source_file(sf_a, FILE_A, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    db.rebuild_after_pointer_config_change().unwrap();

    let conn = Connection::open(&path).unwrap();
    let b_ids_after = b_node_ids(&conn, sf_b.0);
    let a1_after = a1_node_id(&conn, sf_a.0);
    let b_target_after = b_ref_target(&conn, sf_b.0);

    assert_eq!(b_ids_before, b_ids_after, "B's node ids unchanged across A's reload");
    // A's rows were deleted and re-inserted, so the row id of `a1` must
    // have advanced (SQLite never reuses rowids during a session).
    assert_ne!(a1_before, a1_after, "A's a1 row id advanced after reload");
    assert_eq!(b_target_after, Some(a1_after), "B's cross-ref now points at the new a1 id");
}

#[test]
fn reload_a_does_not_touch_b_attributes() {
    // Stronger variant: also assert B's `attributes` rows are byte-equal
    // before and after reload of A.
    let (_tmp, path, mut db) = fresh_db();
    let sf_a = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("A.xml").unwrap(),
            "A.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    let sf_b = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("B.xml").unwrap(),
            "B.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf_a, FILE_A, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    db.load_source_file(sf_b, FILE_B, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();

    let conn = Connection::open(&path).unwrap();
    let attrs_before: Vec<(i64, String, String)> = {
        let mut stmt = conn
            .prepare(
                "SELECT a.node_id, a.name, a.value FROM attributes a \
                 JOIN nodes n ON n.id = a.node_id \
                 WHERE n.source_file_id = ?1 \
                 ORDER BY a.node_id, a.name",
            )
            .unwrap();
        stmt.query_map([sf_b.0], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
    };
    drop(conn);

    db.load_source_file(sf_a, FILE_A, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();

    let conn = Connection::open(&path).unwrap();
    let attrs_after: Vec<(i64, String, String)> = {
        let mut stmt = conn
            .prepare(
                "SELECT a.node_id, a.name, a.value FROM attributes a \
                 JOIN nodes n ON n.id = a.node_id \
                 WHERE n.source_file_id = ?1 \
                 ORDER BY a.node_id, a.name",
            )
            .unwrap();
        stmt.query_map([sf_b.0], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
    };

    assert_eq!(attrs_before, attrs_after, "B's attribute rows untouched by A's reload");
}
