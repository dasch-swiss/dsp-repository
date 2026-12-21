//! The file-driven layout is seeded, not built in.
//!
//! A file-driven view is defined by its columns standing side by side, but
//! the printer emits no styling — so without a rule the witnesses
//! stack and the view reads as broken. The layout is therefore
//! seeded as ordinary Layer-2 rows: listed with the view's edited styles,
//! editable, deletable. That is the same contract every other preset
//! keeps, and the reason this is not a line in `driven_printer.rs`.

use datei_store_build::ir::edited_css_seed::{seed_file_driven_layout_rows, FILE_DRIVEN_LAYOUT_GROUP};
use datei_store_build::ir::view_config::{self, DisplayUnitKind, ViewConfigKey};
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{view_edited_styles, IrDb, IrError, ViewId};
use tempfile::TempDir;

/// Three witnesses, one window.
const DRIVING: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<TEI xmlns="http://www.tei-c.org/ns/1.0" xml:id="d">
  <teiHeader><fileDesc>
    <titleStmt><title>D</title></titleStmt>
    <sourceDesc><listWit>
      <witness xml:id="wA"><abbr>A</abbr></witness>
      <witness xml:id="wB"><abbr>B</abbr></witness>
      <witness xml:id="wC"><abbr>C</abbr></witness>
    </listWit></sourceDesc>
  </fileDesc></teiHeader>
  <standOff>
    <linkGrp type="alignment" xml:id="w1" domains="#wA #wB #wC">
      <link xml:id="w1.1" target="a.xml#p1 b.xml#p1 c.xml#p1"/>
    </linkGrp>
  </standOff>
</TEI>"##;

fn seed() -> (TempDir, IrDb, ViewId) {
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
    .expect("kind");
    db.with_lifecycle_tx(|tx| datei_store_build::ir::driving_file::load(tx.conn(), view, "d.xml", DRIVING))
        .expect("load");
    (dir, db, view)
}

fn rows(db: &mut IrDb, view: ViewId) -> Vec<(String, String)> {
    db.with_lifecycle_tx(|tx| {
        Ok::<_, IrError>(
            view_edited_styles::list_for_element(tx.conn(), view, FILE_DRIVEN_LAYOUT_GROUP)?
                .into_iter()
                .map(|r| (r.selector, r.css_body))
                .collect::<Vec<_>>(),
        )
    })
    .expect("list")
}

/// The seeded rows are ordinary editable Layer-2 rows, and the track
/// lists repeat the printer's `--datei-driven-columns`.
#[test]
fn the_layout_is_seeded_as_editable_rows_with_tracks_from_the_custom_property() {
    let (_dir, mut db, view) = seed();
    db.with_lifecycle_tx(|tx| seed_file_driven_layout_rows(tx.conn(), view))
        .expect("seed");

    let seeded = rows(&mut db, view);
    assert_eq!(
        seeded.len(),
        8,
        "body, column, cell, container, heading row, heading, the \
         column pin and the hiding rule: {seeded:?}"
    );

    let body_rule = seeded
        .iter()
        .find(|(sel, _)| sel == ".datei-driven-body")
        .expect(".datei-driven-body rule");
    assert!(
        body_rule.1.contains("repeat(var(--datei-driven-columns), minmax(0, 1fr))"),
        "tracks come from the custom property: {}",
        body_rule.1
    );
    assert!(
        seeded.iter().all(|(_, body)| !body.contains("repeat(3")),
        "no row hard-codes a track count: {seeded:?}"
    );
    assert!(body_rule.1.contains("display: grid"));
    assert!(body_rule.1.contains("grid-auto-flow: row dense"));
}

/// What lines the columns up: each column hands its cells to the body
/// grid and one rule pins every cell to the track its column names. The
/// one row an operator edits to let the witnesses flow instead is
/// `.datei-driven-col`.
#[test]
fn the_columns_line_up_by_pinning_each_cell_to_its_columns_track() {
    let (_dir, mut db, view) = seed();
    db.with_lifecycle_tx(|tx| seed_file_driven_layout_rows(tx.conn(), view))
        .expect("seed");
    let seeded = rows(&mut db, view);

    let column = seeded
        .iter()
        .find(|(sel, _)| sel == ".datei-driven-col")
        .expect(".datei-driven-col rule");
    assert!(column.1.contains("display: contents"), "{column:?}");

    let pins: Vec<(&str, &str)> = seeded
        .iter()
        .filter(|(sel, _)| sel.contains(".datei-driven-col > .datei-driven-cell"))
        .map(|(sel, body)| (sel.as_str(), body.as_str()))
        .collect();
    assert_eq!(
        pins,
        vec![(
            ":where(.datei-driven-col > .datei-driven-cell)",
            "grid-column: var(--datei-driven-col, auto);"
        )],
        "one rule, at zero specificity so a band rule wins"
    );
}

/// A hidden column or heading takes no space.
#[test]
fn hidden_columns_and_headings_are_not_displayed() {
    let (_dir, mut db, view) = seed();
    db.with_lifecycle_tx(|tx| seed_file_driven_layout_rows(tx.conn(), view))
        .expect("seed");
    let seeded = rows(&mut db, view);

    let hiding: Vec<(&str, &str)> = seeded
        .iter()
        .filter(|(sel, _)| sel.contains("[hidden]"))
        .map(|(sel, body)| (sel.as_str(), body.as_str()))
        .collect();
    assert_eq!(
        hiding,
        vec![(
            ".datei-driven-col[hidden], .datei-driven-col-head[hidden]",
            "display: none !important;"
        )]
    );
}

/// The heading row uses the same tracks as the body.
#[test]
fn the_heading_row_uses_the_same_tracks_as_the_body() {
    let (_tmp, mut db, view) = seed();
    db.with_lifecycle_tx(|tx| seed_file_driven_layout_rows(tx.conn(), view))
        .expect("seed");
    let seeded = rows(&mut db, view);

    let head = seeded
        .iter()
        .find(|(sel, _)| sel == ".datei-driven-head")
        .expect("heading rule");
    assert!(
        head.1.contains("repeat(var(--datei-driven-columns), minmax(0, 1fr))"),
        "{head:?}"
    );
}

/// Nothing per-column is seeded, so a re-load that adds a witness adds
/// no row; the body rule keeps reading the custom property.
#[test]
fn a_fourth_witness_adds_no_row_and_the_body_rule_still_uses_the_property() {
    let (_dir, mut db, view) = seed();
    db.with_lifecycle_tx(|tx| seed_file_driven_layout_rows(tx.conn(), view))
        .expect("seed");
    let before = rows(&mut db, view);
    let four = DRIVING
        .replace(
            r#"<witness xml:id="wC"><abbr>C</abbr></witness>"#,
            r#"<witness xml:id="wC"><abbr>C</abbr></witness>
      <witness xml:id="wD"><abbr>D</abbr></witness>"#,
        )
        .replace("#wA #wB #wC", "#wA #wB #wC #wD")
        .replace("a.xml#p1 b.xml#p1 c.xml#p1", "a.xml#p1 b.xml#p1 c.xml#p1 d.xml#p1");
    db.with_lifecycle_tx(|tx| datei_store_build::ir::driving_file::load(tx.conn(), view, "d.xml", &four))
        .expect("reload");
    db.with_lifecycle_tx(|tx| seed_file_driven_layout_rows(tx.conn(), view))
        .expect("re-seed");

    let seeded = rows(&mut db, view);
    assert_eq!(seeded, before, "no row added or changed");
    let body = seeded
        .iter()
        .find(|(sel, _)| sel == ".datei-driven-body")
        .expect(".datei-driven-body rule");
    assert!(
        body.1.contains("repeat(var(--datei-driven-columns), minmax(0, 1fr))"),
        "{body:?}"
    );
}

/// Seeding twice does not duplicate: a re-load must not stack rules.
#[test]
fn seeding_is_idempotent() {
    let (_dir, mut db, view) = seed();
    for _ in 0..3 {
        db.with_lifecycle_tx(|tx| seed_file_driven_layout_rows(tx.conn(), view))
            .expect("seed");
    }
    assert_eq!(rows(&mut db, view).len(), 8, "no duplicates across re-seeds");
}

/// The point of seeding rather than hardcoding: an operator's edit is
/// theirs. A re-seed must not overwrite it.
#[test]
fn an_edited_rule_survives_a_reseed() {
    let (_dir, mut db, view) = seed();
    db.with_lifecycle_tx(|tx| seed_file_driven_layout_rows(tx.conn(), view))
        .expect("seed");

    // The operator lets the columns flow.
    db.with_lifecycle_tx(|tx| {
        tx.conn().execute(
            "UPDATE view_edited_styles SET css_body = 'display: block;' \
             WHERE view_id = ?1 AND selector = '.datei-driven-col'",
            rusqlite::params![view.0],
        )?;
        Ok::<(), IrError>(())
    })
    .expect("edit");

    db.with_lifecycle_tx(|tx| seed_file_driven_layout_rows(tx.conn(), view))
        .expect("re-seed");

    let after = rows(&mut db, view);
    let column = after
        .iter()
        .find(|(sel, _)| sel == ".datei-driven-col")
        .expect(".datei-driven-col rule");
    assert_eq!(
        column.1, "display: block;",
        "a re-seed must not overwrite what the operator wrote"
    );
    assert_eq!(after.len(), 8, "nor add a second copy");
}

/// Deleting the rules is allowed — the layout is the operator's to
/// remove, which is what "editable" has to mean.
#[test]
fn the_rules_can_be_deleted_outright() {
    let (_dir, mut db, view) = seed();
    db.with_lifecycle_tx(|tx| seed_file_driven_layout_rows(tx.conn(), view))
        .expect("seed");
    db.with_lifecycle_tx(|tx| {
        tx.conn().execute(
            "DELETE FROM view_edited_styles WHERE view_id = ?1 AND element = ?2",
            rusqlite::params![view.0, FILE_DRIVEN_LAYOUT_GROUP],
        )?;
        Ok::<(), IrError>(())
    })
    .expect("delete");
    assert!(rows(&mut db, view).is_empty());
}

// ---------------------------------------------------------------------------
// The column flow: a choice over the `.datei-driven-col` rule
// ---------------------------------------------------------------------------

use datei_store_build::ir::edited_css_seed::{column_flow, set_column_flow, ColumnFlow};

fn flow(db: &mut IrDb, view: ViewId) -> Option<ColumnFlow> {
    db.with_lifecycle_tx(|tx| column_flow(tx.conn(), view)).expect("read flow")
}

fn set_body(db: &mut IrDb, view: ViewId, body: &str) {
    db.with_lifecycle_tx(|tx| {
        tx.conn().execute(
            "UPDATE view_edited_styles SET css_body = ?2 \
             WHERE view_id = ?1 AND selector = '.datei-driven-col'",
            rusqlite::params![view.0, body],
        )?;
        Ok::<(), IrError>(())
    })
    .expect("edit");
}

/// The seeded layout is the aligned choice.
#[test]
fn a_seeded_view_reads_as_aligned() {
    let (_dir, mut db, view) = seed();
    db.with_lifecycle_tx(|tx| seed_file_driven_layout_rows(tx.conn(), view))
        .expect("seed");
    assert_eq!(flow(&mut db, view), Some(ColumnFlow::Aligned));
}

/// Choosing writes the rule's body, and the rule is what reads back.
#[test]
fn choosing_free_flow_rewrites_the_column_rule() {
    let (_dir, mut db, view) = seed();
    db.with_lifecycle_tx(|tx| seed_file_driven_layout_rows(tx.conn(), view))
        .expect("seed");
    db.with_lifecycle_tx(|tx| set_column_flow(tx.conn(), view, ColumnFlow::Free))
        .expect("set");

    assert_eq!(flow(&mut db, view), Some(ColumnFlow::Free));
    let column = rows(&mut db, view)
        .into_iter()
        .find(|(sel, _)| sel == ".datei-driven-col")
        .expect(".datei-driven-col rule");
    assert_eq!(column.1, ColumnFlow::Free.css_body());
    assert_eq!(rows(&mut db, view).len(), 8, "rewritten, not added");
}

/// Switching the flow and back leaves the hiding rule in place.
#[test]
fn the_hiding_rule_survives_a_flow_round_trip() {
    let (_dir, mut db, view) = seed();
    db.with_lifecycle_tx(|tx| seed_file_driven_layout_rows(tx.conn(), view))
        .expect("seed");
    for flow in [ColumnFlow::Free, ColumnFlow::Aligned] {
        db.with_lifecycle_tx(|tx| set_column_flow(tx.conn(), view, flow)).expect("set");
    }
    let hiding: Vec<(String, String)> = rows(&mut db, view)
        .into_iter()
        .filter(|(sel, _)| sel.contains("[hidden]"))
        .collect();
    assert_eq!(
        hiding,
        vec![(
            ".datei-driven-col[hidden], .datei-driven-col-head[hidden]".to_string(),
            "display: none !important;".to_string()
        )]
    );
}

/// An operator's own body is neither choice, so neither is claimed.
#[test]
fn an_edited_column_rule_reads_as_no_choice() {
    let (_dir, mut db, view) = seed();
    db.with_lifecycle_tx(|tx| seed_file_driven_layout_rows(tx.conn(), view))
        .expect("seed");
    set_body(&mut db, view, "display: flex; gap: 2rem;");
    assert_eq!(flow(&mut db, view), None);

    // And choosing overwrites it — the choice is an edit of that rule.
    db.with_lifecycle_tx(|tx| set_column_flow(tx.conn(), view, ColumnFlow::Aligned))
        .expect("set");
    assert_eq!(flow(&mut db, view), Some(ColumnFlow::Aligned));
}

/// A deleted rule reads as no choice, and choosing adds it back.
#[test]
fn choosing_a_flow_restores_a_deleted_column_rule() {
    let (_dir, mut db, view) = seed();
    db.with_lifecycle_tx(|tx| seed_file_driven_layout_rows(tx.conn(), view))
        .expect("seed");
    db.with_lifecycle_tx(|tx| {
        tx.conn().execute(
            "DELETE FROM view_edited_styles WHERE view_id = ?1 AND selector = '.datei-driven-col'",
            rusqlite::params![view.0],
        )?;
        Ok::<(), IrError>(())
    })
    .expect("delete");
    assert_eq!(flow(&mut db, view), None);

    db.with_lifecycle_tx(|tx| set_column_flow(tx.conn(), view, ColumnFlow::Free))
        .expect("set");
    assert_eq!(flow(&mut db, view), Some(ColumnFlow::Free));
}

/// Two copies of the rule that disagree have no one answer; choosing
/// writes both, so the cascade cannot keep the other.
#[test]
fn copies_of_the_column_rule_that_disagree_read_as_no_choice() {
    let (_dir, mut db, view) = seed();
    db.with_lifecycle_tx(|tx| seed_file_driven_layout_rows(tx.conn(), view))
        .expect("seed");
    db.with_lifecycle_tx(|tx| {
        let next = view_edited_styles::max_order_for_element(tx.conn(), view, FILE_DRIVEN_LAYOUT_GROUP)?;
        view_edited_styles::insert(
            tx.conn(),
            view,
            FILE_DRIVEN_LAYOUT_GROUP,
            ".datei-driven-col",
            next + 1,
            ColumnFlow::Free.css_body(),
            None,
        )
    })
    .expect("second copy");
    assert_eq!(flow(&mut db, view), None);

    db.with_lifecycle_tx(|tx| set_column_flow(tx.conn(), view, ColumnFlow::Free))
        .expect("set");
    assert_eq!(flow(&mut db, view), Some(ColumnFlow::Free));
}
