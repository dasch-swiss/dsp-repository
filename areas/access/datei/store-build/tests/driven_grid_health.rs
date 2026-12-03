//! A `file_driven` view's readability, and what the presenter does
//! with each state.
//!
//! Three states collapse into "no units" if you only count: no
//! driving file, a file that declared nothing, and a file whose
//! windows resolve to nothing. Only the first two are legitimately
//! empty. The third is a fault, and a presenter that drops it tells
//! the operator their view was deliberately not published.

use datei_store_build::ir::driving_file_resolve::{grid_health, GridHealth};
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

/// Register a driving file, optionally with one window and one cell.
fn load(db: &mut IrDb, view: ViewId, windows: bool, resolved_node: Option<i64>) {
    db.with_lifecycle_tx(|tx| {
        let conn = tx.conn();
        conn.execute(
            "INSERT INTO driving_file_registry \
             (view_id, original_path, content_hash, loaded_at) \
             VALUES (?1, 'syn.xml', 'deadbeef', '2026-09-21T00:00:00Z')",
            rusqlite::params![view.0],
        )?;
        if windows {
            conn.execute(
                "INSERT INTO driven_window (view_id, window_id, window_idx, label) \
                 VALUES (?1, 'w1', 0, NULL)",
                rusqlite::params![view.0],
            )?;
            conn.execute(
                "INSERT INTO driven_column (view_id, window_id, col_id, sort_index) \
                 VALUES (?1, 'w1', 'wA', 0)",
                rusqlite::params![view.0],
            )?;

            // `driven_axis` is derived from the `driven_column` rows above, and
            // nothing rebuilds it lazily — a fixture that writes those rows
            // by hand rebuilds the axis by hand too.
            datei_store_build::ir::driven_grid_read::rebuild_axis(conn, view)?;
            conn.execute(
                "INSERT INTO driven_cell (view_id, window_id, alignment_id, alignment_idx, \
                 col_idx, pointer_text, node_id) \
                 VALUES (?1, 'w1', 'r0', 0, 0, 'a.xml#p1', ?2)",
                rusqlite::params![view.0, resolved_node],
            )?;
        }
        Ok::<(), IrError>(())
    })
    .expect("load");
}

/// A view between creation and its first load. Empty, but not broken.
#[test]
fn a_view_with_no_driving_file_is_not_loaded() {
    let (_dir, mut db, view) = setup();
    let health = db.with_lifecycle_tx(|tx| grid_health(tx.conn(), view)).expect("health");
    assert_eq!(health, GridHealth::NotLoaded);
    assert!(!health.is_readable());
}

/// A file that parsed but declared no windows. Empty, and the
/// emptiness is the file's own statement.
#[test]
fn a_file_declaring_no_windows_is_distinguishable_from_one_never_loaded() {
    let (_dir, mut db, view) = setup();
    load(&mut db, view, false, None);
    let health = db.with_lifecycle_tx(|tx| grid_health(tx.conn(), view)).expect("health");
    assert_eq!(
        health,
        GridHealth::DeclaredNothing,
        "a loaded-but-empty file must not look like no file at all"
    );
}

/// The fault state: windows declared, nothing resolves.
#[test]
fn declared_windows_that_resolve_to_nothing_are_a_fault_not_an_absence() {
    let (_dir, mut db, view) = setup();
    load(&mut db, view, true, None);
    let health = db.with_lifecycle_tx(|tx| grid_health(tx.conn(), view)).expect("health");
    assert_eq!(
        health,
        GridHealth::NothingResolved { windows: 1, cells: 1 },
        "the counts are what makes the fault diagnosable"
    );
    assert!(
        !health.is_readable(),
        "there is genuinely nothing to read — but it is still listed"
    );
}

/// One resolved cell is enough to read.
#[test]
fn one_resolved_cell_makes_the_grid_readable() {
    let (_dir, mut db, view) = setup();
    // A real loaded node to point at.
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("a.xml").unwrap(),
            "a.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .expect("register");
    db.load_source_file(
        sf,
        r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><p xml:id="p1">text</p></body></text></TEI>"#,
        &datei_store_build::odd::conflict::ConflictMap::default(),
    )
    .expect("load");
    let node_id = db
        .with_lifecycle_tx(|tx| {
            Ok::<i64, IrError>(
                tx.conn()
                    .query_row("SELECT id FROM nodes WHERE xml_id = 'p1'", [], |r| r.get(0))?,
            )
        })
        .expect("find node");

    load(&mut db, view, true, Some(node_id));
    let health = db.with_lifecycle_tx(|tx| grid_health(tx.conn(), view)).expect("health");
    assert_eq!(health, GridHealth::Readable { windows: 1 });
    assert!(health.is_readable());
}

/// A declared absence (`#nil`) is a resolution, not a node — so a
/// grid of nothing but absences has nothing to read, and faults.
#[test]
fn a_grid_of_only_declared_absences_does_not_count_as_readable() {
    let (_dir, mut db, view) = setup();
    load(&mut db, view, true, None);
    // The `#nil` shape: node_id NULL and unresolved_reason NULL.
    db.with_lifecycle_tx(|tx| {
        tx.conn().execute(
            "UPDATE driven_cell SET pointer_text = '#nil', unresolved_reason = NULL \
             WHERE view_id = ?1",
            rusqlite::params![view.0],
        )?;
        Ok::<(), IrError>(())
    })
    .expect("nil");

    let health = db.with_lifecycle_tx(|tx| grid_health(tx.conn(), view)).expect("health");
    assert!(
        !health.is_readable(),
        "every column would paint empty, so there is nothing to read"
    );
}
