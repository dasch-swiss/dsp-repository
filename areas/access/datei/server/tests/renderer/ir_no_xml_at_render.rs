//! Test #15 from plan §9 — Phase H gate: no XML at render time
//! (REQ-1.3).
//!
//! Two-layer enforcement:
//!
//! - **(a) Source-file lint** — assert that the IR render layer (`src/viewer/render.rs`,
//!   `src/ir/query.rs`, `src/processing/dom_generator_ir.rs`) does not import or reference
//!   `quick_xml::`, `roxmltree::`, or `crate::tei::parser::`. This is a fast pre-flight; treat it
//!   as a tripwire only — see (b) for the strong guarantee.
//!
//! - **(b) Run-time check** — load a fixture into the IrDb, then **delete the source XML file from
//!   disk**, then render via `render_range` + `render_events_to_html`. If render succeeds, the IR
//!   layer demonstrably has no dependency on the source XML at render time. This is the strong
//!   guarantee per the plan §13 note on test #15 strength.
//!
//! `register_source_file` records `(original_path, storage_path)` as
//! strings only; nothing in the IR API reads bytes from `storage_path`
//! after `load_source_file` returns. This test makes that contract
//! observable: a missing source file must not break render.
#![allow(clippy::disallowed_methods)]

use datei_store_build::ir::writes::*;
use datei_store_build::ir::IrDb;
use datei_store_build::processing::dom_generator_ir::render_events_to_html;
use tempfile::{NamedTempFile, TempDir};

use crate::support::render::RenderExt;

const FIXTURE: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
  <teiHeader>
    <fileDesc>
      <titleStmt><title>No-XML-At-Render Fixture</title></titleStmt>
      <publicationStmt><p>For test #15(b).</p></publicationStmt>
      <sourceDesc><p>Inline source.</p></sourceDesc>
    </fileDesc>
  </teiHeader>
  <text>
    <body>
      <p xml:id="p1">
        On <date when="1834-08-08">8 August 1834</date>
        <persName>Jeremias Gotthelf</persName> wrote.
      </p>
      <list type="bullet">
        <item>first</item>
        <item>second</item>
      </list>
    </body>
  </text>
</TEI>
"#;

#[test]
fn render_succeeds_after_source_xml_file_is_deleted_from_disk() {
    // (b) Run-time check — strong guarantee per plan §9 test #15(b)
    // and §13 note on test #15 strength.
    //
    // 1. Write the fixture to a real file on disk under a TempDir.
    // 2. Open an IrDb in a separate tempfile.
    // 3. Register the source file (path-only) and load its bytes.
    // 4. Build a route map for one PerFile chunk.
    // 5. **Delete the on-disk XML file.**
    // 6. Render via `render_range` and `render_events_to_html`. Success here means render never
    //    touches the source XML.

    let xml_dir = TempDir::new().unwrap();
    let xml_path = xml_dir.path().join("fixture.xml");
    std::fs::write(&xml_path, FIXTURE).unwrap();
    assert!(xml_path.exists(), "fixture written to disk");

    let db_file = NamedTempFile::new().unwrap();
    let mut db = IrDb::open(db_file.path()).unwrap();

    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("fixture.xml").unwrap(),
            &xml_path.to_string_lossy(),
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
    assert_eq!(chunks.len(), 1, "PerFile produces one chunk");

    // Remove the source XML file. From this point on, any code that
    // tries to re-parse the original bytes will fail.
    std::fs::remove_file(&xml_path).unwrap();
    assert!(!xml_path.exists(), "source XML deleted before render starts");

    // Render must succeed using only IrDb state.
    let mut html = String::new();
    for c in &chunks {
        let events = db
            .render_range(c.root_node_id, c.doc_order_end)
            .expect("render_range must not depend on source XML on disk");
        html.push_str(&render_events_to_html(&events, &std::collections::HashMap::new()));
    }

    // Sanity checks on the produced HTML — proves render really ran
    // end-to-end, not that we silently produced an empty string.
    assert!(html.contains("<tei-tei"), "rendered TEI root");
    assert!(html.contains("<tei-persname"), "rendered persName");
    assert!(html.contains("Jeremias Gotthelf"), "rendered text content");
    assert!(html.contains(r#"data-when="1834-08-08""#), "rendered attribute");
    let opens = html.matches("<tei-").count();
    let closes = html.matches("</tei-").count();
    assert_eq!(opens, closes, "render emits balanced tei-* tags");
}

#[test]
fn render_succeeds_when_storage_path_never_existed() {
    // Stronger variant: the storage_path passed to
    // `register_source_file` need never have existed on disk. This
    // demonstrates that `register_source_file` is a string-keyed
    // metadata write; the IR load+render path takes XML bytes only
    // through `load_source_file(sf, xml)`.

    let db_file = NamedTempFile::new().unwrap();
    let mut db = IrDb::open(db_file.path()).unwrap();

    let phantom_path = std::path::Path::new("/nonexistent/never/created.xml");
    assert!(!phantom_path.exists(), "phantom path is not on disk");

    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("fixture.xml").unwrap(),
            &phantom_path.to_string_lossy(),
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

    let mut html = String::new();
    for c in &chunks {
        let events = db.render_range(c.root_node_id, c.doc_order_end).unwrap();
        html.push_str(&render_events_to_html(&events, &std::collections::HashMap::new()));
    }
    assert!(html.contains("<tei-tei"));
    assert!(html.contains("Jeremias Gotthelf"));
}
