//! Slot picker scope: `ignore_chunk_boundaries=true` picks a slot
//! root from the whole view (view-scope), yielding the same picker
//! root across chunks. `ignore_chunk_boundaries=false` (the default)
//! re-resolves per chunk, yielding a different picker root per chunk
//! (or `None` when no candidate lives inside the chunk).

#![allow(clippy::disallowed_methods)]

use datei_store_build::ir::writes::*;
use datei_store_build::ir::{page_setup, view_config, IrDb, IrError, SlotKind, ViewConfigKey, ViewId};
use tempfile::NamedTempFile;

use crate::support::render::RenderExt;

// Two chunks split at <pb/>. Chunk 0 contains a <note> with body
// text "note-preamble"; chunk 1 contains a <note> with "note-post".
// Both chunks have their own <note>; the <listPerson> lives once,
// in chunk 0 preamble, and should be reachable view-scope regardless
// of the chunk we render.
const FIXTURE: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text>
<body>
<div>
<listPerson>
  <person xml:id="p1"><persName>PersonOne</persName></person>
</listPerson>
<note xml:id="n1">note-preamble</note>
<pb/>
<note xml:id="n2">note-post</note>
</div>
</body>
</text>
</TEI>"##;

fn seed(ignore_chunk_boundaries: bool, picker_element: &str) -> (NamedTempFile, IrDb, ViewId) {
    let tmp = NamedTempFile::new().unwrap();
    let mut db = IrDb::open(tmp.path()).unwrap();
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
    // Split at <pb/> so we get two chunks.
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
        // yields two chunks for the per-chunk picker assertions.
        view_config::set::<bool>(tx, view, &ViewConfigKey::GranularityPreambleAsSeparateChunk, &true)?;
        Ok::<(), IrError>(())
    })
    .unwrap();
    db.rebuild_route_map(view).unwrap();
    db.materialise_layer_b_identity(view).unwrap();
    let chunks = db.list_route_map(view).unwrap();
    assert!(chunks.len() >= 2, "fixture must produce at least 2 chunks");

    db.with_lifecycle_tx(|tx| {
        page_setup::ensure_grid(tx.conn(), view)?;
        let item = page_setup::add_first_row(tx.conn(), view)?;
        let flags = page_setup::SlotFlags {
            ignore_chunk_boundaries,
            // Turn off ancestor reconstruction to make the assertions
            // depend only on the picker root's content.
            dom_equivalent: false,
            ..page_setup::SlotFlags::default()
        };
        let slot = page_setup::create_slot(tx.conn(), view, "picked", SlotKind::Text, flags, picker_element, None)?;
        page_setup::bind_item_to_slot(tx.conn(), item, Some(slot))?;
        Ok::<(), IrError>(())
    })
    .unwrap();
    (tmp, db, view)
}

#[test]
fn view_scope_listperson_resolves_once_from_any_chunk() {
    // `ignore_chunk_boundaries=true`: view-scope picker — first `<listPerson>`
    // in doc order wins. It lives in chunk 0. Chunk 0 AND chunk 1
    // both render the SAME <listPerson>.
    let (_tmp, db, view) = seed(true, "listPerson");

    let html_c0 = db.render_html_for_chunk(view, 0).expect("chunk 0");
    let html_c1 = db.render_html_for_chunk(view, 1).expect("chunk 1");

    assert!(html_c0.contains("PersonOne"), "chunk 0 shows listPerson: {html_c0}");
    assert!(
        html_c1.contains("PersonOne"),
        "chunk 1 also shows the same view-scope listPerson: {html_c1}"
    );
}

#[test]
fn chunk_bounded_note_resolves_a_different_note_per_chunk() {
    // `ignore_chunk_boundaries=false` (default): picker resolves inside
    // each chunk. Chunk 0's <note> is note-preamble; chunk 1's <note>
    // is note-post.
    let (_tmp, db, view) = seed(false, "note");

    let html_c0 = db.render_html_for_chunk(view, 0).expect("chunk 0");
    let html_c1 = db.render_html_for_chunk(view, 1).expect("chunk 1");

    assert!(html_c0.contains("note-preamble"), "chunk 0 note: {html_c0}");
    assert!(
        !html_c0.contains("note-post"),
        "chunk 0 must NOT resolve chunk 1's note, got: {html_c0}"
    );
    assert!(html_c1.contains("note-post"), "chunk 1 note: {html_c1}");
    assert!(
        !html_c1.contains("note-preamble"),
        "chunk 1 must NOT resolve chunk 0's note, got: {html_c1}"
    );
}
