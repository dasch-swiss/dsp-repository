//! Typed accessors over the page-setup tables:
//! `page_setup_grids`, `page_setup_slots`, and `page_setup_grid_items`.
//!
//! # Concept
//!
//! Each view MAY carry a page setup — a **flat 12-column subgrid**
//! organised as a list of rows. Every position `(row, column)` with
//! `row` in `0..rows` and `column` in `0..12` is covered by exactly one
//! item: the item anchored in that row whose `col_start`/`col_span`
//! contain the column, or an item anchored in an earlier row whose
//! `row_span` reaches this row. A row's *free runs* are the maximal
//! column runs not covered from above; the row's own items partition
//! its free runs. `row_index` is 0-based and dense across a view.
//!
//! Column operations treat columns covered from above, and the columns of
//! the row's own spanning items, as walls: redistribution runs per
//! *segment* (a free run split at the row's own spanning items), and an
//! operation that would move a spanning item's columns is refused.
//! Items may be bound to a slot; each slot resolves a picker pattern against the
//! source tree to select the subtree rendered inside its bound cell.
//! Grid name is hardcoded to `"main"` at composer/render time —
//! `page_setup_grids` is a presence marker only.
//!
//! See CLAUDE.md's "Marker classes" section
//! for how the `datei-slot-{token}` classes flow into the DOM. The
//! `datei-grid` class lives on the outer wrapper `<div>` only
//! and is NOT stamped on descendants.
//!
//! # Scope of this module
//!
//! Storage only — this module owns table I/O. It:
//!
//! - Enforces the coverage invariant ([`check_coverage`]) at the end of every mutation of the grid.
//! - Enforces uniqueness of `(view_id, name)` on slots.
//! - Enforces the one name rule ([`validate_name`]) on slot names, which are their own
//!   `datei-slot-{name}` class tokens.
//!
//! It does NOT do:
//!
//! - Any render-time work. The slot renderer (`crate::viewer::slot_render`) consumes these rows.
//!
//! All mutators take `&Connection` so callers can wrap them in a
//! `LifecycleTx` where the broader save flow lives.

use super::error::CoreError;
use super::types::{PageSetupGridItem, UnreachedEntries};

// ------------------------------------------------------------------
// Enums for the item-mutation API
// ------------------------------------------------------------------

/// Where a new item is inserted into an existing row.
///
/// `Left` prepends at the row's leftmost position (new item ends up
/// at `col_start=0`); `Right` appends after the row's rightmost
/// item. Both variants trigger even redistribution of `12 / (n+1)`
/// columns across the resulting items; the last item takes the
/// remainder.
///
/// An `After(GridItemId)` variant is deliberately omitted — the UI
/// only exposes Left/Right buttons on each row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InsertPosition {
    Left,
    Right,
}

/// Which border of an item is being shifted by one column.
///
/// `Left` moves the item's **left** border one column to the left:
/// the item expands into its left neighbour. This item's `col_start`
/// decreases by 1 and its `col_span` increases by 1; the left
/// neighbour's `col_span` decreases by 1. Corresponds to the `←`
/// button on the item.
///
/// `Right` moves the item's **right** border one column to the
/// right: the item expands into its right neighbour. This item's
/// `col_span` increases by 1; the right neighbour's `col_start`
/// increases by 1 and its `col_span` decreases by 1. Corresponds to
/// the `→` button on the item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BorderDirection {
    Left,
    Right,
}

// ------------------------------------------------------------------
// Name validation
// ------------------------------------------------------------------

/// The one name rule for slots, DaTEI tables, DaTEI rows and driven
/// bands: a name is `[a-z0-9]+(-[a-z0-9]+)*` — ASCII lowercase letters
/// and digits, runs separated by single hyphens, never empty.
///
/// The name *is* the CSS class token (`datei-slot-{name}`,
/// `datei-table-{name}`, `datei-table-row-{name}`), so it is interpolated verbatim into a
/// `class` attribute in rendered HTML and into a generated selector in
/// the composed stylesheet, both of which reach public readers. This
/// rule is what keeps a name from carrying `"`, `<`, `{` or `}` out of
/// its attribute or rule. Names arrive over an unauthenticated API and an
/// applied configuration document writes them past the save path, so every write path
/// calls this function rather than relying on any one caller.
pub fn validate_name(kind: &'static str, name: &str) -> Result<(), CoreError> {
    match name_error(kind, name) {
        None => Ok(()),
        Some(message) => Err(CoreError::InvalidConfig(message)),
    }
}

/// Table names a table may not take: `datei-table-{name}` would be the
/// class of the table's own rows, cells, empty marker or branch. `row` and
/// `cell` also reserve every name they start (`row-x`, `cell-1-2`), since
/// `datei-table-row-x` is a row part's class.
pub const RESERVED_TABLE_NAMES: [&str; 4] = ["row", "cell", "empty", "branch"];

/// The name rule's refusal message for `name`, or `None` when it passes.
pub fn name_error(kind: &'static str, name: &str) -> Option<String> {
    let first_word = name.split('-').next().unwrap_or(name);
    if kind == "table" && (RESERVED_TABLE_NAMES.contains(&name) || matches!(first_word, "row" | "cell")) {
        return Some(format!(
            "table name `{name}` is reserved: it would collide with the class of a \
             table's own markup (reserved: {}; `row` and `cell` also as a first word)",
            RESERVED_TABLE_NAMES.join(", ")
        ));
    }
    let valid = name
        .split('-')
        .all(|run| !run.is_empty() && run.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()));
    (!valid).then(|| {
        format!(
            "{kind} name `{name}` is invalid: use lowercase ASCII letters and \
             digits, with single hyphens between them (e.g. `main-text`)"
        )
    })
}

/// A slot a reader can hide, with the label of its toggle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HideableSlot {
    pub name: String,
    /// The toggle label of the slot's first hideable item in grid order;
    /// the slot name when that label is empty.
    pub label: String,
}

/// The number of rows in a grid: one past the last row any item covers.
pub fn grid_rows(items: &[PageSetupGridItem]) -> u32 {
    items.iter().map(|i| i.row_index + i.row_span).max().unwrap_or(0)
}

/// Check the coverage rule over `cells`, each `(row_index, col_start,
/// col_span, row_span)`: every span is at least 1, no item leaves the 12
/// columns, and every position `(row, column)` with `row` in `0..N` (`N` =
/// the largest `row_index + row_span`) is covered by exactly one item. The
/// error names the offending cell.
pub fn check_coverage(cells: &[(u32, u32, u32, u32)]) -> Result<(), String> {
    let mut rows = 0_u32;
    for &(row, col, col_span, row_span) in cells {
        if col_span < 1 || row_span < 1 {
            return Err(format!("grid item at row {row} column {col} has a span below 1"));
        }
        if col.checked_add(col_span).is_none_or(|end| end > 12) {
            return Err(format!(
                "grid item at row {row} column {col} spans {col_span} columns \
                 past the 12th"
            ));
        }
        let end = row
            .checked_add(row_span)
            .ok_or_else(|| format!("grid item at row {row} column {col} has an out-of-range row span"))?;
        rows = rows.max(end);
    }
    let mut covered = vec![false; rows as usize * 12];
    for &(row, col, col_span, row_span) in cells {
        for r in row..row + row_span {
            for c in col..col + col_span {
                let slot = &mut covered[r as usize * 12 + c as usize];
                if *slot {
                    return Err(format!("grid position row {r} column {c} is covered by two items"));
                }
                *slot = true;
            }
        }
    }
    match covered.iter().position(|&c| !c) {
        Some(at) => Err(format!(
            "grid position row {} column {} is covered by no item",
            at / 12,
            at % 12
        )),
        None => Ok(()),
    }
}

/// The item covering `(row, col)`: anchored at or above `row`, with its
/// column range containing `col` and its row range reaching `row`.
pub fn covering_item(items: &[PageSetupGridItem], row: u32, col: u32) -> Option<&PageSetupGridItem> {
    items.iter().find(|i| {
        i.row_index <= row && row < i.row_index + i.row_span && i.col_start <= col && col < i.col_start + i.col_span
    })
}

/// Whether `set_row_span(item, row_span + 1)` would be accepted: the item's
/// last covered row is not the grid's last row, and no position below its
/// columns is held by a bound cell.
pub fn can_extend_down(items: &[PageSetupGridItem], item: &PageSetupGridItem) -> bool {
    let next = item.row_index + item.row_span;
    next < grid_rows(items)
        && (item.col_start..item.col_start + item.col_span)
            .all(|col| covering_item(items, next, col).is_none_or(|i| i.slot_id.is_none()))
}

/// The maximal column runs not covered by any item satisfying `is_wall`,
/// as `(col_start, col_span)` in column order.
fn open_runs(items: &[PageSetupGridItem], is_wall: impl Fn(&PageSetupGridItem) -> bool) -> Vec<(u32, u32)> {
    let mut wall = [false; 12];
    for item in items.iter().filter(|i| is_wall(i)) {
        for col in item.col_start..item.col_start + item.col_span {
            wall[col as usize] = true;
        }
    }
    let mut runs = Vec::new();
    let mut col = 0_u32;
    while col < 12 {
        if wall[col as usize] {
            col += 1;
            continue;
        }
        let start = col;
        while col < 12 && !wall[col as usize] {
            col += 1;
        }
        runs.push((start, col - start));
    }
    runs
}

/// The maximal column runs of `row` not covered by an item anchored in
/// an earlier row, as `(col_start, col_span)` in column order.
pub fn free_runs(items: &[PageSetupGridItem], row: u32) -> Vec<(u32, u32)> {
    open_runs(items, |i| i.row_index < row && row < i.row_index + i.row_span)
}

/// The maximal column runs of `row` that hold the row's own non-spanning
/// items: [`free_runs`] split at the row's own spanning items.
pub fn segments(items: &[PageSetupGridItem], row: u32) -> Vec<(u32, u32)> {
    open_runs(items, |i| {
        (i.row_index < row && row < i.row_index + i.row_span) || (i.row_index == row && i.row_span > 1)
    })
}

/// The segment of `row` a new item joins at `position`: its first for
/// `Left`, its last for `Right`.
pub fn edge_segment(items: &[PageSetupGridItem], row: u32, position: InsertPosition) -> Option<(u32, u32)> {
    let segs = segments(items, row);
    match position {
        InsertPosition::Left => segs.first(),
        InsertPosition::Right => segs.last(),
    }
    .copied()
}

/// Whether `insert_item_in_row(row, position)` would be accepted: the row
/// exists and its edge segment has a free column for one more item.
pub fn can_insert_at_row_edge(items: &[PageSetupGridItem], row: u32, position: InsertPosition) -> bool {
    row < grid_rows(items)
        && edge_segment(items, row, position).is_some_and(|seg| (segment_items(items, row, seg).len() as u32) < seg.1)
}

/// The non-spanning items anchored in `row` whose columns lie within the
/// segment `(start, span)`, ordered by `col_start`.
pub fn segment_items(items: &[PageSetupGridItem], row: u32, (start, span): (u32, u32)) -> Vec<PageSetupGridItem> {
    let mut group: Vec<PageSetupGridItem> = items
        .iter()
        .filter(|i| i.row_index == row && i.row_span == 1 && start <= i.col_start && i.col_start < start + span)
        .cloned()
        .collect();
    group.sort_by_key(|i| i.col_start);
    group
}

/// Compute the even-distribution partition of `total` columns across `n`
/// items. Each of the first `n-1` items gets `total / n` columns; the
/// last item takes the remainder.
///
/// Panics unless `1 <= n <= total` (caller guarantees).
pub fn even_partition(total: u32, n: u32) -> Vec<u32> {
    debug_assert!((1..=total).contains(&n));
    let base = total / n;
    let mut out = vec![base; n as usize];
    let last = total - base * (n - 1);
    out[(n - 1) as usize] = last;
    out
}

/// The distinct items holding the positions `claimed` x `cols`; refuses when
/// any of them is bound to a slot.
pub fn empty_holders<'a>(
    items: &'a [PageSetupGridItem],
    claimed: &std::ops::Range<u32>,
    cols: &std::ops::Range<u32>,
) -> Result<Vec<&'a PageSetupGridItem>, CoreError> {
    let mut holders: Vec<&PageSetupGridItem> = Vec::new();
    for row in claimed.clone() {
        for col in cols.clone() {
            let holder = covering_item(items, row, col)
                .ok_or(CoreError::Invariant("a grid position inside the grid is covered by no item"))?;
            if holder.slot_id.is_some() {
                return Err(CoreError::InvalidConfig(format!(
                    "set_row_span: cell (row {row}, column {col}) holds a bound item"
                )));
            }
            if !holders.iter().any(|h| h.id == holder.id) {
                holders.push(holder);
            }
        }
    }
    Ok(holders)
}

// ------------------------------------------------------------------
// Slot CRUD (unchanged from v18)
// ------------------------------------------------------------------

/// Flag bundle for [`create_slot`] and [`update_slot`]. Order matches
/// the column list on `page_setup_slots`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlotFlags {
    pub ignore_chunk_boundaries: bool,
    pub dom_equivalent: bool,
    pub keep_only_targets_of_chunk_refs: bool,
    pub keep_only_sources_linking_to_chunk: bool,
    pub unreached_entries: UnreachedEntries,
}

impl Default for SlotFlags {
    /// Defaults mirror the DDL column defaults: dom_equivalent is on;
    /// ignore_chunk_boundaries and the two ref-filter flags are off (a
    /// fresh slot respects chunk boundaries and applies no ref filter).
    fn default() -> Self {
        Self {
            ignore_chunk_boundaries: false,
            dom_equivalent: true,
            keep_only_targets_of_chunk_refs: false,
            keep_only_sources_linking_to_chunk: false,
            unreached_entries: UnreachedEntries::Show,
        }
    }
}
