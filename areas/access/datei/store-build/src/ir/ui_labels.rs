//! The writes of `ir/ui_labels`; its reads are `datei_store`'s.

pub use datei_store::ir::ui_labels::*;
use rusqlite::{params, Connection};

use super::error::IrError;

/// Store the project's labels, replacing the stored ones.
pub fn write(conn: &Connection, labels: &UiLabels) -> Result<(), IrError> {
    conn.execute(
        "INSERT INTO project_meta(key, value) VALUES('ui_labels_json', ?1) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![serde_json::to_string(labels)?],
    )?;
    Ok(())
}
