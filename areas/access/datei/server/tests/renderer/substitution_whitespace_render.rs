//! A view's substitution reaches the HTML of every printer (text slot,
//! table slot, file-driven cell), before the whitespace rules, and leaves
//! chunk labels on the source text.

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

const SPELLING: &str = r#"{"name":"spelling","places":[{"element":"w","attribute":"norm"}]}"#;
const SUBSTITUTE_NORM: &str = r#"{"spelling":{"level":"norm","substitute":true}}"#;
/// Keller-shaped: a word is followed by a space unless a punctuation word,
/// a pointer or a variant anchor comes next.
const WHITESPACE_RULES: &str = r#"[{"after":"tei-w","unless_next":[{"selector":"tei-w","text":"^[.,;:!?]+$"},{"selector":"tei-ptr"},{"selector":"tei-anchor[data-type=\"variant\"]"}],"look_past":["lb","anchor"]}]"#;
/// A word split by a line break and an anchor; the continuation is
/// normalised to nothing.
const SPLIT_WORD: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><p xml:id="p1"><w norm="Naturwissenschaften">Naturwissen</w><lb/><anchor/><w norm="">schaften</w><w>,</w></p></body></text></TEI>"#;

fn set(db: &mut IrDb, view: ViewId, key: ViewConfigKey, value: &str) {
    db.with_lifecycle_tx(|tx| view_config::set::<String>(tx, view, &key, &value.to_string()))
        .expect("set");
}

fn configure(db: &mut IrDb, view: ViewId, substituting: bool) {
    set(db, view, ViewConfigKey::WhitespaceRules, WHITESPACE_RULES);
    if substituting {
        let realisations = support::realisations(&[SPELLING]);
        db.with_lifecycle_tx(|tx| IrDb::set_realisations_in_conn(tx.conn(), &realisations))
            .expect("declare");
        set(db, view, ViewConfigKey::ViewRealisation, SUBSTITUTE_NORM);
    }
}

/// The text of the paragraph in `html` with every tag removed; a driven
/// window's column heading precedes it.
fn plain_text(html: &str) -> String {
    let mut out = String::new();
    let html = &html[html.find("<tei-p").expect("paragraph")..];
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out
}

fn text_view(xml: &str) -> (TempDir, IrDb, ViewId) {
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
    db.with_lifecycle_tx(|tx| support::seed_default_with_main_text_slot(tx.conn(), view))
        .expect("page setup");
    (dir, db, view)
}

/// Assert `html` shows the normalised word with the comma attached.
fn assert_substituted(html: &str) {
    assert!(html.contains(">Naturwissenschaften</tei-w>"), "{html}");
    assert!(html.contains("<tei-w"), "{html}");
    assert_eq!(plain_text(html).trim(), "Naturwissenschaften,", "{html}");
}

/// Assert `html` shows the source words, spaced by the whitespace rules.
fn assert_source(html: &str) {
    assert!(html.contains(">Naturwissen</tei-w>"), "{html}");
    assert!(html.contains(">schaften</tei-w>"), "{html}");
    assert_eq!(plain_text(html).trim(), "Naturwissen schaften,", "{html}");
}

#[test]
fn a_text_slot_renders_the_attribute_value() {
    let (_dir, mut db, view) = text_view(SPLIT_WORD);
    configure(&mut db, view, true);
    assert_substituted(&db.render_html_for_chunk(view, 0).expect("render"));
}

#[test]
fn a_view_without_the_opt_in_renders_the_source() {
    let (_dir, mut db, view) = text_view(SPLIT_WORD);
    configure(&mut db, view, false);
    assert_source(&db.render_html_for_chunk(view, 0).expect("render"));
}

#[test]
fn a_table_slot_renders_the_attribute_value() {
    let (_dir, mut db, view) = text_view(SPLIT_WORD);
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
    configure(&mut db, view, false);
    assert_source(&db.render_html_for_chunk(view, 0).expect("render"));
    configure(&mut db, view, true);
    assert_substituted(&db.render_html_for_chunk(view, 0).expect("render"));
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
fn a_file_driven_cell_renders_the_attribute_value() {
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
    db.load_source_file(sf, SPLIT_WORD, &datei_store_build::odd::conflict::ConflictMap::default())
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
    configure(&mut db, view, false);
    assert_source(&db.render_html_for_chunk(view, 0).expect("render"));
    configure(&mut db, view, true);
    assert_substituted(&db.render_html_for_chunk(view, 0).expect("render"));
}

#[test]
fn a_converted_format_14_document_applies_and_renders_the_substituted_form() {
    use datei_store_build::ir::config_doc::{self, ConfigDoc, ConfigEntryDoc, CONFIG_FORMAT_VERSION};
    use datei_store_build::ir::convert_config::{convert_config, Conversion};
    use datei_store_build::ir::schema::SCHEMA_VERSION;

    let (_dir, mut db, view) = text_view(SPLIT_WORD);
    configure(&mut db, view, false);
    let mut doc = db
        .with_lifecycle_tx(|tx| config_doc::export_config(tx.conn(), "demo"))
        .expect("export");
    doc.views[0].config.push(ConfigEntryDoc {
        key: "text.from_attribute".into(),
        value: r#"[{"element":"w","attribute":"norm"}]"#.into(),
    });
    let old = toml::to_string(&doc)
        .expect("serialise")
        .replace(
            &format!("config_format_version = {CONFIG_FORMAT_VERSION}"),
            "config_format_version = 14",
        )
        .replace(&format!("schema_version = {SCHEMA_VERSION}"), "schema_version = 70");
    let Conversion::Rewritten { text, .. } = convert_config(&old, None).expect("convert") else {
        panic!("expected a rewrite");
    };
    let converted: ConfigDoc = ConfigDoc::parse(&text).expect("parse");
    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, "demo", &converted))
        .expect("apply");
    db.rebuild_route_map(view).expect("route");
    db.materialise_layer_b_identity(view).expect("layer b");
    assert_substituted(&db.render_html_for_chunk(view, 0).expect("render"));
}
