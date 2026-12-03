//! A view's chunking and unit model.
//!
//! Every `views` insert writes the kind and the chunking, so a view never
//! exists without them. `file_based` divides its files per file (`split`),
//! by one container definition (`container`), or not at all (`none`); the
//! unit model follows from the kind and the chunking.

use datei_store_build::ir::container::ContainerDef;
use datei_store_build::ir::types::{SlotPickerAttribute, SlotPickerAttributeOp};
use datei_store_build::ir::view_config::{self, Chunking, DisplayUnitKind, UnitModel, ViewConfigKey};
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{IrDb, IrError, ViewId};

fn set(db: &mut IrDb, view: ViewId, key: ViewConfigKey, value: &str) {
    db.with_lifecycle_tx(|tx| view_config::set::<String>(tx, view, &key, &value.to_string()))
        .unwrap();
}

#[test]
fn a_view_inserted_through_ensure_view_is_file_based_and_split() {
    let mut db = IrDb::open_in_memory().unwrap();
    let view = db.ensure_view("v").unwrap();
    assert_eq!(db.display_unit_kind(view).unwrap(), DisplayUnitKind::FileBased);
    assert_eq!(db.chunking(view).unwrap(), Chunking::Split);
    assert_eq!(db.unit_model(view).unwrap(), UnitModel::Chunks);
}

#[test]
fn a_view_inserted_with_a_name_is_file_based_and_split() {
    // The insert the creation handler, restore and the server use.
    let mut db = IrDb::open_in_memory().unwrap();
    let view = db
        .with_lifecycle_tx(|tx| {
            datei_store_build::ir::db::ensure_view_with_name_in_conn(tx.conn(), "chapters", "Chapters")
        })
        .unwrap();
    assert_eq!(db.display_unit_kind(view).unwrap(), DisplayUnitKind::FileBased);
    assert_eq!(db.chunking(view).unwrap(), Chunking::Split);
}

#[test]
fn a_container_view_without_a_definition_has_none_yet() {
    let mut db = IrDb::open_in_memory().unwrap();
    let view = db.ensure_view("v").unwrap();
    set(&mut db, view, ViewConfigKey::ViewChunking, "container");
    assert_eq!(db.chunking(view).unwrap(), Chunking::Container(None));
    assert_eq!(db.unit_model(view).unwrap(), UnitModel::Chunks);
}

#[test]
fn a_container_view_resolves_its_definition() {
    let mut db = IrDb::open_in_memory().unwrap();
    let view = db.ensure_view("v").unwrap();
    set(&mut db, view, ViewConfigKey::ViewChunking, "container");
    set(&mut db, view, ViewConfigKey::ContainerElement, "div");
    set(
        &mut db,
        view,
        ViewConfigKey::ContainerFilterJson,
        r#"[{"op":"eq","attr":"type","value":"chapter"}]"#,
    );
    assert_eq!(
        db.chunking(view).unwrap(),
        Chunking::Container(Some(ContainerDef {
            element: "div".into(),
            filter: vec![SlotPickerAttribute {
                attr: "type".into(),
                op: SlotPickerAttributeOp::Eq,
                value: Some("chapter".into()),
            }],
        }))
    );
}

#[test]
fn a_view_with_no_chunking_is_one_whole_unit() {
    let mut db = IrDb::open_in_memory().unwrap();
    let view = db.ensure_view("v").unwrap();
    set(&mut db, view, ViewConfigKey::ViewChunking, "none");
    assert_eq!(db.chunking(view).unwrap(), Chunking::None);
    assert_eq!(db.unit_model(view).unwrap(), UnitModel::Whole);
}

#[test]
fn a_file_driven_view_pages_driven_windows() {
    let mut db = IrDb::open_in_memory().unwrap();
    let driven = db.ensure_view("d").unwrap();
    set(&mut db, driven, ViewConfigKey::ViewDisplayUnitKind, "file_driven");
    assert_eq!(db.unit_model(driven).unwrap(), UnitModel::DrivenWindows);
}

#[test]
fn an_unknown_chunking_is_an_error() {
    let mut db = IrDb::open_in_memory().unwrap();
    let view = db.ensure_view("v").unwrap();
    set(&mut db, view, ViewConfigKey::ViewChunking, "per_chapter");
    assert!(matches!(db.chunking(view), Err(IrError::InvalidConfig(_))));
}

/// A `file_based` view whose chunking row is gone does not resolve: no
/// chunking is guessed for it, and neither is its unit model.
#[test]
fn a_view_without_its_chunking_row_fails_to_resolve() {
    let mut db = IrDb::open_in_memory().unwrap();
    let view = db.ensure_view("v").unwrap();
    db.with_lifecycle_tx(|tx| view_config::delete(tx, view, &ViewConfigKey::ViewChunking))
        .unwrap();
    assert!(matches!(db.chunking(view), Err(IrError::InvalidConfig(_))));
    assert!(matches!(db.unit_model(view), Err(IrError::InvalidConfig(_))));
}

/// An unknown kind is an error, not a reading as `file_based`.
#[test]
fn an_unknown_kind_is_an_error() {
    let mut db = IrDb::open_in_memory().unwrap();
    let view = db.ensure_view("v").unwrap();
    set(&mut db, view, ViewConfigKey::ViewDisplayUnitKind, "file_elsewhere");
    assert!(matches!(db.display_unit_kind(view), Err(IrError::InvalidConfig(_))));
    assert!(matches!(db.unit_model(view), Err(IrError::InvalidConfig(_))));
}
