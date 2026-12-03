//! Two-phase forward references.
//!
//! REQ-3.6: load is per-file, but `resolve_references`
//! runs after every source file in scope is loaded. A reference from
//! the first-loaded file pointing into a later-loaded file must
//! resolve, because pointer classification reads from `nodes` /
//! `source_files` after both loads have run.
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
fn forward_ref_resolves_after_target_file_loaded() {
    // File A points at B's xml:id="x"; A is loaded first.
    let xml_a = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><seg target="B.xml#x">a</seg></body></text></TEI>"##;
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
    // At this point, `pending_pointers` already contains the row for
    // A's `target="B.xml#x"`. Resolving NOW would give
    // unregistered_path or no_xml_id, but per REQ-3.6 we wait until
    // every file is loaded.
    db.load_source_file(sf_b, xml_b, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();

    let stats = db.resolve_references().unwrap();
    assert_eq!(stats.resolved, 1, "forward ref should resolve");
    assert_eq!(stats.unresolved, 0);

    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();

    let (target_node_id, target_external_path, unresolved): (Option<i64>, Option<String>, i64) = conn
        .query_row(
            "SELECT target_node_id, target_external_path, target_unresolved \
             FROM ref_edges",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert!(target_node_id.is_some(), "target_node_id set for resolved");
    assert!(target_external_path.is_none(), "target_external_path NULL for resolved");
    assert_eq!(unresolved, 0);

    // pending_pointers drained.
    let n_pending: i64 = conn
        .query_row("SELECT COUNT(*) FROM pending_pointers", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n_pending, 0);

    // Sanity: target points into B.xml.
    let target_id = target_node_id.unwrap();
    let sfid: i64 = conn
        .query_row("SELECT source_file_id FROM nodes WHERE id = ?1", [target_id], |r| r.get(0))
        .unwrap();
    assert_eq!(sfid, sf_b.0);
}

#[test]
fn resolve_before_target_loaded_records_unresolved() {
    // If the user calls resolve_references with B not yet loaded,
    // the ref is recorded as unresolved (unregistered_path).
    let xml_a = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><seg target="B.xml#x">a</seg></body></text></TEI>"##;
    let (_tmp, _path, mut db) = fresh_db();
    db.set_pointer_config(&PointerConfig::All).unwrap();
    let sf_a = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("A.xml").unwrap(),
            "A.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf_a, xml_a, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    let stats = db.resolve_references().unwrap();
    assert_eq!(stats.resolved, 0);
    assert_eq!(stats.unresolved, 1);
    assert_eq!(stats.unresolved_unregistered_path, 1);
}
