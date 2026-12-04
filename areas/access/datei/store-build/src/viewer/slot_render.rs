//! The writes of `viewer/slot_render`; its reads are `datei_store`'s.

pub use datei_store::viewer::slot_render::*;
use rusqlite::{params, Connection};

use crate::ir::cancel::Cancel;
use crate::ir::error::IrError;
use crate::ir::query::{fetch_node, fetch_source_file_id};
use crate::ir::types::{NodeId, PageSetupSlot, ViewId};

/// Recompute `slot_relocation_membership` for one view.
///
/// A node "relocates" when a page-setup slot renders it in a chunk other
/// than the one(s) [`crate::ir::cross_view::unit_positions_for_nodes`] places
/// it in (the chunks it is present in, for a split view). Two mechanisms, both captured here by
/// running the SAME resolution the renderer runs — so the persisted set
/// cannot drift from what the chunk actually shows:
///
/// - **ref-filtered** (`keep_only_*`): [`apply_ref_filters`] returns `Some(allowed)`; those node
///   ids render in this chunk.
/// - **ignore-boundaries** (`ignore_chunk_boundaries` with no `keep_only_*`): `apply_ref_filters`
///   returns `None`, and the render path draws the picker's whole subtree in every chunk — so that
///   subtree's node ids render in this chunk.
///
/// A plain chunk-bounded slot with neither relocates nothing (its
/// content is placed by `unit_positions_for_nodes`) and is skipped. `chunk_index` is
/// `chunk_orders.order_index` — the same identity the resolvers emit.
///
/// This is heavy (per-matched-node ancestor walks inside
/// `apply_ref_filters`), so it runs only at the rare derived-rebuild
/// sites (load / restore) and behind an explicit "recompute layout"
/// action — never inline on an interactive page-setup save.
pub fn rebuild_slot_relocation_membership_in_conn(conn: &Connection, view_id: ViewId) -> Result<(), IrError> {
    rebuild_slot_relocation_membership_with(conn, view_id, Cancel::NEVER)
}

/// [`rebuild_slot_relocation_membership_in_conn`], asking `cancel` before each chunk.
pub fn rebuild_slot_relocation_membership_with(
    conn: &Connection,
    view_id: ViewId,
    cancel: Cancel<'_>,
) -> Result<(), IrError> {
    conn.execute("DELETE FROM slot_relocation_membership WHERE view_id = ?1", params![view_id.0])?;

    // A rebuild makes the table current, so it also clears the
    // `view.slot_relocation_stale` marker every mutator of
    // `chunk_orders.order_index` or of the page-setup slots sets. Doing
    // it here — not in each caller — keeps the invariant local: whoever
    // rebuilds clears; whoever only invalidates sets. The row is deleted
    // directly (rather than via `view_config::set`) because this seam
    // takes `&Connection`, not a `LifecycleTx`.
    conn.execute(
        "DELETE FROM view_config WHERE view_id = ?1 AND key = 'view.slot_relocation_stale'",
        params![view_id.0],
    )?;

    let slots = crate::ir::page_setup::list_slots(conn, view_id)?;
    // Relocation is a picker-slot concept: the flags describe how a
    // picked subtree escapes its chunk. A Table slot resolves its own
    // scope per render and has no picker, so it never relocates.
    let relocating: Vec<&PageSetupSlot> = slots
        .iter()
        .filter(|s| s.kind == crate::ir::types::SlotKind::Text)
        .filter(|s| {
            s.keep_only_targets_of_chunk_refs || s.keep_only_sources_linking_to_chunk || s.ignore_chunk_boundaries
        })
        .collect();
    if relocating.is_empty() {
        return Ok(());
    }

    let chunks = crate::ir::route::list_route_map_ordered(conn, view_id)?;
    let order_by_root = crate::ir::chunk_orders::read_for_view(conn, view_id)?;

    let mut insert = conn.prepare(
        "INSERT OR IGNORE INTO slot_relocation_membership \
             (view_id, node_id, chunk_index) \
         VALUES (?1, ?2, ?3)",
    )?;

    for chunk in &chunks {
        cancel.check()?;
        let Some(&chunk_index) = order_by_root.get(&chunk.root_node_id.0) else {
            // A route_map chunk with no chunk_orders row is not
            // user-visible; skip rather than invent an index.
            continue;
        };
        for slot in &relocating {
            let Some(picker_root) = resolve_slot_root(conn, slot, view_id, Some(chunk.root_node_id))? else {
                continue;
            };
            let members: Vec<NodeId> = match apply_ref_filters(conn, slot, picker_root, view_id, chunk.root_node_id)? {
                // ref-filtered: the allowed set is exactly what renders.
                Some(filter) => filter.allowed.into_iter().collect(),
                // ignore-boundaries with no ref filter: the whole
                // picker subtree renders in this chunk — every node in
                // its `[doc_order .. subtree_end]` range.
                None if slot.ignore_chunk_boundaries => {
                    let node = fetch_node(conn, picker_root)?;
                    let source_file_id = fetch_source_file_id(conn, picker_root)?;
                    let mut stmt = conn.prepare(
                        "SELECT id FROM nodes \
                             WHERE source_file_id = ?1 AND doc_order BETWEEN ?2 AND ?3",
                    )?;
                    let ids = stmt
                        .query_map(params![source_file_id, node.doc_order, node.subtree_end], |r| {
                            r.get::<_, i64>(0).map(NodeId)
                        })?
                        .collect::<Result<Vec<_>, _>>()?;
                    ids
                }
                // chunk-bounded, no filter: positional, not a relocation.
                None => continue,
            };
            for node in members {
                insert.execute(params![view_id.0, node.0, chunk_index])?;
            }
        }
    }
    Ok(())
}
