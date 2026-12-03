//! Success Criterion 4 (chunks two-stage plan).
//!
//! Repopulation from Layer A wipes Layer B for the view and rewrites
//! it from the current sort preset + label generator, in one
//! transaction. Fulfils PRD Story 6 (REQ-6.1 – REQ-6.4).
//!
//! Two-layer check:
//!
//! 1. **Source-level regression gate.** `pipeline::repopulate_layer_b` must call `wipe_for_view` on
//!    BOTH tables before rewriting. Grep-based (weak but catches accidental removal of the wipe).
//! 2. **Behavioural.** Seed Layer B via full materialisation, mutate a row (simulates a Chunks-tab
//!    edit), then execute the repopulation sequence (wipe both + materialise both) via the lib
//!    primitives the handler wraps. Verify: (a) the mutated row is gone, (b) row count matches
//!    route_map, (c) order_index reflects the preset (not the pre-repopulation state).

use datei_store_build::config::{ChunkSortPreset, Direction, SortKey, Target};
use datei_store_build::ir::materialise::{materialise_chunk_labels_in_conn, materialise_chunk_orders_in_conn};
use datei_store_build::ir::route::{list_route_map_for_conn, rebuild_route_map_in_conn};
use datei_store_build::ir::view_config::{self as ir_view_config, ViewConfigKey};
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{chunk_labels, chunk_orders, view_spec, IrDb, ViewId};
use rusqlite::Connection;
use tempfile::NamedTempFile;

const PIPELINE_PATH: &str = "src/pipeline.rs";

/// Two `<pb>` elements → 1 preamble + 2 milestone chunks = 3 chunks.
/// The `@n` values are chosen so a Desc preset produces a different
/// order than the natural chunk_idx order.
const FIXTURE: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body>
<pb n="1"/>
<p>page one</p>
<pb n="2"/>
<p>page two</p>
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

    // Split at <pb> + write the preset.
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
    tx.commit().unwrap();

    // Write the preset via with_lifecycle_tx (same primitive as the
    // display_unit_save_handler after Phase 8).
    {
        let mut db = IrDb::open(&path).unwrap();
        db.with_lifecycle_tx(|tx| ir_view_config::set(tx, view, &ViewConfigKey::ViewChunkSortPreset, preset))
            .unwrap();
    }

    (path, view)
}

/// Run the same sequence as `pipeline::rebuild_view_derived_in_conn`:
/// rebuild route_map, then materialise Layer B additively.
fn rebuild_and_materialise(path: &std::path::Path, view: ViewId) {
    let mut conn = Connection::open(path).unwrap();
    let tx = conn.transaction().unwrap();
    rebuild_route_map_in_conn(&tx, view).unwrap();
    let spec = view_spec::materialize(&tx, view).unwrap();
    materialise_chunk_labels_in_conn(&tx, &spec).unwrap();
    materialise_chunk_orders_in_conn(&tx, &spec).unwrap();
    tx.commit().unwrap();
}

/// Reproduce `pipeline::repopulate_layer_b` via the lib primitives it
/// wraps: wipe both tables, then materialise both against the current
/// preset + label generator. This is the same sequence the
/// `repopulate_chunks_handler` runs on the server side.
fn repopulate(path: &std::path::Path, view: ViewId) {
    let mut conn = Connection::open(path).unwrap();
    let tx = conn.transaction().unwrap();
    // 1. Wipe both tables.
    chunk_orders::wipe_for_view(&tx, view).unwrap();
    chunk_labels::wipe_for_view(&tx, view).unwrap();
    // 2. Materialise both against the current spec.
    let spec = view_spec::materialize(&tx, view).unwrap();
    materialise_chunk_labels_in_conn(&tx, &spec).unwrap();
    materialise_chunk_orders_in_conn(&tx, &spec).unwrap();
    tx.commit().unwrap();
}

#[test]
fn repopulate_layer_b_wipes_both_tables_before_rewriting() {
    // Regression gate: the pipeline function must call wipe_for_view
    // on both tables. This catches accidental removal of the wipe
    // step (which would silently degrade repopulation to additive-only
    // materialisation and miss REQ-6.2).
    let src = datei_core_testing::engine_source::read(PIPELINE_PATH);

    assert!(
        src.contains("pub fn repopulate_layer_b"),
        "pipeline::repopulate_layer_b must exist"
    );
    assert!(
        src.contains("chunk_orders::wipe_for_view"),
        "repopulate_layer_b must call chunk_orders::wipe_for_view"
    );
    assert!(
        src.contains("chunk_labels::wipe_for_view"),
        "repopulate_layer_b must call chunk_labels::wipe_for_view"
    );
}

#[test]
fn repopulation_wipes_manual_edit_and_rewrites_from_preset() {
    // Setup: preset sorts on @n descending (so pb n=2 comes before
    // pb n=1). Under identity ordering, chunk_idx order would put
    // n=1 first.
    let preset = ChunkSortPreset {
        keys: vec![SortKey::AttributeRef {
            target: Target::InScope,
            attribute: "n".into(),
            mode: Default::default(),
            regex: None,
            direction: Direction::Desc,
        }],
    };
    let (path, view) = setup_with_preset(&preset);
    rebuild_and_materialise(&path, view);

    // Snapshot the "generated" state right after initial
    // materialisation. Because materialisation is additive-only per
    // REQ-3.4, the initial materialise pass gets chunk_idx order
    // (no preset-driven sort yet — that's what repopulation is for).
    let conn = Connection::open(&path).unwrap();
    let chunks_by_chunk_idx = list_route_map_for_conn(&conn, view).unwrap();
    drop(conn);

    // Simulate a Chunks-tab edit: overwrite one row's label directly.
    let first_root = chunks_by_chunk_idx[0].root_node_id;
    {
        let mut conn = Connection::open(&path).unwrap();
        let tx = conn.transaction().unwrap();
        chunk_labels::upsert_label(&tx, view, first_root, "USER-EDIT").unwrap();
        tx.commit().unwrap();
    }

    // Sanity: the user edit is present before repopulation.
    let conn = Connection::open(&path).unwrap();
    let labels_before = chunk_labels::read_for_view(&conn, view).unwrap();
    assert_eq!(
        labels_before.get(&first_root.0).map(String::as_str),
        Some("USER-EDIT"),
        "test scaffolding: user edit must be present pre-repopulate"
    );
    drop(conn);

    // Repopulate.
    repopulate(&path, view);

    // Verify:
    // (a) The user edit is gone — the label at first_root now
    //     matches the label generator output (or the "Chunk N"
    //     fallback if no generator is authored).
    // (b) Layer B is complete: N chunk_orders rows and N chunk_labels
    //     rows, matching route_map.
    // (c) The order_index sequence reflects the preset.
    let conn = Connection::open(&path).unwrap();
    let labels_after = chunk_labels::read_for_view(&conn, view).unwrap();
    let orders_after = chunk_orders::read_for_view(&conn, view).unwrap();
    let chunks_after = list_route_map_for_conn(&conn, view).unwrap();

    // (a) User edit wiped.
    assert_ne!(
        labels_after.get(&first_root.0).map(String::as_str),
        Some("USER-EDIT"),
        "repopulate must overwrite the manual label"
    );

    // (b) Layer B complete.
    assert_eq!(
        labels_after.len(),
        chunks_after.len(),
        "chunk_labels row count == route_map row count after repopulate"
    );
    assert_eq!(
        orders_after.len(),
        chunks_after.len(),
        "chunk_orders row count == route_map row count after repopulate"
    );

    // (c) Preset-driven order: sort chunks by @n desc, empty attr
    //     goes last under desc, and doc-order breaks ties.
    // For our fixture: preamble chunk (no @n), pb n=1, pb n=2.
    // Under Desc, expected: pb(n=2) -> order 0, pb(n=1) -> order 1,
    // preamble -> order 2.
    let mut ordered: Vec<(i64, i64)> = orders_after.iter().map(|(k, v)| (*k, *v)).collect();
    ordered.sort_by_key(|(_, v)| *v);
    // The root at order_index 0 must have @n="2" or the preamble
    // must be last — we look up @n by joining nodes+attributes.
    let root_at_0 = ordered[0].0;
    let n_at_0: Option<String> = conn
        .query_row(
            "SELECT value FROM attributes WHERE node_id = ?1 AND name = 'n'",
            rusqlite::params![root_at_0],
            |r| r.get::<_, String>(0),
        )
        .ok();
    assert_eq!(n_at_0.as_deref(), Some("2"), "under Desc preset, pb(n=2) should sort first");
}
