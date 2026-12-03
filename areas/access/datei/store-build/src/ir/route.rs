//! The writes of `ir/route`; its reads are `datei_store`'s.

pub use datei_store::ir::route::*;
use rusqlite::{params, Connection};

use super::db::IrDb;
use super::error::IrError;
use super::types::{RouteChunk, SourceFileId, ViewId};
use super::view_files;

/// In-conn variant of [`IrDb::rebuild_route_map`].
///
/// Inlines the DELETE+INSERT without opening an inner transaction —
/// callers (lifecycle hooks) already hold an outer `BEGIN IMMEDIATE`
/// that provides atomicity. Discovers the view's TEI source files
/// from `view_files` and resolves the effective `SplitRule` per source
/// file from `view_config`.
pub fn rebuild_route_map_in_conn(conn: &Connection, view_id: ViewId) -> Result<(), IrError> {
    // Only chunks are units `route_map` can name: a row is a single node
    // in a single file. A `file_based` view with no chunking has one unit
    // spanning every file, and a `file_driven` view's is a declared
    // window spanning its witnesses. Clear it and stop. This is a guard,
    // not a unit producer: those units are the single whole-view unit,
    // or come from `driven_window`.
    if super::view_config::resolve_unit_model(conn, view_id)? != super::view_config::UnitModel::Chunks {
        conn.execute("DELETE FROM route_map WHERE view_id = ?1", params![view_id.0])?;
        return Ok(());
    }

    // 1. Discover TEI sources from view_files (sort_index order).
    let bindings = view_files::list_bindings(conn, view_id)?;
    let tei_sources: Vec<SourceFileId> = bindings
        .iter()
        .filter(|b| b.kind == view_files::ViewFileKind::Tei)
        .map(|b| b.source_file_id)
        .collect();

    // 2. Drop existing chunks for this view.
    conn.execute("DELETE FROM route_map WHERE view_id = ?1", params![view_id.0])?;

    // 3. Compute chunks across all sources (per-source rule resolution).
    let chunks = compute_chunks(conn, view_id, &tei_sources)?;

    // 4. Insert with dense chunk_idx.
    insert_chunks(conn, view_id, &chunks)?;
    Ok(())
}

fn insert_chunks(conn: &Connection, view_id: ViewId, chunks: &[RouteChunk]) -> Result<(), IrError> {
    let mut stmt = conn.prepare_cached(
        "INSERT INTO route_map(view_id, chunk_idx, root_node_id, doc_order_end) \
         VALUES(?1, ?2, ?3, ?4)",
    )?;
    for (i, c) in chunks.iter().enumerate() {
        stmt.execute(params![view_id.0, i as i64, c.root_node_id.0, c.doc_order_end])?;
    }
    Ok(())
}

/// The writes of this module over [`IrDb`].
pub trait IrDbRoute {
    // ----- Rebuild ------------------------------------------------------

    /// Recompute every chunk for `view_id`. The TEI source files are
    /// discovered from `view_files` (kind = TEI, ordered by
    /// `sort_index`); the per-source split rule is resolved from
    /// `view_config`. Wraps `rebuild_route_map_in_conn` in its own
    /// transaction for callers that own an `IrDb`.
    ///
    /// **Note:** This method rebuilds `route_map` only. It does NOT
    /// populate Layer B (`chunk_orders` + `chunk_labels`) — the bin
    /// layer's pipeline chains materialisation after this call. Test
    /// callers that read via [`Self::list_route_map_ordered`] must
    /// follow up with [`Self::materialise_layer_b_identity`] (or a
    /// full materialisation via the pipeline) to satisfy the
    /// completeness assertion.
    fn rebuild_route_map(&mut self, view_id: ViewId) -> Result<(), IrError>;

    /// Populate Layer B for `view_id` with an identity mapping —
    /// `order_index := chunk_idx` and `label := "Chunk {n}"`.
    ///
    /// Additive-only: existing rows are not overwritten;
    /// only chunk roots that lack a row get one. See
    /// [`crate::ir::materialise::materialise_layer_b_identity`] for
    /// full semantics.
    fn materialise_layer_b_identity(&mut self, view_id: ViewId) -> Result<(), IrError>;
}

impl IrDbRoute for IrDb {
    // ----- Rebuild ------------------------------------------------------

    /// Recompute every chunk for `view_id`. The TEI source files are
    /// discovered from `view_files` (kind = TEI, ordered by
    /// `sort_index`); the per-source split rule is resolved from
    /// `view_config`. Wraps `rebuild_route_map_in_conn` in its own
    /// transaction for callers that own an `IrDb`.
    ///
    /// **Note:** This method rebuilds `route_map` only. It does NOT
    /// populate Layer B (`chunk_orders` + `chunk_labels`) — the bin
    /// layer's pipeline chains materialisation after this call. Test
    /// callers that read via [`Self::list_route_map_ordered`] must
    /// follow up with [`Self::materialise_layer_b_identity`] (or a
    /// full materialisation via the pipeline) to satisfy the
    /// completeness assertion.
    fn rebuild_route_map(&mut self, view_id: ViewId) -> Result<(), IrError> {
        let conn = self.conn_mut();
        let tx = conn.transaction()?;
        rebuild_route_map_in_conn(&tx, view_id)?;
        tx.commit()?;
        Ok(())
    }

    /// Populate Layer B for `view_id` with an identity mapping —
    /// `order_index := chunk_idx` and `label := "Chunk {n}"`.
    ///
    /// Additive-only: existing rows are not overwritten;
    /// only chunk roots that lack a row get one. See
    /// [`crate::ir::materialise::materialise_layer_b_identity`] for
    /// full semantics.
    fn materialise_layer_b_identity(&mut self, view_id: ViewId) -> Result<(), IrError> {
        let conn = self.conn_mut();
        let tx = conn.transaction()?;
        super::materialise::materialise_layer_b_identity(&tx, view_id)?;
        tx.commit()?;
        Ok(())
    }
}
