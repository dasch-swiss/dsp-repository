//! The writes of `ir/page_setup`; its reads are `datei_store`'s.

pub use datei_store::ir::page_setup::*;
use rusqlite::{params, Connection, OptionalExtension};

use super::error::IrError;
use super::types::{DtTableId, GridItemId, PageSetupGridItem, SlotId, SlotKind, ViewId};

// ------------------------------------------------------------------
// Grid CRUD (v19: presence marker only)
// ------------------------------------------------------------------

/// Idempotent: insert a `page_setup_grids` row for `view_id` if none
/// exists. Callers ("has this view got a page setup yet?") should
/// invoke this before any item mutation so `get_grid` returns
/// `Some(_)`.
pub fn ensure_grid(conn: &Connection, view_id: ViewId) -> Result<(), IrError> {
    conn.execute(
        "INSERT INTO page_setup_grids(view_id) VALUES(?1) \
         ON CONFLICT(view_id) DO NOTHING",
        params![view_id.0],
    )?;
    Ok(())
}

/// Seed the default page setup for `view_id`: a grid with one empty
/// full-width item and no slots.
///
/// This is the shape every view has from the moment it exists, so the
/// render path can rely on "a view has a page setup" as an invariant
/// rather than a convention. The operator builds the view from here by
/// creating slots and assigning them to the item; until then the item
/// renders an empty cell.
///
/// Idempotent, and safe on a partially-configured view: the grid insert
/// is `ON CONFLICT DO NOTHING` and the row is only added when the grid
/// has no items. A view whose grid an operator has since edited is
/// therefore left untouched.
pub fn seed_default(conn: &Connection, view_id: ViewId) -> Result<(), IrError> {
    ensure_grid(conn, view_id)?;

    // An operator-edited grid keeps its layout: only seed the row when
    // there is nothing at all. `add_first_row` rejects a non-empty grid.
    if !list_grid_items(conn, view_id)?.is_empty() {
        return Ok(());
    }
    add_first_row(conn, view_id)?;
    Ok(())
}

/// Rewrite every item of `group` (in order, all anchored in `row_index`)
/// to a fresh even partition of the segment `(start, span)`, preserving
/// the item order (and thus slot bindings).
fn redistribute_segment(
    conn: &Connection,
    row_index: u32,
    (start, span): (u32, u32),
    group: &[PageSetupGridItem],
) -> Result<(), IrError> {
    if group.is_empty() {
        return Ok(());
    }
    let spans = even_partition(span, group.len() as u32);
    let mut col_start = start;
    // Two-pass update to avoid tripping the UNIQUE (view_id,
    // row_index, col_start) index mid-transaction: first move every
    // affected item to a temporary row_index (-1 - row_index), then
    // back with the new col_start values.
    let tmp_row = -1_i64 - row_index as i64;
    for item in group {
        conn.execute(
            "UPDATE page_setup_grid_items SET row_index = ?1 WHERE id = ?2",
            params![tmp_row, item.id.0],
        )?;
    }
    for (item, &item_span) in group.iter().zip(spans.iter()) {
        conn.execute(
            "UPDATE page_setup_grid_items \
             SET row_index = ?1, col_start = ?2, col_span = ?3 \
             WHERE id = ?4",
            params![row_index as i64, col_start as i64, item_span as i64, item.id.0],
        )?;
        col_start += item_span;
    }
    Ok(())
}

/// Shift every row with `row_index >= threshold` up by 1 (i.e. add
/// 1). Two-pass through negative sentinel indices to skirt the
/// UNIQUE index.
fn shift_rows_up(conn: &Connection, view_id: ViewId, threshold: u32) -> Result<(), IrError> {
    conn.execute(
        "UPDATE page_setup_grid_items \
         SET row_index = -100 - row_index \
         WHERE view_id = ?1 AND row_index >= ?2",
        params![view_id.0, threshold as i64],
    )?;
    conn.execute(
        "UPDATE page_setup_grid_items \
         SET row_index = -(row_index + 100) + 1 \
         WHERE view_id = ?1 AND row_index <= -100",
        params![view_id.0],
    )?;
    Ok(())
}

/// Shift every row with `row_index > threshold` down by 1 (i.e.
/// subtract 1). Used when a row is deleted.
///
/// Uses a two-phase update through negative sentinel indices to
/// avoid tripping the `UNIQUE (view_id, row_index, col_start)`
/// index during the shift: SQLite validates the constraint per-row
/// inside a single UPDATE, and shifting row 3→2 while row 2 still
/// exists at the same col_start would conflict.
fn shift_rows_down(conn: &Connection, view_id: ViewId, threshold: u32) -> Result<(), IrError> {
    conn.execute(
        "UPDATE page_setup_grid_items \
         SET row_index = -100 - row_index \
         WHERE view_id = ?1 AND row_index > ?2",
        params![view_id.0, threshold as i64],
    )?;
    conn.execute(
        "UPDATE page_setup_grid_items \
         SET row_index = -(row_index + 100) - 1 \
         WHERE view_id = ?1 AND row_index <= -100",
        params![view_id.0],
    )?;
    Ok(())
}

/// Insert a single-row item at `(row_index, col_start, col_span)` with
/// no slot binding. Assumes the caller has already made the cell
/// range free (or is inserting into a fresh row).
fn insert_raw_item(
    conn: &Connection,
    view_id: ViewId,
    row_index: u32,
    col_start: u32,
    col_span: u32,
) -> Result<GridItemId, IrError> {
    conn.execute(
        "INSERT INTO page_setup_grid_items(view_id, row_index, col_start, col_span, row_span, slot_id) \
         VALUES(?1, ?2, ?3, ?4, 1, NULL)",
        params![view_id.0, row_index as i64, col_start as i64, col_span as i64,],
    )?;
    Ok(GridItemId(conn.last_insert_rowid()))
}

/// Insert a new row at `row_index=0` with a single item spanning the
/// full 12 columns. Fails with `IrError::InvalidConfig` if the grid
/// already has rows. Returns the new item's id.
pub fn add_first_row(conn: &Connection, view_id: ViewId) -> Result<GridItemId, IrError> {
    if row_count(conn, view_id)? != 0 {
        return Err(IrError::InvalidConfig(
            "add_first_row called on a grid that already has rows".to_string(),
        ));
    }
    let id = insert_raw_item(conn, view_id, 0, 0, 12)?;
    ensure_coverage(conn, view_id)?;
    Ok(id)
}

/// Open a new row at `row_index`: rows at or below it shift down by one, a
/// span running through the gap grows by one, and the new row gets one empty
/// item per free run. A row entirely inside a span gets none.
fn insert_row_at(conn: &Connection, view_id: ViewId, row_index: u32) -> Result<(), IrError> {
    shift_rows_up(conn, view_id, row_index)?;
    conn.execute(
        "UPDATE page_setup_grid_items SET row_span = row_span + 1 \
         WHERE view_id = ?1 AND row_index < ?2 AND row_index + row_span > ?2",
        params![view_id.0, row_index as i64],
    )?;
    let items = list_grid_items(conn, view_id)?;
    for (col_start, col_span) in free_runs(&items, row_index) {
        insert_raw_item(conn, view_id, row_index, col_start, col_span)?;
    }
    ensure_coverage(conn, view_id)
}

/// Insert a new row above `existing_row_index` (see `insert_row_at`).
/// Returns the new row's index (== `existing_row_index`).
pub fn add_row_above(conn: &Connection, view_id: ViewId, existing_row_index: u32) -> Result<u32, IrError> {
    let n = row_count(conn, view_id)?;
    if existing_row_index >= n {
        return Err(IrError::InvalidConfig(format!(
            "add_row_above: existing_row_index={existing_row_index} out of range \
             (grid has {n} rows)"
        )));
    }
    insert_row_at(conn, view_id, existing_row_index)?;
    Ok(existing_row_index)
}

/// Insert a new row below `existing_row_index`. Returns the new row's
/// index.
pub fn add_row_below(conn: &Connection, view_id: ViewId, existing_row_index: u32) -> Result<u32, IrError> {
    let n = row_count(conn, view_id)?;
    if existing_row_index >= n {
        return Err(IrError::InvalidConfig(format!(
            "add_row_below: existing_row_index={existing_row_index} out of range \
             (grid has {n} rows)"
        )));
    }
    let new_index = existing_row_index + 1;
    insert_row_at(conn, view_id, new_index)?;
    Ok(new_index)
}

/// Insert a new item at the left or right end of `row_index`'s first or last
/// segment, re-partitioning it evenly. Fails with `IrError::InvalidConfig`
/// when the row does not exist or that segment has no room.
pub fn insert_item_in_row(
    conn: &Connection,
    view_id: ViewId,
    row_index: u32,
    position: InsertPosition,
) -> Result<GridItemId, IrError> {
    let n = row_count(conn, view_id)?;
    if row_index >= n {
        return Err(IrError::InvalidConfig(format!(
            "insert_item_in_row: row {row_index} does not exist (grid has {n} rows)"
        )));
    }
    let items = list_grid_items(conn, view_id)?;
    let seg = edge_segment(&items, row_index, position)
        .ok_or_else(|| IrError::InvalidConfig(format!("insert_item_in_row: row {row_index} has no free columns")))?;
    let mut group = segment_items(&items, row_index, seg);
    if group.len() as u32 >= seg.1 {
        return Err(IrError::InvalidConfig(format!(
            "insert_item_in_row: row {row_index} is full ({} items in its free columns)",
            group.len()
        )));
    }
    // Emit the new item with a placeholder col_start outside the 0..12
    // range to bypass the UNIQUE index during the insert; the
    // redistribute pass fixes it.
    let new_id = insert_raw_item(conn, view_id, row_index, 12, 1)?;
    let new_item = PageSetupGridItem {
        id: new_id,
        view_id,
        row_index,
        col_start: 12,
        col_span: 1,
        row_span: 1,
        slot_id: None,
        hideable: false,
        toggle_label: String::new(),
    };
    match position {
        InsertPosition::Left => group.insert(0, new_item),
        InsertPosition::Right => group.push(new_item),
    }
    redistribute_segment(conn, row_index, seg, &group)?;
    ensure_coverage(conn, view_id)?;
    Ok(new_id)
}

/// Delete a grid item. If it was the last one in its row and nothing from
/// an earlier row covers the row, the row disappears and the rows below shift
/// up; otherwise the non-spanning items of its segment are redistributed
/// evenly (an empty item takes the segment when none is left). Every
/// position it covered below its anchor row gets an empty item.
///
/// Fails with `IrError::not_found` when `item_id` does not exist.
pub fn delete_item(conn: &Connection, item_id: GridItemId) -> Result<(), IrError> {
    let not_found = || IrError::not_found(format!("page_setup_grid_items id={} (delete_item)", item_id.0));
    let view_id = ViewId(
        conn.query_row(
            "SELECT view_id FROM page_setup_grid_items WHERE id = ?1",
            params![item_id.0],
            |r| r.get(0),
        )
        .optional()?
        .ok_or_else(not_found)?,
    );
    let item = list_grid_items(conn, view_id)?
        .into_iter()
        .find(|i| i.id == item_id)
        .ok_or_else(not_found)?;
    conn.execute("DELETE FROM page_setup_grid_items WHERE id = ?1", params![item_id.0])?;
    for row in item.row_index + 1..item.row_index + item.row_span {
        insert_raw_item(conn, view_id, row, item.col_start, item.col_span)?;
    }
    let items = list_grid_items(conn, view_id)?;
    let covered_from_above = free_runs(&items, item.row_index) != [(0, 12)];
    let row_is_empty = items.iter().all(|i| i.row_index != item.row_index);
    if row_is_empty && !covered_from_above {
        shift_rows_down(conn, view_id, item.row_index)?;
    } else {
        let seg = segments(&items, item.row_index)
            .into_iter()
            .find(|&(start, span)| start <= item.col_start && item.col_start < start + span)
            .ok_or(IrError::Invariant(
                "a deleted item's columns lie outside every segment of its row",
            ))?;
        let group = segment_items(&items, item.row_index, seg);
        if group.is_empty() {
            insert_raw_item(conn, view_id, item.row_index, seg.0, seg.1)?;
        } else {
            redistribute_segment(conn, item.row_index, seg, &group)?;
        }
    }
    ensure_coverage(conn, view_id)
}

/// Set how many rows `item_id` covers. Extending claims the item's columns
/// in each newly covered row, which only empty (slot-less) items may hold;
/// shrinking gives each freed row one empty item. Refuses `n < 1` and a span
/// running past the last row, always before the first write.
pub fn set_row_span(conn: &Connection, view_id: ViewId, item_id: GridItemId, n: u32) -> Result<(), IrError> {
    let items = list_grid_items(conn, view_id)?;
    let item = items
        .iter()
        .find(|i| i.id == item_id)
        .ok_or_else(|| IrError::not_found(format!("page_setup_grid_items id={} (set_row_span)", item_id.0)))?;
    if n < 1 {
        return Err(IrError::InvalidConfig("set_row_span: row_span must be at least 1".to_string()));
    }
    let rows = row_count(conn, view_id)?;
    let new_end = item.row_index.checked_add(n).filter(|&end| end <= rows);
    let Some(new_end) = new_end else {
        return Err(IrError::InvalidConfig(format!(
            "set_row_span: row_span={n} from row {} runs past the last row (grid has {rows} rows)",
            item.row_index
        )));
    };
    let old_end = item.row_index + item.row_span;
    let claimed = old_end..new_end;
    let cols = item.col_start..item.col_start + item.col_span;

    for holder in empty_holders(&items, &claimed, &cols)? {
        replace_holder(conn, view_id, holder, &claimed, &cols)?;
    }
    for row in new_end..old_end {
        insert_raw_item(conn, view_id, row, cols.start, item.col_span)?;
    }
    conn.execute(
        "UPDATE page_setup_grid_items SET row_span = ?1 WHERE id = ?2",
        params![n as i64, item_id.0],
    )?;
    ensure_coverage(conn, view_id)
}

/// Replace `holder` by empty items over its columns, minus `cols` in the
/// rows of `claimed`.
fn replace_holder(
    conn: &Connection,
    view_id: ViewId,
    holder: &PageSetupGridItem,
    claimed: &std::ops::Range<u32>,
    cols: &std::ops::Range<u32>,
) -> Result<(), IrError> {
    conn.execute("DELETE FROM page_setup_grid_items WHERE id = ?1", params![holder.id.0])?;
    let holder_end = holder.col_start + holder.col_span;
    for row in holder.row_index..holder.row_index + holder.row_span {
        let runs = if claimed.contains(&row) {
            vec![
                (holder.col_start, cols.start.min(holder_end)),
                (cols.end.max(holder.col_start), holder_end),
            ]
        } else {
            vec![(holder.col_start, holder_end)]
        };
        for (run_start, run_end) in runs {
            if run_start < run_end {
                insert_raw_item(conn, view_id, row, run_start, run_end - run_start)?;
            }
        }
    }
    Ok(())
}

/// Move an item's border by one column. See [`BorderDirection`] for
/// the exact semantics on each side. A border beside a covered column,
/// or of an item spanning several rows, does not move.
///
/// Fails with `IrError::InvalidConfig` when the movement would put
/// a neighbour at `col_span < 1`, or when there is no neighbour on
/// that side (edge). The UI hides edge arrows on leftmost/rightmost
/// items, so the edge case is expected to only fire on direct API
/// misuse.
pub fn shift_item_border(conn: &Connection, item_id: GridItemId, direction: BorderDirection) -> Result<(), IrError> {
    let this = match conn
        .query_row(
            "SELECT view_id, row_index, col_start, col_span \
             FROM page_setup_grid_items WHERE id = ?1",
            params![item_id.0],
            |r| {
                Ok((
                    ViewId(r.get::<_, i64>(0)?),
                    r.get::<_, i64>(1)? as u32,
                    r.get::<_, i64>(2)? as u32,
                    r.get::<_, i64>(3)? as u32,
                ))
            },
        )
        .optional()?
    {
        Some(t) => t,
        None => {
            return Err(IrError::not_found(format!(
                "page_setup_grid_items id={} (shift_item_border)",
                item_id.0
            )))
        }
    };
    let (view_id, row_index, col_start, col_span) = this;

    match direction {
        BorderDirection::Left => {
            // Find the left neighbour: item in same row whose
            // col_start + col_span == this.col_start.
            let neighbour: Option<(i64, u32, u32)> = conn
                .query_row(
                    "SELECT id, col_start, col_span \
                     FROM page_setup_grid_items \
                     WHERE view_id = ?1 AND row_index = ?2 \
                       AND col_start + col_span = ?3",
                    params![view_id.0, row_index as i64, col_start as i64],
                    |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)? as u32, r.get::<_, i64>(2)? as u32)),
                )
                .optional()?;
            let (nb_id, nb_col_start, nb_col_span) = neighbour.ok_or_else(|| {
                IrError::InvalidConfig(
                    "shift_item_border Left: no left neighbour (item is at row's left edge)".to_string(),
                )
            })?;
            ensure_unspanned(conn, view_id, &[item_id.0, nb_id], "shift_item_border Left")?;
            if nb_col_span < 2 {
                return Err(IrError::InvalidConfig(
                    "shift_item_border Left: left neighbour would drop to col_span=0".to_string(),
                ));
            }
            // Two-phase update: move both to negative col_start
            // sentinels, then back — same reason as
            // redistribute_row_evenly.
            conn.execute("UPDATE page_setup_grid_items SET col_start = -1 WHERE id = ?1", params![nb_id])?;
            conn.execute(
                "UPDATE page_setup_grid_items SET col_start = -2 WHERE id = ?1",
                params![item_id.0],
            )?;
            conn.execute(
                "UPDATE page_setup_grid_items \
                 SET col_span = ?1 \
                 WHERE id = ?2",
                params![(nb_col_span - 1) as i64, nb_id],
            )?;
            conn.execute(
                "UPDATE page_setup_grid_items \
                 SET col_start = ?1, col_span = ?2 \
                 WHERE id = ?3",
                params![(col_start - 1) as i64, (col_span + 1) as i64, item_id.0],
            )?;
            // Restore the neighbour's col_start (unchanged from
            // pre-update value).
            conn.execute(
                "UPDATE page_setup_grid_items SET col_start = ?1 WHERE id = ?2",
                params![nb_col_start as i64, nb_id],
            )?;
        }
        BorderDirection::Right => {
            // Find the right neighbour: item in same row whose
            // col_start == this.col_start + this.col_span.
            let neighbour: Option<(i64, u32, u32)> = conn
                .query_row(
                    "SELECT id, col_start, col_span \
                     FROM page_setup_grid_items \
                     WHERE view_id = ?1 AND row_index = ?2 \
                       AND col_start = ?3",
                    params![view_id.0, row_index as i64, (col_start + col_span) as i64],
                    |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)? as u32, r.get::<_, i64>(2)? as u32)),
                )
                .optional()?;
            let (nb_id, nb_col_start, nb_col_span) = neighbour.ok_or_else(|| {
                IrError::InvalidConfig(
                    "shift_item_border Right: no right neighbour (item is at row's right edge)".to_string(),
                )
            })?;
            ensure_unspanned(conn, view_id, &[item_id.0, nb_id], "shift_item_border Right")?;
            if nb_col_span < 2 {
                return Err(IrError::InvalidConfig(
                    "shift_item_border Right: right neighbour would drop to col_span=0".to_string(),
                ));
            }
            // Move neighbour's col_start to a temp sentinel so we
            // can widen this item without colliding on the UNIQUE
            // index.
            conn.execute("UPDATE page_setup_grid_items SET col_start = -1 WHERE id = ?1", params![nb_id])?;
            conn.execute(
                "UPDATE page_setup_grid_items \
                 SET col_span = ?1 \
                 WHERE id = ?2",
                params![(col_span + 1) as i64, item_id.0],
            )?;
            conn.execute(
                "UPDATE page_setup_grid_items \
                 SET col_start = ?1, col_span = ?2 \
                 WHERE id = ?3",
                params![(nb_col_start + 1) as i64, (nb_col_span - 1) as i64, nb_id],
            )?;
        }
    }
    ensure_coverage(conn, view_id)
}

/// Swap two adjacent items in a row. `direction` is which neighbour
/// to swap with: `Left` swaps `item_id` with the item on its left,
/// `Right` swaps with the item on its right.
///
/// Both items keep their id, slot_id, and col_span; only col_start
/// is exchanged so the item to the left ends up on the right and
/// vice versa. Fails on `IrError::InvalidConfig` when the item is
/// at the row's edge (or beside a covered column) in the requested
/// direction, or when either item spans several rows.
pub fn swap_adjacent_items(conn: &Connection, item_id: GridItemId, direction: BorderDirection) -> Result<(), IrError> {
    let (view_id, row_index, col_start, col_span) = conn
        .query_row(
            "SELECT view_id, row_index, col_start, col_span \
             FROM page_setup_grid_items WHERE id = ?1",
            params![item_id.0],
            |r| {
                Ok((
                    ViewId(r.get::<_, i64>(0)?),
                    r.get::<_, i64>(1)? as u32,
                    r.get::<_, i64>(2)? as u32,
                    r.get::<_, i64>(3)? as u32,
                ))
            },
        )
        .optional()?
        .ok_or_else(|| IrError::not_found(format!("page_setup_grid_items id={} (swap_adjacent_items)", item_id.0)))?;

    let (nb_id, nb_col_start, nb_col_span) = match direction {
        BorderDirection::Left => conn
            .query_row(
                "SELECT id, col_start, col_span \
                 FROM page_setup_grid_items \
                 WHERE view_id = ?1 AND row_index = ?2 \
                   AND col_start + col_span = ?3",
                params![view_id.0, row_index as i64, col_start as i64],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)? as u32, r.get::<_, i64>(2)? as u32)),
            )
            .optional()?
            .ok_or_else(|| IrError::InvalidConfig("swap_adjacent_items Left: no left neighbour".to_string()))?,
        BorderDirection::Right => conn
            .query_row(
                "SELECT id, col_start, col_span \
                 FROM page_setup_grid_items \
                 WHERE view_id = ?1 AND row_index = ?2 \
                   AND col_start = ?3",
                params![view_id.0, row_index as i64, (col_start + col_span) as i64],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)? as u32, r.get::<_, i64>(2)? as u32)),
            )
            .optional()?
            .ok_or_else(|| IrError::InvalidConfig("swap_adjacent_items Right: no right neighbour".to_string()))?,
    };

    ensure_unspanned(conn, view_id, &[item_id.0, nb_id], "swap_adjacent_items")?;

    // New col_starts: the left-position gets the previously-right
    // item's col_span sitting AT the left col_start; the right-
    // position gets the previously-left item at col_start = left
    // col_start + right col_span.
    let (this_new_start, nb_new_start) = match direction {
        BorderDirection::Left => {
            // this moves left to nb_col_start; nb moves right by
            // (this col_span) columns.
            (nb_col_start, nb_col_start + col_span)
        }
        BorderDirection::Right => {
            // this moves right by (nb col_span) columns; nb moves
            // left to col_start.
            (col_start + nb_col_span, col_start)
        }
    };

    // Two-phase update to bypass the UNIQUE(view_id, row_index,
    // col_start) index.
    conn.execute(
        "UPDATE page_setup_grid_items SET col_start = -1 WHERE id = ?1",
        params![item_id.0],
    )?;
    conn.execute("UPDATE page_setup_grid_items SET col_start = -2 WHERE id = ?1", params![nb_id])?;
    conn.execute(
        "UPDATE page_setup_grid_items SET col_start = ?1 WHERE id = ?2",
        params![nb_new_start as i64, nb_id],
    )?;
    conn.execute(
        "UPDATE page_setup_grid_items SET col_start = ?1 WHERE id = ?2",
        params![this_new_start as i64, item_id.0],
    )?;
    ensure_coverage(conn, view_id)
}

/// Insert a new (unbound) item immediately to the right of
/// `left_item_id`, taking one column from `left_item_id` if it has
/// `col_span >= 2` (so `left_item_id` shrinks by 1 and the new item
/// gets `col_span = 1`), otherwise from the right neighbour if it
/// has `col_span >= 2`, otherwise fails.
///
/// This is the "add a column between two existing columns" op: the
/// button lives between two adjacent items in the row.
pub fn insert_item_between(conn: &Connection, left_item_id: GridItemId) -> Result<GridItemId, IrError> {
    let (view_id, row_index, left_col_start, left_col_span) = conn
        .query_row(
            "SELECT view_id, row_index, col_start, col_span \
             FROM page_setup_grid_items WHERE id = ?1",
            params![left_item_id.0],
            |r| {
                Ok((
                    ViewId(r.get::<_, i64>(0)?),
                    r.get::<_, i64>(1)? as u32,
                    r.get::<_, i64>(2)? as u32,
                    r.get::<_, i64>(3)? as u32,
                ))
            },
        )
        .optional()?
        .ok_or_else(|| {
            IrError::not_found(format!("page_setup_grid_items id={} (insert_item_between)", left_item_id.0))
        })?;

    // Confirm there is a right neighbour, else this is not a
    // between-items operation.
    let right_neighbour_start = left_col_start + left_col_span;
    let right = conn
        .query_row(
            "SELECT id, col_span \
             FROM page_setup_grid_items \
             WHERE view_id = ?1 AND row_index = ?2 AND col_start = ?3",
            params![view_id.0, row_index as i64, right_neighbour_start as i64],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)? as u32)),
        )
        .optional()?
        .ok_or_else(|| IrError::InvalidConfig("insert_item_between: no right neighbour on this row".to_string()))?;

    let (right_id, right_col_span) = right;
    let items = list_grid_items(conn, view_id)?;
    let same_segment = segments(&items, row_index)
        .iter()
        .any(|&(start, span)| start <= left_col_start && right_neighbour_start + right_col_span <= start + span);
    if !same_segment {
        return Err(IrError::InvalidConfig(
            "insert_item_between: the items are not adjacent within one free run".to_string(),
        ));
    }

    // Steal a column from left if possible, else from right.
    let new_col_start = right_neighbour_start;
    if left_col_span >= 2 {
        conn.execute(
            "UPDATE page_setup_grid_items SET col_span = ?1 WHERE id = ?2",
            params![(left_col_span - 1) as i64, left_item_id.0],
        )?;
        // right_neighbour_start now free (left shrunk by 1). Insert
        // at new_col_start - 1.
        let new_id = insert_raw_item(conn, view_id, row_index, new_col_start - 1, 1)?;
        ensure_coverage(conn, view_id)?;
        return Ok(new_id);
    }
    if right_col_span >= 2 {
        // Shrink right by moving its col_start +1 and col_span -1
        // (two-phase to bypass UNIQUE).
        conn.execute(
            "UPDATE page_setup_grid_items SET col_start = -1 WHERE id = ?1",
            params![right_id],
        )?;
        conn.execute(
            "UPDATE page_setup_grid_items SET col_start = ?1, col_span = ?2 WHERE id = ?3",
            params![
                (right_neighbour_start + 1) as i64,
                (right_col_span - 1) as i64,
                right_id
            ],
        )?;
        let new_id = insert_raw_item(conn, view_id, row_index, new_col_start, 1)?;
        ensure_coverage(conn, view_id)?;
        return Ok(new_id);
    }
    Err(IrError::InvalidConfig(
        "insert_item_between: neither neighbour has col_span >= 2 to give".to_string(),
    ))
}

/// Set whether `item_id` of `view_id` is hideable and the label of its
/// toggle. The label is stored trimmed.
pub fn set_item_hideable(
    conn: &Connection,
    view_id: ViewId,
    item_id: GridItemId,
    hideable: bool,
    label: &str,
) -> Result<(), IrError> {
    let n = conn.execute(
        "UPDATE page_setup_grid_items SET hideable = ?1, toggle_label = ?2 \
         WHERE id = ?3 AND view_id = ?4",
        params![hideable, label.trim(), item_id.0, view_id.0],
    )?;
    if n == 0 {
        return Err(IrError::not_found(format!(
            "page_setup_grid_items id={} (set_item_hideable)",
            item_id.0
        )));
    }
    Ok(())
}

/// Bind an item to a slot (or clear the binding when `slot_id` is
/// `None`).
pub fn bind_item_to_slot(conn: &Connection, item_id: GridItemId, slot_id: Option<SlotId>) -> Result<(), IrError> {
    let n = conn.execute(
        "UPDATE page_setup_grid_items SET slot_id = ?1 WHERE id = ?2",
        params![slot_id.map(|s| s.0), item_id.0],
    )?;
    if n == 0 {
        return Err(IrError::not_found(format!(
            "page_setup_grid_items id={} (bind_item_to_slot)",
            item_id.0
        )));
    }
    Ok(())
}

/// Create a new slot for `view_id`. Returns the new row's id.
///
/// An invalid name is refused by [`validate_name`]; a duplicate name in
/// the view surfaces as [`IrError::Sqlite`] from the `(view_id, name)`
/// UNIQUE constraint.
pub fn create_slot(
    conn: &Connection,
    view_id: ViewId,
    name: &str,
    kind: SlotKind,
    flags: SlotFlags,
    picker_element: &str,
    picker_attributes_json: Option<&str>,
) -> Result<SlotId, IrError> {
    validate_name("slot", name)?;
    ensure_kind_fits_view(conn, view_id, kind)?;
    conn.execute(
        "INSERT INTO page_setup_slots(\
             view_id, name, kind, ignore_chunk_boundaries, dom_equivalent, \
             keep_only_targets_of_chunk_refs, keep_only_sources_linking_to_chunk, \
             unreached_entries, picker_element, picker_attributes_json) \
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            view_id.0,
            name,
            kind.as_sql(),
            flags.ignore_chunk_boundaries as i64,
            flags.dom_equivalent as i64,
            flags.keep_only_targets_of_chunk_refs as i64,
            flags.keep_only_sources_linking_to_chunk as i64,
            flags.unreached_entries.as_sql(),
            picker_element,
            picker_attributes_json,
        ],
    )?;
    Ok(SlotId(conn.last_insert_rowid()))
}

/// Set a slot's kind and DaTEI Table binding in one step.
///
/// Invariants enforced here: a table binding requires `kind = Table`
/// (only a Table slot carries one), and the bound table must belong to
/// the slot's own view. A `Table` slot with `None` is legal — it
/// renders an empty cell until a table is assigned (or after its table
/// was deleted, via the FK's SET NULL).
pub fn set_slot_kind(
    conn: &Connection,
    slot_id: SlotId,
    kind: SlotKind,
    dt_table_id: Option<DtTableId>,
) -> Result<(), IrError> {
    let slot = get_slot(conn, slot_id)?
        .ok_or_else(|| IrError::not_found(format!("page_setup_slots id={} (set_slot_kind)", slot_id.0)))?;
    ensure_kind_fits_view(conn, slot.view_id, kind)?;
    if let Some(table_id) = dt_table_id {
        if kind != SlotKind::Table {
            return Err(IrError::InvalidConfig(
                "a DaTEI Table binding requires slot kind `table`".into(),
            ));
        }
        let table = super::dt_tables::get_table(conn, table_id)?
            .ok_or_else(|| IrError::not_found(format!("dt_tables id={} (set_slot_kind)", table_id.0)))?;
        if table.view_id != slot.view_id {
            return Err(IrError::InvalidConfig(format!(
                "table `{}` belongs to another view",
                table.name
            )));
        }
    }
    conn.execute(
        "UPDATE page_setup_slots SET kind = ?1, dt_table_id = ?2 WHERE id = ?3",
        params![kind.as_sql(), dt_table_id.map(|t| t.0), slot_id.0],
    )?;
    Ok(())
}

/// Update every mutable field on a slot.
///
/// Renaming a slot leaves any Layer-2 rows scoped to
/// `.datei-slot-{old} ...` untouched here — Layer 2 is opaque to this
/// module. The caller retargets them with
/// [`crate::pipeline::retarget_renamed_slot_css`], reading the old
/// token before this call, so the rules follow the slot instead of
/// being left on a name a later slot could take. See [`delete_slot`]
/// for the same division of labour.
pub fn update_slot(
    conn: &Connection,
    slot_id: SlotId,
    name: &str,
    flags: SlotFlags,
    picker_element: &str,
    picker_attributes_json: Option<&str>,
) -> Result<(), IrError> {
    validate_name("slot", name)?;
    let n = conn.execute(
        "UPDATE page_setup_slots SET \
             name = ?1, ignore_chunk_boundaries = ?2, dom_equivalent = ?3, \
             keep_only_targets_of_chunk_refs = ?4, keep_only_sources_linking_to_chunk = ?5, \
             unreached_entries = ?6, picker_element = ?7, picker_attributes_json = ?8 \
         WHERE id = ?9",
        params![
            name,
            flags.ignore_chunk_boundaries as i64,
            flags.dom_equivalent as i64,
            flags.keep_only_targets_of_chunk_refs as i64,
            flags.keep_only_sources_linking_to_chunk as i64,
            flags.unreached_entries.as_sql(),
            picker_element,
            picker_attributes_json,
            slot_id.0,
        ],
    )?;
    if n == 0 {
        return Err(IrError::not_found(format!("page_setup_slots id={} (update_slot)", slot_id.0)));
    }
    Ok(())
}

/// Delete a slot. Bound grid items keep their row but `slot_id` goes
/// NULL via `ON DELETE SET NULL`. The slot's DaTEI Table, if it had one,
/// is untouched — the reference is one-way.
///
/// Layer-2 rows scoped to `datei-slot-{token}` are not touched here:
/// Layer 2 is opaque to this module, and this is storage. Reconciling
/// them belongs to the caller, via
/// [`crate::pipeline::reconcile_deleted_slot_css`] — which every slot
/// writer reaches through the same tail as
/// [`crate::pipeline::after_slot_write`].
///
/// That reconciliation is **not optional**. The class token is derived
/// from the slot's name, so deleting the row alone would leave the
/// rules keyed on a name that is now free, and a later slot taking it
/// would inherit them. Which is why the token has to be read *before*
/// this call. [`update_slot`] has the same requirement for a rename,
/// answered by [`crate::pipeline::retarget_renamed_slot_css`].
pub fn delete_slot(conn: &Connection, slot_id: SlotId) -> Result<(), IrError> {
    conn.execute("DELETE FROM page_setup_slots WHERE id = ?1", params![slot_id.0])?;
    Ok(())
}

#[cfg(test)]
mod tests {

    // Unit tests exercising the CSS-ident validator, default flag
    // shape, and the even-partition helper only. Table-level
    // behaviour is covered by the integration suite in
    // `tests/page_setup_crud.rs`.
    use super::*;

    #[test]
    fn name_rule() {
        for ok in ["a", "toc", "main-text", "v2", "2col"] {
            assert!(validate_name("slot", ok).is_ok(), "should accept {ok:?}");
        }
        for bad in [
            "",
            "A",
            "Main",
            "main text",
            "main_text",
            "-a",
            "a-",
            "a--b",
            "ä",
            "a,b",
            "a.b",
        ] {
            assert!(
                matches!(validate_name("slot", bad), Err(crate::ir::CoreError::InvalidConfig(_))),
                "should refuse {bad:?}"
            );
        }
    }

    #[test]
    fn even_partition_sums_to_12() {
        for n in 1..=12u32 {
            let parts = even_partition(12, n);
            assert_eq!(parts.len() as u32, n);
            assert_eq!(parts.iter().sum::<u32>(), 12);
            // Every span must be at least 1.
            assert!(parts.iter().all(|&s| s >= 1));
        }
    }

    #[test]
    fn even_partition_takes_remainder_on_last() {
        // n=5 → 12/5 = 2, remainder 12 - 4*2 = 4 → [2,2,2,2,4]
        assert_eq!(even_partition(12, 5), vec![2, 2, 2, 2, 4]);
        // n=4 → 12/4 = 3, remainder 12 - 3*3 = 3 → [3,3,3,3]
        assert_eq!(even_partition(12, 4), vec![3, 3, 3, 3]);
        // n=7 → 12/7 = 1, remainder 12 - 6*1 = 6 → [1,1,1,1,1,1,6]
        assert_eq!(even_partition(12, 7), vec![1, 1, 1, 1, 1, 1, 6]);
    }
}
