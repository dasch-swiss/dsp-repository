//! Duplicate `xml:id` handling at the row level.
//!
//! Assert that duplicate `xml:id` values are stored as suffixed
//! `__dup{N}` strings with the original-keyed `xml_id_collision`
//! occurrence number. Source XML is **never** modified —
//! `content_hash` must equal `sha256` of the on-disk bytes.
//!
//! Uses raw `rusqlite::Connection::open` to inspect IR DB state independently
//! of `IrDb`. The crate-level `disallowed_methods` lint is opted
//! out file-wide for this integration test.

#![allow(clippy::disallowed_methods)]

use std::path::PathBuf;

use datei_store_build::ir::writes::*;
use datei_store_build::ir::IrDb;
use tempfile::NamedTempFile;

use crate::support::render::RenderExt;

fn fresh_db() -> (NamedTempFile, PathBuf, IrDb) {
    let tmp = NamedTempFile::new().unwrap();
    let path = tmp.path().to_path_buf();
    let db = IrDb::open(&path).unwrap();
    (tmp, path, db)
}

// ---------------------------------------------------------------------
// Phase F addition — rendered HTML carries the suffixed data-xml-id.
// ---------------------------------------------------------------------

#[test]
fn rendered_html_carries_suffixed_data_xml_id() {
    use datei_store_build::processing::dom_generator_ir::render_events_to_html;

    let xml = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body>
<anchor xml:id="x"/>
<anchor xml:id="x"/>
<anchor xml:id="x"/>
</body></text>
</TEI>"#;
    let (_tmp, _path, mut db) = fresh_db();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("dup.xml").unwrap(),
            "dup.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, xml, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();

    let view = db.ensure_view("V1").unwrap();
    db.bind_view_file(view, sf, datei_store_build::ir::view_files::ViewFileKind::Tei, 0)
        .unwrap();
    db.rebuild_route_map(view).unwrap();
    let chunks = db.list_route_map(view).unwrap();

    let events = db.render_range(chunks[0].root_node_id, chunks[0].doc_order_end).unwrap();
    let html = render_events_to_html(&events, &std::collections::HashMap::new());

    // First occurrence keeps the bare id; second/third are suffixed.
    assert!(html.contains(r#"data-xml-id="x""#));
    assert!(html.contains(r#"data-xml-id="x__dup2""#));
    assert!(html.contains(r#"data-xml-id="x__dup3""#));
    // No bare `data-xml-id="x"` for the duplicates: count exactly one
    // occurrence of the un-suffixed form.
    assert_eq!(html.matches(r#"data-xml-id="x""#).count(), 1);
}
