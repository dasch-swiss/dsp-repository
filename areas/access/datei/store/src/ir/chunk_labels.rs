//! Persisted per-chunk labels — Layer B (flagless).
//!
//! Chunk labels are persisted in the `chunk_labels` table, so a render
//! reads a stored string rather than re-evaluating
//! [`crate::ir::chunk_label_persist::render_chunk_labels_for_view`] per
//! request.
//!
//! # Keyed by identity, not position
//!
//! Rows are keyed by `(view_id, root_node_id)` — the chunk's STABLE
//! identity — NOT by the positional `chunk_idx`. A chunk's root node
//! is the `<pb>` that starts a milestone chunk, the file-root for a
//! per_file/preamble chunk, or the matched element for a structural
//! chunk. Because the key is identity, a label survives reordering
//! and re-chunking.
//!
//! # No provenance flag
//!
//! A `chunk_labels` row carries no provenance: it is just the current
//! label for its chunk, and any code path that wants to change it
//! calls [`upsert_label`]. Repopulation from the label generator wipes
//! every row for the view via [`wipe_for_view`] and rewrites from
//! scratch — see `pipeline::repopulate_layer_b`.
//!
//! # CASCADE
//!
//! Both FKs are `ON DELETE CASCADE`. Dropping a view, or reloading
//! a source file (which deletes+reinserts its `nodes`), clears the
//! affected label rows in lock-step. A reload therefore drops
//! labels for that file — accepted, as reload is a rebuild event
//! (materialisation then rewrites them from the current generator).

use std::collections::HashMap;

use rusqlite::{Connection, OptionalExtension};

use super::error::IrError;
use super::types::{NodeId, ViewId};

/// Read every stored label for a view, keyed by `root_node_id`.
///
/// The render path maps each chunk's `root_node_id` through this to
/// its label. Per Layer B completeness (see
/// `docs/architecture/chunks-two-layer.md`), materialisation
/// guarantees a row per chunk root; the fallback path in
/// `chunk_label_persist::fallback` is a defensive safeguard for
/// programming error, not part of the normal read path.
pub fn read_for_view(conn: &Connection, view_id: ViewId) -> Result<HashMap<i64, String>, IrError> {
    let mut stmt = conn.prepare_cached("SELECT root_node_id, label FROM chunk_labels WHERE view_id = ?1")?;
    let rows = stmt
        .query_map(rusqlite::params![view_id.0], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
        })?
        .collect::<Result<HashMap<i64, String>, _>>()?;
    Ok(rows)
}

/// The stored label of the chunk rooted at `root_node_id`; `None` without
/// one.
pub fn stored_label(
    conn: &impl crate::Reads,
    view_id: ViewId,
    root_node_id: NodeId,
) -> Result<Option<String>, IrError> {
    let conn = crate::handle::conn(conn);
    let mut stmt = conn.prepare_cached("SELECT label FROM chunk_labels WHERE view_id = ?1 AND root_node_id = ?2")?;
    Ok(stmt
        .query_row(rusqlite::params![view_id.0, root_node_id.0], |r| r.get(0))
        .optional()?)
}

/// The stored label of each chunk of a view, in display order; `None` for a
/// chunk without one. A view without chunks has none.
pub fn stored_labels_by_position(conn: &impl crate::Reads, view_id: ViewId) -> Result<Vec<Option<String>>, IrError> {
    let conn = crate::handle::conn(conn);
    let chunks = crate::ir::route::list_route_map_ordered(conn, view_id)?;
    let stored = read_for_view(conn, view_id)?;
    Ok(chunks.iter().map(|chunk| stored.get(&chunk.root_node_id.0).cloned()).collect())
}

/// The labels of a chunked view's units in display order; a unit without a
/// stored label is `Chunk {n}`.
pub fn ordered_labels(conn: &Connection, view_id: ViewId) -> Result<Vec<String>, IrError> {
    Ok(stored_labels_by_position(conn, view_id)?
        .into_iter()
        .enumerate()
        .map(|(i, label)| label.unwrap_or_else(|| format!("Chunk {}", i + 1)))
        .collect())
}
