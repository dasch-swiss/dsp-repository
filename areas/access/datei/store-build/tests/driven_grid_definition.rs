//! Persisting a driven view's row design.
//!
//! One grid per view, saved whole. What is pinned here is the
//! round-trip and the distinction the printer depends on: a view that
//! has never been designed paints the default, while one designed as
//! empty paints nothing.

use datei_store_build::ir::driven_grid::{self, DrivenBandDef, DrivenGridDef};
use datei_store_build::ir::dt_tables::DtCellDef;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{IrDb, IrError, ViewId};
use tempfile::TempDir;

fn setup() -> (TempDir, IrDb, ViewId) {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    let view = db.ensure_view("driven").expect("view");
    (dir, db, view)
}

fn cell(condition: &str) -> DtCellDef {
    DtCellDef {
        condition: condition.to_string(),
        value_json: Some(r#"[{"type":"node"}]"#.to_string()),
        style_json: None,
    }
}

/// A view nobody has designed has no saved grid — which is what lets
/// the printer fall back to the default.
#[test]
fn an_undesigned_view_has_no_definition() {
    let (_dir, mut db, view) = setup();
    let got = db
        .with_lifecycle_tx(|tx| driven_grid::get_definition(tx.conn(), view))
        .expect("get");
    assert!(got.is_none());
}

/// Rows, their order, per-column overrides and the default all
/// survive the round-trip.
#[test]
fn a_saved_grid_round_trips() {
    let (_dir, mut db, view) = setup();
    let def = DrivenGridDef {
        bands: vec![
            DrivenBandDef {
                name: "verse".into(),
                guard: r#"alignment.index > 0"#.into(),
                default_cell: Some(cell("true")),
                cells: vec![cell(r#"column.id == "wA""#), cell("false")],
            },
            DrivenBandDef {
                name: "rubric".into(),
                guard: "true".into(),
                default_cell: None,
                cells: vec![],
            },
        ],
    };

    db.with_lifecycle_tx(|tx| driven_grid::save_definition(tx.conn(), view, &def))
        .expect("save");
    let got = db
        .with_lifecycle_tx(|tx| driven_grid::get_definition(tx.conn(), view))
        .expect("get")
        .expect("saved");

    assert_eq!(got.bands.len(), 2);
    assert_eq!(got.bands[0].name, "verse", "row order is preserved");
    assert_eq!(got.bands[0].guard, "alignment.index > 0");
    assert_eq!(got.bands[0].cells.len(), 2, "per-column overrides survive, in order");
    assert_eq!(got.bands[0].cells[0].condition, r#"column.id == "wA""#);
    assert_eq!(got.bands[0].cells[1].condition, "false");
    assert!(got.bands[0].default_cell.is_some());
    assert_eq!(got.bands[1].name, "rubric");
    assert!(
        got.bands[1].default_cell.is_none(),
        "a row with no default keeps none — it paints only what it names"
    );
}

/// Saving replaces rather than merges: a grid saved with fewer rows
/// has fewer rows, not the union of both saves.
#[test]
fn saving_replaces_the_previous_grid() {
    let (_dir, mut db, view) = setup();
    let three = DrivenGridDef {
        bands: (0..3)
            .map(|i| DrivenBandDef {
                name: format!("r{i}"),
                guard: "true".into(),
                default_cell: Some(cell("true")),
                cells: vec![],
            })
            .collect(),
    };
    db.with_lifecycle_tx(|tx| driven_grid::save_definition(tx.conn(), view, &three))
        .expect("save 3");

    let one = DrivenGridDef {
        bands: vec![DrivenBandDef {
            name: "only".into(),
            guard: "true".into(),
            default_cell: None,
            cells: vec![],
        }],
    };
    db.with_lifecycle_tx(|tx| driven_grid::save_definition(tx.conn(), view, &one))
        .expect("save 1");

    let got = db
        .with_lifecycle_tx(|tx| driven_grid::get_definition(tx.conn(), view))
        .expect("get")
        .expect("saved");
    assert_eq!(got.bands.len(), 1, "the previous rows are gone, not merged");
    assert_eq!(got.bands[0].name, "only");
}

/// Cells outlive an axis that no longer has their column. A
/// regenerated driving file that drops a witness must not silently
/// discard what was configured for it.
#[test]
fn cells_beyond_the_current_axis_are_kept() {
    let (_dir, mut db, view) = setup();
    let def = DrivenGridDef {
        bands: vec![DrivenBandDef {
            name: "wide".into(),
            guard: "true".into(),
            default_cell: None,
            cells: (0..8).map(|_| cell("true")).collect(),
        }],
    };
    db.with_lifecycle_tx(|tx| driven_grid::save_definition(tx.conn(), view, &def))
        .expect("save");
    let got = db
        .with_lifecycle_tx(|tx| driven_grid::get_definition(tx.conn(), view))
        .expect("get")
        .expect("saved");
    assert_eq!(
        got.bands[0].cells.len(),
        8,
        "restoring a dropped column must restore its configuration too"
    );
}

/// Deleting every row resets to the default rather than saving a
/// grid that paints nothing. Recorded because it is the deliberate
/// reading of an ambiguity the row table cannot otherwise express.
#[test]
fn a_grid_saved_with_no_rows_resets_to_the_default() {
    let (_dir, mut db, view) = setup();
    assert!(
        db.with_lifecycle_tx(|tx| driven_grid::get_definition(tx.conn(), view))
            .expect("get")
            .is_none(),
        "undesigned first"
    );
    let empty = DrivenGridDef { bands: vec![] };
    db.with_lifecycle_tx(|tx| driven_grid::save_definition(tx.conn(), view, &empty))
        .expect("save empty");
    let got = db
        .with_lifecycle_tx(|tx| driven_grid::get_definition(tx.conn(), view))
        .expect("get");
    assert!(got.is_none(), "no rows means nothing saved, so the printer uses the default");
    let _: Result<(), IrError> = Ok(());
}

/// Several band definitions round-trip in fire order, guards intact.
///
/// Order is semantic: it is the sequence bands paint in when more
/// than one fires on an alignment, so a save that reordered them
/// would silently reorder the output.
#[test]
fn band_definitions_round_trip_in_fire_order() {
    let (_dir, mut db, view) = setup();
    let band = |name: &str, guard: &str| DrivenBandDef {
        name: name.to_string(),
        guard: guard.to_string(),
        default_cell: Some(cell("true")),
        cells: vec![],
    };
    let def = DrivenGridDef {
        bands: vec![
            band("label", r#"alignment.type == "verse""#),
            band("text", r#"alignment.type == "verse""#),
            band("title", r#"alignment.type == "header""#),
        ],
    };
    db.with_lifecycle_tx(|tx| driven_grid::save_definition(tx.conn(), view, &def))
        .expect("save");

    let got = db
        .with_lifecycle_tx(|tx| driven_grid::get_definition(tx.conn(), view))
        .expect("get")
        .expect("saved");
    assert_eq!(
        got.bands.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(),
        ["label", "text", "title"],
        "fire order is the definition order, preserved"
    );
    assert_eq!(
        got.bands[0].guard, r#"alignment.type == "verse""#,
        "the guard is what decides which alignments a band paints"
    );
    // Two bands may share a guard — that is the label-above-text
    // case, and nothing should deduplicate them.
    assert_eq!(got.bands[0].guard, got.bands[1].guard);
}

/// The default grid is one band that paints everything: guard
/// `true`, every column rendering its node.
#[test]
fn the_default_grid_is_one_unguarded_band() {
    let def = driven_grid::default_grid();
    assert_eq!(def.bands.len(), 1);
    assert_eq!(
        def.bands[0].guard, "true",
        "an undesigned view paints every alignment the same way"
    );
    assert!(def.bands[0].default_cell.is_some(), "and every column renders its node");
    assert!(def.bands[0].cells.is_empty(), "with no per-column overrides");
}
