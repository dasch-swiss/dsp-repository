//! Chunk-label composer — the persist half of the chunks two-layer
//! model.
//!
//! **Layer A → Layer B write path.** This module reads
//! `LabelGenerator` from Layer A (the view spec) and writes
//! computed labels into `chunk_labels`. That write path is driven only
//! by the persist pass (`ir::materialise::materialise_chunk_labels_in_conn`
//! and `pipeline::repopulate_layer_b`); no render, query, menu,
//! paginator, or cross-view code path reaches it, and
//! `datei-store-build`'s `tests/preset_no_read_at_render.rs` enforces that by grepping the
//! render-layer files for the forbidden token `LabelGenerator`.
//!
//! Its label-evaluation pieces are `pub(crate)`.
//!
//! Composes:
//!
//! 1. The view's route map (via `list_route_map_for_conn`) — one chunk per entry.
//! 2. Per-chunk `EvalContext` construction:
//!    - `in_scope` — attributes on the chunk root, from the `attributes` table.
//!    - `descendants` — descendant milestone occurrences whose element name matches the view's
//!      active `SplitRule`. The label pass fetches these for every chunk at once, via
//!      [`query::list_descendant_milestones_for_view`]; the sort pass takes them a chunk at a time
//!      via [`query::list_descendant_milestones_for_chunk`].
//!    - `ancestors` — only when a part targets an ancestor: the chain of element ancestors, nearest
//!      first, of the node the unit's page opens at ([`route::page_start_node`], which says where
//!      each unit opens), restricted to the element names the parts reference. One [`AncestorPass`]
//!      per pass builds each ancestor's context once, however many units it encloses.
//! 3. [`crate::processing::label_generator::evaluate`] — pure evaluator that returns the
//!    concatenated label.
//! 4. Fallback: when `evaluate` returns a zero-byte string, emit `format!("Chunk {}", idx + 1)`.
//!    Whitespace-only strings are kept verbatim; only truly empty output triggers the fallback.
//!
//! # Layer B reads (not here)
//!
//! Runtime label reads go through `IrDb::read_chunk_labels`
//! (in `src/ir/route.rs`), which returns the stored strings
//! directly from `chunk_labels`. No render-time evaluation.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use rusqlite::Connection;

use super::db::IrDb;
use super::error::IrError;
use super::query::{self, MilestoneRef};
use super::route;
use super::text_collapse::Collapsed;
use super::types::{NodeId, ViewId};
use crate::config::{GranularityConfig, GranularityMode, LabelGenerator, SortKey, Target};
use crate::ir::view_config::{self, resolve_whitespace_rules};
use crate::ir::view_spec::ViewSpec;
use crate::processing::label_generator::{evaluate, AncestorContext, AttrView, DescendantAttrs, EvalContext};
use crate::processing::whitespace::{apply_whitespace_rules, events_to_text, WhitespaceRules};

/// Compute the paginator label for a single chunk.
///
/// Pure — no I/O. Callers must have already fetched the chunk root's
/// attributes and any descendant milestone occurrences the label
/// generator might reference.
///
/// Returns the fallback `"Chunk {idx + 1}"` when either:
/// - `label_generator` is `None` (view has no label generator), OR
/// - the evaluator returns a zero-byte string.
///
/// A whitespace-only result (e.g. missing attribute expansion in a
/// `"Page "` prefix) is retained verbatim.
///
/// `chunk_idx` is the zero-based route_map index; the fallback
/// renders it 1-based (`"Chunk 1"`, `"Chunk 2"`, …).
pub fn render_chunk_label(
    label_generator: Option<&LabelGenerator>,
    chunk_idx: usize,
    in_scope: AttrView,
    descendants: HashMap<String, DescendantAttrs>,
) -> String {
    let Some(gen) = label_generator else {
        return fallback(chunk_idx);
    };
    if gen.parts.is_empty() {
        return fallback(chunk_idx);
    }
    let ctx = EvalContext {
        in_scope,
        descendants,
        counter: Some((chunk_idx + 1) as u32),
        ..Default::default()
    };
    let out = evaluate(gen, &ctx);
    if out.is_empty() {
        fallback(chunk_idx)
    } else {
        out
    }
}

/// Text-aware sibling of [`render_chunk_label`] used by the live
/// render path. Identical fallback rules; additionally supplies the
/// in-scope and descendant text so `ElementText` parts resolve.
#[allow(clippy::too_many_arguments)]
fn render_chunk_label_with_text(
    label_generator: Option<&LabelGenerator>,
    chunk_idx: usize,
    in_scope: AttrView,
    in_scope_element_name: Option<String>,
    descendants: HashMap<String, DescendantAttrs>,
    in_scope_text: Option<String>,
    descendant_text: HashMap<String, Vec<String>>,
    ancestors: HashMap<String, Vec<Arc<AncestorContext>>>,
) -> String {
    let Some(gen) = label_generator else {
        return fallback(chunk_idx);
    };
    if gen.parts.is_empty() {
        return fallback(chunk_idx);
    }
    let ctx = EvalContext {
        in_scope,
        in_scope_element_name,
        descendants,
        in_scope_text,
        descendant_text,
        // A chunk label selects milestones by name, never by depth.
        // Empty rather than fabricated: every depth here is unknown,
        // and unknown matches no depth selector at all.
        descendant_depth: HashMap::new(),
        ancestors,
        counter: Some((chunk_idx + 1) as u32),
    };
    let out = evaluate(gen, &ctx);
    if out.is_empty() {
        fallback(chunk_idx)
    } else {
        out
    }
}

fn fallback(chunk_idx: usize) -> String {
    format!("Chunk {}", chunk_idx + 1)
}

/// Compute paginator labels for every chunk in a view.
///
/// Returned `Vec<String>` is dense and aligned with the route_map:
/// `result[i]` is the label for `chunk_idx = i`. Length equals
/// `IrDb::list_route_map(view_id)?.len()`.
///
/// The function is called once per menu render at the three menu
/// sites (preview, embed preview, public menu). It does not
/// cache — recomposition on every request is cheap because the
/// evaluator is O(parts × 1 attribute lookup) per chunk.
///
/// # Split-rule resolution
///
/// The milestone element name(s) the query joins against are
/// resolved per-source-file via [`view_config::resolve_granularity`].
/// A view with mixed per-file overrides (e.g. one file `PerFile`,
/// another `PerElementMilestone { element_name: "pb" }`) contributes
/// milestone element names only from the files that use a
/// milestone-based split. `PerFile` and `PerElementStructural`
/// contribute nothing — the descendant map is empty for those
/// chunks and any `Target::ElementByOccurrence` part expands to
/// empty ().
pub fn render_chunk_labels_for_view(ir: &IrDb, view_spec: &ViewSpec) -> Result<Vec<String>, IrError> {
    Ok(render_chunk_labels_for_conn(ir.conn(), view_spec)?
        .into_iter()
        .map(|(_root, label)| label)
        .collect())
}

/// Connection-based core of [`render_chunk_labels_for_view`], returning
/// each chunk's `(root_node_id, label)` pair in `chunk_idx` order.
///
/// The persist pass ([`crate::pipeline::materialise_chunk_labels_in_conn`]) uses
/// this to key stored labels by stable `root_node_id`; the render path
/// discards the id and keeps only the aligned `Vec<String>` via the
/// wrapper above. Runs on a bare `&Connection` so it can execute inside
/// a lifecycle transaction (reading the tx's just-rebuilt `route_map`).
pub fn render_chunk_labels_for_conn(conn: &Connection, view_spec: &ViewSpec) -> Result<Vec<(NodeId, String)>, IrError> {
    // Persist-side: read `route_map` in chunk_idx order (identity).
    // NOT `list_route_map_ordered` — Layer B might be partially
    // populated at first materialisation (chunk_orders row for a
    // given chunk root doesn't exist yet), and materialisation
    // must materialise labels for every chunk root regardless of
    // its chunk_orders state. Reader ordering (order_index) is a
    // separate concern applied at the reader boundary, not here.
    let chunks = super::route::list_route_map_for_conn(conn, view_spec.view_id)?;
    if chunks.is_empty() {
        return Ok(Vec::new());
    }

    // Resolve the set of element names whose descendants the label
    // generator might reference within a chunk. This is the union of:
    //   1. milestone element names from each file's split rule, and
    //   2. every element name a `Target::ElementByOccurrence` part in the view's label generator
    //      names — so a "specific element" or element-text part can reach a non-milestone element.
    // Case-preserved (the matcher lowercases at query time).
    let mut wanted_names = collect_milestone_element_names(conn, view_spec.view_id, view_spec)?;
    if let Some(gen) = view_spec.label_generator.as_ref() {
        for name in referenced_element_names(gen) {
            if !wanted_names.iter().any(|n| n.eq_ignore_ascii_case(&name)) {
                wanted_names.push(name);
            }
        }
    }

    // Whether any label part reads element text — gates the extra text
    // fetch so attribute-only generators pay nothing.
    let needs_text = view_spec
        .label_generator
        .as_ref()
        .map(generator_uses_element_text)
        .unwrap_or(false);

    let rules = resolve_whitespace_rules(conn, view_spec.view_id)?;

    // Descendant milestones for every chunk in one pass, rather than a
    // bounded range scan per chunk.
    let descendants_by_chunk = query::list_descendant_milestones_for_view(conn, &chunks, &wanted_names)?;

    let mut pass = AncestorPass::for_generator(conn, view_spec.view_id, view_spec.label_generator.as_ref())?;
    let mut out = Vec::with_capacity(chunks.len());
    for (idx, chunk) in chunks.iter().enumerate() {
        let refs = descendants_by_chunk.get(&chunk.root_node_id).cloned().unwrap_or_default();
        let ctx = build_eval_context_from_refs(conn, *chunk, refs, needs_text, &rules, &mut pass)?;
        let label = render_chunk_label_with_text(
            view_spec.label_generator.as_ref(),
            idx,
            ctx.in_scope,
            ctx.in_scope_element_name,
            ctx.descendants,
            ctx.in_scope_text,
            ctx.descendant_text,
            ctx.ancestors,
        );
        out.push((chunk.root_node_id, label));
    }
    Ok(out)
}

/// Build the [`EvalContext`] for one chunk root from descendant
/// milestones the caller already holds.
///
/// The label pass fetches those once for the whole view
/// ([`query::list_descendant_milestones_for_view`]) and slices per
/// chunk, so it must not re-query here.
///
/// - `needs_text` — set `true` iff any part will read element text runs (the `ElementText` parts of
///   a label generator or sort preset).
/// - `rules` — the view's whitespace rules, applied to the text those parts read.
/// - `pass` — the pass's ancestor contexts, filled on demand.
fn build_eval_context_from_refs(
    conn: &Connection,
    chunk: super::types::RouteChunk,
    refs: Vec<MilestoneRef>,
    needs_text: bool,
    rules: &WhitespaceRules,
    pass: &mut AncestorPass,
) -> Result<EvalContext, IrError> {
    let in_scope = fetch_root_attrs_conn(conn, chunk.root_node_id)?;
    let in_scope_element_name = query::element_name_for_node(conn, chunk.root_node_id)?.map(|n| n.to_ascii_lowercase());
    let descendant_text = if needs_text {
        group_text_by_element_conn(conn, &refs, rules)?
    } else {
        HashMap::new()
    };
    let in_scope_text = if needs_text {
        Some(element_label_text(conn, chunk.root_node_id, rules)?)
    } else {
        None
    };
    Ok(EvalContext {
        in_scope,
        in_scope_element_name,
        descendants: group_by_element(refs),
        in_scope_text,
        descendant_text,
        // A chunk label selects milestones by name, never by depth.
        // Empty rather than fabricated: every depth here is unknown,
        // and unknown matches no depth selector at all.
        descendant_depth: HashMap::new(),
        ancestors: pass.ancestors_of(conn, chunk, rules)?,
        counter: None,
    })
}

/// Build the [`EvalContext`] for one chunk root, fetching that chunk's
/// descendant milestones itself.
///
/// - `wanted_names` — element names whose descendants the caller's evaluator might reference.
///   Collected once per view by the caller (label generator parts and/or sort keys). Case-preserved
///   here; `pick_occurrence` handles case-insensitive matching.
/// - `needs_text`, `rules`, `pass` — as for [`build_eval_context_from_refs`].
///
/// Called from `pipeline::materialise_chunk_orders_in_conn`.
pub fn build_eval_context_for_chunk(
    conn: &Connection,
    chunk: super::types::RouteChunk,
    wanted_names: &[String],
    needs_text: bool,
    rules: &WhitespaceRules,
    pass: &mut AncestorPass,
) -> Result<EvalContext, IrError> {
    let refs = if wanted_names.is_empty() {
        Vec::new()
    } else {
        query::list_descendant_milestones_for_chunk(conn, chunk, wanted_names)?
    };
    build_eval_context_from_refs(conn, chunk, refs, needs_text, rules, pass)
}

/// Element names referenced by any `Target::ElementByOccurrence` part
/// (both `AttributeRef` and `ElementText`) in the label generator.
///
/// Narrowing the descendant fetch to these names is what keeps a label
/// evaluation from scanning a whole file.
pub(crate) fn referenced_element_names(gen: &crate::config::LabelGenerator) -> Vec<String> {
    use crate::config::{LabelPart, Target};
    let mut out = Vec::new();
    for part in &gen.parts {
        let target = match part {
            LabelPart::AttributeRef { target, .. } => target,
            LabelPart::ElementText { target, .. } => target,
            _ => continue,
        };
        match target {
            Target::ElementByOccurrence { name, .. } => out.push(name.clone()),
            Target::InScope | Target::Ancestor { .. } => {}
        }
    }
    out
}

/// What the parts of a label generator or sort preset read from ancestors,
/// by lower-cased ancestor element name. Empty when no part targets an
/// ancestor, which makes the ancestor work a no-op.
#[derive(Debug, Default)]
pub(crate) struct AncestorNeeds {
    by_name: HashMap<String, NameNeed>,
}

/// What is read from the ancestors of one element name.
#[derive(Debug, Default)]
struct NameNeed {
    /// An `ElementText` part reads the ancestor's own text.
    text: bool,
    /// The elements read inside the ancestor, by lower-cased name, and
    /// whether their text is read.
    then: HashMap<String, bool>,
}

impl AncestorNeeds {
    fn add(&mut self, target: &Target, reads_text: bool) {
        let Target::Ancestor { name, then, .. } = target else {
            return;
        };
        let need = self.by_name.entry(name.to_ascii_lowercase()).or_default();
        match then {
            None => need.text |= reads_text,
            Some(step) => {
                *need.then.entry(step.name.to_ascii_lowercase()).or_default() |= reads_text;
            }
        }
    }

    fn from_generator(gen: &LabelGenerator) -> Self {
        use crate::config::LabelPart;
        let mut needs = Self::default();
        for part in &gen.parts {
            match part {
                LabelPart::AttributeRef { target, .. } => needs.add(target, false),
                LabelPart::ElementText { target, .. } => needs.add(target, true),
                LabelPart::Text { .. } | LabelPart::Counter => {}
            }
        }
        needs
    }

    fn from_preset(preset: &[SortKey]) -> Self {
        let mut needs = Self::default();
        for key in preset {
            match key {
                SortKey::AttributeRef { target, .. } => needs.add(target, false),
                SortKey::ElementText { target, .. } => needs.add(target, true),
            }
        }
        needs
    }
}

/// The ancestor contexts of one label or sort pass: each ancestor node's
/// [`AncestorContext`] is built once and shared by every unit it encloses.
/// A pass has one fixed [`AncestorNeeds`], so an ancestor node's context is
/// the same for every unit that reads it.
pub struct AncestorPass {
    view_id: ViewId,
    needs: AncestorNeeds,
    /// `None` when `needs` is empty.
    chunking: Option<view_config::Chunking>,
    /// The source file `cache` and `spellings` belong to; units arrive in
    /// file order, so both hold one file at a time.
    file: Option<i64>,
    cache: HashMap<NodeId, Arc<AncestorContext>>,
    /// The element names stored in `file`, by lower-cased name.
    spellings: HashMap<String, Vec<String>>,
}

impl AncestorPass {
    /// The pass for a label generator.
    pub(crate) fn for_generator(
        conn: &Connection,
        view_id: ViewId,
        gen: Option<&LabelGenerator>,
    ) -> Result<Self, IrError> {
        Self::new(conn, view_id, gen.map(AncestorNeeds::from_generator))
    }

    /// The pass for a sort preset.
    pub fn for_preset(conn: &Connection, view_id: ViewId, preset: &[SortKey]) -> Result<Self, IrError> {
        Self::new(conn, view_id, Some(AncestorNeeds::from_preset(preset)))
    }

    fn new(conn: &Connection, view_id: ViewId, needs: Option<AncestorNeeds>) -> Result<Self, IrError> {
        let needs = needs.unwrap_or_default();
        let chunking = if needs.by_name.is_empty() {
            None
        } else {
            Some(view_config::resolve_chunking(conn, view_id)?)
        };
        Ok(Self {
            view_id,
            needs,
            chunking,
            file: None,
            cache: HashMap::new(),
            spellings: HashMap::new(),
        })
    }

    /// The ancestors of the node `chunk`'s page opens at, nearest first,
    /// for the element names the parts reference.
    fn ancestors_of(
        &mut self,
        conn: &Connection,
        chunk: super::types::RouteChunk,
        rules: &WhitespaceRules,
    ) -> Result<HashMap<String, Vec<Arc<AncestorContext>>>, IrError> {
        let mut out: HashMap<String, Vec<Arc<AncestorContext>>> = HashMap::new();
        let Some(chunking) = self.chunking.as_ref() else {
            return Ok(out);
        };
        let Some(start) = route::page_start_node(conn, self.view_id, chunking, chunk)? else {
            return Ok(out);
        };
        let mut stmt = conn.prepare_cached(
            "SELECT parent_id, source_file_id, element_name, doc_order, subtree_end \
             FROM nodes WHERE id = ?1",
        )?;
        let mut next: Option<i64> = conn
            .prepare_cached("SELECT parent_id FROM nodes WHERE id = ?1")?
            .query_row([start.0], |r| r.get(0))?;
        while let Some(id) = next {
            let (parent, sf, name, doc_order, subtree_end): (Option<i64>, i64, Option<String>, i64, i64) =
                stmt.query_row([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?;
            next = parent;
            let Some(key) = name.map(|n| n.to_ascii_lowercase()) else {
                continue;
            };
            let Some(need) = self.needs.by_name.get(&key) else {
                continue;
            };
            if self.file != Some(sf) {
                self.file = Some(sf);
                self.cache.clear();
                self.spellings = element_spellings(conn, sf)?;
            }
            let node = NodeId(id);
            let ctx = match self.cache.get(&node) {
                Some(ctx) => Arc::clone(ctx),
                None => {
                    let ctx = Arc::new(build_ancestor_context(
                        conn,
                        node,
                        (sf, doc_order, subtree_end),
                        need,
                        &self.spellings,
                        rules,
                    )?);
                    self.cache.insert(node, Arc::clone(&ctx));
                    ctx
                }
            };
            out.entry(key).or_default().push(ctx);
        }
        Ok(out)
    }
}

/// The context of one ancestor `node` — `(source_file_id, doc_order,
/// subtree_end)` bound its subtree: its attributes, its text when read, and
/// the elements inside it that `need` names, in document order. The names
/// match case-insensitively: `spellings` maps each lower-cased name to the
/// spellings stored in the file, so the interval query binds exact names and
/// stays on its index.
fn build_ancestor_context(
    conn: &Connection,
    node: NodeId,
    (sf, doc_order, subtree_end): (i64, i64, i64),
    need: &NameNeed,
    spellings: &HashMap<String, Vec<String>>,
    rules: &WhitespaceRules,
) -> Result<AncestorContext, IrError> {
    let attrs = fetch_root_attrs_conn(conn, node)?;
    let text = if need.text {
        Some(element_label_text(conn, node, rules)?)
    } else {
        None
    };
    let mut descendants: HashMap<String, Vec<AttrView>> = HashMap::new();
    let mut descendant_text: HashMap<String, Vec<String>> = HashMap::new();
    let mut stmt = conn.prepare_cached(
        "SELECT id, doc_order FROM nodes INDEXED BY idx_nodes_source_element_doc_order \
         WHERE source_file_id = ?1 AND element_name = ?2 \
           AND doc_order > ?3 AND doc_order <= ?4 \
         ORDER BY doc_order",
    )?;
    for (key, reads_text) in &need.then {
        let mut ids: Vec<(i64, i64)> = Vec::new();
        for spelling in spellings.get(key).into_iter().flatten() {
            let found = stmt.query_map(rusqlite::params![sf, spelling, doc_order, subtree_end], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?;
            for row in found {
                ids.push(row?);
            }
        }
        ids.sort_by_key(|&(_, order)| order);
        let list = descendants.entry(key.clone()).or_default();
        for (id, _) in ids {
            list.push(fetch_root_attrs_conn(conn, NodeId(id))?);
            if *reads_text {
                descendant_text
                    .entry(key.clone())
                    .or_default()
                    .push(element_label_text(conn, NodeId(id), rules)?);
            }
        }
    }
    Ok(AncestorContext { attrs, text, descendants, descendant_text })
}

/// The element names stored in source file `sf`, by lower-cased name.
fn element_spellings(conn: &Connection, sf: i64) -> Result<HashMap<String, Vec<String>>, IrError> {
    let mut stmt = conn.prepare_cached(
        "SELECT DISTINCT element_name FROM nodes \
         WHERE source_file_id = ?1 AND element_name IS NOT NULL",
    )?;
    let mut map: HashMap<String, Vec<String>> = HashMap::new();
    for name in stmt.query_map([sf], |r| r.get::<_, String>(0))? {
        let name = name?;
        map.entry(name.to_ascii_lowercase()).or_default().push(name);
    }
    Ok(map)
}

/// Does the label generator contain any `ElementText` part?
///
/// Gates the text fetch, so an attribute-only generator pays nothing
/// for it.
pub(crate) fn generator_uses_element_text(gen: &crate::config::LabelGenerator) -> bool {
    gen.parts
        .iter()
        .any(|p| matches!(p, crate::config::LabelPart::ElementText { .. }))
}

/// Text runs of the descendant occurrences, keyed by lowercased
/// element name and index-aligned with [`group_by_element`]'s output
/// (same document order). One [`element_label_text`] read per ref.
fn group_text_by_element_conn(
    conn: &Connection,
    refs: &[MilestoneRef],
    rules: &WhitespaceRules,
) -> Result<HashMap<String, Vec<String>>, IrError> {
    let mut map: HashMap<String, Vec<String>> = HashMap::new();
    for r in refs {
        let text = element_label_text(conn, r.node_id, rules)?;
        map.entry(r.element_name.to_ascii_lowercase()).or_default().push(text);
    }
    Ok(map)
}

/// The text of the element `node_id` a label or sort key reads: one space at
/// each word-boundary gap, children of element-only content included,
/// whitespace runs one space, none at either end, and a space after each
/// element the view's whitespace `rules` ask for one.
pub(crate) fn element_label_text(
    conn: &Connection,
    node_id: NodeId,
    rules: &WhitespaceRules,
) -> Result<String, IrError> {
    // Reads the stored text directly, without building events.
    if rules.is_empty() {
        let mut text = Collapsed::new(usize::MAX);
        text.push(&query::element_text_run(conn, node_id)?);
        return Ok(text.into_text());
    }
    let (events, markers) = query::subtree_events(conn, node_id)?;
    // Labels and sort keys read the stored text without realisations on purpose.
    Ok(events_to_text(&apply_whitespace_rules(
        events,
        rules,
        &markers,
        &HashSet::new(),
    )))
}

/// Fetch the attributes on one node and materialise them as an
/// [`AttrView`] — the in-scope attributes of a label evaluation.
/// Single-node conn query. The node is a chunk's split-root.
pub(crate) fn fetch_root_attrs_conn(conn: &Connection, root: NodeId) -> Result<AttrView, IrError> {
    let mut stmt = conn.prepare_cached("SELECT name, value FROM attributes WHERE node_id = ?1")?;
    let mut view: AttrView = HashMap::new();
    let rows = stmt.query_map([root.0], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    for row in rows {
        let (name, value) = row?;
        view.insert(name, value);
    }
    let xml_id: Option<String> = conn
        .prepare_cached("SELECT xml_id FROM nodes WHERE id = ?1")?
        .query_row([root.0], |r| r.get(0))?;
    query::insert_xml_id(&mut view, xml_id);
    Ok(view)
}

/// Bucket a document-order milestone list into the
/// `{element_name → Vec<AttrView>}` shape the evaluator expects.
///
/// Element names are lowercased before use as the map key so
/// `Target::ElementByOccurrence { name: "pb" }` matches `<pb>` and
/// `<PB>` sources uniformly. Within each bucket, the order the
/// milestones arrived (document order) is preserved — the
/// evaluator's `Occurrence::First` / `Last` / `Nth` selectors
/// depend on it.
pub(crate) fn group_by_element(refs: Vec<MilestoneRef>) -> HashMap<String, DescendantAttrs> {
    let mut map: HashMap<String, DescendantAttrs> = HashMap::new();
    for r in refs {
        let key = r.element_name.to_ascii_lowercase();
        map.entry(key).or_default().push(r.attributes);
    }
    map
}

/// Collect the union of milestone element names across the view's
/// TEI source files.
///
/// A view can have per-file split overrides, so the milestone
/// element name is resolved per-source-file. `PerElementMilestone`
/// contributes its `element_name`; the other two rules contribute
/// nothing.
///
/// Deduplicated and stable across calls (the caller only uses the
/// resulting Vec as an `IN (...)` clause argument; ordering doesn't
/// affect correctness but does keep test output stable).
fn collect_milestone_element_names(
    conn: &Connection,
    view_id: ViewId,
    view_spec: &ViewSpec,
) -> Result<Vec<String>, IrError> {
    let mut names: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    for tei in &view_spec.tei_files {
        let g = view_config::resolve_granularity(conn, view_id, tei.source_file_id)?;
        if let Some(name) = milestone_name_from_granularity(&g) {
            names.insert(name);
        }
    }
    // View-level fallback for empty tei_files (shouldn't happen in
    // practice, but keeps the behaviour deterministic for tests that
    // materialise a spec directly).
    if view_spec.tei_files.is_empty() {
        if let Some(name) = milestone_name_from_granularity(&view_spec.granularity) {
            names.insert(name);
        }
    }
    Ok(names.into_iter().collect())
}

/// Extract the milestone element name from a resolved granularity,
/// if the split rule is a milestone split.
fn milestone_name_from_granularity(g: &GranularityConfig) -> Option<String> {
    match g.mode {
        GranularityMode::PerElement => {
            // Milestone split iff the target is a single element with no
            // multi-segment containment path — a multi-segment path is a
            // structural split (matches `split_rule_from_granularity` in
            // src/ir/route.rs). The milestone element name is the path's
            // single segment, else `split_element`.
            match g.split_path.as_deref() {
                Some(path) if path.len() > 1 => None,
                Some(path) => path.first().map(|s| s.name.clone()),
                None => g.split_element.clone(),
            }
        }
        GranularityMode::PerFile => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{AttrMode, LabelPart, Occurrence, Target};

    fn attr(k: &str, v: &str) -> (String, String) {
        (k.to_string(), v.to_string())
    }

    fn view(key_vals: &[(&str, &str)]) -> AttrView {
        key_vals.iter().map(|(k, v)| attr(k, v)).collect()
    }

    #[test]
    fn fallback_when_generator_is_none() {
        let out = render_chunk_label(None, 0, HashMap::new(), HashMap::new());
        assert_eq!(out, "Chunk 1");
        let out = render_chunk_label(None, 7, HashMap::new(), HashMap::new());
        assert_eq!(out, "Chunk 8");
    }

    #[test]
    fn fallback_when_generator_parts_is_empty() {
        let gen = LabelGenerator { parts: vec![], ..Default::default() };
        let out = render_chunk_label(Some(&gen), 4, HashMap::new(), HashMap::new());
        assert_eq!(out, "Chunk 5");
    }

    #[test]
    fn fallback_when_evaluator_returns_empty() {
        // Attribute missing → evaluator returns empty → fallback.
        let gen = LabelGenerator {
            parts: vec![LabelPart::AttributeRef {
                target: Target::InScope,
                attribute: "n".into(),
                mode: AttrMode::Value,
                regex: None,
            }],
            ..Default::default()
        };
        let out = render_chunk_label(Some(&gen), 2, HashMap::new(), HashMap::new());
        assert_eq!(out, "Chunk 3");
    }

    #[test]
    fn whitespace_only_output_kept_verbatim() {
        // Missing @n after "Page " prefix yields "Page " — non-empty,
        // so the fallback does NOT fire.
        let gen = LabelGenerator {
            parts: vec![
                LabelPart::Text { value: "Page ".into() },
                LabelPart::AttributeRef {
                    target: Target::InScope,
                    attribute: "n".into(),
                    mode: AttrMode::Value,
                    regex: None,
                },
            ],
            ..Default::default()
        };
        let out = render_chunk_label(Some(&gen), 0, HashMap::new(), HashMap::new());
        assert_eq!(out, "Page ");
    }

    #[test]
    fn evaluates_attr_from_in_scope() {
        let gen = LabelGenerator {
            parts: vec![
                LabelPart::Text { value: "Page ".into() },
                LabelPart::AttributeRef {
                    target: Target::InScope,
                    attribute: "n".into(),
                    mode: AttrMode::Value,
                    regex: None,
                },
            ],
            ..Default::default()
        };
        let out = render_chunk_label(Some(&gen), 0, view(&[("n", "042")]), HashMap::new());
        assert_eq!(out, "Page 042");
    }

    #[test]
    fn evaluates_descendant_first_pb() {
        // Descendant `<pb>` inside the chunk root, referenced by
        // `ElementByOccurrence { First }`.
        let gen = LabelGenerator {
            parts: vec![LabelPart::AttributeRef {
                target: Target::ElementByOccurrence { name: "pb".into(), occurrence: Occurrence::First },
                attribute: "n".into(),
                mode: AttrMode::Value,
                regex: None,
            }],
            ..Default::default()
        };
        let mut descendants: HashMap<String, DescendantAttrs> = HashMap::new();
        descendants.insert("pb".to_string(), vec![view(&[("n", "007")]), view(&[("n", "008")])]);
        let out = render_chunk_label(Some(&gen), 0, HashMap::new(), descendants);
        assert_eq!(out, "007");
    }

    // A single element with no containment path is a milestone-style
    // split — the classification that a no-depth split had before the
    // depth input was removed.
    #[test]
    fn milestone_name_from_granularity_extracts_from_bare_element() {
        let g = GranularityConfig {
            mode: GranularityMode::PerElement,
            split_element: Some("pb".into()),
            split_path: None,
            ..Default::default()
        };
        assert_eq!(milestone_name_from_granularity(&g), Some("pb".to_string()));
    }

    // A single-segment path is still a milestone split, and its element
    // name comes from the path.
    #[test]
    fn milestone_name_from_granularity_single_segment_path_is_milestone() {
        let g = GranularityConfig {
            mode: GranularityMode::PerElement,
            split_path: Some(vec![crate::config::SplitSegment { name: "pb".into(), attributes: Vec::new() }]),
            ..Default::default()
        };
        assert_eq!(milestone_name_from_granularity(&g), Some("pb".to_string()));
    }

    // A multi-segment (containment-path) split is structural — the
    // classification that a with-depth split had before.
    #[test]
    fn milestone_name_from_granularity_none_for_multi_segment_path() {
        let g = GranularityConfig {
            mode: GranularityMode::PerElement,
            split_path: Some(vec![
                crate::config::SplitSegment { name: "body".into(), attributes: Vec::new() },
                crate::config::SplitSegment { name: "div".into(), attributes: Vec::new() },
            ]),
            ..Default::default()
        };
        assert_eq!(milestone_name_from_granularity(&g), None);
    }

    #[test]
    fn milestone_name_from_granularity_none_for_per_file() {
        let g = GranularityConfig {
            mode: GranularityMode::PerFile,
            split_element: Some("pb".into()),
            split_path: None,
            ..Default::default()
        };
        assert_eq!(milestone_name_from_granularity(&g), None);
    }

    #[test]
    fn group_by_element_lowercases_and_preserves_order() {
        let refs = vec![
            MilestoneRef {
                node_id: NodeId(1),
                element_name: "pb".into(),
                attributes: [("n".to_string(), "1".to_string())].into(),
            },
            MilestoneRef {
                node_id: NodeId(2),
                element_name: "PB".into(),
                attributes: [("n".to_string(), "2".to_string())].into(),
            },
            MilestoneRef {
                node_id: NodeId(3),
                element_name: "lb".into(),
                attributes: HashMap::new(),
            },
        ];
        let map = group_by_element(refs);
        assert_eq!(map.len(), 2);
        let pbs = map.get("pb").expect("pb bucket");
        assert_eq!(pbs.len(), 2);
        assert_eq!(pbs[0].get("n").map(String::as_str), Some("1"));
        assert_eq!(pbs[1].get("n").map(String::as_str), Some("2"));
        assert!(map.contains_key("lb"));
    }
}
