//! Test #2b from plan §9 — Phase F HTML round-trip gate.
//!
//! Render every chunk via `render_range`; concatenate the events;
//! `insta::assert_snapshot!` on the resulting HTML; assert each
//! element appears as `tei-{name}` and each attribute as
//! `data-{name}`.
//!
//! Uses the same 30-line fixture as `ir_roundtrip_rows.rs` (#2a) so a
//! single source produces both Phase C row-shape evidence and Phase F
//! HTML evidence.

use datei_store_build::ir::writes::*;
use datei_store_build::ir::IrDb;
use datei_store_build::processing::dom_generator_ir::render_events_to_html;
use tempfile::NamedTempFile;

use crate::support::render::RenderExt;

const FIXTURE: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
  <teiHeader>
    <fileDesc>
      <titleStmt><title>Roundtrip Fixture</title></titleStmt>
      <publicationStmt><p>For test #2a.</p></publicationStmt>
      <sourceDesc><p>Inline source.</p></sourceDesc>
    </fileDesc>
  </teiHeader>
  <text>
    <body>
      <p xml:id="p1">
        On <date when="1834-08-08" cert="high">8 August 1834</date>
        <persName type="historical">Jeremias Gotthelf</persName> wrote.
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
fn render_full_file_via_per_file_chunk_emits_tei_and_data_attrs() {
    let tmp = NamedTempFile::new().unwrap();
    let path = tmp.path().to_path_buf();
    let mut db = IrDb::open(&path).unwrap();

    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("fixture.xml").unwrap(),
            "fixture.xml",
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

    let mut html = String::new();
    for c in &chunks {
        let events = db.render_range(c.root_node_id, c.doc_order_end).unwrap();
        html.push_str(&render_events_to_html(&events, &std::collections::HashMap::new()));
    }

    // Snapshot the entire HTML — captures whitespace fidelity and
    // attribute ordering. The snapshot is named by the test alone: the
    // test binary's crate name differs between Bazel and Cargo.
    insta::with_settings!({ prepend_module_to_snapshot => false }, {
        insta::assert_snapshot!(html);
    });

    // Spot assertions on the tei-* and data-* contracts (REQ from the
    // project CLAUDE.md "Design Rules" §1, §2, §5):
    // - every TEI element renders as a tei-* tag
    assert!(html.contains("<tei-tei"), "TEI root → tei-tei");
    assert!(html.contains("<tei-teiheader"), "teiHeader lower-cased");
    assert!(html.contains("<tei-persname"));
    assert!(html.contains("<tei-list"));
    assert!(html.contains("<tei-item"));
    // - every TEI attribute renders as data-*
    assert!(html.contains(r#"data-when="1834-08-08""#));
    assert!(html.contains(r#"data-cert="high""#));
    assert!(html.contains(r#"data-type="historical""#));
    assert!(html.contains(r#"data-type="bullet""#));
    // - xml:id stored separately in nodes.xml_id → data-xml-id
    assert!(html.contains(r#"data-xml-id="p1""#));
    // - text preserved verbatim
    assert!(html.contains("Jeremias Gotthelf"));
    assert!(html.contains("8 August 1834"));
    assert!(html.contains("first"));
    assert!(html.contains("second"));

    // Open/close balance: same number of <tei- as </tei-.
    let opens = html.matches("<tei-").count();
    let closes = html.matches("</tei-").count();
    assert_eq!(opens, closes, "every Open paired with a Close");
}
