//! Driving-file pointer resolution (`ir::driving_file_resolve`).
//!
//! A driving file's `driven_cell.pointer_text` is a durable assertion,
//! resolved against whatever `nodes` currently contains — separately
//! from `ir::driving_file::load`, which only writes `pointer_text`
//! verbatim. These tests exercise [`resolve`] directly against
//! hand-built `driven_cell` rows (never through `load`, so a case can be
//! set up without a full driving-file XML document) plus, for
//! order-independence, the full load sequence.

use datei_store_build::ir::driving_file_resolve::{resolve, UnresolvedReason};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{IrDb, PointerConfig, ViewId};
use rusqlite::params;
use tempfile::NamedTempFile;

/// A single-element witness file: `<TEI><text><p xml:id="p1">hi</p></text></TEI>`
/// gives one addressable node (`p1`) plus enough structure for the
/// `xpath(//p[N])` ordinal form to have more than one candidate.
const WITNESS: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text>
<p xml:id="p1">first</p>
<p xml:id="p2">second</p>
</text>
</TEI>"##;

fn setup() -> (NamedTempFile, IrDb, ViewId) {
    let tmp = NamedTempFile::new().unwrap();
    let mut db = IrDb::open(tmp.path()).unwrap();
    db.set_pointer_config(&PointerConfig::None).unwrap();
    let view = db.ensure_view("driven").unwrap();
    (tmp, db, view)
}

/// Load `WITNESS` under `path` and bind it to `view` as a TEI file.
fn load_and_bind(db: &mut IrDb, view: ViewId, path: &str) {
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new(path).unwrap(),
            path,
            ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, WITNESS, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    db.bind_view_file(view, sf, ViewFileKind::Tei, 0).unwrap();
}

/// Insert one `driven_window` + `driven_cell` row directly — the minimal
/// scaffolding `resolve` needs, without going through
/// `driving_file::load`'s full XML parse.
///
/// `alignment_idx` (part of `driven_cell`'s primary key alongside `col_idx`) is
/// derived as one past the window's current max, so repeated calls for
/// the same window each get their own row instead of colliding at
/// `(alignment_idx=0, col_idx=0)`; `col_idx` is always 0 since every test
/// here uses one column per row.
fn insert_cell(db: &mut IrDb, view: ViewId, window_id: &str, alignment_id: &str, pointer_text: &str) {
    db.with_lifecycle_tx(|tx| {
        let conn = tx.conn();
        conn.execute(
            "INSERT OR IGNORE INTO driven_window (view_id, window_id, window_idx, label) \
             VALUES (?1, ?2, 0, NULL)",
            params![view.0, window_id],
        )?;
        let next_row_idx: i64 = conn.query_row(
            "SELECT COALESCE(MAX(alignment_idx), -1) + 1 FROM driven_cell \
             WHERE view_id = ?1 AND window_id = ?2",
            params![view.0, window_id],
            |r| r.get(0),
        )?;
        conn.execute(
            "INSERT INTO driven_cell (view_id, window_id, alignment_id, alignment_idx, col_idx, pointer_text) \
             VALUES (?1, ?2, ?3, ?4, 0, ?5)",
            params![view.0, window_id, alignment_id, next_row_idx, pointer_text],
        )?;
        Ok(())
    })
    .unwrap();
}

fn cell_state(db: &mut IrDb, view: ViewId, window_id: &str, alignment_id: &str) -> (Option<i64>, Option<String>) {
    db.with_lifecycle_tx(|tx| {
        tx.conn()
            .query_row(
                "SELECT node_id, unresolved_reason FROM driven_cell \
             WHERE view_id = ?1 AND window_id = ?2 AND alignment_id = ?3",
                params![view.0, window_id, alignment_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(datei_store_build::ir::IrError::from)
    })
    .unwrap()
}

// ---------------------------------------------------------------------
// A pointer that resolves.
// ---------------------------------------------------------------------

#[test]
fn a_plain_xml_id_pointer_resolves() {
    let (_tmp, mut db, view) = setup();
    load_and_bind(&mut db, view, "w1.xml");
    insert_cell(&mut db, view, "W1", "R1", "w1.xml#p1");

    let report = db.with_lifecycle_tx(|tx| resolve(tx.conn(), view)).unwrap();

    assert_eq!(report.resolved, 1);
    assert_eq!(report.absent, 0);
    assert_eq!(report.unresolved_total(), 0);

    let (node_id, reason) = cell_state(&mut db, view, "W1", "R1");
    assert!(node_id.is_some(), "a resolved cell must carry a node_id");
    assert_eq!(reason, None);
}

// ---------------------------------------------------------------------
// A declared absence: node_id NULL and unresolved_reason NULL.
// ---------------------------------------------------------------------

#[test]
fn a_nil_pointer_is_a_declared_absence_not_a_failure() {
    let (_tmp, mut db, view) = setup();
    insert_cell(&mut db, view, "W1", "R1", "#nil");

    let report = db.with_lifecycle_tx(|tx| resolve(tx.conn(), view)).unwrap();

    assert_eq!(report.absent, 1);
    assert_eq!(report.resolved, 0);
    assert_eq!(report.unresolved_total(), 0, "an absence must never be counted as unresolved");

    let (node_id, reason) = cell_state(&mut db, view, "W1", "R1");
    assert_eq!(node_id, None, "an absence resolves to no node");
    assert_eq!(
        reason, None,
        "an absence is not a resolution failure — unresolved_reason stays NULL"
    );
}

// ---------------------------------------------------------------------
// Each unresolved_reason, at least once.
// ---------------------------------------------------------------------

#[test]
fn no_such_file_when_the_path_was_never_registered() {
    let (_tmp, mut db, view) = setup();
    insert_cell(&mut db, view, "W1", "R1", "ghost.xml#p1");

    let report = db.with_lifecycle_tx(|tx| resolve(tx.conn(), view)).unwrap();

    assert_eq!(report.unresolved_by_reason.get("no_such_file"), Some(&1));
    let (node_id, reason) = cell_state(&mut db, view, "W1", "R1");
    assert_eq!(node_id, None);
    assert_eq!(reason.as_deref(), Some("no_such_file"));
}

#[test]
fn file_not_bound_when_registered_but_unbound_to_any_view() {
    let (_tmp, mut db, view) = setup();
    // Registered (so `source_files` has the row) but never bound via
    // `view_files` and never loaded.
    db.register_source_file(
        &datei_store_build::files::LogicalPath::new("w1.xml").unwrap(),
        "w1.xml",
        ViewFileKind::Tei,
    )
    .unwrap();
    insert_cell(&mut db, view, "W1", "R1", "w1.xml#p1");

    let report = db.with_lifecycle_tx(|tx| resolve(tx.conn(), view)).unwrap();

    assert_eq!(report.unresolved_by_reason.get("file_not_bound"), Some(&1));
    let (_, reason) = cell_state(&mut db, view, "W1", "R1");
    assert_eq!(reason.as_deref(), Some("file_not_bound"));
}

#[test]
fn not_loaded_when_bound_but_never_loaded() {
    let (_tmp, mut db, view) = setup();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("w1.xml").unwrap(),
            "w1.xml",
            ViewFileKind::Tei,
        )
        .unwrap();
    db.bind_view_file(view, sf, ViewFileKind::Tei, 0).unwrap();
    insert_cell(&mut db, view, "W1", "R1", "w1.xml#p1");

    let report = db.with_lifecycle_tx(|tx| resolve(tx.conn(), view)).unwrap();

    assert_eq!(report.unresolved_by_reason.get("not_loaded"), Some(&1));
    let (_, reason) = cell_state(&mut db, view, "W1", "R1");
    assert_eq!(reason.as_deref(), Some("not_loaded"));
}

#[test]
fn no_such_node_when_the_file_resolves_but_the_xml_id_does_not() {
    let (_tmp, mut db, view) = setup();
    load_and_bind(&mut db, view, "w1.xml");
    insert_cell(&mut db, view, "W1", "R1", "w1.xml#does-not-exist");

    let report = db.with_lifecycle_tx(|tx| resolve(tx.conn(), view)).unwrap();

    assert_eq!(report.unresolved_by_reason.get("no_such_node"), Some(&1));
    let (node_id, reason) = cell_state(&mut db, view, "W1", "R1");
    assert_eq!(node_id, None);
    assert_eq!(reason.as_deref(), Some("no_such_node"));
}

#[test]
fn malformed_when_the_pointer_has_no_fragment() {
    let (_tmp, mut db, view) = setup();
    insert_cell(&mut db, view, "W1", "R1", "w1.xml");

    let report = db.with_lifecycle_tx(|tx| resolve(tx.conn(), view)).unwrap();

    assert_eq!(report.unresolved_by_reason.get("malformed"), Some(&1));
    let (_, reason) = cell_state(&mut db, view, "W1", "R1");
    assert_eq!(reason.as_deref(), Some("malformed"));
}

#[test]
fn malformed_when_the_xpath_predicate_is_not_a_bare_ordinal() {
    let (_tmp, mut db, view) = setup();
    load_and_bind(&mut db, view, "w1.xml");
    // `%40` etc. not needed here — `@n='x'` percent-encoded is still not
    // a bare integer once decoded.
    insert_cell(
        &mut db,
        view,
        "W1",
        "R1",
        "w1.xml#xpath(//p%5B%40n%3D%271%27%5D)", // //p[@n='1']
    );

    let report = db.with_lifecycle_tx(|tx| resolve(tx.conn(), view)).unwrap();

    assert_eq!(report.unresolved_by_reason.get("malformed"), Some(&1));
}

// ---------------------------------------------------------------------
// xpath() positional ordinal form resolves.
// ---------------------------------------------------------------------

#[test]
fn xpath_positional_ordinal_resolves_to_the_nth_element() {
    let (_tmp, mut db, view) = setup();
    load_and_bind(&mut db, view, "w1.xml");
    // WITNESS's element order (document order, elements only):
    // 1=TEI, 2=text, 3=p(p1), 4=p(p2). The second <p> is ordinal 4.
    insert_cell(&mut db, view, "W1", "R1", "w1.xml#xpath(//p%5B4%5D)");

    let report = db.with_lifecycle_tx(|tx| resolve(tx.conn(), view)).unwrap();

    assert_eq!(report.resolved, 1, "{:?}", report.unresolved_by_reason);

    // The 4th element node overall is the <p xml:id="p2"> node — cross
    // check by resolving p2 via the plain xml:id form in a second cell
    // and asserting both point at the same node_id.
    insert_cell(&mut db, view, "W2", "R1", "w1.xml#p2");
    db.with_lifecycle_tx(|tx| resolve(tx.conn(), view)).unwrap();

    let (via_xpath, _) = cell_state(&mut db, view, "W1", "R1");
    let (via_xml_id, _) = cell_state(&mut db, view, "W2", "R1");
    assert_eq!(via_xpath, via_xml_id);
}

// ---------------------------------------------------------------------
// Idempotence: resolve twice, same result.
// ---------------------------------------------------------------------

#[test]
fn resolving_twice_yields_the_same_result_and_the_second_run_is_a_no_op() {
    let (_tmp, mut db, view) = setup();
    load_and_bind(&mut db, view, "w1.xml");
    insert_cell(&mut db, view, "W1", "R1", "w1.xml#p1");
    insert_cell(&mut db, view, "W1", "R2", "w1.xml#missing");
    insert_cell(&mut db, view, "W1", "R3", "#nil");

    let first = db.with_lifecycle_tx(|tx| resolve(tx.conn(), view)).unwrap();
    assert!(first.changed, "the first resolve moves cells off NULL/NULL");

    let before = (
        cell_state(&mut db, view, "W1", "R1"),
        cell_state(&mut db, view, "W1", "R2"),
        cell_state(&mut db, view, "W1", "R3"),
    );

    let second = db.with_lifecycle_tx(|tx| resolve(tx.conn(), view)).unwrap();

    assert_eq!(second.resolved, first.resolved);
    assert_eq!(second.absent, first.absent);
    assert_eq!(second.unresolved_by_reason, first.unresolved_by_reason);
    assert!(!second.changed, "an unchanged re-resolve must report changed = false");

    let after = (
        cell_state(&mut db, view, "W1", "R1"),
        cell_state(&mut db, view, "W1", "R2"),
        cell_state(&mut db, view, "W1", "R3"),
    );
    assert_eq!(before, after);
}

// ---------------------------------------------------------------------
// Order-independence: load before load, resolve (unresolved), then
// load and resolve again (now resolved). PRD §4.11.
// ---------------------------------------------------------------------

#[test]
fn a_pointer_resolves_once_its_witness_is_loaded_after_the_driving_file() {
    let (_tmp, mut db, view) = setup();

    // The driving file's cell is loaded (hand-built here) BEFORE the
    // witness exists in `source_files` at all.
    insert_cell(&mut db, view, "W1", "R1", "w1.xml#p1");

    let before = db.with_lifecycle_tx(|tx| resolve(tx.conn(), view)).unwrap();
    assert_eq!(before.unresolved_by_reason.get("no_such_file"), Some(&1));
    let (node_id, reason) = cell_state(&mut db, view, "W1", "R1");
    assert_eq!(node_id, None);
    assert_eq!(reason.as_deref(), Some("no_such_file"));

    // The witness arrives and is bound + loaded...
    load_and_bind(&mut db, view, "w1.xml");

    // ...and a second resolve — with no change to driven_cell itself, and
    // no special "retry" path — now succeeds purely because it
    // re-derives from pointer_text against the current nodes snapshot.
    let after = db.with_lifecycle_tx(|tx| resolve(tx.conn(), view)).unwrap();
    assert_eq!(after.resolved, 1);
    assert_eq!(after.unresolved_total(), 0);
    assert!(after.changed);

    let (node_id, reason) = cell_state(&mut db, view, "W1", "R1");
    assert!(node_id.is_some());
    assert_eq!(reason, None);
}

// ---------------------------------------------------------------------
// A broken pointer is distinguishable from an absence (REQ-3.1).
// ---------------------------------------------------------------------

#[test]
fn a_broken_pointer_is_distinguishable_from_a_declared_absence() {
    let (_tmp, mut db, view) = setup();
    load_and_bind(&mut db, view, "w1.xml");
    insert_cell(&mut db, view, "W1", "R1", "w1.xml#does-not-exist"); // broken
    insert_cell(&mut db, view, "W1", "R2", "#nil"); // absence

    db.with_lifecycle_tx(|tx| resolve(tx.conn(), view)).unwrap();

    let (broken_node, broken_reason) = cell_state(&mut db, view, "W1", "R1");
    let (absent_node, absent_reason) = cell_state(&mut db, view, "W1", "R2");

    // Both have node_id = NULL, but only the broken one carries a reason.
    assert_eq!(broken_node, None);
    assert_eq!(absent_node, None);
    assert_eq!(broken_reason.as_deref(), Some("no_such_node"));
    assert_eq!(
        absent_reason, None,
        "unresolved_reason is the sole distinguishing signal between a \
         broken pointer and a declared absence"
    );
    assert_ne!(broken_reason, absent_reason, "REQ-3.1: broken must not collapse into absent");
}

#[test]
fn unresolved_reason_as_str_is_the_closed_vocabulary() {
    assert_eq!(UnresolvedReason::FileNotBound.as_str(), "file_not_bound");
    assert_eq!(UnresolvedReason::NoSuchFile.as_str(), "no_such_file");
    assert_eq!(UnresolvedReason::NotLoaded.as_str(), "not_loaded");
    assert_eq!(UnresolvedReason::NoSuchNode.as_str(), "no_such_node");
    assert_eq!(UnresolvedReason::Malformed.as_str(), "malformed");
}
