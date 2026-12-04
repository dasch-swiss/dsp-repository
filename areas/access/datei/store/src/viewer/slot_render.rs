//! Page-setup slot renderer.
//!
//! The slot renderer produces the per-cell HTML for one page-setup
//! grid item that is bound to a slot. It is an IR-level module: it
//! reads `nodes`, `attributes`, `ref_edges`, `route_map`, and the
//! page-setup tables, and returns pieces the render_chunk pipeline
//! then feeds into `dom_generator_ir::render_events_to_html_dedup`.
//!
//! Two responsibilities:
//!
//! 1. **[`resolve_slot_root`]** — pick the source node that acts as the cell's picker root, given a
//!    slot's `picker_element` + `picker_attributes_json`. Chunk-bounded by default; view-scope when
//!    `ignore_chunk_boundaries`. First match in document order wins.
//!
//! 2. **[`apply_ref_filters`]** — apply the two `keep_only_*` ref flags to narrow the resolved
//!    subtree to nodes on the path to (and under) any referenced node. Returns `None` when no
//!    filter is set — meaning "render the whole subtree unchanged".
//!
//! Read-only: no side effects, no writes. The module is a pure
//! query helper on top of `IrDb`. Each render call is a fresh set
//! of lookups — not cached across requests.

use std::collections::{HashMap, HashSet};

use rusqlite::{params, Connection};

use crate::ir::error::IrError;
use crate::ir::query::{
    fetch_attributes_bulk, fetch_node, fetch_source_file_id, list_ref_edges_incoming_to_chunk,
    list_ref_edges_outgoing_from_chunk, lookup_chunk_bounds,
};
use crate::ir::types::{NodeId, PageSetupSlot, SlotPickerAttribute, SlotPickerAttributeOp, ViewId};

/// Resolve a slot's picker root against the source tree.
///
/// Returns `Ok(Some(node_id))` for the FIRST node (in doc_order)
/// whose element name matches `slot.picker_element` AND whose
/// attributes satisfy every filter in `slot.picker_attributes_json`.
/// Returns `Ok(None)` when no candidate matches or when the slot's
/// attribute filters are malformed (bounded subset only — see
/// [`SlotPickerAttribute`]). Callers treat `None` as "empty cell".
///
/// Scope:
/// - `ignore_chunk_boundaries = false` (default) at a chunk — search the elements present in the
///   chunk (a leaf in its `[root.doc_order .. doc_order_end]` inclusive range), enclosing ancestors
///   included.
/// - `ignore_chunk_boundaries = true`, or `chunk_root = None` (the one unit of a `file_based` view
///   with no chunking) — search across every source file bound to the view (via `view_files`), in
///   bind order, then document order. First match wins.
///
/// Attribute-filter evaluation reuses the bounded subset already
/// implemented per-attribute in the slot storage layer — no new
/// evaluator. We inline the three-shape check here rather
/// than reaching into `selector_match` because the picker-attribute
/// JSON shape is simpler (attr + op + optional value) than the parsed
/// CSS selector.
pub fn resolve_slot_root(
    conn: &impl crate::Reads,
    slot: &PageSetupSlot,
    view_id: ViewId,
    chunk_root: Option<NodeId>,
) -> Result<Option<NodeId>, IrError> {
    let conn = crate::handle::conn(conn);
    // Deserialise attribute filters once per resolve call.
    let filters = parse_picker_attributes(slot.picker_attributes_json.as_deref())?;
    let element_name = slot.picker_element.to_lowercase();
    let bound = chunk_root.filter(|_| !slot.ignore_chunk_boundaries);
    let candidates = list_candidates(conn, view_id, bound, &element_name)?;
    for cand in candidates {
        if evaluate_attribute_filters(conn, cand, &filters)? {
            return Ok(Some(cand));
        }
    }
    Ok(None)
}

/// Deserialise the slot's `picker_attributes_json` blob into the
/// bounded [`SlotPickerAttribute`] shape. `None` / empty JSON array
/// resolves to an empty vec (i.e. no attribute filters — element-name
/// match alone is enough).
fn parse_picker_attributes(json: Option<&str>) -> Result<Vec<SlotPickerAttribute>, IrError> {
    let Some(raw) = json else {
        return Ok(Vec::new());
    };
    if raw.trim().is_empty() {
        return Ok(Vec::new());
    }
    serde_json::from_str::<Vec<SlotPickerAttribute>>(raw).map_err(|e| {
        IrError::InvalidConfig(format!("picker_attributes_json is not a valid attribute-filter list: {e}"))
    })
}

/// The spellings the IR stores for `element_name`, or `None` when the
/// corpus holds none.
///
/// Callers receive a lowercased picker element (`resolve_slot_root`
/// lowercases it) but the IR preserves source casing, so the name is
/// resolved to its stored spellings and compared with `=` — which is
/// what lets `idx_nodes_source_element_name` serve the lookup.
fn stored_spellings(conn: &Connection, element_name: &str) -> Result<Option<Vec<String>>, IrError> {
    let spellings = crate::ir::query::element_name_spellings(conn, &[element_name])?;
    // An empty `IN ()` is not valid SQL, and no spelling means no node.
    Ok((!spellings.is_empty()).then_some(spellings))
}

/// List candidate node ids whose element name equals `element_name`
/// within the requested scope, sorted `(source_file_id, doc_order)`.
///
/// A candidate here is only element-name-matched (and, in chunk scope,
/// present in the chunk) — attribute-filter evaluation happens in the
/// caller so it can short-circuit on the first hit.
fn list_candidates(
    conn: &Connection,
    view_id: ViewId,
    chunk_root: Option<NodeId>,
    element_name: &str,
) -> Result<Vec<NodeId>, IrError> {
    if let Some(chunk_root) = chunk_root {
        // Chunk-bounded scope via route_map. `route_map` row absent
        // ⇒ no candidates (renderer treats as empty cell).
        let Some((_root, doc_end, sf, root_doc_order)) = lookup_chunk_bounds(conn, view_id, chunk_root)? else {
            return Ok(Vec::new());
        };
        // A candidate needs a leaf inside the chunk
        // (`presence::present_in_range_sql`), in one of two positions:
        //   (a) it starts INSIDE the chunk — doc_order in [root_doc_order..doc_end]
        //   (b) it is an ANCESTOR of the chunk root that OVERLAPS the chunk —
        //       doc_order < root_doc_order AND subtree_end >= root_doc_order
        //       (the subtree reaches into the chunk).
        //
        // (b) supports the "picker = outer wrapper, chunk = body"
        // idiom (e.g. picker_element = "TEI" or "body" while respecting
        // chunk boundaries, ignore_chunk_boundaries=false): the picker
        // resolves to a wrapping ancestor; render_grid_cell_body then clamps
        // the render range to the intersection of the picker's subtree
        // and the chunk, so we don't render the whole document under
        // every chunk cell. Overlap (not full span) is enough because a
        // picker may cover only part of the chunk — e.g. <body> for a
        // final chunk whose range extends past </body> into <back>: the
        // <body> slot still renders its share, the <back> content stays
        // out of it.
        //
        // Ordering: ancestors first (doc_order ASC), then in-chunk
        // candidates (doc_order ASC). Ancestors have lower doc_order
        // than the chunk root by definition, so a plain
        // `ORDER BY doc_order ASC` is enough.
        let Some(spellings) = stored_spellings(conn, element_name)? else {
            return Ok(Vec::new());
        };
        let sql = format!(
            "SELECT n.id FROM nodes n \
             WHERE n.source_file_id = ? \
               AND n.element_name IN ({}) \
               AND ( \
                   (n.doc_order BETWEEN ? AND ?) \
                   OR (n.doc_order < ? AND n.subtree_end >= ?) \
               ) \
               AND {present} \
             ORDER BY n.doc_order ASC",
            crate::ir::query::name_placeholders(spellings.len()),
            present = crate::ir::presence::present_in_range_sql("n", "?", "?"),
        );
        let mut held: Vec<Box<dyn rusqlite::ToSql>> = vec![Box::new(sf)];
        for sp in &spellings {
            held.push(Box::new(sp.clone()));
        }
        held.push(Box::new(root_doc_order));
        held.push(Box::new(doc_end));
        held.push(Box::new(root_doc_order));
        held.push(Box::new(root_doc_order));
        held.push(Box::new(root_doc_order));
        held.push(Box::new(doc_end));
        let refs: Vec<&dyn rusqlite::ToSql> = held.iter().map(|b| &**b).collect();
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt
            .query_map(refs.as_slice(), |r| r.get::<_, i64>(0).map(NodeId))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    } else {
        // View-scope: enumerate every TEI-kind source_file bound to
        // the view, then scan each for element-name matches. Result
        // is stable-ordered on (source_file_id, doc_order).
        let Some(spellings) = stored_spellings(conn, element_name)? else {
            return Ok(Vec::new());
        };
        let bindings = crate::ir::view_files::list_bindings(conn, view_id)?;
        // Prepared once and re-executed per binding: a view can bind
        // thousands of files, and re-compiling the statement for each
        // one costs more than the query.
        let sql = format!(
            "SELECT id FROM nodes \
             WHERE source_file_id = ? \
               AND kind = 'element' \
               AND element_name IN ({}) \
             ORDER BY doc_order ASC",
            crate::ir::query::name_placeholders(spellings.len())
        );
        let mut stmt = conn.prepare(&sql)?;
        let mut out = Vec::new();
        for b in bindings {
            if b.kind != crate::ir::view_files::ViewFileKind::Tei {
                continue;
            }
            let mut held: Vec<Box<dyn rusqlite::ToSql>> = vec![Box::new(b.source_file_id.0)];
            for sp in &spellings {
                held.push(Box::new(sp.clone()));
            }
            let refs: Vec<&dyn rusqlite::ToSql> = held.iter().map(|b| &**b).collect();
            let rows = stmt
                .query_map(refs.as_slice(), |r| r.get::<_, i64>(0).map(NodeId))?
                .collect::<Result<Vec<_>, _>>()?;
            out.extend(rows);
        }
        Ok(out)
    }
}

/// Evaluate every filter in `filters` against the attributes of
/// `node_id`. Returns `Ok(true)` iff ALL filters match. Bulk-fetches
/// the node's attributes in one query to avoid the O(filters) round-
/// trips a per-filter lookup would incur.
fn evaluate_attribute_filters(
    conn: &Connection,
    node_id: NodeId,
    filters: &[SlotPickerAttribute],
) -> Result<bool, IrError> {
    if filters.is_empty() {
        return Ok(true);
    }
    let attrs = fetch_attributes_bulk(conn, &[node_id])?;
    let empty = Vec::new();
    let node_attrs = attrs.get(&node_id).unwrap_or(&empty);
    // Build a lowercase-keyed HashMap so the filter loop is
    // O(filters) instead of O(filters × attrs).
    let by_name: HashMap<String, &str> = node_attrs.iter().map(|a| (a.name.to_lowercase(), a.value.as_str())).collect();
    for f in filters {
        let key = f.attr.to_lowercase();
        let present = by_name.get(&key);
        let ok = match f.op {
            SlotPickerAttributeOp::Present => present.is_some(),
            SlotPickerAttributeOp::Absent => present.is_none(),
            SlotPickerAttributeOp::Eq => match (present, f.value.as_deref()) {
                (Some(actual), Some(expected)) => *actual == expected,
                _ => false,
            },
        };
        if !ok {
            return Ok(false);
        }
    }
    Ok(true)
}

/// What [`apply_ref_filters`] keeps.
#[derive(Debug)]
pub struct RefFilter {
    /// The nodes that render.
    pub allowed: HashSet<NodeId>,
    /// The matched nodes whose ancestor walk reaches the resolved root: the
    /// entries of a footnote slot.
    pub matched: HashSet<NodeId>,
}

/// Apply the `keep_only_*` ref flags to narrow the resolved subtree.
///
/// Returns `None` when neither flag is set — signals to the caller
/// "render the whole subtree unchanged" (no walk-and-skip logic
/// needed). Returns `Some(allowed)` when at least one flag is set.
///
/// `allowed` contains:
/// - the resolved root itself,
/// - every intermediate wrapper on the path from `resolved_root` down to any matched node,
/// - every matched node,
/// - every descendant of every matched node.
///
/// Nodes only sitting on paths to unmatched nodes are excluded, so
/// a `<div>` with three `<p>` children two of which are matched
/// picks up the two matched children (and their descendants), plus
/// the `<div>` itself as the enclosing wrapper.
///
/// Empty `Some(set)` means the slot renders empty (the flag is set
/// but no matched nodes fell inside the subtree).
pub fn apply_ref_filters(
    conn: &impl crate::Reads,
    slot: &PageSetupSlot,
    resolved_root: NodeId,
    view_id: ViewId,
    chunk_root: NodeId,
) -> Result<Option<RefFilter>, IrError> {
    let conn = crate::handle::conn(conn);
    if !slot.keep_only_targets_of_chunk_refs && !slot.keep_only_sources_linking_to_chunk {
        return Ok(None);
    }
    // Collect "matched" nodes:
    //  outgoing: TARGETS of the chunk's outgoing edges
    //  incoming: SOURCES of edges terminating in the chunk
    let mut matched: HashSet<NodeId> = HashSet::new();
    if slot.keep_only_targets_of_chunk_refs {
        for (_src, tgt) in list_ref_edges_outgoing_from_chunk(conn, view_id, chunk_root)? {
            matched.insert(tgt);
        }
    }
    if slot.keep_only_sources_linking_to_chunk {
        for (src, _tgt) in list_ref_edges_incoming_to_chunk(conn, view_id, chunk_root)? {
            matched.insert(src);
        }
    }

    // Compute the closed subtree rooted at `resolved_root`
    // (`doc_order` range `[root.doc_order .. root.subtree_end]`) so
    // we can (a) intersect with `matched` and (b) walk paths back
    // up to `resolved_root`.
    let root_node = fetch_node(conn, resolved_root)?;
    let subtree_end = root_node.subtree_end;
    let root_source_file_id = fetch_source_file_id(conn, resolved_root)?;

    // For each matched node inside the subtree, compute its
    // ancestor chain up to (and including) `resolved_root` and add
    // every id along the way, plus every descendant of the matched
    // node itself.
    let mut allowed: HashSet<NodeId> = HashSet::new();
    let mut kept: HashSet<NodeId> = HashSet::new();
    for m in &matched {
        // Fast rejection: must lie in the subtree's doc_order range
        // and same source_file. `fetch_node` gives us the doc_order
        // fields; `fetch_source_file_id` gives us the file bound
        // (RenderNode intentionally omits source_file_id).
        let mn = fetch_node(conn, *m)?;
        let mn_source_file_id = fetch_source_file_id(conn, *m)?;
        if mn_source_file_id != root_source_file_id || mn.doc_order < root_node.doc_order || mn.doc_order > subtree_end
        {
            continue;
        }
        // Include the matched node itself.
        allowed.insert(*m);
        // Ancestor chain: walk parent_id up until we hit
        // `resolved_root` (inclusive). If we walk past it, the
        // matched node was outside the subtree in tree-topology
        // terms (e.g. same source_file overlap under a different
        // ancestor) — treat as "not on any path to resolved_root".
        let mut cur: Option<i64> = mn.id.0.into();
        let mut on_path: Vec<NodeId> = Vec::new();
        while let Some(id) = cur {
            on_path.push(NodeId(id));
            if id == resolved_root.0 {
                // Reached the resolved root — accept the collected
                // path.
                for p in &on_path {
                    allowed.insert(*p);
                }
                kept.insert(*m);
                break;
            }
            cur = conn.query_row("SELECT parent_id FROM nodes WHERE id = ?1", params![id], |r| {
                r.get::<_, Option<i64>>(0)
            })?;
        }
        // Descendants of the matched node — the closed subtree
        // rooted at `m`.
        let mut stmt = conn.prepare(
            "SELECT id FROM nodes \
             WHERE source_file_id = ?1 \
               AND doc_order BETWEEN ?2 AND ?3",
        )?;
        let rows = stmt
            .query_map(params![mn_source_file_id, mn.doc_order, mn.subtree_end], |r| {
                r.get::<_, i64>(0).map(NodeId)
            })?
            .collect::<Result<Vec<_>, _>>()?;
        for d in rows {
            allowed.insert(d);
        }
    }
    // The resolved_root is always allowed when the filter is
    // engaged — otherwise the container wrapper disappears and the
    // grid cell is a bare fragment. Only skip when nothing matched
    // AT ALL (empty allowed set is legitimate: "cell renders empty").
    if !allowed.is_empty() {
        allowed.insert(resolved_root);
    }
    Ok(Some(RefFilter { allowed, matched: kept }))
}
