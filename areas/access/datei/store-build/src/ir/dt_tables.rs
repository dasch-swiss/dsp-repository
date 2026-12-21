//! The writes of `ir/dt_tables`; its reads are `datei_store`'s.

pub use datei_store::ir::dt_tables::*;
use rusqlite::{params, Connection};

use super::error::IrError;
use super::page_setup::validate_name;
use super::types::{DtTableId, ViewId};

/// Create a new, empty table definition (no rows). The row lands on the
/// raw storage defaults — whole-file containment, all bound TEI files,
/// restricted to the current chunk, condition `true` — which every
/// caller immediately supersedes with [`save_definition`] in the same
/// transaction, so those defaults are provisional and never observed.
/// Returns the new row's id.
pub fn create_table(conn: &Connection, view_id: ViewId, name: &str) -> Result<DtTableId, IrError> {
    validate_name("table", name)?;
    conn.execute("INSERT INTO dt_tables(view_id, name) VALUES(?1, ?2)", params![view_id.0, name])?;
    Ok(DtTableId(conn.last_insert_rowid()))
}

/// Persist a full definition onto an existing table: update the
/// table-level fields (a rename is re-validated), then
/// replace every row and cell wholesale. Row names must be unique
/// within the table.
pub fn save_definition(conn: &Connection, table_id: DtTableId, def: &DtTableDef) -> Result<(), IrError> {
    let table = get_table(conn, table_id)?
        .ok_or_else(|| IrError::not_found(format!("dt_tables id={} (save_definition)", table_id.0)))?;
    validate_name("table", &def.name)?;

    // A chunk restriction narrows the table to the chunk's own source
    // file (`dt_scope::resolve_scope`). Only a view that chunks has such
    // a chunk: every other unit spans every file — the one unit of a
    // `file_based` view with no chunking included — so the table would
    // resolve to an empty scope and paint nothing, silently.
    //
    // Checked here, at the single low-level write, rather than in each
    // caller: saving a table definition and the config-doc restore both reach
    // this function, and a third caller would otherwise reopen the gap.
    if def.restrict_to_current_chunk
        && super::view_config::resolve_unit_model(conn, table.view_id)? != super::view_config::UnitModel::Chunks
    {
        return Err(IrError::InvalidConfig(format!(
            "table `{}` restricts to the current chunk, which a view whose \
             units span all files does not have",
            def.name
        )));
    }

    // Validate all row names (and their uniqueness within this
    // definition) before writing anything.
    for (i, row) in def.rows.iter().enumerate() {
        validate_name("row", &row.name)?;
        if def.rows[..i].iter().any(|earlier| earlier.name == row.name) {
            return Err(IrError::InvalidConfig(format!(
                "row name `{}` is used by another row in this table",
                row.name
            )));
        }
    }

    conn.execute(
        "UPDATE dt_tables SET \
             name = ?1, containment_path = ?2, \
             file_ids_json = ?3, restrict_to_current_chunk = ?4, \
             condition = ?5, style_json = ?6 \
         WHERE id = ?7",
        params![
            def.name,
            def.containment_path,
            def.file_ids_json,
            def.restrict_to_current_chunk as i64,
            def.condition,
            def.style_json,
            table_id.0,
        ],
    )?;

    // Wholesale replace: dt_cells cascade off dt_rows.
    conn.execute("DELETE FROM dt_rows WHERE table_id = ?1", params![table_id.0])?;
    for (row_idx, row) in def.rows.iter().enumerate() {
        conn.execute(
            "INSERT INTO dt_rows(table_id, sort_index, name, \
                                 picker_element, filter_json, condition, style_json, level) \
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                table_id.0,
                row_idx as i64,
                row.name,
                row.picker_element,
                row.filter_json,
                row.condition,
                row.style_json,
                row.level,
            ],
        )?;
        let row_id = conn.last_insert_rowid();
        for (cell_idx, cell) in row.cells.iter().enumerate() {
            conn.execute(
                "INSERT INTO dt_cells(row_id, sort_index, condition, value_json, style_json) \
                 VALUES(?1, ?2, ?3, ?4, ?5)",
                params![
                    row_id,
                    cell_idx as i64,
                    cell.condition,
                    cell.value_json,
                    cell.style_json,
                ],
            )?;
        }
    }
    Ok(())
}

/// Delete a table definition. Rows and cells cascade away; any slot
/// referencing it keeps its row but `dt_table_id` goes NULL via
/// `ON DELETE SET NULL` (the slot then renders an empty cell).
pub fn delete_table(conn: &Connection, table_id: DtTableId) -> Result<(), IrError> {
    conn.execute("DELETE FROM dt_tables WHERE id = ?1", params![table_id.0])?;
    Ok(())
}
