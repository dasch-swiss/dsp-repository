//! Persisted chunk labels — integration coverage for the flagless
//! Layer B model (chunks two-stage design, v22).
//!
//! Covers:
//!   1. Materialisation populates `chunk_labels` with one row per chunk root, keyed by
//!      `root_node_id`, values derived from the view's label generator.
//!   2. Pre-existing labels survive a subsequent materialisation pass (materialisation is
//!      additive-only per REQ-3.4; only repopulation overwrites).
//!   3. The `view.label_generator` view_config round-trips via the typed accessor (guards the key
//!      spelling).
//!
//! Uses raw `rusqlite::Connection` to drive the `_in_conn` helpers
//! under an outer transaction (`pipeline::rebuild_view_derived_in_conn`
//! lives in the bin crate; this mirrors its steps against the
//! lib-crate primitives).

use datei_store_build::ir::writes::*;
use datei_store_build::ir::{chunk_labels, materialise, view_config, view_spec, IrDb, ViewId};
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

const FIXTURE_B: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body>
<pb n="3"/>
<p>page three</p>
</body></text>
</TEI>"##;

/// Build a view bound to two TEI files, both split at `<pb>`, with a
/// label generator that emits the `@n` of the split element.
fn setup() -> (std::path::PathBuf, ViewId) {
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
    db.load_source_file(sf_b, FIXTURE_B, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    let view = db.ensure_view("V").unwrap();
    db.bind_view_file(view, sf_a, datei_store_build::ir::view_files::ViewFileKind::Tei, 0)
        .unwrap();
    db.bind_view_file(view, sf_b, datei_store_build::ir::view_files::ViewFileKind::Tei, 1)
        .unwrap();
    drop(db);

    // Per-file split at <pb> for both files, plus a view-wide label
    // generator: `@n` on the split element (in-scope).
    {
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
        let lg = r#"{"parts":[{"type":"attribute_ref","target":{"type":"in_scope"},"attribute":"n","mode":"value"}]}"#;
        tx.execute(
            "INSERT INTO view_config (view_id, key, value) VALUES (?1, 'view.label_generator', ?2)",
            rusqlite::params![view.0, lg],
        )
        .unwrap();
        tx.commit().unwrap();
    }

    (path, view)
}

/// Rebuild the view's derived state under an outer tx, using only
/// lib-crate functions. Mirrors the exact steps
/// `pipeline::rebuild_view_derived_in_conn` performs in the bin
/// crate: rebuild the route map, materialise chunk_labels
/// additively, materialise chunk_orders additively.
fn rebuild(path: &std::path::Path, view: ViewId) {
    use datei_store_build::ir::materialise::{materialise_chunk_labels_in_conn, materialise_chunk_orders_in_conn};
    use datei_store_build::ir::route::rebuild_route_map_in_conn;

    let mut conn = Connection::open(path).unwrap();
    let tx = conn.transaction().unwrap();
    rebuild_route_map_in_conn(&tx, view).unwrap();
    let spec = view_spec::materialize(&tx, view).unwrap();
    materialise_chunk_labels_in_conn(&tx, &spec).unwrap();
    materialise_chunk_orders_in_conn(&tx, &spec).unwrap();
    tx.commit().unwrap();
}

#[test]
fn materialisation_populates_labels_keyed_by_root() {
    let (path, view) = setup();
    rebuild(&path, view);

    // Read the route_map by chunk_idx order so we can iterate roots
    // regardless of whether chunk_orders reflects a preset. This is
    // a persist-side check, not a reader-side one.
    let conn = Connection::open(&path).unwrap();
    let chunks = datei_store_build::ir::route::list_route_map_for_conn(&conn, view).unwrap();
    let labels = chunk_labels::read_for_view(&conn, view).unwrap();

    assert!(!chunks.is_empty(), "view must have chunks");
    for chunk in &chunks {
        assert!(
            labels.contains_key(&chunk.root_node_id.0),
            "chunk root {} must have a persisted label",
            chunk.root_node_id.0
        );
    }
    // At least one label reflects the `@n` generator (e.g. "1"/"2"/"3"),
    // not the "Chunk N" fallback.
    assert!(
        labels.values().any(|l| l == "1" || l == "2" || l == "3"),
        "generated labels must reflect @n on the <pb> split element; got {:?}",
        labels.values().collect::<Vec<_>>()
    );
}

#[test]
fn existing_label_survives_subsequent_materialisation() {
    let (path, view) = setup();
    rebuild(&path, view);

    // Overwrite a chunk label directly (simulates a Chunks-tab edit).
    let conn = Connection::open(&path).unwrap();
    let chunks = datei_store_build::ir::route::list_route_map_for_conn(&conn, view).unwrap();
    let target_root = chunks[0].root_node_id;
    drop(conn);

    {
        let mut conn = Connection::open(&path).unwrap();
        let tx = conn.transaction().unwrap();
        chunk_labels::upsert_label(&tx, view, target_root, "USER-EDITED").unwrap();
        tx.commit().unwrap();
    }

    // A subsequent rebuild must NOT overwrite the row —
    // materialisation is additive-only per REQ-3.4.
    rebuild(&path, view);

    let conn = Connection::open(&path).unwrap();
    let labels = chunk_labels::read_for_view(&conn, view).unwrap();
    assert_eq!(
        labels.get(&target_root.0).map(String::as_str),
        Some("USER-EDITED"),
        "existing label must survive materialisation (additive-only, REQ-3.4)"
    );
}

/// The `view.label_generator` view_config write path used by the
/// setup helper must survive the round trip (guards the key spelling).
#[test]
fn label_generator_key_roundtrips() {
    let (path, view) = setup();
    let conn = Connection::open(&path).unwrap();
    let raw: Option<String> = conn
        .query_row(
            "SELECT value FROM view_config WHERE view_id = ?1 AND key = 'view.label_generator'",
            rusqlite::params![view.0],
            |r| r.get(0),
        )
        .ok();
    assert!(raw.is_some(), "label generator row must be present");
    let lg: Option<datei_store_build::config::LabelGenerator> =
        view_config::get(&conn, view, &view_config::ViewConfigKey::ViewLabelGenerator).unwrap();
    assert!(lg.is_some(), "label generator must deserialize");
}

/// materialise_layer_b_identity is a no-op after a full
/// materialisation (rows already exist). This asserts the additive-
/// only contract from the identity helper's perspective.
#[test]
fn materialise_layer_b_identity_is_noop_after_full_materialisation() {
    let (path, view) = setup();
    rebuild(&path, view);

    let conn_pre = Connection::open(&path).unwrap();
    let labels_before = chunk_labels::read_for_view(&conn_pre, view).unwrap();
    drop(conn_pre);

    {
        let mut conn = Connection::open(&path).unwrap();
        let tx = conn.transaction().unwrap();
        materialise::materialise_layer_b_identity(&tx, view).unwrap();
        tx.commit().unwrap();
    }

    let conn_post = Connection::open(&path).unwrap();
    let labels_after = chunk_labels::read_for_view(&conn_post, view).unwrap();
    assert_eq!(
        labels_before, labels_after,
        "identity materialisation must not touch existing rows"
    );
}
