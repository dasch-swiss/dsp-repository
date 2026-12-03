//! Cross-file references resolve via `original_path`.
//!
//! A `path#frag` token classifies via `source_files.original_path`.
//! Mismatched path → `unregistered_path`; deregistered file → `deregistered`.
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
fn empty_fragment_resolves_to_target_file_root() {
    // `path#` (empty fragment) and bare `path` (no '#') both classify as
    // "the file itself". Plan §5 says these resolve to the file's root
    // node (lowest doc_order in that source_file).
    let xml_a = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><ref target="B.xml"/><ref target="B.xml#"/></body></text></TEI>"##;
    let xml_b = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><p>hello</p></body></text></TEI>"##;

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
    assert_eq!(stats.resolved, 2, "both file-root refs resolve");
    assert_eq!(stats.unresolved, 0);

    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();

    // Both refs target the lowest-doc_order node in B.xml (the TEI root).
    let root_id: i64 = conn
        .query_row(
            "SELECT id FROM nodes WHERE source_file_id = ?1 ORDER BY doc_order ASC LIMIT 1",
            [sf_b.0],
            |r| r.get(0),
        )
        .unwrap();
    let target_ids: Vec<i64> = {
        let mut stmt = conn
            .prepare(
                "SELECT target_node_id FROM ref_edges \
                 WHERE source_node_id IN (SELECT id FROM nodes WHERE source_file_id = ?1) \
                 ORDER BY position",
            )
            .unwrap();
        stmt.query_map([sf_a.0], |r| r.get::<_, i64>(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
    };
    assert_eq!(target_ids, vec![root_id, root_id]);
}
