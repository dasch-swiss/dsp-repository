//! Success Criterion 3 of PRD 03 (sort preset flexibility).
//!
//! An ElementText sort key drives `chunk_orders.order_index` end-to-
//! end: writing a preset `[ElementText { target: ElementByOccurrence
//! { name: "title", occurrence: First }, direction: Asc }]` and then
//! repopulating Layer B must produce an order where chunks sort
//! alphabetically by their first `<title>` descendant text, not by
//! `chunk_idx`.
//!
//! This exercises the shared-evaluator delegation (SortKey →
//! LabelPart → `eval_label_part_piece`) end-to-end via the same
//! primitives the server-side `repopulate_chunks_handler` composes.

use datei_store_build::config::{ChunkSortPreset, Direction, Occurrence, SortKey, Target};
use datei_store_build::ir::materialise::{materialise_chunk_labels_in_conn, materialise_chunk_orders_in_conn};
use datei_store_build::ir::route::{list_route_map_for_conn, rebuild_route_map_in_conn};
use datei_store_build::ir::view_config::{self as ir_view_config, ViewConfigKey};
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{chunk_labels, chunk_orders, view_spec, IrDb, ViewId};
use rusqlite::Connection;
use tempfile::NamedTempFile;

/// Two `<pb>` splits → 1 preamble + 2 milestone chunks = 3 chunks.
/// Each milestone chunk carries a `<title>` whose text picks the
/// order under an ascending element-text preset: "Alpha" < "Beta".
/// Chunk_idx order would put Beta first (it belongs to pb n=1), so
/// this fixture distinguishes preset-driven order from
/// chunk_idx-driven order.
const FIXTURE: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body>
<pb n="1"/>
<div><head><title>Beta</title></head><p>page one body</p></div>
<pb n="2"/>
<div><head><title>Alpha</title></head><p>page two body</p></div>
</body></text>
</TEI>"##;

fn setup_with_preset(preset: &ChunkSortPreset) -> (std::path::PathBuf, ViewId) {
    let tmp = NamedTempFile::new().unwrap();
    let path = tmp.path().to_path_buf();
    std::mem::forget(tmp);

    let mut db = IrDb::open(&path).unwrap();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("a.xml").unwrap(),
            "a.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, FIXTURE, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    let view = db.ensure_view("V").unwrap();
    db.bind_view_file(view, sf, datei_store_build::ir::view_files::ViewFileKind::Tei, 0)
        .unwrap();
    drop(db);

    // Per-file split at <pb>.
    let mut conn = Connection::open(&path).unwrap();
    let tx = conn.transaction().unwrap();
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
    // Keep the pre-<pb> content as its own chunk (preamble + 2 pb).
    tx.execute(
        "INSERT INTO view_config (view_id, key, value) VALUES (?1, 'granularity.preamble_as_separate_chunk', 'true')",
        rusqlite::params![view.0],
    )
    .unwrap();
    tx.commit().unwrap();

    // Write the preset via with_lifecycle_tx (same primitive as the
    // display_unit_save_handler).
    {
        let mut db = IrDb::open(&path).unwrap();
        db.with_lifecycle_tx(|tx| ir_view_config::set(tx, view, &ViewConfigKey::ViewChunkSortPreset, preset))
            .unwrap();
    }

    (path, view)
}

/// Reproduce `pipeline::repopulate_layer_b` via the lib primitives it
/// wraps: wipe both tables, then materialise Layer B against the
/// current view spec.
fn repopulate(path: &std::path::Path, view: ViewId) {
    let mut conn = Connection::open(path).unwrap();
    let tx = conn.transaction().unwrap();
    rebuild_route_map_in_conn(&tx, view).unwrap();
    chunk_orders::wipe_for_view(&tx, view).unwrap();
    chunk_labels::wipe_for_view(&tx, view).unwrap();
    let spec = view_spec::materialize(&tx, view).unwrap();
    materialise_chunk_labels_in_conn(&tx, &spec).unwrap();
    materialise_chunk_orders_in_conn(&tx, &spec).unwrap();
    tx.commit().unwrap();
}

#[test]
fn element_text_preset_orders_by_descendant_title_text() {
    // Sort by the FIRST <title> descendant's text, ascending.
    let preset = ChunkSortPreset {
        keys: vec![SortKey::ElementText {
            target: Target::ElementByOccurrence { name: "title".into(), occurrence: Occurrence::First },
            regex: None,
            direction: Direction::Asc,
        }],
    };
    let (path, view) = setup_with_preset(&preset);
    repopulate(&path, view);

    let conn = Connection::open(&path).unwrap();
    let chunks = list_route_map_for_conn(&conn, view).unwrap();
    let orders = chunk_orders::read_for_view(&conn, view).unwrap();

    // Ordered (root_node_id, order_index) sorted by order_index.
    let mut ordered: Vec<(i64, i64)> = orders.iter().map(|(k, v)| (*k, *v)).collect();
    ordered.sort_by_key(|(_, v)| *v);

    // Look up the first <title> text WITHIN A CHUNK'S DOCUMENT RANGE —
    // the same "scope by doc_order_end" semantics
    // `list_descendant_milestones_for_chunk` uses. A pure subtree walk
    // is wrong for the preamble chunk (whose root is `<TEI>` and
    // whose subtree includes the whole doc, but whose chunk range
    // ends at the first split point). Chunks are ranges over the
    // linearised node id sequence: (root_node_id .. doc_order_end].
    let title_of = |root: i64, end: i64| -> Option<String> {
        conn.query_row(
            r#"
            SELECT t.text_value FROM nodes t
            WHERE t.kind = 'text'
              AND t.parent_id IN (
                SELECT id FROM nodes
                WHERE lower(element_name) = 'title'
                  AND id > ?1 AND id <= ?2
              )
            ORDER BY t.id ASC LIMIT 1
            "#,
            rusqlite::params![root, end],
            |r| r.get::<_, String>(0),
        )
        .ok()
    };

    let chunk_by_root: std::collections::HashMap<i64, i64> =
        chunks.iter().map(|c| (c.root_node_id.0, c.doc_order_end)).collect();

    // The preamble chunk has no <title> in its range → sorts first
    // under Asc ("" < "Alpha"). Then Alpha, then Beta.
    let expected = ["", "Alpha", "Beta"];
    for (i, want) in expected.iter().enumerate() {
        let root = ordered[i].0;
        let end = chunk_by_root[&root];
        let got = title_of(root, end).unwrap_or_default();
        assert_eq!(
            &got, want,
            "order_index {} should be the chunk whose first <title> = {:?} (got root {}, title {:?})",
            i, want, root, got
        );
    }

    // Sanity: the number of orders rows equals the chunk count.
    assert_eq!(orders.len(), chunks.len());
}
