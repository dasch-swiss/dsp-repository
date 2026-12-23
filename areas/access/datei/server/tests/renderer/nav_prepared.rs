//! Prepared navigation: the stored rows, applied to a unit, equal what the
//! live painter paints there, for every unit; a table that reads a query
//! parameter is not prepared; the status follows the inputs; clearing frees
//! the rows.

#![allow(clippy::disallowed_methods)]

use std::collections::HashSet;

use datei_store_build::ir::dt_file_selection::DtFileSelection;
use datei_store_build::ir::dt_tables::{self, DtCellDef, DtRowDef, DtTableDef};
use datei_store_build::ir::nav_prepared::{self, NavStatus};
use datei_store_build::ir::types::{DtTableId, SlotKind, SlotPickerAttribute, SlotPickerAttributeOp, ViewId};
use datei_store_build::ir::view_config::{self, DisplayUnitKind, ViewConfigKey};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{page_setup, IrDb, IrError, SourceFileId};
use datei_store_build::pipeline;
use datei_store_build::viewer::nav_prepare;
use datei_web::viewer::carried_query::GroupStates;
use datei_web::viewer::dt_printer::{
    apply_prepared_table, render_panel_table_cell, render_table_cell, DtRenderCtx, PanelGroups,
};
use datei_web::viewer::RequestParams;
use tempfile::TempDir;

use crate::support;

const DOC: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<p xml:id="p0">lead</p>
<div type="chapter" xml:id="C1"><head xml:id="h1">One</head><p xml:id="a">a</p><p xml:id="b"><hi xml:id="x">b</hi></p></div>
<div type="chapter" xml:id="C2"><head xml:id="h2">Two</head><p xml:id="c">c</p></div>
<div type="chapter" xml:id="C3"><p xml:id="d">d</p></div>
</body></text></TEI>"##;

const LINK: &str =
    r#"[{"type":"link","href":[{"type":"unit_link"}],"text":[{"type":"attribute_ref","attribute":"xml:id"}]}]"#;
const NODE: &str = r#"[{"type":"node"}]"#;

struct Fixture {
    db: IrDb,
    view: ViewId,
    all: DtTableId,
    outline: DtTableId,
    sections: DtTableId,
    here: DtTableId,
    toggled: DtTableId,
    tmp: TempDir,
}

/// One cell, painting `value` under `condition`.
fn cell(condition: &str, value: &str) -> DtCellDef {
    DtCellDef {
        condition: condition.into(),
        value_json: Some(value.into()),
        style_json: None,
    }
}

fn row(name: &str, element: &str, level: Option<i64>, condition: &str, cell: DtCellDef) -> DtRowDef {
    DtRowDef {
        name: name.into(),
        picker_element: element.into(),
        filter_json: None,
        condition: condition.into(),
        style_json: None,
        level,
        cells: vec![cell],
    }
}

fn definition(name: &str, restricted: bool, rows: Vec<DtRowDef>) -> DtTableDef {
    DtTableDef {
        name: name.into(),
        containment_path: None,
        file_ids_json: DtFileSelection::All.to_json(),
        restrict_to_current_chunk: restricted,
        condition: "true".into(),
        style_json: None,
        rows,
    }
}

fn fixture() -> Fixture {
    let tmp = TempDir::new().unwrap();
    let mut db = IrDb::open(&tmp.path().join(".tei-ir.sqlite")).unwrap();
    let view = db.ensure_view("v").unwrap();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("d.xml").unwrap(),
            "d.xml",
            ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, DOC, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    db.bind_view_file(view, sf, ViewFileKind::Tei, 0).unwrap();
    let tables = db
        .with_lifecycle_tx(|tx| {
            view_config::set::<String>(tx, view, &ViewConfigKey::ViewChunking, &"container".into())?;
            view_config::set::<String>(tx, view, &ViewConfigKey::ContainerElement, &"div".into())?;
            let filter = vec![SlotPickerAttribute {
                attr: "type".into(),
                op: SlotPickerAttributeOp::Eq,
                value: Some("chapter".into()),
            }];
            view_config::set::<String>(
                tx,
                view,
                &ViewConfigKey::ContainerFilterJson,
                &serde_json::to_string(&filter).unwrap(),
            )?;
            view_config::set::<bool>(tx, view, &ViewConfigKey::ViewPublished, &true)?;
            support::seed_default_with_main_text_slot(tx.conn(), view)?;
            let mut ids = Vec::new();
            for def in [
                definition(
                    "all",
                    false,
                    vec![
                        row("head", "head", None, "true", cell("true", LINK)),
                        row("para", "p", None, "true", cell("true", NODE)),
                    ],
                ),
                definition(
                    "outline",
                    false,
                    vec![
                        row("head", "head", Some(1), "true", cell("true", LINK)),
                        row("para", "p", Some(2), "true", cell("true", LINK)),
                    ],
                ),
                definition(
                    "sections",
                    false,
                    vec![row("head", "head", Some(1), "true", cell("true", LINK))],
                ),
                definition("here", true, vec![row("para", "p", None, "true", cell("true", NODE))]),
                definition(
                    "toggled",
                    false,
                    vec![row("para", "p", None, "param(\"on\") == \"1\"", cell("true", LINK))],
                ),
            ] {
                let id = dt_tables::create_table(tx.conn(), view, &def.name)?;
                dt_tables::save_definition(tx.conn(), id, &def)?;
                ids.push(id);
            }
            let slot = page_setup::create_slot(
                tx.conn(),
                view,
                "table",
                SlotKind::Table,
                page_setup::SlotFlags::default(),
                "",
                None,
            )?;
            page_setup::set_slot_kind(tx.conn(), slot, SlotKind::Table, Some(ids[0]))?;
            for item in page_setup::list_grid_items(tx.conn(), view)? {
                page_setup::bind_item_to_slot(tx.conn(), item.id, Some(slot))?;
            }
            Ok::<_, IrError>(ids)
        })
        .unwrap();
    db.rebuild_route_map(view).unwrap();
    db.materialise_layer_b_identity(view).unwrap();
    Fixture {
        db,
        view,
        all: tables[0],
        outline: tables[1],
        sections: tables[2],
        here: tables[3],
        toggled: tables[4],
        tmp,
    }
}

impl Fixture {
    fn conn(&self) -> rusqlite::Connection {
        rusqlite::Connection::open(self.tmp.path().join(".tei-ir.sqlite")).unwrap()
    }

    fn units(&self) -> usize {
        self.db.list_route_map_ordered(self.view).unwrap().len()
    }

    fn live(&self, table: DtTableId, position: usize, suffix: &str, panel: bool) -> String {
        let conn = self.conn();
        let chunks = self.db.list_route_map_ordered(self.view).unwrap();
        let mut ids = HashSet::new();
        let mut ctx = DtRenderCtx {
            view_id: self.view,
            chunk_root: Some(chunks[position].root_node_id),
            params: RequestParams::default(),
            realisation: &datei_store_build::processing::substitution::RealisationRender::default(),
            emitted_ids: &mut ids,
            marks: None,
            links: None,
            references: None,
            position,
            carried_suffix: suffix,
        };
        if panel {
            let states = GroupStates::default();
            let href = |key: &str, open: bool| format!("?g={key}{open}");
            let groups = PanelGroups::new(&states, &href, "Entries of", None);
            render_panel_table_cell(&datei_web::ReadHandle::new(&conn), table, &mut ctx, &groups).unwrap()
        } else {
            render_table_cell(&datei_web::ReadHandle::new(&conn), table, &mut ctx).unwrap()
        }
    }

    fn prepared(&self, table: DtTableId, position: usize, suffix: &str, panel: bool) -> Option<String> {
        let loaded = nav_prepared::load_table(&self.conn(), self.view, table, position, |_| true).unwrap()?;
        let mut ids = HashSet::new();
        let states = GroupStates::default();
        let href = |key: &str, open: bool| format!("?g={key}{open}");
        let groups = PanelGroups::new(&states, &href, "Entries of", None);
        apply_prepared_table(&loaded, position, suffix, panel.then_some(&groups), &mut ids, None, None)
    }
}

#[test]
fn prepared_rows_applied_equal_the_live_paint_in_every_unit() {
    let mut f = fixture();
    nav_prepare::prepare(&mut f.db).unwrap();
    assert!(f.units() >= 3);
    for (table, label) in [
        (f.all, "work-wide"),
        (f.here, "restricted"),
        (f.outline, "outline"),
        (f.sections, "sections"),
    ] {
        for position in 0..f.units() {
            for suffix in ["", "&hide=a,b&hide-slot=s"] {
                for panel in [false, true] {
                    let live = f.live(table, position, suffix, panel);
                    let prepared = f
                        .prepared(table, position, suffix, panel)
                        .unwrap_or_else(|| panic!("{label} is prepared"));
                    assert_eq!(prepared, live, "{label}, unit {position}, {suffix:?}, panel {panel}");
                }
            }
        }
    }
    // The outline marks a current entry, so the equivalence is not vacuous.
    assert!(f.live(f.outline, 1, "", false).contains("aria-current=\"page\""));
    assert!(f.live(f.sections, 2, "", false).contains("aria-current=\"location\""));
}

#[test]
fn a_table_that_reads_a_query_parameter_is_not_prepared() {
    let mut f = fixture();
    let report = nav_prepare::prepare(&mut f.db).unwrap();
    assert_eq!(report.live, vec!["toggled".to_string()]);
    assert!(nav_prepared::load_table(&f.conn(), f.view, f.toggled, 0, |_| true)
        .unwrap()
        .is_none());
    // The restricted table has one row set per unit, the others one each.
    assert_eq!(report.tables, 3 + f.units());
}

#[test]
fn a_page_that_holds_an_id_the_rows_claim_paints_live() {
    let mut f = fixture();
    nav_prepare::prepare(&mut f.db).unwrap();
    let loaded = nav_prepared::load_table(&f.conn(), f.view, f.all, 0, |_| true)
        .unwrap()
        .unwrap();
    assert!(!loaded.claimed_ids.is_empty());
    let mut ids: HashSet<String> = loaded.claimed_ids.iter().take(1).cloned().collect();
    assert!(apply_prepared_table(&loaded, 0, "", None, &mut ids, None, None).is_none());
}

fn status(f: &Fixture) -> NavStatus {
    nav_prepared::status(&f.conn()).unwrap()
}

#[test]
fn the_status_follows_the_inputs() {
    let mut f = fixture();
    assert_eq!(status(&f), NavStatus::Missing);
    assert!(matches!(
        nav_prepared::ensure_publishable(&f.conn()),
        Err(IrError::NavigationNotPrepared)
    ));

    nav_prepare::prepare(&mut f.db).unwrap();
    assert!(matches!(status(&f), NavStatus::Current { .. }));
    nav_prepared::ensure_publishable(&f.conn()).unwrap();

    // A table definition change.
    let def = definition("all", false, vec![row("head", "head", None, "true", cell("true", LINK))]);
    f.db.with_lifecycle_tx(|tx| dt_tables::save_definition(tx.conn(), f.all, &def))
        .unwrap();
    assert!(matches!(status(&f), NavStatus::OutOfDate { .. }));
    assert!(matches!(
        nav_prepared::ensure_publishable(&f.conn()),
        Err(IrError::NavigationOutOfDate { .. })
    ));
    nav_prepare::prepare(&mut f.db).unwrap();
    assert!(matches!(status(&f), NavStatus::Current { .. }));

    // A view configuration change.
    f.conn()
        .execute(
            "INSERT OR REPLACE INTO view_config (view_id, key, value) VALUES (?1, 'panel.table', 'all')",
            [f.view.0],
        )
        .unwrap();
    let NavStatus::OutOfDate { causes, .. } = status(&f) else {
        panic!("out of date");
    };
    assert_eq!(causes[0].to_string(), "view 'view-1' changed");
    nav_prepare::prepare(&mut f.db).unwrap();

    // A chunk label change.
    f.conn().execute("UPDATE chunk_labels SET label = 'Renamed'", []).unwrap();
    assert!(matches!(status(&f), NavStatus::OutOfDate { .. }));
}

/// One image, governing chapter `C1`.
const IMAGE: &str = "INSERT INTO image_map (id, name, original_path, content_hash) VALUES (1, 'm', 'm.toml', 'h'); \
     INSERT INTO image_map_source (map_id, source_idx, name, kind, iiif_version, template) \
         VALUES (1, 0, 's', 'iiif_image', 3, 'https://iiif.invalid/{key}'); \
     INSERT INTO image (id, map_id, source, key, value, service_url, full_url, route_key) \
         VALUES (1, 1, 's', 'k', '', 'https://iiif.invalid/k', 'https://iiif.invalid/k/full/max/0/default.jpg', 'r1'); \
     INSERT INTO image_anchor (node_id, image_id, role, source_file_id, ordinal, governs_from, governs_to) \
         SELECT id, 1, 'facsimile', source_file_id, 0, doc_order, subtree_end FROM nodes WHERE xml_id = 'C1';";

#[test]
fn a_table_that_paints_thumbnails_is_prepared() {
    let mut f = fixture();
    f.conn().execute_batch(IMAGE).unwrap();
    let view = f.view;
    let thumbs =
        f.db.with_lifecycle_tx(|tx| {
            let def = definition(
                "thumbs",
                false,
                vec![row(
                    "chapter",
                    "div",
                    None,
                    "true",
                    cell("true", r#"[{"type":"iiif_image","display":"thumbnail"}]"#),
                )],
            );
            let id = dt_tables::create_table(tx.conn(), view, &def.name)?;
            dt_tables::save_definition(tx.conn(), id, &def)?;
            Ok::<_, IrError>(id)
        })
        .unwrap();
    let report = nav_prepare::prepare(&mut f.db).unwrap();
    assert!(!report.live.contains(&"thumbs".to_string()), "{:?}", report.live);
    assert!(f.live(thumbs, 0, "", false).contains("https://iiif.invalid/k"));
    for position in 0..f.units() {
        let prepared = f.prepared(thumbs, position, "", false).expect("thumbs is prepared");
        assert_eq!(prepared, f.live(thumbs, position, "", false), "unit {position}");
    }
}

/// The fingerprint covers the image rows, for the painted cells that read
/// them: a changed governed range makes the preparation out of date, naming
/// the images.
#[test]
fn a_changed_governed_range_puts_the_preparation_out_of_date() {
    let mut f = fixture();
    f.conn().execute_batch(IMAGE).unwrap();
    nav_prepare::prepare(&mut f.db).unwrap();
    assert!(matches!(status(&f), NavStatus::Current { .. }));

    f.conn()
        .execute("UPDATE image_anchor SET governs_to = governs_to + 1", [])
        .unwrap();
    let NavStatus::OutOfDate { causes, .. } = status(&f) else {
        panic!("out of date");
    };
    assert_eq!(causes, [nav_prepared::Cause::Images]);
    assert_eq!(causes[0].to_string(), "images changed");
}

#[test]
fn clearing_the_built_indexes_frees_the_prepared_rows() {
    let mut f = fixture();
    nav_prepare::prepare(&mut f.db).unwrap();
    let count = |f: &Fixture| -> i64 {
        f.conn()
            .query_row(
                "SELECT (SELECT count(*) FROM nav_prepared_rows) \
                      + (SELECT count(*) FROM nav_prepared_tables) \
                      + (SELECT count(*) FROM nav_prepared_meta) \
                      + (SELECT count(*) FROM nav_prepared_inputs)",
                [],
                |r| r.get(0),
            )
            .unwrap()
    };
    assert!(count(&f) > 0);
    datei_store_build::ir::db::clear_built_indexes(&f.conn()).unwrap();
    assert_eq!(count(&f), 0);
    assert_eq!(status(&f), NavStatus::Missing);
}

const PERSONS: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body><listPerson>
  <person xml:id="P1"><persName>One</persName></person>
  <person xml:id="P2"><persName>Two</persName></person>
</listPerson></body></text></TEI>"#;

/// A driving file of one window, holding the person `target`.
fn driving(target: &str) -> String {
    format!(
        r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader><fileDesc>
  <titleStmt><title>D</title></titleStmt>
  <sourceDesc><listWit><witness xml:id="wA"/></listWit></sourceDesc>
</fileDesc></teiHeader><standOff>
  <linkGrp type="alignment" xml:id="w0" domains="#wA"><link xml:id="l0" target="persons.xml#{target}"/></linkGrp>
</standOff></TEI>"##
    )
}

struct Driven {
    db: IrDb,
    view: ViewId,
    persons: SourceFileId,
    tmp: TempDir,
}

impl Driven {
    fn status(&self) -> NavStatus {
        let conn = rusqlite::Connection::open(self.tmp.path().join(".tei-ir.sqlite")).unwrap();
        nav_prepared::status(&conn).unwrap()
    }
}

/// One published `file_driven` view over [`PERSONS`], with a table of unit
/// links and a driving file holding `P1`, its navigation prepared.
fn driven() -> Driven {
    let tmp = TempDir::new().unwrap();
    let mut db = IrDb::open(&tmp.path().join(".tei-ir.sqlite")).unwrap();
    let view = db.ensure_view("v").unwrap();
    let persons = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("persons.xml").unwrap(),
            "persons.xml",
            ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(persons, PERSONS, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    db.bind_view_file(view, persons, ViewFileKind::Tei, 0).unwrap();
    db.with_lifecycle_tx(|tx| {
        view_config::set::<String>(
            tx,
            view,
            &ViewConfigKey::ViewDisplayUnitKind,
            &DisplayUnitKind::FileDriven.as_sql().to_string(),
        )?;
        view_config::set::<bool>(tx, view, &ViewConfigKey::ViewPublished, &true)?;
        pipeline::load_driving_file(tx, view, "d.xml", &driving("P1"))?;
        page_setup::seed_default(tx.conn(), view)?;
        let def = definition(
            "persons",
            false,
            vec![row("person", "person", None, "true", cell("true", LINK))],
        );
        let id = dt_tables::create_table(tx.conn(), view, &def.name)?;
        dt_tables::save_definition(tx.conn(), id, &def)?;
        Ok::<_, IrError>(())
    })
    .unwrap();
    nav_prepare::prepare(&mut db).unwrap();
    Driven { db, view, persons, tmp }
}

fn assert_view_changed(status: NavStatus) {
    let NavStatus::OutOfDate { causes, .. } = status else {
        panic!("out of date, not {status:?}");
    };
    assert_eq!(
        causes.iter().map(ToString::to_string).collect::<Vec<_>>(),
        ["view 'view-1' changed"]
    );
}

#[test]
fn a_cell_that_resolves_to_another_node_puts_the_preparation_out_of_date() {
    let mut f = driven();
    assert!(matches!(f.status(), NavStatus::Current { .. }));
    let view = f.view;
    f.db.with_lifecycle_tx(|tx| pipeline::load_driving_file(tx, view, "d.xml", &driving("P2")))
        .unwrap();
    assert_view_changed(f.status());
}

#[test]
fn reloading_the_same_driving_file_keeps_the_preparation_current() {
    let mut f = driven();
    let view = f.view;
    f.db.with_lifecycle_tx(|tx| pipeline::load_driving_file(tx, view, "d.xml", &driving("P1")))
        .unwrap();
    assert!(matches!(f.status(), NavStatus::Current { .. }), "{:?}", f.status());
}

/// A source reload frees the preparation: the rows never outlive the nodes
/// the cells resolved to.
#[test]
fn reloading_a_file_a_driven_view_points_into_drops_the_preparation() {
    let mut f = driven();
    f.db.load_source_file(f.persons, PERSONS, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    assert_eq!(f.status(), NavStatus::Missing);
}
