//! `hide-slot` on a render: a hideable item bound to a hidden slot is
//! left out, the grid says which slots are hidden, and unit links carry
//! the request's hidden slots.
//!
//! The preview and the presenter pass the same `RequestParams` to the
//! viewer, so the viewer is driven directly here.

use datei_store_build::ir::dt_file_selection::DtFileSelection;
use datei_store_build::ir::dt_tables::{self, DtCellDef, DtRowDef, DtTableDef};
use datei_store_build::ir::page_setup::{self, HideableSlot, InsertPosition};
use datei_store_build::ir::types::{SlotKind, SlotPickerAttribute, SlotPickerAttributeOp};
use datei_store_build::ir::view_config::{self, ViewConfigKey};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{IrDb, ViewId};

const BIBLE: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<div type="chapter" xml:id="GEN.1"><p xml:id="one">first chapter text</p></div>
<div type="chapter" xml:id="GEN.2"><p xml:id="two">second chapter text</p></div>
</body></text></TEI>"##;

struct Fixture {
    db: IrDb,
    view: ViewId,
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
    db.with_lifecycle_tx(|tx| {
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
        let links =
            page_setup::create_slot(conn, view, "links", SlotKind::Table, page_setup::SlotFlags::default(), "", None)?;
        page_setup::set_slot_kind(conn, links, SlotKind::Table, Some(table))?;
        page_setup::bind_item_to_slot(conn, items[1].id, Some(links))?;
        page_setup::set_item_hideable(conn, view, items[1].id, true, "Links")?;
        // The spare item below `links` is empty, so `links` can cover it.
        page_setup::set_row_span(conn, view, items[1].id, 2)?;
        Ok::<_, datei_store_build::ir::IrError>(())
    })
    .expect("configure");
    db.rebuild_route_map(view).expect("route map");
    db.materialise_layer_b_identity(view).expect("identity");
    Fixture { db, view }
}

#[test]
fn the_hideable_slots_list_in_grid_order_with_their_toggle_label() {
    let mut f = fixture();
    let view = f.view;
    let slots =
        f.db.with_lifecycle_tx(|tx| page_setup::list_hideable_slots(tx.conn(), view))
            .expect("list");
    assert_eq!(
        slots,
        vec![
            HideableSlot { name: "links".into(), label: "Links".into() },
            HideableSlot { name: "side".into(), label: "side".into() },
        ]
    );
}
