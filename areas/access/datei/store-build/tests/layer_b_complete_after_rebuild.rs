//! Success Criterion 7 (chunks two-stage plan).
//!
//! After any `route_map` rebuild, Layer B is complete for the view:
//! every `route_map.root_node_id` has exactly one row in
//! `chunk_orders` AND exactly one row in `chunk_labels`. This is the
//! invariant that lets readers consult only Layer B — no fallback
//! path against `route_map.chunk_idx` (REQ-3.2 + REQ-8.4).
//!
//! Also asserts the additive-only rule (REQ-8.3): running
//! materialisation a second time on the same view does not disturb
//! existing rows.

use datei_store_build::ir::materialise::{materialise_chunk_labels_in_conn, materialise_chunk_orders_in_conn};
use datei_store_build::ir::route::{list_route_map_for_conn, rebuild_route_map_in_conn};
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{chunk_labels, chunk_orders, view_spec, IrDb, ViewId};
use rusqlite::Connection;
use tempfile::NamedTempFile;

const FIXTURE: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body>
<pb n="1"/>
<p>page one</p>
<pb n="2"/>
<p>page two</p>
<pb n="3"/>
<p>page three</p>
</body></text>
</TEI>"##;

/// Build a view with one TEI file, split at `<pb>`. Returns
/// `(db_path, view_id)`.
fn setup() -> (std::path::PathBuf, ViewId) {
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
    // Keep the pre-<pb> content as its own chunk (preamble + pb cuts).
    tx.execute(
        "INSERT INTO view_config (view_id, key, value) VALUES (?1, 'granularity.preamble_as_separate_chunk', 'true')",
        rusqlite::params![view.0],
    )
    .unwrap();
    tx.commit().unwrap();

    (path, view)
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

#[test]
fn layer_b_row_counts_match_route_map_after_first_rebuild() {
    let (path, view) = setup();
    rebuild_and_materialise(&path, view);

    let conn = Connection::open(&path).unwrap();
    let chunks = list_route_map_for_conn(&conn, view).unwrap();
    // 4 chunks expected: 1 preamble (content before first <pb>) + 3
    // milestone chunks. The setup keeps the preamble as its own chunk.
    assert_eq!(chunks.len(), 4, "4 chunks expected");

    let labels = chunk_labels::read_for_view(&conn, view).unwrap();
    let orders = chunk_orders::read_for_view(&conn, view).unwrap();

    assert_eq!(
        labels.len(),
        chunks.len(),
        "Layer B invariant: chunk_labels row count == route_map row count"
    );
    assert_eq!(
        orders.len(),
        chunks.len(),
        "Layer B invariant: chunk_orders row count == route_map row count"
    );

    // Every route_map root has a row in both tables (identity match,
    // not just count).
    for chunk in &chunks {
        assert!(
            labels.contains_key(&chunk.root_node_id.0),
            "chunk_labels row missing for root {}",
            chunk.root_node_id.0
        );
        assert!(
            orders.contains_key(&chunk.root_node_id.0),
            "chunk_orders row missing for root {}",
            chunk.root_node_id.0
        );
    }
}

#[test]
fn order_index_values_are_dense_permutation_of_0_to_n_minus_1() {
    let (path, view) = setup();
    rebuild_and_materialise(&path, view);

    let conn = Connection::open(&path).unwrap();
    let orders = chunk_orders::read_for_view(&conn, view).unwrap();
    let mut indices: Vec<i64> = orders.values().copied().collect();
    indices.sort_unstable();
    assert_eq!(
        indices,
        vec![0, 1, 2, 3],
        "empty preset: order_index must be a dense permutation of [0..N-1] in chunk_idx order"
    );
}

#[test]
fn second_rebuild_does_not_disturb_existing_rows() {
    let (path, view) = setup();
    rebuild_and_materialise(&path, view);

    // Snapshot Layer B state.
    let conn = Connection::open(&path).unwrap();
    let labels_before = chunk_labels::read_for_view(&conn, view).unwrap();
    let orders_before = chunk_orders::read_for_view(&conn, view).unwrap();
    drop(conn);

    // Run materialisation again — additive-only means no changes.
    rebuild_and_materialise(&path, view);

    let conn = Connection::open(&path).unwrap();
    let labels_after = chunk_labels::read_for_view(&conn, view).unwrap();
    let orders_after = chunk_orders::read_for_view(&conn, view).unwrap();

    assert_eq!(
        labels_before, labels_after,
        "additive-only: existing chunk_labels rows must not change on rebuild"
    );
    assert_eq!(
        orders_before, orders_after,
        "additive-only: existing chunk_orders rows must not change on rebuild"
    );
}

/// The invariant above is about a view with chunks. A view with no
/// chunking has no `route_map` rows at all — its one unit spans every
/// file, and a row names one node in one file — so Layer B is complete
/// at zero and the readers that consult it see nothing.
///
/// The rebuild is what enforces that: it clears and stops rather than
/// computing per-file chunks the view's own pipeline would never page.
#[test]
fn a_view_with_no_chunking_has_no_route_map_and_layer_b_is_empty() {
    let (path, view) = setup();
    rebuild_and_materialise(&path, view);
    {
        let conn = Connection::open(&path).unwrap();
        assert!(
            !list_route_map_for_conn(&conn, view).unwrap().is_empty(),
            "the fixture is a live file_based view before the switch"
        );
    }

    // Switch the chunking, then rebuild through the same path.
    {
        let mut db = IrDb::open(&path).unwrap();
        db.with_lifecycle_tx(|tx| {
            datei_store_build::ir::view_config::set(
                tx,
                view,
                &datei_store_build::ir::view_config::ViewConfigKey::ViewChunking,
                &"none".to_string(),
            )
        })
        .unwrap();
        drop(db);
    }
    rebuild_and_materialise(&path, view);

    let conn = Connection::open(&path).unwrap();
    assert!(
        list_route_map_for_conn(&conn, view).unwrap().is_empty(),
        "a unit spanning every file cannot be a route_map row"
    );
    let orders: i64 = conn
        .query_row("SELECT COUNT(*) FROM chunk_orders WHERE view_id = ?1", [view.0], |r| r.get(0))
        .unwrap();
    assert_eq!(orders, 0, "and Layer B holds nothing for it — its one unit is the whole view");
}

/// `?at=` resolves a durable id to the chunk that contains it, through
/// `route_map`. A view with no chunking has no rows there, and every
/// node of its bound files is in its one unit, so the lookup answers
/// position 0.
#[test]
fn a_citation_into_a_view_with_no_chunking_resolves_to_its_one_unit() {
    let (path, view) = setup();
    rebuild_and_materialise(&path, view);

    // A durable id that does resolve while the view pages chunks.
    let conn = Connection::open(&path).unwrap();
    let durable: Option<String> = conn
        .query_row("SELECT durable_id FROM nodes WHERE durable_id IS NOT NULL LIMIT 1", [], |r| {
            r.get(0)
        })
        .unwrap_or(None);
    let durable = durable.expect(
        "the fixture must carry a durable id — without one this test \
         asserts nothing, and a silent return would hide that",
    );
    assert!(
        datei_store_build::ir::cross_view::find_chunk_for_durable_id(&conn, view, &durable)
            .unwrap()
            .is_some(),
        "the id resolves while the view pages chunks"
    );
    drop(conn);

    {
        let mut db = IrDb::open(&path).unwrap();
        db.with_lifecycle_tx(|tx| {
            datei_store_build::ir::view_config::set(
                tx,
                view,
                &datei_store_build::ir::view_config::ViewConfigKey::ViewChunking,
                &"none".to_string(),
            )
        })
        .unwrap();
        drop(db);
    }
    rebuild_and_materialise(&path, view);

    let conn = Connection::open(&path).unwrap();
    assert_eq!(
        datei_store_build::ir::cross_view::find_chunk_for_durable_id(&conn, view, &durable).unwrap(),
        Some(0),
        "and resolves to the one unit once the view has no chunking"
    );
}

/// The relocation half of `?at=` must not move a citation either.
///
/// `find_chunk_for_durable_id` ORs the `route_map` join with
/// `slot_relocation_membership.chunk_index`, which stores
/// `chunk_orders.order_index` — a chunk position. A row surviving there
/// from before a view's rebuild would resolve a citation to a number on
/// the wrong axis, which the empty `route_map` alone does not prevent.
#[test]
fn a_stale_relocation_row_does_not_move_a_citation_off_the_one_unit() {
    let (path, view) = setup();
    rebuild_and_materialise(&path, view);

    let conn = Connection::open(&path).unwrap();
    let (node_id, durable): (i64, String) = conn
        .query_row(
            "SELECT id, durable_id FROM nodes WHERE durable_id IS NOT NULL LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .expect("the fixture must carry a durable id");
    drop(conn);

    {
        let mut db = IrDb::open(&path).unwrap();
        db.with_lifecycle_tx(|tx| {
            datei_store_build::ir::view_config::set(
                tx,
                view,
                &datei_store_build::ir::view_config::ViewConfigKey::ViewChunking,
                &"none".to_string(),
            )
        })
        .unwrap();
        drop(db);
    }
    rebuild_and_materialise(&path, view);

    // Plant exactly what a not-yet-rebuilt relocation table would hold.
    let conn = Connection::open(&path).unwrap();
    conn.execute(
        "INSERT OR REPLACE INTO slot_relocation_membership \
         (view_id, node_id, chunk_index) VALUES (?1, ?2, 3)",
        (view.0, node_id),
    )
    .unwrap();

    assert_eq!(
        datei_store_build::ir::cross_view::find_chunk_for_durable_id(&conn, view, &durable).unwrap(),
        Some(0),
        "a chunk position must not be handed back as a unit position"
    );
}
