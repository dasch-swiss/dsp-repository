//! A view's `whitespace.rules` reach the text an `ElementText` label part
//! and sort key read; a Table link value built from a `node` part keeps the
//! element's text as stored.

#![allow(clippy::disallowed_methods)]

use datei_store_build::ir::dt_tables::{self, DtCellDef, DtRowDef, DtTableDef};
use datei_store_build::ir::types::SlotKind;
use datei_store_build::ir::view_config::{self, ViewConfigKey};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{page_setup, IrDb};
use rusqlite::Connection;
use tempfile::TempDir;

use crate::support::render::RenderExt;

const RULES: &str = r#"[{"after":"tei-w"}]"#;

#[test]
fn a_table_link_node_part_keeps_the_text_as_stored() {
    let xml = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><l xml:id="v1"><w>Zur</w><w>Warnung.</w></l></body></text></TEI>"#;
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("d.xml").unwrap(),
            "d.xml",
            ViewFileKind::Tei,
        )
        .expect("register");
    db.load_source_file(sf, xml, &datei_store_build::odd::conflict::ConflictMap::default())
        .expect("load");
    let view = db.ensure_view("v").expect("view");
    db.bind_view_file(view, sf, ViewFileKind::Tei, 0).expect("bind");
    db.rebuild_route_map(view).expect("route");
    db.materialise_layer_b_identity(view).expect("layer b");
    db.with_lifecycle_tx(|tx| {
        view_config::set::<String>(
            tx,
            view,
            &ViewConfigKey::WhitespaceRules,
            &RULES.to_string(),
        )?;
        page_setup::seed_default(tx.conn(), view)?;
        let item = page_setup::list_grid_items(tx.conn(), view)?[0].id;
        let table = dt_tables::create_table(tx.conn(), view, "painted")?;
        let slot = page_setup::create_slot(
            tx.conn(),
            view,
            "main",
            SlotKind::Table,
            page_setup::SlotFlags::default(),
            "text",
            None,
        )?;
        page_setup::bind_item_to_slot(tx.conn(), item, Some(slot))?;
        page_setup::set_slot_kind(tx.conn(), slot, SlotKind::Table, Some(table))?;
        dt_tables::save_definition(
            tx.conn(),
            table,
            &DtTableDef {
                name: "painted".into(),
                containment_path: None,
                file_ids_json: datei_store_build::ir::dt_file_selection::DtFileSelection::All.to_json(),
                restrict_to_current_chunk: false,
                condition: "true".into(),
                style_json: None,
                rows: vec![DtRowDef {
                    name: "verse".into(),
                    picker_element: "l".into(),
                    filter_json: None,
                    condition: "true".into(),
                    style_json: None,
                    level: None,
                    cells: vec![DtCellDef {
                        condition: "true".into(),
                        value_json: Some(
                            r#"[{"type":"link","href":[{"type":"text","value":"https://x.org/?q="},{"type":"node"}],"text":[{"type":"text","value":"go"}]}]"#
                                .into(),
                        ),
                        style_json: None,
                    }],
                }],
            },
        )
    })
    .expect("configure");
    let html = db.render_html_for_chunk(view, 0).expect("render");
    assert!(html.contains(r#"<a href="https://x.org/?q=ZurWarnung.">go</a>"#), "{html}");
}

#[test]
fn over_mixed_content_the_label_event_stream_equals_the_rendered_one() {
    let xml = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0" xmlns:x="urn:x">
<text><body><div xml:id="d1" type="a" n="1"><p>Lead <hi rend="b">bold <w type="p">in</w></hi> mid<lb/>tail <x:ext k="v">ns</x:ext> end<seg><w>a</w>
<w>b</w></seg><ab xml:space="preserve"><w>c</w> </ab></p></div></body></text></TEI>"#;
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("p.xml").unwrap(),
            "p.xml",
            ViewFileKind::Tei,
        )
        .expect("register");
    db.load_source_file(sf, xml, &datei_store_build::odd::conflict::ConflictMap::default())
        .expect("load");
    let conn = Connection::open(dir.path().join(".tei-ir.sqlite")).unwrap();
    let ids: Vec<i64> = {
        let mut stmt = conn
            .prepare(
                "SELECT id FROM nodes WHERE element_name IN ('div','p','hi','lb','ext','seg','ab') ORDER BY doc_order",
            )
            .unwrap();
        stmt.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
    };
    assert!(ids.len() >= 4);
    for id in ids {
        let node = datei_store_build::ir::NodeId(id);
        assert_eq!(
            datei_store_build::ir::query::subtree_events(&conn, node).unwrap().0,
            datei_web::viewer::render::render_subtree(&conn, node).unwrap(),
            "node {id}"
        );
    }
}
