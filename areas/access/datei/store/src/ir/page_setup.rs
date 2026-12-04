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

pub use datei_core::ir::page_setup::*;
use rusqlite::{params, Connection, OptionalExtension};

use super::error::IrError;
use super::types::{
    DtTableId, GridItemId, PageSetupGrid, PageSetupGridItem, PageSetupSlot, SlotId, SlotKind, UnreachedEntries, ViewId,
};

/// Read the `page_setup_grids` presence marker for `view_id`.
///
/// [`seed_default`] writes the row when a view is created, so a read
/// that finds nothing means the DB has been corrupted out of band.
pub fn get_grid(conn: &impl crate::Reads, view_id: ViewId) -> Result<Option<PageSetupGrid>, IrError> {
    let conn = crate::handle::conn(conn);
    let mut stmt = conn.prepare("SELECT 1 FROM page_setup_grids WHERE view_id = ?1")?;
    let row = stmt
        .query_row(params![view_id.0], |_| Ok(PageSetupGrid { view_id }))
        .optional()?;
    Ok(row)
}

// ------------------------------------------------------------------
// Grid item CRUD (v19: list-of-rows 12-col subgrid)
// ------------------------------------------------------------------

/// List every grid item for `view_id`, ordered by `(row_index,
/// col_start)`.
pub fn list_grid_items(conn: &impl crate::Reads, view_id: ViewId) -> Result<Vec<PageSetupGridItem>, IrError> {
    let conn = crate::handle::conn(conn);
    let mut stmt = conn.prepare(
        "SELECT id, row_index, col_start, col_span, slot_id, row_span, hideable, toggle_label \
         FROM page_setup_grid_items \
         WHERE view_id = ?1 \
         ORDER BY row_index, col_start",
    )?;
    let rows = stmt
        .query_map(params![view_id.0], |r| {
            Ok(PageSetupGridItem {
                id: GridItemId(r.get::<_, i64>(0)?),
                view_id,
                row_index: r.get::<_, i64>(1)? as u32,
                col_start: r.get::<_, i64>(2)? as u32,
                col_span: r.get::<_, i64>(3)? as u32,
                row_span: r.get::<_, i64>(5)? as u32,
                slot_id: r.get::<_, Option<i64>>(4)?.map(SlotId),
                hideable: r.get::<_, i64>(6)? != 0,
                toggle_label: r.get(7)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// The slots placed in at least one hideable item of the view, once each,
/// in the grid order of their first hideable item (row, then column).
pub fn list_hideable_slots(conn: &impl crate::Reads, view_id: ViewId) -> Result<Vec<HideableSlot>, IrError> {
    let conn = crate::handle::conn(conn);
    let mut stmt = conn.prepare(
        "SELECT s.name, i.toggle_label \
         FROM page_setup_grid_items i \
         JOIN page_setup_slots s ON s.id = i.slot_id \
         WHERE i.view_id = ?1 AND i.hideable = 1 \
         ORDER BY i.row_index, i.col_start",
    )?;
    let rows = stmt
        .query_map(params![view_id.0], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    let mut slots: Vec<HideableSlot> = Vec::new();
    for (name, label) in rows {
        if slots.iter().any(|s| s.name == name) {
            continue;
        }
        let label = if label.is_empty() { name.clone() } else { label };
        slots.push(HideableSlot { name, label });
    }
    Ok(slots)
}

/// Return the current number of rows in a view's grid.
pub fn row_count(conn: &Connection, view_id: ViewId) -> Result<u32, IrError> {
    Ok(grid_rows(&list_grid_items(conn, view_id)?))
}

/// Run [`check_coverage`] over the view's stored items; a failure means the
/// mutation that just ran is buggy, so the caller's transaction must not
/// commit.
pub fn ensure_coverage(conn: &Connection, view_id: ViewId) -> Result<(), IrError> {
    let cells: Vec<_> = list_grid_items(conn, view_id)?
        .iter()
        .map(|i| (i.row_index, i.col_start, i.col_span, i.row_span))
        .collect();
    check_coverage(&cells).map_err(|_| IrError::Invariant("page-setup mutation broke the grid coverage invariant"))
}

/// Refuse `op` when any of `ids` is an item with `row_span > 1`: moving
/// its columns would break coverage in the rows below.
pub fn ensure_unspanned(conn: &Connection, view_id: ViewId, ids: &[i64], op: &str) -> Result<(), IrError> {
    let items = list_grid_items(conn, view_id)?;
    if items.iter().any(|i| ids.contains(&i.id.0) && i.row_span > 1) {
        return Err(IrError::InvalidConfig(format!(
            "{op}: a spanning item cannot change its columns"
        )));
    }
    Ok(())
}

/// Refuse a slot kind the view cannot render.
///
/// `Text` resolves its picker against a single-file reading position,
/// which only a `file_based` view has. `Table` fits every kind — it
/// resolves its own scope from the view's file bindings
/// (`dt_scope::resolve_scope`), not from the unit. `FileDriven` paints
/// the window a driving file declared, so it fits only the kind that
/// has one.
///
/// Checked at both low-level writes ([`create_slot`] and
/// [`set_slot_kind`]) rather than in each caller: a slot's kind can be
/// set at creation or changed later, and the handlers, the CLI and the
/// config-doc restore all reach one or the other.
pub fn ensure_kind_fits_view(conn: &Connection, view_id: ViewId, kind: SlotKind) -> Result<(), IrError> {
    let view_kind = super::view_config::resolve_display_unit_kind(conn, view_id)?;
    use super::view_config::DisplayUnitKind;
    let fits = matches!(
        (kind, view_kind),
        (SlotKind::Table, _)
            | (SlotKind::Text, DisplayUnitKind::FileBased)
            | (SlotKind::FileDriven, DisplayUnitKind::FileDriven)
    );
    if !fits {
        return Err(IrError::InvalidConfig(format!(
            "a `{}` slot does not fit a view whose units are `{}`",
            kind.as_sql(),
            view_kind.as_sql()
        )));
    }
    Ok(())
}

/// List every slot for a view, ordered by `id` (stable insertion order).
pub fn list_slots(conn: &impl crate::Reads, view_id: ViewId) -> Result<Vec<PageSetupSlot>, IrError> {
    let conn = crate::handle::conn(conn);
    let mut stmt = conn.prepare(
        "SELECT id, name, kind, dt_table_id, ignore_chunk_boundaries, dom_equivalent, \
                keep_only_targets_of_chunk_refs, keep_only_sources_linking_to_chunk, \
                unreached_entries, picker_element, picker_attributes_json \
         FROM page_setup_slots \
         WHERE view_id = ?1 \
         ORDER BY id",
    )?;
    let rows = stmt
        .query_map(params![view_id.0], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<i64>>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, i64>(5)?,
                r.get::<_, i64>(6)?,
                r.get::<_, i64>(7)?,
                r.get::<_, String>(8)?,
                r.get::<_, String>(9)?,
                r.get::<_, Option<String>>(10)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    rows.into_iter()
        .map(|(id, name, kind, dt_table_id, icb, de, kt, ks, ue, pe, paj)| {
            Ok(PageSetupSlot {
                id: SlotId(id),
                view_id,
                name,
                kind: SlotKind::from_sql(&kind)?,
                dt_table_id: dt_table_id.map(DtTableId),
                ignore_chunk_boundaries: icb != 0,
                dom_equivalent: de != 0,
                keep_only_targets_of_chunk_refs: kt != 0,
                keep_only_sources_linking_to_chunk: ks != 0,
                unreached_entries: UnreachedEntries::from_sql(&ue)?,
                picker_element: pe,
                picker_attributes_json: paj,
            })
        })
        .collect()
}

/// Fetch a single slot by id, or `None` when it does not exist.
pub fn get_slot(conn: &Connection, slot_id: SlotId) -> Result<Option<PageSetupSlot>, IrError> {
    let mut stmt = conn.prepare(
        "SELECT view_id, name, kind, dt_table_id, ignore_chunk_boundaries, dom_equivalent, \
                keep_only_targets_of_chunk_refs, keep_only_sources_linking_to_chunk, \
                unreached_entries, picker_element, picker_attributes_json \
         FROM page_setup_slots WHERE id = ?1",
    )?;
    let row = stmt
        .query_row(params![slot_id.0], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<i64>>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, i64>(5)?,
                r.get::<_, i64>(6)?,
                r.get::<_, i64>(7)?,
                r.get::<_, String>(8)?,
                r.get::<_, String>(9)?,
                r.get::<_, Option<String>>(10)?,
            ))
        })
        .optional()?;
    row.map(|(view_id, name, kind, dt_table_id, icb, de, kt, ks, ue, pe, paj)| {
        Ok(PageSetupSlot {
            id: slot_id,
            view_id: ViewId(view_id),
            name,
            kind: SlotKind::from_sql(&kind)?,
            dt_table_id: dt_table_id.map(DtTableId),
            ignore_chunk_boundaries: icb != 0,
            dom_equivalent: de != 0,
            keep_only_targets_of_chunk_refs: kt != 0,
            keep_only_sources_linking_to_chunk: ks != 0,
            unreached_entries: UnreachedEntries::from_sql(&ue)?,
            picker_element: pe,
            picker_attributes_json: paj,
        })
    })
    .transpose()
}

/// The `kind = table` slot bound to `table_id`, or `None` when none is.
///
/// A table's auto-managed slot binds it through `dt_table_id`, so a table
/// writer that must keep the slot in lock-step with the table (delete the
/// slot when the table goes) resolves it by the table id it holds. The
/// binding is 1:1 in the auto-managed model, so this reads the first such
/// row and stops.
pub fn slot_bound_to_table(conn: &Connection, table_id: DtTableId) -> Result<Option<PageSetupSlot>, IrError> {
    let id: Option<i64> = conn
        .query_row(
            "SELECT id FROM page_setup_slots \
             WHERE dt_table_id = ?1 AND kind = 'table' ORDER BY id LIMIT 1",
            params![table_id.0],
            |r| r.get(0),
        )
        .optional()?;
    match id {
        Some(id) => get_slot(conn, SlotId(id)),
        None => Ok(None),
    }
}
