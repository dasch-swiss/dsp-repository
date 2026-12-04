//! A chunk is the source tree reconstructed over its range, so descendant
//! CSS selectors keep working (CLAUDE.md "the render contract"
//! "Preservation of the XML DOM"): the elements open at the chunk's start
//! are reopened, and each closes where the source closes it.
//!
//! Splitting at `<pb/>` produces chunks rooted at the `<pb/>` element
//! itself for every chunk after chunk 0; the rendered HTML still holds
//! the `<tei-tei>`, `<tei-text>`, `<tei-body>`, `<tei-div>` wrappers
//! (`render_html_for_chunk`). This file pins:
//!
//! 1. Chunk 0 (root == file root) → no extra wrappers.
//! 2. Chunk N>0 (root == `<pb/>` etc.) → the elements open at the cut reopened before the chunk
//!    body.
//! 3. Attribute preservation on reopened ancestors.

#![allow(clippy::disallowed_methods)]

use datei_store_build::ir::view_config::{self, ViewConfigKey};
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{IrDb, PointerConfig};
use tempfile::NamedTempFile;

use crate::support;
use crate::support::render::RenderExt;

/// TEI fixture with one `<pb/>` milestone partway through a single
/// `<div>`. Three intermediate ancestors live between the file root
/// and the `<pb/>`: `text`, `body`, `div`.
///
/// The `<div type="chapter">` attribute is asserted on the reopened
/// ancestor to verify attribute preservation.
const FIXTURE: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text>
<body>
<div type="chapter" xml:id="ch1">
<p>before page break</p>
<pb n="2"/>
<p>after page break</p>
</div>
</body>
</text>
</TEI>"##;

fn seed(view_name: &str, milestone: &str) -> (NamedTempFile, IrDb, datei_store_build::ir::ViewId) {
    seed_with(FIXTURE, view_name, milestone)
}

fn seed_with(fixture: &str, view_name: &str, milestone: &str) -> (NamedTempFile, IrDb, datei_store_build::ir::ViewId) {
    let tmp = NamedTempFile::new().unwrap();
    let mut db = IrDb::open(tmp.path()).unwrap();
    db.set_pointer_config(&PointerConfig::None).unwrap();

    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("doc.xml").unwrap(),
            "doc.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, fixture, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();

    let view = db.ensure_view(view_name).unwrap();
    db.bind_view_file(view, sf, datei_store_build::ir::view_files::ViewFileKind::Tei, 0)
        .unwrap();

    // Promote view-level granularity to per_element/<milestone>.
    // Keep the pre-milestone content as its own chunk so chunk 0 is
    // rooted at the file root and chunk 1 at the milestone — the split
    // this test's ancestor-reopening assertions rely on. (With the
    // default merge, the single-milestone fixture would collapse to one
    // chunk.)
    let milestone_owned = milestone.to_string();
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
            &milestone_owned,
        )?;
        view_config::set::<bool>(tx, view, &ViewConfigKey::GranularityPreambleAsSeparateChunk, &true)?;
        Ok(())
    })
    .unwrap();
    db.rebuild_route_map(view).unwrap();
    db.materialise_layer_b_identity(view).unwrap();
    // Every view carries a page setup; the render path requires it.
    db.with_lifecycle_tx(|tx| support::seed_default_with_main_text_slot(tx.conn(), view))
        .unwrap();

    (tmp, db, view)
}

/// Strip the page-setup grid chrome, returning the edition markup a cell
/// contains. The render path wraps every chunk in
/// `<div class="datei-grid"><div class="datei-grid-cell …">…</div></div>`;
/// these tests are about the ancestor chain *inside* that cell, so the
/// wrapper is peeled off before the boundary assertions.
fn cell_inner(html: &str) -> &str {
    assert_eq!(
        html.matches("<div class=\"datei-grid-cell").count(),
        1,
        "cell_inner assumes a single-cell grid; got: {html}"
    );
    let cell = html.find("datei-grid-cell").expect("grid cell opening tag present");
    let open_end = cell + html[cell..].find('>').expect("cell tag closes") + 1;
    let inner = html[open_end..]
        .trim_end()
        .strip_suffix("</div></div>")
        .expect("grid cell and container closing tags");
    inner.trim()
}

#[test]
fn chunk_zero_renders_naturally_with_root_no_extra_wrappers() {
    // REQ-1.3 — when the chunk root IS the file root, the ancestor
    // chain is empty and the helper emits no extra opens/closes.
    let (_tmp, db, view) = seed("v_chunk0", "pb");
    let chunks = db.list_route_map(view).unwrap();
    assert!(chunks.len() >= 2, "fixture must produce at least 2 chunks");

    // Sanity: chunk 0's root really is the file root (parent_id NULL).
    let html0_full = db.render_html_for_chunk(view, 0).expect("render chunk 0");
    let html0 = cell_inner(&html0_full);
    assert!(html0.starts_with("<tei-tei"), "chunk 0 starts with file root: {html0}");
    // Balanced.
    let opens = html0.matches("<tei-").count();
    let closes = html0.matches("</tei-").count();
    assert_eq!(opens, closes, "chunk 0 balanced: {html0}");
}

#[test]
fn chunk_one_reopens_full_ancestor_chain() {
    // REQ-1.1 — chunk 1 is rooted at <pb/>; the rendered HTML must
    // open tei-tei → tei-text → tei-body → tei-div BEFORE <tei-pb …>
    // and close them in reverse AFTER the chunk body.
    let (_tmp, db, view) = seed("v_chunk1", "pb");
    let chunks = db.list_route_map(view).unwrap();
    assert!(chunks.len() >= 2);

    let html_full = db.render_html_for_chunk(view, 1).expect("render chunk 1");
    let html = cell_inner(&html_full);

    // Top-down ancestor reopening prefix. The cell's slot picks
    // `<text>`, so the reopened chain starts there.
    assert!(
        html.starts_with("<tei-text"),
        "chunk 1 must open with the slot's picker root: {html}"
    );
    // Find the order of the structural wrappers — they must appear
    // top-down BEFORE the chunk root (<tei-pb …>).
    let idx_text = html.find("<tei-text").expect("tei-text present");
    let idx_body = html.find("<tei-body").expect("tei-body present");
    let idx_div = html.find("<tei-div").expect("tei-div present");
    let idx_pb = html.find("<tei-pb").expect("tei-pb present");
    assert!(idx_text < idx_body);
    assert!(idx_body < idx_div);
    assert!(idx_div < idx_pb);

    // REQ-1.2 — reopened tei-div must carry its original attributes.
    // `data-type="chapter"` and `data-xml-id="ch1"` come from the
    // original `<div type="chapter" xml:id="ch1">`.
    assert!(html.contains(r#"data-type="chapter""#), "reopened div keeps data-type: {html}");
    assert!(html.contains(r#"data-xml-id="ch1""#), "reopened div keeps data-xml-id: {html}");

    // Closes in reverse — last 4 closes (after the body) must be
    // </tei-div>, </tei-body>, </tei-text>, </tei-tei> in that order
    // (innermost first). We pin the suffix: the trailing closes
    // straight from the wrapper unwinding.
    let trimmed = html.trim_end();
    assert!(
        trimmed.ends_with("</tei-text>"),
        "tail close unwinds to the picker root: {html}"
    );
    // Order check: each next-outer close appears AFTER the previous.
    let last_close_div = trimmed.rfind("</tei-div>").unwrap();
    let last_close_body = trimmed.rfind("</tei-body>").unwrap();
    let last_close_text = trimmed.rfind("</tei-text>").unwrap();
    assert!(last_close_div < last_close_body);
    assert!(last_close_body < last_close_text);

    // Balanced.
    let opens = html.matches("<tei-").count();
    let closes = html.matches("</tei-").count();
    assert_eq!(opens, closes, "chunk 1 wrapped HTML is balanced: {html}");
}

#[test]
fn chain_is_empty_when_chunk_root_is_file_root() {
    // Chunk 0's root has parent_id NULL, so there is nothing to reopen.
    let (_tmp, db, view) = seed("v_helper", "pb");
    let chunks = db.list_route_map(view).unwrap();
    let chain = db.reopened_chain(chunks[0].root_node_id, None).unwrap();
    assert!(chain.is_empty(), "chunk 0 has no ancestors to open");
}

#[test]
fn chain_around_inner_chunk_is_reopened_and_closed_in_order() {
    // For chunk 1 the chain is one element per ancestor (TEI/text/body/div
    // = 4), outermost first; the rendered unit opens them in that order
    // and closes them innermost first.
    use datei_store_build::ir::RenderEvent;
    let (_tmp, db, view) = seed("v_helper2", "pb");
    let chunks = db.list_route_map(view).unwrap();
    let chain = db.reopened_chain(chunks[1].root_node_id, None).unwrap();
    let names: Vec<_> = chain.iter().map(|n| n.element_name.as_deref().unwrap()).collect();
    assert_eq!(names, ["TEI", "text", "body", "div"]);

    let unit = db
        .render_unit_range(&chain, chunks[1].root_node_id, chunks[1].doc_order_end, &[])
        .unwrap();
    assert_eq!(unit.body_start, 4, "body starts after the four chain opens");
    let opens: Vec<_> = unit.events[..4]
        .iter()
        .map(|e| match e {
            RenderEvent::Open { name, .. } => name.as_str(),
            other => panic!("expected chain Open, got {other:?}"),
        })
        .collect();
    assert_eq!(opens, ["TEI", "text", "body", "div"]);
    let closes: Vec<_> = unit.events[unit.events.len() - 4..]
        .iter()
        .map(|e| match e {
            RenderEvent::Close { name, .. } => name.as_str(),
            other => panic!("expected chain Close, got {other:?}"),
        })
        .collect();
    assert_eq!(closes, ["div", "body", "text", "TEI"]);
}

#[test]
fn a_unit_prints_the_gaps_it_holds_and_none_beyond_its_edges() {
    use datei_store_build::ir::RenderEvent;
    let fixture = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body><div><l xml:space="preserve"><hi>a</hi> <pb n="2"/> <hi>b</hi> </l></div></body></text></TEI>"#;
    let (_tmp, db, view) = seed_with(fixture, "v_gaps", "pb");
    let chunks = db.list_route_map(view).unwrap();
    let shown = |i: usize| -> String {
        let chain = db.reopened_chain(chunks[i].root_node_id, None).unwrap();
        let unit = db
            .render_unit_range(&chain, chunks[i].root_node_id, chunks[i].doc_order_end, &[])
            .unwrap();
        unit.events
            .iter()
            .map(|e| match e {
                RenderEvent::Open { name, .. } => format!("<{name}>"),
                RenderEvent::Close { name, .. } => format!("</{name}>"),
                RenderEvent::Text { text, .. } => text.clone(),
                RenderEvent::Space => "_".to_string(),
                RenderEvent::LabelInsert { .. } => String::new(),
            })
            .collect()
    };
    // The `<l>` the first unit cuts keeps its end-tag gap for the second.
    assert_eq!(shown(0), "<TEI><text><body><div><l><hi>a</hi></l></div></body></text></TEI>");
    // The gap before the unit's first node lies before the unit; the
    // reopened `<l>` ends in the unit, so its end-tag gap prints.
    assert_eq!(
        shown(1),
        "<TEI><text><body><div><l><pb></pb>_<hi>b</hi>_</l></div></body></text></TEI>"
    );
}
