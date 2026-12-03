//! The writes of `ir/indexes`; its reads are `datei_store`'s.

pub use datei_store::ir::indexes::*;
use rusqlite::{params, Connection};

use super::error::IrError;

/// Store the project's indexes, replacing the stored ones.
pub fn write(conn: &Connection, indexes: &[Index]) -> Result<(), IrError> {
    conn.execute(
        "INSERT INTO project_meta(key, value) VALUES('indexes_json', ?1) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![serde_json::to_string(indexes)?],
    )?;
    Ok(())
}
