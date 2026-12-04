//! Phase 4 acceptance — a 1×1 grid with one slot bound to `<body>`
//! renders that subtree inside the grid container.
//!
//! `docs/specs/2026-07-13-page-setup-slot-model-plan.md` §Phase 4
//! acceptance line 286.
//!
//! Structural checks — the cell's HTML fragment carries the picked
//! subtree wrapped by `<div class="datei-grid">` and
//! `<div class="datei-grid-cell ...">`, with `datei-slot-{name}` marker
//! classes stamped on the slot's elements.

#![allow(clippy::disallowed_methods)]

use datei_store_build::ir::writes::*;
use datei_store_build::ir::{page_setup, IrDb, IrError, ViewId};
use tempfile::NamedTempFile;

use crate::support::render::RenderExt;

const FIXTURE: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text>
<body>
<p xml:id="p1">alpha</p>
<p xml:id="p2">beta</p>
</body>
</text>
</TEI>"##;

fn seed() -> (NamedTempFile, IrDb, ViewId) {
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
        // dom_equivalent=true (default) so ancestors are reopened.
        let slot = page_setup::create_slot(
            tx.conn(),
            view,
            "body",
            datei_store_build::ir::SlotKind::Text,
            page_setup::SlotFlags::default(),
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
fn one_by_one_grid_wraps_body_content_in_grid_container() {
    let (_tmp, db, view) = seed();
    let html = db.render_html_for_chunk(view, 0).expect("render chunk 0");
    assert!(
        html.starts_with("<div class=\"datei-grid\">"),
        "expected grid wrapper prefix, got: {html}"
    );
    assert!(html.ends_with("</div>"), "expected grid wrapper suffix, got: {html}");
    assert!(
        html.contains("<div class=\"datei-grid-cell datei-grid-cell-r1-c1\""),
        "expected cell wrapper with position class, got: {html}"
    );
    assert!(html.contains("alpha"), "cell must contain body text");
    assert!(html.contains("beta"), "cell must contain body text");
    // Ancestor chain reopened (dom_equivalent=true default).
    assert!(html.contains("<tei-tei"), "ancestor chain reopened");
    assert!(html.contains("<tei-text"), "ancestor chain reopened");
    assert!(html.contains("<tei-body"), "ancestor chain reopened");
}

#[test]
fn one_by_one_cell_carries_slot_markers_on_body_and_descendants() {
    let (_tmp, db, view) = seed();
    let html = db.render_html_for_chunk(view, 0).expect("render chunk 0");
    // Slot markers land on <tei-body> (picker root) and its
    // descendants; `datei-slot-body` present on body + descendants.
    // Also on the reconstructed ancestors under dom_equivalent=true.
    let occurrences = html.matches("datei-slot-body").count();
    assert!(
        occurrences >= 3,
        "expected at least 3 slot marker stamps (body + two <p>s), got {occurrences} in: {html}"
    );
    // The outer grid container class `datei-grid` is on the
    // wrapper <div> only — never stamped on inner `<tei-*>`
    // descendants. Stamping it on descendants would make every one
    // of them match `.datei-grid { display: grid; … }` and
    // collapse cell content into narrow single-column tracks.
    assert_eq!(
        html.matches(r#"class="datei-grid""#).count(),
        1,
        "datei-grid appears exactly once, on the outer wrapper: {html}"
    );
}

#[test]
fn tei_grid_main_is_only_on_the_outer_wrapper_never_on_inner_elements() {
    let (_tmp, db, view) = seed();
    let html = db.render_html_for_chunk(view, 0).expect("render chunk 0");

    // Outer wrapper still present.
    assert_eq!(
        html.matches(r#"class="datei-grid""#).count(),
        1,
        "datei-grid appears exactly once, on the outer container div: {html}"
    );

    // Cell wrapper on its own distinct class, still present.
    assert!(
        html.contains(r#"class="datei-grid-cell datei-grid-cell-r1-c1""#),
        "cell wrapper still present: {html}"
    );

    // No `<tei-*>` element opening tag carries `datei-grid` in
    // its class attribute. Split on `<tei-` so we inspect only
    // custom-element opening tags, then walk each tag up to `>`.
    for chunk in html.split("<tei-").skip(1) {
        let open = chunk.split('>').next().unwrap_or("");
        assert!(
            !open.contains("datei-grid"),
            "no <tei-*> element must carry datei-grid marker; got opening tag: <tei-{open}>"
        );
    }
}

#[test]
fn cell_carries_inline_grid_row_and_grid_column_style() {
    // Phase 3 acceptance (plan lines 499–504): a bound cell's HTML
    // contains `style="grid-row: {n}; grid-column: {c} / span {s}"`
    // with 1-based line numbers derived from the item's IR fields.
    //
    // For the single row-0, single-item grid seeded above, the item
    // has row_index=0, col_start=0, col_span=12. The cell must render
    // with `grid-row: 1; grid-column: 1 / span 12`.
    let (_tmp, db, view) = seed();
    let html = db.render_html_for_chunk(view, 0).expect("render chunk 0");
    let expected =
        "<div class=\"datei-grid-cell datei-grid-cell-r1-c1\" style=\"grid-row: 1; grid-column: 1 / span 12\">";
    assert!(
        html.contains(expected),
        "cell inline style must be `grid-row: 1; grid-column: 1 / span 12` — got: {html}"
    );
}

#[test]
fn a_cell_with_a_row_span_renders_it_in_grid_row() {
    let (_tmp, mut db, view) = seed();
    db.with_lifecycle_tx(|tx| {
        tx.conn()
            .execute("UPDATE page_setup_grid_items SET row_span = 2 WHERE view_id = ?1", [view.0])?;
        Ok::<(), IrError>(())
    })
    .unwrap();
    let html = db.render_html_for_chunk(view, 0).expect("render chunk 0");
    assert!(
        html.contains("style=\"grid-row: 1 / span 2; grid-column: 1 / span 12\""),
        "row span must render in grid-row — got: {html}"
    );
}
