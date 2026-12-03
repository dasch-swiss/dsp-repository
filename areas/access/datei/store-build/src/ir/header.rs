//! The writes of `ir/header`; its reads are `datei_store`'s.

pub use datei_store::ir::header::*;
use rusqlite::{params, Connection};

use super::error::IrError;

/// Store the project's header list, replacing the stored one.
pub fn write(conn: &Connection, entries: &[HeaderEntry]) -> Result<(), IrError> {
    conn.execute(
        "INSERT INTO project_meta(key, value) VALUES('header_json', ?1) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![serde_json::to_string(entries)?],
    )?;
    Ok(())
}
