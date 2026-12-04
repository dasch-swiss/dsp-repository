//! Regression: when a slot respects chunk boundaries
//! (`ignore_chunk_boundaries=false`) and its
//! `picker_element` resolves to an ANCESTOR of the chunk root
//! (typical case: picker="TEI" with chunks split at <pb/>), the
//! grid cell must:
//!
//! 1. NOT be empty (the earlier bug: the picker candidate list excluded ancestors of the chunk
//!    root, so `resolve_slot_root` returned `None` and the cell rendered as `<div
//!    class="datei-grid-cell"></div>`).
//! 2. Render each chunk's body clamped to that chunk's doc-order range — chunk 0 must not leak
//!    chunk 1's content, and vice versa. Without the clamp we would render the picker's whole
//!    subtree (i.e. the entire document) under every cell.
//! 3. When `dom_equivalent=true`, reopen the ancestor chain starting from the picker (inclusive)
//!    and running down to but not including the chunk root.
//!
//! Fixture: two chunks split at `<pb/>`. Chunk 0 contains
//! "before-pb"; chunk 1 contains "after-pb". Both chunks share
//! the wrapping ancestor chain `<TEI> > <text> > <body> > <div>`.

#![allow(clippy::disallowed_methods)]

use datei_store_build::ir::writes::*;
use datei_store_build::ir::{page_setup, view_config, IrDb, IrError, ViewConfigKey, ViewId};
use tempfile::NamedTempFile;

use crate::support::render::RenderExt;

const FIXTURE: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text>
<body>
<div>
<p>before-pb</p>
<pb/>
<p>after-pb</p>
</div>
</body>
</text>
</TEI>"##;

fn seed(picker_element: &str, dom_equivalent: bool) -> (NamedTempFile, IrDb, ViewId) {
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
    // Split at <pb/>, keeping the pre-<pb> content as its own chunk, so
    // the fixture yields two chunks: chunk 0 (preamble, file-root) and
    // chunk 1 (rooted at <pb/>) — the shape this test's ancestor-picker
    // assertions rely on.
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
    let chunks = db.list_route_map(view).unwrap();
    assert!(chunks.len() >= 2, "fixture must produce at least 2 chunks");

    db.with_lifecycle_tx(|tx| {
        page_setup::ensure_grid(tx.conn(), view)?;
        let item = page_setup::add_first_row(tx.conn(), view)?;
        let flags = page_setup::SlotFlags {
            ignore_chunk_boundaries: false,
            dom_equivalent,
            ..page_setup::SlotFlags::default()
        };
        let slot = page_setup::create_slot(
            tx.conn(),
            view,
            "main",
            datei_store_build::ir::SlotKind::Text,
            flags,
            picker_element,
            None,
        )?;
        page_setup::bind_item_to_slot(tx.conn(), item, Some(slot))?;
        Ok::<(), IrError>(())
    })
    .unwrap();
    (tmp, db, view)
}

#[test]
fn ancestor_picker_dom_equivalent_renders_clamped_chunk_body() {
    let (_tmp, db, view) = seed("TEI", true);

    let html_c0 = db.render_html_for_chunk(view, 0).expect("chunk 0");
    let html_c1 = db.render_html_for_chunk(view, 1).expect("chunk 1");

    // The cell must not be empty for either chunk.
    assert!(
        !html_c0.contains(
            r#"<div class="datei-grid-cell datei-grid-cell-r1-c1" style="grid-row: 1; grid-column: 1 / span 12"></div>"#
        ),
        "chunk 0 grid cell must not be empty: {html_c0}"
    );
    assert!(
        !html_c1.contains(
            r#"<div class="datei-grid-cell datei-grid-cell-r1-c1" style="grid-row: 1; grid-column: 1 / span 12"></div>"#
        ),
        "chunk 1 grid cell must not be empty: {html_c1}"
    );

    // Each chunk renders its own body but not the sibling's.
    assert!(html_c0.contains("before-pb"), "chunk 0 body: {html_c0}");
    assert!(!html_c0.contains("after-pb"), "chunk 0 must NOT leak chunk 1's body: {html_c0}");
    assert!(html_c1.contains("after-pb"), "chunk 1 body: {html_c1}");
    assert!(
        !html_c1.contains("before-pb"),
        "chunk 1 must NOT leak chunk 0's body: {html_c1}"
    );

    // dom_equivalent=true: ancestor chain from picker (TEI)
    // downwards is reopened around the chunk body.
    assert!(html_c0.contains("<tei-tei"), "TEI wrapper: {html_c0}");
    assert!(html_c0.contains("<tei-text"), "text wrapper: {html_c0}");
    assert!(html_c0.contains("<tei-body"), "body wrapper: {html_c0}");
    assert!(html_c0.contains("<tei-div"), "div wrapper: {html_c0}");
}

#[test]
fn ancestor_picker_without_dom_equivalent_still_clamped() {
    // With `dom_equivalent=false` and picker=TEI, the cell body is
    // just the chunk range with no reopened wrappers. Clamping
    // still applies, so chunks don't leak into each other.
    let (_tmp, db, view) = seed("TEI", false);

    let html_c0 = db.render_html_for_chunk(view, 0).expect("chunk 0");
    let html_c1 = db.render_html_for_chunk(view, 1).expect("chunk 1");

    assert!(html_c0.contains("before-pb"), "chunk 0 body: {html_c0}");
    assert!(!html_c0.contains("after-pb"), "chunk 0 must NOT leak chunk 1's body: {html_c0}");
    assert!(html_c1.contains("after-pb"), "chunk 1 body: {html_c1}");
    assert!(
        !html_c1.contains("before-pb"),
        "chunk 1 must NOT leak chunk 0's body: {html_c1}"
    );
}
