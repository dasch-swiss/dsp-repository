//! The writes of `ir/nav_prepared`; its reads are `datei_store`'s.

use std::collections::BTreeMap;

pub use datei_store::ir::nav_prepared::*;
use rusqlite::{params, Connection};

use super::error::IrError;
use super::types::{DtTableId, ViewId};

/// Write `table` as the rows of `table_id` of `view`, for the unit at
/// `unit` or, with `None`, for every unit.
pub(crate) fn store_table(
    conn: &Connection,
    view: ViewId,
    table_id: DtTableId,
    unit: Option<usize>,
    table: &PreparedTable,
) -> Result<(), IrError> {
    let unit = unit.map_or(EVERY_UNIT, |u| u as i64);
    conn.prepare_cached(
        "INSERT INTO nav_prepared_tables \
         (view_id, table_id, unit_pos, name, guard, reference_bound, claimed_ids) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )?
    .execute(params![
        view.0,
        table_id.0,
        unit,
        table.name,
        table.guard,
        table.reference_bound,
        serde_json::to_string(&table.claimed_ids).expect("strings serialise"),
    ])?;
    let mut insert = conn.prepare_cached(
        "INSERT INTO nav_prepared_rows \
         (view_id, table_id, unit_pos, ord, row_token, level, durable_id, unit_target, cells) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
    )?;
    for (ord, row) in table.rows.iter().enumerate() {
        insert.execute(params![
            view.0,
            table_id.0,
            unit,
            ord as i64,
            row.row_token,
            row.level,
            row.durable_id,
            row.unit_pos.map(|p| p as i64),
            serde_json::to_string(&row.cells).expect("cells serialise"),
        ])?;
    }
    Ok(())
}

/// Free every prepared row and the record of the preparation.
pub fn clear(conn: &Connection) -> Result<(), IrError> {
    conn.execute_batch(
        "DELETE FROM nav_prepared_rows;
         DELETE FROM nav_prepared_tables;
         DELETE FROM nav_prepared_meta;
         DELETE FROM nav_prepared_inputs;",
    )?;
    Ok(())
}

/// Record a finished preparation: the fingerprint of `parts` and its parts.
pub(crate) fn write_meta(conn: &Connection, parts: &BTreeMap<String, String>) -> Result<(), IrError> {
    conn.execute(
        "INSERT INTO nav_prepared_meta (id, fingerprint, engine_version, built_at) \
         VALUES (1, ?1, ?2, strftime('%Y-%m-%dT%H:%M:%fZ','now'))",
        params![overall(parts), NAV_ENGINE_VERSION],
    )?;
    let mut insert = conn.prepare("INSERT INTO nav_prepared_inputs (part, digest) VALUES (?1, ?2)")?;
    for (part, digest) in parts {
        insert.execute(params![part, digest])?;
    }
    Ok(())
}
