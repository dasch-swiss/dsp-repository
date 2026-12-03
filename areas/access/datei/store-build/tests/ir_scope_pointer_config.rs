//! Pointer-config rebuild without re-parsing XML.
//!
//! REQ-3.10: `rebuild_after_pointer_config_change`
//! re-walks `attributes` (the source of truth) and rewrites `ref_edges`
//! end-to-end. The on-disk XML is NEVER re-parsed and the `nodes` /
//! `attributes` tables are NEVER touched.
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
fn flipping_pointer_config_rewrites_ref_edges_without_touching_nodes() {
    // One file with three pointer-bearing attributes: target, corresp, hand.
    // Walk the config matrix:
    //   1. Default (None) → load produces ZERO ref_edges.
    //   2. Set PositiveList[target] + rebuild → 1 row (only target).
    //   3. Set All + rebuild → 3 rows (target, corresp, hand).
    //   4. Set None + rebuild → 0 rows again.
    //
    // Across all four steps, `nodes` and `attributes` row counts must
    // stay identical — the pointer-config rebuild path uses
    // `attributes` as the source of truth.
    let xml = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body>
<anchor xml:id="a"/>
<seg target="#a" corresp="#a" hand="#a">x</seg>
</body></text></TEI>"##;

    let (_tmp, path, mut db) = fresh_db();
    // Explicit pointer_config = None → load skips capture. (Since v18
    // the default is a positive_list over pointer attributes, so the
    // "None" load path must be set explicitly.)
    db.set_pointer_config(&PointerConfig::None).unwrap();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("p.xml").unwrap(),
            "p.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, xml, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();

    // Snapshot nodes/attributes counts after load. These must remain
    // constant across every subsequent rebuild.
    let (nodes0, attrs0): (i64, i64) = {
        let snap = Connection::open(&path).unwrap();
        let n: i64 = snap.query_row("SELECT COUNT(*) FROM nodes", [], |r| r.get(0)).unwrap();
        let a: i64 = snap.query_row("SELECT COUNT(*) FROM attributes", [], |r| r.get(0)).unwrap();
        (n, a)
    };

    // Step 1: pointer_config=None at load → no ref_edges.
    db.resolve_references().unwrap();
    {
        let snap = Connection::open(&path).unwrap();
        let n: i64 = snap.query_row("SELECT COUNT(*) FROM ref_edges", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 0, "no edges with pointer_config=None");
    }

    // Step 2: PositiveList[target] → 1 edge for `target` only.
    db.set_pointer_config(&PointerConfig::PositiveList { attributes: vec!["target".to_string()], elements: None })
        .unwrap();
    let stats = db.rebuild_after_pointer_config_change().unwrap();
    assert_eq!(stats.resolved, 1);
    assert_eq!(stats.unresolved, 0);
    {
        let snap = Connection::open(&path).unwrap();
        let attrs: Vec<String> = {
            let mut stmt = snap.prepare("SELECT attr_name FROM ref_edges ORDER BY attr_name").unwrap();
            stmt.query_map([], |r| r.get::<_, String>(0))
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap()
        };
        assert_eq!(attrs, vec!["target".to_string()]);
        let n_nodes: i64 = snap.query_row("SELECT COUNT(*) FROM nodes", [], |r| r.get(0)).unwrap();
        let n_attrs: i64 = snap.query_row("SELECT COUNT(*) FROM attributes", [], |r| r.get(0)).unwrap();
        assert_eq!(n_nodes, nodes0, "nodes count unchanged across pointer-config rebuild");
        assert_eq!(n_attrs, attrs0, "attributes count unchanged across pointer-config rebuild");
    }

    // Step 3: All → 3 edges (target, corresp, hand).
    db.set_pointer_config(&PointerConfig::All).unwrap();
    let stats = db.rebuild_after_pointer_config_change().unwrap();
    assert_eq!(stats.resolved, 3);
    assert_eq!(stats.unresolved, 0);
    {
        let snap = Connection::open(&path).unwrap();
        let attrs: Vec<String> = {
            let mut stmt = snap.prepare("SELECT attr_name FROM ref_edges ORDER BY attr_name").unwrap();
            stmt.query_map([], |r| r.get::<_, String>(0))
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap()
        };
        assert_eq!(attrs, vec!["corresp".to_string(), "hand".to_string(), "target".to_string(),]);
        let n_nodes: i64 = snap.query_row("SELECT COUNT(*) FROM nodes", [], |r| r.get(0)).unwrap();
        assert_eq!(n_nodes, nodes0, "nodes count unchanged after widen-to-All");
    }

    // Step 4: back to None → 0 edges.
    db.set_pointer_config(&PointerConfig::None).unwrap();
    let stats = db.rebuild_after_pointer_config_change().unwrap();
    assert_eq!(stats.resolved, 0);
    assert_eq!(stats.unresolved, 0);

    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();
    let n: i64 = conn.query_row("SELECT COUNT(*) FROM ref_edges", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 0);
    let n_nodes: i64 = conn.query_row("SELECT COUNT(*) FROM nodes", [], |r| r.get(0)).unwrap();
    let n_attrs: i64 = conn.query_row("SELECT COUNT(*) FROM attributes", [], |r| r.get(0)).unwrap();
    assert_eq!(n_nodes, nodes0);
    assert_eq!(n_attrs, attrs0);
}

#[test]
fn rebuild_handles_unresolved_tokens_correctly() {
    // Mix of resolvable and unresolvable tokens. After rebuild from
    // None → All, both must appear in ref_edges with correct flags.
    let xml = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body>
<anchor xml:id="a"/>
<seg target="#a #missing"/>
</body></text></TEI>"##;
    let (_tmp, path, mut db) = fresh_db();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("m.xml").unwrap(),
            "m.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, xml, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();

    db.set_pointer_config(&PointerConfig::All).unwrap();
    let stats = db.rebuild_after_pointer_config_change().unwrap();
    assert_eq!(stats.resolved, 1);
    assert_eq!(stats.unresolved, 1);
    assert_eq!(stats.unresolved_no_xml_id, 1);

    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();
    let positions: Vec<(i64, i64, Option<String>)> = {
        let mut stmt = conn
            .prepare(
                "SELECT position, target_unresolved, target_external_path \
                 FROM ref_edges ORDER BY position",
            )
            .unwrap();
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
    };
    assert_eq!(positions.len(), 2);
    // Position 0: #a → resolved.
    assert_eq!(positions[0].0, 0);
    assert_eq!(positions[0].1, 0);
    assert!(positions[0].2.is_none());
    // Position 1: #missing → unresolved with raw token preserved.
    assert_eq!(positions[1].0, 1);
    assert_eq!(positions[1].1, 1);
    assert_eq!(positions[1].2.as_deref(), Some("#missing"));
}
