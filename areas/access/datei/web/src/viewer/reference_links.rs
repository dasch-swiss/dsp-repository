//! Reference links; the render contract is in `docs/src/datei/viewer.md`.
//!
//! Invariants: one node is one reference wherever it renders, and a page
//! holds an entry when its element opens in a footnote slot's cell, hidden
//! cells included.

use std::cell::RefCell;
use std::collections::hash_map::Entry;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use crate::ir::cross_view::{node_targets_bulk, NodeTarget};
use crate::ir::query::{
    durable_ids_bulk, elements_bulk, fetch_attributes_bulk, nodes_by_xml_id_in_file_of, ref_targets_bulk, RefTarget,
};
use crate::ir::types::{RenderEvent, SourceFileId};
use crate::ir::{IrError, NodeId, ViewId};
use crate::processing::dom_generator_ir::{
    ElementLink, ElementLinkMap, LinkKind, LinkOrPopover, ReferenceForm, ReferenceLink, ResolvedBackLink,
};
use crate::processing::dt_condition::{self, DtConditionEnv, DtNodeBindings, RelationCall, RelationSubject};
use crate::processing::entry_order::Reach;
use crate::processing::references::{
    candidate_rows, CompiledBackLink, CompiledEntry, CompiledLink, CompiledRow, RowCondition,
};
use crate::processing::selector_match::NodeFacts;
use crate::viewer::back_links::{
    candidate_rows_bulk, nameable, referrer_candidates, referrers, OnUnit, Referral, Referrer, Refers,
};
use crate::viewer::carried_query::default_toggle_params;
use crate::viewer::destinations::{destinations_of, fragment, popover_entries, Destination, PagePlace, ViewReads};
use crate::viewer::dt_paint::node_bindings;
use crate::viewer::entity_links::LinkSurface;
use crate::viewer::milestone_stamp::MilestoneLookup;
use crate::viewer::relation_facts::{self, Spellings};
use crate::viewer::table_reads::file_name_of;
use crate::ReadHandle;

/// A text cell: its events and the load markers of its elements.
pub(crate) type CellView<'a> = (&'a [RenderEvent], &'a HashMap<NodeId, Vec<String>>);

/// A text cell walked for references, and whether the page renders it.
pub(crate) struct ReferenceCell<'a> {
    pub(crate) cell: CellView<'a>,
    pub(crate) rendered: bool,
}

/// The stretch of the edition a unit renders. A referrer in it is decided
/// as the unit decides its own references.
pub(crate) enum UnitExtent {
    /// A chunk: `[start, end]` in document order within `file`.
    Chunk { file: SourceFileId, start: i64, end: i64 },
    /// The files a unit over the whole view spans.
    Files(HashSet<SourceFileId>),
}

impl UnitExtent {
    fn holds(&self, target: &NodeTarget) -> bool {
        match self {
            UnitExtent::Chunk { file, start, end } => {
                target.source_file_id == *file && (*start..=*end).contains(&target.doc_order)
            }
            UnitExtent::Files(files) => files.contains(&target.source_file_id),
        }
    }
}

/// The unit a page renders, for its reference links.
pub(crate) struct PageUnit {
    /// Where the page is, for the label of a popover entry on it.
    pub(crate) here: PagePlace,
    pub(crate) extent: UnitExtent,
    /// What the rows' conditions read of the request and the page.
    pub(crate) env: DtConditionEnv,
}

/// The reference links of one page: the view's rows, how the page links
/// into views, what its text cells hold, and what the rows decided so far
/// — every cell asks for its own.
pub struct ReferenceCtx<'a> {
    rows: &'a [CompiledRow],
    surface: Option<&'a LinkSurface>,
    /// Where the page is, for the label of a popover entry on it.
    here: PagePlace,
    /// What the rows' conditions read of the request and the page.
    env: DtConditionEnv,
    /// What the rows' conditions read of the IR beyond their element and
    /// its entry, prepared once for the render.
    reads: ConditionReads,
    /// The nodes the page shows in its text cells: every footnote slot's
    /// cell, hidden ones included, and every other text cell the grid
    /// places.
    in_text_cells: HashSet<NodeId>,
    extent: UnitExtent,
    /// The number of each numbered entry.
    pub(crate) entry_numbers: HashMap<NodeId, usize>,
    /// How the references of the cells walked at build reach each held
    /// entry; an entry none of them reaches is absent.
    pub(crate) reach: HashMap<NodeId, Reach>,
    /// Each entry's back-link: to its first rendered reference whose row
    /// declares one; for an entry without such a reference, to every
    /// element referring to it under a row that declares one, among the
    /// referrers that count in the state the reader is in.
    pub(crate) back_links: HashMap<NodeId, ResolvedBackLink>,
    /// Per element met so far, what the rows decided: `None` for one no
    /// row decides. Only the references of the cells walked at build number
    /// entries and link back; a reference first met in another cell is
    /// numbered only when its entry already is.
    decisions: RefCell<HashMap<NodeId, Option<Decision>>>,
    /// What the page's destinations read of the views.
    view_reads: RefCell<ViewReads>,
}

/// The relation lookups and milestone kinds of every row's condition, the
/// stored spellings of the lookups' elements, and the milestone windows
/// read so far.
struct ConditionReads {
    node_calls: Vec<RelationCall>,
    entry_calls: Vec<RelationCall>,
    spellings: Spellings,
    looks_up_milestones: bool,
    milestones: RefCell<MilestoneLookup>,
}

/// An element with candidate rows.
struct Matched<'e> {
    node: NodeId,
    /// Its [`candidate_rows`].
    rows: Vec<usize>,
    xml_id: Option<&'e str>,
}

/// An element with what each of its candidate rows' lookups yields.
struct Element {
    node: NodeId,
    /// In row order.
    candidates: Vec<Candidate>,
}

/// A candidate row, by index, and the entries its lookup yields for the
/// element.
struct Candidate {
    row: usize,
    targets: Vec<RefTarget>,
}

/// The condition bindings of the elements a conditioned row matches and
/// of the nodes such a row yields as entries.
#[derive(Default)]
struct ConditionBindings {
    nodes: HashMap<NodeId, DtNodeBindings>,
    entries: HashMap<NodeId, DtNodeBindings>,
}

/// The row deciding an element, by index, with the destinations it kept.
struct Decision {
    row: usize,
    /// In the lookup's order; empty for none.
    destinations: Vec<Destination>,
}

impl<'a> ReferenceCtx<'a> {
    /// `footnote_cells` hold the entries; `reference_cells` are walked in
    /// order for the references that number them. Both are the text cells
    /// of the page rendering `unit`.
    pub(crate) fn build(
        conn: &ReadHandle<'_>,
        rows: &'a [CompiledRow],
        surface: Option<&'a LinkSurface>,
        unit: PageUnit,
        footnote_cells: &[CellView<'_>],
        reference_cells: &[ReferenceCell<'_>],
    ) -> Result<Self, IrError> {
        let PageUnit { here, extent, env } = unit;
        let footnote_held: HashSet<NodeId> = footnote_cells.iter().flat_map(|c| opens(c.0)).collect();
        let mut in_text_cells = HashSet::new();
        // The page's elements carrying an `xml:id`.
        let mut named = HashSet::new();
        let page_cells = footnote_cells
            .iter()
            .chain(reference_cells.iter().filter(|c| c.rendered).map(|c| &c.cell));
        for ev in page_cells.flat_map(|(events, _)| *events) {
            if let RenderEvent::Open { node_id, xml_id, .. } = ev {
                in_text_cells.insert(*node_id);
                if xml_id.is_some() {
                    named.insert(*node_id);
                }
            }
        }
        let mut ctx = ReferenceCtx {
            rows,
            surface,
            here,
            env,
            reads: ConditionReads::new(conn, rows)?,
            in_text_cells,
            extent,
            entry_numbers: HashMap::new(),
            reach: HashMap::new(),
            back_links: HashMap::new(),
            decisions: RefCell::default(),
            view_reads: RefCell::default(),
        };

        let mut matched: Vec<Matched<'_>> = Vec::new();
        // The elements whose cell the grid places.
        let mut rendered: HashSet<NodeId> = HashSet::new();
        let mut seen = HashSet::new();
        for ReferenceCell { cell: (events, markers), rendered: cell_rendered } in reference_cells {
            for m in ctx.matched(events, markers) {
                if seen.insert(m.node) {
                    if *cell_rendered {
                        rendered.insert(m.node);
                    }
                    matched.push(m);
                }
            }
        }

        let elements = ctx.decide(conn, &matched)?;
        ctx.reach = ctx.reach_of(&elements, &footnote_held);
        // Each reference whose one destination is a held entry, with its
        // row and that entry, in reference order.
        let entries: Vec<(NodeId, &'a CompiledRow, NodeId)> = {
            let decisions = ctx.decisions.borrow();
            matched
                .iter()
                .filter_map(|m| {
                    let decision = decisions.get(&m.node)?.as_ref()?;
                    match decision.destinations.as_slice() {
                        [Destination::OnPage { node, .. }] if footnote_held.contains(node) => {
                            Some((m.node, &rows[decision.row], *node))
                        }
                        _ => None,
                    }
                })
                .collect()
        };
        for &(_, row, entry) in &entries {
            if matches!(row.link, CompiledLink::Number { .. }) {
                let next = ctx.entry_numbers.len() + 1;
                ctx.entry_numbers.entry(entry).or_insert(next);
            }
        }
        ctx.back_links = ctx.resolve_back_links(conn, &entries, &rendered, &named)?;
        Ok(ctx)
    }

    /// The link of every reference among `events`' opens; `markers` are the
    /// load markers of their elements.
    pub(crate) fn link_map(
        &self,
        conn: &ReadHandle<'_>,
        events: &[RenderEvent],
        markers: &HashMap<NodeId, Vec<String>>,
    ) -> Result<ElementLinkMap, IrError> {
        let fresh: Vec<Matched<'_>> = {
            let known = self.decisions.borrow();
            let mut seen = HashSet::new();
            self.matched(events, markers)
                .into_iter()
                .filter(|m| !known.contains_key(&m.node) && seen.insert(m.node))
                .collect()
        };
        if !fresh.is_empty() {
            self.decide(conn, &fresh)?;
        }
        let decisions = self.decisions.borrow();
        Ok(opens(events)
            .filter_map(|node| {
                let decision = decisions.get(&node)?.as_ref()?;
                Some((node, self.link_of(decision)?))
            })
            .collect())
    }

    /// Each element among `events`' opens with candidate rows, with those
    /// rows and its `xml:id`.
    fn matched<'e>(&self, events: &'e [RenderEvent], markers: &HashMap<NodeId, Vec<String>>) -> Vec<Matched<'e>> {
        let mut out = Vec::new();
        for ev in events {
            let RenderEvent::Open { node_id, name, xml_id, attrs, .. } = ev else {
                continue;
            };
            let facts = NodeFacts::from_open(name, attrs, markers.get(node_id));
            let rows = candidate_rows(self.rows, &facts);
            if !rows.is_empty() {
                out.push(Matched { node: *node_id, rows, xml_id: xml_id.as_deref() });
            }
        }
        out
    }

    /// Records what the rows decide for each of `matched`. Its candidate
    /// rows are tried in order; the first that holds for a destination
    /// decides it, keeping the destinations it holds for. A row without a
    /// condition holds for all; a row with one holds for a destination
    /// when the condition does with the element as its node and the
    /// destination's node as its entry (none for an external one), and a
    /// row without destinations is tested once without an entry. Returns
    /// each of `matched` with its candidate rows' entries.
    fn decide(&self, conn: &ReadHandle<'_>, matched: &[Matched<'_>]) -> Result<Vec<Element>, IrError> {
        let (elements, bindings) = self.bind(conn, matched)?;
        let decided = self.decide_rows(conn, &elements, &bindings, None)?;
        self.decisions.borrow_mut().extend(elements.iter().map(|e| e.node).zip(decided));
        Ok(elements)
    }

    /// How `elements` reach the `held` entries: `Active` for an entry the
    /// deciding row of one of them kept, else `Inactive` for one the lookup
    /// of a pair row yields. A decided element's only pair row is its
    /// deciding row; an undecided element's are all its candidate rows.
    fn reach_of(&self, elements: &[Element], held: &HashSet<NodeId>) -> HashMap<NodeId, Reach> {
        let decisions = self.decisions.borrow();
        let mut reach = HashMap::new();
        for element in elements {
            // A decided element's pairs are its deciding row's; an undecided
            // one's are every candidate's.
            let decision = decisions.get(&element.node).and_then(Option::as_ref);
            let pair_rows = element.candidates.iter().filter(|c| decision.is_none_or(|d| d.row == c.row));
            for target in pair_rows.flat_map(|c| &c.targets) {
                if let RefTarget::Node(node) = target {
                    if held.contains(node) {
                        reach.entry(*node).or_insert(Reach::Inactive);
                    }
                }
            }
            let Some(decision) = decision else {
                continue;
            };
            for destination in &decision.destinations {
                if let Destination::OnPage { node, .. } = destination {
                    if held.contains(node) {
                        reach.insert(*node, Reach::Active);
                    }
                }
            }
        }
        reach
    }

    /// Each of `matched` with its candidate rows' entries — every pointer
    /// token of a `pointer` row; the node an `id_rule` row's rule names in
    /// the element's own file — and the condition bindings the
    /// conditioned rows need.
    fn bind(
        &self,
        conn: &ReadHandle<'_>,
        matched: &[Matched<'_>],
    ) -> Result<(Vec<Element>, ConditionBindings), IrError> {
        let pointers: Vec<NodeId> = matched
            .iter()
            .filter(|m| m.rows.iter().any(|&i| matches!(self.rows[i].entry, CompiledEntry::Pointer)))
            .map(|m| m.node)
            .collect();
        let pointed = ref_targets_bulk(conn, &pointers)?;
        let mut wanted: Vec<(NodeId, String)> = Vec::new();
        for m in matched {
            for &i in &m.rows {
                if let Some(id) = m.xml_id.and_then(|id| self.rows[i].entry.named_id(id)) {
                    wanted.push((m.node, id));
                }
            }
        }
        let named = nodes_by_xml_id_in_file_of(conn, &wanted)?;
        let elements: Vec<Element> = matched
            .iter()
            .map(|m| Element {
                node: m.node,
                candidates: m
                    .rows
                    .iter()
                    .map(|&i| Candidate {
                        row: i,
                        targets: match self.rows[i].entry {
                            CompiledEntry::Pointer => pointed.get(&m.node).cloned().unwrap_or_default(),
                            CompiledEntry::IdRule { .. } => m
                                .xml_id
                                .and_then(|id| self.rows[i].entry.named_id(id))
                                .and_then(|id| named.get(&(m.node, id)))
                                .map(|n| vec![RefTarget::Node(*n)])
                                .unwrap_or_default(),
                        },
                    })
                    .collect(),
            })
            .collect();

        let mut node_subjects: BTreeSet<NodeId> = BTreeSet::new();
        let mut entry_subjects: BTreeSet<NodeId> = BTreeSet::new();
        for element in &elements {
            for c in element.candidates.iter().filter(|c| self.rows[c.row].condition.is_some()) {
                node_subjects.insert(element.node);
                entry_subjects.extend(c.targets.iter().filter_map(|t| match t {
                    RefTarget::Node(n) => Some(*n),
                    RefTarget::External(_) | RefTarget::Unresolved => None,
                }));
            }
        }
        Ok((elements, self.reads.bindings(conn, &node_subjects, &entry_subjects)?))
    }

    /// What decides each of `elements`, in its order: row by row, every
    /// element still undecided tries its next candidate. The conditions
    /// read each element's env in `envs`, or the unit's without them.
    fn decide_rows(
        &self,
        conn: &ReadHandle<'_>,
        elements: &[Element],
        bindings: &ConditionBindings,
        envs: Option<&HashMap<NodeId, DtConditionEnv>>,
    ) -> Result<Vec<Option<Decision>>, IrError> {
        let mut decisions: Vec<Option<Decision>> = elements.iter().map(|_| None).collect();
        let mut pending: Vec<usize> = (0..elements.len()).collect();
        let mut k = 0;
        while !pending.is_empty() {
            let entries = pending
                .iter()
                .map(|&i| (elements[i].node, elements[i].candidates[k].targets.clone()))
                .collect();
            let mut placed = destinations_of(
                conn,
                self.surface,
                &self.here,
                &self.in_text_cells,
                entries,
                &mut self.view_reads.borrow_mut(),
            )?;
            let mut undecided = Vec::new();
            for i in pending {
                let element = &elements[i];
                let row = element.candidates[k].row;
                let found = placed.remove(&element.node).unwrap_or_default();
                let env = envs.map_or(&self.env, |envs| &envs[&element.node]);
                let holds = |condition: &RowCondition, entry: Option<&NodeId>| {
                    condition.compiled.eval_with_entry(
                        env,
                        bindings.nodes.get(&element.node),
                        entry.and_then(|e| bindings.entries.get(e)),
                    )
                };
                let kept: Option<Vec<Destination>> = match &self.rows[row].condition {
                    None => Some(found),
                    Some(condition) if found.is_empty() => holds(condition, None).then_some(found),
                    Some(condition) => {
                        let kept: Vec<Destination> = found
                            .into_iter()
                            .filter(|d| match d {
                                Destination::OnPage { node, .. } | Destination::Unit { node, .. } => {
                                    holds(condition, Some(node))
                                }
                                Destination::External { .. } => holds(condition, None),
                            })
                            .collect();
                        (!kept.is_empty()).then_some(kept)
                    }
                };
                match kept {
                    Some(destinations) => {
                        decisions[i] = Some(Decision { row, destinations });
                    }
                    None if k + 1 < element.candidates.len() => undecided.push(i),
                    None => {}
                }
            }
            pending = undecided;
            k += 1;
        }
        Ok(decisions)
    }

    /// A decided reference's link: to its one destination, numbered when
    /// its row numbers and the destination is a numbered entry, or a
    /// popover listing several; a sign row's link is its sign. `None`
    /// without destinations.
    fn link_of(&self, decision: &Decision) -> Option<ElementLink> {
        let destinations = decision.destinations.as_slice();
        if destinations.is_empty() {
            return None;
        }
        let row = &self.rows[decision.row];
        Some(match &row.link {
            CompiledLink::Sign(sign) => ElementLink::Sign {
                sign: sign.clone(),
                target: self.link_or_popover(destinations),
            },
            CompiledLink::Number { .. } | CompiledLink::Content => match destinations {
                [destination] => {
                    let (href, kind) = link_to(destination);
                    let numbered_at = match &row.link {
                        CompiledLink::Number { at } => Some(*at),
                        CompiledLink::Content | CompiledLink::Sign(_) => None,
                    };
                    let number = match destination {
                        Destination::OnPage { node, .. } => self.entry_numbers.get(node),
                        Destination::Unit { .. } | Destination::External { .. } => None,
                    };
                    let form = match (numbered_at, number) {
                        (Some(at), Some(&n)) => ReferenceForm::Number { n, at },
                        _ => ReferenceForm::Content,
                    };
                    ElementLink::Reference(ReferenceLink { href, kind, form })
                }
                several => ElementLink::Popover(popover_entries(several, &self.here)),
            },
        })
    }

    /// What the unit decided for each referrer among `candidates` it
    /// holds: one decided already, one the page shows, and one in its
    /// extent, which is decided here.
    fn on_unit(&self, conn: &ReadHandle<'_>, candidates: &[Referral]) -> Result<HashMap<NodeId, OnUnit<'a>>, IrError> {
        let mut referrers: Vec<NodeId> = candidates.iter().map(|c| c.referrer).collect();
        referrers.sort_unstable_by_key(|n| n.0);
        referrers.dedup();
        let unknown: Vec<NodeId> = {
            let known = self.decisions.borrow();
            referrers.iter().filter(|n| !known.contains_key(n)).copied().collect()
        };
        let places = node_targets_bulk(conn, &unknown)?;
        let held: Vec<NodeId> = unknown
            .into_iter()
            .filter(|n| self.in_text_cells.contains(n) || places.get(n).is_some_and(|t| self.extent.holds(t)))
            .collect();
        let elements = elements_bulk(conn, &held)?;
        let rows_of = candidate_rows_bulk(conn, self.rows, &elements)?;
        let matched: Vec<Matched<'_>> = elements
            .iter()
            .filter_map(|e| {
                Some(Matched {
                    node: e.node_id,
                    rows: rows_of.get(&e.node_id)?.clone(),
                    xml_id: e.xml_id.as_deref(),
                })
            })
            .collect();
        self.decide(conn, &matched)?;
        let mut decisions = self.decisions.borrow_mut();
        for n in held {
            decisions.entry(n).or_insert(None);
        }
        Ok(referrers
            .into_iter()
            .filter_map(|n| {
                let on_unit = match decisions.get(&n)? {
                    None => OnUnit::Undecided,
                    Some(decision) => OnUnit::Decided {
                        row: &self.rows[decision.row],
                        entries: decision
                            .destinations
                            .iter()
                            .filter_map(|d| match d {
                                Destination::OnPage { node, .. } | Destination::Unit { node, .. } => Some(*node),
                                Destination::External { .. } => None,
                            })
                            .collect(),
                    },
                };
                Some((n, on_unit))
            })
            .collect())
    }

    /// Each entry's back-link: to its first reference, in reference order,
    /// whose row declares one and whose cell renders (`rendered`); for an
    /// entry of the page without one, to every referrer that counts in the
    /// state the reader arrives in ([`referrers`]), taking the back-link of
    /// the first, in node order. `entries` pairs each reference whose one
    /// destination is an entry, with its row, with that entry; `named` are
    /// the page's elements carrying an `xml:id`.
    fn resolve_back_links(
        &self,
        conn: &ReadHandle<'_>,
        entries: &[(NodeId, &'a CompiledRow, NodeId)],
        rendered: &HashSet<NodeId>,
        named: &HashSet<NodeId>,
    ) -> Result<HashMap<NodeId, ResolvedBackLink>, IrError> {
        let linking: Vec<(NodeId, NodeId, &CompiledBackLink)> = entries
            .iter()
            .filter(|(reference, _, _)| rendered.contains(reference))
            .filter_map(|&(reference, row, entry)| Some((reference, entry, row.back_link.as_ref()?)))
            .collect();
        let mut reference_ids: Vec<NodeId> = linking.iter().map(|(r, _, _)| *r).collect();
        reference_ids.sort_unstable_by_key(|n| n.0);
        reference_ids.dedup();
        let durable_ids = durable_ids_bulk(conn, &reference_ids)?;
        let mut targets: HashMap<NodeId, (LinkOrPopover, &CompiledBackLink)> = HashMap::new();
        for (reference, entry, back) in linking {
            let Some(durable_id) = durable_ids.get(&reference) else {
                continue;
            };
            targets.entry(entry).or_insert_with(|| {
                let target = LinkOrPopover::Link { href: fragment(durable_id), kind: LinkKind::Edition };
                (target, back)
            });
        }

        if self.rows.iter().any(|r| r.back_link.is_some()) {
            let unlinked: HashSet<NodeId> = nameable(conn, &self.in_text_cells, named)?
                .into_iter()
                .filter(|n| !targets.contains_key(n))
                .collect();
            let candidates = referrer_candidates(conn, self.rows, &unlinked)?;
            // Without a condition, a referrer's first candidate row decides
            // it in every state, as `referrers` finds on its own.
            let on_unit = if self.rows.iter().any(|r| r.condition.is_some()) {
                self.on_unit(conn, &candidates)?
            } else {
                HashMap::new()
            };
            let found = referrers(conn, self.rows, &candidates, &on_unit)?;
            let referring = found
                .iter()
                .map(|(entry, r)| (*entry, r.iter().map(|r| RefTarget::Node(r.node)).collect()))
                .collect();
            let placed = destinations_of(
                conn,
                self.surface,
                &self.here,
                &self.in_text_cells,
                referring,
                &mut self.view_reads.borrow_mut(),
            )?;

            let decided = self.decide_outside(conn, &found, &placed)?;

            for (entry, destinations) in placed {
                let by_node: HashMap<NodeId, &Referrer> = found[&entry].iter().map(|r| (r.node, r)).collect();
                let mut back = None;
                let mut kept = Vec::new();
                for destination in destinations {
                    let Some((node, other_view)) = arrival(&destination) else {
                        continue;
                    };
                    let Some(referrer) = by_node.get(&node) else {
                        continue;
                    };
                    let row = match &referrer.refers {
                        Refers::Under(row) => Some(*row),
                        Refers::Candidates(_) => decided.get(&(other_view, node, entry)).copied(),
                    };
                    let Some(back_link) = row.and_then(|row| row.back_link.as_ref()) else {
                        continue;
                    };
                    back = back.or(Some(back_link));
                    kept.push(destination);
                }
                if let Some(back) = back {
                    targets.insert(entry, (self.link_or_popover(&kept), back));
                }
            }
        }

        Ok(targets
            .into_iter()
            .map(|(entry, (target, back))| {
                let back_link = ResolvedBackLink {
                    target,
                    at: back.at,
                    text: back.text.clone(),
                    label: back.label.clone(),
                };
                (entry, back_link)
            })
            .collect())
    }

    /// The deciding row of each referrer outside the unit among `found`,
    /// by the view it is reached in at its destinations among `placed`
    /// (`None` for the painted one), the referrer and each entry the row
    /// kept its pair with. The referrer is decided as its own unit decides
    /// it in the state the reader arrives in: in the painted view the
    /// request's, in another view that view's toggles in their default
    /// states; it reads its own file and milestones, and `chunk.index` has
    /// no value for it.
    #[allow(clippy::type_complexity)]
    fn decide_outside(
        &self,
        conn: &ReadHandle<'_>,
        found: &HashMap<NodeId, Vec<Referrer<'a>>>,
        placed: &HashMap<NodeId, Vec<Destination>>,
    ) -> Result<HashMap<(Option<ViewId>, NodeId, NodeId), &'a CompiledRow>, IrError> {
        // The candidate rows of each referrer outside the unit.
        let mut outside: HashMap<NodeId, &[usize]> = HashMap::new();
        for r in found.values().flatten() {
            if let Refers::Candidates(rows) = &r.refers {
                outside.insert(r.node, rows);
            }
        }
        // Per state the reader arrives in (`None` for the painted
        // view's), the referrers outside the unit it reaches.
        let mut arrivals: HashMap<Option<ViewId>, Vec<NodeId>> = HashMap::new();
        for destination in placed.values().flatten() {
            if let Some((node, other_view)) = arrival(destination) {
                if outside.contains_key(&node) {
                    arrivals.entry(other_view).or_default().push(node);
                }
            }
        }
        let mut file_names: HashMap<NodeId, String> = HashMap::new();
        let mut decided: HashMap<(Option<ViewId>, NodeId, NodeId), &'a CompiledRow> = HashMap::new();
        for (other_view, mut nodes) in arrivals {
            nodes.sort_unstable_by_key(|n| n.0);
            nodes.dedup();
            // Another view's parameters: its toggles in their default states.
            let params = match other_view {
                None => Arc::clone(&self.env.params),
                Some(view) => default_toggle_params(conn, view)?.0,
            };
            let elements = elements_bulk(conn, &nodes)?;
            let mut envs: HashMap<NodeId, DtConditionEnv> = HashMap::new();
            for e in &elements {
                let file_name = match file_names.entry(e.node_id) {
                    Entry::Occupied(held) => held.get().clone(),
                    Entry::Vacant(slot) => slot.insert(file_name_of(conn, e.node_id)?).clone(),
                };
                envs.insert(
                    e.node_id,
                    DtConditionEnv {
                        chunk_index: None,
                        file_name: Some(file_name),
                        params: Arc::clone(&params),
                    },
                );
            }
            let matched: Vec<Matched<'_>> = elements
                .iter()
                .map(|e| Matched {
                    node: e.node_id,
                    rows: outside[&e.node_id].to_vec(),
                    xml_id: e.xml_id.as_deref(),
                })
                .collect();
            let (bound, bindings) = self.bind(conn, &matched)?;
            let decisions = self.decide_rows(conn, &bound, &bindings, Some(&envs))?;
            for (element, decision) in bound.iter().zip(decisions) {
                let Some(decision) = decision else {
                    continue;
                };
                for destination in &decision.destinations {
                    if let Destination::OnPage { node, .. } | Destination::Unit { node, .. } = destination {
                        decided.insert((other_view, element.node, *node), &self.rows[decision.row]);
                    }
                }
            }
        }
        Ok(decided)
    }

    /// What links to `destinations`: the one, or the popover of several.
    fn link_or_popover(&self, destinations: &[Destination]) -> LinkOrPopover {
        match destinations {
            [destination] => {
                let (href, kind) = link_to(destination);
                LinkOrPopover::Link { href, kind }
            }
            several => LinkOrPopover::Popover(popover_entries(several, &self.here)),
        }
    }
}

impl ConditionReads {
    /// Of every row's condition.
    fn new(conn: &ReadHandle<'_>, rows: &[CompiledRow]) -> Result<Self, IrError> {
        let sources: Vec<&str> = rows
            .iter()
            .filter_map(|r| r.condition.as_ref())
            .map(|c| c.source.as_str())
            .collect();
        let node_calls = relation_facts::subject_relation_calls(RelationSubject::Node, sources.iter().copied());
        let entry_calls = relation_facts::subject_relation_calls(RelationSubject::Entry, sources.iter().copied());
        let spellings =
            relation_facts::resolve_spellings(conn, &[node_calls.as_slice(), entry_calls.as_slice()].concat())?;
        let kinds: Vec<String> = sources.iter().flat_map(|s| dt_condition::milestone_kinds(s)).collect();
        Ok(ConditionReads {
            node_calls,
            entry_calls,
            spellings,
            looks_up_milestones: !kinds.is_empty(),
            milestones: RefCell::new(MilestoneLookup::new(kinds)),
        })
    }

    /// The bindings of each of `nodes` as a node, with its milestones and
    /// node relations, and of each of `entries` as an entry, with its
    /// entry relations.
    fn bindings(
        &self,
        conn: &ReadHandle<'_>,
        nodes: &BTreeSet<NodeId>,
        entries: &BTreeSet<NodeId>,
    ) -> Result<ConditionBindings, IrError> {
        let mut out = ConditionBindings::default();
        let subjects: Vec<NodeId> = nodes.union(entries).copied().collect();
        if subjects.is_empty() {
            return Ok(out);
        }
        let node_ids: Vec<NodeId> = nodes.iter().copied().collect();
        let entry_ids: Vec<NodeId> = entries.iter().copied().collect();
        let mut node_relations = relation_facts::gather(conn, &self.node_calls, &self.spellings, &node_ids)?;
        let mut entry_relations = relation_facts::gather(conn, &self.entry_calls, &self.spellings, &entry_ids)?;
        let places = if self.looks_up_milestones {
            node_targets_bulk(conn, &node_ids)?
        } else {
            HashMap::new()
        };
        let mut milestones = self.milestones.borrow_mut();
        milestones.cover(places.values().map(|t| (t.source_file_id, t.doc_order, t.doc_order)));
        let attrs = fetch_attributes_bulk(conn, &subjects)?;
        let durable_ids = durable_ids_bulk(conn, &subjects)?;
        for element in elements_bulk(conn, &subjects)? {
            let n = element.node_id;
            let base = node_bindings(element.name, element.xml_id, durable_ids.get(&n).cloned(), attrs.get(&n));
            if entries.contains(&n) {
                let mut bindings = base.clone();
                bindings.relations = Arc::new(entry_relations.remove(&n).unwrap_or_default());
                out.entries.insert(n, bindings);
            }
            if nodes.contains(&n) {
                let mut bindings = base;
                if let Some(place) = places.get(&n) {
                    bindings.milestones = milestones.before(conn, place.source_file_id, place.doc_order)?;
                }
                bindings.relations = Arc::new(node_relations.remove(&n).unwrap_or_default());
                out.nodes.insert(n, bindings);
            }
        }
        Ok(out)
    }
}

/// The referrer `destination` leads to, and the view it is in when that
/// is another than the painted one; `None` for an external destination.
fn arrival(destination: &Destination) -> Option<(NodeId, Option<ViewId>)> {
    match destination {
        Destination::Unit { node, view, same_view: false, .. } => Some((*node, Some(*view))),
        Destination::OnPage { node, .. } | Destination::Unit { node, .. } => Some((*node, None)),
        Destination::External { .. } => None,
    }
}

/// The address of `destination` and where it leads.
fn link_to(destination: &Destination) -> (String, LinkKind) {
    match destination {
        Destination::OnPage { href, .. } | Destination::Unit { href, .. } => (href.clone(), LinkKind::Edition),
        Destination::External { url, kind } => (url.clone(), *kind),
    }
}

/// The node of every `Open` among `events`.
fn opens(events: &[RenderEvent]) -> impl Iterator<Item = NodeId> + '_ {
    events.iter().filter_map(|ev| match ev {
        RenderEvent::Open { node_id, .. } => Some(*node_id),
        _ => None,
    })
}
