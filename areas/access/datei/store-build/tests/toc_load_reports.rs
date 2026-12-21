//! What a TOC load could not store, and how a reload behaves.
//!
//! Permissive, never silent: a construct the loader cannot use is
//! recorded and the rest of the declaration still loads. The record is
//! persisted rather than returned only in the load response, so the
//! operator still sees it after a reload.

use datei_store_build::ir::toc::{self, SkipReason};
use datei_store_build::ir::toc_read::read_toc;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::IrDb;
use tempfile::TempDir;

fn setup() -> (TempDir, IrDb) {
    let dir = TempDir::new().expect("tempdir");
    let root = dir.path().join("proj");
    std::fs::create_dir_all(&root).expect("mkdir");
    let db = IrDb::open(&root.join(".tei-ir.sqlite")).expect("open");
    (dir, db)
}

/// One usable leaf, one item that declares nothing, one foreign child.
const WITH_FAULTS: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><standOff>
  <list type="toc">
    <item><list><head>Génesis</head>
      <item corresp="bibles#GEN.1"/>
      <item/>
      <label>stray</label>
      <item corresp="bibles#GEN.2"/>
    </list></item>
  </list>
</standOff></TEI>"##;

#[test]
fn an_item_declaring_nothing_is_reported_and_the_rest_still_loads() {
    let (_tmp, mut db) = setup();
    let report = db
        .with_lifecycle_tx(|tx| {
            toc::load(tx.conn(), "t", datei_store_build::ir::toc::TocRole::Panel, "t.xml", WITH_FAULTS)
        })
        .expect("load");

    assert_eq!(report.leaves, 2, "both usable leaves loaded");
    let reasons: Vec<SkipReason> = report.skipped.iter().map(|s| s.reason).collect();
    assert!(reasons.contains(&SkipReason::Empty));
    assert!(reasons.contains(&SkipReason::UnexpectedChild));
}

/// The dense-order guarantee: the render pages by `entry_idx`, so a
/// skipped item must not leave a hole in it.
#[test]
fn a_skipped_item_leaves_no_gap_in_the_order() {
    let (_tmp, mut db) = setup();
    let report = db
        .with_lifecycle_tx(|tx| {
            toc::load(tx.conn(), "t", datei_store_build::ir::toc::TocRole::Panel, "t.xml", WITH_FAULTS)
        })
        .expect("load");
    let rows = db.with_lifecycle_tx(|tx| read_toc(tx.conn(), report.toc_id)).expect("read");

    assert_eq!(rows.len(), report.entries, "every stored entry is readable back");
    let windows: Vec<&str> = rows
        .iter()
        .filter_map(|r| match &r.kind {
            datei_store_build::ir::toc::EntryKind::Leaf(t) => t.fragment.as_deref(),
            _ => None,
        })
        .collect();
    assert_eq!(
        windows,
        vec!["GEN.1", "GEN.2"],
        "the skipped items are absent, the survivors adjacent"
    );
}

#[test]
fn the_skips_survive_the_load_response() {
    let (_tmp, mut db) = setup();
    let report = db
        .with_lifecycle_tx(|tx| {
            toc::load(tx.conn(), "t", datei_store_build::ir::toc::TocRole::Panel, "t.xml", WITH_FAULTS)
        })
        .expect("load");

    let stored = db
        .with_lifecycle_tx(|tx| toc::get_skips(tx.conn(), report.toc_id))
        .expect("skips");
    assert_eq!(
        stored, report.skipped,
        "the skipped list read back from the store is what the load reported"
    );
}

#[test]
fn a_reload_replaces_rather_than_accumulates() {
    let (_tmp, mut db) = setup();
    let first = db
        .with_lifecycle_tx(|tx| {
            toc::load(tx.conn(), "t", datei_store_build::ir::toc::TocRole::Panel, "t.xml", WITH_FAULTS)
        })
        .expect("load");
    let second = db
        .with_lifecycle_tx(|tx| {
            toc::load(tx.conn(), "t", datei_store_build::ir::toc::TocRole::Panel, "t.xml", WITH_FAULTS)
        })
        .expect("reload");

    assert_eq!(first.toc_id, second.toc_id, "the same TOC, reloaded");
    assert_eq!(second.entries, first.entries);
    assert_eq!(second.skipped.len(), first.skipped.len());

    let rows = db.with_lifecycle_tx(|tx| read_toc(tx.conn(), second.toc_id)).expect("read");
    assert_eq!(rows.len(), second.entries, "no duplicated rows");
}

/// A declaration replacing another under the same name loses the old
/// one entirely, rather than merging.
#[test]
fn a_reload_of_a_different_declaration_drops_the_old_entries() {
    let (_tmp, mut db) = setup();
    db.with_lifecycle_tx(|tx| {
        toc::load(tx.conn(), "t", datei_store_build::ir::toc::TocRole::Panel, "t.xml", WITH_FAULTS)
    })
    .expect("load");

    let smaller = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><standOff>
      <list type="toc"><item><list><head>Only</head><item corresp="bibles#EXO.1"/></list></item></list>
    </standOff></TEI>"##;
    let report = db
        .with_lifecycle_tx(|tx| toc::load(tx.conn(), "t", datei_store_build::ir::toc::TocRole::Panel, "t.xml", smaller))
        .expect("reload");
    let rows = db.with_lifecycle_tx(|tx| read_toc(tx.conn(), report.toc_id)).expect("read");

    let windows: Vec<&str> = rows
        .iter()
        .filter_map(|r| match &r.kind {
            datei_store_build::ir::toc::EntryKind::Leaf(t) => t.fragment.as_deref(),
            _ => None,
        })
        .collect();
    assert_eq!(windows, vec!["EXO.1"]);
    assert!(
        db.with_lifecycle_tx(|tx| toc::get_skips(tx.conn(), report.toc_id))
            .expect("skips")
            .is_empty(),
        "the previous load's skips go with its entries"
    );
}

#[test]
fn a_malformed_declaration_is_an_error_not_a_silent_empty_toc() {
    let (_tmp, mut db) = setup();
    let err = db.with_lifecycle_tx(|tx| {
        toc::load(tx.conn(), "t", datei_store_build::ir::toc::TocRole::Panel, "t.xml", "<not-xml")
    });
    assert!(err.is_err(), "unparseable XML fails the load");
}

fn load_rows(xml: &str) -> (Vec<toc::TocRow>, Vec<SkipReason>) {
    let (_tmp, mut db) = setup();
    let report = db
        .with_lifecycle_tx(|tx| toc::load(tx.conn(), "t", datei_store_build::ir::toc::TocRole::Panel, "t.xml", xml))
        .expect("load");
    let rows = db.with_lifecycle_tx(|tx| read_toc(tx.conn(), report.toc_id)).expect("read");
    (rows, report.skipped.iter().map(|s| s.reason).collect())
}

#[test]
fn a_leaf_holding_a_list_keeps_its_link_and_its_children_nest() {
    let (rows, reasons) = load_rows(
        r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><standOff><list type="toc">
          <item corresp="bibles#GEN.1">Génesis<list rend="grid"><head>Kapitel</head>
            <item corresp="bibles#GEN.2">2</item></list></item>
          <item corresp="bibles#EXO.1">1</item>
        </list></standOff></TEI>"##,
    );
    let shape: Vec<(i64, Option<&str>, bool)> = rows
        .iter()
        .map(|r| match &r.kind {
            datei_store_build::ir::toc::EntryKind::Leaf(t) => (r.depth, t.fragment.as_deref(), r.grid),
            _ => panic!("only leaves"),
        })
        .collect();
    assert_eq!(
        shape,
        [
            (0, Some("GEN.1"), true),
            (1, Some("GEN.2"), false),
            (0, Some("EXO.1"), false)
        ]
    );
    assert_eq!(rows[0].label.as_deref(), Some("Génesis"));
    assert_eq!(reasons, [SkipReason::HeadUnderLink]);
}

#[test]
fn a_line_holding_a_list_keeps_its_links_and_its_children_nest() {
    let (rows, reasons) = load_rows(
        r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><standOff><list type="toc">
          <item>Text <ref target="bibles#GEN.1">Génesis</ref><list rend="grid">
            <item corresp="bibles#GEN.2">2</item></list></item>
        </list></standOff></TEI>"##,
    );
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].depth, 0);
    assert!(rows[0].grid);
    assert!(matches!(
        &rows[0].kind,
        datei_store_build::ir::toc::EntryKind::Line(parts) if parts.len() == 2
    ));
    assert_eq!(rows[1].depth, 1);
    assert!(reasons.is_empty(), "{reasons:?}");
}

#[test]
fn the_head_reason_round_trips_through_the_stored_skip() {
    let (_tmp, mut db) = setup();
    let report = db
        .with_lifecycle_tx(|tx| {
            toc::load(
                tx.conn(),
                "t",
                datei_store_build::ir::toc::TocRole::Panel,
                "t.xml",
                r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><standOff><list type="toc">
                  <item corresp="v"><list><head>H</head><item corresp="v#a">a</item></list></item>
                </list></standOff></TEI>"##,
            )
        })
        .expect("load");
    let stored = db
        .with_lifecycle_tx(|tx| toc::get_skips(tx.conn(), report.toc_id))
        .expect("skips");
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].reason, SkipReason::HeadUnderLink);
}

#[test]
fn a_branch_without_a_heading_is_reported_and_not_stored() {
    let (rows, reasons) = load_rows(
        r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><standOff><list type="toc">
          <item><list><item corresp="bibles#GEN.1">1</item></list></item>
        </list></standOff></TEI>"##,
    );
    assert!(rows.is_empty(), "{rows:?}");
    assert_eq!(reasons, [SkipReason::NoHeading]);
}

#[test]
fn an_item_text_heads_a_list_without_a_head() {
    let (rows, reasons) = load_rows(
        r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><standOff><list type="toc">
          <item>Génesis <list rend="compact grid"><item corresp="bibles#GEN.1">1</item></list></item>
        </list></standOff></TEI>"##,
    );
    assert_eq!(rows[0].label.as_deref(), Some("Génesis"));
    assert!(rows[0].grid, "grid is one of the @rend words");
    assert!(reasons.is_empty(), "{reasons:?}");
}

#[test]
fn an_element_in_a_label_is_reported_and_its_text_left_out() {
    let (rows, reasons) = load_rows(
        r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><standOff><list type="toc">
          <item><list><head>Gé<hi>nesis</hi></head>
            <item corresp="bibles#GEN.1">1<note>fn</note></item></list></item>
        </list></standOff></TEI>"##,
    );
    let labels: Vec<Option<&str>> = rows.iter().map(|r| r.label.as_deref()).collect();
    assert_eq!(labels, [Some("Gé"), Some("1")]);
    assert_eq!(reasons, [SkipReason::MarkupInLabel, SkipReason::MarkupInLabel]);
}

#[test]
fn a_toc_list_nested_in_another_is_read_once_as_a_branch() {
    let (rows, reasons) = load_rows(
        r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><standOff><list type="toc">
          <item><list type="toc"><head>Génesis</head>
            <item corresp="bibles#GEN.1">1</item></list></item>
        </list></standOff></TEI>"##,
    );
    let shape: Vec<(i64, Option<&str>)> = rows.iter().map(|r| (r.depth, r.label.as_deref())).collect();
    assert_eq!(shape, [(0, Some("Génesis")), (1, Some("1"))]);
    assert!(reasons.is_empty(), "{reasons:?}");
}

#[test]
fn the_children_of_an_unreadable_link_load_at_its_own_depth() {
    let (_tmp, mut db) = setup();
    let xml = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><standOff>
      <list type="toc"><item><list><head>Top</head>
        <item corresp=""><list><item corresp="bibles#EXO.1"/></list></item>
      </list></item></list>
    </standOff></TEI>"##;
    let report = db
        .with_lifecycle_tx(|tx| toc::load(tx.conn(), "t", datei_store_build::ir::toc::TocRole::Panel, "t.xml", xml))
        .expect("load");
    let empty = report.skipped.iter().filter(|s| s.reason == SkipReason::Empty).count();
    assert_eq!(empty, 1, "the item is reported once: {:?}", report.skipped);
    let rows = db.with_lifecycle_tx(|tx| read_toc(tx.conn(), report.toc_id)).expect("read");
    let leaf = rows
        .iter()
        .find(|r| matches!(r.kind, datei_store_build::ir::toc::EntryKind::Leaf(_)))
        .expect("the child is stored");
    assert_eq!(leaf.depth, 1, "at the unreadable item's own depth");
}
