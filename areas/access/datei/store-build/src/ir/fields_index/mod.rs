//! The writes of `ir/fields_index`; its reads are `datei_store`'s.

pub use datei_store::ir::fields_index::*;

pub mod build;

use rusqlite::Connection;

use super::error::IrError;

#[cfg(test)]
mod tests;

/// Empty the tables.
pub fn clear(conn: &Connection) -> Result<(), IrError> {
    conn.execute_batch(
        "DELETE FROM field_values;
         DELETE FROM field_meta;
         DELETE FROM field_inputs;",
    )?;
    Ok(())
}

pub use build::{build, build_with};
