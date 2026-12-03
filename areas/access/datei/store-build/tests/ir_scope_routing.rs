//! Scoped routing rebuild.
//!
//! REQ-6.3: changing a display unit's
//! `split_rule_json` and calling `rebuild_route_map(view)` rewrites the
//! `route_map` rows for that view ONLY. The `nodes`, `attributes`,
//! `prefix_defs`, and `ref_edges` tables must be byte-identical before
//! and after the rebuild — routing never re-parses XML and never touches
//! the parsed-content tables.
//!
//! Uses raw `rusqlite::Connection::open` to inspect IR DB state independently
//! of `IrDb`.

use std::path::PathBuf;

use datei_store_build::ir::view_config::{self, ViewConfigKey};
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{IrDb, PointerConfig};
use rusqlite::Connection;
use tempfile::NamedTempFile;

const FIXTURE: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body>
<p>before</p>
<pb n="1"/>
<p>middle</p>
<pb n="2"/>
<seg target="#a">tail</seg>
<anchor xml:id="a"/>
</body></text>
</TEI>"##;

fn fresh_db() -> (NamedTempFile, PathBuf, IrDb) {
    let tmp = NamedTempFile::new().unwrap();
    let path = tmp.path().to_path_buf();
    let db = IrDb::open(&path).unwrap();
    (tmp, path, db)
}

fn count(conn: &Connection, table: &str) -> i64 {
    let sql = format!("SELECT COUNT(*) FROM {table}");
    conn.query_row(&sql, [], |r| r.get(0)).unwrap()
}

#[test]
fn changing_split_rule_only_touches_route_map() {
    let (_tmp, path, mut db) = fresh_db();
    // Resolve some references too — `ref_edges` participates in the
    // immutability assertion.
    db.set_pointer_config(&PointerConfig::All).unwrap();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("doc.xml").unwrap(),
            "doc.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, FIXTURE, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    db.resolve_references().unwrap();

    let view = db.ensure_view("V1").unwrap();
    db.bind_view_file(view, sf, datei_store_build::ir::view_files::ViewFileKind::Tei, 0)
        .unwrap();

    // Initial rebuild with PerFile (default) → 1 chunk.
    db.rebuild_route_map(view).unwrap();
    let chunks_before = db.list_route_map(view).unwrap();
    assert_eq!(chunks_before.len(), 1);

    // Snapshot the four "stable" tables via a separate read connection.
    let (n_nodes, n_attrs, n_prefix, n_edges) = {
        let snap = Connection::open(&path).unwrap();
        (
            count(&snap, "nodes"),
            count(&snap, "attributes"),
            count(&snap, "prefix_defs"),
            count(&snap, "ref_edges"),
        )
    };
    assert!(n_nodes > 0);
    assert!(n_edges > 0, "ref_edges populated by resolve_references");

    // Flip the split rule by writing the granularity config and
    // rebuild.
    db.with_lifecycle_tx(|tx| {
        view_config::set::<String>(
            tx,
            view,
            &ViewConfigKey::SplitConfigMode { source_file_id: sf },
            &"per_element".to_string(),
        )?;
        view_config::set::<String>(
            tx,
            view,
            &ViewConfigKey::SplitConfigSplitElement { source_file_id: sf },
            &"pb".to_string(),
        )?;
        // Keep the pre-<pb> content as its own chunk so the fixture's
        // shape (preamble + cuts) is stable for the count assertions.
        view_config::set::<bool>(tx, view, &ViewConfigKey::GranularityPreambleAsSeparateChunk, &true)?;
        Ok(())
    })
    .unwrap();
    db.rebuild_route_map(view).unwrap();

    let chunks_after = db.list_route_map(view).unwrap();
    // 2 milestones → preamble + 1 middle + final = 3 chunks.
    assert_eq!(chunks_after.len(), 3);
    assert_ne!(chunks_before.len(), chunks_after.len(), "route_map actually changed shape");

    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();
    // The four stable tables are byte-identical (row counts, at minimum).
    assert_eq!(count(&conn, "nodes"), n_nodes, "nodes unchanged by reroute");
    assert_eq!(count(&conn, "attributes"), n_attrs, "attributes unchanged by reroute");
    assert_eq!(count(&conn, "prefix_defs"), n_prefix, "prefix_defs unchanged by reroute");
    assert_eq!(count(&conn, "ref_edges"), n_edges, "ref_edges unchanged by reroute");
}

#[test]
fn rebuild_only_touches_route_map_rows_for_target_view() {
    // Two views under the same publication unit, each with one display
    // unit. Rebuilding view V2's route_map must not delete or alter V1's
    // chunks.
    let (_tmp, path, mut db) = fresh_db();
    db.set_pointer_config(&PointerConfig::None).unwrap();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("doc.xml").unwrap(),
            "doc.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, FIXTURE, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();

    let v1 = db.ensure_view("V1").unwrap();
    db.bind_view_file(v1, sf, datei_store_build::ir::view_files::ViewFileKind::Tei, 0)
        .unwrap();
    let v2 = db.ensure_view("V2").unwrap();
    db.bind_view_file(v2, sf, datei_store_build::ir::view_files::ViewFileKind::Tei, 0)
        .unwrap();
    db.with_lifecycle_tx(|tx| {
        view_config::set::<String>(
            tx,
            v2,
            &ViewConfigKey::SplitConfigMode { source_file_id: sf },
            &"per_element".to_string(),
        )?;
        view_config::set::<String>(
            tx,
            v2,
            &ViewConfigKey::SplitConfigSplitElement { source_file_id: sf },
            &"pb".to_string(),
        )?;
        view_config::set::<bool>(tx, v2, &ViewConfigKey::GranularityPreambleAsSeparateChunk, &true)?;
        Ok(())
    })
    .unwrap();

    db.rebuild_route_map(v1).unwrap();
    db.rebuild_route_map(v2).unwrap();
    let v1_before = db.list_route_map(v1).unwrap();
    let v2_before = db.list_route_map(v2).unwrap();
    assert_eq!(v1_before.len(), 1);
    assert_eq!(v2_before.len(), 3);

    // Rebuild V2 again — V1 untouched.
    db.rebuild_route_map(v2).unwrap();
    let v1_after = db.list_route_map(v1).unwrap();
    let v2_after = db.list_route_map(v2).unwrap();

    assert_eq!(v1_after.len(), v1_before.len());
    for (a, b) in v1_after.iter().zip(v1_before.iter()) {
        assert_eq!(a.root_node_id.0, b.root_node_id.0);
        assert_eq!(a.doc_order_end, b.doc_order_end);
    }
    assert_eq!(v2_after.len(), v2_before.len());

    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();
    let v1_rows: i64 = conn
        .query_row("SELECT COUNT(*) FROM route_map WHERE view_id = ?1", [v1.0], |r| r.get(0))
        .unwrap();
    let v2_rows: i64 = conn
        .query_row("SELECT COUNT(*) FROM route_map WHERE view_id = ?1", [v2.0], |r| r.get(0))
        .unwrap();
    assert_eq!(v1_rows, 1);
    assert_eq!(v2_rows, 3);
}
