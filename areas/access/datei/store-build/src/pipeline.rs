//! Processing pipeline for TEI editions.
//!
//! Owns the derived-state and CSS regeneration entry points a view's
//! configuration needs (route map, chunk labels, seeded per-file split
//! rules, four-layer view CSS upserted into `output_assets`), plus
//! `rebuild_project_derived` — the project-wide recompute chained after
//! a configuration document is applied.
//!
//! `rebuild_view_derived` recomputes one view's derived state inside the
//! caller's lifecycle transaction.

use rusqlite::Connection;

use crate::ir::cancel::Cancel;
use crate::ir::route::rebuild_route_map_in_conn;
use crate::ir::{IrError, LifecycleTx, SourceFileId, ViewId, ViewSpec};
use crate::processing::css_writer::compose_styles_css;
use crate::ProcessingModel;

/// CSS outputs from processing (the four asset flavours upserted per view).
pub struct AppliedCss {
    /// Structural default CSS (display, base typography, theming variables)
    pub default_css: String,
    /// DaSCH-branded theme CSS (colors, ornaments, content markers)
    pub dasch_css: String,
    /// Combined CSS extracted from ODD + project CSS files
    pub extracted_css: String,
    /// The Applied CSS (Layer 3) — composed from Edited CSS (Layer 2).
    /// This is the layer a view's stylesheet route serves.
    /// (Stored under the `"processed"` output-asset name.)
    pub applied_css: String,
}

/// Rebuild all view-scoped derived state after a change that affects
/// chunking or labels: the `route_map` (chunk geometry), the
/// `element_section_membership` table, and the persisted `chunk_labels`
/// / `chunk_orders` (Layer B, keyed by root node id).
///
/// This is the single entry point that must replace bare
/// `rebuild_route_map_in_conn` calls at every label-affecting site
/// (split-rule change, preamble-separate change, label-generator edit,
/// file reorder, view creation, reload). Route-build stays pure-ir;
/// this pipeline-layer wrapper adds the label pass, which needs the
/// materialized `ViewSpec` + the `processing` label evaluator — hence
/// it lives here, not in `ir::route`.
pub fn rebuild_view_derived(tx: &mut LifecycleTx<'_>, spec: &ViewSpec) -> Result<(), IrError> {
    rebuild_view_derived_in_conn(tx.conn(), spec)
}

/// Connection-based variant of [`rebuild_view_derived`], for call
/// sites that only hold a `&Connection` (e.g. inside a
/// `LifecycleTx::with_savepoint` closure). The route rebuild and
/// both materialisation passes operate on a bare connection, so
/// this is the shared implementation; the `tx`-taking wrapper
/// above forwards to it.
///
/// Order matters: `route_map` must be rebuilt first (the section-
/// membership rebuild and both materialisers read it), then section
/// membership, then labels, then orders. The two chunk materialisers
/// are **additive-only**: they write rows for chunk roots that lack
/// them and prune rows whose root is no longer a chunk. Existing rows
/// are never overwritten by this path — that is repopulation's job
/// ([`repopulate_layer_b`]). Section membership, by contrast, is a full
/// wipe-and-rewrite per view.
///
/// Slot relocation membership runs **last**: it records chunks by
/// `chunk_orders.order_index`, so it must follow
/// `materialise_chunk_orders_in_conn`. This is the heavy pass
/// (per-node ancestor walks via `apply_ref_filters`); it belongs here —
/// the rare load/reload/restore path — not on the interactive
/// mutators that invalidate it: page-setup saves and any
/// `order_index` rewrite (`repopulate_layer_b`, the Chunks-tab reorder).
/// Those mark the table stale and offer an explicit recompute instead.
pub fn rebuild_view_derived_in_conn(conn: &Connection, spec: &ViewSpec) -> Result<(), IrError> {
    use crate::ir::materialise::{materialise_chunk_labels_in_conn, materialise_chunk_orders_in_conn};

    rebuild_route_map_in_conn(conn, spec.view_id)?;
    crate::ir::query::rebuild_element_section_membership_in_conn(conn, spec.view_id)?;
    materialise_chunk_labels_in_conn(conn, spec)?;
    materialise_chunk_orders_in_conn(conn, spec)?;
    crate::viewer::slot_render::rebuild_slot_relocation_membership_in_conn(conn, spec.view_id)?;
    Ok(())
}

/// Repopulate Layer B from Layer A — the destructive
/// configuration-triggered action. Inside the caller's `LifecycleTx`:
///
///   1. Wipe `chunk_orders` and `chunk_labels` for the view.
///   2. Recompute labels via the current label generator; write one row per chunk root.
///   3. Compute `order_index` via the current sort preset (or `chunk_idx` fallback for empty
///      preset); write one row per chunk root.
///
/// After this returns, Layer B is complete for the view with
/// preset-authored values throughout. Any manual edits from the
/// Chunks tab are gone by design — the caller shows a confirm
/// modal before invoking this.
pub fn repopulate_layer_b(tx: &mut LifecycleTx<'_>, spec: &ViewSpec) -> Result<(), IrError> {
    use crate::ir::materialise::{materialise_chunk_labels_in_conn, materialise_chunk_orders_in_conn};
    use crate::ir::{chunk_labels, chunk_orders};

    let conn = tx.conn();

    // 1. Wipe both tables — the destructive step.
    chunk_orders::wipe_for_view(conn, spec.view_id)?;
    chunk_labels::wipe_for_view(conn, spec.view_id)?;

    // 2. Delegate to the lib materialisers. They are additive-only,
    // so after the wipe every chunk is treated as new and the preset
    // + label generator apply to all of them. Sharing the code path
    // with the additive rebuild flow removes the drift risk that let
    // an `ElementText` sort key silently produce empty values here
    // (needs_text was hardcoded `false` in the previous hand-rolled
    // loop).
    materialise_chunk_labels_in_conn(conn, spec)?;
    materialise_chunk_orders_in_conn(conn, spec)?;

    // Rewriting `chunk_orders.order_index` invalidates
    // `slot_relocation_membership` (its `chunk_index` mirrors
    // `order_index`). Rebuilding it here would drag the heavy
    // `apply_ref_filters` pass onto every repopulate; instead mark it
    // stale so the Page-Setup "Recompute layout" trigger surfaces. The
    // full-derived rebuild path (`rebuild_project_derived`) calls the
    // relocation rebuild right after this, which clears the flag again.
    crate::ir::view_config::set::<bool>(
        tx,
        spec.view_id,
        &crate::ir::view_config::ViewConfigKey::SlotRelocationStale,
        &true,
    )?;

    Ok(())
}

/// Recompute **all** derived state for a project from its loaded +
/// configuration state, without reloading (no TEI re-parse) —
/// intended to be chained after a configuration document has been
/// applied.
///
/// Self-sufficient: every step is delete-then-insert, so it is correct
/// whether or not the derived space was already wiped.
///
/// Order:
///   1. Project-scoped: rebuild `ref_edges` from `attributes` + the pointer config.
///   2. Per view: route map → destructive Layer B rewrite → CSS recompose. Uses the destructive
///      `repopulate_layer_b` (not the additive `rebuild_view_derived`) so chunk labels/order
///      reflect the current config even if stale rows persisted.
///   3. Project-scoped: re-bind the loaded image maps' images (`ir::image_resolve`).
///
/// A per-view `recompose_view_css` failure aborts the whole rebuild
/// (propagated, not swallowed) — applying a configuration is all-or-nothing.
/// This differs deliberately from a project reload, which
/// isolates each view in a savepoint and downgrades a CSS failure to a
/// warning; do not "align" the two.
pub fn rebuild_project_derived(tx: &mut LifecycleTx<'_>) -> Result<(), IrError> {
    rebuild_project_derived_with(tx, Cancel::NEVER)
}

/// [`rebuild_project_derived`], asking `cancel` before each pass of each view and between the
/// units of the long passes.
pub fn rebuild_project_derived_with(tx: &mut LifecycleTx<'_>, cancel: Cancel<'_>) -> Result<(), IrError> {
    use crate::ir::db::list_views_with_names_in_conn;
    use crate::ir::resolve::rebuild_after_pointer_config_change_with;
    use crate::ir::view_spec;

    rebuild_after_pointer_config_change_with(tx.conn(), cancel)?;

    // In-transaction here, unlike the load handlers: the per-view loop
    // below rebuilds every route map in this same transaction, and that
    // is the chunk path which mis-plans on statistics describing a
    // different population — restore swaps in a whole loaded database.
    // The statistics must be current before the loop reads them.
    crate::ir::db::optimize_with(tx.conn(), cancel)?;

    for (view_id, slug) in list_views_with_names_in_conn(tx.conn())? {
        cancel.check()?;
        rebuild_route_map_in_conn(tx.conn(), view_id)?;
        cancel.check()?;
        crate::ir::query::rebuild_element_section_membership_in_conn(tx.conn(), view_id)?;
        cancel.check()?;
        // Re-resolve the view's driving-file cells (if any) against the
        // just-rebuilt `nodes` snapshot — a reload can change which
        // `xml_id`s/ordinals exist, so a driving file loaded before this
        // rebuild must not keep serving a stale resolution. Bumped only
        // on an actual change, matching every other conditional bump in
        // this loop's callees.
        let resolved = crate::ir::driving_file_resolve::resolve(tx.conn(), view_id)?;
        if resolved.changed {
            tx.bump_view_cache_generation(view_id)?;
        }
        cancel.check()?;
        let spec = view_spec::materialize(tx.conn(), view_id)?;
        repopulate_layer_b(tx, &spec)?;
        // After `repopulate_layer_b` has written `chunk_orders` (the
        // relocation rebuild records chunks by `order_index`).
        crate::viewer::slot_render::rebuild_slot_relocation_membership_with(tx.conn(), view_id, cancel)?;
        cancel.check()?;
        recompose_view_css(tx.conn(), &slug, view_id)?;
    }
    cancel.check()?;
    // Bound to `nodes` as they are now, like the driving-file cells.
    crate::ir::image_resolve::resolve_all(tx.conn())?;
    Ok(())
}

/// What [`reapply_chunk_state`] did, for the restore report.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ChunkStateReport {
    /// Chunks whose label and order were written back.
    pub applied: usize,
    /// Entries whose root is no chunk of the view any more.
    pub dropped: usize,
}

/// Write a configuration document's chunk labels and order back onto the
/// chunks rooted at the same nodes. Chained after
/// [`rebuild_project_derived`], so what the operator left wins over what
/// the presets regenerate.
///
/// An entry whose root is no chunk of the view any more is dropped and
/// counted. The view's order is then renumbered densely — chunks the
/// document did not name keep their place relative to the others, by
/// their regenerated order and then their position in the route map —
/// and the relocation table, which mirrors the order, is rebuilt.
pub fn reapply_chunk_state(
    tx: &mut LifecycleTx<'_>,
    doc: &crate::ir::config_doc::ConfigDoc,
) -> Result<ChunkStateReport, IrError> {
    reapply_chunk_state_with(tx, doc, Cancel::NEVER)
}

/// [`reapply_chunk_state`], asking `cancel` before each view and each chunk the relocation table
/// is rebuilt for.
pub fn reapply_chunk_state_with(
    tx: &mut LifecycleTx<'_>,
    doc: &crate::ir::config_doc::ConfigDoc,
    cancel: Cancel<'_>,
) -> Result<ChunkStateReport, IrError> {
    use std::collections::HashMap;

    use rusqlite::OptionalExtension;

    use crate::ir::{chunk_labels, chunk_orders, NodeId};

    let mut report = ChunkStateReport::default();
    for view in &doc.views {
        if view.chunks.is_empty() {
            continue;
        }
        cancel.check()?;
        let Some(view_id) = crate::ir::db::find_view_id_by_name_in_conn(tx.conn(), &view.name)? else {
            continue;
        };
        // Each chunk root, with its position in the route map.
        let position: HashMap<i64, usize> = crate::ir::route::list_route_map_for_conn(tx.conn(), view_id)?
            .into_iter()
            .enumerate()
            .map(|(i, c)| (c.root_node_id.0, i))
            .collect();
        {
            let conn = tx.conn();
            let mut root = conn.prepare_cached(
                "SELECT n.id FROM nodes n JOIN source_files sf ON sf.id = n.source_file_id \
                 WHERE n.durable_id = ?1 AND sf.original_path = ?2",
            )?;
            for chunk in &view.chunks {
                let node: Option<i64> = root
                    .query_row(rusqlite::params![chunk.durable_id, chunk.original_path], |r| r.get(0))
                    .optional()?;
                let Some(node) = node.filter(|id| position.contains_key(id)) else {
                    report.dropped += 1;
                    continue;
                };
                chunk_orders::upsert_order(conn, view_id, NodeId(node), chunk.order_index)?;
                if let Some(label) = &chunk.label {
                    chunk_labels::upsert_label(conn, view_id, NodeId(node), label)?;
                }
                report.applied += 1;
            }

            // Dense again: the document's indices and the regenerated ones
            // can collide or leave gaps.
            let mut order: Vec<(i64, usize, i64)> = chunk_orders::read_for_view(conn, view_id)?
                .into_iter()
                .map(|(node, idx)| (idx, position.get(&node).copied().unwrap_or(usize::MAX), node))
                .collect();
            order.sort();
            for (dense, (_, _, node)) in order.into_iter().enumerate() {
                chunk_orders::upsert_order(conn, view_id, NodeId(node), dense as i64)?;
            }
        }
        crate::viewer::slot_render::rebuild_slot_relocation_membership_with(tx.conn(), view_id, cancel)?;
        tx.bump_view_cache_generation(view_id)?;
    }
    Ok(report)
}

/// Seed per-file split defaults for every TEI file bound to `view_id`
/// that has no per-file split config yet.
///
/// For each such file: if it contains at least one `<pb>` element, its
/// split rule defaults to `mode=per_element, split_element=pb`;
/// otherwise it defaults to `mode=per_file` (one chunk per file).
///
/// **Idempotent.** A file that already carries ANY per-file split key
/// (`SplitConfigMode` / `SplitConfigSplitElement` / `SplitConfigSplitPath`
/// / `SplitConfigSplitElementAttributes`) is left untouched — this is
/// the "seed exactly once, on first bind" guard. Safe to call after
/// every view-files save: files bound previously keep their config,
/// only newly-bound files get seeded.
///
/// The caller is responsible for rebuilding the route map afterwards
/// (this only writes `view_config` rows).
pub fn seed_per_file_split_defaults(tx: &mut LifecycleTx<'_>, view_id: ViewId) -> Result<(), IrError> {
    use crate::ir::db::source_file_has_element_in_conn;
    use crate::ir::view_config::{self, ViewConfigKey};
    use crate::ir::view_files::{list_bindings, ViewFileKind};

    // Snapshot the bindings + the has-pb signal before we take the
    // `&mut tx` needed for `view_config::set`.
    let tei_files: Vec<SourceFileId> = list_bindings(tx.conn(), view_id)?
        .into_iter()
        .filter(|b| b.kind == ViewFileKind::Tei)
        .map(|b| b.source_file_id)
        .collect();

    let mut seeds: Vec<(SourceFileId, bool)> = Vec::new();
    for sf in tei_files {
        // Idempotency guard: skip files that already have any per-file
        // split key. `get::<String>` returns None for an absent key.
        let already_configured =
            view_config::get::<String>(tx.conn(), view_id, &ViewConfigKey::SplitConfigMode { source_file_id: sf })?
                .is_some()
                || view_config::get::<String>(
                    tx.conn(),
                    view_id,
                    &ViewConfigKey::SplitConfigSplitElement { source_file_id: sf },
                )?
                .is_some();
        if already_configured {
            continue;
        }
        let has_pb = source_file_has_element_in_conn(tx.conn(), sf, "pb")?;
        seeds.push((sf, has_pb));
    }

    for (sf, has_pb) in seeds {
        if has_pb {
            view_config::set(
                tx,
                view_id,
                &ViewConfigKey::SplitConfigMode { source_file_id: sf },
                &"per_element".to_string(),
            )?;
            view_config::set(
                tx,
                view_id,
                &ViewConfigKey::SplitConfigSplitElement { source_file_id: sf },
                &"pb".to_string(),
            )?;
        } else {
            view_config::set(
                tx,
                view_id,
                &ViewConfigKey::SplitConfigMode { source_file_id: sf },
                &"per_file".to_string(),
            )?;
        }
    }

    Ok(())
}

/// Upsert the four CSS layers for a view into `output_assets`, using
/// an existing connection (typically the one inside an outer
/// `with_lifecycle_tx`).
///
/// Lifecycle handlers that mutate `view_config` rows must regenerate
/// CSS in the **same** outer transaction so a crash between the config
/// write and the CSS regeneration cannot leave the IR in a
/// half-updated state.
///
/// The processed layer is what a view's stylesheet route serves; the three
/// sublayers (default, dasch, extracted) are kept so a future
/// lifecycle hook can recompose `processed` cheaply when one input
/// changed.
pub fn upsert_view_css_in_conn(
    conn: &rusqlite::Connection,
    view_slug: &str,
    view_rowid: ViewId,
    css: &AppliedCss,
) -> Result<(), crate::ir::IrError> {
    upsert_css_layer(conn, view_slug, view_rowid, "default", &css.default_css)?;
    upsert_css_layer(conn, view_slug, view_rowid, "dasch", &css.dasch_css)?;
    upsert_css_layer(conn, view_slug, view_rowid, "extracted", &css.extracted_css)?;
    upsert_css_layer(conn, view_slug, view_rowid, "processed", &css.applied_css)?;
    Ok(())
}

/// Upsert one named CSS layer of a view into `output_assets`.
fn upsert_css_layer(
    conn: &rusqlite::Connection,
    view_slug: &str,
    view_rowid: ViewId,
    layer: &str,
    css: &str,
) -> Result<(), crate::ir::IrError> {
    use crate::ir::output::{upsert_output_asset_in_conn, view_css_asset_name};
    upsert_output_asset_in_conn(
        conn,
        &view_css_asset_name(view_slug, layer),
        Some(view_rowid.0),
        css.as_bytes(),
        "text/css",
    )
}

/// Rebuild and persist the **served** CSS layers for a view from the IR
/// alone; no ODD/CSS files are read from disk.
///
/// This is the single entry point every ordinary config-save handler calls
/// when anything influencing the served stylesheet changes. Its inputs are
/// the structural and theme generators plus the Layer 2 edited-style rows
/// in the IR. It regenerates the three DB-derived layers: `default`
/// (structural), `dasch` (theme), and `processed` (Layer 3, composed from
/// the Layer 2 rows via [`compose_styles_css`]). It upserts them and leaves
/// the disk-derived `extracted` (Layer 1) reference layer as stored.
///
/// The served output is therefore a pure function of the IR: once a view is
/// configured, the original ODD/CSS files can be absent from disk and
/// recompose, preview, and serve all still succeed. Regenerating
/// `extracted` from disk is reserved for the explicit preset paths
/// ([`seed_edited_css_for_new_view`], [`reseed_edited_css_from_extracted`],
/// and reload), which own the "gather information from the source" step.
///
/// Must be called inside an outer lifecycle transaction (caller passes
/// `tx.conn()`), so the config-row write and CSS regeneration land
/// atomically.
pub fn recompose_view_css(
    conn: &rusqlite::Connection,
    view_slug: &str,
    view_id: ViewId,
) -> Result<(), crate::ir::IrError> {
    use crate::{generate_dasch_theme_css, generate_structural_default_css};

    // The generators and `compose_styles_css` are DB-only, so this whole
    // path touches no source file on disk.
    let default_css = generate_structural_default_css();
    let dasch_css = generate_dasch_theme_css();
    let applied_css = compose_styles_css(conn, view_id, &default_css)?;

    // Only the DB-derived layers; the `extracted` reference row is left
    // as the seed/reseed paths wrote it (never rewritten here).
    upsert_css_layer(conn, view_slug, view_id, "default", &default_css)?;
    upsert_css_layer(conn, view_slug, view_id, "dasch", &dasch_css)?;
    upsert_css_layer(conn, view_slug, view_id, "processed", &applied_css)?;
    Ok(())
}

/// Which of the two outcomes the operator chose for the Layer-2 rules
/// scoped to a slot they are deleting.
///
/// There is no correct default the system can pick. A slot-scoped rule
/// may have been written *about the slot* — in which case it should go
/// with it — or *about the elements inside it*, in which case the
/// operator wants to keep the styling and re-scope it later. Only they
/// know which, so both surfaces ask, and neither guesses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlotCssDisposition {
    /// Strip the slot scope and keep the rule. It becomes a plain
    /// element rule, visible in the Elements tab. This may duplicate or
    /// conflict with an existing rule for that element — an accepted
    /// outcome when the operator asks for it.
    KeepUnscoped,
    /// Delete the rows outright.
    Delete,
}

/// What a slot-CSS reconciliation did, so the caller can report it.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SlotCssOutcome {
    /// Rows whose selector was rewritten (unscoped, or retargeted).
    pub rewritten: usize,
    /// Rows deleted.
    pub deleted: usize,
    /// Rows referencing the slot in a shape the rewriter does not
    /// model. Left exactly as they were, and reported so the operator
    /// can fix them by hand.
    pub refused: usize,
}

impl SlotCssOutcome {
    /// Did this touch or refuse anything? `false` means the slot had no
    /// scoped Layer-2 rules and the caller has nothing to report.
    pub fn is_empty(&self) -> bool {
        self.rewritten == 0 && self.deleted == 0 && self.refused == 0
    }
}

/// Reconcile the Layer-2 rules scoped to a slot that is being deleted,
/// as the operator asked.
///
/// A slot's CSS class is derived from its name and never stored, so
/// deleting the slot without touching its rules leaves them keyed on a
/// name that is now free — and **a later slot taking that name would
/// inherit them**. That is the hazard this closes, and it closes it
/// under either disposition: unscoped rules no longer carry the token,
/// and deleted rules are gone.
///
/// `slot_name` must be captured **before** the slot row is deleted: the
/// row is gone afterwards and the name with it.
///
/// Rows the rewriter refuses are counted in the returned
/// [`SlotCssOutcome`] and left untouched, under both dispositions.
/// Deleting a selector nobody parsed is the one action no operator
/// asked for.
///
/// Runs in the caller's transaction and opens no savepoint, so the slot
/// delete and this reconciliation land together or not at all.
pub fn reconcile_deleted_slot_css(
    tx: &mut LifecycleTx<'_>,
    view_id: ViewId,
    slot_name: &str,
    disposition: SlotCssDisposition,
) -> Result<SlotCssOutcome, IrError> {
    use crate::ir::selector_tokens::rewrite_variant_slot_scope;
    use crate::ir::view_edited_styles;

    let rows = view_edited_styles::rows_scoped_to(tx.conn(), view_id, slot_name)?;
    let mut outcome = SlotCssOutcome { refused: rows.refused.len(), ..Default::default() };

    for row in &rows.rewritable {
        match disposition {
            SlotCssDisposition::KeepUnscoped => {
                // `rows_scoped_to` only reports rows the rewriter
                // parses, so a `None` here would mean the two
                // disagree. Count it as refused rather than dropping
                // the row silently.
                match rewrite_variant_slot_scope(&row.selector, None) {
                    Some(unscoped) => {
                        view_edited_styles::update_selector(tx.conn(), row.id, &unscoped)?;
                        outcome.rewritten += 1;
                    }
                    None => outcome.refused += 1,
                }
            }
            SlotCssDisposition::Delete => {
                view_edited_styles::delete(tx.conn(), row.id)?;
                outcome.deleted += 1;
            }
        }
    }
    Ok(outcome)
}

/// Retarget the Layer-2 rules scoped to a slot that has been renamed,
/// from its old class token to its new one.
///
/// A rename is not a delete: the operator's intent plainly survives it,
/// so the rules follow the slot with no prompt. Without this they would
/// be left on the old token — inert until some later slot took the old
/// name and inherited them.
///
/// `old_name` must be captured before the rename. A no-op when the two
/// names are equal.
///
/// The `(view_id, name)` UNIQUE constraint on slots guarantees
/// `new_name` collides with no other live slot, so this cannot merge
/// two slots' rules.
///
/// Runs in the caller's transaction and opens no savepoint.
pub fn retarget_renamed_slot_css(
    tx: &mut LifecycleTx<'_>,
    view_id: ViewId,
    old_name: &str,
    new_name: &str,
) -> Result<SlotCssOutcome, IrError> {
    use crate::ir::selector_tokens::rewrite_variant_slot_scope;
    use crate::ir::view_edited_styles;

    if old_name == new_name {
        return Ok(SlotCssOutcome::default());
    }

    let rows = view_edited_styles::rows_scoped_to(tx.conn(), view_id, old_name)?;
    let mut outcome = SlotCssOutcome { refused: rows.refused.len(), ..Default::default() };

    for row in &rows.rewritable {
        match rewrite_variant_slot_scope(&row.selector, Some(new_name)) {
            Some(retargeted) => {
                view_edited_styles::update_selector(tx.conn(), row.id, &retargeted)?;
                outcome.rewritten += 1;
            }
            None => outcome.refused += 1,
        }
    }
    Ok(outcome)
}

/// What every writer that changes a slot owes the view afterwards.
///
/// Two writes, in this order:
///
/// 1. **Mark slot-relocation membership stale.** The membership table is a pure function of the
///    view's *slots*, so it goes stale when a slot is created, deleted, or has its flags or picker
///    changed — and only then. The Page Setup tab surfaces a "recompute layout" control while the
///    flag is set. Rebuilding it inline would be too heavy for an interactive save.
/// 2. **Recompose the view's CSS.** A slot's name is projected into `datei-slot-{token}` selectors,
///    so the composed stylesheet is a function of the slot set too.
///
///    Precisely: it is a function of the slot set for the *stamping* of
///    those classes at render time. The Layer-2 rows that **target**
///    them are not — they are operator-authored rows that survive a
///    slot's deletion or rename on their own, and reconciling them is a
///    separate, explicit act. A caller that deletes or renames a slot
///    must therefore also call [`reconcile_deleted_slot_css`] or
///    [`retarget_renamed_slot_css`] — **before** this recompose, so the
///    stylesheet is composed from the reconciled rows — passing the
///    disposition the operator chose. This function does not do it for
///    them: the disposition is not derivable from the slot write.
///
/// Step 1 also bumps the view's cache generation, because
/// `view_config::set` does that itself — which is why this performs two
/// writes rather than three.
///
/// Runs inside the caller's transaction and opens no savepoint, so the
/// slot write and everything it invalidates land together or not at all.
pub fn after_slot_write(
    tx: &mut crate::ir::LifecycleTx<'_>,
    view_slug: &str,
    view_id: ViewId,
) -> Result<(), crate::ir::IrError> {
    crate::ir::view_config::set::<bool>(
        tx,
        view_id,
        &crate::ir::view_config::ViewConfigKey::SlotRelocationStale,
        &true,
    )?;
    recompose_view_css(tx.conn(), view_slug, view_id)
}

/// What a writer that changes the *grid* — which cell holds which slot,
/// or which cells exist — owes the view afterwards.
///
/// The composed stylesheet carries per-cell placement, so it is rebuilt,
/// and the view's cache generation advances so the preview re-renders.
///
/// Relocation membership is deliberately untouched: it is computed from
/// the view's slot set, and moving a slot between cells changes neither
/// which slots exist nor their flags. Use [`after_slot_write`] when the
/// slot set itself changed.
pub fn after_grid_write(
    tx: &mut crate::ir::LifecycleTx<'_>,
    view_slug: &str,
    view_id: ViewId,
) -> Result<(), crate::ir::IrError> {
    recompose_view_css(tx.conn(), view_slug, view_id)?;
    tx.bump_view_cache_generation(view_id)
}

/// Load a driving file into a `file_driven` view, with everything a
/// load owes the view: the stored artefact, the seeded layout rows
/// sized to its axis, the recomposed stylesheet, and an advanced cache
/// generation. The only path that loads a driving file.
pub fn load_driving_file(
    tx: &mut LifecycleTx<'_>,
    view_id: ViewId,
    file_name: &str,
    xml: &str,
) -> Result<crate::ir::driving_file::LoadReport, IrError> {
    let kind = crate::ir::view_config::resolve_display_unit_kind(tx.conn(), view_id)?;
    if kind != crate::ir::view_config::DisplayUnitKind::FileDriven {
        return Err(IrError::InvalidConfig(
            "a driving file applies only to a view whose units it declares".into(),
        ));
    }
    let report = crate::ir::driving_file::load(tx.conn(), view_id, file_name, xml)?;
    // The printer emits no styling, so the layout is seeded here, as
    // editable rows, now that the axis width is known. Idempotent: an
    // operator's edit survives a re-load.
    crate::ir::edited_css_seed::seed_file_driven_layout_rows(tx.conn(), view_id)?;
    // The grid is what the view renders, so a load always invalidates
    // the rendered page — unlike a re-resolve, which bumps only on a
    // real change.
    after_stylesheet_write(tx, view_id)?;
    Ok(report)
}

/// Choose how a `file_driven` view's columns sit, and rebuild what the
/// choice changes: it is one Layer-2 rule
/// ([`crate::ir::edited_css_seed::set_column_flow`]), so the stylesheet
/// is recomposed and the preview's cache generation advances.
pub fn set_column_flow(
    tx: &mut LifecycleTx<'_>,
    view_id: ViewId,
    flow: crate::ir::edited_css_seed::ColumnFlow,
) -> Result<(), IrError> {
    let kind = crate::ir::view_config::resolve_display_unit_kind(tx.conn(), view_id)?;
    if kind != crate::ir::view_config::DisplayUnitKind::FileDriven {
        return Err(IrError::InvalidConfig(
            "a column flow applies only to a view whose columns a driving file declares".into(),
        ));
    }
    crate::ir::edited_css_seed::set_column_flow(tx.conn(), view_id, flow)?;
    after_stylesheet_write(tx, view_id)
}

/// Set the label and CSS of a `file_driven` view's column control.
/// An empty (or whitespace-only, for the label) value deletes the row,
/// returning that part to its built-in default. The CSS is part of the
/// composed stylesheet, so it is recomposed.
pub fn set_column_control(tx: &mut LifecycleTx<'_>, view_id: ViewId, label: &str, css: &str) -> Result<(), IrError> {
    use crate::ir::view_config::{self, ViewConfigKey};
    let kind = view_config::resolve_display_unit_kind(tx.conn(), view_id)?;
    if kind != view_config::DisplayUnitKind::FileDriven {
        return Err(IrError::InvalidConfig(
            "a column control applies only to a view whose columns a driving file declares".into(),
        ));
    }
    // An empty value deletes the row; a whitespace-only label counts as empty.
    let label = if label.trim().is_empty() { "" } else { label };
    view_config::set(tx, view_id, &ViewConfigKey::ViewColumnControlLabel, &label.to_string())?;
    view_config::set(tx, view_id, &ViewConfigKey::ViewColumnControlCss, &css.to_string())?;
    after_stylesheet_write(tx, view_id)
}

/// What a writer of anything the composed stylesheet carries (layout rows,
/// column-control CSS) owes the view afterwards: Layer 3 is recomposed —
/// without it the rows exist and the page does not use them, which looks
/// exactly like not writing them — and the cache generation advances so the
/// preview re-renders.
fn after_stylesheet_write(tx: &mut LifecycleTx<'_>, view_id: ViewId) -> Result<(), IrError> {
    let slug = crate::ir::db::list_views_with_names_in_conn(tx.conn())?
        .into_iter()
        .find(|(id, _)| *id == view_id)
        .map(|(_, name)| name)
        .ok_or_else(|| IrError::not_found(format!("view {} not found", view_id.0)))?;
    recompose_view_css(tx.conn(), &slug, view_id)?;
    tx.bump_view_cache_generation(view_id)
}

/// View-creation orchestrator entry point.
///
/// Runs the **extract → copy → compose** sequence:
///
/// 1. Extract Layer 1 CSS from the bound ODD chain (and any bound CSS files folded in by
///    class-matching).
/// 2. Copy that CSS verbatim into `view_edited_styles` via
///    [`crate::ir::edited_css_seed::copy_from_css`]. The copy is **unconditional** — it will error
///    if rows already exist for `view_id`, because a fresh view's user copy must be empty.
/// 3. Compose Layer 3 from the freshly-populated user copy and write all four CSS layers to the
///    output-asset store.
///
/// This is the ONLY path that performs the initial copy. Edit-driven
/// recomposes go through [`recompose_view_css`], which never touches
/// the user copy.
///
/// See `areas/access/datei/CONTEXT.md` (*Extracted, Edited and Applied CSS*) for the three layers.
pub fn seed_edited_css_for_new_view(
    conn: &rusqlite::Connection,
    files: &crate::files::ProjectFiles,
    view_slug: &str,
    view_id: ViewId,
) -> Result<(), crate::ir::IrError> {
    // Step 1: extract Layer 1.
    let (default_css, dasch_css, extracted_css, model) = extract_layer_one(conn, files, view_id)?;

    // Step 2: copy extracted CSS into the user's editable copy.
    // This errors loud if rows already exist (see edited_css_seed docs).
    crate::ir::edited_css_seed::copy_from_css(conn, view_id, &extracted_css)?;

    // Step 2b: seed transparent hide rules for elements that are hidden
    // by preset (metadata) or by ODD behaviour="omit".
    crate::ir::edited_css_seed::seed_hidden_element_rows(conn, &model, view_id)?;
    // Step 2c: seed the reference-link rules as editable rows.
    crate::ir::edited_css_seed::seed_reference_link_rows(conn, view_id)?;

    // Step 3: re-compose now that the user copy is populated, then
    // persist all four layers.
    let applied_css = compose_styles_css(conn, view_id, &default_css)?;

    let composed = AppliedCss { default_css, dasch_css, extracted_css, applied_css };
    upsert_view_css_in_conn(conn, view_slug, view_id, &composed)
}

/// Reseed orchestrator entry point — "Discard all styles and reseed".
///
/// Runs the **extract → wipe → copy → compose** sequence:
///
/// 1. Re-extract Layer 1 CSS from the current ODD bindings.
/// 2. Wipe the user's editable copy via [`crate::ir::view_edited_styles::delete_all_for_view`].
/// 3. Re-copy the freshly extracted CSS into the (now empty) user copy via
///    [`crate::ir::edited_css_seed::copy_from_css`].
/// 4. Compose Layer 3 from the new user copy and write all four CSS layers to the output-asset
///    store.
///
/// This is the only path that destroys user edits. The user must opt
/// in explicitly from the Elements tab.
///
/// See `areas/access/datei/CONTEXT.md` (*Extracted, Edited and Applied CSS*) for the three layers.
pub fn reseed_edited_css_from_extracted(
    conn: &rusqlite::Connection,
    files: &crate::files::ProjectFiles,
    view_slug: &str,
    view_id: ViewId,
) -> Result<(), crate::ir::IrError> {
    // Every read of the project's files happens here, before the wipe:
    // an input the port cannot serve fails here, and the user copy
    // stays as it is.
    let (default_css, dasch_css, extracted_css, model) = extract_layer_one(conn, files, view_id)?;

    // Wipe before re-copying. `copy_from_css` would otherwise loud-fail
    // because rows exist.
    crate::ir::view_edited_styles::delete_all_for_view(conn, view_id)?;
    crate::ir::edited_css_seed::copy_from_css(conn, view_id, &extracted_css)?;

    // Seed transparent hide rules for elements hidden by preset (metadata)
    // or by ODD behaviour="omit", so the preset survives a reseed, and
    // the reference-link rules, which the wipe removed.
    crate::ir::edited_css_seed::seed_hidden_element_rows(conn, &model, view_id)?;
    crate::ir::edited_css_seed::seed_reference_link_rows(conn, view_id)?;

    let applied_css = compose_styles_css(conn, view_id, &default_css)?;

    let composed = AppliedCss { default_css, dasch_css, extracted_css, applied_css };
    upsert_view_css_in_conn(conn, view_slug, view_id, &composed)
}

/// Shared extract helper of the two seeding entry points. Returns
/// `(default_css, dasch_css, extracted_css, model)`: `model` is the
/// merged processing model of the view's ODDs, resolved once per seed.
///
/// This function is the **only** place where Layer 1 (extracted) is
/// generated. It NEVER writes to `view_edited_styles`.
fn extract_layer_one(
    conn: &rusqlite::Connection,
    files: &crate::files::ProjectFiles,
    view_id: ViewId,
) -> Result<(String, String, String, ProcessingModel), crate::ir::IrError> {
    use crate::css_writer::generate_css_with_definitions;
    use crate::ir::view_spec;
    use crate::{
        build_class_to_element_map, collect_odd_classes, extract_matching_classes_with_map, generate_dasch_theme_css,
        generate_structural_default_css, load_odd_models, merge_models,
    };

    let spec = view_spec::materialize(conn, view_id)?;

    // Every bound ODD, merged into a single ProcessingModel. A file the
    // port cannot serve fails the whole extraction, so a reseed never
    // wipes the user copy over a missing input.
    let models = load_odd_models(files, spec.odd_files.iter().map(|odd| &odd.original_path))?;
    let model = if models.is_empty() {
        ProcessingModel::new("empty".to_string())
    } else {
        merge_models(models)
    };

    let default_css = generate_structural_default_css();
    let dasch_css = generate_dasch_theme_css();
    // ODD-to-CSS priority-preserving translation:
    // build the per-model `ConflictMap` once per recompose. The map is
    // pure data derived from the merged ProcessingModel, no DB / FS.
    let conflict_map = crate::odd::conflict::classify_models(&model);
    let mut extracted_css = generate_css_with_definitions(&model, &conflict_map);

    // Fold project-level CSS files into `extracted` by class-matching
    // against the ODD-derived class set.
    let odd_classes = collect_odd_classes(&model);
    let class_to_element = build_class_to_element_map(&model);
    for css_file in &spec.css_files {
        let content = files.read_text(&css_file.original_path)?;
        let extracted = extract_matching_classes_with_map(&content, &odd_classes, &class_to_element);
        if !extracted.is_empty() {
            extracted_css.push_str(&format!("\n\n/* Extracted from {} */\n{}", css_file.original_path, extracted));
        }
    }

    Ok((default_css, dasch_css, extracted_css, model))
}
