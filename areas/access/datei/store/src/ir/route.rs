//! Routing: `route_map` rebuild keyed by `(view_id, chunk_idx)`.
//!
//! `route_map` holds the units of a `file_based` view — its chunks. The
//! rebuild resolves the effective `SplitRule` per source file via
//! [`view_config::resolve_granularity`] (per-file overrides shadow the
//! view-level keys field-by-field) and concatenates the per-source
//! chunks in `view_files.sort_index` order. `chunk_idx` is dense and
//! monotonically increasing across the entire view.//!
//! A row's `root_node_id` is a hard reference to `nodes(id)`, so a file
//! whose nodes are being replaced has the rows rooted in them dropped
//! first (see [`crate::ir::load`]) — in every view that binds the
//! file. A rebuild re-derives them.
//!
//! A unit that spans files — the one unit of a view with no chunking, or
//! a driven window — is no row here, so the rebuild leaves this table
//! empty for those views. `/view/{slug}/chunk/{n}` therefore takes `n`
//! as a position in the view's display order, not as a `chunk_idx`: the
//! render entry resolves it against whichever unit model the view has.
//!
//! Three split rules:
//!
//! - `PerFile` — exactly one chunk per bound source file. `root` is the file root (`parent_id IS
//!   NULL AND kind='element'`); `doc_order_end` is the root's `subtree_end`.
//! - `PerElementMilestone { element_name }` and `PerElementStructural { path }` both tile the file
//!   through `tile_from_boundaries`: the matched elements' opening positions are boundaries, each
//!   chunk runs from one boundary to just before the next, and the last chunk runs to the file
//!   root's `subtree_end`. Milestones match by name; structural boundaries match the last segment
//!   of a containment `path` whose ancestor chain matches the preceding segments — so the path pins
//!   one tier without an absolute depth. Content before the first boundary merges into the first
//!   chunk by default (or forms its own chunk when `granularity.preamble_as_separate_chunk` is
//!   set). A file with no matching boundaries contributes a single full-file chunk.
//!
//! Routing rebuilds `route_map` only — `nodes`,
//! `attributes`, `prefix_defs`, `ref_edges` are never touched.

use rusqlite::{params, Connection};

use super::db::IrDb;
use super::error::IrError;
use super::types::{RouteChunk, SlotPickerAttribute, SourceFileId, SplitRule, ViewId};
use super::view_config;
use crate::config::{GranularityConfig, GranularityMode};

/// Convert a resolved [`GranularityConfig`] into the IR's [`SplitRule`].
///
/// `PerFile` → `SplitRule::PerFile`.
/// `PerElement` with a multi-segment `split_path` → `PerElementStructural`
/// (the path pins the containment tier).
/// `PerElement` otherwise (bare `split_element`, or a single-segment
/// path) → `PerElementMilestone`.
/// `PerElement` with no split target → degrade to `PerFile` rather than
/// produce zero chunks.
///
/// Mirrors the bin-private `pipeline::ir_split_rule_from_granularity`,
/// reproduced here because the router lives in the `da_tei`
/// library and cannot reach into the `pipeline` module owned by the
/// binary.
fn split_rule_from_granularity(g: &GranularityConfig) -> SplitRule {
    if g.mode == GranularityMode::PerFile {
        return SplitRule::PerFile;
    }
    // A multi-segment path is a structural split; its containment chain
    // selects one tier.
    if let Some(path) = &g.split_path {
        if path.len() > 1 {
            return SplitRule::PerElementStructural {
                path: path
                    .iter()
                    .map(|s| super::types::SplitPathSegment { name: s.name.clone(), attributes: s.attributes.clone() })
                    .collect(),
            };
        }
    }
    // Bare element (or a single-segment path): milestone-style split at
    // every match. A single-segment path's element/attributes take
    // precedence over `split_element` when present.
    let (name, attributes) = match g.split_path.as_ref().and_then(|p| p.first()) {
        Some(seg) => (Some(seg.name.clone()), seg.attributes.clone()),
        None => (g.split_element.clone(), g.split_element_attributes.clone().unwrap_or_default()),
    };
    match name {
        Some(name) => SplitRule::PerElementMilestone { element_name: name, attributes },
        None => SplitRule::PerFile,
    }
}

impl IrDb {
    // ----- Listings -----------------------------------------------------

    /// All `route_map` chunks for a view, ordered by `chunk_idx`.
    ///
    /// **Scope:** materialisation-adjacent code and tests only.
    /// User-visible ordering paths (render, menu, paginator,
    /// cross-view) must use [`list_route_map_ordered`] instead —
    /// see that method's docs.
    pub fn list_route_map(&self, view_id: ViewId) -> Result<Vec<RouteChunk>, IrError> {
        let mut stmt = self.conn().prepare(
            "SELECT root_node_id, doc_order_end FROM route_map \
             WHERE view_id = ?1 ORDER BY chunk_idx",
        )?;
        let rows = stmt
            .query_map([view_id.0], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows
            .into_iter()
            .map(|(root, end)| RouteChunk { root_node_id: super::types::NodeId(root), doc_order_end: end })
            .collect())
    }

    /// All `route_map` chunks for a view, ordered by
    /// `chunk_orders.order_index` — the user-visible order.
    ///
    /// This is the reader-side entry point for render, menu,
    /// paginator, and cross-view enumeration. Method form
    /// (`&IrDb`) sibling to the bare-conn
    /// [`list_route_map_ordered`] free function, for callers
    /// that hold an `IrDb` handle.
    pub fn list_route_map_ordered(&self, view_id: ViewId) -> Result<Vec<RouteChunk>, IrError> {
        list_route_map_ordered(self.conn(), view_id)
    }

    /// Read persisted chunk labels for a view, keyed by `root_node_id`
    /// . Passthrough to [`super::chunk_labels::read_for_view`] so
    /// the web read path doesn't need direct `conn()` access.
    pub fn read_chunk_labels(&self, view_id: ViewId) -> Result<std::collections::HashMap<i64, String>, IrError> {
        super::chunk_labels::read_for_view(self.conn(), view_id)
    }
}

// ===== `_in_conn` variants ==============================================
//
// The lifecycle hooks (`view_create_api_handler` and friends) run under a
// `LifecycleTx`'s outer `BEGIN IMMEDIATE`. They cannot call the `&mut self`
// methods on `IrDb` because the lifecycle path borrows the connection as a
// `&mut Connection` already. The free-standing `_in_conn` variants below
// accept a `&Connection` and do **not** open their own transaction — the
// outer `BEGIN IMMEDIATE` provides atomicity.

/// List `route_map` chunks for a view in **`chunk_orders.order_index`
/// order** — the user-visible chunk ordering (Layer B).
///
/// This is the reader-side entry point for all user-facing chunk
/// enumeration paths (render, menu, paginator, cross-view). It
/// INNER-JOINs `chunk_orders` and orders by `order_index`. A
/// `debug_assert!` verifies Layer B completeness: the JOIN's row
/// count must equal the total `route_map` row count for the view,
/// or materialisation has left the view in an inconsistent state
/// . In release builds a mismatch silently
/// returns whatever the JOIN returns; downstream renderers will
/// surface the shortage as a visible error rather than misorder.
///
/// This is what resolves a chunk URL (`/view/{slug}/chunk/{n}`): `n` is a
/// position in this list, so the configured display order governs which
/// chunk a URL selects. The render path resolves the position once and
/// passes the chunk's `root_node_id` — its stable identity — downstream,
/// so body, milestone stamping and slot resolution all key off the same
/// chunk. Reordering therefore changes which chunk a given `n` names.
pub fn list_route_map_ordered(conn: &impl crate::Reads, view_id: ViewId) -> Result<Vec<RouteChunk>, IrError> {
    let conn = crate::handle::conn(conn);
    let mut stmt = conn.prepare(
        "SELECT rm.root_node_id, rm.doc_order_end \
         FROM route_map rm \
         INNER JOIN chunk_orders co \
           ON co.view_id = rm.view_id AND co.root_node_id = rm.root_node_id \
         WHERE rm.view_id = ?1 \
         ORDER BY co.order_index",
    )?;
    let rows = stmt
        .query_map([view_id.0], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    let out: Vec<RouteChunk> = rows
        .into_iter()
        .map(|(root, end)| RouteChunk { root_node_id: super::types::NodeId(root), doc_order_end: end })
        .collect();

    // Layer B completeness assertion. Mismatch
    // = materialisation bug.
    #[cfg(debug_assertions)]
    {
        let route_count: i64 =
            conn.query_row("SELECT COUNT(*) FROM route_map WHERE view_id = ?1", [view_id.0], |r| r.get(0))?;
        debug_assert_eq!(
            out.len() as i64,
            route_count,
            "Layer B incomplete for view_id={}: chunk_orders row count ({}) != route_map row count ({})",
            view_id.0,
            out.len(),
            route_count
        );
    }

    Ok(out)
}

/// Bare-`Connection` variant of [`IrDb::list_route_map`], returning
/// `route_map` rows in **`chunk_idx` order** — the stable identity
/// order used for permalink resolution and by materialisation which
/// does its own preset-driven sorting.
///
/// User-visible ordering paths (render, menu, paginator,
/// cross-view) MUST use [`list_route_map_ordered`] instead, which
/// consults `chunk_orders.order_index`. This function is scoped
/// to materialisation and to callers that need `chunk_idx`
/// explicitly.
pub fn list_route_map_for_conn(conn: &Connection, view_id: ViewId) -> Result<Vec<RouteChunk>, IrError> {
    let mut stmt = conn.prepare(
        "SELECT root_node_id, doc_order_end FROM route_map \
         WHERE view_id = ?1 ORDER BY chunk_idx",
    )?;
    let rows = stmt
        .query_map([view_id.0], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows
        .into_iter()
        .map(|(root, end)| RouteChunk { root_node_id: super::types::NodeId(root), doc_order_end: end })
        .collect())
}

/// Compute the ordered chunk list for one view, over `sources` in bind
/// order. A container view gives one chunk per matching node; any other
/// divides each file by its own `SplitRule`, resolved from its
/// `split_config.{source_file_id}.*` keys via
/// [`view_config::resolve_granularity`].
pub fn compute_chunks(
    conn: &Connection,
    view_id: ViewId,
    sources: &[SourceFileId],
) -> Result<Vec<RouteChunk>, IrError> {
    // A container view takes each matching node, in every file, as a
    // chunk of exactly its own subtree. Nothing tiles, so the per-file
    // split rules and the preamble option do not apply.
    if let view_config::Chunking::Container(def) = view_config::resolve_chunking(conn, view_id)? {
        let mut out = Vec::new();
        if let Some(def) = def {
            for &sf in sources {
                for node in super::container::matching_nodes(conn, sf, &def.element, &def.filter)? {
                    out.push(RouteChunk {
                        root_node_id: super::types::NodeId(node.id),
                        doc_order_end: node.subtree_end,
                    });
                }
            }
        }
        return Ok(out);
    }

    // View-wide: whether content before the first boundary element
    // becomes its OWN chunk (true) or is merged into the first chunk
    // (false, the default). Never dropped either way. Read once;
    // applies to all source files in this view.
    let separate_preamble: bool =
        view_config::get(conn, view_id, &view_config::ViewConfigKey::GranularityPreambleAsSeparateChunk)?
            .unwrap_or(false);
    let mut out = Vec::new();
    for &sf in sources {
        let granularity = view_config::resolve_granularity(conn, view_id, sf)?;
        let rule = split_rule_from_granularity(&granularity);
        match &rule {
            SplitRule::PerFile => {
                if let Some((root_id, subtree_end)) = file_root(conn, sf)? {
                    out.push(RouteChunk {
                        root_node_id: super::types::NodeId(root_id),
                        doc_order_end: subtree_end,
                    });
                }
            }
            SplitRule::PerElementMilestone { element_name, attributes } => {
                let Some((root_id, root_doc_order, root_subtree_end)) = file_root_full(conn, sf)? else {
                    continue;
                };
                let boundaries = milestones_in_file(conn, sf, element_name, attributes)?;
                tile_from_boundaries(
                    &mut out,
                    root_id,
                    root_doc_order,
                    root_subtree_end,
                    &boundaries,
                    separate_preamble,
                );
            }
            SplitRule::PerElementStructural { path } => {
                let Some((root_id, root_doc_order, root_subtree_end)) = file_root_full(conn, sf)? else {
                    continue;
                };
                let boundaries = structural_boundaries_by_path(conn, sf, path)?;
                tile_from_boundaries(
                    &mut out,
                    root_id,
                    root_doc_order,
                    root_subtree_end,
                    &boundaries,
                    separate_preamble,
                );
            }
        }
    }
    Ok(out)
}

/// The node a chunk's first page opens at: where a unit label or sort key
/// reads its ancestors from.
///
/// - `container` chunking: the container node, the chunk root.
/// - `split` chunking: the chunk root, a split element. The chunk rooted at a file root — the
///   preamble merged into the first unit — opens at the first boundary of the file's split rule
///   inside its range. A chunk whose range holds no boundary (a preamble chunk of its own, a file
///   split per file or without boundaries) opens at no node: `None`.
/// - `none` chunking: `None`.
///
/// Resolves the boundaries with the functions that tiled the chunks, so
/// the split path, attribute filters and per-file overrides agree.
pub(crate) fn page_start_node(
    conn: &Connection,
    view_id: ViewId,
    chunking: &view_config::Chunking,
    chunk: RouteChunk,
) -> Result<Option<super::types::NodeId>, IrError> {
    use super::types::NodeId;
    match chunking {
        view_config::Chunking::None => return Ok(None),
        view_config::Chunking::Container(_) => return Ok(Some(chunk.root_node_id)),
        view_config::Chunking::Split => {}
    }
    let (sf, parent_id): (i64, Option<i64>) = conn.query_row(
        "SELECT source_file_id, parent_id FROM nodes WHERE id = ?1",
        params![chunk.root_node_id.0],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if parent_id.is_some() {
        return Ok(Some(chunk.root_node_id));
    }
    let sf = SourceFileId(sf);
    let granularity = view_config::resolve_granularity(conn, view_id, sf)?;
    let boundaries = match split_rule_from_granularity(&granularity) {
        SplitRule::PerFile => return Ok(None),
        SplitRule::PerElementMilestone { element_name, attributes } => {
            milestones_in_file(conn, sf, &element_name, &attributes)?
        }
        SplitRule::PerElementStructural { path } => structural_boundaries_by_path(conn, sf, &path)?,
    };
    Ok(boundaries
        .first()
        .filter(|(_, doc_order)| *doc_order <= chunk.doc_order_end)
        .map(|(id, _)| NodeId(*id)))
}

/// Tile a file into chunks at `boundaries` (each `(id, doc_order)` in
/// document order), shared by the milestone and structural split
/// rules. A boundary is a split point at the element's OPENING
/// position; each chunk runs from one boundary to just before the
/// next, and the last boundary's chunk runs to the file root's
/// `subtree_end` — so trailing siblings of the boundaries' container
/// (e.g. `<back>` after `</body>`) ride in the final chunk, and any
/// content between one boundary element's close and the next's open
/// stays with the earlier chunk. Nothing is dropped.
///
/// Content BEFORE the first boundary:
/// - `separate_preamble = false` (default) — merged into the first chunk, which is rooted at the
///   file root and runs to just before the second boundary (or to the file end when there is a
///   single boundary). The pre-boundary content is the start of the first chunk, not a page of its
///   own.
/// - `separate_preamble = true` — its own chunk (file root → just before the first boundary), then
///   one chunk per boundary.
///
/// With no boundaries at all, the whole file is one chunk.
fn tile_from_boundaries(
    out: &mut Vec<RouteChunk>,
    root_id: i64,
    root_doc_order: i64,
    root_subtree_end: i64,
    boundaries: &[(i64, i64)],
    separate_preamble: bool,
) {
    use super::types::NodeId;
    if boundaries.is_empty() {
        out.push(RouteChunk {
            root_node_id: NodeId(root_id),
            doc_order_end: root_subtree_end,
        });
        return;
    }

    // Build the effective tile list — one `(root_id, doc_order)` per
    // chunk-to-emit — then tile it uniformly. Merging the preamble is
    // just "the first tile is rooted at the file root instead of at
    // boundary 0", so it needs no special-cased end computation.
    let has_preamble = boundaries[0].1 > root_doc_order;
    let mut tiles: Vec<(i64, i64)> = Vec::with_capacity(boundaries.len() + 1);
    if has_preamble && separate_preamble {
        // Pre-boundary content is its own chunk, then every boundary.
        tiles.push((root_id, root_doc_order));
        tiles.extend_from_slice(boundaries);
    } else if has_preamble {
        // Merge: the first chunk roots at the file root and absorbs the
        // pre-boundary content. Its extent is bounded by the next
        // boundary, exactly like any other tile — so drop boundary 0's
        // own root but keep its doc_order as the following chunk's start.
        tiles.push((root_id, root_doc_order));
        tiles.extend_from_slice(&boundaries[1..]);
    } else {
        // No pre-boundary content — boundary 0 opens the file's flow.
        tiles.extend_from_slice(boundaries);
    }

    // Each tile runs from its root to just before the next tile's
    // doc_order; the last runs to the file root's subtree_end.
    for win in tiles.windows(2) {
        let (id, _) = win[0];
        let (_, next_order) = win[1];
        out.push(RouteChunk { root_node_id: NodeId(id), doc_order_end: next_order - 1 });
    }
    let (last_id, _) = *tiles.last().expect("boundaries non-empty ⇒ tiles non-empty");
    out.push(RouteChunk {
        root_node_id: NodeId(last_id),
        doc_order_end: root_subtree_end,
    });
}

/// `(root_id, subtree_end)` for the element-kind file root, if any.
fn file_root(conn: &Connection, sf: SourceFileId) -> Result<Option<(i64, i64)>, IrError> {
    let row: Option<(i64, i64)> = conn
        .query_row(
            "SELECT id, subtree_end FROM nodes \
             WHERE source_file_id = ?1 AND parent_id IS NULL AND kind = 'element' \
             LIMIT 1",
            params![sf.0],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .ok();
    Ok(row)
}

/// `(root_id, root.doc_order, root.subtree_end)` for the element-kind
/// file root, if any.
///
/// The interval a whole-file scope is bounded by — used here for a
/// per-file chunk.
pub(crate) fn file_root_full(conn: &Connection, sf: SourceFileId) -> Result<Option<(i64, i64, i64)>, IrError> {
    let row: Option<(i64, i64, i64)> = conn
        .query_row(
            "SELECT id, doc_order, subtree_end FROM nodes \
             WHERE source_file_id = ?1 AND parent_id IS NULL AND kind = 'element' \
             LIMIT 1",
            params![sf.0],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .ok();
    Ok(row)
}

/// Ordered `(id, doc_order)` for every element matching `name` inside
/// `sf`, sorted by document order. When `attributes` is non-empty,
/// only nodes for which ALL predicates hold are returned (same op set
/// and eval semantics as the Page-Setup slot picker).
fn milestones_in_file(
    conn: &Connection,
    sf: SourceFileId,
    name: &str,
    attributes: &[SlotPickerAttribute],
) -> Result<Vec<(i64, i64)>, IrError> {
    let mut stmt = conn.prepare(
        "SELECT id, doc_order FROM nodes \
         WHERE source_file_id = ?1 AND element_name = ?2 \
         ORDER BY doc_order",
    )?;
    let rows = stmt
        .query_map(params![sf.0, name], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    filter_nodes_by_attributes(conn, rows, attributes)
}

/// Boundary elements for `SplitRule::PerElementStructural`: every node
/// matching the **last** segment of `path` whose ancestor chain matches
/// the preceding segments, in document order — the same `(id, doc_order)`
/// boundary shape as [`milestones_in_file`], so both split kinds tile
/// through the same helper.
///
/// The path pins one containment tier: a node qualifies only if, walking
/// up its `parent_id` chain, each preceding segment matches (element name
/// + attribute predicates) in order. Because a single tier's matches are mutually non-nesting
///   siblings-in-flow, the resulting boundary set is exactly what `tile_from_boundaries` requires.
fn structural_boundaries_by_path(
    conn: &Connection,
    sf: SourceFileId,
    path: &[super::types::SplitPathSegment],
) -> Result<Vec<(i64, i64)>, IrError> {
    let Some(leaf) = path.last() else {
        return Ok(Vec::new());
    };
    let ancestors = &path[..path.len() - 1];
    let mut out = Vec::new();
    for node in super::container::matching_nodes(conn, sf, &leaf.name, &leaf.attributes)? {
        if ancestor_chain_matches(conn, node.parent_id, ancestors)? {
            out.push((node.id, node.doc_order));
        }
    }
    Ok(out)
}

/// Walk up from `parent_id`, confirming the node's ancestors match
/// `segments` from the node outward — i.e. the last segment must match
/// the immediate parent, the previous its parent, and so on. Extra
/// ancestors above the topmost segment are allowed (the path is anchored
/// at the split element, not necessarily at the file root).
fn ancestor_chain_matches(
    conn: &Connection,
    mut parent_id: Option<i64>,
    segments: &[super::types::SplitPathSegment],
) -> Result<bool, IrError> {
    for seg in segments.iter().rev() {
        let Some(pid) = parent_id else {
            return Ok(false);
        };
        let row: Option<(String, Option<i64>)> = conn
            .query_row("SELECT element_name, parent_id FROM nodes WHERE id = ?1", params![pid], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Option<i64>>(1)?))
            })
            .ok();
        let Some((name, grandparent)) = row else {
            return Ok(false);
        };
        if name != seg.name || !super::container::node_matches(conn, pid, &seg.attributes)? {
            return Ok(false);
        }
        parent_id = grandparent;
    }
    Ok(true)
}

/// Keep only the `(node_id, other)` rows whose node satisfies EVERY
/// attribute predicate. Empty `attributes` is a no-op passthrough (the
/// common case — split at every element of the given name). Each
/// predicate is evaluated against the node's `attributes` rows:
/// `Eq` → attribute present with the given value; `Present` →
/// attribute present with any value; `Absent` → attribute not present.
fn filter_nodes_by_attributes(
    conn: &Connection,
    rows: Vec<(i64, i64)>,
    attributes: &[SlotPickerAttribute],
) -> Result<Vec<(i64, i64)>, IrError> {
    if attributes.is_empty() {
        return Ok(rows);
    }
    let mut out = Vec::with_capacity(rows.len());
    for (node_id, other) in rows {
        if super::container::node_matches(conn, node_id, attributes)? {
            out.push((node_id, other));
        }
    }
    Ok(out)
}
