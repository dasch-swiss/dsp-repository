//! A `file_driven` view takes its units from its driving file.
//!
//! The kind's defining property: the artefact declares the windows,
//! their order and their labels, so the unit list is a read of
//! `driven_window` rather than a derivation from configuration.

use datei_store_build::ir::view_config::{self, DisplayUnitKind, ViewConfigKey};
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{IrDb, IrError, ViewId};
use tempfile::TempDir;

fn setup() -> (TempDir, IrDb, ViewId) {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    let view = db.ensure_view("driven").expect("view");
    db.with_lifecycle_tx(|tx| {
        view_config::set::<String>(
            tx,
            view,
            &ViewConfigKey::ViewDisplayUnitKind,
            &DisplayUnitKind::FileDriven.as_sql().to_string(),
        )
    })
    .expect("set kind");
    (dir, db, view)
}

/// Windows come back in declared order, labelled by `@n`, and a window
/// with no `@n` falls back to its declared id.
#[test]
fn driven_windows_are_listed_in_declared_order_with_declared_labels() {
    let (_dir, mut db, view) = setup();
    db.with_lifecycle_tx(|tx| {
        let conn = tx.conn();
        // Inserted out of order, to prove the ORDER BY is real.
        for (id, idx, label) in [
            ("w-gen-2", 1, Some("Genesis 2")),
            ("w-gen-3", 2, None),
            ("w-gen-1", 0, Some("Genesis 1")),
        ] {
            conn.execute(
                "INSERT INTO driven_window (view_id, window_id, window_idx, label) \
                 VALUES (?1, ?2, ?3, ?4)",
                rusqlite::params![view.0, id, idx, label],
            )?;
        }
        Ok::<(), IrError>(())
    })
    .expect("insert windows");

    let units = db.list_driven_windows(view).expect("list");

    assert_eq!(
        units.iter().map(|u| u.window_id.as_str()).collect::<Vec<_>>(),
        ["w-gen-1", "w-gen-2", "w-gen-3"],
        "declared order, not insertion order"
    );
    assert_eq!(
        units.iter().map(|u| u.label.as_str()).collect::<Vec<_>>(),
        ["Genesis 1", "Genesis 2", "w-gen-3"],
        "`@n` labels the window; a window without one falls back to its id"
    );
}

/// The kind resolves through the same front door every branch reads,
/// and round-trips its stored value.
#[test]
fn the_file_driven_kind_round_trips() {
    let (_dir, db, view) = setup();
    assert_eq!(DisplayUnitKind::from_sql("file_driven").unwrap(), DisplayUnitKind::FileDriven);
    assert_eq!(DisplayUnitKind::FileDriven.as_sql(), "file_driven");
    assert_eq!(db.display_unit_kind(view).expect("resolve"), DisplayUnitKind::FileDriven);
}

/// The unit-transfer CLI refuses the kind rather than reporting a
/// success the next driving-file load would erase.
#[test]
fn bulk_unit_transfer_refuses_a_driven_view() {
    let (_dir, mut db, view) = setup();
    let err = db
        .with_lifecycle_tx(|tx| datei_store_build::ir::unit_transfer::dump(tx.conn(), view))
        .expect_err("dump must refuse a file_driven view");
    assert!(
        matches!(err, IrError::InvalidConfig(ref m) if m.contains("driving file")),
        "the refusal must name the driving file as the place to change \
         the order and labels, got: {err:?}"
    );
}
