//! Image-viewer configuration: a view's viewers (`view.image_viewers`) and
//! the project's `[project.image_viewer]` through the writers and the
//! configuration document.

use datei_store_build::ir::config_doc::{self, ConfigDoc};
use datei_store_build::ir::image_viewer::{self, HomeFit, ViewerOptions, ViewerPlace};
use datei_store_build::ir::types::ViewerInitial;
use datei_store_build::ir::view_config::{self, ViewConfigKey};
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{IrDb, IrError, ViewId};
use tempfile::TempDir;

const PROJECT_ID: &str = "demo-project";

fn export(db: &mut IrDb) -> ConfigDoc {
    db.with_lifecycle_tx(|tx| config_doc::export_config(tx.conn(), PROJECT_ID))
        .expect("export")
}

/// A project with one view, `reading`, whose image pane is the viewer
/// `facsimile`.
fn seed() -> (TempDir, IrDb, ViewId) {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    let view = db
        .with_lifecycle_tx(|tx| {
            let view = datei_store_build::ir::db::ensure_view_with_name_in_conn(tx.conn(), "reading", "Reading")?;
            datei_store_build::ir::page_setup::seed_default(tx.conn(), view)?;
            Ok::<_, IrError>(view)
        })
        .expect("view");
    set_viewers(&mut db, view, &format!("[{PANE}]")).expect("seed");
    (dir, db, view)
}

fn invalid_config(err: &IrError) -> &str {
    match err {
        IrError::InvalidConfig(message) => message,
        other => panic!("expected InvalidConfig, got {other:?}"),
    }
}

fn project_table(text: &str) -> toml::Table {
    toml::from_str(text).expect("a TOML table")
}

#[test]
fn test_project_image_viewer_round_trips_and_is_read_as_viewer_options() {
    let (_dir, mut db, _) = seed();
    let mut doc = export(&mut db);
    assert_eq!(doc.project.image_viewer, None);
    doc.project.image_viewer = Some(project_table("home_fit = \"height\"\nanimation_time = 0.5\nnavigator = true\n"));
    let doc = ConfigDoc::parse(&toml::to_string(&doc).expect("serialise")).expect("parse");

    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &doc))
        .expect("apply");
    assert_eq!(export(&mut db), doc);
    let options = db
        .with_lifecycle_tx(|tx| datei_store_build::ir::image_viewer::project_options(tx.conn()))
        .expect("read");
    assert_eq!(
        options,
        ViewerOptions {
            home_fit: Some(HomeFit::Height),
            animation_time: Some(0.5),
            navigator: Some(true),
            ..ViewerOptions::default()
        }
    );
}

#[test]
fn test_project_image_viewer_unknown_key_is_refused() {
    let (_dir, mut db, _) = seed();
    let mut doc = export(&mut db);
    doc.project.image_viewer = Some(project_table("zoom_to_fit = true\n"));
    let err = config_doc::validate_definitions(&doc).unwrap_err();
    let message = invalid_config(&err);
    assert!(
        message.contains("project.image_viewer") && message.contains("zoom_to_fit"),
        "{message}"
    );
}

#[test]
fn test_project_image_viewer_min_above_max_is_refused() {
    let (_dir, mut db, _) = seed();
    let mut doc = export(&mut db);
    doc.project.image_viewer = Some(project_table("min_zoom_image_ratio = 0.8\nmax_zoom_pixel_ratio = 0.5\n"));
    let err = db
        .with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &doc))
        .unwrap_err();
    let message = invalid_config(&err);
    assert!(
        message.contains("project.image_viewer") && message.contains("min_zoom_image_ratio"),
        "{message}"
    );
}

#[test]
fn test_applying_a_document_without_project_image_viewer_clears_the_stored_options() {
    let (_dir, mut db, _) = seed();
    let mut doc = export(&mut db);
    doc.project.image_viewer = Some(project_table("navigator = false\n"));
    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &doc))
        .expect("apply with options");
    doc.project.image_viewer = None;
    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &doc))
        .expect("apply without");
    let stored = db
        .with_lifecycle_tx(|tx| datei_store_build::ir::image_viewer::stored_project_options(tx.conn()))
        .expect("read");
    assert_eq!(stored, None);
}

/// A table of the view whose one cell paints `value`.
fn table_painting(value: &str) -> config_doc::DtTableDoc {
    use datei_store_build::ir::dt_tables::{DtCellDef, DtRowDef};
    config_doc::DtTableDoc {
        name: "pages".into(),
        containment_path: None,
        files: None,
        restrict_to_current_chunk: false,
        condition: "true".into(),
        style_json: None,
        rows: vec![DtRowDef {
            name: "pb".into(),
            picker_element: "pb".into(),
            filter_json: None,
            condition: "true".into(),
            style_json: None,
            level: None,
            cells: vec![DtCellDef {
                condition: "true".into(),
                value_json: Some(value.into()),
                style_json: None,
            }],
        }],
    }
}

#[test]
fn test_a_trigger_naming_a_viewer_of_the_view_is_accepted() {
    let (_dir, mut db, _) = seed();
    let mut doc = export(&mut db);
    doc.views[0].tables.push(table_painting(
        r#"[{"type":"iiif_image","display":"link","viewer":"facsimile"}]"#,
    ));
    config_doc::validate_definitions(&doc).expect("a viewer of the view");
}

#[test]
fn test_a_trigger_naming_a_viewer_the_view_lacks_is_refused_naming_view_and_name() {
    let (_dir, mut db, _) = seed();
    let mut doc = export(&mut db);
    doc.views[0]
        .tables
        .push(table_painting(r#"[{"type":"iiif_image","display":"link","viewer":"pages"}]"#));
    let err = config_doc::validate_definitions(&doc).unwrap_err();
    let message = invalid_config(&err);
    assert!(
        message.contains("view `reading`") && message.contains("viewer `pages`"),
        "{message}"
    );
}

#[test]
fn test_an_element_field_naming_a_viewer_the_view_lacks_is_refused() {
    let (_dir, mut db, _) = seed();
    let mut doc = export(&mut db);
    let entry = |value: &str| config_doc::ConfigEntryDoc { key: "elements.pb.iiif_image".into(), value: value.into() };
    doc.views[0].config.push(entry(r#"{"display":"link","viewer":"facsimile"}"#));
    config_doc::validate_definitions(&doc).expect("a viewer of the view");
    doc.views[0].config.push(entry(r#"{"display":"link","viewer":"nowhere"}"#));
    let err = config_doc::validate_definitions(&doc).unwrap_err();
    assert!(invalid_config(&err).contains("viewer `nowhere`"), "{err:?}");
}

#[test]
fn test_an_element_field_with_an_unbounded_height_is_refused_naming_view_and_element() {
    let (_dir, mut db, _) = seed();
    let mut doc = export(&mut db);
    doc.views[0].config.push(config_doc::ConfigEntryDoc {
        key: "elements.pb.iiif_image".into(),
        value: r#"{"display":"thumbnail","height":9000}"#.into(),
    });
    let err = config_doc::validate_definitions(&doc).unwrap_err();
    let message = invalid_config(&err);
    assert!(
        message.contains("reading") && message.contains("elements.pb.iiif_image"),
        "{message}"
    );
}

#[test]
fn test_a_band_trigger_naming_a_viewer_the_view_lacks_is_refused() {
    use datei_store_build::ir::driven_grid::DrivenBandDef;
    use datei_store_build::ir::dt_tables::DtCellDef;
    let (_dir, mut db, _) = seed();
    let mut doc = export(&mut db);
    doc.views[0].bands.push(DrivenBandDef {
        name: "images".into(),
        guard: "true".into(),
        default_cell: Some(DtCellDef {
            condition: "true".into(),
            value_json: Some(r#"[{"type":"iiif_image","display":"thumbnail","viewer":"elsewhere"}]"#.into()),
            style_json: None,
        }),
        cells: Vec::new(),
    });
    let err = config_doc::validate_definitions(&doc).unwrap_err();
    assert!(invalid_config(&err).contains("viewer `elsewhere`"), "{err:?}");
}

const PANE: &str = r#"{"name":"facsimile","place":"pane","label":"Facsimile","roles":["facsimile"]}"#;
const MODAL: &str = r#"{"name":"detail","place":"modal","label":"Detail","initial":"none"}"#;

/// The view's `view.image_viewers` entry of a document, set to `json`.
fn with_viewers(doc: &mut ConfigDoc, json: &str) {
    let key = ViewConfigKey::ViewImageViewers.to_dotted();
    doc.views[0].config.retain(|entry| entry.key != key);
    doc.views[0].config.push(config_doc::ConfigEntryDoc { key, value: json.into() });
}

fn set_viewers(db: &mut IrDb, view: ViewId, json: &str) -> Result<(), IrError> {
    db.with_lifecycle_tx(|tx| view_config::set::<String>(tx, view, &ViewConfigKey::ViewImageViewers, &json.into()))
}

#[test]
fn test_image_viewers_round_trip_through_export_and_apply() {
    let (_dir, mut db, view) = seed();
    set_viewers(
        &mut db,
        view,
        &format!(r#"[{PANE},{{"name":"detail","place":"modal","label":"Detail","initial":"none","options":{{"navigator":false}}}}]"#),
    )
    .expect("set");
    let doc = export(&mut db);
    let text = toml::to_string(&doc).expect("serialise");
    let doc = ConfigDoc::parse(&text).expect("parse");
    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &doc))
        .expect("apply");
    assert_eq!(export(&mut db), doc);

    let viewers = db
        .with_lifecycle_tx(|tx| image_viewer::resolve_image_viewers(tx.conn(), view))
        .expect("resolve");
    assert_eq!(viewers.len(), 2);
    assert_eq!(viewers[0].place, ViewerPlace::Pane);
    assert_eq!(viewers[0].roles.as_deref(), Some(&["facsimile".to_string()][..]));
    assert_eq!(viewers[0].initial, ViewerInitial::First);
    assert_eq!((viewers[1].name.as_str(), viewers[1].place), ("detail", ViewerPlace::Modal));
    assert_eq!(viewers[1].initial, ViewerInitial::Empty);
    assert_eq!(viewers[1].options.as_ref().and_then(|o| o.navigator), Some(false));
}

#[test]
fn test_image_viewers_refusals_name_the_view_and_the_viewer() {
    let (_dir, mut db, _) = seed();
    let base = export(&mut db);
    for (json, expected) in [
        (format!("[{PANE},{PANE}]"), "two viewers are named `facsimile`"),
        (
            format!(r#"[{PANE},{{"name":"second","place":"pane","label":"Second"}}]"#),
            "viewers `facsimile` and `second` are both the pane",
        ),
        (r#"[{"name":"Detail View","place":"modal","label":"D"}]"#.to_string(), "viewer name `Detail View` is invalid"),
        (r#"[{"name":"detail","place":"modal","label":" "}]"#.to_string(), "viewer `detail`: label is empty"),
        (r#"[{"name":"detail","place":"modal","label":"D","roles":[]}]"#.to_string(), "viewer `detail`: roles is empty"),
        (
            r#"[{"name":"detail","place":"modal","label":"D","options":{"min_zoom_image_ratio":3}}]"#.to_string(),
            "viewer `detail`: viewer option `min_zoom_image_ratio` (3) is above 1",
        ),
        (
            r#"[{"name":"detail","place":"modal","label":"D","options":{"min_zoom_image_ratio":0.8,"max_zoom_pixel_ratio":0.5}}]"#
                .to_string(),
            "viewer `detail`: viewer option `min_zoom_image_ratio` (0.8) is above `max_zoom_pixel_ratio`",
        ),
        (r#"[{"name":"detail","place":"grid","label":"D"}]"#.to_string(), "unknown variant `grid`"),
        (r#"[{"name":"detail","place":"modal","label":"D","zoom":2}]"#.to_string(), "unknown field `zoom`"),
        (
            r#"[{"name":"detail","place":"modal","label":"D","options":{"zoom":2}}]"#.to_string(),
            "unknown field `zoom`",
        ),
    ] {
        let mut doc = base.clone();
        with_viewers(&mut doc, &json);
        let err = config_doc::validate_definitions(&doc).unwrap_err();
        let message = invalid_config(&err);
        assert!(
            message.contains("view `reading`") && message.contains(expected),
            "{json}: {message}"
        );
    }
    let mut doc = base;
    with_viewers(&mut doc, &format!("[{PANE},{MODAL}]"));
    config_doc::validate_definitions(&doc).expect("a pane and a modal");
}

#[test]
fn test_image_viewer_options_invalid_over_the_projects_are_refused_by_every_writer() {
    let (_dir, mut db, view) = seed();
    let min_most = r#"[{"name":"detail","place":"modal","label":"D","options":{"min_zoom_image_ratio":0.8}}]"#;
    let max_half = ViewerOptions { max_zoom_pixel_ratio: Some(0.5), ..ViewerOptions::default() };

    let mut doc = export(&mut db);
    doc.project.image_viewer = Some(project_table("max_zoom_pixel_ratio = 0.5"));
    with_viewers(&mut doc, min_most);
    let err = config_doc::validate_definitions(&doc).unwrap_err();
    assert!(
        invalid_config(&err).contains("view `reading`: view.image_viewers, viewer `detail` over project.image_viewer"),
        "{err:?}"
    );

    db.with_lifecycle_tx(|tx| image_viewer::set_project_options(tx.conn(), &max_half))
        .expect("project options");
    let err = set_viewers(&mut db, view, min_most).unwrap_err();
    assert!(invalid_config(&err).contains("over project.image_viewer"), "{err:?}");

    db.with_lifecycle_tx(|tx| image_viewer::set_project_options(tx.conn(), &ViewerOptions::default()))
        .expect("clear");
    set_viewers(&mut db, view, min_most).expect("viewer options");
    let err = db
        .with_lifecycle_tx(|tx| image_viewer::set_project_options(tx.conn(), &max_half))
        .unwrap_err();
    assert!(
        invalid_config(&err).contains("viewer `detail` over project.image_viewer"),
        "{err:?}"
    );
}
