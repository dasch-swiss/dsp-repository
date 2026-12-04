//! Durable-`id` uniqueness across a page that mixes a Text slot and a
//! Table slot.
//!
//! An HTML `id` must be unique per page, and the render path emits a
//! node's durable id on its **first** paint per page — the occurrence a
//! bare `?at=` resolves to. The DaTEI Table printer shares the page's
//! uniqueness set, so a node painted by both a picker slot and a table
//! cell (or twice by one table, via nested matches) carries the id
//! exactly once.

#![allow(clippy::disallowed_methods)]

use std::collections::HashMap;

use datei_store_build::ir::dt_tables::{self, DtCellDef, DtRowDef, DtTableDef};
use datei_store_build::ir::types::SlotKind;
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{page_setup, IrDb};
use tempfile::TempDir;

use crate::support::render::RenderExt;

const FIXTURE: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body>
<lg xml:id="lg_1"><l xml:id="d_1.01">verse one</l><l xml:id="d_1.02">verse two</l></lg>
</body></text></TEI>"#;

/// Count how often each `id="…"` value appears in the rendered page.
fn id_counts(html: &str) -> HashMap<String, usize> {
    let mut counts = HashMap::new();
    for piece in html.split(" id=\"").skip(1) {
        if let Some(value) = piece.split('"').next() {
            *counts.entry(value.to_string()).or_insert(0) += 1;
        }
    }
    counts
}

#[test]
fn a_text_slot_and_a_table_slot_share_one_id_uniqueness_set() {
    let tmp = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&tmp.path().join(".tei-ir.sqlite")).expect("open db");
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("d.xml").unwrap(),
            "d.xml",
            ViewFileKind::Tei,
        )
        .expect("register");
    db.load_source_file(sf, FIXTURE, &datei_store_build::odd::conflict::ConflictMap::default())
        .expect("load");
    let view = db.ensure_view("v").expect("view");
    db.bind_view_file(view, sf, ViewFileKind::Tei, 0).expect("bind");
    db.rebuild_route_map(view).expect("route");
    db.materialise_layer_b_identity(view).expect("layer b");

    db.with_lifecycle_tx(|tx| {
        // Grid: a full-width Text slot on the seeded item, plus a second
        // row whose item is a Table slot painting the same verses. Both
        // cells sit on one page.
        page_setup::seed_default(tx.conn(), view)?;
        let text_item = page_setup::list_grid_items(tx.conn(), view)?[0].id;
        let text_slot = page_setup::create_slot(
            tx.conn(),
            view,
            "main",
            SlotKind::Text,
            page_setup::SlotFlags::default(),
            "text",
            None,
        )?;
        page_setup::bind_item_to_slot(tx.conn(), text_item, Some(text_slot))?;

        let table = dt_tables::create_table(tx.conn(), view, "painted")?;
        dt_tables::save_definition(
            tx.conn(),
            table,
            &DtTableDef {
                name: "painted".into(),
                containment_path: None,
                // All bound TEI files (null now means "none", not "all").
                file_ids_json: datei_store_build::ir::dt_file_selection::DtFileSelection::All.to_json(),
                restrict_to_current_chunk: false,
                condition: "true".into(),
                style_json: None,
                // Two rows, one nested inside the other: the verses
                // paint inside the `lg` firing and again on their own,
                // so the table alone repeats them.
                rows: vec![
                    DtRowDef {
                        name: "group".into(),
                        picker_element: "lg".into(),
                        filter_json: None,
                        condition: "true".into(),
                        style_json: None,
                        level: None,
                        cells: vec![DtCellDef {
                            condition: "true".into(),
                            value_json: Some(r#"[{"type":"node"}]"#.into()),
                            style_json: None,
                        }],
                    },
                    DtRowDef {
                        name: "verse".into(),
                        picker_element: "l".into(),
                        filter_json: None,
                        condition: "true".into(),
                        style_json: None,
                        level: None,
                        cells: vec![DtCellDef {
                            condition: "true".into(),
                            value_json: Some(r#"[{"type":"node"}]"#.into()),
                            style_json: None,
                        }],
                    },
                ],
            },
        )?;

        let table_slot = page_setup::create_slot(
            tx.conn(),
            view,
            "table-slot",
            SlotKind::Table,
            page_setup::SlotFlags::default(),
            "text",
            None,
        )?;
        page_setup::set_slot_kind(tx.conn(), table_slot, SlotKind::Table, Some(table))?;
        let new_row = page_setup::add_row_below(tx.conn(), view, 0)?;
        let item = page_setup::list_grid_items(tx.conn(), view)?
            .into_iter()
            .find(|it| it.row_index == new_row)
            .expect("the new row has an item")
            .id;
        page_setup::bind_item_to_slot(tx.conn(), item, Some(table_slot))?;
        Ok(())
    })
    .expect("configure grid");

    let html = db.render_html_for_chunk(view, 0).expect("render");

    // The Text slot paints the verses, and the table paints each one
    // twice more — so without a shared set there would be several
    // copies of every id.
    assert!(
        html.matches("verse one").count() >= 3,
        "the fixture must paint the node more than once: {html}"
    );
    let counts = id_counts(&html);
    let duplicates: Vec<(&String, &usize)> = counts.iter().filter(|(_, n)| **n > 1).collect();
    assert!(
        duplicates.is_empty(),
        "every id must be emitted once per page, found duplicates {duplicates:?} in {html}"
    );
}

/// A node inside a link's text takes no id, even when it is painted
/// first on the page: the paint that is the element's place keeps it.
#[test]
fn a_node_inside_a_link_claims_no_id() {
    let tmp = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&tmp.path().join(".tei-ir.sqlite")).expect("open db");
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("d.xml").unwrap(),
            "d.xml",
            ViewFileKind::Tei,
        )
        .expect("register");
    db.load_source_file(sf, FIXTURE, &datei_store_build::odd::conflict::ConflictMap::default())
        .expect("load");
    let view = db.ensure_view("v").expect("view");
    db.bind_view_file(view, sf, ViewFileKind::Tei, 0).expect("bind");
    db.rebuild_route_map(view).expect("route");
    db.materialise_layer_b_identity(view).expect("layer b");

    let durable_id: String = db
        .with_lifecycle_tx(|tx| {
            Ok(tx
                .conn()
                .query_row("SELECT durable_id FROM nodes WHERE xml_id = 'd_1.01'", [], |r| r.get(0))?)
        })
        .expect("durable id");

    db.with_lifecycle_tx(|tx| {
        // The table paints first (row 0); the Text slot paints below it.
        page_setup::seed_default(tx.conn(), view)?;
        let table_item = page_setup::list_grid_items(tx.conn(), view)?[0].id;
        let table = dt_tables::create_table(tx.conn(), view, "painted")?;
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
                            r##"[{"type":"link","href":[{"type":"text","value":"#x"}],"text":[{"type":"node"}]}]"##
                                .into(),
                        ),
                        style_json: None,
                    }],
                }],
            },
        )?;
        let table_slot = page_setup::create_slot(
            tx.conn(),
            view,
            "table-slot",
            SlotKind::Table,
            page_setup::SlotFlags::default(),
            "text",
            None,
        )?;
        page_setup::set_slot_kind(tx.conn(), table_slot, SlotKind::Table, Some(table))?;
        page_setup::bind_item_to_slot(tx.conn(), table_item, Some(table_slot))?;

        let new_row = page_setup::add_row_below(tx.conn(), view, 0)?;
        let text_item = page_setup::list_grid_items(tx.conn(), view)?
            .into_iter()
            .find(|it| it.row_index == new_row)
            .expect("the new row has an item")
            .id;
        let text_slot = page_setup::create_slot(
            tx.conn(),
            view,
            "main",
            SlotKind::Text,
            page_setup::SlotFlags::default(),
            "text",
            None,
        )?;
        page_setup::bind_item_to_slot(tx.conn(), text_item, Some(text_slot))?;
        Ok(())
    })
    .expect("configure grid");

    let html = db.render_html_for_chunk(view, 0).expect("render");

    let link_start = html.find("<datei-link>").expect("a link is painted");
    let link_end = html[link_start..].find("</datei-link>").expect("link closes") + link_start;
    assert!(
        !html[link_start..link_end].contains(&format!("id=\"{durable_id}\"")),
        "no id inside the link: {html}"
    );
    assert_eq!(
        id_counts(&html).get(&durable_id),
        Some(&1),
        "the other paint keeps the id: {html}"
    );
}
