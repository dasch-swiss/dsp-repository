//! Element (structural) splits tile the document like milestone splits:
//! a chunk runs from one matched element to just before the next, and
//! the last chunk runs to the file end — so trailing siblings of the
//! matched elements' container (e.g. `<back>` after `</body>`) ride in
//! the last chunk. A page-setup slot whose picker is a wrapping ancestor
//! (`<text>` / `<body>`) resolves against these tiled chunks and clamps
//! to the intersection of the picker's subtree and the chunk.

#![allow(clippy::disallowed_methods)]

use datei_store_build::ir::writes::*;
use datei_store_build::ir::{page_setup, view_config, IrDb, IrError, ViewConfigKey, ViewId};
use tempfile::NamedTempFile;

use crate::support::render::RenderExt;

// Two `<div type="chapter">` inside `<body>`, then a `<back>` with an
// apparatus that is a sibling of `<body>` under `<text>`.
const FIXTURE: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text>
<body>
<div type="chapter"><p>DIV-ONE-content</p></div>
<div type="chapter"><p>DIV-TWO-content</p></div>
</body>
<back>
<listApp><app><lem>BACK-APPARATUS-content</lem></app></listApp>
</back>
</text>
</TEI>"##;

fn seed_div_split() -> (NamedTempFile, IrDb, ViewId) {
    let tmp = NamedTempFile::new().unwrap();
    let mut db = IrDb::open(tmp.path()).unwrap();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("d.xml").unwrap(),
            "d.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, FIXTURE, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    let view = db.ensure_view("V").unwrap();
    db.bind_view_file(view, sf, datei_store_build::ir::view_files::ViewFileKind::Tei, 0)
        .unwrap();
    // Split on the containment path text/body/div.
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
            &ViewConfigKey::SplitConfigSplitPath { source_file_id: sf },
            &split_path_json(&["text", "body", "div"]),
        )?;
        Ok::<(), IrError>(())
    })
    .unwrap();
    db.rebuild_route_map(view).unwrap();
    db.materialise_layer_b_identity(view).unwrap();
    (tmp, db, view)
}

/// Build a `split_path` JSON value from a bare element-name chain (no
/// attribute predicates) — the storage shape the split-config save
/// handler writes.
fn split_path_json(names: &[&str]) -> String {
    let segs: Vec<datei_store_build::config::SplitSegment> = names
        .iter()
        .map(|n| datei_store_build::config::SplitSegment { name: n.to_string(), attributes: Vec::new() })
        .collect();
    serde_json::to_string(&segs).unwrap()
}

#[test]
fn div_split_last_chunk_includes_trailing_back() {
    let (_tmp, mut db, view) = seed_div_split();
    let chunks = db.list_route_map(view).unwrap();
    // Two matched divs → two chunks (div1, and div2 which runs to file
    // end and so carries the trailing <back>).
    assert_eq!(chunks.len(), 2, "two <div> boundaries → two tiled chunks");
    // A `<text>` picker so the cell spans the whole body, including the
    // trailing `<back>` — this asserts chunk tiling, not slot scoping.
    bind_single_slot(&mut db, view, "text");

    let first = db.render_html_for_chunk(view, 0).unwrap();
    assert!(first.contains("DIV-ONE-content"), "chunk 0 has div1: {first}");
    assert!(
        !first.contains("BACK-APPARATUS-content"),
        "chunk 0 does not carry the trailing <back>: {first}"
    );

    let last = db.render_html_for_chunk(view, 1).unwrap();
    assert!(last.contains("DIV-TWO-content"), "last chunk has div2: {last}");
    assert!(
        last.contains("BACK-APPARATUS-content"),
        "last chunk carries the trailing <back> apparatus: {last}"
    );
}

// Bind a page-setup grid with a single slot picking a wrapping ancestor,
// then assert the last chunk renders it. `<text>` reaches the file end,
// so it renders div2 AND the trailing <back>; `<body>` ends at
// `</body>`, so the overlap clamp shows div2 only.
fn bind_single_slot(db: &mut IrDb, view: ViewId, picker: &str) {
    db.with_lifecycle_tx(|tx| {
        page_setup::ensure_grid(tx.conn(), view)?;
        let item = page_setup::add_first_row(tx.conn(), view)?;
        let flags = page_setup::SlotFlags::default(); // chunk-bounded, dom-equivalent
        let slot = page_setup::create_slot(
            tx.conn(),
            view,
            "main",
            datei_store_build::ir::SlotKind::Text,
            flags,
            picker,
            None,
        )?;
        page_setup::bind_item_to_slot(tx.conn(), item, Some(slot))?;
        Ok::<(), IrError>(())
    })
    .unwrap();
}

#[test]
fn text_picker_last_chunk_shows_div_and_back() {
    let (_tmp, mut db, view) = seed_div_split();
    bind_single_slot(&mut db, view, "text");
    let last = db.render_html_for_chunk(view, 1).unwrap();
    assert!(last.contains("DIV-TWO-content"), "<text> picker shows div2: {last}");
    assert!(
        last.contains("BACK-APPARATUS-content"),
        "<text> picker reaches the trailing <back>: {last}"
    );
    // The wrapping ancestor is reopened around the chunk body.
    assert!(last.contains("<tei-text"), "ancestor chain reopened: {last}");
}

#[test]
fn body_picker_last_chunk_clamps_out_back() {
    let (_tmp, mut db, view) = seed_div_split();
    bind_single_slot(&mut db, view, "body");
    let last = db.render_html_for_chunk(view, 1).unwrap();
    assert!(last.contains("DIV-TWO-content"), "<body> picker shows div2: {last}");
    assert!(
        !last.contains("BACK-APPARATUS-content"),
        "<body> picker clamps at </body>, excluding the trailing <back>: {last}"
    );
    assert!(last.contains("<tei-body"), "body wrapper present: {last}");
}

// Content before the first matched element, with the default
// (merge) preamble handling — no `preamble_as_separate_chunk` set.
const FIXTURE_WITH_FRONT: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text>
<body>
<p>FRONT-MATTER-content</p>
<div type="chapter"><p>DIV-ONE-content</p></div>
<div type="chapter"><p>DIV-TWO-content</p></div>
</body>
</text>
</TEI>"##;

#[test]
fn div_split_merges_pre_boundary_content_into_first_chunk_by_default() {
    let tmp = NamedTempFile::new().unwrap();
    let mut db = IrDb::open(tmp.path()).unwrap();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("d.xml").unwrap(),
            "d.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(
        sf,
        FIXTURE_WITH_FRONT,
        &datei_store_build::odd::conflict::ConflictMap::default(),
    )
    .unwrap();
    let view = db.ensure_view("V").unwrap();
    db.bind_view_file(view, sf, datei_store_build::ir::view_files::ViewFileKind::Tei, 0)
        .unwrap();
    // Split on the containment path text/body/div. Default: pre-<div>
    // content merges into the first chunk (no preamble_as_separate_chunk).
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
            &ViewConfigKey::SplitConfigSplitPath { source_file_id: sf },
            &split_path_json(&["text", "body", "div"]),
        )?;
        Ok::<(), IrError>(())
    })
    .unwrap();
    db.rebuild_route_map(view).unwrap();
    db.materialise_layer_b_identity(view).unwrap();

    let chunks = db.list_route_map(view).unwrap();
    // Merge default: FRONT-MATTER does NOT get its own chunk. Two divs →
    // two chunks; the first (rooted at the file root) carries the front
    // matter AND div1.
    assert_eq!(
        chunks.len(),
        2,
        "merge default: pre-<div> content folds into the first chunk, so \
         two <div>s yield two chunks (not three)"
    );
    // A `<text>` picker so the cell spans the whole body, including the
    // trailing `<back>` — this asserts chunk tiling, not slot scoping.
    bind_single_slot(&mut db, view, "text");

    let first = db.render_html_for_chunk(view, 0).unwrap();
    assert!(
        first.contains("FRONT-MATTER-content"),
        "first chunk carries the merged pre-boundary content: {first}"
    );
    assert!(first.contains("DIV-ONE-content"), "first chunk also carries div1: {first}");
    assert!(!first.contains("DIV-TWO-content"), "first chunk stops before div2: {first}");
}
