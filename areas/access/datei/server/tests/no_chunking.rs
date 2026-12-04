//! No chunking: a `file_based` view with `view.chunking = none` has one
//! unit spanning every bound file.
//!
//! No single node roots that unit, so `route_map` holds nothing for the
//! view and the reading position is the whole view. A table keeps its own
//! scope; a text slot renders its first match in the whole view, once,
//! seeded from the milestones of its own file; `?at=` and jump-to-chunk
//! address position 0; the presenter lists the view.

#![allow(clippy::disallowed_methods)]

use std::collections::HashMap;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use datei_store_build::ir::dt_file_selection::DtFileSelection;
use datei_store_build::ir::dt_tables::{self, DtCellDef, DtRowDef, DtTableDef};
use datei_store_build::ir::types::SlotKind;
use datei_store_build::ir::view_config::{self, UnitModel, ViewConfigKey};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{page_setup, IrDb, IrError, SourceFileId, ViewId};
use tempfile::TempDir;
use tower::ServiceExt;

use crate::support;
use crate::support::render::RenderExt;

// The first file has no <note>; the second does. A text slot picking
// `note` therefore resolves into the second file, whose own <pb> must
// seed it.
const ONE: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<pb n="A1"/><head>First title</head><p xml:id="one_p">first file</p>
</body></text></TEI>"#;
const TWO: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<pb n="B7"/><head>Second title</head><p xml:id="two_p">second file</p><note>the note</note>
</body></text></TEI>"#;

const PROJECT: &str = "0001";

struct Fixture {
    db: IrDb,
    view: ViewId,
    files: Vec<SourceFileId>,
    assets: TempDir,
}

/// Bind `ONE` and `TWO` to a view labelled "Whole corpus" with chunking
/// `none`, and give it an empty page setup.
fn fixture() -> Fixture {
    let assets = TempDir::new().unwrap();
    let dir = assets.path().join(PROJECT);
    std::fs::create_dir_all(&dir).unwrap();
    let mut db = IrDb::open(&dir.with_extension("sqlite")).unwrap();
    let view = db
        .with_lifecycle_tx(|tx| {
            datei_store_build::ir::db::ensure_view_with_name_in_conn(tx.conn(), "whole", "Whole corpus")
        })
        .unwrap();
    let mut files = Vec::new();
    for (i, (name, xml)) in [("one.xml", ONE), ("two.xml", TWO)].iter().enumerate() {
        let sf = db
            .register_source_file(
                &datei_store_build::files::LogicalPath::new(name).unwrap(),
                name,
                ViewFileKind::Tei,
            )
            .unwrap();
        db.load_source_file(sf, xml, &datei_store_build::odd::conflict::ConflictMap::default())
            .unwrap();
        db.bind_view_file(view, sf, ViewFileKind::Tei, i as i32).unwrap();
        files.push(sf);
    }
    db.with_lifecycle_tx(|tx| {
        view_config::set::<String>(tx, view, &ViewConfigKey::ViewChunking, &"none".into())?;
        page_setup::seed_default(tx.conn(), view)
    })
    .unwrap();
    db.rebuild_route_map(view).unwrap();
    support::mark_all_published(&mut db, &support::shortcode(PROJECT));
    Fixture { db, view, files, assets }
}

/// A table painting every `<p>` over all bound files; `condition` is its
/// row condition.
fn paragraph_table(restrict_to_current_chunk: bool, condition: &str) -> DtTableDef {
    DtTableDef {
        name: "paragraphs".into(),
        containment_path: None,
        file_ids_json: DtFileSelection::All.to_json(),
        restrict_to_current_chunk,
        condition: "true".into(),
        style_json: None,
        rows: vec![DtRowDef {
            name: "p".into(),
            picker_element: "p".into(),
            filter_json: None,
            condition: condition.into(),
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

impl Fixture {
    /// Put a text slot on the seeded grid item.
    fn place_text(&mut self, element: &str, flags: page_setup::SlotFlags) {
        let view = self.view;
        self.db
            .with_lifecycle_tx(|tx| {
                let item = page_setup::list_grid_items(tx.conn(), view)?[0].id;
                let slot = page_setup::create_slot(tx.conn(), view, "text", SlotKind::Text, flags, element, None)?;
                page_setup::bind_item_to_slot(tx.conn(), item, Some(slot))?;
                Ok::<(), IrError>(())
            })
            .unwrap();
    }

    /// Put a table slot on the seeded grid item.
    fn place_table(&mut self, def: &DtTableDef) -> Result<(), IrError> {
        let view = self.view;
        self.db.with_lifecycle_tx(|tx| {
            let table = dt_tables::create_table(tx.conn(), view, &def.name)?;
            dt_tables::save_definition(tx.conn(), table, def)?;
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
            Ok(())
        })
    }

    fn render(&self, position: usize) -> Result<String, IrError> {
        self.db.render_html_for_chunk(self.view, position)
    }

    fn durable_id(&mut self, xml_id: &str) -> String {
        let xml_id = xml_id.to_string();
        self.db
            .with_lifecycle_tx(|tx| {
                Ok::<String, IrError>(tx.conn().query_row(
                    "SELECT durable_id FROM nodes WHERE xml_id = ?1",
                    [xml_id],
                    |r| r.get(0),
                )?)
            })
            .unwrap()
    }

    async fn presenter(self) -> (axum::Router, TempDir) {
        let Fixture { db, assets, .. } = self;
        db.close().unwrap();
        let labels = HashMap::from([(support::shortcode("0001"), "Demo".into())]);
        let state = crate::support::state(assets.path(), labels, Default::default()).await.unwrap();
        (crate::support::mount(Arc::new(state)), assets)
    }
}

async fn get(app: axum::Router, uri: &str) -> (StatusCode, String) {
    let resp = app.oneshot(Request::get(uri).body(Body::empty()).unwrap()).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024).await.unwrap();
    (status, String::from_utf8(bytes.to_vec()).unwrap())
}

#[test]
fn the_view_has_one_unit_and_no_chunks() {
    let f = fixture();
    assert_eq!(f.db.unit_model(f.view).unwrap(), UnitModel::Whole);
    assert!(f.db.list_route_map(f.view).unwrap().is_empty());
    assert!(f.render(0).is_ok(), "position 0 is the one unit");
    assert!(matches!(f.render(1), Err(IrError::NotFound(_))));
}

#[test]
fn a_table_prints_over_every_bound_file() {
    let mut f = fixture();
    f.place_table(&paragraph_table(false, "true")).unwrap();
    let html = f.render(0).unwrap();
    assert!(html.contains("first file") && html.contains("second file"), "{html}");
}

#[test]
fn a_table_restricted_to_the_chunk_is_refused() {
    let mut f = fixture();
    assert!(matches!(
        f.place_table(&paragraph_table(true, "true")),
        Err(IrError::InvalidConfig(_))
    ));
}

#[test]
fn every_node_of_a_bound_file_has_a_unit_link() {
    let mut f = fixture();
    let mut def = paragraph_table(false, "true");
    def.rows[0].cells[0].value_json =
        Some(r#"[{"type":"link","href":[{"type":"unit_link"}],"text":[{"type":"text","value":"go"}]}]"#.into());
    f.place_table(&def).unwrap();
    let html = f.render(0).unwrap();
    for xml_id in ["one_p", "two_p"] {
        let id = urlencoding::encode(&f.durable_id(xml_id)).into_owned();
        assert!(
            html.contains(&format!("<a href=\"?at={id}\" aria-current=\"page\">go</a>")),
            "{xml_id}: {html}"
        );
    }
}

#[test]
fn file_name_and_chunk_index_are_unbound_in_table_conditions() {
    let mut f = fixture();
    f.place_table(&paragraph_table(false, r#"file.name == "one.xml" || chunk.index >= 0"#))
        .unwrap();
    let html = f.render(0).unwrap();
    assert!(!html.contains("first file") && !html.contains("second file"), "{html}");
}

#[test]
fn a_text_slot_prints_the_first_match_in_the_whole_view_once() {
    let mut f = fixture();
    f.place_text("head", page_setup::SlotFlags::default());
    let html = f.render(0).unwrap();
    assert_eq!(html.matches("First title").count(), 1, "{html}");
    assert!(!html.contains("Second title"), "{html}");
}

#[test]
fn a_text_slot_takes_an_element_only_the_second_file_has_from_it() {
    let mut f = fixture();
    f.place_text("note", page_setup::SlotFlags::default());
    assert!(f.render(0).unwrap().contains("the note"));
}

#[test]
fn a_stored_keep_only_flag_does_not_empty_the_slot() {
    let mut f = fixture();
    let flags = page_setup::SlotFlags {
        keep_only_targets_of_chunk_refs: true,
        ..page_setup::SlotFlags::default()
    };
    f.place_text("p", flags);
    assert!(f.render(0).unwrap().contains("first file"));
}

#[test]
fn a_text_slot_is_seeded_from_the_milestones_of_its_own_file() {
    let mut f = fixture();
    let view = f.view;
    f.db.with_lifecycle_tx(|tx| {
        view_config::set::<String>(
            tx,
            view,
            &ViewConfigKey::MilestonePropMode { kind: "pb".into() },
            &"all".to_string(),
        )
    })
    .unwrap();
    f.place_text("note", page_setup::SlotFlags::default());
    let html = f.render(0).unwrap();
    assert!(html.contains(r#"data-ms-pb-n="B7""#), "{html}");
    assert!(!html.contains("A1"), "{html}");
}

#[test]
fn a_durable_id_in_a_bound_file_resolves_to_the_one_unit() {
    let mut f = fixture();
    let id = f.durable_id("two_p");
    assert_eq!(f.db.resolve_durable_id(f.view, &id).unwrap(), Some(0));
}

#[test]
fn jump_to_chunk_reports_the_one_unit_with_every_hit() {
    let f = fixture();
    let (hits, total) =
        f.db.list_element_chunks(
            f.view,
            "p",
            None,
            None,
            datei_store_build::ir::query::SectionFilter::default(),
            10,
        )
        .unwrap();
    assert_eq!(total, 1);
    assert_eq!((hits[0].chunk, hits[0].hits, hits[0].label.as_str()), (0, 2, "Whole corpus"));
}

#[test]
fn repopulating_and_dumping_find_nothing_to_do() {
    let mut f = fixture();
    let view = f.view;
    f.db.with_lifecycle_tx(|tx| {
        let spec = datei_store_build::ir::view_spec::materialize(tx.conn(), view)?;
        datei_store_build::pipeline::repopulate_layer_b(tx, &spec)
    })
    .unwrap();
    let lines =
        f.db.with_lifecycle_tx(|tx| datei_store_build::ir::unit_transfer::dump(tx.conn(), view))
            .unwrap();
    assert!(lines.is_empty());
}

#[tokio::test]
async fn the_presenter_lists_the_view_and_serves_its_one_unit() {
    let mut f = fixture();
    f.place_text("head", page_setup::SlotFlags::default());
    let (app, _assets) = f.presenter().await;

    let (status, page) = get(app.clone(), &format!("/{PROJECT}")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains(&format!("/{PROJECT}/whole")), "{page}");

    let (status, html) = get(app.clone(), &format!("/{PROJECT}/whole/chunk/0")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("First title"), "{html}");

    let (status, _) = get(app, &format!("/{PROJECT}/whole/chunk/1")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn the_presenter_omits_a_container_view_without_chunks() {
    let mut f = fixture();
    // Same project, a second view: container chunking whose definition
    // matches nothing.
    let other =
        f.db.with_lifecycle_tx(|tx| {
            let other = datei_store_build::ir::db::ensure_view_with_name_in_conn(tx.conn(), "empty", "Empty")?;
            view_config::set::<String>(tx, other, &ViewConfigKey::ViewChunking, &"container".into())?;
            view_config::set::<String>(tx, other, &ViewConfigKey::ContainerElement, &"lg".into())?;
            page_setup::seed_default(tx.conn(), other)?;
            Ok::<_, IrError>(other)
        })
        .unwrap();
    for (i, sf) in f.files.clone().iter().enumerate() {
        f.db.bind_view_file(other, *sf, ViewFileKind::Tei, i as i32).unwrap();
    }
    f.db.rebuild_route_map(other).unwrap();
    assert!(f.db.list_route_map(other).unwrap().is_empty());

    let (app, _assets) = f.presenter().await;
    let (_, page) = get(app, &format!("/{PROJECT}")).await;
    assert!(page.contains(&format!("/{PROJECT}/whole")), "{page}");
    assert!(!page.contains(&format!("/{PROJECT}/empty")), "{page}");
}
