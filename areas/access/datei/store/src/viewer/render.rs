//! Render iterator: `(root, doc_order_end)` → `RenderEvent`s.
//!
//! Two SQL reads per range (nodes via `fetch_range_nodes`, or
//! `fetch_kept_range_nodes` under a kept set; attributes via
//! `fetch_attributes_bulk`), followed by stack-based emission. No
//! recursion. No XML parsing.
//!
//! # Algorithm
//!
//! 1. Load all nodes with `doc_order ∈ [root.doc_order .. doc_order_end]` in the same
//!    `source_file_id`, sorted ascending; under a kept set, only those outside the skipped
//!    subtrees.
//! 2. Bulk-load every attribute for those nodes.
//! 3. Seed the open-element stack from the reopened chain (outermost first), emitting each chain
//!    element's `Open`.
//! 4. Walk the loaded list, which holds only the nodes present in the range (see
//!    [`crate::ir::presence`]). For each node:
//!    - Pop the open-element stack while the top's `subtree_end < node.doc_order` and emit `Close`
//!      for each pop, preceded by a `Space` where the element's `ws_trailing` prints one and the
//!      unit holds its end tag.
//!    - Emit a `Space` where the node's `ws_before` prints one, except before the first rendered
//!      node.
//!    - If the node is `kind='element'`: emit `Open { name, xml_id, attrs }` and push it onto the
//!      stack.
//!    - If the node is `kind='text'`: emit `Text { node_id, text }` (text nodes have `subtree_end =
//!      doc_order`; nothing to push).
//! 5. After the walk, drain whatever's still on the stack with `Close` events.
//!
//! Every element closes where the source closes it, reopened chain
//! elements included, and the walk continues at the parent level after it.
//!
//! `xml:id` values come from `nodes.xml_id` (potentially suffixed for
//! collisions). They are not duplicated into `attributes`,
//! so the rendered HTML carries `data-xml-id="…"` from the column, not
//! from a stray attribute row.

use std::collections::{HashMap, HashSet};

use rusqlite::Connection;

use crate::config::{InjectAt, LabelPart};
use crate::ir::error::IrError;
use crate::ir::presence::presence_mask;
use crate::ir::query::{
    count_elements_by_name, fetch_attributes_bulk, fetch_kept_range_nodes, fetch_marker_classes_bulk, fetch_node,
    fetch_range_nodes, KeptRangeNodes, RenderNode,
};
use crate::ir::types::{AttrRow, NodeId, NodeKind, RenderEvent};
use crate::ir::view_spec::ValueVariant;
use crate::processing::label_generator::{evaluate_with, EvalContext, RegexCache};
use crate::processing::selector_match::{matches, NodeFacts};

/// The events of one unit and where its own content begins.
pub struct UnitEvents {
    pub events: Vec<RenderEvent>,
    /// Index just after the reopened chain's `Open`s and start labels.
    pub body_start: usize,
    /// Whether any node of the range is present, before `keep` drops any.
    pub present: bool,
}

/// Render the inclusive doc_order range `[root.doc_order ..
/// doc_order_end]` as a flat list of `RenderEvent`s in document
/// order. The list is internally balanced — every `Open` is paired
/// with a matching `Close` within the returned vector.
///
/// This is the [`render_unit_range`] walk with no chain, so on a partial
/// range it emits only the elements present in the range.
///
/// For `PerFile` chunks, callers pass `doc_order_end = root.subtree_end`.
/// For milestone chunks, callers pass the chunk's stored
/// `doc_order_end`.
///
/// Free function over `&Connection` so both the writable handle (`IrDb`) and
/// the read-only handle (`ReadModel`) can drive
/// rendering through the identical code. [`IrDb::render_range`] is a thin
/// `&self` wrapper.
pub fn render_range(conn: &Connection, root: NodeId, doc_order_end: i64) -> Result<Vec<RenderEvent>, IrError> {
    Ok(render_unit_range(conn, &[], root, doc_order_end, &[], &mut RegexCache::new(), None)?.events)
}

/// Render the full subtree rooted at `root`, not bounded by a unit.
/// Equivalent to `render_range(root, root.subtree_end)`;
/// [`render_unit_range`] renders a unit. `ir::query::subtree_events` emits
/// the same events plus a `Space` at each element-only boundary;
/// `tests/whitespace_rules_labels.rs` asserts the two equal over mixed
/// content.
pub fn render_subtree(conn: &Connection, root: NodeId) -> Result<Vec<RenderEvent>, IrError> {
    let n = fetch_node(conn, root)?;
    render_range(conn, root, n.subtree_end)
}

/// Render the source tree reconstructed over `[range_start.doc_order ..
/// range_end]`: the elements of `chain` (outermost first) are open at the
/// range's start, every element closes where the source closes it, and an
/// element is emitted only if a leaf of its subtree lies in the range. A
/// range holding no leaf renders no events.
///
/// `value_variants` is the pre-parsed list from
/// `ViewSpec::value_variants`. Per-node markers are fetched
/// internally via [`fetch_marker_classes_bulk`] for the element ids
/// in the range and the chain — needed to build `NodeFacts` for
/// markers-based selectors. The caller does NOT need to preload them.
///
/// For each `Open` event, this walks `value_variants` and picks
/// the entry with the highest `order_idx` among those whose
/// selector matches the current node's `NodeFacts` (see
/// [`evaluate_best_variant`]). Zero matches → no `LabelInsert`. Chain
/// elements are evaluated with no sibling counter.
///
/// `regex_cache` holds the compiled label patterns; a caller rendering
/// several units passes one cache to all of them.
///
/// When `value_variants.is_empty()`, the marker fetch, the sibling
/// counters and the selector matching are skipped.
///
/// With `keep = Some(set)`, an element of the range outside `set` is skipped
/// with its subtree: only its root's leading `Space` is emitted. Presence and
/// the sibling counters still count the skipped elements. The chain is always
/// rendered, whatever `set` holds.
pub fn render_unit_range(
    conn: &impl crate::Reads,
    chain: &[RenderNode],
    range_start: NodeId,
    range_end: i64,
    value_variants: &[ValueVariant],
    regex_cache: &mut RegexCache,
    keep: Option<&HashSet<NodeId>>,
) -> Result<UnitEvents, IrError> {
    let conn = crate::handle::conn(conn);
    let (nodes, skipped_counts) = match keep {
        None => {
            let nodes = fetch_range_nodes(conn, range_start, range_end)?;
            let present = presence_mask(&nodes);
            let nodes: Vec<RenderNode> = nodes.into_iter().zip(present).filter_map(|(n, p)| p.then_some(n)).collect();
            (nodes, HashMap::new())
        }
        Some(keep) => match fetch_kept_range_nodes(conn, range_start, range_end, keep)? {
            None => (Vec::new(), HashMap::new()),
            Some(kept) => {
                let counts = if value_variants.iter().any(has_counter) {
                    skipped_run_counts(conn, &kept, keep)?
                } else {
                    HashMap::new()
                };
                (kept.nodes, counts)
            }
        },
    };
    if nodes.is_empty() {
        return Ok(UnitEvents { events: Vec::new(), body_start: 0, present: false });
    }

    let element_ids: Vec<NodeId> = chain
        .iter()
        .filter(|n| n.kind == NodeKind::Element)
        .chain(nodes.iter().filter(|n| n.kind == NodeKind::Element && !is_skipped(n, keep)))
        .map(|n| n.id)
        .collect();
    let attrs_by_node = fetch_attributes_bulk(conn, &element_ids)?;
    let markers = if value_variants.is_empty() {
        HashMap::new()
    } else {
        fetch_marker_classes_bulk(conn, &element_ids)?
    };

    Ok(emit_events(
        chain,
        &nodes,
        keep,
        &skipped_counts,
        range_end,
        &attrs_by_node,
        value_variants,
        &markers,
        regex_cache,
    ))
}

fn is_skipped(n: &RenderNode, keep: Option<&HashSet<NodeId>>) -> bool {
    n.kind == NodeKind::Element && keep.is_some_and(|k| !k.contains(&n.id))
}

fn has_counter(v: &ValueVariant) -> bool {
    v.label_generator.parts.iter().any(|p| matches!(p, LabelPart::Counter))
}

/// The elements of each run of skipped subtrees, by lowercase name, keyed
/// by the run's first skipped root. A run is the skipped roots between two
/// kept elements of `kept.nodes`; its elements, roots included, lie in one
/// `doc_order` interval that ends before the kept element after it, so they
/// are all present. A run with no kept element after it is never read and
/// not counted.
fn skipped_run_counts(
    conn: &Connection,
    kept: &KeptRangeNodes,
    keep: &HashSet<NodeId>,
) -> Result<HashMap<NodeId, HashMap<String, u32>>, IrError> {
    let mut firsts: Vec<NodeId> = Vec::new();
    let mut intervals: Vec<(i64, i64)> = Vec::new();
    let mut run: Option<(NodeId, i64, i64)> = None;
    for n in kept.nodes.iter().filter(|n| n.kind == NodeKind::Element) {
        if keep.contains(&n.id) {
            if let Some((first, lo, hi)) = run.take() {
                firsts.push(first);
                intervals.push((lo, hi));
            }
        } else {
            let (first, lo) = run.map_or((n.id, n.doc_order), |(f, lo, _)| (f, lo));
            run = Some((first, lo, n.subtree_end));
        }
    }
    let counts = count_elements_by_name(conn, kept.source_file_id, &intervals)?;
    Ok(firsts
        .into_iter()
        .zip(counts)
        .map(|(first, by_name)| {
            let mut lower: HashMap<String, u32> = HashMap::new();
            for (name, count) in by_name {
                *lower.entry(name.to_lowercase()).or_default() += count;
            }
            (first, lower)
        })
        .collect())
}

/// An element on the open stack. `Close` carries the same `namespace` as its
/// matching `Open` (used by foreign-namespace elements like SVG). `end_label`
/// is `Some` when a matching value-variant chose `InjectAt::End`; it is
/// emitted immediately before the element's `Close`.
struct OpenElement {
    name: String,
    namespace: Option<String>,
    subtree_end: i64,
    end_label: Option<String>,
    /// Whether the gap before the end tag prints a space.
    trailing_space: bool,
}

impl OpenElement {
    /// Emit the space before the end tag (if any), the end label (if any)
    /// and the `Close`.
    fn close(self, out: &mut Vec<RenderEvent>) {
        if self.trailing_space {
            out.push(RenderEvent::Space);
        }
        if let Some(text) = self.end_label {
            out.push(RenderEvent::LabelInsert { text });
        }
        out.push(RenderEvent::Close { name: self.name, namespace: self.namespace });
    }
}

/// Emit the `Open` of element `n` (and its start label) and push it on the
/// stack. `counter` is the element's sibling ordinal, `None` for a chain
/// element. The gap before its end tag is the unit's only where the unit,
/// ending at `range_end`, holds that end tag.
#[allow(clippy::too_many_arguments)]
fn open_element(
    n: &RenderNode,
    counter: Option<u32>,
    range_end: i64,
    attrs_by_node: &HashMap<NodeId, Vec<AttrRow>>,
    value_variants: &[ValueVariant],
    markers: &HashMap<NodeId, Vec<String>>,
    regex_cache: &mut RegexCache,
    out: &mut Vec<RenderEvent>,
    stack: &mut Vec<OpenElement>,
) {
    // Element rows always carry a name; the fallback never fires.
    let name = n.element_name.clone().unwrap_or_else(|| "_unknown".to_string());
    let attrs: Vec<(String, String)> = attrs_by_node
        .get(&n.id)
        .map(|v| v.iter().map(|a| (a.name.clone(), a.value.clone())).collect())
        .unwrap_or_default();
    let namespace = n.namespace.clone();

    // Value-variant matching. Pick the highest-`order_idx` variant whose
    // selector matches this node; emit a single `LabelInsert` for its
    // label, either right after the `Open` (`InjectAt::Start`) or deferred
    // to just before the `Close` (`InjectAt::End`).
    let mut end_label: Option<String> = None;
    let mut start_label: Option<String> = None;
    if !value_variants.is_empty() {
        // Element name and attribute keys are lowercased: the selector
        // matcher works on lowercased names, per
        // `crate::processing::selector_match`.
        let facts = NodeFacts::from_open(&name, &attrs, markers.get(&n.id));
        if let Some((text, inject_at)) = evaluate_best_variant(&facts, value_variants, counter, regex_cache) {
            match inject_at {
                InjectAt::Start => start_label = Some(text),
                InjectAt::End => end_label = Some(text),
            }
        }
    }

    out.push(RenderEvent::Open {
        node_id: n.id,
        name: name.clone(),
        namespace: namespace.clone(),
        xml_id: n.xml_id.clone(),
        durable_id: n.durable_id.clone(),
        datei_attrs: vec![],
        attrs,
    });
    if let Some(text) = start_label {
        out.push(RenderEvent::LabelInsert { text });
    }

    stack.push(OpenElement {
        name,
        namespace,
        subtree_end: n.subtree_end,
        end_label,
        trailing_space: n.subtree_end <= range_end && n.ws_trailing.prints_space(),
    });
}

/// Walk `nodes` (sorted by `doc_order`) once and emit `RenderEvent`s,
/// inserting a [`RenderEvent::LabelInsert`] for each `Open` whose node
/// matches a value-variant selector (none when `value_variants` is empty).
/// The walk starts with `chain` open; `nodes` are the range's present nodes
/// outside skipped subtrees (presence is applied before the walk), and `skipped_counts` the
/// elements of the runs of skipped subtrees by lowercase name, keyed by each run's first root.
/// `range_end` is the `doc_order` the unit ends at.
///
/// Invariant: when this returns, every `Open` it pushed has a matching
/// `Close`.
#[allow(clippy::too_many_arguments)]
fn emit_events(
    chain: &[RenderNode],
    nodes: &[RenderNode],
    keep: Option<&HashSet<NodeId>>,
    skipped_counts: &HashMap<NodeId, HashMap<String, u32>>,
    range_end: i64,
    attrs_by_node: &HashMap<NodeId, Vec<AttrRow>>,
    value_variants: &[ValueVariant],
    markers: &HashMap<NodeId, Vec<String>>,
    regex_cache: &mut RegexCache,
) -> UnitEvents {
    let mut out = Vec::with_capacity((chain.len() + nodes.len()) * 2);
    let mut stack: Vec<OpenElement> = Vec::new();

    for c in chain {
        open_element(
            c,
            None,
            range_end,
            attrs_by_node,
            value_variants,
            markers,
            regex_cache,
            &mut out,
            &mut stack,
        );
    }
    let body_start = out.len();

    // Sibling ordinals of the range's present elements so far, keyed by
    // lowercased element name.
    let mut counters: HashMap<String, u32> = HashMap::new();

    let mut first = true;
    for n in nodes {
        let skipped = is_skipped(n, keep);
        // A skipped run's elements advance the sibling ordinals at its first
        // root.
        if let Some(counts) = skipped_counts.get(&n.id) {
            for (name, count) in counts {
                *counters.entry(name.clone()).or_default() += count;
            }
        }
        while stack.last().is_some_and(|top| top.subtree_end < n.doc_order) {
            stack.pop().unwrap().close(&mut out);
        }
        // The first rendered node's gap lies before the unit.
        if !std::mem::take(&mut first) && n.ws_before.prints_space() {
            out.push(RenderEvent::Space);
        }
        // A skipped root is never opened, so it is never closed either.
        if skipped {
            continue;
        }

        match n.kind {
            NodeKind::Element => {
                // Bump BEFORE evaluating so the first element sees 1.
                let counter = if value_variants.is_empty() {
                    None
                } else {
                    Some(bump_counter(&mut counters, n))
                };
                open_element(
                    n,
                    counter,
                    range_end,
                    attrs_by_node,
                    value_variants,
                    markers,
                    regex_cache,
                    &mut out,
                    &mut stack,
                );
            }
            NodeKind::Text => {
                if let Some(v) = &n.text_value {
                    out.push(RenderEvent::Text { node_id: n.id, text: v.clone() });
                }
            }
        }
    }

    while let Some(open) = stack.pop() {
        open.close(&mut out);
    }

    UnitEvents { events: out, body_start, present: true }
}

/// The sibling ordinal of element `n` among the elements of its name so far;
/// the lowercase key matches `NodeFacts::element_name`.
fn bump_counter(counters: &mut HashMap<String, u32>, n: &RenderNode) -> u32 {
    let name = n.element_name.as_deref().unwrap_or("_unknown");
    *counters.entry(name.to_lowercase()).and_modify(|c| *c += 1).or_insert(1)
}

/// Tiebreak: pick the variant with the highest `order_idx` among
/// those matching `facts`, evaluate its label generator, and return
/// the produced string plus the variant's [`InjectAt`] position.
/// Returns `None` if no variants match. Ties on `order_idx` (which the
/// schema does not enforce away) resolve to the last-encountered entry — a
/// harmless deterministic choice because the writer path bumps `order_idx`
/// on every insert.
///
/// Label evaluation uses `EvalContext::from_in_scope(attrs)` — value-
/// variant generators do not need descendant occurrences. The pure
/// helper in `crate::processing::label_generator::evaluate_with` does the
/// concatenation and per-part logic.
///
/// Empty produced labels are still returned (as empty strings) —
/// callers may choose to skip an injection whose payload is empty,
/// but the render layer preserves the label verbatim so the DOM
/// stays predictable (`<datei-label class="datei-label"></datei-label>`
/// is still a valid child).
fn evaluate_best_variant(
    facts: &NodeFacts,
    variants: &[ValueVariant],
    counter: Option<u32>,
    regex_cache: &mut RegexCache,
) -> Option<(String, InjectAt)> {
    let mut best: Option<&ValueVariant> = None;
    for v in variants {
        if !matches(&v.selector, facts) {
            continue;
        }
        best = match best {
            None => Some(v),
            Some(cur) if v.order_idx >= cur.order_idx => Some(v),
            other => other,
        };
    }
    let winner = best?;
    let mut ctx = EvalContext::from_in_scope(facts.attributes.clone());
    ctx.counter = counter;
    Some((
        evaluate_with(&winner.label_generator, &ctx, regex_cache),
        winner.label_generator.inject_at,
    ))
}
