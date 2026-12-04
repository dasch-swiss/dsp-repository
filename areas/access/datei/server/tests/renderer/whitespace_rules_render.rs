//! A view's `whitespace.rules` reach the HTML of every printer: the text
//! slot (chunk and grid cell), the Table printer and the file-driven grid.

#![allow(clippy::disallowed_methods)]

use datei_store_build::ir::dt_tables::{self, DtCellDef, DtRowDef, DtTableDef};
use datei_store_build::ir::types::SlotKind;
use datei_store_build::ir::view_config::{self, DisplayUnitKind, ViewConfigKey};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{page_setup, IrDb, IrError, ViewId};
use tempfile::TempDir;

use crate::support;
use crate::support::render::RenderExt;

const RULES: &str = r#"[{"after":"tei-w"}]"#;
const PLAIN: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><p xml:id="p1"><w>Mein</w><w>lieber</w><w>Freund!</w></p></body></text></TEI>"#;
const SPLIT: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><p><w>eins</w><w>zwei</w><pb n="2"/><w>drei</w><w>vier</w></p></body></text></TEI>"#;

const STAMPED: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><p><w>eins</w><w>zwei</w></p><pb n="2"/><cb xml:id="c1"/><p><w>drei</w><w>vier</w></p></body></text></TEI>"#;

fn set_rules(db: &mut IrDb, view: ViewId, rules: &str) {
    db.with_lifecycle_tx(|tx| {
        view_config::set::<String>(tx, view, &ViewConfigKey::WhitespaceRules, &rules.to_string())
    })
    .expect("rules");
}

/// One TEI file bound to one view whose single cell is a `main` text slot.
fn text_view(xml: &str) -> (TempDir, IrDb, ViewId) {
    text_view_with(xml, |_, _, _| {})
}

/// [`text_view`], with `configure` run before the chunks are derived.
fn text_view_with(
    xml: &str,
    configure: impl FnOnce(&mut IrDb, ViewId, datei_store_build::ir::SourceFileId),
) -> (TempDir, IrDb, ViewId) {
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
    configure(&mut db, view, sf);
    db.rebuild_route_map(view).expect("route");
    db.materialise_layer_b_identity(view).expect("layer b");
    db.with_lifecycle_tx(|tx| support::seed_default_with_main_text_slot(tx.conn(), view))
        .expect("page setup");
    (dir, db, view)
}

fn spaced(html: &str) -> bool {
    html.contains("</tei-w> <tei-w")
}

fn unspaced(html: &str) -> bool {
    html.contains("</tei-w><tei-w")
}

#[test]
fn a_text_slot_spaces_the_matched_elements() {
    let (_dir, mut db, view) = text_view(PLAIN);
    set_rules(&mut db, view, RULES);
    let html = db.render_html_for_chunk(view, 0).expect("render");
    assert!(spaced(&html), "{html}");
}

#[test]
fn a_view_without_rules_renders_its_elements_adjacent() {
    let (_dir, db, view) = text_view(PLAIN);
    let html = db.render_html_for_chunk(view, 0).expect("render");
    assert!(unspaced(&html), "{html}");
}

/// Every `data-ms-*="value"` attribute of the HTML, in order.
fn ms_attrs(html: &str) -> Vec<String> {
    html.split(" data-ms-")
        .skip(1)
        .map(|rest| {
            let end = rest.match_indices('"').nth(1).map_or(rest.len(), |(i, _)| i + 1);
            rest[..end].to_string()
        })
        .collect()
}

fn split_view(xml: &str) -> (TempDir, IrDb, ViewId) {
    text_view_with(xml, |db, view, sf| {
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
            view_config::set::<String>(
                tx,
                view,
                &ViewConfigKey::MilestonePropMode { kind: "cb".into() },
                &"all".to_string(),
            )?;
            view_config::set::<bool>(tx, view, &ViewConfigKey::MilestonePropCarryIn { kind: "cb".into() }, &true)
        })
        .expect("split");
    })
}

#[test]
fn the_last_element_before_a_split_is_still_spaced() {
    let (_dir, mut db, view) = split_view(SPLIT);
    set_rules(&mut db, view, RULES);
    let first = db.render_html_for_chunk(view, 0).expect("chunk 0");
    assert!(first.contains("zwei"), "{first}");
    assert!(first.contains("zwei</tei-w> "), "{first}");
}

#[test]
fn milestone_stamping_is_unchanged_by_rules() {
    let (_dir, mut db, view) = split_view(STAMPED);
    let before: Vec<Vec<String>> = (0..2)
        .map(|i| ms_attrs(&db.render_html_for_chunk(view, i).expect("render")))
        .collect();
    assert!(
        before.iter().any(|a| !a.is_empty()),
        "fixture stamps nothing: {:?}",
        db.render_html_for_chunk(view, 1)
    );
    set_rules(&mut db, view, RULES);
    let after: Vec<Vec<String>> = (0..2)
        .map(|i| ms_attrs(&db.render_html_for_chunk(view, i).expect("render")))
        .collect();
    assert_eq!(before, after);
}

#[test]
fn a_table_slot_spaces_the_painted_nodes() {
    let (_dir, mut db, view) = text_view(PLAIN);
    db.with_lifecycle_tx(|tx| {
        let conn = tx.conn();
        let table = dt_tables::create_table(conn, view, "painted")?;
        let slot = page_setup::list_slots(conn, view)?[0].id;
        page_setup::set_slot_kind(conn, slot, SlotKind::Table, Some(table))?;
        let def = DtTableDef {
            name: "painted".into(),
            containment_path: None,
            file_ids_json: datei_store_build::ir::dt_file_selection::DtFileSelection::All.to_json(),
            restrict_to_current_chunk: false,
            condition: "true".into(),
            style_json: None,
            rows: vec![DtRowDef {
                name: "para".into(),
                picker_element: "p".into(),
                filter_json: None,
                condition: "true".into(),
                style_json: None,
                level: None,
                cells: vec![DtCellDef {
                    condition: "true".into(),
                    value_json: Some(r#"[{"type":"node"}]"#.into()),
                    style_json: None,
                }],
            }],
        };
        dt_tables::save_definition(conn, table, &def)
    })
    .expect("table");
    let plain = db.render_html_for_chunk(view, 0).expect("render");
    assert!(unspaced(&plain), "{plain}");
    set_rules(&mut db, view, RULES);
    let html = db.render_html_for_chunk(view, 0).expect("render");
    assert!(spaced(&html), "{html}");
}

const DRIVING: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<TEI xmlns="http://www.tei-c.org/ns/1.0" xml:id="d">
  <teiHeader><fileDesc>
    <titleStmt><title>D</title></titleStmt>
    <sourceDesc><listWit><witness xml:id="wA"><abbr>A</abbr></witness></listWit></sourceDesc>
  </fileDesc></teiHeader>
  <standOff>
    <linkGrp type="alignment" xml:id="w1" n="One" domains="#wA">
      <link xml:id="w1.1" target="a.xml#p1"/>
    </linkGrp>
  </standOff>
</TEI>"##;

#[test]
fn a_file_driven_cell_spaces_the_painted_nodes() {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    let view = db.ensure_view("driven").expect("view");
    db.with_lifecycle_tx(|tx| {
        view_config::set::<String>(
            tx,
            view,
            &ViewConfigKey::ViewDisplayUnitKind,
            &DisplayUnitKind::FileDriven.as_sql().to_string(),
        )
    })
    .expect("kind");
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("a.xml").unwrap(),
            "a.xml",
            ViewFileKind::Tei,
        )
        .expect("register");
    db.load_source_file(sf, PLAIN, &datei_store_build::odd::conflict::ConflictMap::default())
        .expect("load");
    db.bind_view_file(view, sf, ViewFileKind::Tei, 0).expect("bind");
    db.with_lifecycle_tx(|tx| datei_store_build::ir::driving_file::load(tx.conn(), view, "d.xml", DRIVING))
        .expect("load");
    db.with_lifecycle_tx(|tx| {
        let conn = tx.conn();
        page_setup::seed_default(conn, view)?;
        let item = page_setup::list_grid_items(conn, view)?[0].id;
        let slot = page_setup::create_slot(
            conn,
            view,
            "syn",
            SlotKind::FileDriven,
            page_setup::SlotFlags::default(),
            "text",
            None,
        )?;
        page_setup::bind_item_to_slot(conn, item, Some(slot))?;
        Ok::<(), IrError>(())
    })
    .expect("bind slot");
    let plain = db.render_html_for_chunk(view, 0).expect("render");
    assert!(unspaced(&plain), "{plain}");
    set_rules(&mut db, view, RULES);
    let html = db.render_html_for_chunk(view, 0).expect("render");
    assert!(spaced(&html), "{html}");
}

const LINES: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><p><w>Mein</w>
<w>lieber</w>
<w>Freund!</w></p></body></text></TEI>"#;

#[test]
fn words_on_separate_lines_render_spaced_without_rules() {
    let (_dir, db, view) = text_view(LINES);
    let html = db.render_html_for_chunk(view, 0).expect("render");
    assert!(spaced(&html), "{html}");
}

#[test]
fn a_rule_beside_a_loaded_space_adds_none() {
    let (_dir, mut db, view) = text_view(LINES);
    set_rules(&mut db, view, RULES);
    let html = db.render_html_for_chunk(view, 0).expect("render");
    assert!(html.contains("Mein</tei-w> <tei-w"), "{html}");
    assert!(html.contains("lieber</tei-w> <tei-w"), "{html}");
}

#[test]
fn a_rules_lookahead_sees_a_loaded_space_after_an_end_tag() {
    let xml = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><p><hi><w>Mein</w></hi>
<w>Freund!</w></p></body></text></TEI>"#;
    let (_dir, mut db, view) = text_view(xml);
    set_rules(&mut db, view, RULES);
    let html = db.render_html_for_chunk(view, 0).expect("render");
    assert!(html.contains("Mein</tei-w></tei-hi> <tei-w"), "{html}");
}

#[test]
fn children_of_element_only_content_read_apart_in_labels_and_together_on_the_page() {
    let xml = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><p><msIdentifier>
<repository>Zentralbibliothek Zurich</repository>
<idno>43.813</idno>
</msIdentifier></p></body></text></TEI>"#;
    let (dir, db, view) = text_view(xml);
    let html = db.render_html_for_chunk(view, 0).expect("render");
    assert!(html.contains("</tei-repository><tei-idno"), "{html}");
    drop(db);
    let conn = rusqlite::Connection::open(dir.path().join(".tei-ir.sqlite")).unwrap();
    let id: i64 = conn
        .query_row("SELECT id FROM nodes WHERE element_name = 'msIdentifier'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(
        datei_store_build::ir::query::element_text_run(&conn, datei_store_build::ir::NodeId(id)).unwrap(),
        "Zentralbibliothek Zurich 43.813"
    );
}
