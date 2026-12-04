//! Milestones are read per file: a file's milestone element names, and a
//! table's milestone lookup, which resolves a kind to the name its file
//! uses.

#![allow(clippy::disallowed_methods)]

use datei_store_build::ir::dt_file_selection::DtFileSelection;
use datei_store_build::ir::dt_tables::{self, DtCellDef, DtRowDef, DtTableDef};
use datei_store_build::ir::types::SlotKind;
use datei_store_build::ir::view_config::{self, ViewConfigKey};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{page_setup, IrDb, IrError, SourceFileId, ViewId};
use tempfile::TempDir;

use crate::support::render::RenderExt;

/// A view over `files` (one chunk per file), with `kinds` propagating
/// every attribute, and the source file ids in order.
fn view_of(files: &[&str], kinds: &[&str]) -> (TempDir, IrDb, ViewId, Vec<SourceFileId>) {
    let tmp = TempDir::new().unwrap();
    let mut db = IrDb::open(&tmp.path().join(".tei-ir.sqlite")).unwrap();
    let view = db.ensure_view("v").unwrap();
    let mut ids = Vec::new();
    for (i, body) in files.iter().enumerate() {
        let path = format!("{i}.xml");
        let sf = db
            .register_source_file(
                &datei_store_build::files::LogicalPath::new(&path).unwrap(),
                &path,
                ViewFileKind::Tei,
            )
            .unwrap();
        let tei = format!(r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>{body}</body></text></TEI>"#);
        db.load_source_file(sf, &tei, &datei_store_build::odd::conflict::ConflictMap::default())
            .unwrap();
        db.bind_view_file(view, sf, ViewFileKind::Tei, i as i32).unwrap();
        ids.push(sf);
    }
    db.with_lifecycle_tx(|tx| {
        for kind in kinds {
            view_config::set(
                tx,
                view,
                &ViewConfigKey::MilestonePropMode { kind: kind.to_string() },
                &"all".to_string(),
            )?;
        }
        Ok::<(), IrError>(())
    })
    .unwrap();
    (tmp, db, view, ids)
}

/// A table printing, per verse, the page it starts on.
fn page_table(db: &mut IrDb, view: ViewId) {
    db.with_lifecycle_tx(|tx| {
        view_config::set(tx, view, &ViewConfigKey::ViewChunking, &"none".to_string())?;
        page_setup::seed_default(tx.conn(), view)?;
        let table = dt_tables::create_table(tx.conn(), view, "verses")?;
        dt_tables::save_definition(
            tx.conn(),
            table,
            &DtTableDef {
                name: "verses".into(),
                containment_path: None,
                file_ids_json: DtFileSelection::All.to_json(),
                restrict_to_current_chunk: false,
                condition: "true".into(),
                style_json: None,
                rows: vec![DtRowDef {
                    name: "verse".into(),
                    picker_element: "ab".into(),
                    filter_json: None,
                    condition: "true".into(),
                    style_json: None,
                    level: None,
                    cells: vec![DtCellDef {
                        condition: "true".into(),
                        value_json: Some(r#"[{"type":"milestone","kind":"pb","attribute":"n"}]"#.into()),
                        style_json: None,
                    }],
                }],
            },
        )?;
        let slot = page_setup::create_slot(
            tx.conn(),
            view,
            "table",
            SlotKind::Table,
            page_setup::SlotFlags::default(),
            "",
            None,
        )?;
        page_setup::set_slot_kind(tx.conn(), slot, SlotKind::Table, Some(table))?;
        let item = page_setup::list_grid_items(tx.conn(), view)?[0].id;
        page_setup::bind_item_to_slot(tx.conn(), item, Some(slot))?;
        Ok::<(), IrError>(())
    })
    .unwrap();
    db.rebuild_route_map(view).unwrap();
    db.materialise_layer_b_identity(view).unwrap();
}

/// One file spells the page break `PB`, the other `pb`: each verse finds
/// the page break of its own file.
#[test]
fn a_table_finds_each_file_s_milestones_as_it_spells_them() {
    let (_tmp, mut db, view, _files) = view_of(&[r#"<PB n="21"/><ab>one</ab>"#, r#"<pb n="31"/><ab>two</ab>"#], &[]);
    page_table(&mut db, view);
    let html = db.render_html_for_chunk(view, 0).unwrap();
    let printed: Vec<&str> = html
        .split("<span class=\"datei-table-cell datei-table-cell-verse-1\">")
        .skip(1)
        .map(|rest| &rest[..rest.find("</span>").unwrap()])
        .collect();
    assert_eq!(printed, ["21", "31"], "{html}");
}

/// A file spelling the page break both ways resolves `pb` to the first
/// spelling in byte order, `PB`.
#[test]
fn a_file_spelling_a_milestone_two_ways_resolves_to_the_first() {
    let (_tmp, mut db, view, _files) = view_of(&[r#"<PB n="41"/><pb n="42"/><ab>one</ab>"#], &[]);
    page_table(&mut db, view);
    let html = db.render_html_for_chunk(view, 0).unwrap();
    let printed: Vec<&str> = html
        .split("<span class=\"datei-table-cell datei-table-cell-verse-1\">")
        .skip(1)
        .map(|rest| &rest[..rest.find("</span>").unwrap()])
        .collect();
    assert_eq!(printed, ["41"], "{html}");
}
