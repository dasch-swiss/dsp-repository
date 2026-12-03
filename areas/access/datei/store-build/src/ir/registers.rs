//! The writes of `ir/registers`; its reads are `datei_store`'s.

pub use datei_store::ir::registers::*;
use rusqlite::{params, Connection};

use super::error::IrError;

/// Store the project's registers, replacing the stored ones.
pub fn write(conn: &Connection, registers: &[Register]) -> Result<(), IrError> {
    conn.execute(
        "INSERT INTO project_meta(key, value) VALUES('registers_json', ?1) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![serde_json::to_string(registers)?],
    )?;
    Ok(())
}
