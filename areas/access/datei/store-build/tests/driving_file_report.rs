//! The driving-file report's read: what a file declared, how it
//! resolved, and which witnesses it depends on.

use datei_store_build::ir::driving_file_report::AlignmentKindType;
use datei_store_build::ir::view_config::{self, DisplayUnitKind, ViewConfigKey};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{driving_file_report, IrDb, ViewId};
use tempfile::TempDir;

/// Two witnesses with `<abbr>` labels; one window, two rows. Row 2's
/// second cell is a declared absence, and its first points at an
/// element that does not exist.
const DRIVING: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<TEI xmlns="http://www.tei-c.org/ns/1.0" xml:id="d">
  <teiHeader><fileDesc>
    <titleStmt><title>D</title></titleStmt>
    <sourceDesc><listWit>
      <witness xml:id="wA" n="1"><abbr>1553</abbr><bibl><title>A</title></bibl></witness>
      <witness xml:id="wB" n="2"><abbr>1611</abbr><bibl><title>B</title></bibl></witness>
    </listWit></sourceDesc>
  </fileDesc></teiHeader>
  <standOff>
    <linkGrp type="alignment" xml:id="w1" n="One" domains="#wA #wB">
      <link xml:id="w1.1" target="a.xml#p1 b.xml#p1"/>
      <link xml:id="w1.2" target="a.xml#nope #nil"/>
    </linkGrp>
  </standOff>
</TEI>"##;

const WIT_A: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><p xml:id="p1">alpha</p></body></text></TEI>"#;
const WIT_B: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><p xml:id="p1">beta</p></body></text></TEI>"#;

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
    .expect("kind");

    for (path, xml) in [("a.xml", WIT_A), ("b.xml", WIT_B)] {
        let sf = db
            .register_source_file(
                &datei_store_build::files::LogicalPath::new(path).unwrap(),
                path,
                ViewFileKind::Tei,
            )
            .expect("register");
        db.load_source_file(sf, xml, &datei_store_build::odd::conflict::ConflictMap::default())
            .expect("load");
        db.bind_view_file(view, sf, ViewFileKind::Tei, 0).expect("bind");
    }
    db.with_lifecycle_tx(|tx| datei_store_build::ir::driving_file::load(tx.conn(), view, "d.xml", DRIVING))
        .expect("load");
    (dir, db, view)
}

/// Nothing loaded reads as nothing, not as zeros.
#[test]
fn a_view_with_no_driving_file_has_no_report() {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    let view = db.ensure_view("empty").expect("view");
    let report = db
        .with_lifecycle_tx(|tx| driving_file_report::read(tx.conn(), view))
        .expect("read");
    assert!(report.is_none());
}

/// The four declared figures come from the stored grid, not from the
/// load report — so they survive a restart.
#[test]
fn the_declared_figures_are_read_back_from_the_grid() {
    let (_dir, mut db, view) = setup();
    let r = db
        .with_lifecycle_tx(|tx| driving_file_report::read(tx.conn(), view))
        .expect("read")
        .expect("loaded");

    assert_eq!(r.windows, 1);
    assert_eq!(r.columns, 2);
    assert_eq!(r.rows, 2, "two `<link>` elements");
    assert_eq!(r.ledger.cells, 4, "two rows across two columns");
    assert_eq!(r.registry.original_path, "d.xml");
}

/// The invariant the report states: resolved + absent + unresolved
/// always equals cells. Without it the ledger is readable but not
/// checkable, and a resolver that lost pointers goes unnoticed.
#[test]
fn the_ledger_accounts_for_every_declared_cell() {
    let (_dir, mut db, view) = setup();
    let r = db
        .with_lifecycle_tx(|tx| driving_file_report::read(tx.conn(), view))
        .expect("read")
        .expect("loaded");

    assert_eq!(r.ledger.resolved, 2, "both cells of row 1");
    assert_eq!(r.ledger.absent, 1, "row 2's `#nil`");
    assert_eq!(r.ledger.unresolved_total(), 1, "row 2's `#nope`");
    assert!(r.ledger.balances(), "2 + 1 + 1 must equal 4, got {:?}", r.ledger);
}

/// A declared absence is never counted as a failure — it is the
/// driving file stating this witness has nothing here.
#[test]
fn a_declared_absence_is_not_an_unresolved_pointer() {
    let (_dir, mut db, view) = setup();
    let r = db
        .with_lifecycle_tx(|tx| driving_file_report::read(tx.conn(), view))
        .expect("read")
        .expect("loaded");
    assert!(
        !r.ledger.unresolved.iter().any(|(reason, _)| reason.is_empty()),
        "an absence has no reason and must not appear among failures"
    );
    assert_eq!(r.ledger.unresolved.len(), 1, "one reason, not two");
}

/// Witnesses carry their `<abbr>` label and their axis position, so
/// the column ruler can say `c1 1553` rather than `c1 wA`.
#[test]
fn witnesses_carry_their_declared_label_and_axis_position() {
    let (_dir, mut db, view) = setup();
    let r = db
        .with_lifecycle_tx(|tx| driving_file_report::read(tx.conn(), view))
        .expect("read")
        .expect("loaded");

    assert_eq!(r.witnesses.len(), 2);
    assert_eq!(r.witnesses[0].col_id, "wA");
    assert_eq!(r.witnesses[0].label, "1553", "the `<abbr>` from the declaration, not the id");
    assert_eq!(r.witnesses[0].col_index, Some(0));
    assert_eq!(r.witnesses[1].label, "1611");
    assert_eq!(r.witnesses[1].col_index, Some(1));
}

/// The unresolved pointer is attributed to the column it sits in, so
/// the dependency list can say which witness is holding the alignment
/// up.
#[test]
fn unresolved_pointers_are_attributed_to_their_column() {
    let (_dir, mut db, view) = setup();
    let r = db
        .with_lifecycle_tx(|tx| driving_file_report::read(tx.conn(), view))
        .expect("read")
        .expect("loaded");

    let a = r.witnesses.iter().find(|w| w.col_id == "wA").expect("wA");
    let b = r.witnesses.iter().find(|w| w.col_id == "wB").expect("wB");
    assert_eq!(a.unresolved, 1, "`#nope` targets column A");
    assert_eq!(b.unresolved, 0, "B's only miss is a declared absence");
}

/// Two windows naming the same two witnesses is a two-column axis,
/// not four. `@domains` is declared per window, so the stored
/// `driven_column` rows sum to four — which is what `LoadReport.columns`
/// counts, and why the operator-facing figure is read back distinct.
///
/// Every test corpus declares one uniform `@domains`, so this
/// distinction is invisible there and needs its own fixture.
#[test]
fn the_axis_width_is_distinct_columns_not_stored_rows() {
    const TWO_WINDOWS: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<TEI xmlns="http://www.tei-c.org/ns/1.0" xml:id="d">
  <teiHeader><fileDesc>
    <titleStmt><title>D</title></titleStmt>
    <sourceDesc><listWit>
      <witness xml:id="wA"><abbr>A</abbr></witness>
      <witness xml:id="wB"><abbr>B</abbr></witness>
    </listWit></sourceDesc>
  </fileDesc></teiHeader>
  <standOff>
    <linkGrp type="alignment" xml:id="one" domains="#wA #wB">
      <link xml:id="one.1" target="a.xml#p1 b.xml#p1"/>
    </linkGrp>
    <linkGrp type="alignment" xml:id="two" domains="#wA #wB">
      <link xml:id="two.1" target="a.xml#p1 b.xml#p1"/>
    </linkGrp>
  </standOff>
</TEI>"##;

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

    let load = db
        .with_lifecycle_tx(|tx| datei_store_build::ir::driving_file::load(tx.conn(), view, "d.xml", TWO_WINDOWS))
        .expect("load");
    assert_eq!(load.columns, 4, "the load counts stored `@domains` entries, two per window");

    let r = db
        .with_lifecycle_tx(|tx| driving_file_report::read(tx.conn(), view))
        .expect("read")
        .expect("loaded");
    assert_eq!(
        r.columns, 2,
        "but the axis is two witnesses wide, and that is what the \
         operator is shown"
    );
    assert_eq!(r.witnesses.len(), 2);
}

/// A witness at a different `@domains` position in different windows.
///
/// The report's column numbers must be the positions the grid actually
/// paints. Taking each witness's smallest `sort_index` across windows
/// is a different computation from the union axis (first appearance
/// in window order), and the two disagree exactly here: window 1
/// declares `#wB #wA`, so the axis is wB, wA — while wA's smallest
/// index anywhere is 0, from the later window that declares it alone.
///
/// Getting this wrong labels two witnesses `c1` and tells the
/// operator a column layout the renderer never produces, which is the
/// one thing this table exists to rule out.
#[test]
fn a_witness_reports_the_column_the_grid_actually_paints() {
    const REORDERED: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<TEI xmlns="http://www.tei-c.org/ns/1.0" xml:id="d">
  <teiHeader><fileDesc>
    <titleStmt><title>D</title></titleStmt>
    <sourceDesc><listWit>
      <witness xml:id="wA"><abbr>A</abbr></witness>
      <witness xml:id="wB"><abbr>B</abbr></witness>
    </listWit></sourceDesc>
  </fileDesc></teiHeader>
  <standOff>
    <linkGrp type="alignment" xml:id="one" domains="#wB #wA">
      <link xml:id="one.1" target="b.xml#p1 a.xml#p1"/>
    </linkGrp>
    <linkGrp type="alignment" xml:id="two" domains="#wA">
      <link xml:id="two.1" target="a.xml#p1"/>
    </linkGrp>
  </standOff>
</TEI>"##;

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
    db.with_lifecycle_tx(|tx| datei_store_build::ir::driving_file::load(tx.conn(), view, "d.xml", REORDERED))
        .expect("load");

    // What the renderer pages by.
    let painted = db
        .with_lifecycle_tx(|tx| datei_store_build::ir::driven_grid_read::read_window(tx.conn(), view, 0))
        .expect("read")
        .expect("window one");
    let painted: Vec<&str> = painted.columns.iter().map(|c| c.col_id.as_str()).collect();
    assert_eq!(painted, ["wB", "wA"], "window one declares wB first");

    // What the report reads back must agree, position for position.
    let r = db
        .with_lifecycle_tx(|tx| driving_file_report::read(tx.conn(), view))
        .expect("read")
        .expect("loaded");
    let reported: Vec<(&str, Option<i64>)> = r.witnesses.iter().map(|w| (w.col_id.as_str(), w.col_index)).collect();
    assert_eq!(
        reported,
        [("wB", Some(0)), ("wA", Some(1))],
        "the reported column must be the painted one"
    );
    // The failure this guards against: two witnesses sharing a column.
    let mut seen: Vec<i64> = r.witnesses.iter().filter_map(|w| w.col_index).collect();
    let before = seen.len();
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(before, seen.len(), "no two witnesses may claim one column");
}

/// A driving file may declare what kind of thing each alignment is.
/// DaTEI defines no types and enforces none — the file is a produced
/// blueprint, and naming what it built is the generator's job. What
/// the report owes the operator is the inventory, because a band
/// definition selects on exactly these.
#[test]
fn the_report_inventories_declared_alignment_types() {
    const TYPED: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<TEI xmlns="http://www.tei-c.org/ns/1.0" xml:id="d">
  <teiHeader><fileDesc>
    <titleStmt><title>D</title></titleStmt>
    <sourceDesc><listWit>
      <witness xml:id="wA"><abbr>A</abbr></witness>
      <witness xml:id="wB"><abbr>B</abbr></witness>
    </listWit></sourceDesc>
  </fileDesc></teiHeader>
  <standOff>
    <linkGrp type="alignment" xml:id="w1" domains="#wA #wB">
      <link xml:id="w1.h" type="header" target="a.xml#h1 b.xml#h1"/>
      <link xml:id="w1.1" type="verse"  target="a.xml#p1 b.xml#p1"/>
      <link xml:id="w1.2" type="verse"  target="a.xml#p1 b.xml#p1"/>
      <link xml:id="w1.x"               target="a.xml#p1 b.xml#p1"/>
    </linkGrp>
  </standOff>
</TEI>"##;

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
    db.with_lifecycle_tx(|tx| datei_store_build::ir::driving_file::load(tx.conn(), view, "d.xml", TYPED))
        .expect("load");

    let r = db
        .with_lifecycle_tx(|tx| driving_file_report::read(tx.conn(), view))
        .expect("read")
        .expect("loaded");

    assert_eq!(
        r.alignment_types,
        vec![
            AlignmentKindType {
                kind: "link".into(),
                declared_type: Some("header".to_string()),
                count: 1,
            },
            AlignmentKindType {
                kind: "link".into(),
                declared_type: Some("verse".to_string()),
                count: 2,
            },
            // Untyped last within a kind: a file that types some and
            // not others has a gap worth seeing at the end of the list.
            AlignmentKindType { kind: "link".into(), declared_type: None, count: 1 },
        ],
        "grouped by kind, then type order, untyped last"
    );
}

/// A file that declares no types at all is not deficient: every
/// alignment is the same kind, and one band definition covers it.
#[test]
fn an_untyped_file_inventories_as_one_untyped_group() {
    let (_dir, mut db, view) = setup();
    let r = db
        .with_lifecycle_tx(|tx| driving_file_report::read(tx.conn(), view))
        .expect("read")
        .expect("loaded");
    assert_eq!(
        r.alignment_types,
        vec![AlignmentKindType { kind: "link".into(), declared_type: None, count: 2 },],
        "two untyped alignments, reported as such rather than as nothing"
    );
}

/// A re-load replaces the alignments, types included — the artefact
/// is authoritative, so a type removed from the file is gone.
#[test]
fn a_reload_replaces_the_declared_types() {
    let (_dir, mut db, view) = setup();
    const RETYPED: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<TEI xmlns="http://www.tei-c.org/ns/1.0" xml:id="d">
  <teiHeader><fileDesc>
    <titleStmt><title>D</title></titleStmt>
    <sourceDesc><listWit>
      <witness xml:id="wA"><abbr>A</abbr></witness>
      <witness xml:id="wB"><abbr>B</abbr></witness>
    </listWit></sourceDesc>
  </fileDesc></teiHeader>
  <standOff>
    <linkGrp type="alignment" xml:id="w1" domains="#wA #wB">
      <link xml:id="w1.1" type="strophe" target="a.xml#p1 b.xml#p1"/>
    </linkGrp>
  </standOff>
</TEI>"##;
    db.with_lifecycle_tx(|tx| datei_store_build::ir::driving_file::load(tx.conn(), view, "d2.xml", RETYPED))
        .expect("reload");

    let r = db
        .with_lifecycle_tx(|tx| driving_file_report::read(tx.conn(), view))
        .expect("read")
        .expect("loaded");
    assert_eq!(
        r.alignment_types,
        vec![AlignmentKindType {
            kind: "link".into(),
            declared_type: Some("strophe".to_string()),
            count: 1,
        },],
        "the previous untyped alignments are gone, not merged"
    );
}
