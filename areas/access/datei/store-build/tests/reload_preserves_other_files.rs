//! Success Criterion 8 (chunks two-stage plan).
//!
//! Reloading ONE source file must preserve `chunk_orders` and
//! `chunk_labels` rows for OTHER files. The reloaded file's rows
//! CASCADE-delete via the FK on `nodes` — which the load reaches only
//! after dropping the `route_map` rows rooted in that file, the one
//! `nodes` reference that does not cascade. Materialisation then
//! tail-appends fresh rows for the new chunks.
//!
//! This proves REQ-8.1 (CASCADE on nodes deletion) and REQ-8.2
//! (materialisation is additive; other files' rows survive
//! unchanged).

use datei_store_build::ir::materialise::{materialise_chunk_labels_in_conn, materialise_chunk_orders_in_conn};
use datei_store_build::ir::route::rebuild_route_map_in_conn;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{chunk_labels, chunk_orders, view_spec, IrDb, ViewId};
use rusqlite::Connection;
use tempfile::NamedTempFile;

const FIXTURE_A: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body>
<pb n="1"/>
<p>page one</p>
<pb n="2"/>
<p>page two</p>
</body></text>
</TEI>"##;

const FIXTURE_B_V1: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body>
<pb n="3"/>
<p>page three</p>
</body></text>
</TEI>"##;

const FIXTURE_B_V2: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body>
<pb n="3"/>
<p>page three (revised)</p>
<pb n="4"/>
<p>page four (new)</p>
</body></text>
</TEI>"##;

/// Build a view with two TEI files, both split at `<pb>`.
fn setup() -> (
    std::path::PathBuf,
    ViewId,
    datei_store_build::ir::SourceFileId,
    datei_store_build::ir::SourceFileId,
) {
    let tmp = NamedTempFile::new().unwrap();
    let path = tmp.path().to_path_buf();
    std::mem::forget(tmp);

    let mut db = IrDb::open(&path).unwrap();
    let sf_a = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("a.xml").unwrap(),
            "a.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    let sf_b = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("b.xml").unwrap(),
            "b.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf_a, FIXTURE_A, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    db.load_source_file(sf_b, FIXTURE_B_V1, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    let view = db.ensure_view("V").unwrap();
    db.bind_view_file(view, sf_a, datei_store_build::ir::view_files::ViewFileKind::Tei, 0)
        .unwrap();
    db.bind_view_file(view, sf_b, datei_store_build::ir::view_files::ViewFileKind::Tei, 1)
        .unwrap();
    drop(db);

    // Per-file split at <pb> for both.
    let mut conn = Connection::open(&path).unwrap();
    let tx = conn.transaction().unwrap();
    for sf in [sf_a, sf_b] {
        tx.execute(
            "INSERT INTO view_config (view_id, key, value) VALUES (?1, ?2, 'per_element')",
            rusqlite::params![view.0, format!("split_config.{}.mode", sf.0)],
        )
        .unwrap();
        tx.execute(
            "INSERT INTO view_config (view_id, key, value) VALUES (?1, ?2, 'pb')",
            rusqlite::params![view.0, format!("split_config.{}.split_element", sf.0)],
        )
        .unwrap();
    }
    // Keep the pre-<pb> content as its own chunk (preamble + 2 <pb>).
    tx.execute(
        "INSERT INTO view_config (view_id, key, value) VALUES (?1, 'granularity.preamble_as_separate_chunk', 'true')",
        rusqlite::params![view.0],
    )
    .unwrap();
    tx.commit().unwrap();

    (path, view, sf_a, sf_b)
}

fn rebuild_and_materialise(path: &std::path::Path, view: ViewId) {
    let mut conn = Connection::open(path).unwrap();
    let tx = conn.transaction().unwrap();
    rebuild_route_map_in_conn(&tx, view).unwrap();
    let spec = view_spec::materialize(&tx, view).unwrap();
    materialise_chunk_labels_in_conn(&tx, &spec).unwrap();
    materialise_chunk_orders_in_conn(&tx, &spec).unwrap();
    tx.commit().unwrap();
}

/// Nodes belonging to a source file, in doc order — used to
/// identify which chunk roots came from which file.
fn chunk_roots_for_file(path: &std::path::Path, view: ViewId, sf: datei_store_build::ir::SourceFileId) -> Vec<i64> {
    let conn = Connection::open(path).unwrap();
    let mut stmt = conn
        .prepare(
            "SELECT rm.root_node_id \
             FROM route_map rm \
             JOIN nodes n ON n.id = rm.root_node_id \
             WHERE rm.view_id = ?1 AND n.source_file_id = ?2 \
             ORDER BY rm.chunk_idx",
        )
        .unwrap();
    let rows: Vec<i64> = stmt
        .query_map(rusqlite::params![view.0, sf.0], |r| r.get(0))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    rows
}

#[test]
fn reloading_one_file_preserves_other_files_layer_b_rows() {
    let (path, view, sf_a, sf_b) = setup();
    rebuild_and_materialise(&path, view);

    // Snapshot file A's Layer B rows before reload of B.
    // File A: 1 preamble + 2 <pb> milestones = 3 chunks.
    let a_roots = chunk_roots_for_file(&path, view, sf_a);
    assert_eq!(a_roots.len(), 3, "file A has 3 chunks (preamble + 2 <pb>)");

    let conn = Connection::open(&path).unwrap();
    let labels_before = chunk_labels::read_for_view(&conn, view).unwrap();
    let orders_before = chunk_orders::read_for_view(&conn, view).unwrap();
    let a_labels_before: std::collections::HashMap<i64, String> =
        a_roots.iter().map(|r| (*r, labels_before[r].clone())).collect();
    let a_orders_before: std::collections::HashMap<i64, i64> = a_roots.iter().map(|r| (*r, orders_before[r])).collect();
    drop(conn);

    // Reload file B with the view's chunk geometry live: the load
    // clears B's own `route_map` rows, which is what lets it replace
    // B's nodes at all (`route_map.root_node_id` has no CASCADE from
    // `nodes`). A's rows are untouched, and the CASCADE from those
    // dropped roots takes B's chunk_labels/chunk_orders with them.
    let mut db = IrDb::open(&path).unwrap();
    db.load_source_file(sf_b, FIXTURE_B_V2, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    drop(db);

    // Re-run materialisation after the reload.
    rebuild_and_materialise(&path, view);

    // File A's rows must be unchanged (same root_node_ids, same
    // labels, same order_index values).
    let a_roots_after = chunk_roots_for_file(&path, view, sf_a);
    assert_eq!(
        a_roots, a_roots_after,
        "file A's chunk root_node_ids must not change across a reload of file B"
    );

    let conn = Connection::open(&path).unwrap();
    let labels_after = chunk_labels::read_for_view(&conn, view).unwrap();
    let orders_after = chunk_orders::read_for_view(&conn, view).unwrap();

    for root in &a_roots {
        assert_eq!(
            labels_after.get(root),
            a_labels_before.get(root),
            "file A's chunk_labels row for root {root} must survive B's reload",
        );
        assert_eq!(
            orders_after.get(root),
            a_orders_before.get(root),
            "file A's chunk_orders row for root {root} must survive B's reload",
        );
    }

    // File B's rows should be freshly materialised. It had 2
    // chunks (preamble + 1 <pb>) before and now has 3 (preamble +
    // 2 <pb>) after reload. Total Layer B grows from 3+2 = 5 to
    // 3+3 = 6.
    let b_roots_after = chunk_roots_for_file(&path, view, sf_b);
    assert_eq!(b_roots_after.len(), 3, "reloaded file B has 3 chunks (preamble + 2 <pb>)");
    for root in &b_roots_after {
        assert!(
            labels_after.contains_key(root),
            "file B's chunk_labels row for root {root} must exist after reload+materialise",
        );
        assert!(
            orders_after.contains_key(root),
            "file B's chunk_orders row for root {root} must exist after reload+materialise",
        );
    }

    // Total rows now = 3 (A) + 3 (B) = 6.
    assert_eq!(labels_after.len(), 6);
    assert_eq!(orders_after.len(), 6);
}
