//! Reading a driven window onto its column axis.
//!
//! The case that matters is a driving file whose windows declare
//! different `@domains` — legal TEI, and the reason the axis is a view
//! setting at all. None of the test corpora encode it (all three
//! declare one uniform `@domains`), so it is built by hand here.

use datei_store_build::ir::driven_grid_read::read_window;
use datei_store_build::ir::view_config::{self, ColumnAxis, ViewConfigKey};
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{IrDb, IrError, ViewId};
use tempfile::TempDir;

/// Two windows over three witnesses. The second window is
/// fragmentary: it declares only `wA` and `wC`, so `wB` has no cell
/// there at all.
fn setup() -> (TempDir, IrDb, ViewId) {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    let view = db.ensure_view("driven").expect("view");

    db.with_lifecycle_tx(|tx| {
        let conn = tx.conn();
        for (wid, idx) in [("w1", 0), ("w2", 1)] {
            conn.execute(
                "INSERT INTO driven_window (view_id, window_id, window_idx, label) \
                 VALUES (?1, ?2, ?3, NULL)",
                rusqlite::params![view.0, wid, idx],
            )?;
        }
        // w1 declares all three; w2 only wA and wC.
        for (wid, cols) in [("w1", vec!["wA", "wB", "wC"]), ("w2", vec!["wA", "wC"])] {
            for (sort_index, col) in cols.iter().enumerate() {
                conn.execute(
                    "INSERT INTO driven_column (view_id, window_id, col_id, sort_index) \
                     VALUES (?1, ?2, ?3, ?4)",
                    rusqlite::params![view.0, wid, col, sort_index as i64],
                )?;
            }
        }

        // `driven_axis` is derived from the `driven_column` rows above, and
        // nothing rebuilds it lazily — a fixture that writes those rows
        // by hand rebuilds the axis by hand too.
        datei_store_build::ir::driven_grid_read::rebuild_axis(conn, view)?;
        // One alignment per window, one cell per declared column.
        // `node_id` stays NULL — placement is what is under test, not
        // painting. The alignment row is what `read_window` enumerates,
        // as the loader writes one before any of its cells.
        for (wid, n) in [("w1", 3), ("w2", 2)] {
            conn.execute(
                "INSERT INTO driven_alignment \
                 (view_id, window_id, alignment_id, alignment_idx, kind, type) \
                 VALUES (?1, ?2, ?3, 0, 'link', NULL)",
                rusqlite::params![view.0, wid, format!("{wid}-r0")],
            )?;
            for col_idx in 0..n {
                conn.execute(
                    "INSERT INTO driven_cell \
                     (view_id, window_id, alignment_id, alignment_idx, col_idx, pointer_text) \
                     VALUES (?1, ?2, ?3, 0, ?4, 'x.xml#p')",
                    rusqlite::params![view.0, wid, format!("{wid}-r0"), col_idx],
                )?;
            }
        }
        Ok::<(), IrError>(())
    })
    .expect("seed");
    (dir, db, view)
}

fn set_axis(db: &mut IrDb, view: ViewId, axis: ColumnAxis) {
    db.with_lifecycle_tx(|tx| {
        view_config::set::<String>(tx, view, &ViewConfigKey::ViewColumnAxis, &axis.as_sql().to_string())
    })
    .expect("set axis");
}

/// The default: one axis for the view, so the fragmentary window is
/// three columns wide with a blank where it declares nothing.
#[test]
fn the_union_axis_gives_every_window_the_same_columns() {
    let (_dir, mut db, view) = setup();

    let w2 = db
        .with_lifecycle_tx(|tx| read_window(tx.conn(), view, 1))
        .expect("read")
        .expect("window 1 exists");

    assert_eq!(w2.window_id, "w2");
    assert_eq!(
        w2.columns.iter().map(|c| c.col_id.as_str()).collect::<Vec<_>>(),
        ["wA", "wB", "wC"],
        "the union is taken in window order then @domains order"
    );
    // wB is on the axis but not declared here, so it has no source.
    assert_eq!(
        w2.columns.iter().map(|c| c.source_col_idx).collect::<Vec<_>>(),
        [Some(0), None, Some(1)],
        "wC's cell comes from this window's position 1, not position 2"
    );

    let alignment = &w2.alignments[0];
    assert_eq!(alignment.cells.len(), 3, "a column with no cell is rendered, not dropped");
    assert_eq!(
        alignment.cells.iter().map(|c| c.col_id.as_str()).collect::<Vec<_>>(),
        ["wA", "wB", "wC"]
    );
    assert_eq!(
        alignment.cells.iter().map(|c| c.col_idx).collect::<Vec<_>>(),
        [0, 1, 2],
        "col_idx is the position on the painted axis"
    );

    let _ = &mut db;
}

/// The other reading: each window is only as wide as it declares.
#[test]
fn the_per_window_axis_gives_each_window_its_own_columns() {
    let (_dir, mut db, view) = setup();
    set_axis(&mut db, view, ColumnAxis::PerWindow);

    let w2 = db
        .with_lifecycle_tx(|tx| read_window(tx.conn(), view, 1))
        .expect("read")
        .expect("window 1 exists");

    assert_eq!(
        w2.columns.iter().map(|c| c.col_id.as_str()).collect::<Vec<_>>(),
        ["wA", "wC"],
        "no blank for a column this window never declared"
    );
    assert_eq!(w2.alignments[0].cells.len(), 2);
}

/// A uniform driving file — every corpus we have — reads the same
/// either way, which is why the setting only matters for the
/// fragmentary case.
#[test]
fn the_axis_setting_is_invisible_when_every_window_declares_the_same_columns() {
    let (_dir, mut db, view) = setup();

    let union_w1 = db
        .with_lifecycle_tx(|tx| read_window(tx.conn(), view, 0))
        .expect("read")
        .expect("window 0");
    set_axis(&mut db, view, ColumnAxis::PerWindow);
    let per_window_w1 = db
        .with_lifecycle_tx(|tx| read_window(tx.conn(), view, 0))
        .expect("read")
        .expect("window 0");

    assert_eq!(
        union_w1, per_window_w1,
        "w1 declares the full column set, so both readings agree on it"
    );
}

/// Past the end, and an empty view: no window, no error (REQ-5.5).
#[test]
fn a_position_with_no_window_is_none_not_an_error() {
    let (_dir, mut db, view) = setup();
    assert!(db
        .with_lifecycle_tx(|tx| read_window(tx.conn(), view, 2))
        .expect("read")
        .is_none());

    let empty = db.ensure_view("empty").expect("view");
    assert!(db
        .with_lifecycle_tx(|tx| read_window(tx.conn(), empty, 0))
        .expect("read")
        .is_none());
}

/// An unrecognised stored value degrades to the default rather than
/// failing the page.
#[test]
fn a_corrupt_axis_value_reads_as_union() {
    assert_eq!(ColumnAxis::from_sql("garbage"), ColumnAxis::Union);
    assert_eq!(ColumnAxis::from_sql("per_window"), ColumnAxis::PerWindow);
    assert_eq!(ColumnAxis::PerWindow.as_sql(), "per_window");
}

/// A declared id resolves to the same position `read_window` pages
/// by — the correspondence the whole routing story rests on. Checked
/// for every window rather than one, because an ordering mismatch
/// between the two queries would show up only at some positions.
#[test]
fn a_window_id_resolves_to_the_position_that_renders_it() {
    let (_dir, mut db, view) = setup();

    for (idx, expected_id) in [(0usize, "w1"), (1, "w2")] {
        let pos = db
            .with_lifecycle_tx(|tx| {
                datei_store_build::ir::driven_grid_read::window_position(tx.conn(), view, expected_id)
            })
            .expect("resolve")
            .expect("declared window");
        assert_eq!(pos, idx, "`{expected_id}` must page at {idx}");

        let rendered = db
            .with_lifecycle_tx(|tx| read_window(tx.conn(), view, pos))
            .expect("read")
            .expect("window");
        assert_eq!(
            rendered.window_id, expected_id,
            "the position must render the window the id named"
        );
    }
}

/// An id no window declares is `None` — not position 0, which is what
/// a NULL-propagating count would silently produce.
#[test]
fn an_unknown_window_id_resolves_to_nothing() {
    let (_dir, mut db, view) = setup();
    let pos = db
        .with_lifecycle_tx(|tx| {
            datei_store_build::ir::driven_grid_read::window_position(tx.conn(), view, "no-such-window")
        })
        .expect("resolve");
    assert_eq!(pos, None, "an unknown id must not silently read as the first window");
}

/// Two windows sharing a `window_idx` — a generator bug, but the
/// schema permits it (the key is `window_id`). The id→position
/// resolver and the renderer must still agree, or a citation lands on
/// the wrong window. Both order by `(window_idx, window_id)`; this
/// pins that they keep doing so.
#[test]
fn a_duplicate_window_idx_cannot_misroute_a_citation() {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    let view = db.ensure_view("driven").expect("view");
    db.with_lifecycle_tx(|tx| {
        view_config::set::<String>(
            tx,
            view,
            &ViewConfigKey::ViewDisplayUnitKind,
            &datei_store_build::ir::view_config::DisplayUnitKind::FileDriven
                .as_sql()
                .to_string(),
        )
    })
    .expect("kind");

    db.with_lifecycle_tx(|tx| {
        for (id, idx) in [("zebra", 0), ("alpha", 0), ("mid", 1)] {
            tx.conn().execute(
                "INSERT INTO driven_window (view_id, window_id, window_idx, label) \
                 VALUES (?1, ?2, ?3, NULL)",
                rusqlite::params![view.0, id, idx],
            )?;
        }
        Ok::<(), IrError>(())
    })
    .expect("seed");

    for id in ["alpha", "zebra", "mid"] {
        let pos = db
            .with_lifecycle_tx(|tx| datei_store_build::ir::driven_grid_read::window_position(tx.conn(), view, id))
            .expect("resolve")
            .expect("declared");
        let rendered = db
            .with_lifecycle_tx(|tx| read_window(tx.conn(), view, pos))
            .expect("read")
            .expect("window");
        assert_eq!(
            rendered.window_id, id,
            "`{id}` resolved to position {pos}, which renders \
             `{}` — the two orderings have diverged",
            rendered.window_id
        );
    }
}
