//! Integration tests for the v19 page-setup CRUD helpers
//! (`page_setup_grids`, `page_setup_slots`, `page_setup_grid_items`).
//! See `docs/specs/2026-07-16-refactor-page-setup-gui-redesign-plan.md`
//! Phase 2.
//!
//! The tests exercise the acceptance criteria for the redesigned
//! list-of-rows 12-column subgrid model:
//!
//! - `ensure_grid` is idempotent and only creates a presence marker.
//! - `add_first_row` seeds a single full-width (col_span=12) item.
//! - `add_row_above` / `add_row_below` shift row indices densely.
//! - `insert_item_in_row` redistributes evenly across 12 columns, with the last item picking up the
//!   remainder.
//! - `shift_item_border` moves borders by 1 column, refusing to collapse a neighbour to 0 or to run
//!   off the row's edge.
//! - `delete_item` redistributes the row or (when last-in-row) removes the row and shifts higher
//!   rows down.
//! - `bind_item_to_slot` is a simple UPDATE and supports many-to-one.
//! - Deleting a slot NULLs bindings on every item that referenced it.
//! - A property-style test asserts the row-partition invariant holds after a randomised sequence of
//!   ops.
//! - Slot CRUD (name validation, preset seeding, update, delete) is preserved unchanged from v18.

use datei_store_build::ir::page_setup::{self, BorderDirection, InsertPosition, SlotFlags};
use datei_store_build::ir::types::{UnreachedEntries, ViewId};
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{IrDb, IrError};
use tempfile::NamedTempFile;

/// Open a fresh IR DB with one view. The tempfile handle is leaked so
/// the on-disk DB outlives the caller — mirrors the pattern used in
/// `tests/composer_edited_layer.rs`.
fn open_db_with_view(slug: &str) -> (IrDb, ViewId) {
    let tmp = NamedTempFile::new().unwrap();
    let mut db = IrDb::open(tmp.path()).unwrap();
    let view_id = db.ensure_view(slug).unwrap();
    std::mem::forget(tmp);
    (db, view_id)
}

/// Assert that every row's items partition 0..12 exactly (disjoint,
/// contiguous, covering the full 12 columns). Panics on violation
/// with a diagnostic listing the offending row.
fn assert_row_partition_invariant(items: &[datei_store_build::ir::types::PageSetupGridItem]) {
    use std::collections::BTreeMap;
    let mut by_row: BTreeMap<u32, Vec<&datei_store_build::ir::types::PageSetupGridItem>> = BTreeMap::new();
    for item in items {
        by_row.entry(item.row_index).or_default().push(item);
    }
    for (row_index, mut row_items) in by_row {
        row_items.sort_by_key(|i| i.col_start);
        let mut expected_col_start = 0_u32;
        for item in &row_items {
            assert_eq!(
                item.col_start, expected_col_start,
                "row {row_index}: item {} col_start={} but expected {}",
                item.id.0, item.col_start, expected_col_start,
            );
            assert!(
                item.col_span >= 1,
                "row {row_index}: item {} has col_span={}",
                item.id.0,
                item.col_span
            );
            expected_col_start += item.col_span;
        }
        assert_eq!(
            expected_col_start, 12,
            "row {row_index}: items sum to {} columns; expected 12. Row: {:?}",
            expected_col_start, row_items
        );
    }
    // Row indices must be dense: 0..N with no gaps.
    let row_indices: std::collections::BTreeSet<u32> = items.iter().map(|i| i.row_index).collect();
    for (i, r) in row_indices.iter().enumerate() {
        assert_eq!(*r, i as u32, "row_index gap: expected {i} at position {i} but got {r}");
    }
}

// ---------------------------------------------------------------------------
// Grid presence marker
// ---------------------------------------------------------------------------

#[test]
fn ensure_grid_is_idempotent() {
    let (mut db, view_id) = open_db_with_view("v1");
    db.with_lifecycle_tx(|tx| page_setup::ensure_grid(tx.conn(), view_id)).unwrap();
    // Second call must succeed silently.
    db.with_lifecycle_tx(|tx| page_setup::ensure_grid(tx.conn(), view_id)).unwrap();
    let grid = db.with_lifecycle_tx(|tx| page_setup::get_grid(tx.conn(), view_id)).unwrap();
    assert!(grid.is_some(), "presence marker must exist");
    assert_eq!(grid.unwrap().view_id, view_id);
}

#[test]
fn get_grid_returns_none_when_view_has_no_page_setup() {
    let (mut db, view_id) = open_db_with_view("v1");
    let grid = db.with_lifecycle_tx(|tx| page_setup::get_grid(tx.conn(), view_id)).unwrap();
    assert!(grid.is_none());
}

// ---------------------------------------------------------------------------
// Row-add ops
// ---------------------------------------------------------------------------

#[test]
fn add_first_row_seeds_one_full_width_item() {
    let (mut db, view_id) = open_db_with_view("v1");
    db.with_lifecycle_tx(|tx| {
        page_setup::ensure_grid(tx.conn(), view_id)?;
        page_setup::add_first_row(tx.conn(), view_id).map(|_| ())
    })
    .unwrap();
    let items = db
        .with_lifecycle_tx(|tx| page_setup::list_grid_items(tx.conn(), view_id))
        .unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].row_index, 0);
    assert_eq!(items[0].col_start, 0);
    assert_eq!(items[0].col_span, 12);
    assert_eq!(items[0].slot_id, None);
    assert_row_partition_invariant(&items);
}

#[test]
fn add_first_row_fails_when_grid_has_rows() {
    let (mut db, view_id) = open_db_with_view("v1");
    db.with_lifecycle_tx(|tx| {
        page_setup::ensure_grid(tx.conn(), view_id)?;
        page_setup::add_first_row(tx.conn(), view_id).map(|_| ())
    })
    .unwrap();
    let err = db
        .with_lifecycle_tx(|tx| page_setup::add_first_row(tx.conn(), view_id).map(|_| ()))
        .expect_err("second add_first_row must fail");
    assert!(matches!(err, IrError::InvalidConfig(_)), "got {err:?}");
}

#[test]
fn add_row_above_shifts_indices() {
    let (mut db, view_id) = open_db_with_view("v1");
    db.with_lifecycle_tx(|tx| {
        page_setup::ensure_grid(tx.conn(), view_id)?;
        page_setup::add_first_row(tx.conn(), view_id)?;
        page_setup::add_row_above(tx.conn(), view_id, 0).map(|_| ())
    })
    .unwrap();
    let items = db
        .with_lifecycle_tx(|tx| page_setup::list_grid_items(tx.conn(), view_id))
        .unwrap();
    assert_eq!(items.len(), 2);
    // The new row is now at index 0; the pre-existing row is at 1.
    assert_eq!(items[0].row_index, 0);
    assert_eq!(items[0].col_span, 12);
    assert_eq!(items[1].row_index, 1);
    assert_eq!(items[1].col_span, 12);
    assert_row_partition_invariant(&items);
}

#[test]
fn add_row_below_shifts_indices() {
    let (mut db, view_id) = open_db_with_view("v1");
    db.with_lifecycle_tx(|tx| {
        page_setup::ensure_grid(tx.conn(), view_id)?;
        page_setup::add_first_row(tx.conn(), view_id)?;
        // Add one above → 2 rows.
        page_setup::add_row_above(tx.conn(), view_id, 0)?;
        // Add one below row 0 → new row at index 1, previous row 1
        // becomes row 2.
        page_setup::add_row_below(tx.conn(), view_id, 0).map(|_| ())
    })
    .unwrap();
    let items = db
        .with_lifecycle_tx(|tx| page_setup::list_grid_items(tx.conn(), view_id))
        .unwrap();
    assert_eq!(items.len(), 3);
    let row_indices: Vec<u32> = items.iter().map(|i| i.row_index).collect();
    assert_eq!(row_indices, vec![0, 1, 2]);
    assert_row_partition_invariant(&items);
}

// ---------------------------------------------------------------------------
// insert_item_in_row (even redistribution)
// ---------------------------------------------------------------------------

#[test]
fn insert_item_left_distributes_evenly() {
    let (mut db, view_id) = open_db_with_view("v1");
    db.with_lifecycle_tx(|tx| {
        page_setup::ensure_grid(tx.conn(), view_id)?;
        page_setup::add_first_row(tx.conn(), view_id)?;
        page_setup::insert_item_in_row(tx.conn(), view_id, 0, InsertPosition::Left).map(|_| ())
    })
    .unwrap();
    let items = db
        .with_lifecycle_tx(|tx| page_setup::list_grid_items(tx.conn(), view_id))
        .unwrap();
    assert_eq!(items.len(), 2);
    // Two items each col_span=6; new item at col_start=0.
    assert_eq!(items[0].col_start, 0);
    assert_eq!(items[0].col_span, 6);
    assert_eq!(items[1].col_start, 6);
    assert_eq!(items[1].col_span, 6);
    assert_row_partition_invariant(&items);
}

#[test]
fn insert_item_right_distributes_evenly() {
    let (mut db, view_id) = open_db_with_view("v1");
    db.with_lifecycle_tx(|tx| {
        page_setup::ensure_grid(tx.conn(), view_id)?;
        page_setup::add_first_row(tx.conn(), view_id)?;
        page_setup::insert_item_in_row(tx.conn(), view_id, 0, InsertPosition::Right).map(|_| ())
    })
    .unwrap();
    let items = db
        .with_lifecycle_tx(|tx| page_setup::list_grid_items(tx.conn(), view_id))
        .unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].col_span, 6);
    assert_eq!(items[1].col_span, 6);
    assert_row_partition_invariant(&items);
}

#[test]
fn insert_item_produces_remainder_on_last() {
    let (mut db, view_id) = open_db_with_view("v1");
    // 1 → 2 (6+6) → 3 (4+4+4) → 4 (3+3+3+3).
    db.with_lifecycle_tx(|tx| {
        page_setup::ensure_grid(tx.conn(), view_id)?;
        page_setup::add_first_row(tx.conn(), view_id)?;
        page_setup::insert_item_in_row(tx.conn(), view_id, 0, InsertPosition::Right)?;
        page_setup::insert_item_in_row(tx.conn(), view_id, 0, InsertPosition::Right)?;
        page_setup::insert_item_in_row(tx.conn(), view_id, 0, InsertPosition::Right).map(|_| ())
    })
    .unwrap();
    let items = db
        .with_lifecycle_tx(|tx| page_setup::list_grid_items(tx.conn(), view_id))
        .unwrap();
    assert_eq!(items.len(), 4);
    let spans: Vec<u32> = items.iter().map(|i| i.col_span).collect();
    assert_eq!(spans, vec![3, 3, 3, 3]);
    assert_row_partition_invariant(&items);

    // One more: 5 items → 2+2+2+2+4 (remainder on last).
    db.with_lifecycle_tx(|tx| page_setup::insert_item_in_row(tx.conn(), view_id, 0, InsertPosition::Right).map(|_| ()))
        .unwrap();
    let items = db
        .with_lifecycle_tx(|tx| page_setup::list_grid_items(tx.conn(), view_id))
        .unwrap();
    let spans: Vec<u32> = items.iter().map(|i| i.col_span).collect();
    assert_eq!(spans, vec![2, 2, 2, 2, 4]);
    assert_row_partition_invariant(&items);
}

#[test]
fn insert_item_rejects_when_row_full() {
    let (mut db, view_id) = open_db_with_view("v1");
    db.with_lifecycle_tx(|tx| {
        page_setup::ensure_grid(tx.conn(), view_id)?;
        page_setup::add_first_row(tx.conn(), view_id)?;
        for _ in 0..11 {
            page_setup::insert_item_in_row(tx.conn(), view_id, 0, InsertPosition::Right)?;
        }
        Ok(())
    })
    .unwrap();
    // Row now has 12 items each col_span=1.
    let items = db
        .with_lifecycle_tx(|tx| page_setup::list_grid_items(tx.conn(), view_id))
        .unwrap();
    assert_eq!(items.len(), 12);
    for item in &items {
        assert_eq!(item.col_span, 1);
    }
    let err = db
        .with_lifecycle_tx(|tx| {
            page_setup::insert_item_in_row(tx.conn(), view_id, 0, InsertPosition::Right).map(|_| ())
        })
        .expect_err("13th insert must fail");
    assert!(matches!(err, IrError::InvalidConfig(_)), "got {err:?}");
}

// ---------------------------------------------------------------------------
// shift_item_border
// ---------------------------------------------------------------------------

#[test]
fn shift_item_border_left_expands_into_left_neighbour() {
    let (mut db, view_id) = open_db_with_view("v1");
    db.with_lifecycle_tx(|tx| {
        page_setup::ensure_grid(tx.conn(), view_id)?;
        page_setup::add_first_row(tx.conn(), view_id)?;
        page_setup::insert_item_in_row(tx.conn(), view_id, 0, InsertPosition::Right).map(|_| ())
    })
    .unwrap();
    let items = db
        .with_lifecycle_tx(|tx| page_setup::list_grid_items(tx.conn(), view_id))
        .unwrap();
    // Both items col_span=6; take the right item and shift its
    // border left → left neighbour becomes 5, right item becomes 7.
    let right_id = items[1].id;
    db.with_lifecycle_tx(|tx| page_setup::shift_item_border(tx.conn(), right_id, BorderDirection::Left))
        .unwrap();
    let items = db
        .with_lifecycle_tx(|tx| page_setup::list_grid_items(tx.conn(), view_id))
        .unwrap();
    assert_eq!(items[0].col_start, 0);
    assert_eq!(items[0].col_span, 5);
    assert_eq!(items[1].col_start, 5);
    assert_eq!(items[1].col_span, 7);
    assert_row_partition_invariant(&items);
}

#[test]
fn shift_item_border_right_expands_into_right_neighbour() {
    let (mut db, view_id) = open_db_with_view("v1");
    db.with_lifecycle_tx(|tx| {
        page_setup::ensure_grid(tx.conn(), view_id)?;
        page_setup::add_first_row(tx.conn(), view_id)?;
        page_setup::insert_item_in_row(tx.conn(), view_id, 0, InsertPosition::Right).map(|_| ())
    })
    .unwrap();
    let items = db
        .with_lifecycle_tx(|tx| page_setup::list_grid_items(tx.conn(), view_id))
        .unwrap();
    let left_id = items[0].id;
    // Take the left item and shift its border right → left becomes
    // 7 wide, right shifts to col_start=7 with col_span=5.
    db.with_lifecycle_tx(|tx| page_setup::shift_item_border(tx.conn(), left_id, BorderDirection::Right))
        .unwrap();
    let items = db
        .with_lifecycle_tx(|tx| page_setup::list_grid_items(tx.conn(), view_id))
        .unwrap();
    assert_eq!(items[0].col_start, 0);
    assert_eq!(items[0].col_span, 7);
    assert_eq!(items[1].col_start, 7);
    assert_eq!(items[1].col_span, 5);
    assert_row_partition_invariant(&items);
}

#[test]
fn shift_item_border_rejects_when_neighbour_would_hit_zero() {
    let (mut db, view_id) = open_db_with_view("v1");
    // Build a row of 12 items each col_span=1.
    db.with_lifecycle_tx(|tx| {
        page_setup::ensure_grid(tx.conn(), view_id)?;
        page_setup::add_first_row(tx.conn(), view_id)?;
        for _ in 0..11 {
            page_setup::insert_item_in_row(tx.conn(), view_id, 0, InsertPosition::Right)?;
        }
        Ok(())
    })
    .unwrap();
    let items = db
        .with_lifecycle_tx(|tx| page_setup::list_grid_items(tx.conn(), view_id))
        .unwrap();
    // Try to shift item[5]'s left border left — left neighbour has
    // col_span=1 and cannot drop to 0.
    let target = items[5].id;
    let err = db
        .with_lifecycle_tx(|tx| page_setup::shift_item_border(tx.conn(), target, BorderDirection::Left))
        .expect_err("must reject");
    assert!(matches!(err, IrError::InvalidConfig(_)), "got {err:?}");
}

#[test]
fn shift_item_border_rejects_at_edge() {
    let (mut db, view_id) = open_db_with_view("v1");
    db.with_lifecycle_tx(|tx| {
        page_setup::ensure_grid(tx.conn(), view_id)?;
        page_setup::add_first_row(tx.conn(), view_id)?;
        page_setup::insert_item_in_row(tx.conn(), view_id, 0, InsertPosition::Right).map(|_| ())
    })
    .unwrap();
    let items = db
        .with_lifecycle_tx(|tx| page_setup::list_grid_items(tx.conn(), view_id))
        .unwrap();
    // Leftmost item has no left neighbour.
    let left_id = items[0].id;
    let err = db
        .with_lifecycle_tx(|tx| page_setup::shift_item_border(tx.conn(), left_id, BorderDirection::Left))
        .expect_err("leftmost + Left must fail");
    assert!(matches!(err, IrError::InvalidConfig(_)), "got {err:?}");
    // Rightmost item has no right neighbour.
    let right_id = items[1].id;
    let err = db
        .with_lifecycle_tx(|tx| page_setup::shift_item_border(tx.conn(), right_id, BorderDirection::Right))
        .expect_err("rightmost + Right must fail");
    assert!(matches!(err, IrError::InvalidConfig(_)), "got {err:?}");
}

// ---------------------------------------------------------------------------
// delete_item
// ---------------------------------------------------------------------------

#[test]
fn delete_item_redistributes_row_evenly() {
    let (mut db, view_id) = open_db_with_view("v1");
    // Row with 3 items → delete middle → 2 items redistributed to 6+6.
    db.with_lifecycle_tx(|tx| {
        page_setup::ensure_grid(tx.conn(), view_id)?;
        page_setup::add_first_row(tx.conn(), view_id)?;
        page_setup::insert_item_in_row(tx.conn(), view_id, 0, InsertPosition::Right)?;
        page_setup::insert_item_in_row(tx.conn(), view_id, 0, InsertPosition::Right)?;
        Ok(())
    })
    .unwrap();
    let items = db
        .with_lifecycle_tx(|tx| page_setup::list_grid_items(tx.conn(), view_id))
        .unwrap();
    assert_eq!(items.len(), 3);
    let middle_id = items[1].id;
    db.with_lifecycle_tx(|tx| page_setup::delete_item(tx.conn(), middle_id))
        .unwrap();
    let items = db
        .with_lifecycle_tx(|tx| page_setup::list_grid_items(tx.conn(), view_id))
        .unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].col_span, 6);
    assert_eq!(items[1].col_span, 6);
    assert_row_partition_invariant(&items);
}

#[test]
fn delete_last_item_in_row_removes_row_and_shifts_indices() {
    let (mut db, view_id) = open_db_with_view("v1");
    // Two rows, each with a single 12-wide item.
    db.with_lifecycle_tx(|tx| {
        page_setup::ensure_grid(tx.conn(), view_id)?;
        page_setup::add_first_row(tx.conn(), view_id)?;
        page_setup::add_row_below(tx.conn(), view_id, 0).map(|_| ())
    })
    .unwrap();
    let items = db
        .with_lifecycle_tx(|tx| page_setup::list_grid_items(tx.conn(), view_id))
        .unwrap();
    assert_eq!(items.len(), 2);
    // Delete the item on row 0 — the row itself disappears and
    // former row 1 shifts down to row 0.
    let row0_id = items[0].id;
    let row1_id = items[1].id;
    db.with_lifecycle_tx(|tx| page_setup::delete_item(tx.conn(), row0_id)).unwrap();
    let items = db
        .with_lifecycle_tx(|tx| page_setup::list_grid_items(tx.conn(), view_id))
        .unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].id, row1_id, "surviving item is the one from row 1");
    assert_eq!(items[0].row_index, 0, "row 1 shifted down to 0");
    assert_row_partition_invariant(&items);
}

// ---------------------------------------------------------------------------
// bind_item_to_slot
// ---------------------------------------------------------------------------

#[test]
fn bind_item_to_slot_updates_and_unbinds() {
    let (mut db, view_id) = open_db_with_view("v1");
    let (item_id, slot_id) = db
        .with_lifecycle_tx(|tx| {
            page_setup::ensure_grid(tx.conn(), view_id)?;
            let item = page_setup::add_first_row(tx.conn(), view_id)?;
            let slot = page_setup::create_slot(
                tx.conn(),
                view_id,
                "lead",
                datei_store_build::ir::SlotKind::Text,
                SlotFlags::default(),
                "head",
                None,
            )?;
            Ok((item, slot))
        })
        .unwrap();
    // Bind.
    db.with_lifecycle_tx(|tx| page_setup::bind_item_to_slot(tx.conn(), item_id, Some(slot_id)))
        .unwrap();
    let items = db
        .with_lifecycle_tx(|tx| page_setup::list_grid_items(tx.conn(), view_id))
        .unwrap();
    assert_eq!(items[0].slot_id, Some(slot_id));
    // Unbind.
    db.with_lifecycle_tx(|tx| page_setup::bind_item_to_slot(tx.conn(), item_id, None))
        .unwrap();
    let items = db
        .with_lifecycle_tx(|tx| page_setup::list_grid_items(tx.conn(), view_id))
        .unwrap();
    assert_eq!(items[0].slot_id, None);
}

#[test]
fn delete_slot_nulls_multiple_item_bindings() {
    let (mut db, view_id) = open_db_with_view("v1");
    // Two items in one row, both bound to the same slot.
    let slot_id = db
        .with_lifecycle_tx(|tx| {
            page_setup::ensure_grid(tx.conn(), view_id)?;
            let item0 = page_setup::add_first_row(tx.conn(), view_id)?;
            let item1 = page_setup::insert_item_in_row(tx.conn(), view_id, 0, InsertPosition::Right)?;
            let slot = page_setup::create_slot(
                tx.conn(),
                view_id,
                "lead",
                datei_store_build::ir::SlotKind::Text,
                SlotFlags::default(),
                "head",
                None,
            )?;
            page_setup::bind_item_to_slot(tx.conn(), item0, Some(slot))?;
            page_setup::bind_item_to_slot(tx.conn(), item1, Some(slot))?;
            Ok(slot)
        })
        .unwrap();
    // Sanity: both items point at the slot.
    let items = db
        .with_lifecycle_tx(|tx| page_setup::list_grid_items(tx.conn(), view_id))
        .unwrap();
    assert_eq!(items[0].slot_id, Some(slot_id));
    assert_eq!(items[1].slot_id, Some(slot_id));
    // Delete the slot → both bindings NULLed (FK ON DELETE SET NULL).
    db.with_lifecycle_tx(|tx| page_setup::delete_slot(tx.conn(), slot_id)).unwrap();
    let items = db
        .with_lifecycle_tx(|tx| page_setup::list_grid_items(tx.conn(), view_id))
        .unwrap();
    assert_eq!(items[0].slot_id, None);
    assert_eq!(items[1].slot_id, None);
}

// ---------------------------------------------------------------------------
// Property test — row-partition invariant under randomised ops
// ---------------------------------------------------------------------------

#[test]
fn row_partition_invariant_holds_after_random_ops() {
    // Small, deterministic LCG so the test is reproducible without a
    // random-number dep.
    struct Lcg(u64);
    impl Lcg {
        fn next(&mut self) -> u32 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (self.0 >> 32) as u32
        }
    }

    let (mut db, view_id) = open_db_with_view("v1");
    db.with_lifecycle_tx(|tx| {
        page_setup::ensure_grid(tx.conn(), view_id)?;
        page_setup::add_first_row(tx.conn(), view_id).map(|_| ())
    })
    .unwrap();

    let mut rng = Lcg(0xC0FFEE);
    for _ in 0..200 {
        // Snapshot current state.
        let items = db
            .with_lifecycle_tx(|tx| page_setup::list_grid_items(tx.conn(), view_id))
            .unwrap();
        let row_count: u32 = items.iter().map(|i| i.row_index).max().map_or(0, |m| m + 1);

        let op = rng.next() % 6;
        let _ = db.with_lifecycle_tx(|tx| -> Result<(), IrError> {
            match op {
                0 => {
                    // Add row above a random existing row.
                    if row_count > 0 {
                        let r = rng.next() % row_count;
                        page_setup::add_row_above(tx.conn(), view_id, r).map(|_| ())?;
                    }
                }
                1 => {
                    // Add row below a random existing row.
                    if row_count > 0 {
                        let r = rng.next() % row_count;
                        page_setup::add_row_below(tx.conn(), view_id, r).map(|_| ())?;
                    }
                }
                2 => {
                    // Insert into a random row (may fail with
                    // InvalidConfig if row is full; that's fine).
                    if row_count > 0 {
                        let r = rng.next() % row_count;
                        let pos = if rng.next().is_multiple_of(2) {
                            InsertPosition::Left
                        } else {
                            InsertPosition::Right
                        };
                        let _ = page_setup::insert_item_in_row(tx.conn(), view_id, r, pos);
                    }
                }
                3 => {
                    // Delete a random item.
                    if !items.is_empty() {
                        let idx = (rng.next() as usize) % items.len();
                        let _ = page_setup::delete_item(tx.conn(), items[idx].id);
                    }
                }
                4 => {
                    // Shift a random item's border left (may fail at
                    // edge or if neighbour col_span=1; also fine).
                    if !items.is_empty() {
                        let idx = (rng.next() as usize) % items.len();
                        let _ = page_setup::shift_item_border(tx.conn(), items[idx].id, BorderDirection::Left);
                    }
                }
                _ => {
                    // Shift right.
                    if !items.is_empty() {
                        let idx = (rng.next() as usize) % items.len();
                        let _ = page_setup::shift_item_border(tx.conn(), items[idx].id, BorderDirection::Right);
                    }
                }
            }
            Ok(())
        });

        // Ensure we always have at least one row so add_first_row
        // isn't the only next legal op.
        let items_after = db
            .with_lifecycle_tx(|tx| page_setup::list_grid_items(tx.conn(), view_id))
            .unwrap();
        if items_after.is_empty() {
            db.with_lifecycle_tx(|tx| page_setup::add_first_row(tx.conn(), view_id).map(|_| ()))
                .unwrap();
        }

        // Re-fetch and check the invariant.
        let items = db
            .with_lifecycle_tx(|tx| page_setup::list_grid_items(tx.conn(), view_id))
            .unwrap();
        assert_row_partition_invariant(&items);
    }
}

// ---------------------------------------------------------------------------
// Slot CRUD — preserved from v18
// ---------------------------------------------------------------------------

#[test]
fn slot_name_must_be_unique_per_view() {
    let (mut db, view_id) = open_db_with_view("v1");
    db.with_lifecycle_tx(|tx| {
        page_setup::create_slot(
            tx.conn(),
            view_id,
            "lead",
            datei_store_build::ir::SlotKind::Text,
            SlotFlags::default(),
            "head",
            None,
        )
        .map(|_| ())
    })
    .unwrap();
    let err = db
        .with_lifecycle_tx(|tx| {
            page_setup::create_slot(
                tx.conn(),
                view_id,
                "lead",
                datei_store_build::ir::SlotKind::Text,
                SlotFlags::default(),
                "head",
                None,
            )
            .map(|_| ())
        })
        .expect_err("duplicate slot name must fail");
    // The token-collision check fires before the DB UNIQUE constraint,
    // so a duplicate name surfaces as an InvalidConfig naming the clash.
    let msg = err.to_string();
    assert!(
        msg.contains("collides") || msg.contains("UNIQUE") || msg.contains("unique"),
        "expected a collision/UNIQUE error, got {msg}"
    );
}

#[test]
fn a_duplicate_slot_name_is_rejected() {
    let (mut db, view_id) = open_db_with_view("v1");
    let create = |db: &mut IrDb| {
        db.with_lifecycle_tx(|tx| {
            page_setup::create_slot(
                tx.conn(),
                view_id,
                "fassung-ta",
                datei_store_build::ir::SlotKind::Text,
                SlotFlags::default(),
                "head",
                None,
            )
            .map(|_| ())
        })
    };
    create(&mut db).unwrap();
    assert!(create(&mut db).is_err(), "a view holds one slot per name");
}

#[test]
fn a_slot_name_outside_the_rule_is_refused_on_create_and_rename() {
    let (mut db, view_id) = open_db_with_view("v1");
    let slot = db
        .with_lifecycle_tx(|tx| {
            page_setup::create_slot(
                tx.conn(),
                view_id,
                "lead",
                datei_store_build::ir::SlotKind::Text,
                SlotFlags::default(),
                "head",
                None,
            )
        })
        .unwrap();
    for name in ["Fassung TA", "not a valid ident", "main_text"] {
        let created = db.with_lifecycle_tx(|tx| {
            page_setup::create_slot(
                tx.conn(),
                view_id,
                name,
                datei_store_build::ir::SlotKind::Text,
                SlotFlags::default(),
                "head",
                None,
            )
            .map(|_| ())
        });
        assert!(matches!(created, Err(IrError::InvalidConfig(_))), "{name}");
        let renamed = db
            .with_lifecycle_tx(|tx| page_setup::update_slot(tx.conn(), slot, name, SlotFlags::default(), "head", None));
        assert!(matches!(renamed, Err(IrError::InvalidConfig(_))), "{name}");
    }
}

#[test]
fn slot_name_without_alphanumerics_is_rejected() {
    // A blank name is invalid.
    let (mut db, view_id) = open_db_with_view("v1");
    let err = db
        .with_lifecycle_tx(|tx| {
            page_setup::create_slot(
                tx.conn(),
                view_id,
                "   ",
                datei_store_build::ir::SlotKind::Text,
                SlotFlags::default(),
                "head",
                None,
            )
            .map(|_| ())
        })
        .expect_err("blank name must fail");
    assert!(matches!(err, IrError::InvalidConfig(_)), "got {err:?}");
}

#[test]
fn update_slot_rewrites_flags_and_picker() {
    let (mut db, view_id) = open_db_with_view("v1");
    let slot_id = db
        .with_lifecycle_tx(|tx| {
            page_setup::create_slot(
                tx.conn(),
                view_id,
                "lead",
                datei_store_build::ir::SlotKind::Text,
                SlotFlags::default(),
                "head",
                None,
            )
        })
        .unwrap();
    db.with_lifecycle_tx(|tx| {
        page_setup::update_slot(
            tx.conn(),
            slot_id,
            "lead",
            SlotFlags {
                ignore_chunk_boundaries: false,
                dom_equivalent: false,
                keep_only_targets_of_chunk_refs: true,
                keep_only_sources_linking_to_chunk: true,
                unreached_entries: UnreachedEntries::Hide,
            },
            "titlePage",
            Some(r#"[{"attr":"type","op":"eq","value":"main"}]"#),
        )
    })
    .unwrap();
    let slot = db
        .with_lifecycle_tx(|tx| page_setup::get_slot(tx.conn(), slot_id))
        .unwrap()
        .expect("slot must exist");
    assert!(!slot.ignore_chunk_boundaries);
    assert!(!slot.dom_equivalent);
    assert!(slot.keep_only_targets_of_chunk_refs);
    assert!(slot.keep_only_sources_linking_to_chunk);
    assert_eq!(slot.unreached_entries, UnreachedEntries::Hide);
    assert_eq!(slot.picker_element, "titlePage");
    assert_eq!(
        slot.picker_attributes_json.as_deref(),
        Some(r#"[{"attr":"type","op":"eq","value":"main"}]"#)
    );
}

// ---------------------------------------------------------------------------
// `seed_default` — the default page setup every view is created with: a
// grid with one empty full-width item and no slots.
// ---------------------------------------------------------------------------

#[test]
fn seed_default_creates_a_grid_with_one_empty_item() {
    let (mut db, view_id) = open_db_with_view("v");
    db.with_lifecycle_tx(|tx| page_setup::seed_default(tx.conn(), view_id)).unwrap();

    let (grid, items, slots) = db
        .with_lifecycle_tx(|tx| {
            Ok::<_, IrError>((
                page_setup::get_grid(tx.conn(), view_id)?,
                page_setup::list_grid_items(tx.conn(), view_id)?,
                page_setup::list_slots(tx.conn(), view_id)?,
            ))
        })
        .unwrap();

    assert!(grid.is_some(), "grid present");
    assert_eq!(items.len(), 1, "exactly one item");
    assert_eq!(items[0].col_span, 12, "full width");
    assert!(slots.is_empty(), "no slots seeded");
    assert_eq!(
        items[0].slot_id, None,
        "the item is unbound — it renders an empty cell until the operator builds a slot"
    );
}

#[test]
fn seed_default_is_idempotent() {
    let (mut db, view_id) = open_db_with_view("v");
    for _ in 0..3 {
        db.with_lifecycle_tx(|tx| page_setup::seed_default(tx.conn(), view_id)).unwrap();
    }
    let (items, slots) = db
        .with_lifecycle_tx(|tx| {
            Ok::<_, IrError>((
                page_setup::list_grid_items(tx.conn(), view_id)?,
                page_setup::list_slots(tx.conn(), view_id)?,
            ))
        })
        .unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(slots.len(), 0);
}

#[test]
fn seed_default_leaves_an_operator_edited_grid_untouched() {
    let (mut db, view_id) = open_db_with_view("v");
    db.with_lifecycle_tx(|tx| {
        page_setup::seed_default(tx.conn(), view_id)?;
        // Operator adds a second row; a later reseed must not touch it.
        page_setup::add_row_below(tx.conn(), view_id, 0).map(|_| ())
    })
    .unwrap();

    db.with_lifecycle_tx(|tx| page_setup::seed_default(tx.conn(), view_id)).unwrap();

    let items = db
        .with_lifecycle_tx(|tx| page_setup::list_grid_items(tx.conn(), view_id))
        .unwrap();
    assert_eq!(items.len(), 2, "the operator's second row survives");
}

// ---------------------------------------------------------------------------
// Row spans: coverage invariant and span edits
// ---------------------------------------------------------------------------

type Item = datei_store_build::ir::types::PageSetupGridItem;

/// Assert every position (row, column) in 0..rows x 0..12 is covered by
/// exactly one item, and that each row's own items lie within its free runs.
fn assert_coverage_invariant(items: &[Item]) {
    let rows = items.iter().map(|i| i.row_index + i.row_span).max().unwrap();
    for row in 0..rows {
        for col in 0..12 {
            let holders = items
                .iter()
                .filter(|i| {
                    i.row_index <= row
                        && row < i.row_index + i.row_span
                        && i.col_start <= col
                        && col < i.col_start + i.col_span
                })
                .count();
            assert_eq!(holders, 1, "position (row {row}, col {col}): {items:?}");
        }
        let runs = page_setup::free_runs(items, row);
        for own in items.iter().filter(|i| i.row_index == row) {
            assert!(
                runs.iter()
                    .any(|&(s, n)| s <= own.col_start && own.col_start + own.col_span <= s + n),
                "row {row}: own item {own:?} outside free runs {runs:?}"
            );
        }
    }
}

/// Rows of `(col_start, col_span)` for the items anchored in `row`.
fn row_cells(items: &[Item], row: u32) -> Vec<(u32, u32)> {
    items
        .iter()
        .filter(|i| i.row_index == row)
        .map(|i| (i.col_start, i.col_span))
        .collect()
}

/// A grid whose rows hold `cols[r]` evenly split items; returns the items.
fn grid_with_rows(db: &mut IrDb, view_id: ViewId, cols: &[u32]) -> Vec<Item> {
    db.with_lifecycle_tx(|tx| {
        let c = tx.conn();
        page_setup::ensure_grid(c, view_id)?;
        page_setup::add_first_row(c, view_id)?;
        for r in 1..cols.len() as u32 {
            page_setup::add_row_below(c, view_id, r - 1)?;
        }
        for (r, &n) in cols.iter().enumerate() {
            for _ in 1..n {
                page_setup::insert_item_in_row(c, view_id, r as u32, InsertPosition::Right)?;
            }
        }
        page_setup::list_grid_items(c, view_id)
    })
    .unwrap()
}

fn items_of(db: &mut IrDb, view_id: ViewId) -> Vec<Item> {
    db.with_lifecycle_tx(|tx| page_setup::list_grid_items(tx.conn(), view_id))
        .unwrap()
}

fn set_span(db: &mut IrDb, view_id: ViewId, item: &Item, n: u32) -> Result<(), IrError> {
    db.with_lifecycle_tx(|tx| page_setup::set_row_span(tx.conn(), view_id, item.id, n))
}

#[test]
fn extending_absorbs_and_trims_empty_cells_below() {
    let (mut db, view_id) = open_db_with_view("v1");
    let items = grid_with_rows(&mut db, view_id, &[2, 3]);
    set_span(&mut db, view_id, &items[0], 2).unwrap();
    let after = items_of(&mut db, view_id);
    assert_coverage_invariant(&after);
    // (0..4) absorbed whole; (4..8) trimmed to its part outside 0..6.
    assert_eq!(row_cells(&after, 1), vec![(6, 2), (8, 4)]);
    assert_eq!(after[0].row_span, 2);
}

#[test]
fn extending_over_the_middle_of_an_empty_cell_splits_it() {
    let (mut db, view_id) = open_db_with_view("v1");
    let items = grid_with_rows(&mut db, view_id, &[3, 1]);
    set_span(&mut db, view_id, &items[1], 2).unwrap();
    let after = items_of(&mut db, view_id);
    assert_coverage_invariant(&after);
    assert_eq!(row_cells(&after, 1), vec![(0, 4), (8, 4)]);
}

#[test]
fn extending_onto_a_bound_cell_is_refused() {
    let (mut db, view_id) = open_db_with_view("v1");
    let items = grid_with_rows(&mut db, view_id, &[1, 2]);
    db.with_lifecycle_tx(|tx| {
        let slot = page_setup::create_slot(
            tx.conn(),
            view_id,
            "s",
            datei_store_build::ir::SlotKind::Text,
            SlotFlags::default(),
            "head",
            None,
        )?;
        page_setup::bind_item_to_slot(tx.conn(), items[2].id, Some(slot))
    })
    .unwrap();
    let before = items_of(&mut db, view_id);
    let err = set_span(&mut db, view_id, &items[0], 2).unwrap_err();
    assert!(matches!(err, IrError::InvalidConfig(_)), "{err:?}");
    assert_eq!(items_of(&mut db, view_id), before);
}

#[test]
fn row_span_past_the_last_row_or_zero_is_refused() {
    let (mut db, view_id) = open_db_with_view("v1");
    let items = grid_with_rows(&mut db, view_id, &[1, 1]);
    assert!(set_span(&mut db, view_id, &items[0], 3).is_err());
    assert!(set_span(&mut db, view_id, &items[1], 2).is_err());
    assert!(set_span(&mut db, view_id, &items[0], 0).is_err());
    assert_eq!(items_of(&mut db, view_id), items);
}

#[test]
fn shrinking_fills_freed_positions_with_empty_items() {
    let (mut db, view_id) = open_db_with_view("v1");
    let items = grid_with_rows(&mut db, view_id, &[2, 1, 1]);
    set_span(&mut db, view_id, &items[0], 3).unwrap();
    let spanned = items_of(&mut db, view_id);
    assert_coverage_invariant(&spanned);
    set_span(&mut db, view_id, &items[0], 1).unwrap();
    let after = items_of(&mut db, view_id);
    assert_coverage_invariant(&after);
    assert_eq!(row_cells(&after, 1), vec![(0, 6), (6, 6)]);
    assert_eq!(row_cells(&after, 2), vec![(0, 6), (6, 6)]);
    assert!(after.iter().all(|i| i.row_span == 1));
}

#[test]
fn deleting_a_spanning_item_frees_its_covered_positions() {
    let (mut db, view_id) = open_db_with_view("v1");
    let items = grid_with_rows(&mut db, view_id, &[2, 1]);
    set_span(&mut db, view_id, &items[0], 2).unwrap();
    db.with_lifecycle_tx(|tx| page_setup::delete_item(tx.conn(), items[0].id))
        .unwrap();
    let after = items_of(&mut db, view_id);
    assert_coverage_invariant(&after);
    assert_eq!(row_cells(&after, 0), vec![(0, 12)]);
    assert_eq!(row_cells(&after, 1), vec![(0, 6), (6, 6)]);
}

#[test]
fn a_row_covered_from_above_survives_deleting_its_own_items() {
    let (mut db, view_id) = open_db_with_view("v1");
    let items = grid_with_rows(&mut db, view_id, &[1, 2]);
    // Row 0's single item spans both rows, leaving row 1 with no own items.
    set_span(&mut db, view_id, &items[0], 2).unwrap();
    let spanned = items_of(&mut db, view_id);
    assert!(row_cells(&spanned, 1).is_empty());
    assert_coverage_invariant(&spanned);

    // Row 2 shape: a covered row with one own item, whose deletion must not
    // collapse the row.
    let (mut db, view_id) = open_db_with_view("v2");
    let items = grid_with_rows(&mut db, view_id, &[2, 1]);
    set_span(&mut db, view_id, &items[0], 2).unwrap();
    let own = items_of(&mut db, view_id).into_iter().find(|i| i.row_index == 1).unwrap();
    db.with_lifecycle_tx(|tx| page_setup::delete_item(tx.conn(), own.id)).unwrap();
    let after = items_of(&mut db, view_id);
    assert_coverage_invariant(&after);
    assert_eq!(row_cells(&after, 1), vec![(6, 6)]);
}

/// A 5-row grid whose row 1 holds a span-3 item (rows 1..=3, columns 0..6)
/// next to one empty item.
fn grid_with_span_three(slug: &str) -> (IrDb, ViewId, Item) {
    let (mut db, view_id) = open_db_with_view(slug);
    let items = grid_with_rows(&mut db, view_id, &[1, 2, 1, 1, 1]);
    set_span(&mut db, view_id, &items[1], 3).unwrap();
    let spanned = items_of(&mut db, view_id).into_iter().find(|i| i.row_span == 3).unwrap();
    assert_coverage_invariant(&items_of(&mut db, view_id));
    (db, view_id, spanned)
}

fn find_item(items: &[Item], id: datei_store_build::ir::types::GridItemId) -> Item {
    items.iter().find(|i| i.id == id).unwrap().clone()
}

#[test]
fn a_row_inserted_above_the_anchor_shifts_the_span_unchanged() {
    let (mut db, view_id, span) = grid_with_span_three("v1");
    db.with_lifecycle_tx(|tx| page_setup::add_row_above(tx.conn(), view_id, span.row_index))
        .unwrap();
    let after = items_of(&mut db, view_id);
    assert_coverage_invariant(&after);
    let moved = find_item(&after, span.id);
    assert_eq!((moved.row_index, moved.row_span), (span.row_index + 1, 3));
    assert_eq!(row_cells(&after, span.row_index), vec![(0, 12)]);
}

#[test]
fn a_row_inserted_strictly_inside_a_span_extends_it() {
    let (mut db, view_id, span) = grid_with_span_three("v1");
    let new_row = db
        .with_lifecycle_tx(|tx| page_setup::add_row_below(tx.conn(), view_id, span.row_index))
        .unwrap();
    assert_eq!(new_row, span.row_index + 1);
    let after = items_of(&mut db, view_id);
    assert_coverage_invariant(&after);
    let grown = find_item(&after, span.id);
    assert_eq!((grown.row_index, grown.row_span), (span.row_index, 4));
    assert_eq!(row_cells(&after, new_row), vec![(6, 6)]);

    let (mut db, view_id, span) = grid_with_span_three("v2");
    db.with_lifecycle_tx(|tx| page_setup::add_row_above(tx.conn(), view_id, span.row_index + 2))
        .unwrap();
    let after = items_of(&mut db, view_id);
    assert_coverage_invariant(&after);
    assert_eq!(find_item(&after, span.id).row_span, 4);
    assert_eq!(row_cells(&after, span.row_index + 2), vec![(6, 6)]);
}

#[test]
fn a_row_inserted_below_the_last_covered_row_leaves_the_span_alone() {
    let (mut db, view_id, span) = grid_with_span_three("v1");
    let last = span.row_index + span.row_span - 1;
    db.with_lifecycle_tx(|tx| page_setup::add_row_below(tx.conn(), view_id, last))
        .unwrap();
    let after = items_of(&mut db, view_id);
    assert_coverage_invariant(&after);
    let same = find_item(&after, span.id);
    assert_eq!((same.row_index, same.row_span), (span.row_index, 3));
    assert_eq!(row_cells(&after, last + 1), vec![(0, 12)]);
}

#[test]
fn a_row_inserted_around_a_mid_row_span_gets_one_item_per_free_run() {
    let (mut db, view_id) = open_db_with_view("v1");
    let items = grid_with_rows(&mut db, view_id, &[3, 3, 3]);
    // Middle item of row 0 (columns 4..8) spans rows 0..=2.
    set_span(&mut db, view_id, &items[1], 3).unwrap();
    let span = items_of(&mut db, view_id).into_iter().find(|i| i.row_span == 3).unwrap();
    db.with_lifecycle_tx(|tx| page_setup::add_row_below(tx.conn(), view_id, 0))
        .unwrap();
    let after = items_of(&mut db, view_id);
    assert_coverage_invariant(&after);
    assert_eq!(find_item(&after, span.id).row_span, 4);
    assert_eq!(row_cells(&after, 1), vec![(0, 4), (8, 4)]);
}

#[test]
fn removing_a_row_beside_and_below_a_span_keeps_the_span_whole() {
    let (mut db, view_id, span) = grid_with_span_three("v1");
    let last = span.row_index + span.row_span - 1;
    // The covered rows' own items hold columns 6..12; deleting one keeps the
    // row because the span still covers it.
    let own = items_of(&mut db, view_id).into_iter().find(|i| i.row_index == last).unwrap();
    db.with_lifecycle_tx(|tx| page_setup::delete_item(tx.conn(), own.id)).unwrap();
    let after = items_of(&mut db, view_id);
    assert_coverage_invariant(&after);
    assert_eq!(find_item(&after, span.id).row_span, 3);
    assert_eq!(row_cells(&after, last), vec![(6, 6)]);

    // A row below the span that empties is removed and the span is untouched.
    let below = items_of(&mut db, view_id)
        .into_iter()
        .find(|i| i.row_index == last + 1)
        .unwrap();
    db.with_lifecycle_tx(|tx| page_setup::delete_item(tx.conn(), below.id)).unwrap();
    let after = items_of(&mut db, view_id);
    assert_coverage_invariant(&after);
    assert_eq!(find_item(&after, span.id).row_span, 3);
}

// ---------------------------------------------------------------------------
// Column operations beside spans: a covered column is a wall
// ---------------------------------------------------------------------------

/// Rows `[3, 2, 1]`; the middle item of row 0 (columns 4..8) spans all three
/// rows, so rows 1 and 2 are free over columns 0..4 and 8..12.
fn grid_with_middle_span(slug: &str) -> (IrDb, ViewId, Item) {
    let (mut db, view_id) = open_db_with_view(slug);
    let items = grid_with_rows(&mut db, view_id, &[3, 2, 2]);
    set_span(&mut db, view_id, &items[1], 3).unwrap();
    let after = items_of(&mut db, view_id);
    assert_coverage_invariant(&after);
    let span = after.iter().find(|i| i.row_span == 3).unwrap().clone();
    (db, view_id, span)
}

fn own_items(items: &[Item], row: u32) -> Vec<Item> {
    let mut own: Vec<Item> = items.iter().filter(|i| i.row_index == row).cloned().collect();
    own.sort_by_key(|i| i.col_start);
    own
}

fn insert_at(db: &mut IrDb, view_id: ViewId, row: u32, pos: InsertPosition) {
    db.with_lifecycle_tx(|tx| page_setup::insert_item_in_row(tx.conn(), view_id, row, pos))
        .unwrap();
}

#[test]
fn insert_at_row_edges_joins_the_outer_free_runs() {
    let (mut db, view_id, span) = grid_with_middle_span("v1");
    // Row 1: own items (0,4) and (8,4).
    insert_at(&mut db, view_id, 1, InsertPosition::Left);
    let after = items_of(&mut db, view_id);
    assert_coverage_invariant(&after);
    assert_eq!(row_cells(&after, 1), vec![(0, 2), (2, 2), (8, 4)]);
    insert_at(&mut db, view_id, 1, InsertPosition::Right);
    let after = items_of(&mut db, view_id);
    assert_coverage_invariant(&after);
    assert_eq!(
        own_items(&after, 1)
            .iter()
            .map(|i| (i.col_start, i.col_span))
            .collect::<Vec<_>>(),
        vec![(0, 2), (2, 2), (8, 2), (10, 2)]
    );
    assert_eq!(find_item(&after, span.id), span);
}

#[test]
fn insert_beside_a_span_in_its_anchor_row_keeps_the_span_columns() {
    let (mut db, view_id, span) = grid_with_middle_span("v1");
    insert_at(&mut db, view_id, 0, InsertPosition::Left);
    insert_at(&mut db, view_id, 0, InsertPosition::Right);
    let after = items_of(&mut db, view_id);
    assert_coverage_invariant(&after);
    assert_eq!(find_item(&after, span.id), span);
    assert_eq!(row_cells(&after, 0).len(), 5, "two items inserted: {after:?}");
}

#[test]
fn insert_is_refused_when_the_edge_free_run_is_full() {
    let (mut db, view_id) = open_db_with_view("v1");
    let items = grid_with_rows(&mut db, view_id, &[1, 1]);
    set_span(&mut db, view_id, &items[0], 2).unwrap();
    // Row 1 is fully covered by the span: no free run to insert into.
    let err = db
        .with_lifecycle_tx(|tx| page_setup::insert_item_in_row(tx.conn(), view_id, 1, InsertPosition::Left))
        .unwrap_err();
    assert!(matches!(err, IrError::InvalidConfig(_)), "{err:?}");
    assert_coverage_invariant(&items_of(&mut db, view_id));
}

#[test]
fn insert_between_is_refused_across_a_covered_column() {
    let (mut db, view_id, _span) = grid_with_middle_span("v1");
    let after = items_of(&mut db, view_id);
    let left = own_items(&after, 1)[0].clone();
    let before = items_of(&mut db, view_id);
    let err = db
        .with_lifecycle_tx(|tx| page_setup::insert_item_between(tx.conn(), left.id))
        .unwrap_err();
    assert!(matches!(err, IrError::InvalidConfig(_)), "{err:?}");
    assert_eq!(items_of(&mut db, view_id), before);
}

#[test]
fn insert_between_within_a_run_beside_a_span_is_allowed() {
    let (mut db, view_id, span) = grid_with_middle_span("v1");
    insert_at(&mut db, view_id, 1, InsertPosition::Left);
    let left = own_items(&items_of(&mut db, view_id), 1)[0].clone();
    db.with_lifecycle_tx(|tx| page_setup::insert_item_between(tx.conn(), left.id))
        .unwrap();
    let after = items_of(&mut db, view_id);
    assert_coverage_invariant(&after);
    assert_eq!(own_items(&after, 1).len(), 4);
    assert_eq!(find_item(&after, span.id), span);
}

#[test]
fn insert_between_is_refused_for_a_spanning_item_and_its_neighbour() {
    let (mut db, view_id, span) = grid_with_middle_span("v1");
    let before = items_of(&mut db, view_id);
    let err = db
        .with_lifecycle_tx(|tx| page_setup::insert_item_between(tx.conn(), span.id))
        .unwrap_err();
    assert!(matches!(err, IrError::InvalidConfig(_)), "{err:?}");
    let first = own_items(&before, 0)[0].clone();
    let err = db
        .with_lifecycle_tx(|tx| page_setup::insert_item_between(tx.conn(), first.id))
        .unwrap_err();
    assert!(matches!(err, IrError::InvalidConfig(_)), "{err:?}");
    assert_eq!(items_of(&mut db, view_id), before);
}

#[test]
fn border_shift_into_a_covered_column_is_refused() {
    let (mut db, view_id, span) = grid_with_middle_span("v1");
    let before = items_of(&mut db, view_id);
    let left = own_items(&before, 1)[0].clone();
    let err = db
        .with_lifecycle_tx(|tx| page_setup::shift_item_border(tx.conn(), left.id, BorderDirection::Right))
        .unwrap_err();
    assert!(matches!(err, IrError::InvalidConfig(_)), "{err:?}");
    // A normal item's border beside the span in the anchor row, and the
    // spanning item's own border, stay put as well.
    let anchor = own_items(&before, 0);
    for (item, dir) in [
        (&anchor[0], BorderDirection::Right),
        (&anchor[2], BorderDirection::Left),
        (&span, BorderDirection::Left),
        (&span, BorderDirection::Right),
    ] {
        let err = db
            .with_lifecycle_tx(|tx| page_setup::shift_item_border(tx.conn(), item.id, dir))
            .unwrap_err();
        assert!(matches!(err, IrError::InvalidConfig(_)), "{err:?}");
    }
    assert_eq!(items_of(&mut db, view_id), before);
}

#[test]
fn swap_is_refused_across_a_covered_column_and_for_a_spanning_item() {
    let (mut db, view_id, span) = grid_with_middle_span("v1");
    let before = items_of(&mut db, view_id);
    let row1 = own_items(&before, 1);
    let anchor = own_items(&before, 0);
    for (item, dir) in [
        (&row1[0], BorderDirection::Right),
        (&row1[1], BorderDirection::Left),
        (&span, BorderDirection::Left),
        (&anchor[0], BorderDirection::Right),
    ] {
        let err = db
            .with_lifecycle_tx(|tx| page_setup::swap_adjacent_items(tx.conn(), item.id, dir))
            .unwrap_err();
        assert!(matches!(err, IrError::InvalidConfig(_)), "{err:?}");
    }
    assert_eq!(items_of(&mut db, view_id), before);
}

#[test]
fn swap_within_a_free_run_beside_a_span_is_allowed() {
    let (mut db, view_id, span) = grid_with_middle_span("v1");
    insert_at(&mut db, view_id, 1, InsertPosition::Left);
    let first = own_items(&items_of(&mut db, view_id), 1)[0].clone();
    db.with_lifecycle_tx(|tx| page_setup::swap_adjacent_items(tx.conn(), first.id, BorderDirection::Right))
        .unwrap();
    let after = items_of(&mut db, view_id);
    assert_coverage_invariant(&after);
    assert_eq!(find_item(&after, first.id).col_start, 2);
    assert_eq!(find_item(&after, span.id), span);
}

#[test]
fn deleting_a_normal_item_beside_a_span_keeps_coverage_below() {
    let (mut db, view_id, span) = grid_with_middle_span("v1");
    let before = items_of(&mut db, view_id);
    let victim = own_items(&before, 0)[0].clone();
    db.with_lifecycle_tx(|tx| page_setup::delete_item(tx.conn(), victim.id))
        .unwrap();
    let after = items_of(&mut db, view_id);
    assert_coverage_invariant(&after);
    assert_eq!(find_item(&after, span.id), span);
    // The left segment lost its only item: an empty item takes it.
    assert_eq!(row_cells(&after, 0).len(), 3);
    assert!(own_items(&after, 0).iter().any(|i| i.col_start == 0));
}

#[test]
fn deleting_one_of_many_beside_a_span_redistributes_only_its_segment() {
    let (mut db, view_id) = open_db_with_view("v1");
    // Row 0: four items (0,3) (3,3) (6,3) (9,3); the second spans two rows.
    let items = grid_with_rows(&mut db, view_id, &[4, 1]);
    set_span(&mut db, view_id, &items[1], 2).unwrap();
    insert_at(&mut db, view_id, 0, InsertPosition::Right);
    let before = items_of(&mut db, view_id);
    assert_coverage_invariant(&before);
    let span = before.iter().find(|i| i.row_span == 2).unwrap().clone();
    let victim = own_items(&before, 0).into_iter().rfind(|i| i.row_span == 1).unwrap();
    db.with_lifecycle_tx(|tx| page_setup::delete_item(tx.conn(), victim.id))
        .unwrap();
    let after = items_of(&mut db, view_id);
    assert_coverage_invariant(&after);
    assert_eq!(find_item(&after, span.id), span);
}

#[test]
fn deleting_a_spanning_item_redistributes_its_row_segments() {
    let (mut db, view_id, span) = grid_with_middle_span("v1");
    db.with_lifecycle_tx(|tx| page_setup::delete_item(tx.conn(), span.id)).unwrap();
    let after = items_of(&mut db, view_id);
    assert_coverage_invariant(&after);
    assert!(after.iter().all(|i| i.row_span == 1));
    assert_eq!(row_cells(&after, 0), vec![(0, 6), (6, 6)]);
}

#[test]
fn insert_item_in_a_nonexistent_row_is_refused() {
    let (mut db, view_id) = open_db_with_view("v1");
    grid_with_rows(&mut db, view_id, &[1, 1]);
    let err = db
        .with_lifecycle_tx(|tx| page_setup::insert_item_in_row(tx.conn(), view_id, 2, InsertPosition::Right))
        .unwrap_err();
    assert!(matches!(err, IrError::InvalidConfig(_)), "{err:?}");
}

#[test]
fn a_row_inserted_inside_a_full_width_span_holds_no_item_and_keeps_coverage() {
    let (mut db, view_id) = open_db_with_view("v1");
    let items = grid_with_rows(&mut db, view_id, &[1, 1]);
    set_span(&mut db, view_id, &items[0], 2).unwrap();
    let new_row = db
        .with_lifecycle_tx(|tx| page_setup::add_row_below(tx.conn(), view_id, 0))
        .unwrap();
    assert_eq!(new_row, 1);
    let after = items_of(&mut db, view_id);
    assert_coverage_invariant(&after);
    assert!(row_cells(&after, 1).is_empty());
    assert_eq!(after.iter().find(|i| i.row_index == 0).unwrap().row_span, 3);
}

#[test]
fn check_coverage_refuses_holes_overflow_and_zero_spans() {
    assert!(page_setup::check_coverage(&[(0, 0, 12, 1)]).is_ok());
    assert!(page_setup::check_coverage(&[(0, 0, 6, 1)]).is_err());
    assert!(page_setup::check_coverage(&[(0, 6, 12, 1)]).is_err());
    assert!(page_setup::check_coverage(&[(0, u32::MAX, 2, 1)]).is_err());
    assert!(page_setup::check_coverage(&[(0, 0, 0, 1)]).is_err());
    assert!(page_setup::check_coverage(&[(0, 0, 12, 0)]).is_err());
    assert!(page_setup::check_coverage(&[(0, 0, 12, 2), (1, 0, 12, 1)]).is_err());
}

#[test]
fn extend_down_then_shrink_up_restores_the_grid_and_a_bound_cell_refuses() {
    let (mut db, view_id) = open_db_with_view("rowspan-roundtrip");
    let items = grid_with_rows(&mut db, view_id, &[2, 2]);
    let before = items_of(&mut db, view_id);
    let top = items[0].clone();
    assert!(page_setup::can_extend_down(&before, &top));

    set_span(&mut db, view_id, &top, top.row_span + 1).unwrap();
    let spanned = items_of(&mut db, view_id);
    assert_coverage_invariant(&spanned);
    set_span(&mut db, view_id, &top, top.row_span).unwrap();
    let after = items_of(&mut db, view_id);
    assert_coverage_invariant(&after);
    let key = |v: &[Item]| {
        let mut k: Vec<_> = v.iter().map(|i| (i.row_index, i.col_start, i.col_span, i.row_span)).collect();
        k.sort();
        k
    };
    assert_eq!(key(&before), key(&after));

    // A bound cell below refuses, and the predicate agrees.
    let below = after
        .iter()
        .find(|i| i.row_index == 1 && i.col_start == top.col_start)
        .unwrap()
        .clone();
    db.with_lifecycle_tx(|tx| {
        let slot = page_setup::create_slot(
            tx.conn(),
            view_id,
            "s",
            datei_store_build::ir::types::SlotKind::Text,
            SlotFlags::default(),
            "p",
            None,
        )?;
        page_setup::bind_item_to_slot(tx.conn(), below.id, Some(slot))
    })
    .unwrap();
    let bound = items_of(&mut db, view_id);
    assert!(!page_setup::can_extend_down(&bound, &top));
    assert!(set_span(&mut db, view_id, &top, 2).is_err());
}

/// A 4-row grid with a span, a bound cell and a span reaching the last row,
/// the same on every call so item ids repeat across fixtures.
fn mixed_span_grid(slug: &str) -> (IrDb, ViewId) {
    let (mut db, view_id) = open_db_with_view(slug);
    let items = grid_with_rows(&mut db, view_id, &[2, 3, 1, 2]);
    set_span(&mut db, view_id, &items[0], 2).unwrap();
    let now = items_of(&mut db, view_id);
    let bound_target = now.iter().find(|i| i.row_index == 2).expect("row 2 has an item").clone();
    let last_row_item = now
        .iter()
        .find(|i| i.row_index == 3 && i.col_start > 0)
        .expect("row 3 has a second item")
        .clone();
    db.with_lifecycle_tx(|tx| {
        let slot = page_setup::create_slot(
            tx.conn(),
            view_id,
            "s",
            datei_store_build::ir::SlotKind::Text,
            SlotFlags::default(),
            "p",
            None,
        )?;
        page_setup::bind_item_to_slot(tx.conn(), last_row_item.id, Some(slot))?;
        page_setup::bind_item_to_slot(tx.conn(), bound_target.id, Some(slot))
    })
    .unwrap();
    (db, view_id)
}

#[test]
fn can_extend_down_is_true_exactly_when_set_row_span_succeeds() {
    let (mut probe, probe_view) = mixed_span_grid("pred-probe");
    let count = items_of(&mut probe, probe_view).len();
    let (mut yes, mut no) = (0, 0);
    for k in 0..count {
        let (mut db, view_id) = mixed_span_grid(&format!("pred-{k}"));
        let items = items_of(&mut db, view_id);
        let item = items[k].clone();
        let predicted = page_setup::can_extend_down(&items, &item);
        let accepted = set_span(&mut db, view_id, &item, item.row_span + 1).is_ok();
        assert_eq!(predicted, accepted, "item {item:?} in {items:?}");
        if accepted {
            yes += 1;
        } else {
            no += 1;
        }
    }
    assert!(yes > 0 && no > 0, "the fixture exercises both outcomes");
}

#[test]
fn can_insert_at_row_edge_is_true_exactly_when_the_insert_succeeds() {
    let (mut probe, probe_view) = mixed_span_grid("edge-probe");
    let rows = page_setup::grid_rows(&items_of(&mut probe, probe_view));
    let (mut yes, mut no) = (0, 0);
    for row in 0..rows + 1 {
        for pos in [InsertPosition::Left, InsertPosition::Right] {
            let (mut db, view_id) = mixed_span_grid(&format!("edge-{row}-{pos:?}"));
            let items = items_of(&mut db, view_id);
            let predicted = page_setup::can_insert_at_row_edge(&items, row, pos);
            let accepted = db
                .with_lifecycle_tx(|tx| page_setup::insert_item_in_row(tx.conn(), view_id, row, pos))
                .is_ok();
            assert_eq!(predicted, accepted, "row {row} {pos:?} in {items:?}");
            if accepted {
                yes += 1;
            } else {
                no += 1;
            }
        }
    }
    assert!(yes > 0 && no > 0, "the fixture exercises both outcomes");
}

#[test]
fn set_item_hideable_sets_and_clears() {
    let (mut db, view_id) = open_db_with_view("v1");
    let items = grid_with_rows(&mut db, view_id, &[2]);
    let id = items[0].id;
    assert!(!items[0].hideable);
    assert_eq!(items[0].toggle_label, "");

    db.with_lifecycle_tx(|tx| page_setup::set_item_hideable(tx.conn(), view_id, id, true, "Notes"))
        .unwrap();
    let after = items_of(&mut db, view_id);
    assert!(after[0].hideable);
    assert_eq!(after[0].toggle_label, "Notes");
    assert!(!after[1].hideable);

    db.with_lifecycle_tx(|tx| page_setup::set_item_hideable(tx.conn(), view_id, id, false, ""))
        .unwrap();
    let cleared = items_of(&mut db, view_id);
    assert!(!cleared[0].hideable);
    assert_eq!(cleared[0].toggle_label, "");
}

#[test]
fn set_item_hideable_refuses_a_nonexistent_item() {
    let (mut db, view_id) = open_db_with_view("v1");
    let err = db
        .with_lifecycle_tx(|tx| {
            page_setup::set_item_hideable(tx.conn(), view_id, datei_store_build::ir::types::GridItemId(999), true, "x")
        })
        .unwrap_err();
    assert!(matches!(err, IrError::NotFound(_)), "{err:?}");
}

#[test]
fn set_item_hideable_refuses_an_item_of_another_view() {
    let (mut db, view_id) = open_db_with_view("v1");
    let other = db.ensure_view("v2").unwrap();
    let items = grid_with_rows(&mut db, view_id, &[2]);
    let err = db
        .with_lifecycle_tx(|tx| page_setup::set_item_hideable(tx.conn(), other, items[0].id, true, "x"))
        .unwrap_err();
    assert!(matches!(err, IrError::NotFound(_)), "{err:?}");
    assert!(!items_of(&mut db, view_id)[0].hideable);
}

#[test]
fn a_blank_toggle_label_is_stored_empty() {
    let (mut db, view_id) = open_db_with_view("v1");
    let items = grid_with_rows(&mut db, view_id, &[2]);
    db.with_lifecycle_tx(|tx| page_setup::set_item_hideable(tx.conn(), view_id, items[0].id, true, "  "))
        .unwrap();
    assert_eq!(items_of(&mut db, view_id)[0].toggle_label, "");
    db.with_lifecycle_tx(|tx| page_setup::set_item_hideable(tx.conn(), view_id, items[0].id, true, " Notes "))
        .unwrap();
    assert_eq!(items_of(&mut db, view_id)[0].toggle_label, "Notes");
}

#[test]
fn an_item_that_keeps_its_id_keeps_its_hideable_setting() {
    let (mut db, view_id) = open_db_with_view("v1");
    let items = grid_with_rows(&mut db, view_id, &[2, 2]);
    let id = items[0].id;
    db.with_lifecycle_tx(|tx| page_setup::set_item_hideable(tx.conn(), view_id, id, true, "Notes"))
        .unwrap();
    set_span(&mut db, view_id, &items[0], 2).unwrap();
    let after = items_of(&mut db, view_id);
    let item = after.iter().find(|i| i.id == id).unwrap();
    assert_eq!(item.row_span, 2);
    assert!(item.hideable);
    assert_eq!(item.toggle_label, "Notes");
}

#[test]
fn unreached_entries_defaults_to_show_and_is_stored_per_slot() {
    let (mut db, view_id) = open_db_with_view("v1");
    let (shown, hidden) = db
        .with_lifecycle_tx(|tx| {
            let shown = page_setup::create_slot(
                tx.conn(),
                view_id,
                "shown",
                datei_store_build::ir::SlotKind::Text,
                SlotFlags::default(),
                "note",
                None,
            )?;
            let hidden = page_setup::create_slot(
                tx.conn(),
                view_id,
                "hidden",
                datei_store_build::ir::SlotKind::Text,
                SlotFlags {
                    unreached_entries: UnreachedEntries::Hide,
                    ..SlotFlags::default()
                },
                "note",
                None,
            )?;
            Ok::<_, IrError>((shown, hidden))
        })
        .unwrap();
    let (listed, got_shown) = db
        .with_lifecycle_tx(|tx| {
            Ok::<_, IrError>((
                page_setup::list_slots(tx.conn(), view_id)?,
                page_setup::get_slot(tx.conn(), shown)?.expect("slot"),
            ))
        })
        .unwrap();
    assert_eq!(got_shown.unreached_entries, UnreachedEntries::Show);
    let by_name = |n: &str| listed.iter().find(|s| s.name == n).expect("listed");
    assert_eq!(by_name("shown").unreached_entries, UnreachedEntries::Show);
    assert_eq!(by_name("hidden").unreached_entries, UnreachedEntries::Hide);
    assert_eq!(by_name("hidden").id, hidden);
}
