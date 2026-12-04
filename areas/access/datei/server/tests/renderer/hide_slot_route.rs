//! `hide-slot` on a render: a hideable item bound to a hidden slot is
//! left out, the grid says which slots are hidden, and unit links carry
//! the request's hidden slots.
//!
//! The preview and the presenter pass the same `RequestParams` to the
//! viewer, so the viewer is driven directly here.

#![allow(clippy::disallowed_methods)]

use std::collections::HashMap;

use datei_store_build::ir::dt_file_selection::DtFileSelection;
use datei_store_build::ir::dt_tables::{self, DtCellDef, DtRowDef, DtTableDef};
use datei_store_build::ir::page_setup::{self, InsertPosition};
use datei_store_build::ir::types::{SlotKind, SlotPickerAttribute, SlotPickerAttributeOp};
use datei_store_build::ir::view_config::{self, ViewConfigKey};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{IrDb, ViewId};
use datei_web::viewer::{render_html_for_chunk_with_variants, HighlightSpec, RequestParams};

const BIBLE: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<div type="chapter" xml:id="GEN.1"><p xml:id="one">first chapter text</p></div>
<div type="chapter" xml:id="GEN.2"><p xml:id="two">second chapter text</p></div>
</body></text></TEI>"##;

struct Fixture {
    db: IrDb,
    view: ViewId,
    one: String,
}

/// Row 0 holds `main` (text, not hideable) and `links` (a table, hideable,
/// labelled "Links", covering rows 0 and 1); row 1 holds `side` (text,
/// hideable, no label) under `main`.
fn fixture() -> Fixture {
    let mut db = IrDb::open_in_memory().expect("open");
    let view = db
        .with_lifecycle_tx(|tx| datei_store_build::ir::db::ensure_view_with_name_in_conn(tx.conn(), "v", "Chapters"))
        .expect("view");
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("b.xml").unwrap(),
            "b.xml",
            ViewFileKind::Tei,
        )
        .expect("register");
    db.load_source_file(sf, BIBLE, &datei_store_build::odd::conflict::ConflictMap::default())
        .expect("load");
    db.bind_view_file(view, sf, ViewFileKind::Tei, 0).expect("bind");
    let chapter = vec![SlotPickerAttribute {
        attr: "type".into(),
        op: SlotPickerAttributeOp::Eq,
        value: Some("chapter".into()),
    }];
    let link_cell = r#"[{"type":"link","href":[{"type":"unit_link"}],"text":[{"type":"text","value":"go"}]}]"#;
    let one = db
        .with_lifecycle_tx(|tx| {
            view_config::set::<String>(tx, view, &ViewConfigKey::ViewChunking, &"container".into())?;
            view_config::set::<String>(tx, view, &ViewConfigKey::ContainerElement, &"div".into())?;
            view_config::set::<String>(
                tx,
                view,
                &ViewConfigKey::ContainerFilterJson,
                &serde_json::to_string(&chapter).unwrap(),
            )?;
            let conn = tx.conn();
            page_setup::seed_default(conn, view)?;
            page_setup::add_row_below(conn, view, 0)?;
            page_setup::insert_item_in_row(conn, view, 0, InsertPosition::Right)?;
            page_setup::insert_item_in_row(conn, view, 1, InsertPosition::Right)?;
            let slot = |name: &str| {
                page_setup::create_slot(conn, view, name, SlotKind::Text, page_setup::SlotFlags::default(), "p", None)
            };
            // Items in grid order: main, links (row 0); side, spare (row 1).
            let items = page_setup::list_grid_items(conn, view)?;
            let main = slot("main")?;
            page_setup::bind_item_to_slot(conn, items[0].id, Some(main))?;
            let side = slot("side")?;
            page_setup::bind_item_to_slot(conn, items[2].id, Some(side))?;
            page_setup::set_item_hideable(conn, view, items[2].id, true, "")?;

            let table = dt_tables::create_table(conn, view, "links")?;
            dt_tables::save_definition(
                conn,
                table,
                &DtTableDef {
                    name: "links".into(),
                    containment_path: None,
                    file_ids_json: DtFileSelection::All.to_json(),
                    restrict_to_current_chunk: false,
                    condition: "true".into(),
                    style_json: None,
                    rows: vec![DtRowDef {
                        name: "p".into(),
                        picker_element: "p".into(),
                        filter_json: None,
                        condition: "true".into(),
                        style_json: None,
                        level: None,
                        cells: vec![DtCellDef {
                            condition: "true".into(),
                            value_json: Some(link_cell.into()),
                            style_json: None,
                        }],
                    }],
                },
            )?;
            let links = page_setup::create_slot(
                conn,
                view,
                "links",
                SlotKind::Table,
                page_setup::SlotFlags::default(),
                "",
                None,
            )?;
            page_setup::set_slot_kind(conn, links, SlotKind::Table, Some(table))?;
            page_setup::bind_item_to_slot(conn, items[1].id, Some(links))?;
            page_setup::set_item_hideable(conn, view, items[1].id, true, "Links")?;
            // The spare item below `links` is empty, so `links` can cover it.
            page_setup::set_row_span(conn, view, items[1].id, 2)?;
            let one: String = conn.query_row("SELECT durable_id FROM nodes WHERE xml_id = 'one'", [], |r| r.get(0))?;
            Ok::<_, datei_store_build::ir::IrError>(one)
        })
        .expect("configure");
    db.rebuild_route_map(view).expect("route map");
    db.materialise_layer_b_identity(view).expect("identity");
    Fixture { db, view, one }
}

fn render(f: &mut Fixture, hide_slot: Option<&str>) -> String {
    let query: HashMap<String, String> = hide_slot
        .map(|v| ("hide-slot".to_string(), v.to_string()))
        .into_iter()
        .collect();
    let params = RequestParams::from_query_map(&query);
    let view = f.view;
    f.db.with_lifecycle_tx(|tx| {
        render_html_for_chunk_with_variants(
            &datei_web::ReadHandle::new(tx.conn()),
            view,
            0,
            &[],
            &HighlightSpec::default(),
            &params,
        )
    })
    .expect("render")
}

const MAIN_CELL: &str =
    r#"<div class="datei-grid-cell datei-grid-cell-r1-c1" style="grid-row: 1; grid-column: 1 / span 6">"#;
const LINKS_CELL: &str =
    r#"<div class="datei-grid-cell datei-grid-cell-r1-c7" style="grid-row: 1 / span 2; grid-column: 7 / span 6">"#;
const SIDE_CELL: &str =
    r#"<div class="datei-grid-cell datei-grid-cell-r2-c1" style="grid-row: 2; grid-column: 1 / span 6">"#;

fn cells(html: &str) -> Vec<&str> {
    html.match_indices(r#"<div class="datei-grid-cell "#)
        .map(|(at, _)| {
            let end = html[at..].find('>').unwrap();
            &html[at..at + end + 1]
        })
        .collect()
}

#[test]
fn without_hide_slot_every_item_renders_and_no_slot_is_stamped() {
    let mut f = fixture();
    let html = render(&mut f, None);
    assert_eq!(cells(&html), [MAIN_CELL, LINKS_CELL, SIDE_CELL]);
    assert!(html.starts_with(r#"<div class="datei-grid">"#));
}

#[test]
fn a_hidden_row_spanning_item_is_omitted_and_its_neighbours_keep_their_placement() {
    let mut f = fixture();
    let html = render(&mut f, Some("links"));
    assert_eq!(cells(&html), [MAIN_CELL, SIDE_CELL]);
    assert!(html.starts_with(r#"<div class="datei-grid" data-hidden-slots="links">"#));
}

#[test]
fn several_hidden_slots_are_stamped_in_the_views_order_not_the_requests() {
    let mut f = fixture();
    let html = render(&mut f, Some("side, links,side"));
    assert_eq!(cells(&html), [MAIN_CELL]);
    assert!(html.starts_with(r#"<div class="datei-grid" data-hidden-slots="links side">"#));
}

#[test]
fn a_slot_that_is_not_hideable_stays_rendered_and_is_not_stamped() {
    let mut f = fixture();
    let html = render(&mut f, Some("main"));
    assert_eq!(cells(&html), [MAIN_CELL, LINKS_CELL, SIDE_CELL]);
    assert!(html.starts_with(r#"<div class="datei-grid">"#));
}

#[test]
fn an_unknown_name_is_ignored_beside_a_known_one() {
    let mut f = fixture();
    let html = render(&mut f, Some("deleted-slot,side"));
    assert_eq!(cells(&html), [MAIN_CELL, LINKS_CELL]);
    assert!(html.starts_with(r#"<div class="datei-grid" data-hidden-slots="side">"#));
}

#[test]
fn a_unit_link_carries_the_hidden_slots() {
    let mut f = fixture();
    let id = urlencoding::encode(&f.one).into_owned();
    let html = render(&mut f, Some("side"));
    assert_eq!(html.matches(&format!(r#"<a href="?at={id}&amp;hide-slot=side""#)).count(), 1);
}

#[test]
fn a_unit_link_without_hidden_slots_is_the_plain_link() {
    let mut f = fixture();
    let id = urlencoding::encode(&f.one).into_owned();
    // `main` is not hideable, so canonicalisation drops it.
    let html = render(&mut f, Some("main"));
    assert_eq!(html.matches(&format!(r#"<a href="?at={id}""#)).count(), 1);
}

#[test]
fn hiding_a_slot_leaves_its_items_that_are_not_hideable() {
    let mut f = fixture();
    let view = f.view;
    f.db.with_lifecycle_tx(|tx| {
        let conn = tx.conn();
        let items = page_setup::list_grid_items(conn, view)?;
        let side = page_setup::list_slots(conn, view)?
            .into_iter()
            .find(|s| s.name == "side")
            .expect("side")
            .id;
        // `main`'s item now shows `side` too, and is not hideable.
        page_setup::bind_item_to_slot(conn, items[0].id, Some(side))
    })
    .expect("bind");
    let html = render(&mut f, Some("side"));
    assert_eq!(cells(&html), [MAIN_CELL, LINKS_CELL]);
    assert!(html.starts_with(r#"<div class="datei-grid" data-hidden-slots="side">"#));
}
