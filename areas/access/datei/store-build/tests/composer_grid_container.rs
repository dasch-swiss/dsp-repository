//! Phase 3 acceptance — the composer emits a single container CSS
//! block for views with a `page_setup_grids` row, and omits it
//! otherwise. Per v19 the block is invariant to row/item counts:
//!
//! ```css
//! .datei-grid {
//!     display: grid;
//!     grid-template-columns: repeat(12, 1fr);
//! }
//! ```
//!
//! Reference: `docs/specs/2026-07-16-refactor-page-setup-gui-redesign-plan.md`
//! §Phase 3 acceptance (lines 482–506).

use datei_store_build::css_writer::compose_grid_container_css;
use datei_store_build::ir::page_setup::InsertPosition;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{page_setup, IrDb, IrError, ViewId};
use tempfile::NamedTempFile;

const EXPECTED_CONTAINER_RULE: &str = "\
.datei-grid {
    display: grid;
    grid-template-columns: repeat(12, 1fr);
}
";

fn open_db_with_view(slug: &str) -> (NamedTempFile, IrDb, ViewId) {
    let tmp = NamedTempFile::new().unwrap();
    let mut db = IrDb::open(tmp.path()).unwrap();
    let view = db.ensure_view(slug).unwrap();
    (tmp, db, view)
}

#[test]
fn canonical_grid_composes_expected_container_rule() {
    // The CSS output is the same regardless of how many rows or
    // items exist — cell positioning is inline `style` on each cell,
    // not in the composed stylesheet.

    // 2-row grid: row 0 = 1 item spanning 12, row 1 = 2 items
    // (6 + 6).
    let (_tmp_a, mut db_a, view_a) = open_db_with_view("va");
    db_a.with_lifecycle_tx(|tx| {
        page_setup::ensure_grid(tx.conn(), view_a)?;
        let first = page_setup::add_first_row(tx.conn(), view_a)?;
        page_setup::add_row_below(tx.conn(), view_a, 0)?;
        // Row 1 now has 1 item spanning 12 — split it into 2.
        page_setup::insert_item_in_row(tx.conn(), view_a, 1, InsertPosition::Right)?;
        let _ = first;
        Ok::<(), IrError>(())
    })
    .unwrap();
    let block_a = db_a
        .with_lifecycle_tx(|tx| compose_grid_container_css(tx.conn(), view_a))
        .unwrap()
        .expect("grid block emitted");
    assert_eq!(block_a, EXPECTED_CONTAINER_RULE, "2-row grid");

    // 3-row grid: row 0 = 1 item, row 1 = 3 items, row 2 = 2 items.
    let (_tmp_b, mut db_b, view_b) = open_db_with_view("vb");
    db_b.with_lifecycle_tx(|tx| {
        page_setup::ensure_grid(tx.conn(), view_b)?;
        page_setup::add_first_row(tx.conn(), view_b)?;
        page_setup::add_row_below(tx.conn(), view_b, 0)?;
        page_setup::add_row_below(tx.conn(), view_b, 1)?;
        // Row 1: split 12 → three items.
        page_setup::insert_item_in_row(tx.conn(), view_b, 1, InsertPosition::Right)?;
        page_setup::insert_item_in_row(tx.conn(), view_b, 1, InsertPosition::Right)?;
        // Row 2: split 12 → two items.
        page_setup::insert_item_in_row(tx.conn(), view_b, 2, InsertPosition::Right)?;
        Ok::<(), IrError>(())
    })
    .unwrap();
    let block_b = db_b
        .with_lifecycle_tx(|tx| compose_grid_container_css(tx.conn(), view_b))
        .unwrap()
        .expect("grid block emitted");
    assert_eq!(block_b, EXPECTED_CONTAINER_RULE, "3-row grid");

    // Both grids produce byte-identical CSS.
    assert_eq!(block_a, block_b, "row/item counts must not affect CSS");
}

#[test]
fn empty_grid_still_emits_container_rule() {
    // `ensure_grid` was called but no rows were added — the outer
    // `<div class="datei-grid">` is still rendered and still
    // needs `display: grid`.
    let (_tmp, mut db, view) = open_db_with_view("v");
    db.with_lifecycle_tx(|tx| {
        page_setup::ensure_grid(tx.conn(), view)?;
        Ok::<(), IrError>(())
    })
    .unwrap();

    let block = db
        .with_lifecycle_tx(|tx| compose_grid_container_css(tx.conn(), view))
        .unwrap()
        .expect("empty grid still emits the container rule");
    assert_eq!(block, EXPECTED_CONTAINER_RULE);
}
