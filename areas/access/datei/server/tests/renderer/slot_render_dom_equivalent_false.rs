//! Phase 4 acceptance — S5: `dom_equivalent=false` bypasses ancestor
//! reconstruction. The cell renders only the bare picker subtree,
//! and the slot marker chain starts at the picker root.
//!
//! `docs/specs/2026-07-16-refactor-page-setup-gui-redesign-plan.md`
//! §Phase 3 acceptance.

#![allow(clippy::disallowed_methods)]

use datei_store_build::ir::writes::*;
use datei_store_build::ir::{page_setup, IrDb, IrError, ViewId};
use tempfile::NamedTempFile;

use crate::support::render::RenderExt;

const FIXTURE: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text>
<body>
<p xml:id="p1">alpha</p>
</body>
</text>
</TEI>"##;

fn seed_dom_equivalent(dom_equivalent: bool) -> (NamedTempFile, IrDb, ViewId) {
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
    db.rebuild_route_map(view).unwrap();
    db.materialise_layer_b_identity(view).unwrap();

    db.with_lifecycle_tx(|tx| {
        page_setup::ensure_grid(tx.conn(), view)?;
        let item = page_setup::add_first_row(tx.conn(), view)?;
        let flags = page_setup::SlotFlags { dom_equivalent, ..page_setup::SlotFlags::default() };
        let slot = page_setup::create_slot(
            tx.conn(),
            view,
            "body",
            datei_store_build::ir::SlotKind::Text,
            flags,
            "body",
            None,
        )?;
        page_setup::bind_item_to_slot(tx.conn(), item, Some(slot))?;
        Ok::<(), IrError>(())
    })
    .unwrap();
    (tmp, db, view)
}

#[test]
fn dom_equivalent_false_omits_reopened_ancestor_chain() {
    let (_tmp, db, view) = seed_dom_equivalent(false);
    let html = db.render_html_for_chunk(view, 0).expect("render chunk 0");

    // Grid wrapper + cell wrapper still present.
    assert!(html.contains("<div class=\"datei-grid\">"));
    assert!(html.contains("<div class=\"datei-grid-cell datei-grid-cell-"));

    // Bare picker root: <tei-body> present, but <tei-tei> / <tei-text>
    // are NOT reopened around it.
    assert!(html.contains("<tei-body"), "picker root <tei-body> present");
    assert!(
        !html.contains("<tei-tei"),
        "no ancestor reconstruction: <tei-tei> must be absent, got: {html}"
    );
    assert!(
        !html.contains("<tei-text"),
        "no ancestor reconstruction: <tei-text> must be absent, got: {html}"
    );
}

#[test]
fn dom_equivalent_true_reopens_ancestor_chain() {
    let (_tmp, db, view) = seed_dom_equivalent(true);
    let html = db.render_html_for_chunk(view, 0).expect("render chunk 0");

    // dom_equivalent=true (default) reopens <tei-tei> / <tei-text>
    // around the <tei-body> picker root.
    assert!(html.contains("<tei-tei"));
    assert!(html.contains("<tei-text"));
    assert!(html.contains("<tei-body"));
}
