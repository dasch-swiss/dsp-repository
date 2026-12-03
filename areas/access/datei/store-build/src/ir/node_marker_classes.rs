//! The writes of `ir/node_marker_classes`; its reads are `datei_store`'s.

pub use datei_store::ir::node_marker_classes::*;
use rusqlite::Connection;

use super::error::IrError;
use super::types::NodeId;

/// Insert one row per marker class for `node_id`.
///
/// Caller is responsible for ensuring `class_name` strings are already
/// fully formed (e.g. `datei-no-rend` — the `datei-no-` prefix is added by
/// the analyser, not here). Duplicate inserts on the same
/// `(node_id, class_name)` would violate the table's primary key, but
/// because each `(element_node, attr)` is visited at most once during
/// a single load pass, the caller never produces duplicates.
///
/// Runs inside whichever transaction `conn` is currently inside.
pub fn write_markers(conn: &Connection, node_id: NodeId, classes: &[&str]) -> Result<(), IrError> {
    if classes.is_empty() {
        return Ok(());
    }
    let mut stmt = conn.prepare_cached("INSERT INTO node_marker_classes(node_id, class_name) VALUES(?1, ?2)")?;
    for class_name in classes {
        stmt.execute(rusqlite::params![node_id.0, class_name])?;
    }
    Ok(())
}
