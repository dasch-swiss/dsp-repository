//! The forms a realisation does not display stay in the HTML at every printer, and the spacing
//! around them follows the selected level.

#![allow(clippy::disallowed_methods)]

use datei_store_build::ir::dt_tables::{self, DtCellDef, DtRowDef, DtTableDef};
use datei_store_build::ir::types::SlotKind;
use datei_store_build::ir::view_config::{self, ViewConfigKey};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{page_setup, IrDb, IrError, ViewId};
use datei_web::viewer::{HighlightSpec, RequestParams};
use tempfile::TempDir;

use crate::support;
use crate::support::render::RenderExt;

const VARIANTS: &str = r#"{"name":"variants","places":[{"element":"app","forms":["lem","rdg"]}]}"#;
const DELETIONS: &str = r#"{"name":"deletions","places":[{"element":"del","optional":true}]}"#;
const CORRECTIONS: &str = r#"{"name":"corrections","places":[{"element":"choice","forms":["sic","corr"]}]}"#;
const SPELLING: &str = r#"{"name":"spelling","places":[{"element":"w","attribute":"norm"}]}"#;
const CORRECTIONS_TOGGLE: &str = r#"[{"name":"fix","label":"Fix","default":"corr","options":[
    {"name":"sic","label":"sic","levels":{"corrections":"sic"}},
    {"name":"corr","label":"corr","levels":{"corrections":"corr"}}]}]"#;

fn tei(body: &str) -> String {
    format!(r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body><p xml:id="p1">{body}</p></body></text></TEI>"#)
}

fn set(db: &mut IrDb, view: ViewId, key: ViewConfigKey, value: &str) {
    db.with_lifecycle_tx(|tx| view_config::set::<String>(tx, view, &key, &value.to_string()))
        .expect("set");
}

/// A one-file text view over `xml` declaring `realisations`, the view's levels `setting`, and
/// `toggles`.
fn text_view(xml: &str, realisations: &[&str], setting: &str, toggles: Option<&str>) -> (TempDir, IrDb, ViewId) {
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
    let declared = support::realisations(realisations);
    db.with_lifecycle_tx(|tx| IrDb::set_realisations_in_conn(tx.conn(), &declared))
        .expect("declare");
    set(&mut db, view, ViewConfigKey::ViewRealisation, setting);
    if let Some(toggles) = toggles {
        set(&mut db, view, ViewConfigKey::ViewToggles, toggles);
    }
    (dir, db, view)
}

fn params(pairs: &[(&str, &str)]) -> RequestParams {
    RequestParams::from_query_map(&pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect())
}

fn render(db: &IrDb, view: ViewId, request: &RequestParams) -> String {
    db.render_html_for_chunk_with_variants(view, 0, &[], &HighlightSpec::default(), request)
        .expect("render")
}

/// The paragraph's text outside the elements `hidden` names, tags dropped.
fn visible(html: &str, hidden: &[&str]) -> String {
    let start = html.find("<tei-p").expect("paragraph");
    let mut rest = html[start..].to_string();
    for name in hidden {
        let open = format!("<tei-{name}");
        let close = format!("</tei-{name}>");
        while let Some(from) = rest.find(&open) {
            let to = rest[from..].find(&close).expect("closed") + from + close.len();
            rest.replace_range(from..to, "");
        }
    }
    let end = rest.find("</tei-p>").expect("paragraph end");
    let mut text = String::new();
    let mut in_tag = false;
    for c in rest[..end].chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => text.push(c),
            _ => {}
        }
    }
    text
}

#[test]
fn test_text_slot_pair_at_lem_closes_the_gap_before_the_comma_and_keeps_rdg_in_the_html() {
    let (_dir, db, view) = text_view(
        &tei("<w>X</w> <app><lem/><rdg>Y</rdg></app><pc>,</pc>"),
        &[VARIANTS],
        r#"{"variants":{"level":"lem"}}"#,
        None,
    );
    let html = render(&db, view, &RequestParams::default());
    assert_eq!(visible(&html, &["rdg"]), "X,", "{html}");
    assert!(html.contains("<tei-rdg"), "{html}");
    assert!(html.contains(">Y</tei-rdg>"), "{html}");
}

#[test]
fn test_text_slot_pair_without_a_level_reads_as_the_source() {
    let (_dir, db, view) = text_view(
        &tei("<w>X</w> <app><lem/><rdg>Y</rdg></app><pc>,</pc>"),
        &[VARIANTS],
        r#"{"variants":{"level":"all"}}"#,
        None,
    );
    let html = render(&db, view, &RequestParams::default());
    assert_eq!(visible(&html, &[]), "X Y,", "{html}");
}

#[test]
fn test_one_unit_optional_element_spaces_once_at_none_and_as_today_at_del() {
    let xml = tei("<w>X</w> <del>doch</del> <w>Y</w>");
    let (_dir, db, view) = text_view(&xml, &[DELETIONS], r#"{"deletions":{"level":"none"}}"#, None);
    let html = render(&db, view, &RequestParams::default());
    assert_eq!(visible(&html, &["del"]), "X Y", "{html}");
    assert!(html.contains(">doch</tei-del>"), "{html}");

    let (_dir, db, view) = text_view(&xml, &[DELETIONS], r#"{"deletions":{"level":"del"}}"#, None);
    let html = render(&db, view, &RequestParams::default());
    assert_eq!(visible(&html, &[]), "X doch Y", "{html}");
}

#[test]
fn test_one_stored_unit_follows_the_level_each_request_selects() {
    let (_dir, db, view) = text_view(
        &tei("<w>X</w> <del>doch</del> <w>Y</w>"),
        &[DELETIONS],
        r#"{"deletions":{"level":"all"}}"#,
        Some(
            r#"[{"name":"del","label":"Deleted","default":"shown","options":[
            {"name":"none","label":"none","levels":{"deletions":"none"}},
            {"name":"shown","label":"shown","levels":{"deletions":"del"}}]}]"#,
        ),
    );
    let none = render(&db, view, &params(&[("datei-del", "none")]));
    assert_eq!(visible(&none, &["del"]), "X Y", "{none}");
    let shown = render(&db, view, &params(&[("datei-del", "shown")]));
    assert_eq!(visible(&shown, &[]), "X doch Y", "{shown}");
    assert!(none.contains("<tei-del") && shown.contains("<tei-del"));
}

#[test]
fn test_toggle_switching_sic_and_corr_spaces_correctly_in_both_states() {
    let (_dir, db, view) = text_view(
        &tei("<w>A</w> <choice><sic>teh</sic><corr>the</corr></choice> <w>end</w> <choice><sic>x</sic><corr/></choice><pc>.</pc>"),
        &[CORRECTIONS],
        r#"{"corrections":{"level":"all"}}"#,
        Some(CORRECTIONS_TOGGLE),
    );
    let sic = render(&db, view, &params(&[("datei-fix", "sic")]));
    assert_eq!(visible(&sic, &["corr"]), "A teh end x.", "{sic}");
    let corr = render(&db, view, &params(&[("datei-fix", "corr")]));
    assert_eq!(visible(&corr, &["sic"]), "A the end.", "{corr}");
    assert!(corr.contains(">teh</tei-sic>") && sic.contains(">the</tei-corr>"));
}

#[test]
fn test_realisation_nested_in_a_form_not_displayed_takes_no_part_in_spacing() {
    let xml = tei("<w>X</w> <app><lem>L</lem><rdg><w>a</w> <del>b</del> <w>c</w></rdg></app> <w>Z</w>");
    let at = |deletions: &str| {
        let setting = format!(r#"{{"variants":{{"level":"lem"}},"deletions":{{"level":"{deletions}"}}}}"#);
        let (_dir, db, view) = text_view(&xml, &[VARIANTS, DELETIONS], &setting, None);
        let html = render(&db, view, &RequestParams::default());
        visible(&html, &["rdg"])
    };
    assert_eq!(at("none"), "X L Z");
    assert_eq!(at("del"), "X L Z");
}

#[test]
fn test_hyphenated_continuation_with_an_empty_norm_keeps_its_spacing_under_substitution() {
    let (_dir, db, view) = text_view(
        &tei(
            r#"<w norm="Naturwissenschaften">Naturwissen</w><lb break="no"/><w norm="">schaften</w><w>,</w> <w>and</w> <del>x</del> <w>more</w>"#,
        ),
        &[SPELLING, DELETIONS],
        r#"{"spelling":{"level":"norm","substitute":true},"deletions":{"level":"none"}}"#,
        None,
    );
    let html = render(&db, view, &RequestParams::default());
    assert_eq!(visible(&html, &["del"]), "Naturwissenschaften, and more", "{html}");
}

#[test]
fn test_text_slot_del_at_none_stays_in_the_html() {
    let (_dir, db, view) = text_view(
        &tei("<w>X</w> <del>doch</del> <w>Y</w>"),
        &[DELETIONS],
        r#"{"deletions":{"level":"none"}}"#,
        None,
    );
    let html = render(&db, view, &RequestParams::default());
    assert!(html.contains(">doch</tei-del>"), "{html}");
}

fn spaced_table_def() -> DtTableDef {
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

#[test]
fn test_table_cell_follows_the_spacing_of_unit_text() {
    let (_dir, mut db, view) = text_view(
        &tei("<w>X</w> <app><lem/><rdg>Y</rdg></app><pc>,</pc>"),
        &[VARIANTS],
        r#"{"variants":{"level":"lem"}}"#,
        None,
    );
    db.with_lifecycle_tx(|tx| {
        let conn = tx.conn();
        let table = dt_tables::create_table(conn, view, "painted")?;
        let slot = page_setup::list_slots(conn, view)?[0].id;
        page_setup::set_slot_kind(conn, slot, SlotKind::Table, Some(table))?;
        dt_tables::save_definition(conn, table, &spaced_table_def())?;
        Ok::<_, IrError>(())
    })
    .expect("table");
    let html = render(&db, view, &RequestParams::default());
    assert_eq!(visible(&html, &["rdg"]), "X,", "{html}");
    assert!(html.contains(">Y</tei-rdg>"), "{html}");
}

#[test]
fn test_popover_slot_follows_the_spacing_of_unit_text() {
    let (_dir, mut db, view) = text_view(
        &tei("<w>X</w> <app><lem/><rdg>Y</rdg></app><pc>,</pc>"),
        &[VARIANTS],
        r#"{"variants":{"level":"lem"}}"#,
        None,
    );
    let name = db
        .with_lifecycle_tx(|tx| Ok::<_, IrError>(page_setup::list_slots(tx.conn(), view)?[0].name.clone()))
        .expect("slot name");
    set(&mut db, view, ViewConfigKey::ViewPopoverSlots, &format!(r#"["{name}"]"#));
    let html = render(&db, view, &RequestParams::default());
    let popover = &html[html.find("<div popover").expect("popover")..];
    assert_eq!(visible(popover, &["rdg"]), "X,", "{html}");
    assert!(popover.contains(">Y</tei-rdg>"), "{html}");
}

#[test]
fn test_bare_text_space_before_an_empty_reading_closes_the_gap_before_the_comma() {
    let xml = tei("X <app><lem/><rdg>Y</rdg></app>, Z");
    let (_dir, db, view) = text_view(&xml, &[VARIANTS], r#"{"variants":{"level":"lem"}}"#, None);
    let html = render(&db, view, &RequestParams::default());
    assert_eq!(visible(&html, &["rdg"]), "X, Z", "{html}");
    assert!(html.contains(">Y</tei-rdg>"), "{html}");

    let (_dir, db, view) = text_view(&xml, &[VARIANTS], r#"{"variants":{"level":"all"}}"#, None);
    let html = render(&db, view, &RequestParams::default());
    assert_eq!(visible(&html, &[]), "X Y, Z", "{html}");
}
