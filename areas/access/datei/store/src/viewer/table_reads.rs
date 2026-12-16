//! What a DaTEI Table painting reads (ADR-0009): the table's scope and its firings in order, the
//! unit each firing's node is placed in, the images governing each firing's node and the viewers
//! their links may target, and the answers to the reads a painting records
//! ([`datei_core::viewer::dt_paint::Read`]): a `node` part's events, stamped, pruned and with the
//! view's text rules applied, their load markers and entity links, and a link's text runs.
//!
//! [`TableReads::read`] reads up to the firings; [`TableReads::answer`] answers a recorded
//! painting's reads, in order, since the milestone stamper carries state from one node to the
//! next. The painting itself is `datei_core::viewer::dt_paint`'s.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use rusqlite::{params, Connection};

use crate::config::TextFromAttributeRule;
use crate::ir::cross_view::{unit_positions_for_nodes, NodeTarget};
use crate::ir::dt_file_selection::DtFileSelection;
use crate::ir::dt_scope::{resolve_scope, DtScopeRange};
use crate::ir::dt_tables::DtTableDef;
use crate::ir::error::IrError;
use crate::ir::image_query::images_for_nodes;
use crate::ir::image_viewer::trigger_context;
use crate::ir::presence::present_in_range_sql;
use crate::ir::query::{
    ancestor_chain, element_text_run, fetch_attributes_bulk, fetch_marker_classes_bulk, lookup_chunk_bounds,
    name_placeholders,
};
use crate::ir::types::{NodeId, RenderEvent, SourceFileId, ViewId};
use crate::ir::view_config::{
    resolve_chunking, resolve_realisation_render_for_params, resolve_text_from_attribute, resolve_whitespace_rules,
    Chunking,
};
use crate::processing::dt_condition::{DtConditionEnv, DtNodeBindings};
use crate::processing::dt_filter::DtNodeFacts;
use crate::processing::label_generator::RegexCache;
use crate::processing::substitution::RealisationRender;
use crate::processing::text_from_attribute;
use crate::processing::whitespace::{apply_whitespace_rules, WhitespaceRules};
use crate::viewer::dt_paint::{
    node_bindings, parse_containment_path, prune_excluded, table_guard_passes, CompiledTable, Firing, NodePaint, Read,
    ReadResult, UnitClip,
};
use crate::viewer::entity_links::EntityLinkCtx;
use crate::viewer::iiif_image::TriggerContext;
use crate::viewer::milestone_stamp::{MilestoneLookup, NodeStamper};
use crate::viewer::relation_facts;
use crate::viewer::render::{render_subtree, render_unit_range};
use crate::viewer::render_chunk::{unit_range, Reopen};
use crate::Reads;

/// What a painting of one table for one unit is painted from, read once; and the state its node
/// reads carry.
pub struct TableReads {
    pub compiled: CompiledTable,
    pub env: DtConditionEnv,
    /// The firings in `(file sort_index, doc_order, row_index)` order; none when the table guard
    /// fails.
    pub firings: Vec<Firing>,
    /// The unit each firing's node is first present in, when a cell paints a `unit_link`.
    pub unit_positions: HashMap<NodeId, usize>,
    /// The unit of a restricted table in a split view.
    pub clip: Option<UnitClip>,
    /// The view's viewers, read when a cell paints an `iiif_image`.
    pub triggers: TriggerContext,
    nodes: NodeReads,
}

/// What answers a painting's reads of nodes: the milestones in force, and the view's text rules.
/// A [`TableReads`] holds one; a painting outside a table (a file-driven grid's) makes its own.
pub struct NodeReads {
    stamper: NodeStamper,
    regex_cache: RegexCache,
    whitespace: WhitespaceRules,
    text_from_attribute: Vec<TextFromAttributeRule>,
    realisation: RealisationRender,
}

impl TableReads {
    /// Read `def`'s firings for the unit at `position`: `chunk_root` is the unit's root when the
    /// view pages chunks, `None` when it does not; `params` are the request's query parameters a
    /// `param(…)` condition reads.
    pub fn read(
        conn: &impl Reads,
        view_id: ViewId,
        def: &DtTableDef,
        chunk_root: Option<NodeId>,
        position: usize,
        params: Arc<HashMap<String, String>>,
    ) -> Result<Self, IrError> {
        let conn = crate::handle::conn(conn);
        // Both are chunk facts, so both are absent when the cell is rendered for a unit rather
        // than a chunk: a condition naming either then evaluates as it does anywhere the fact is
        // missing.
        let env = DtConditionEnv {
            chunk_index: chunk_root.map(|_| position as i64),
            file_name: match chunk_root {
                Some(root) => Some(file_name_of(conn, root)?),
                None => None,
            },
            params,
        };
        let compiled = CompiledTable::new(def);
        let mut reads = TableReads {
            compiled,
            env,
            firings: Vec::new(),
            unit_positions: HashMap::new(),
            clip: None,
            triggers: TriggerContext::default(),
            nodes: NodeReads {
                stamper: NodeStamper::new(view_id),
                regex_cache: RegexCache::new(),
                whitespace: WhitespaceRules::default(),
                text_from_attribute: Vec::new(),
                realisation: RealisationRender::default(),
            },
        };
        let scope = resolve_scope(
            conn,
            view_id,
            chunk_root,
            &DtFileSelection::from_json(def.file_ids_json.as_deref()),
            parse_containment_path(def.containment_path.as_deref()).as_deref(),
            def.restrict_to_current_chunk,
        )?;

        // A table narrowed to the chunk also sees the milestones carried into it, as a text slot
        // shows them at the chunk's top.
        let carry_from = match chunk_root {
            Some(root) if def.restrict_to_current_chunk => {
                let (source_file_id, doc_order): (i64, i64) = conn.query_row(
                    "SELECT source_file_id, doc_order FROM nodes WHERE id = ?1",
                    params![root.0],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?;
                Some((SourceFileId(source_file_id), doc_order))
            }
            _ => None,
        };

        // A restricted table of a split view paints each candidate over the unit's range, so it
        // needs the unit's bounds.
        reads.clip = match chunk_root {
            Some(root)
                if def.restrict_to_current_chunk && matches!(resolve_chunking(conn, view_id)?, Chunking::Split) =>
            {
                lookup_chunk_bounds(conn, view_id, root)?.map(|(_root, chunk_end, sf, _start)| UnitClip {
                    chunk_root: root,
                    chunk_end,
                    source_file_id: SourceFileId(sf),
                })
            }
            _ => None,
        };

        // A table whose guard fails paints nothing, so its firings are not read.
        if !table_guard_passes(def, &reads.env) {
            return Ok(reads);
        }

        let mut lookup = MilestoneLookup::new(reads.compiled.milestone_kinds.iter().cloned());
        let carried = match carry_from {
            Some((source_file_id, start)) => {
                Some((source_file_id, reads.nodes.stamper.carried_before(conn, source_file_id, start)?))
            }
            None => None,
        };
        // Candidates look milestones up from the scope's start (an ancestor starts before the
        // clamped range, at or after `scope_start`) to its end.
        lookup.cover(
            scope.iter().flat_map(|r| {
                [r.scope_start.min(r.doc_order_start), r.doc_order_end].map(|x| (r.source_file_id, x, x))
            }),
        );
        let mut firings = collect_firings(conn, &scope, carried, reads.clip.as_ref(), &reads.compiled, &mut lookup)?;
        if reads.compiled.has_iiif_image {
            let nodes: Vec<NodeId> = firings.iter().map(|f| f.target.node_id).collect();
            let images = images_for_nodes(conn, &nodes)?;
            for firing in &mut firings {
                if let Some(bound) = images.get(&firing.target.node_id) {
                    firing.bindings.images = Arc::clone(bound);
                }
            }
            reads.triggers = trigger_context(conn, view_id)?;
        }
        // Painting walks the firings in document order; covering their spans once keeps each
        // painted node from extending the covered range.
        reads.nodes.stamper.cover(
            firings
                .iter()
                .map(|f| (f.target.source_file_id, f.target.doc_order, f.target.subtree_end + 1)),
        );

        // One placement for every firing of the render, and none for a table that paints no unit
        // link.
        if reads.compiled.has_unit_link {
            let targets: Vec<NodeTarget> = firings.iter().map(|f| f.target).collect();
            reads.unit_positions = unit_positions_for_nodes(conn, view_id, &targets)?;
        }
        reads.firings = firings;
        reads.nodes.whitespace = resolve_whitespace_rules(conn, view_id)?;
        reads.nodes.text_from_attribute = resolve_text_from_attribute(conn, view_id)?;
        reads.nodes.realisation = resolve_realisation_render_for_params(conn, view_id, &reads.env.params)?;
        Ok(reads)
    }

    /// The answers to `reads`, recorded by a painting over these firings, in their order. A node
    /// read with `links` carries the page's entity links when it claims its ids.
    pub fn answer(
        &mut self,
        conn: &impl Reads,
        reads: Vec<Read>,
        links: Option<&EntityLinkCtx<'_>>,
    ) -> Result<Vec<(Read, ReadResult)>, IrError> {
        self.nodes.answer(conn, reads, links)
    }
}

impl NodeReads {
    /// The node reads of `view`, with `stamper` for the milestones in force and the toggles held
    /// as `params` name them.
    pub fn new(
        conn: &impl Reads,
        view_id: ViewId,
        stamper: NodeStamper,
        params: &HashMap<String, String>,
    ) -> Result<Self, IrError> {
        let conn = crate::handle::conn(conn);
        Ok(Self {
            stamper,
            regex_cache: RegexCache::new(),
            whitespace: resolve_whitespace_rules(conn, view_id)?,
            text_from_attribute: resolve_text_from_attribute(conn, view_id)?,
            realisation: resolve_realisation_render_for_params(conn, view_id, params)?,
        })
    }

    /// The answers to `reads`, recorded by a painting, in their order. A node read with `links`
    /// carries the page's entity links when it claims its ids.
    pub fn answer(
        &mut self,
        conn: &impl Reads,
        reads: Vec<Read>,
        links: Option<&EntityLinkCtx<'_>>,
    ) -> Result<Vec<(Read, ReadResult)>, IrError> {
        let conn = crate::handle::conn(conn);
        let mut out = Vec::with_capacity(reads.len());
        for read in reads {
            let answer = match &read {
                Read::TextRun(node_id) => ReadResult::TextRun(element_text_run(conn, *node_id)?),
                Read::Node { node_id, clip, exclude, claim_ids } => {
                    ReadResult::Node(self.node_paint(conn, *node_id, *clip, exclude, *claim_ids, links)?)
                }
            };
            out.push((read, answer));
        }
        Ok(out)
    }

    /// A `node` part's events: the matched element's subtree, or, with a clip (a restricted table
    /// of a split view), the node reconstructed over the unit's range, as a text slot renders the
    /// unit: reopened from itself down when it straddles the unit's start, and cut at the unit's
    /// end. Without a clip, a matched node whose subtree runs past the chunk end still emits in
    /// full.
    ///
    /// The events carry milestone propagation, as a text slot does: seeded from before the range
    /// start, and replaced by an occurrence inside it. Stamped before `exclude` prunes, so an
    /// excluded milestone still updates what follows it.
    fn node_paint(
        &mut self,
        conn: &Connection,
        node_id: NodeId,
        clip: Option<UnitClip>,
        exclude: &[String],
        claim_ids: bool,
        links: Option<&EntityLinkCtx<'_>>,
    ) -> Result<NodePaint, IrError> {
        let (stamp_from, rendered_end, mut events) = match clip {
            None => (node_id, None, render_subtree(conn, node_id)?),
            Some(clip) => {
                // The cell paints the candidate itself, so no ancestors above it are reopened.
                let Some(range) = unit_range(conn, clip.chunk_root, clip.chunk_end, node_id, Reopen::FromScope)? else {
                    return Ok(NodePaint::default());
                };
                let unit = render_unit_range(
                    conn,
                    &range.chain,
                    range.range_start,
                    range.range_end,
                    &[],
                    &mut self.regex_cache,
                    None,
                )?;
                (range.range_start, Some(range.range_end), unit.events)
            }
        };
        self.stamper.stamp_node(conn, stamp_from, rendered_end, &mut events)?;
        let mut events = prune_excluded(events, exclude);
        if !claim_ids {
            for ev in &mut events {
                if let RenderEvent::Open { durable_id, .. } = ev {
                    *durable_id = None;
                }
            }
        }

        let element_ids: Vec<NodeId> = events
            .iter()
            .filter_map(|ev| match ev {
                RenderEvent::Open { node_id, .. } => Some(*node_id),
                _ => None,
            })
            .collect();
        let markers = fetch_marker_classes_bulk(conn, &element_ids)?;
        let (events, mut emptied) = text_from_attribute::apply(events, &self.text_from_attribute);
        let (events, substituted_empty) = self.realisation.apply(events);
        emptied.extend(substituted_empty);
        let events = apply_whitespace_rules(events, &self.whitespace, &markers, &emptied);
        let link_map = match (claim_ids, links) {
            (true, Some(links)) => Some(links.link_map(conn, &events)?),
            _ => None,
        };
        Ok(NodePaint { events, markers, link_map })
    }
}

/// Scan the scope once and collect every (node, row) match, ordered by
/// `(file sort_index, doc_order, row_index)`.
///
/// `carried` names milestones before the scope, in one of its files, that are matched as well;
/// they sort before that file's range.
///
/// With `clip` (a restricted table of a split view) only candidates present in the chunk fire: a
/// start tag in range with no leaf in it is dropped, and the chunk root's ancestors lying inside
/// the table's scope are added, so a candidate straddling units fires in each.
fn collect_firings(
    conn: &Connection,
    scope: &[DtScopeRange],
    carried: Option<(SourceFileId, Vec<NodeId>)>,
    clip: Option<&UnitClip>,
    compiled: &CompiledTable,
    lookup: &mut MilestoneLookup,
) -> Result<Vec<Firing>, IrError> {
    let mut ordered: Vec<(i32, i64, usize, NodeTarget, DtNodeBindings, bool)> = Vec::new();

    // Candidate element nodes, in document order, per file of the scope.
    type Candidate = (NodeId, String, Option<String>, i64, Option<String>, i64);
    let row = |r: &rusqlite::Row<'_>| -> rusqlite::Result<Candidate> {
        Ok((
            NodeId(r.get::<_, i64>(0)?),
            r.get::<_, Option<String>>(1)?.unwrap_or_default(),
            r.get::<_, Option<String>>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, Option<String>>(4)?,
            r.get::<_, i64>(5)?,
        ))
    };
    let mut pickers: Vec<&str> = compiled.rows.iter().map(|r| r.picker_element.as_str()).collect();
    pickers.sort_unstable();
    pickers.dedup();
    let mut groups: Vec<(i32, SourceFileId, bool, Vec<Candidate>)> = Vec::new();
    // The chunk root's ancestors: elements opened before the chunk that run into it. Each
    // encloses the chunk root, which holds a leaf of the chunk, so they need no presence check.
    let ancestors = match clip {
        Some(clip) => ancestor_chain(conn, clip.chunk_root)?,
        None => Vec::new(),
    };
    // Containment spans of one file can nest, so an ancestor may lie in several ranges' scopes.
    let mut seen_carried: HashSet<(SourceFileId, NodeId)> = HashSet::new();
    for range in scope {
        let mut candidates = Vec::new();
        if !pickers.is_empty() {
            // `element_name IN` rather than `kind = 'element'`: the latter defeats
            // `idx_nodes_source_element_doc_order`, which this range scan seeks per picker
            // element.
            let present = match clip {
                Some(_) => format!(" AND {}", present_in_range_sql("n", "?", "?")),
                None => String::new(),
            };
            let mut stmt = conn.prepare_cached(&format!(
                "SELECT id, element_name, xml_id, doc_order, durable_id, subtree_end FROM nodes n \
                 WHERE element_name IN ({}) AND source_file_id = ? \
                   AND doc_order BETWEEN ? AND ?{present}",
                name_placeholders(pickers.len())
            ))?;
            let mut bound: Vec<rusqlite::types::Value> = pickers
                .iter()
                .map(|name| rusqlite::types::Value::from(name.to_string()))
                .collect();
            bound.extend([
                range.source_file_id.0.into(),
                range.doc_order_start.into(),
                range.doc_order_end.into(),
            ]);
            if clip.is_some() {
                bound.extend([range.doc_order_start.into(), range.doc_order_end.into()]);
            }
            candidates = stmt
                .query_map(rusqlite::params_from_iter(bound), row)?
                .collect::<Result<Vec<_>, _>>()?;
        }
        if clip.is_some_and(|clip| clip.source_file_id == range.source_file_id) {
            for anc in &ancestors {
                let named = anc.element_name.as_deref().is_some_and(|name| pickers.contains(&name));
                let in_scope = anc.doc_order >= range.scope_start && anc.doc_order < range.doc_order_start;
                if named && in_scope && seen_carried.insert((range.source_file_id, anc.id)) {
                    candidates.push((
                        anc.id,
                        anc.element_name.clone().unwrap_or_default(),
                        anc.xml_id.clone(),
                        anc.doc_order,
                        anc.durable_id.clone(),
                        anc.subtree_end,
                    ));
                }
            }
        }
        groups.push((range.sort_index, range.source_file_id, false, candidates));
    }
    if let Some((source_file_id, nodes)) = carried {
        let sort_index = scope.iter().find(|r| r.source_file_id == source_file_id).map(|r| r.sort_index);
        if let Some(sort_index) = sort_index {
            let mut stmt = conn.prepare_cached(
                "SELECT id, element_name, xml_id, doc_order, durable_id, subtree_end FROM nodes WHERE id = ?1",
            )?;
            let mut candidates = Vec::with_capacity(nodes.len());
            for node in nodes {
                candidates.push(stmt.query_row(params![node.0], row)?);
            }
            groups.push((sort_index, source_file_id, true, candidates));
        }
    }

    let spellings = relation_facts::resolve_spellings(conn, &compiled.relation_calls)?;
    for (sort_index, source_file_id, carried_in, candidates) in groups {
        let ids: Vec<NodeId> = candidates.iter().map(|(id, ..)| *id).collect();
        let attrs_by_node = fetch_attributes_bulk(conn, &ids)?;

        // The candidates some row matches, with the rows. Relation facts are gathered for these
        // alone.
        let mut hits: Vec<(Candidate, Vec<usize>)> = Vec::new();
        for candidate in candidates {
            let (node_id, element_name, xml_id, ..) = &candidate;
            let attrs: HashMap<String, String> = attrs_by_node
                .get(node_id)
                .map(|rows| rows.iter().map(|a| (a.name.clone(), a.value.clone())).collect())
                .unwrap_or_default();
            let facts = DtNodeFacts { xml_id: xml_id.as_deref(), attrs: &attrs };
            let mut matched: Vec<usize> = Vec::new();
            for (row_index, row) in compiled.rows.iter().enumerate() {
                if row.picker_element != *element_name {
                    continue;
                }
                // A filter that failed to compile leaves `None`, which matches nothing: the row is
                // inert for this render.
                if row.filter.as_ref().is_some_and(|f| f.matches_all(&facts)) {
                    matched.push(row_index);
                }
            }
            if !matched.is_empty() {
                hits.push((candidate, matched));
            }
        }
        let hit_ids: Vec<NodeId> = hits.iter().map(|((id, ..), _)| *id).collect();
        let mut relations = relation_facts::gather(conn, &compiled.relation_calls, &spellings, &hit_ids)?;

        for ((node_id, element_name, xml_id, doc_order, durable_id, subtree_end), matched) in hits {
            let mut bindings = node_bindings(element_name, xml_id, durable_id, attrs_by_node.get(&node_id));
            bindings.milestones = lookup.before(conn, source_file_id, doc_order)?;
            bindings.relations = Arc::new(relations.remove(&node_id).unwrap_or_default());
            for row_index in matched {
                let target = NodeTarget { node_id, source_file_id, doc_order, subtree_end };
                ordered.push((sort_index, doc_order, row_index, target, bindings.clone(), carried_in));
            }
        }
    }

    ordered.sort_by_key(|(sort_index, doc_order, row_index, ..)| (*sort_index, *doc_order, *row_index));
    Ok(ordered
        .into_iter()
        .map(|(_, _, row_index, target, bindings, carried_in)| Firing { row_index, target, bindings, carried_in })
        .collect())
}

/// The `original_path` of the file owning `node_id`, for `file.name`.
pub fn file_name_of(conn: &impl crate::Reads, node_id: NodeId) -> Result<String, IrError> {
    let conn = crate::handle::conn(conn);
    let path: Option<String> = conn
        .query_row(
            "SELECT sf.original_path FROM nodes n \
             JOIN source_files sf ON sf.id = n.source_file_id \
             WHERE n.id = ?1",
            params![node_id.0],
            |r| r.get(0),
        )
        .ok();
    Ok(path.unwrap_or_default())
}
