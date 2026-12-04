//! Splitting via `route_map` rebuild.
//!
//! Per-file vs per-element-milestone vs per-element-structural split
//! rules produce the correct number of `(root_node_id, doc_order_end)`
//! chunks. This file only covers row counts and chunk shape.
//!
//! Fixture: an inline TEI document with five `<pb/>` boundaries inside
//! `<body>`, plus several `<div>` elements at depths 2 and 3, so we can
//! exercise all three split rules against the same document.
//!
//! Uses raw `rusqlite::Connection::open` to inspect IR DB state independently
//! of `IrDb`. The crate-level `disallowed_methods` lint is opted
//! out file-wide for this integration test.

#![allow(clippy::disallowed_methods)]

use std::path::PathBuf;

use datei_store_build::ir::view_config::{self, ViewConfigKey};
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{IrDb, PointerConfig, SourceFileId, ViewId};
use datei_store_build::processing::dom_generator_ir::render_events_to_html;
use tempfile::NamedTempFile;

use crate::support::render::RenderExt;

fn set_per_element_milestone(db: &mut IrDb, view: ViewId, sf: SourceFileId, element_name: &str) {
    let name = element_name.to_string();
    db.with_lifecycle_tx(|tx| {
        view_config::set::<String>(
            tx,
            view,
            &ViewConfigKey::SplitConfigMode { source_file_id: sf },
            &"per_element".to_string(),
        )?;
        view_config::set::<String>(tx, view, &ViewConfigKey::SplitConfigSplitElement { source_file_id: sf }, &name)?;
        Ok(())
    })
    .unwrap();
}

fn set_per_element_structural(db: &mut IrDb, view: ViewId, sf: SourceFileId, path: &[&str]) {
    let segs: Vec<datei_store_build::config::SplitSegment> = path
        .iter()
        .map(|n| datei_store_build::config::SplitSegment { name: n.to_string(), attributes: Vec::new() })
        .collect();
    let path_json = serde_json::to_string(&segs).unwrap();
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
            &path_json,
        )?;
        Ok(())
    })
    .unwrap();
}

/// Give content before the first boundary element its own chunk instead
/// of merging it into the first chunk (the merge is the default). Used
/// by tests whose fixtures carry pre-boundary content and want the
/// leading matter isolated so the boundary-rooted chunks line up 1:1
/// with the matched elements after chunk 0.
fn set_preamble_as_separate_chunk(db: &mut IrDb, view: ViewId) {
    db.with_lifecycle_tx(|tx| {
        view_config::set::<bool>(tx, view, &ViewConfigKey::GranularityPreambleAsSeparateChunk, &true)?;
        Ok(())
    })
    .unwrap();
}

const FIXTURE: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text>
<body>
<p>preamble paragraph before any pb</p>
<pb n="1"/>
<div type="chapter">
<head>Chapter 1</head>
<p>page one</p>
</div>
<pb n="2"/>
<div type="chapter">
<head>Chapter 2</head>
<p>page two</p>
<div type="section">
<head>2.1</head>
<p>nested</p>
</div>
</div>
<pb n="3"/>
<p>standalone</p>
<pb n="4"/>
<div type="chapter">
<head>Chapter 3</head>
<p>page four</p>
</div>
<pb n="5"/>
<p>tail after final pb</p>
</body>
</text>
</TEI>"##;

fn fresh_db() -> (NamedTempFile, PathBuf, IrDb) {
    let tmp = NamedTempFile::new().unwrap();
    let path = tmp.path().to_path_buf();
    let db = IrDb::open(&path).unwrap();
    (tmp, path, db)
}

// ---------------------------------------------------------------------
// Phase F additions — HTML output assertions per plan §9 row 10
// ---------------------------------------------------------------------

#[test]
fn per_file_chunk_renders_full_document_html() {
    // PerFile must materialise every TEI element from the fixture as a
    // tei-* tag with data-* attributes, with the source whitespace
    // preserved verbatim.
    let (_tmp, _path, mut db) = fresh_db();
    db.set_pointer_config(&PointerConfig::None).unwrap();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("doc.xml").unwrap(),
            "doc.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, FIXTURE, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();

    let view = db.ensure_view("V1").unwrap();
    db.bind_view_file(view, sf, datei_store_build::ir::view_files::ViewFileKind::Tei, 0)
        .unwrap();
    db.rebuild_route_map(view).unwrap();

    let chunks = db.list_route_map(view).unwrap();
    let events = db.render_range(chunks[0].root_node_id, chunks[0].doc_order_end).unwrap();
    let html = render_events_to_html(&events, &std::collections::HashMap::new());

    // Structural envelope. `<tei-tei` rather than `<tei-tei>` because the
    // root carries a durable `id` attribute.
    assert!(html.starts_with("<tei-tei"));
    assert!(html.trim_end().ends_with("</tei-tei>"));
    // All five `<pb/>` boundaries appear in the output.
    assert_eq!(html.matches("<tei-pb").count(), 5, "five pb milestones rendered");
    // Three top-level chapter divs + one nested section div.
    assert_eq!(html.matches("<tei-div").count(), 4);
    // data-* contract: every TEI attribute survives.
    assert!(html.contains(r#"data-n="1""#));
    assert!(html.contains(r#"data-n="5""#));
    assert!(html.contains(r#"data-type="chapter""#));
    assert!(html.contains(r#"data-type="section""#));
    // Open/close balance.
    let opens = html.matches("<tei-").count();
    let closes = html.matches("</tei-").count();
    assert_eq!(opens, closes);
}

#[test]
fn milestone_chunks_concatenate_to_balanced_html() {
    // Each milestone chunk renders its own balanced HTML slice. The
    // chunk roots are <pb/> elements, so chunk 1..=N each open with a
    // <tei-pb …> tag. Concatenating all six chunks must produce the
    // same Open/Close balance as the original document — chunks are
    // each balanced in isolation (the renderer drains its open stack
    // at the end of every chunk per render.rs).
    let (_tmp, _path, mut db) = fresh_db();
    db.set_pointer_config(&PointerConfig::None).unwrap();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("doc.xml").unwrap(),
            "doc.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, FIXTURE, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();

    let view = db.ensure_view("V1").unwrap();
    db.bind_view_file(view, sf, datei_store_build::ir::view_files::ViewFileKind::Tei, 0)
        .unwrap();
    set_per_element_milestone(&mut db, view, sf, "pb");
    // Isolate the pre-pb content so chunk 0 is the preamble (rooted at
    // TEI) and chunks 1..=5 each open with a <tei-pb …>.
    set_preamble_as_separate_chunk(&mut db, view);
    db.rebuild_route_map(view).unwrap();
    let chunks = db.list_route_map(view).unwrap();
    assert_eq!(chunks.len(), 6);

    let mut chunk_htmls: Vec<String> = Vec::with_capacity(6);
    for c in &chunks {
        let events = db.render_range(c.root_node_id, c.doc_order_end).unwrap();
        let h = render_events_to_html(&events, &std::collections::HashMap::new());
        // Each chunk in isolation is a balanced HTML fragment.
        let opens = h.matches("<tei-").count();
        let closes = h.matches("</tei-").count();
        assert_eq!(opens, closes, "chunk fragment is balanced: {h}");
        chunk_htmls.push(h);
    }

    // Chunk 0 (preamble) is rooted at TEI root and contains the
    // first paragraph but stops before the first <pb/>.
    assert!(chunk_htmls[0].contains("<tei-tei"));
    assert!(chunk_htmls[0].contains("preamble paragraph"));
    assert!(!chunk_htmls[0].contains("<tei-pb"), "preamble is BEFORE first pb");

    // Chunks 1..=5 are rooted at <pb/> elements — each starts with a
    // <tei-pb …> open tag.
    for (i, h) in chunk_htmls.iter().enumerate().skip(1) {
        assert!(h.starts_with("<tei-pb"), "chunk {i} opens with <tei-pb …>: {h}");
    }

    // Last chunk contains the tail text after pb 5.
    assert!(chunk_htmls[5].contains("tail after final pb"));
}

// ---------------------------------------------------------------------
// Step 13.2 — per-file override resolution at the splitting layer
// ---------------------------------------------------------------------

// ---------------------------------------------------------------------
// Step 16 — dense-monotonic chunk_idx across multiple source files
// ---------------------------------------------------------------------

#[test]
fn structural_chunk_root_emits_div_with_data_type() {
    // A PerElementStructural chunk rooted at a <div type="chapter">
    // emits <tei-div data-type="chapter"> as its first tag. With the
    // pre-div preamble kept as its own chunk, chunk 0 is the preamble
    // and chunks 1..=3 are the chapter-div-rooted chunks.
    let (_tmp, _path, mut db) = fresh_db();
    db.set_pointer_config(&PointerConfig::None).unwrap();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("doc.xml").unwrap(),
            "doc.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, FIXTURE, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();

    let view = db.ensure_view("V1").unwrap();
    db.bind_view_file(view, sf, datei_store_build::ir::view_files::ViewFileKind::Tei, 0)
        .unwrap();
    set_per_element_structural(&mut db, view, sf, &["text", "body", "div"]);
    set_preamble_as_separate_chunk(&mut db, view);
    db.rebuild_route_map(view).unwrap();
    let chunks = db.list_route_map(view).unwrap();
    assert_eq!(chunks.len(), 4);

    // Chunk 0 is the preamble, rooted at TEI.
    let events0 = db.render_range(chunks[0].root_node_id, chunks[0].doc_order_end).unwrap();
    let h0 = render_events_to_html(&events0, &std::collections::HashMap::new());
    assert!(h0.starts_with("<tei-tei"), "preamble opens at TEI root: {h0}");

    // Chunks 1..=3 open at their chapter-div root. Each tiles from its
    // div to just before the next boundary (or the file end for the
    // last), so trailing siblings such as the following <pb/> ride with
    // the chunk — the fragment stays balanced but need not end with
    // </tei-div>.
    for c in &chunks[1..] {
        let events = db.render_range(c.root_node_id, c.doc_order_end).unwrap();
        let h = render_events_to_html(&events, &std::collections::HashMap::new());
        assert!(h.starts_with("<tei-div"), "starts at div root: {h}");
        assert!(h.contains(r#"data-type="chapter""#));
        let opens = h.matches("<tei-").count();
        let closes = h.matches("</tei-").count();
        assert_eq!(opens, closes, "div chunk fragment is balanced: {h}");
    }
}
