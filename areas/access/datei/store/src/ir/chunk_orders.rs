//! Persisted per-chunk order — Layer B (flagless).
//!
//! Sibling of [`crate::ir::chunk_labels`]. This module owns
//! `chunk_orders`, the single runtime source of truth for the
//! user-visible ordering of a `file_based` view's chunks. Render, menu,
//! paginator, and cross-view code paths order by
//! `chunk_orders.order_index`. `route_map.chunk_idx` serves only as a
//! stable identity key for permalinks.
//!
//! # Keyed by identity, not position
//!
//! Rows are keyed by `(view_id, root_node_id)`. `order_index` is a
//! dense permutation of `[0..N-1]` for the view's `N` chunks — the
//! materialisation step (see `pipeline::materialise_chunk_orders_in_conn`)
//! preserves this invariant.
//!
//! # No provenance flag
//!
//! Every row is just a row. The sort preset (`chunk_sort_preset`
//! on the view spec) is a *preset generator* that populates this
//! table on demand via `pipeline::repopulate_layer_b`; an edit to a
//! chunk's order and a bulk import (`unit_transfer::import`) call
//! [`upsert_order`] directly. No writer branches on any provenance
//! concept.
//!
//! # CASCADE
//!
//! Both FKs are `ON DELETE CASCADE`. Dropping a view, or
//! reloading a source file (which deletes+reinserts its
//! `nodes`), clears the affected rows in lock-step.
//! Materialisation then tail-appends fresh rows for the new
//! chunks with `order_index` values starting at
//! `MAX(order_index) + 1` for the view.

use std::collections::HashMap;

use rusqlite::Connection;

use super::error::IrError;
use super::types::ViewId;

/// Read every stored `(root_node_id, order_index)` for a view.
///
/// Callers typically want the composed order — see the
/// `list_route_map_ordered` helper in `src/ir/route.rs`
/// which JOINs `route_map` with `chunk_orders` and returns chunks
/// in `order_index` order in a single query.
pub fn read_for_view(conn: &Connection, view_id: ViewId) -> Result<HashMap<i64, i64>, IrError> {
    let mut stmt = conn.prepare_cached("SELECT root_node_id, order_index FROM chunk_orders WHERE view_id = ?1")?;
    let rows = stmt
        .query_map(rusqlite::params![view_id.0], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?
        .collect::<Result<HashMap<i64, i64>, _>>()?;
    Ok(rows)
}

/// Return the current `MAX(order_index)` for a view, or `None` if
/// the view has no rows yet.
///
/// Used by the materialisation step in `pipeline.rs` to compute
/// the tail-append offset when adding rows for newly-appeared
/// chunk roots (`MAX + 1` is the first new `order_index`; existing
/// rows are untouched).
pub fn max_order_index_for_view(conn: &Connection, view_id: ViewId) -> Result<Option<i64>, IrError> {
    let mut stmt = conn.prepare_cached("SELECT MAX(order_index) FROM chunk_orders WHERE view_id = ?1")?;
    let row: Option<i64> = stmt.query_row(rusqlite::params![view_id.0], |r| r.get(0))?;
    Ok(row)
}
