//! `deregister_source_file` semantics.
//!
//! REQ-3.7:
//!
//! - `deregister_source_file` flips `source_files.registered = 0`
//! - `nodes` and `attributes` rows are PRESERVED (not deleted)
//! - on rebuild, ref_edges that previously resolved into the deregistered file re-classify as
//!   `deregistered`
//! - re-registering (a fresh `register_source_file` of the same `original_path`) restores
//!   resolution
//!
//! Uses raw `rusqlite::Connection::open` to inspect IR DB state independently
//! of `IrDb`.

use std::path::PathBuf;

use datei_store_build::ir::writes::*;
use datei_store_build::ir::{IrDb, PointerConfig};
use rusqlite::Connection;
use tempfile::NamedTempFile;

fn fresh_db() -> (NamedTempFile, PathBuf, IrDb) {
    let tmp = NamedTempFile::new().unwrap();
    let path = tmp.path().to_path_buf();
    let db = IrDb::open(&path).unwrap();
    (tmp, path, db)
}

#[test]
fn deregister_preserves_nodes_and_marks_cross_file_refs_as_deregistered() {
    // Two files: A.xml refs B.xml#x. Both loaded → ref resolves.
    // Then deregister B.xml → rebuild → edge becomes
    // `deregistered`; nodes/attributes from B.xml still present.
    let xml_a = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><seg target="B.xml#x"/></body></text></TEI>"##;
    let xml_b = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><anchor xml:id="x"/></body></text></TEI>"##;

    let (_tmp, path, mut db) = fresh_db();
    db.set_pointer_config(&PointerConfig::All).unwrap();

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
    db.load_source_file(sf_a, xml_a, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    db.load_source_file(sf_b, xml_b, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();

    let stats = db.resolve_references().unwrap();
    assert_eq!(stats.resolved, 1);
    assert_eq!(stats.unresolved, 0);

    // Snapshot B.xml row counts before deregister via a separate
    // read-only Connection (IrDb keeps its own writer connection alive).
    let nodes_before_b: i64;
    let attrs_before_b: i64;
    {
        let snap = Connection::open(&path).unwrap();
        nodes_before_b = snap
            .query_row("SELECT COUNT(*) FROM nodes WHERE source_file_id = ?1", [sf_b.0], |r| r.get(0))
            .unwrap();
        attrs_before_b = snap
            .query_row(
                "SELECT COUNT(*) FROM attributes a JOIN nodes n ON n.id = a.node_id \
                 WHERE n.source_file_id = ?1",
                [sf_b.0],
                |r| r.get(0),
            )
            .unwrap();
        assert!(nodes_before_b > 0, "B.xml has nodes after load");
    }

    // Deregister B and rebuild.
    db.deregister_source_file("B.xml").unwrap();
    let stats2 = db.rebuild_after_pointer_config_change().unwrap();
    assert_eq!(stats2.resolved, 0);
    assert_eq!(stats2.unresolved, 1);
    assert_eq!(stats2.unresolved_deregistered, 1);

    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();

    // B.xml's nodes/attributes are still present.
    let nodes_after_b: i64 = conn
        .query_row("SELECT COUNT(*) FROM nodes WHERE source_file_id = ?1", [sf_b.0], |r| r.get(0))
        .unwrap();
    let attrs_after_b: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM attributes a JOIN nodes n ON n.id = a.node_id \
             WHERE n.source_file_id = ?1",
            [sf_b.0],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(nodes_after_b, nodes_before_b, "deregister preserves nodes");
    assert_eq!(attrs_after_b, attrs_before_b, "deregister preserves attributes");

    // The single ref_edges row is now unresolved with reason='deregistered'.
    let (target, ext, unresolved, reason): (Option<i64>, Option<String>, i64, Option<String>) = conn
        .query_row(
            "SELECT target_node_id, target_external_path, target_unresolved, unresolved_reason \
             FROM ref_edges",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap();
    assert!(target.is_none());
    assert_eq!(unresolved, 1);
    assert_eq!(reason.as_deref(), Some("deregistered"));
    assert_eq!(ext.as_deref(), Some("B.xml#x"));

    // source_files row for B is registered=0 but otherwise intact.
    let registered: i64 = conn
        .query_row("SELECT registered FROM source_files WHERE id = ?1", [sf_b.0], |r| r.get(0))
        .unwrap();
    assert_eq!(registered, 0);
}

#[test]
fn re_register_restores_resolution() {
    // After deregister + rebuild → unresolved_deregistered.
    // Re-register the same `original_path` (re-flips registered=1) and
    // rebuild → resolved again.
    let xml_a = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><seg target="B.xml#x"/></body></text></TEI>"##;
    let xml_b = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><anchor xml:id="x"/></body></text></TEI>"##;

    let (_tmp, path, mut db) = fresh_db();
    db.set_pointer_config(&PointerConfig::All).unwrap();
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
    db.load_source_file(sf_a, xml_a, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    db.load_source_file(sf_b, xml_b, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    db.resolve_references().unwrap();

    db.deregister_source_file("B.xml").unwrap();
    let s1 = db.rebuild_after_pointer_config_change().unwrap();
    assert_eq!(s1.unresolved_deregistered, 1);

    // Re-register the same original_path (db.rs's INSERT … ON CONFLICT
    // path flips registered back to 1 and updates storage_path).
    let _sf_b2 = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("B.xml").unwrap(),
            "B.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    let s2 = db.rebuild_after_pointer_config_change().unwrap();
    assert_eq!(s2.resolved, 1, "ref resolves again after re-register");
    assert_eq!(s2.unresolved, 0);

    db.close().unwrap();
    // Sanity: re-register kept the same source_file_id (UPSERT, not new row).
    let conn = Connection::open(&path).unwrap();
    let n_files: i64 = conn
        .query_row("SELECT COUNT(*) FROM source_files WHERE original_path = 'B.xml'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(n_files, 1, "no duplicate source_files row");
    let registered: i64 = conn
        .query_row("SELECT registered FROM source_files WHERE id = ?1", [sf_b.0], |r| r.get(0))
        .unwrap();
    assert_eq!(registered, 1);
}
