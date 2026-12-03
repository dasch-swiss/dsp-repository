//! Layer B materialisation — additive-only writes into
//! `chunk_orders` + `chunk_labels`.
//!
//! Runs on every `route_map` rebuild (view creation, reload,
//! split-rule change, file reorder). Both materialisers write one
//! row per chunk root that lacks one and prune rows whose root is
//! no longer a chunk. **Existing rows are never overwritten by
//! this path** — repopulation (`pipeline::repopulate_layer_b`) is
//! the only code path that wipes and rewrites.
//!
//! Lives in `src/ir/` (rather than `pipeline.rs`) because both
//! functions operate purely on IR tables via `&Connection`. This
//! also makes them reachable from integration tests via the lib
//! crate, which exercise them directly.

use rusqlite::Connection;

use super::chunk_label_persist::{build_eval_context_for_chunk, render_chunk_labels_for_conn, AncestorPass};
use super::error::IrError;
use super::route::list_route_map_for_conn;
use super::types::NodeId;
use super::view_config::resolve_whitespace_rules;
use super::view_spec::ViewSpec;
use super::{chunk_labels, chunk_orders};
use crate::config::{SortKey, Target};
use crate::processing::label_generator::EvalContext;
use crate::processing::sort_key::sort_chunks;

/// Materialise `chunk_labels` for a view — additive-only.
///
/// Writes one row per chunk root that lacks one, using the view's
/// label generator to compute the label; existing rows are left
/// untouched. Rows whose `root_node_id` is no longer a chunk root
/// are pruned.
///
/// This is the "keep Layer B complete" enforcement. It runs on every
/// `rebuild_view_derived` (view creation, reload, split-rule change,
/// file reorder). Repopulation (`pipeline::repopulate_layer_b`) is the
/// ONLY code path that overwrites existing rows.
///
/// Must run AFTER the route map is rebuilt (it reads `route_map`).
pub fn materialise_chunk_labels_in_conn(conn: &Connection, spec: &ViewSpec) -> Result<(), IrError> {
    let pairs = render_chunk_labels_for_conn(conn, spec)?;
    let live_roots: Vec<i64> = pairs.iter().map(|(root, _)| root.0).collect();
    let existing = chunk_labels::read_for_view(conn, spec.view_id)?;
    for (root, label) in &pairs {
        if !existing.contains_key(&root.0) {
            chunk_labels::upsert_label(conn, spec.view_id, *root, label)?;
        }
    }
    chunk_labels::prune_orphans(conn, spec.view_id, &live_roots)?;
    Ok(())
}

/// Materialise `chunk_orders` for a view — additive-only,
/// tail-append.
///
/// For every chunk root that lacks a `chunk_orders` row, computes
/// a fresh `order_index` value starting at `MAX(order_index) + 1`
/// for the view (or `0` if the table is empty). Existing rows are
/// left untouched — user edits from the Chunks tab and preset-
/// driven values from repopulation both persist across reload.
///
/// Preset-authored order for newly-materialised rows: when the
/// view's `chunk_sort_preset` is non-empty, new rows are ordered
/// among themselves via `sort_chunks(preset, new_chunks_only)`
/// before receiving offsets. Empty preset falls back to
/// `chunk_idx` order of the new chunks. Either way, the offsets
/// are relative — nothing about the existing rows changes.
///
/// Rows whose `root_node_id` is no longer a chunk root are pruned.
pub fn materialise_chunk_orders_in_conn(conn: &Connection, spec: &ViewSpec) -> Result<(), IrError> {
    let chunks = list_route_map_for_conn(conn, spec.view_id)?;
    let live_roots: Vec<i64> = chunks.iter().map(|c| c.root_node_id.0).collect();

    chunk_orders::prune_orphans(conn, spec.view_id, &live_roots)?;

    let existing = chunk_orders::read_for_view(conn, spec.view_id)?;
    let new_chunk_positions: Vec<usize> = chunks
        .iter()
        .enumerate()
        .filter_map(|(idx, c)| (!existing.contains_key(&c.root_node_id.0)).then_some(idx))
        .collect();
    if new_chunk_positions.is_empty() {
        return Ok(());
    }

    let preset = &spec.chunk_sort_preset.keys;
    let wanted_names = referenced_element_names_from_preset(preset);
    // Gate the extra text fetch on whether any sort key actually reads
    // element text. Attribute-only presets pay nothing.
    let needs_text = preset.iter().any(|k| matches!(k, SortKey::ElementText { .. }));
    let rules = resolve_whitespace_rules(conn, spec.view_id)?;
    let mut pass = AncestorPass::for_preset(conn, spec.view_id, preset)?;
    let mut new_with_ctx: Vec<(NodeId, EvalContext, i64)> = Vec::with_capacity(new_chunk_positions.len());
    for idx in &new_chunk_positions {
        let chunk = chunks[*idx];
        let ctx = build_eval_context_for_chunk(conn, chunk, &wanted_names, needs_text, &rules, &mut pass)?;
        new_with_ctx.push((chunk.root_node_id, ctx, *idx as i64));
    }
    let ordered_roots = sort_chunks(preset, &new_with_ctx);

    let start = chunk_orders::max_order_index_for_view(conn, spec.view_id)?
        .map(|m| m + 1)
        .unwrap_or(0);
    for (offset, root) in ordered_roots.iter().enumerate() {
        chunk_orders::upsert_order(conn, spec.view_id, *root, start + offset as i64)?;
    }
    Ok(())
}

/// Materialise Layer B for a view using an identity mapping —
/// `order_index := chunk_idx`, `label := "Chunk {chunk_idx+1}"`.
///
/// Bypass path for the empty-preset / empty-label-generator case
/// and the primary test bootstrap after `rebuild_route_map`: it
/// does not need a `ViewSpec` and touches only the two Layer B
/// tables. Additive-only: existing rows are not overwritten; only
/// chunk roots that lack a row get one.
///
/// Production callers that have a `ViewSpec` should prefer
/// [`materialise_chunk_labels_in_conn`] +
/// [`materialise_chunk_orders_in_conn`], which honour the view's
/// preset and label generator. This helper is the "no preset, no
/// generator, just make Layer B complete" path — useful in tests
/// that seed a `route_map` directly without going through the
/// bin-layer pipeline.
pub fn materialise_layer_b_identity(conn: &Connection, view_id: super::types::ViewId) -> Result<(), IrError> {
    let chunks = list_route_map_for_conn(conn, view_id)?;
    let live_roots: Vec<i64> = chunks.iter().map(|c| c.root_node_id.0).collect();

    // Prune orphan rows first (uniform, cheap).
    chunk_orders::prune_orphans(conn, view_id, &live_roots)?;
    chunk_labels::prune_orphans(conn, view_id, &live_roots)?;

    let existing_orders = chunk_orders::read_for_view(conn, view_id)?;
    let existing_labels = chunk_labels::read_for_view(conn, view_id)?;

    let mut next_order = chunk_orders::max_order_index_for_view(conn, view_id)?
        .map(|m| m + 1)
        .unwrap_or(0);

    for (chunk_idx, chunk) in chunks.iter().enumerate() {
        if !existing_orders.contains_key(&chunk.root_node_id.0) {
            chunk_orders::upsert_order(conn, view_id, chunk.root_node_id, next_order)?;
            next_order += 1;
        }
        if !existing_labels.contains_key(&chunk.root_node_id.0) {
            let label = format!("Chunk {}", chunk_idx + 1);
            chunk_labels::upsert_label(conn, view_id, chunk.root_node_id, &label)?;
        }
    }
    Ok(())
}

/// Collect the element names a sort preset references — the set
/// passed to `build_eval_context_for_chunk` so the descendant
/// fetch covers exactly what the sort keys will read.
///
/// `Target::InScope` sort keys don't reference descendants;
/// `Target::ElementByOccurrence` keys contribute their element
/// name to the set. Deduplicated case-insensitively (mirrors the
/// label generator's collection logic).
pub fn referenced_element_names_from_preset(preset: &[SortKey]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for key in preset {
        let target = match key {
            SortKey::AttributeRef { target, .. } | SortKey::ElementText { target, .. } => target,
        };
        match target {
            Target::ElementByOccurrence { name, .. } => {
                if !out.iter().any(|n| n.eq_ignore_ascii_case(name)) {
                    out.push(name.clone());
                }
            }
            Target::InScope | Target::Ancestor { .. } => {}
        }
    }
    out
}
