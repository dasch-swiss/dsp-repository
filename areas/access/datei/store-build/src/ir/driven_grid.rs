//! The writes of `ir/driven_grid`; its reads are `datei_store`'s.

pub use datei_store::ir::driven_grid::*;
// ---------------------------------------------------------------
// Persistence
// ---------------------------------------------------------------
use rusqlite::{params, Connection};

use super::{IrError, ViewId};

/// Replace a view's grid with `def`.
///
/// Whole-definition write, like the sequential table's: a partial
/// grid can never reach storage, and reconciling row-by-row would
/// have to invent identities the design does not carry. Every band name
/// must satisfy [`super::page_setup::validate_name`].
pub fn save_definition(conn: &Connection, view_id: ViewId, def: &DrivenGridDef) -> Result<(), IrError> {
    for band in &def.bands {
        super::page_setup::validate_name("band", &band.name)?;
    }
    conn.execute("DELETE FROM driven_band_defs WHERE view_id = ?1", params![view_id.0])?;

    let mut band_stmt = conn.prepare(
        "INSERT INTO driven_band_defs \
             (view_id, sort_index, name, guard, \
              default_condition, default_value_json, default_style_json) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )?;
    let mut cell_stmt = conn.prepare(
        "INSERT INTO driven_band_cells (band_id, sort_index, condition, value_json, style_json) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
    )?;

    for (sort_index, band) in def.bands.iter().enumerate() {
        band_stmt.execute(params![
            view_id.0,
            sort_index as i64,
            band.name,
            band.guard,
            band.default_cell.as_ref().map(|c| &c.condition),
            band.default_cell.as_ref().and_then(|c| c.value_json.as_ref()),
            band.default_cell.as_ref().and_then(|c| c.style_json.as_ref()),
        ])?;
        let band_id = conn.last_insert_rowid();
        for (cell_index, cell) in band.cells.iter().enumerate() {
            cell_stmt.execute(params![
                band_id,
                cell_index as i64,
                cell.condition,
                cell.value_json,
                cell.style_json,
            ])?;
        }
    }
    Ok(())
}
