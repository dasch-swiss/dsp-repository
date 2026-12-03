//! `slot_relocation_membership` records which chunk(s) a node RENDERS
//! in because a page-setup slot relocates it, so `?at=` and
//! jump-to-chunk resolve to the render chunk rather than the positional
//! one.
//!
//! Fixture (mirrors `slot_render_ref_filter.rs`): a two-chunk file split
//! at `<pb/>`, with a `<listPerson>` in the preamble (chunk 0) holding
//! p1/p2/p3. Chunk 0 has `<persName ref="#p1"/>`, chunk 1 has
//! `<persName ref="#p2"/>`. A `keep_only_targets_of_chunk_refs` +
//! `ignore_chunk_boundaries` slot picking `<listPerson>` relocates p1
//! into chunk 0 and p2 into chunk 1; p3 is referenced by nobody and so
//! is relocated nowhere.

use datei_store_build::ir::types::NodeId;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{page_setup, view_config, IrDb, IrError, PointerConfig, ViewConfigKey, ViewId};
use datei_store_build::viewer::slot_render::rebuild_slot_relocation_membership_in_conn;
use rusqlite::Connection;
use tempfile::NamedTempFile;

const FIXTURE: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text>
<body>
<div>
<listPerson>
  <person xml:id="p1"><persName>PersonOne</persName></person>
  <person xml:id="p2"><persName>PersonTwo</persName></person>
  <person xml:id="p3"><persName>PersonThree</persName></person>
</listPerson>
<p><persName ref="#p1"/> speaks first.</p>
<pb/>
<p><persName ref="#p2"/> speaks second.</p>
</div>
</body>
</text>
</TEI>"##;

/// Seed the fixture and run the relocation rebuild. Returns the DB path
/// and view id; the DB is closed so callers reopen a raw connection.
fn seed() -> (NamedTempFile, ViewId) {
    let tmp = NamedTempFile::new().unwrap();
    let mut db = IrDb::open(tmp.path()).unwrap();

    db.set_pointer_config(&PointerConfig::PositiveList {
        attributes: vec!["ref".to_string(), "target".to_string()],
        elements: None,
    })
    .unwrap();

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
    let view = db.ensure_view("v").unwrap();
    db.bind_view_file(view, sf, datei_store_build::ir::view_files::ViewFileKind::Tei, 0)
        .unwrap();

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
        view_config::set::<bool>(tx, view, &ViewConfigKey::GranularityPreambleAsSeparateChunk, &true)?;
        Ok::<(), IrError>(())
    })
    .unwrap();
    db.rebuild_route_map(view).unwrap();
    db.materialise_layer_b_identity(view).unwrap();

    db.with_lifecycle_tx(|tx| {
        page_setup::ensure_grid(tx.conn(), view)?;
        let item = page_setup::add_first_row(tx.conn(), view)?;
        let flags = page_setup::SlotFlags {
            ignore_chunk_boundaries: true,
            dom_equivalent: false,
            keep_only_targets_of_chunk_refs: true,
            keep_only_sources_linking_to_chunk: false,
            unreached_entries: Default::default(),
        };
        let slot = page_setup::create_slot(
            tx.conn(),
            view,
            "persons",
            datei_store_build::ir::SlotKind::Text,
            flags,
            "listPerson",
            None,
        )?;
        page_setup::bind_item_to_slot(tx.conn(), item, Some(slot))?;
        // Build the relocation table the way the pipeline does.
        rebuild_slot_relocation_membership_in_conn(tx.conn(), view)?;
        Ok::<(), IrError>(())
    })
    .unwrap();
    db.close().unwrap();
    (tmp, view)
}

/// Node id of the `<person>` carrying `xml_id`.
fn person_node(conn: &Connection, xml_id: &str) -> NodeId {
    let id: i64 = conn
        .query_row(
            "SELECT id FROM nodes WHERE xml_id = ?1 AND element_name = 'person'",
            [xml_id],
            |r| r.get(0),
        )
        .unwrap_or_else(|e| panic!("person {xml_id} not found: {e}"));
    NodeId(id)
}

/// The chunk indices the relocation table holds for `node`, ascending.
fn relocation_chunks(conn: &Connection, view: ViewId, node: NodeId) -> Vec<i64> {
    let mut stmt = conn
        .prepare(
            "SELECT chunk_index FROM slot_relocation_membership \
             WHERE view_id = ?1 AND node_id = ?2 ORDER BY chunk_index",
        )
        .unwrap();
    let rows = stmt.query_map(rusqlite::params![view.0, node.0], |r| r.get(0)).unwrap();
    rows.collect::<Result<_, _>>().unwrap()
}

#[test]
fn person_relocates_to_the_chunk_that_references_it() {
    let (tmp, view) = seed();
    let conn = Connection::open(tmp.path()).unwrap();

    // p1 is referenced by chunk 0 → relocates into chunk 0.
    let p1 = person_node(&conn, "p1");
    assert_eq!(
        relocation_chunks(&conn, view, p1),
        vec![0],
        "p1 renders in chunk 0 (the chunk that refs #p1)"
    );

    // p2 is referenced by chunk 1 → relocates into chunk 1.
    let p2 = person_node(&conn, "p2");
    assert_eq!(
        relocation_chunks(&conn, view, p2),
        vec![1],
        "p2 renders in chunk 1 (the chunk that refs #p2)"
    );
}

#[test]
fn an_unreferenced_person_relocates_nowhere() {
    let (tmp, view) = seed();
    let conn = Connection::open(tmp.path()).unwrap();

    // p3 is referenced by no chunk → absent from the relocation table.
    let p3 = person_node(&conn, "p3");
    assert!(
        relocation_chunks(&conn, view, p3).is_empty(),
        "p3 is referenced by no chunk, so it relocates nowhere"
    );
}

#[test]
fn repopulating_layer_b_marks_the_relocation_table_stale() {
    // `repopulate_layer_b` rewrites `chunk_orders.order_index`, which
    // `slot_relocation_membership.chunk_index` mirrors — so the persisted
    // relocation rows can now point at the wrong chunk. The rewrite must
    // mark the table stale so the "Recompute layout" trigger surfaces,
    // rather than leaving `?at=` silently resolving to a stale chunk.
    let (tmp, view) = seed();
    let path = tmp.path().to_path_buf();

    let mut db = IrDb::open(&path).unwrap();

    // Seed rebuilt the table, so it starts un-stale.
    let before: Option<bool> = {
        let conn = Connection::open(&path).unwrap();
        view_config::get(&conn, view, &ViewConfigKey::SlotRelocationStale).unwrap()
    };
    assert_eq!(before, None, "seed's rebuild leaves the table current");

    db.with_lifecycle_tx(|tx| {
        let spec = datei_store_build::ir::view_spec::materialize(tx.conn(), view)?;
        datei_store_build::pipeline::repopulate_layer_b(tx, &spec)?;
        Ok::<(), IrError>(())
    })
    .unwrap();

    let after: Option<bool> = {
        let conn = Connection::open(&path).unwrap();
        view_config::get(&conn, view, &ViewConfigKey::SlotRelocationStale).unwrap()
    };
    assert_eq!(
        after,
        Some(true),
        "a chunk-order rewrite must mark slot_relocation_membership stale"
    );
}

#[test]
fn membership_matches_what_apply_ref_filters_renders() {
    // Equivalence guard: every persisted (node, chunk) row must be a
    // node that `apply_ref_filters` actually keeps for that chunk — the
    // table cannot silently diverge from the render.
    let (tmp, view) = seed();
    let conn = Connection::open(tmp.path()).unwrap();

    let slots = page_setup::list_slots(&conn, view).unwrap();
    let slot = slots.iter().find(|s| s.name == "persons").unwrap();
    let chunks = datei_store_build::ir::route::list_route_map_ordered(&conn, view).unwrap();
    let order = datei_store_build::ir::chunk_orders::read_for_view(&conn, view).unwrap();

    // Collect what render would keep, per chunk index.
    let mut expected: std::collections::HashSet<(i64, usize)> = std::collections::HashSet::new();
    for chunk in &chunks {
        let Some(&idx) = order.get(&chunk.root_node_id.0) else {
            continue;
        };
        let root =
            datei_store_build::viewer::slot_render::resolve_slot_root(&conn, slot, view, Some(chunk.root_node_id))
                .unwrap()
                .expect("listPerson picker resolves");
        if let Some(filter) =
            datei_store_build::viewer::slot_render::apply_ref_filters(&conn, slot, root, view, chunk.root_node_id)
                .unwrap()
        {
            for n in filter.allowed {
                expected.insert((n.0, idx as usize));
            }
        }
    }

    // The persisted table must equal that set exactly.
    let mut persisted: std::collections::HashSet<(i64, usize)> = std::collections::HashSet::new();
    let mut stmt = conn
        .prepare("SELECT node_id, chunk_index FROM slot_relocation_membership WHERE view_id = ?1")
        .unwrap();
    let rows = stmt
        .query_map([view.0], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)? as usize)))
        .unwrap();
    for row in rows {
        persisted.insert(row.unwrap());
    }

    assert_eq!(
        persisted, expected,
        "persisted relocation rows must equal what apply_ref_filters keeps"
    );
}
