//! `keep_only_targets_of_chunk_refs=true` narrows a `<listPerson>`
//! slot to only the persons that are referenced by the current
//! chunk's outgoing `ref_edges`.
//!
//! The fixture is a two-chunk file split at `<pb/>`:
//!   - Chunk 0: `<persName ref="#p1"/>` → outgoing to p1.
//!   - Chunk 1: `<persName ref="#p2"/>` → outgoing to p2.
//!
//! The `<listPerson>` lives once in the preamble (chunk 0) and
//!   contains three `<person>` rows p1, p2, p3.
//!
//! With `keep_only_targets_of_chunk_refs=true` + `ignore_chunk_boundaries=true`
//! (view-scope picker), rendering chunk 0 must show only p1's
//! subtree (because chunk 0 references only #p1); rendering chunk 1
//! must show only p2's subtree.

#![allow(clippy::disallowed_methods)]

use datei_store_build::ir::writes::*;
use datei_store_build::ir::{page_setup, view_config, IrDb, IrError, PointerConfig, ViewConfigKey, ViewId};
use tempfile::NamedTempFile;

use crate::support::render::RenderExt;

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

fn seed() -> (NamedTempFile, IrDb, ViewId) {
    let tmp = NamedTempFile::new().unwrap();
    let mut db = IrDb::open(tmp.path()).unwrap();

    // Explicit narrow pointer config so `@ref` is picked up.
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
    // Two chunks split at <pb/>.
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
        // Keep the pre-<pb> content as its own chunk so the fixture
        // yields two chunks for the per-chunk ref-filter assertions.
        view_config::set::<bool>(tx, view, &ViewConfigKey::GranularityPreambleAsSeparateChunk, &true)?;
        Ok::<(), IrError>(())
    })
    .unwrap();
    db.rebuild_route_map(view).unwrap();
    db.materialise_layer_b_identity(view).unwrap();
    assert!(db.list_route_map(view).unwrap().len() >= 2);

    db.with_lifecycle_tx(|tx| {
        page_setup::ensure_grid(tx.conn(), view)?;
        let item = page_setup::add_first_row(tx.conn(), view)?;
        let flags = page_setup::SlotFlags {
            ignore_chunk_boundaries: true, // view-scope picker
            dom_equivalent: false,         // keep assertions on subtree text only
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
        Ok::<(), IrError>(())
    })
    .unwrap();
    (tmp, db, view)
}

#[test]
fn filter_narrows_listperson_to_referenced_person_per_chunk() {
    let (_tmp, db, view) = seed();

    let html_c0 = db.render_html_for_chunk(view, 0).expect("chunk 0");
    // Chunk 0 references only #p1.
    assert!(html_c0.contains("PersonOne"), "chunk 0 keeps p1: {html_c0}");
    assert!(!html_c0.contains("PersonTwo"), "chunk 0 filters out p2, got: {html_c0}");
    assert!(!html_c0.contains("PersonThree"), "chunk 0 filters out p3, got: {html_c0}");

    let html_c1 = db.render_html_for_chunk(view, 1).expect("chunk 1");
    // Chunk 1 references only #p2.
    assert!(html_c1.contains("PersonTwo"), "chunk 1 keeps p2: {html_c1}");
    assert!(!html_c1.contains("PersonOne"), "chunk 1 filters out p1, got: {html_c1}");
    assert!(!html_c1.contains("PersonThree"), "chunk 1 filters out p3, got: {html_c1}");
}
