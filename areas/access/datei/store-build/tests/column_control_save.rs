//! Saving the column control's label and CSS.

use datei_store_build::ir::db::list_views_with_names_in_conn;
use datei_store_build::ir::output::{read_output_asset_in_conn, view_css_asset_name};
use datei_store_build::ir::view_config::{self, DisplayUnitKind, ViewConfigKey};
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{IrDb, IrError, ViewId};
use datei_store_build::pipeline::set_column_control;
use datei_store_build::processing::css_writer::COLUMN_CONTROL_WRITER_MARKER;
use tempfile::TempDir;

fn open_view(kind: DisplayUnitKind) -> (TempDir, IrDb, ViewId) {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    let view = db.ensure_view("driven").expect("view");
    db.with_lifecycle_tx(|tx| {
        view_config::set::<String>(tx, view, &ViewConfigKey::ViewDisplayUnitKind, &kind.as_sql().to_string())
    })
    .expect("kind");
    (dir, db, view)
}

fn processed_css(db: &mut IrDb) -> Option<String> {
    db.with_lifecycle_tx(|tx| {
        let slug = list_views_with_names_in_conn(tx.conn())?.remove(0).1;
        Ok::<_, IrError>(
            read_output_asset_in_conn(tx.conn(), &view_css_asset_name(&slug, "processed"))?
                .map(|a| String::from_utf8(a.bytes).expect("utf8")),
        )
    })
    .expect("read")
}

#[test]
fn an_empty_label_deletes_the_row_and_the_css_is_recomposed() {
    let (_dir, mut db, view) = open_view(DisplayUnitKind::FileDriven);
    let css = ".datei-driven-columns-button { color: red }";
    db.with_lifecycle_tx(|tx| set_column_control(tx, view, "Columns", css))
        .expect("save");
    assert_eq!(db.column_control_label(view).unwrap().as_deref(), Some("Columns"));

    db.with_lifecycle_tx(|tx| set_column_control(tx, view, "  ", css))
        .expect("save");
    assert_eq!(db.column_control_label(view).unwrap(), None);
    let stored: i64 = db
        .with_lifecycle_tx(|tx| {
            Ok::<_, IrError>(tx.conn().query_row(
                "SELECT COUNT(*) FROM view_config WHERE view_id = ?1 AND key = ?2",
                rusqlite::params![view.0, ViewConfigKey::ViewColumnControlLabel.to_dotted()],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(stored, 0, "the label row is deleted, not stored blank");

    let composed = processed_css(&mut db).expect("composed stylesheet");
    let after_marker = composed.split_once(COLUMN_CONTROL_WRITER_MARKER).expect("marker").1;
    assert!(after_marker.contains(css), "{composed}");

    db.with_lifecycle_tx(|tx| set_column_control(tx, view, "", "")).expect("clear");
    assert_eq!(db.column_control_css(view).unwrap(), None);
    let composed = processed_css(&mut db).expect("composed stylesheet");
    assert!(!composed.contains(css), "{composed}");
}

#[test]
fn a_view_that_is_not_file_driven_is_refused_and_nothing_is_written() {
    let (_dir, mut db, view) = open_view(DisplayUnitKind::FileBased);
    let result = db.with_lifecycle_tx(|tx| set_column_control(tx, view, "Columns", ".a {}"));
    assert!(matches!(result, Err(IrError::InvalidConfig(_))), "{result:?}");
    assert_eq!(db.column_control_label(view).unwrap(), None);
    assert_eq!(db.column_control_css(view).unwrap(), None);
    assert!(processed_css(&mut db).is_none());
}

#[test]
fn a_root_relative_url_in_the_css_is_refused_and_nothing_is_written() {
    let (_dir, mut db, view) = open_view(DisplayUnitKind::FileDriven);
    let result = db.with_lifecycle_tx(|tx| set_column_control(tx, view, "Columns", ".a { background: url(/x.png) }"));
    assert!(
        matches!(&result, Err(IrError::InvalidConfig(m)) if m.contains("url(/x.png)")),
        "{result:?}"
    );
    assert_eq!(db.column_control_label(view).unwrap(), None);
    assert_eq!(db.column_control_css(view).unwrap(), None);
}
