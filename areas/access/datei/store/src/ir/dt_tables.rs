//! Typed accessors over the DaTEI Table definition tables:
//! `dt_tables`, `dt_rows`, and `dt_cells`.
//!
//! # Concept
//!
//! A DaTEI Table is a declarative template for the rule-based painter:
//! a scope (file set + containment path + chunk restriction) plus an
//! ordered list of rows (rules), each with an ordered list of cells
//! (fields). The `dt_tables` row is the stable identity a page-setup
//! slot references (`page_setup_slots.dt_table_id`); the rows and
//! cells beneath it are **replaced wholesale** on every
//! [`save_definition`] — the save unit is the whole definition, so
//! row/cell ids are not stable and nothing outside this module may
//! hold on to them.
//!
//! Row order (`sort_index`) is semantic: it is the same-node firing
//! tiebreak of the printer's event stream. Cell order is the emission
//! order within a firing.
//!
//! # Scope of this module
//!
//! Storage only — table I/O plus the storage invariants:
//!
//! - Table names are unique per view; row names are unique per table.
//! - Names are their own CSS class tokens (`datei-table-{name}`, `datei-table-row-{name}`) and must
//!   satisfy [`crate::ir::page_setup::validate_name`], the one name rule.
//!
//! Expression *content* (filter JSON, condition text, value JSON) is
//! opaque here — validated by the save handlers, evaluated by the
//! printer. All mutators take `&Connection` so callers can wrap them
//! in a `LifecycleTx`.

pub use datei_core::ir::dt_tables::*;
use rusqlite::{params, Connection, OptionalExtension};

use super::error::IrError;
use super::types::{DtTable, DtTableId, ViewId};

/// List every table for a view, ordered by `id` (stable creation order).
pub fn list_tables(conn: &Connection, view_id: ViewId) -> Result<Vec<DtTable>, IrError> {
    let mut stmt = conn.prepare(
        "SELECT id, name, containment_path, file_ids_json, \
                restrict_to_current_chunk, condition, style_json \
         FROM dt_tables WHERE view_id = ?1 ORDER BY id",
    )?;
    let rows = stmt
        .query_map(params![view_id.0], |r| {
            Ok(DtTable {
                id: DtTableId(r.get::<_, i64>(0)?),
                view_id,
                name: r.get(1)?,
                containment_path: r.get(2)?,
                file_ids_json: r.get(3)?,
                restrict_to_current_chunk: r.get::<_, i64>(4)? != 0,
                condition: r.get(5)?,
                style_json: r.get(6)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// The id of the view's table called `name`, or `None` when no name was
/// given.
///
/// Callers hold a table's **name**, not its row id: the name is what the
/// table-set write and the config document key on, and it survives a
/// table-set save (which reconciles by name). A name the view does not
/// have is a configuration error rather than a silent unbinding, so it
/// is an `InvalidConfig` and the caller's transaction rolls back.
pub fn resolve_table_by_name(
    conn: &Connection,
    view_id: ViewId,
    name: Option<&str>,
) -> Result<Option<DtTableId>, IrError> {
    let Some(name) = name else {
        return Ok(None);
    };
    conn.query_row(
        "SELECT id FROM dt_tables WHERE view_id = ?1 AND name = ?2",
        params![view_id.0, name],
        |r| r.get::<_, i64>(0),
    )
    .optional()?
    .map(|id| Some(DtTableId(id)))
    .ok_or_else(|| IrError::InvalidConfig(format!("view has no table named `{name}`")))
}

/// Fetch a single table row by id, or `None` when it does not exist.
pub fn get_table(conn: &Connection, table_id: DtTableId) -> Result<Option<DtTable>, IrError> {
    let mut stmt = conn.prepare(
        "SELECT view_id, name, containment_path, file_ids_json, \
                restrict_to_current_chunk, condition, style_json \
         FROM dt_tables WHERE id = ?1",
    )?;
    let row = stmt
        .query_row(params![table_id.0], |r| {
            Ok(DtTable {
                id: table_id,
                view_id: ViewId(r.get::<_, i64>(0)?),
                name: r.get(1)?,
                containment_path: r.get(2)?,
                file_ids_json: r.get(3)?,
                restrict_to_current_chunk: r.get::<_, i64>(4)? != 0,
                condition: r.get(5)?,
                style_json: r.get(6)?,
            })
        })
        .optional()?;
    Ok(row)
}

/// Read a table's full definition, or `None` when the table does not
/// exist. Returns exactly what [`save_definition`] persisted.
pub fn get_definition(conn: &impl crate::Reads, table_id: DtTableId) -> Result<Option<DtTableDef>, IrError> {
    let conn = crate::handle::conn(conn);
    let Some(table) = get_table(conn, table_id)? else {
        return Ok(None);
    };

    let mut rows_stmt = conn.prepare(
        "SELECT id, name, picker_element, filter_json, condition, style_json, level \
         FROM dt_rows WHERE table_id = ?1 ORDER BY sort_index",
    )?;
    let row_records = rows_stmt
        .query_map(params![table_id.0], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                DtRowDef {
                    name: r.get(1)?,
                    picker_element: r.get(2)?,
                    filter_json: r.get(3)?,
                    condition: r.get(4)?,
                    style_json: r.get(5)?,
                    level: r.get(6)?,
                    cells: Vec::new(),
                },
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;

    let mut cells_stmt = conn.prepare(
        "SELECT condition, value_json, style_json \
         FROM dt_cells WHERE row_id = ?1 ORDER BY sort_index",
    )?;
    let mut rows = Vec::with_capacity(row_records.len());
    for (row_id, mut row) in row_records {
        row.cells = cells_stmt
            .query_map(params![row_id], |r| {
                Ok(DtCellDef {
                    condition: r.get(0)?,
                    value_json: r.get(1)?,
                    style_json: r.get(2)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        rows.push(row);
    }

    Ok(Some(DtTableDef {
        name: table.name,
        containment_path: table.containment_path,
        file_ids_json: table.file_ids_json,
        restrict_to_current_chunk: table.restrict_to_current_chunk,
        condition: table.condition,
        style_json: table.style_json,
        rows,
    }))
}
