//! Per-node CSS marker classes stamped at load time.
//!
//! The `node_marker_classes` side table records the `datei-no-{attr}`
//! classes that the conflict analyser determined must be stamped on a
//! given element node so that bare-rule fallbacks in the generated CSS
//! only fire on nodes that do NOT carry the referenced attribute.
//!
//! # Marker eligibility
//!
//! For each element node the load path:
//!
//! 1. Looks up `conflict_map.attrs_referenced[element_name_lowercased]` — the set of attribute
//!    names that ANY model on this elementSpec references via predicate.
//! 2. For each `attr` in that set: if the source XML element does NOT carry `attr`, the marker
//!    `datei-no-{attr_lowercased}` is stamped on the node.
//!
//! # CASCADE on reload
//!
//! `node_marker_classes` has `node_id INTEGER … REFERENCES nodes(id)
//! ON DELETE CASCADE`. Reload performs `DELETE FROM nodes WHERE
//! source_file_id = ?1` before re-inserting rows; CASCADE wipes the
//! stale markers in lock-step.
//!
//! # Public surface
//!
//! - [`write_markers`] — single-node insert helper. Used by [`crate::ir::load::load_in_conn`]
//!   inside the per-element loop.
//! - [`read_markers_bulk`] — bulk reader for the renderer, mirrors `fetch_attributes_bulk` and
//!   chunks at 900 ids to stay under SQLite's default `SQLITE_MAX_VARIABLE_NUMBER`.
//!
//!   Per-node CSS marker classes stamped at load time.
//!
//! The `node_marker_classes` side table records the `datei-no-{attr}`
//! classes that the conflict analyser determined must be stamped on a
//! given element node so that bare-rule fallbacks in the generated CSS
//! only fire on nodes that do NOT carry the referenced attribute.
//!
//! # Marker eligibility
//!
//! For each element node the load path:
//!
//! 1. Looks up `conflict_map.attrs_referenced[element_name_lowercased]` — the set of attribute
//!    names that ANY model on this elementSpec references via predicate.
//! 2. For each `attr` in that set: if the source XML element does NOT carry `attr`, the marker
//!    `datei-no-{attr_lowercased}` is stamped on the node.
//!
//! # CASCADE on reload
//!
//! `node_marker_classes` has `node_id INTEGER … REFERENCES nodes(id)
//! ON DELETE CASCADE`. Reload performs `DELETE FROM nodes WHERE
//! source_file_id = ?1` before re-inserting rows; CASCADE wipes the
//! stale markers in lock-step.
//!
//! # Public surface
//!
//! - [`write_markers`] — single-node insert helper. Used by [`crate::ir::load::load_in_conn`]
//!   inside the per-element loop.
//! - [`read_markers_bulk`] — bulk reader for the renderer, mirrors `fetch_attributes_bulk` and
//!   chunks at 900 ids to stay under SQLite's default `SQLITE_MAX_VARIABLE_NUMBER`.

use std::collections::HashMap;

use rusqlite::Connection;

use super::error::IrError;
use super::types::NodeId;

/// Bulk-load chunk size. Matches `query::fetch_attributes_bulk` and
/// stays comfortably under SQLite's default `SQLITE_MAX_VARIABLE_NUMBER`
/// (999 in builds before 3.32, 32766 thereafter — 900 is safe for both).
const BULK_CHUNK: usize = 900;

/// Bulk-fetch marker classes for the given node ids.
///
/// Returns a map keyed by `NodeId` containing the (possibly empty)
/// list of marker class names attached to that node. Nodes with no
/// markers are absent from the map (the renderer's existing
/// `AttrsByNode` shape uses the same convention).
///
/// Mirrors `query::fetch_attributes_bulk`: chunks the id list at 900
/// to keep the IN-clause parameter count within SQLite limits.
pub fn read_markers_bulk(conn: &Connection, ids: &[NodeId]) -> Result<HashMap<NodeId, Vec<String>>, IrError> {
    let mut out: HashMap<NodeId, Vec<String>> = HashMap::new();
    if ids.is_empty() {
        return Ok(out);
    }
    for chunk in ids.chunks(BULK_CHUNK) {
        let placeholders = std::iter::repeat_n("?", chunk.len()).collect::<Vec<_>>().join(",");
        let sql = format!(
            "SELECT node_id, class_name FROM node_marker_classes \
             WHERE node_id IN ({placeholders}) \
             ORDER BY node_id, class_name"
        );
        let mut stmt = conn.prepare(&sql)?;
        let params: Vec<&dyn rusqlite::ToSql> = chunk.iter().map(|n| &n.0 as &dyn rusqlite::ToSql).collect();
        let rows = stmt.query_map(params.as_slice(), |row| {
            let id: i64 = row.get(0)?;
            let class: String = row.get(1)?;
            Ok((NodeId(id), class))
        })?;
        for row in rows {
            let (node_id, class) = row?;
            out.entry(node_id).or_default().push(class);
        }
    }
    Ok(out)
}
