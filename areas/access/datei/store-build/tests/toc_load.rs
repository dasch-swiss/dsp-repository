//! TOC loader integration tests (`ir::toc`).
//!
//! A TOC declares a navigation tree over units: branches group, leaves
//! and lines link. These tests exercise the declaration's shape — the
//! nesting it preserves, the order it keeps, a leaf's own label and a
//! branch's grid.

use datei_store_build::ir::toc::TocRole::Panel;
use datei_store_build::ir::toc::{self, EntryKind, Part, SkipReason, Target, TocRow};
use datei_store_build::ir::toc_read::read_toc;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::IrDb;
use tempfile::TempDir;

/// A leaf's target; `None` on a branch or a line.
fn target(row: &TocRow) -> Option<&Target> {
    match &row.kind {
        EntryKind::Leaf(target) => Some(target),
        _ => None,
    }
}

fn setup() -> (TempDir, IrDb) {
    let dir = TempDir::new().expect("tempdir");
    let root = dir.path().join("proj");
    std::fs::create_dir_all(&root).expect("mkdir");
    let db = IrDb::open(&root.join(".tei-ir.sqlite")).expect("open");
    (dir, db)
}

/// Three levels, so "any depth" is exercised rather than asserted.
const NESTED: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<TEI xmlns="http://www.tei-c.org/ns/1.0">
  <standOff>
    <list type="toc">
      <item><list><head>Old Testament</head>
        <item><list><head>Génesis</head>
          <item corresp="bibles#GEN.1"/>
          <item corresp="bibles#GEN.2"/>
        </list></item>
        <item><list><head>Éxodo</head>
          <item corresp="bibles#EXO.1"/>
        </list></item>
      </list></item>
    </list>
  </standOff>
</TEI>"##;

#[test]
fn nesting_beyond_two_levels_survives_a_round_trip() {
    let (_tmp, mut db) = setup();
    let report = db
        .with_lifecycle_tx(|tx| toc::load(tx.conn(), "books", Panel, "books.xml", NESTED))
        .expect("load");
    let rows = db.with_lifecycle_tx(|tx| read_toc(tx.conn(), report.toc_id)).expect("read");

    let depths: Vec<i64> = rows.iter().map(|r| r.depth).collect();
    assert_eq!(depths, vec![0, 1, 2, 2, 1, 2], "a three-level declaration keeps all three");
}

#[test]
fn declaration_order_is_preserved() {
    let (_tmp, mut db) = setup();
    let report = db
        .with_lifecycle_tx(|tx| toc::load(tx.conn(), "books", Panel, "books.xml", NESTED))
        .expect("load");
    let rows = db.with_lifecycle_tx(|tx| read_toc(tx.conn(), report.toc_id)).expect("read");

    let windows: Vec<&str> = rows.iter().filter_map(|r| target(r)?.fragment.as_deref()).collect();
    assert_eq!(windows, vec!["GEN.1", "GEN.2", "EXO.1"]);
}

/// A leaf without text points, and takes its heading from what it
/// points at; a branch holds its heading and no target.
#[test]
fn a_leaf_without_text_stores_no_label_and_a_branch_no_target() {
    let (_tmp, mut db) = setup();
    let report = db
        .with_lifecycle_tx(|tx| toc::load(tx.conn(), "books", Panel, "books.xml", NESTED))
        .expect("load");
    let rows = db.with_lifecycle_tx(|tx| read_toc(tx.conn(), report.toc_id)).expect("read");

    for row in &rows {
        match target(row) {
            Some(_) => assert!(row.label.is_none(), "a leaf without text carries no label: {row:?}"),
            None => assert!(row.label.is_some(), "a branch carries its heading: {row:?}"),
        }
    }
}

#[test]
fn a_corresp_names_its_view_and_window() {
    let (_tmp, mut db) = setup();
    let report = db
        .with_lifecycle_tx(|tx| toc::load(tx.conn(), "books", Panel, "books.xml", NESTED))
        .expect("load");
    let rows = db.with_lifecycle_tx(|tx| read_toc(tx.conn(), report.toc_id)).expect("read");

    let leaf = rows
        .iter()
        .filter_map(target)
        .find(|t| t.fragment.as_deref() == Some("GEN.1"))
        .expect("the GEN.1 leaf");
    assert_eq!(leaf.view_name.as_deref(), Some("bibles"));
}

/// TEI's `#` reference syntax is never part of the id.
#[test]
fn a_bare_hash_target_names_the_window_alone() {
    let (_tmp, mut db) = setup();
    let xml = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><standOff>
      <list type="toc"><item><list><head>B</head><item corresp="#GEN.1"/></list></item></list>
    </standOff></TEI>"##;
    let report = db
        .with_lifecycle_tx(|tx| toc::load(tx.conn(), "t", Panel, "t.xml", xml))
        .expect("load");
    let rows = db.with_lifecycle_tx(|tx| read_toc(tx.conn(), report.toc_id)).expect("read");

    let leaf = rows.iter().find_map(target).expect("leaf");
    assert_eq!(leaf.fragment.as_deref(), Some("GEN.1"));
    assert_eq!(leaf.view_name, None, "no view named, none invented");
}

#[test]
fn the_report_counts_what_it_stored() {
    let (_tmp, mut db) = setup();
    let report = db
        .with_lifecycle_tx(|tx| toc::load(tx.conn(), "books", Panel, "books.xml", NESTED))
        .expect("load");
    assert_eq!(report.entries, 6);
    assert_eq!(report.leaves, 3);
    assert!(report.skipped.is_empty());
}

#[test]
fn a_leaf_text_is_its_label_and_a_grid_list_marks_its_branch() {
    let (_tmp, mut db) = setup();
    let xml = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><standOff>
      <list type="toc">
        <item><list rend="grid"><head> Génesis </head>
          <item corresp="bibles#GEN.1"> 1 </item>
          <item corresp="bibles#GEN.2"/>
        </list></item>
        <item><list><head>Éxodo</head><item corresp="bibles#EXO.1"/></list></item>
      </list>
    </standOff></TEI>"##;
    let report = db
        .with_lifecycle_tx(|tx| toc::load(tx.conn(), "t", Panel, "t.xml", xml))
        .expect("load");
    let rows = db.with_lifecycle_tx(|tx| read_toc(tx.conn(), report.toc_id)).expect("read");

    let labels: Vec<Option<&str>> = rows.iter().map(|r| r.label.as_deref()).collect();
    assert_eq!(labels, vec![Some("Génesis"), Some("1"), None, Some("Éxodo"), None]);
    let grids: Vec<bool> = rows.iter().map(|r| r.grid).collect();
    assert_eq!(grids, vec![true, false, false, false, false]);
}

fn rows_of(db: &mut IrDb, xml: &str) -> (toc::LoadReport, Vec<TocRow>) {
    let report = db
        .with_lifecycle_tx(|tx| toc::load(tx.conn(), "t", Panel, "t.xml", xml))
        .expect("load");
    let rows = db.with_lifecycle_tx(|tx| read_toc(tx.conn(), report.toc_id)).expect("read");
    (report, rows)
}

fn wrapped(items: &str) -> String {
    format!(r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><standOff><list type="toc">{items}</list></standOff></TEI>"##)
}

#[test]
fn a_value_without_a_fragment_names_the_view() {
    let (_tmp, mut db) = setup();
    let (_, rows) = rows_of(
        &mut db,
        &wrapped(r#"<item corresp=" werk ">Werk</item><item corresp="werk#"/>"#),
    );
    let targets: Vec<&Target> = rows.iter().filter_map(target).collect();
    let view = Target { view_name: Some("werk".to_string()), fragment: None };
    assert_eq!(targets, vec![&view, &view]);
}

#[test]
fn an_empty_corresp_is_skipped_as_empty() {
    let (_tmp, mut db) = setup();
    let (report, rows) = rows_of(&mut db, &wrapped(r#"<item corresp="  ">x</item>"#));
    assert!(rows.is_empty());
    assert_eq!(report.skipped[0].reason, SkipReason::Empty);
}

#[test]
fn an_item_of_text_and_refs_is_a_line_in_order() {
    let (_tmp, mut db) = setup();
    let (report, rows) = rows_of(
        &mut db,
        &wrapped(
            r#"<item><ref target="prosa">Prosa</ref> --
               <ref target="zusaetze"> [Zusätze] </ref><ref target="v#n1"/></item>"#,
        ),
    );
    let link = |view: &str, fragment: Option<&str>, label: Option<&str>| Part::Link {
        target: Target {
            view_name: Some(view.to_string()),
            fragment: fragment.map(str::to_string),
        },
        label: label.map(str::to_string),
    };
    assert_eq!(
        rows[0].kind,
        EntryKind::Line(vec![
            link("prosa", None, Some("Prosa")),
            Part::Text("--".to_string()),
            link("zusaetze", None, Some("[Zusätze]")),
            link("v", Some("n1"), None),
        ])
    );
    assert_eq!(report.leaves, 0, "a line is not a leaf");
}

#[test]
fn other_markup_in_a_line_and_a_ref_without_a_target_are_reported() {
    let (_tmp, mut db) = setup();
    let (report, rows) = rows_of(
        &mut db,
        &wrapped(r#"<item><hi>x</hi><ref>y</ref><ref target="w">W</ref></item>"#),
    );
    assert_eq!(rows.len(), 1, "the line keeps its link");
    let reasons: Vec<SkipReason> = report.skipped.iter().map(|s| s.reason).collect();
    assert_eq!(reasons, vec![SkipReason::MarkupInLabel, SkipReason::Empty]);
}

#[test]
fn an_item_of_text_alone_is_empty() {
    let (_tmp, mut db) = setup();
    let (report, rows) = rows_of(&mut db, &wrapped("<item>just text</item>"));
    assert!(rows.is_empty());
    assert_eq!(report.skipped[0].reason, SkipReason::Empty);
}

#[test]
fn a_landing_toc_replaces_the_landing_toc_of_another_name() {
    let (_tmp, mut db) = setup();
    let xml = wrapped(r#"<item corresp="werk"/>"#);
    db.with_lifecycle_tx(|tx| {
        toc::load(tx.conn(), "panel", Panel, "p.xml", &xml)?;
        toc::load(tx.conn(), "first", toc::TocRole::Landing, "a.xml", &xml)?;
        toc::load(tx.conn(), "second", toc::TocRole::Landing, "b.xml", &xml)
    })
    .expect("load");
    let (names, landing) = db
        .with_lifecycle_tx(|tx| {
            let names: Vec<String> = toc::list_tocs(tx.conn())?.into_iter().map(|(_, name)| name).collect();
            Ok((names, toc::landing_toc(tx.conn())?))
        })
        .expect("read");
    assert_eq!(names, vec!["panel", "second"]);
    let second = db.with_lifecycle_tx(|tx| Ok(toc::list_tocs(tx.conn())?[1].0)).expect("id");
    assert_eq!(landing, Some(second));
}
