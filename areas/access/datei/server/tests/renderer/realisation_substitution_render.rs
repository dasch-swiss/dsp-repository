//! A view's `view.realisation` substitution reaches the HTML of every printer (text slot, table
//! slot, file-driven cell, prepared navigation) at the level the request's toggles select.

#![allow(clippy::disallowed_methods)]

use std::collections::HashSet;

use datei_store_build::config::{AttrMode, LabelGenerator, LabelPart, Target};
use datei_store_build::ir::dt_tables::{self, DtCellDef, DtRowDef, DtTableDef};
use datei_store_build::ir::types::{DtTableId, SlotKind};
use datei_store_build::ir::view_config::{self, DisplayUnitKind, ViewConfigKey};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::view_spec::ValueVariant;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{page_setup, IrDb, IrError, ViewId};
use datei_store_build::processing::selector_match::parse as parse_selector;
use datei_store_build::viewer::nav_prepare;
use datei_web::viewer::carried_query::CarriedQuery;
use datei_web::viewer::dt_printer::{render_table_cell_prepared, DtRenderCtx};
use datei_web::viewer::{HighlightSpec, RequestParams};
use tempfile::TempDir;

use crate::support;
use crate::support::render::RenderExt;

const SPELLING: &str = r#"{"name":"spelling","places":[{"element":"w","attribute":"norm"}],"level":"norm"}"#;
const SUBSTITUTE_NORM: &str = r#"{"spelling":{"level":"norm","substitute":true}}"#;
const SUBSTITUTE_TEXT: &str = r#"{"spelling":{"level":"text","substitute":true}}"#;
const SUBSTITUTE_ALL: &str = r#"{"spelling":{"level":"all","substitute":true}}"#;
const NORM_TOGGLE: &str = r#"[{"name":"norm","label":"Normalised","options":[
    {"name":"on","label":"on","levels":{"spelling":"norm"}}]}]"#;
const WORD: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><p xml:id="p1"><w norm="Naturwissenschaften">Naturwissen</w><lb/><w norm="">schaften</w><w>,</w></p></body></text></TEI>"#;

fn set(db: &mut IrDb, view: ViewId, key: ViewConfigKey, value: &str) {
    db.with_lifecycle_tx(|tx| view_config::set::<String>(tx, view, &key, &value.to_string()))
        .expect("set");
}

fn declare(db: &mut IrDb, view: ViewId, view_setting: &str, toggles: Option<&str>) {
    let realisations = support::realisations(&[SPELLING]);
    db.with_lifecycle_tx(|tx| IrDb::set_realisations_in_conn(tx.conn(), &realisations))
        .expect("declare");
    set(db, view, ViewConfigKey::ViewRealisation, view_setting);
    if let Some(toggles) = toggles {
        set(db, view, ViewConfigKey::ViewToggles, toggles);
    }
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

fn params(pairs: &[(&str, &str)]) -> RequestParams {
    RequestParams::from_query_map(&pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect())
}

fn render(db: &IrDb, view: ViewId, request: &RequestParams) -> String {
    db.render_html_for_chunk_with_variants(view, 0, &[], &HighlightSpec::default(), request)
        .expect("render")
}

fn table_def() -> DtTableDef {
    DtTableDef {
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
    }
}

/// Bind a table painting every paragraph to the view's main slot.
fn table_slot(db: &mut IrDb, view: ViewId) -> DtTableId {
    db.with_lifecycle_tx(|tx| {
        let conn = tx.conn();
        let table = dt_tables::create_table(conn, view, "painted")?;
        let slot = page_setup::list_slots(conn, view)?[0].id;
        page_setup::set_slot_kind(conn, slot, SlotKind::Table, Some(table))?;
        dt_tables::save_definition(conn, table, &table_def())?;
        Ok::<_, IrError>(table)
    })
    .expect("table")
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

fn driven_view(xml: &str) -> (TempDir, IrDb, ViewId) {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    let view = db.ensure_view("driven").expect("view");
    set(
        &mut db,
        view,
        ViewConfigKey::ViewDisplayUnitKind,
        DisplayUnitKind::FileDriven.as_sql(),
    );
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("a.xml").unwrap(),
            "a.xml",
            ViewFileKind::Tei,
        )
        .expect("register");
    db.load_source_file(sf, xml, &datei_store_build::odd::conflict::ConflictMap::default())
        .expect("load");
    db.bind_view_file(view, sf, ViewFileKind::Tei, 0).expect("bind");
    db.with_lifecycle_tx(|tx| datei_store_build::ir::driving_file::load(tx.conn(), view, "d.xml", DRIVING))
        .expect("driving");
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
    .expect("slot");
    (dir, db, view)
}

/// Assert `html` shows the normalised word, stamped with what it replaced.
fn assert_substituted(html: &str) {
    assert!(html.contains(">Naturwissenschaften</tei-w>"), "{html}");
    assert!(html.contains(r#"data-datei-form-text="Naturwissen""#), "{html}");
    assert!(html.contains(r#"data-datei-realisation="spelling""#), "{html}");
    assert!(html.contains(r#"data-datei-level="norm""#), "{html}");
    assert!(!html.contains(">Naturwissen</tei-w>"), "{html}");
}

fn assert_source(html: &str) {
    assert!(html.contains(">Naturwissen</tei-w>"), "{html}");
    assert!(!html.contains("data-datei-form-text"), "{html}");
    assert!(!html.contains("data-datei-realisation"), "{html}");
}

#[test]
fn test_text_slot_view_substituting_norm_renders_the_norm_text() {
    let (_dir, mut db, view) = text_view(WORD);
    declare(&mut db, view, SUBSTITUTE_NORM, None);
    assert_substituted(&render(&db, view, &RequestParams::default()));
}

#[test]
fn test_table_slot_view_substituting_norm_renders_the_norm_text() {
    let (_dir, mut db, view) = text_view(WORD);
    table_slot(&mut db, view);
    declare(&mut db, view, SUBSTITUTE_NORM, None);
    assert_substituted(&render(&db, view, &RequestParams::default()));
}

#[test]
fn test_file_driven_cell_view_substituting_norm_renders_the_norm_text() {
    let (_dir, mut db, view) = driven_view(WORD);
    declare(&mut db, view, SUBSTITUTE_NORM, None);
    assert_substituted(&render(&db, view, &RequestParams::default()));
}

#[test]
fn test_text_slot_view_without_the_opt_in_renders_the_source() {
    let (_dir, mut db, view) = text_view(WORD);
    declare(&mut db, view, r#"{"spelling":{"level":"norm"}}"#, None);
    assert_source(&render(&db, view, &RequestParams::default()));
}

#[test]
fn test_text_slot_word_without_norm_at_level_norm_renders_as_today() {
    let (_dir, mut db, view) = text_view(
        r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body><p xml:id="p1"><w>plain</w></p></body></text></TEI>"#,
    );
    declare(&mut db, view, SUBSTITUTE_NORM, None);
    let html = render(&db, view, &RequestParams::default());
    assert!(html.contains(">plain</tei-w>"), "{html}");
    assert!(!html.contains("data-datei-form-text"), "{html}");
}

#[test]
fn test_text_slot_note_and_milestone_inside_a_substituted_word_survive() {
    let (_dir, mut db, view) = text_view(
        r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body><p xml:id="p1"><w norm="Norm">no<pb n="7"/>rm<note xml:id="n1">NoteBody</note></w></p></body></text></TEI>"#,
    );
    declare(&mut db, view, SUBSTITUTE_NORM, None);
    let html = render(&db, view, &RequestParams::default());
    assert!(html.contains("Norm"), "{html}");
    assert!(html.contains(r#"data-datei-form-text="norm""#), "{html}");
    assert!(html.contains("<tei-pb"), "{html}");
    assert!(html.contains("<tei-note"), "{html}");
    assert!(html.contains("NoteBody"), "{html}");
}

#[test]
fn test_text_slot_label_insert_on_a_substituted_word_survives() {
    let (_dir, mut db, view) = text_view(
        r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body><p xml:id="p1"><w norm="Norm" n="L1">orig</w></p></body></text></TEI>"#,
    );
    declare(&mut db, view, SUBSTITUTE_NORM, None);
    let generator = LabelGenerator {
        parts: vec![LabelPart::AttributeRef {
            target: Target::InScope,
            attribute: "n".to_string(),
            mode: AttrMode::Value,
            regex: None,
        }],
        ..Default::default()
    };
    let variants = vec![ValueVariant {
        selector: parse_selector("tei-w[data-n]").unwrap(),
        label_generator: generator,
        order_idx: 0,
    }];
    let html = db
        .render_html_for_chunk_with_variants(view, 0, &variants, &HighlightSpec::default(), &RequestParams::default())
        .expect("render");
    assert!(html.contains(r#"<datei-label class="datei-label">L1</datei-label>"#), "{html}");
    assert!(html.contains("Norm"), "{html}");
    assert!(!html.contains(">orig<"), "{html}");
}

#[test]
fn test_text_slot_empty_norm_empties_the_word_and_empty_word_takes_the_form() {
    let (_dir, mut db, view) = text_view(
        r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body><p xml:id="p1"><w norm="">gone</w><w norm="given"/></p></body></text></TEI>"#,
    );
    declare(&mut db, view, SUBSTITUTE_NORM, None);
    let html = render(&db, view, &RequestParams::default());
    assert!(!html.contains(">gone<"), "{html}");
    assert!(html.contains(r#"data-datei-form-text="gone""#), "{html}");
    assert!(html.contains(">given</tei-w>"), "{html}");
}

#[test]
fn test_text_slot_level_text_with_substitution_leaves_the_word_unchanged() {
    let (_dir, mut db, view) = text_view(WORD);
    declare(&mut db, view, SUBSTITUTE_TEXT, None);
    assert_source(&render(&db, view, &RequestParams::default()));
}

#[test]
fn test_text_slot_whitespace_of_the_replaced_text_survives_in_the_form_text() {
    let (_dir, mut db, view) = text_view(
        r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body><p xml:id="p1" xml:space="preserve"><w norm="N">  a<hi> b </hi>c  </w></p></body></text></TEI>"#,
    );
    declare(&mut db, view, SUBSTITUTE_NORM, None);
    let html = render(&db, view, &RequestParams::default());
    assert!(html.contains(r#"data-datei-form-text=" a b c ""#), "{html}");
}

#[test]
fn test_toggle_binding_spelling_to_norm_substitutes_only_when_active() {
    let (_dir, mut db, view) = text_view(WORD);
    table_slot(&mut db, view);
    declare(&mut db, view, SUBSTITUTE_ALL, Some(NORM_TOGGLE));
    assert_substituted(&render(&db, view, &params(&[("datei-norm", "on")])));
    assert_source(&render(&db, view, &RequestParams::default()));

    let (_dir, mut db, view) = text_view(WORD);
    declare(&mut db, view, SUBSTITUTE_ALL, Some(NORM_TOGGLE));
    assert_substituted(&render(&db, view, &params(&[("datei-norm", "on")])));
    assert_source(&render(&db, view, &RequestParams::default()));

    let (_dir, mut db, view) = driven_view(WORD);
    declare(&mut db, view, SUBSTITUTE_ALL, Some(NORM_TOGGLE));
    assert_substituted(&render(&db, view, &params(&[("datei-norm", "on")])));
    assert_source(&render(&db, view, &RequestParams::default()));
}

fn published_table_view(setting: &str, toggles: Option<&str>) -> (TempDir, IrDb, ViewId, DtTableId) {
    let (dir, mut db, view) = text_view(WORD);
    let table = table_slot(&mut db, view);
    db.with_lifecycle_tx(|tx| view_config::set::<bool>(tx, view, &ViewConfigKey::ViewPublished, &true))
        .expect("publish");
    declare(&mut db, view, setting, toggles);
    (dir, db, view, table)
}

#[test]
fn test_prepared_navigation_table_with_a_substituted_cell_follows_the_toggle() {
    let (dir, mut db, view, table) = published_table_view(SUBSTITUTE_ALL, Some(NORM_TOGGLE));
    let report = nav_prepare::prepare(&mut db).expect("prepare");
    assert_eq!(report.live, vec!["painted".to_string()], "{report:?}");

    let conn = rusqlite::Connection::open(dir.path().join(".tei-ir.sqlite")).unwrap();
    let handle = datei_web::ReadHandle::new(&conn);
    let chunk = db.list_route_map_ordered(view).unwrap()[0].root_node_id;
    let cell = |query: &[(&str, &str)]| {
        let query: std::collections::HashMap<String, String> =
            query.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let carried = CarriedQuery::for_view(&handle, view, &query).expect("carried");
        let mut ids = HashSet::new();
        let mut ctx = DtRenderCtx {
            view_id: view,
            chunk_root: Some(chunk),
            params: RequestParams::from_query_map(&query),
            realisation: carried.realisation(),
            emitted_ids: &mut ids,
            marks: None,
            links: None,
            references: None,
            position: 0,
            carried_suffix: "",
        };
        render_table_cell_prepared(&handle, table, &mut ctx).expect("cell")
    };
    assert_substituted(&cell(&[("datei-norm", "on")]));
    assert_source(&cell(&[]));
}

#[test]
fn test_prepared_navigation_view_with_a_reachable_non_text_level_keeps_its_tables_live() {
    for (setting, toggles) in [(SUBSTITUTE_NORM, None), (SUBSTITUTE_TEXT, Some(NORM_TOGGLE))] {
        let (_dir, mut db, _view, _table) = published_table_view(setting, toggles);
        let report = nav_prepare::prepare(&mut db).expect("prepare");
        assert_eq!(report.live, vec!["painted".to_string()], "{setting}: {report:?}");
    }
}

#[test]
fn test_prepared_navigation_view_with_a_level_and_no_substitution_paints_its_tables_live() {
    let (_dir, mut db, _view, _table) = published_table_view(r#"{"spelling":{"level":"norm"}}"#, None);
    let report = nav_prepare::prepare(&mut db).expect("prepare");
    assert_eq!(report.live, vec!["painted".to_string()], "{report:?}");
}

#[test]
fn test_prepared_navigation_view_whose_only_level_is_text_keeps_its_tables_prepared() {
    let (_dir, mut db, _view, _table) = published_table_view(SUBSTITUTE_TEXT, None);
    let report = nav_prepare::prepare(&mut db).expect("prepare");
    assert!(report.live.is_empty(), "{report:?}");
}

#[test]
fn test_malformed_stored_realisations_are_an_error_at_render_and_search_reads() {
    let (_dir, mut db, view) = text_view(WORD);
    db.with_lifecycle_tx(|tx| {
        tx.conn().execute(
            "INSERT INTO project_meta(key, value) VALUES('realisations_json', 'not json') \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [],
        )?;
        Ok(())
    })
    .expect("store");
    let rendered =
        db.render_html_for_chunk_with_variants(view, 0, &[], &HighlightSpec::default(), &RequestParams::default());
    assert!(
        matches!(rendered, Err(datei_store_build::ir::IrError::InvalidConfig(_))),
        "{rendered:?}"
    );
    let read = db.with_lifecycle_tx(|tx| IrDb::get_search_realisations_in_conn(tx.conn()));
    assert!(
        matches!(read, Err(datei_store_build::ir::IrError::InvalidConfig(_))),
        "{read:?}"
    );
}

#[test]
fn test_prepared_navigation_changed_declaration_puts_the_preparation_out_of_date() {
    let (_dir, mut db, view) = text_view(WORD);
    table_slot(&mut db, view);
    db.with_lifecycle_tx(|tx| view_config::set::<bool>(tx, view, &ViewConfigKey::ViewPublished, &true))
        .expect("publish");
    nav_prepare::prepare(&mut db).expect("prepare");
    let status = |db: &IrDb| datei_store_build::ir::nav_prepared::status(db.conn()).expect("status");
    assert!(matches!(
        status(&db),
        datei_store_build::ir::nav_prepared::NavStatus::Current { .. }
    ));
    let realisations = support::realisations(&[SPELLING]);
    db.with_lifecycle_tx(|tx| IrDb::set_realisations_in_conn(tx.conn(), &realisations))
        .expect("declare");
    assert!(matches!(
        status(&db),
        datei_store_build::ir::nav_prepared::NavStatus::OutOfDate { .. }
    ));
}
