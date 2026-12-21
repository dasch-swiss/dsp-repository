//! Binding a page-setup slot to a DaTEI Table, as the slot payload
//! carries it.
//!
//! A table definition is inert until a slot renders it, so the slot's
//! `kind` and its table reference are part of the page-setup save. The
//! reference travels **by name**: that is the handle a table-set write and
//! the config document both key on, and it survives a table-set save,
//! which reconciles by name and therefore keeps row ids stable.
//!
//! What is pinned here is the storage contract the payload maps onto —
//! kind flips, name resolution, the same-view restriction, and that a
//! bound slot actually paints.

#![allow(clippy::disallowed_methods)]

use datei_store_build::ir::dt_tables::{self, DtCellDef, DtRowDef, DtTableDef};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{page_setup, IrDb, IrError, SlotKind, ViewId};
use tempfile::TempDir;

use crate::support;
use crate::support::render::RenderExt;

const FIXTURE: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body>
<l xml:id="d_1.01">verse one</l>
<l xml:id="d_1.02">verse two</l>
</body></text></TEI>"#;

fn seed() -> (TempDir, IrDb, ViewId) {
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
    db.with_lifecycle_tx(|tx| support::seed_default_with_main_text_slot(tx.conn(), view))
        .expect("seed page setup");
    (tmp, db, view)
}

fn verse_table(name: &str) -> DtTableDef {
    DtTableDef {
        name: name.into(),
        containment_path: None,
        // All bound TEI files (null now means "none").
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
                value_json: Some(r#"[{"type":"node"}]"#.into()),
                style_json: None,
            }],
        }],
    }
}

#[test]
fn a_slot_bound_by_table_name_paints_that_table() {
    let (_tmp, mut db, view) = seed();

    db.with_lifecycle_tx(|tx| -> Result<(), IrError> {
        let id = dt_tables::create_table(tx.conn(), view, "painted")?;
        dt_tables::save_definition(tx.conn(), id, &verse_table("painted"))?;

        // What the slot payload does: resolve the named table, then set
        // the slot's kind and binding together.
        let slot = page_setup::list_slots(tx.conn(), view)?
            .into_iter()
            .find(|s| s.name == "main")
            .expect("seeded slot");
        let resolved = dt_tables::list_tables(tx.conn(), view)?
            .into_iter()
            .find(|t| t.name == "painted")
            .expect("table resolves by name");
        page_setup::set_slot_kind(tx.conn(), slot.id, SlotKind::Table, Some(resolved.id))?;
        Ok(())
    })
    .expect("bind slot");

    let html = db.render_html_for_chunk(view, 0).expect("render");
    assert!(
        html.contains("datei-table-row-verse") && html.contains("verse one"),
        "a bound Table slot must paint its table: {html}"
    );
    // The picker path is not taken: no reopened ancestors.
    assert!(
        !html.contains("tei-body"),
        "the Table slot must not render the picker path: {html}"
    );
}

#[test]
fn a_slot_can_be_flipped_back_to_the_picker_path() {
    let (_tmp, mut db, view) = seed();

    let slot_id = db
        .with_lifecycle_tx(|tx| -> Result<_, IrError> {
            let id = dt_tables::create_table(tx.conn(), view, "painted")?;
            dt_tables::save_definition(tx.conn(), id, &verse_table("painted"))?;
            let slot = page_setup::list_slots(tx.conn(), view)?
                .into_iter()
                .find(|s| s.name == "main")
                .expect("seeded slot");
            page_setup::set_slot_kind(tx.conn(), slot.id, SlotKind::Table, Some(id))?;
            Ok(slot.id)
        })
        .expect("bind");

    assert!(db
        .render_html_for_chunk(view, 0)
        .expect("render")
        .contains("datei-table-row-verse"));

    // Back to Text: the binding goes with the kind, and the picker path
    // renders again.
    db.with_lifecycle_tx(|tx| page_setup::set_slot_kind(tx.conn(), slot_id, SlotKind::Text, None))
        .expect("flip to text");

    let html = db.render_html_for_chunk(view, 0).expect("render");
    assert!(
        !html.contains("datei-table-row-verse"),
        "no table output after flipping to Text: {html}"
    );
    assert!(
        html.contains("tei-l") && html.contains("verse one"),
        "the picker path renders again: {html}"
    );
}

#[test]
fn a_table_kind_slot_with_no_table_paints_nothing() {
    let (_tmp, mut db, view) = seed();

    db.with_lifecycle_tx(|tx| -> Result<(), IrError> {
        let slot = page_setup::list_slots(tx.conn(), view)?
            .into_iter()
            .find(|s| s.name == "main")
            .expect("seeded slot");
        page_setup::set_slot_kind(tx.conn(), slot.id, SlotKind::Table, None)
    })
    .expect("flip kind without a table");

    let html = db.render_html_for_chunk(view, 0).expect("render");
    assert!(
        !html.contains("datei-table-") && !html.contains("tei-l"),
        "an unbound Table slot renders an empty cell: {html}"
    );
    assert!(html.contains("datei-grid-cell"), "the cell itself is still emitted: {html}");
}
