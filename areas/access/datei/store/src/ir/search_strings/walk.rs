//! The IR walk behind `for_each_search_string`. The semantics (scope,
//! rules, whitespace, segments, units, anchors) are in
//! `docs/src/datei/search-index.md`; the implementation:
//!
//! - `run` resolves the view's units and files, then reads each file into a `FileTree` (one node
//!   query, one attribute query) and its units, walks it and drops it before the next.
//! - `Walker::visit_element` applies an element's rule; `children` walks an element's content
//!   inside its frame, `visit_variants` a `variants` element's readings.
//! - `Walker::seqs` holds the open segment's items, then one entry per reading under construction;
//!   `close_segment` enumerates the readings and tokenizes each into a search string.
//! - `pending` marks a unit boundary inside the open segment; the segment closes at the next token
//!   boundary.
//!
//!   The IR walk behind `for_each_search_string`. The semantics (scope,
//!   rules, whitespace, segments, units, anchors) are in
//!   `docs/src/datei/search-index.md`; the implementation:
//!
//! - `run` resolves the view's units and files, then reads each file into a `FileTree` (one node
//!   query, one attribute query) and its units, walks it and drops it before the next.
//! - `Walker::visit_element` applies an element's rule; `children` walks an element's content
//!   inside its frame, `visit_variants` a `variants` element's readings.
//! - `Walker::seqs` holds the open segment's items, then one entry per reading under construction;
//!   `close_segment` enumerates the readings and tokenizes each into a search string.
//! - `pending` marks a unit boundary inside the open segment; the segment closes at the next token
//!   boundary.

use std::collections::{BTreeSet, HashMap, HashSet};

use datei_core::config::realisation::PlaceKind;
use datei_core::processing::realisation::{self, Declaration, Parent};
use rusqlite::{Connection, ToSql};

use super::ancestors::AncestorSets;
use super::chars::{self, CharClass, CharClasses, Flat, Target};
use super::forms::Substitutions;
use super::readings::{self, Item, Piece, Point};
use super::windows::{self, WindowSets};
use super::{ReadingLabel, ReadingRole, SearchString, Span, Token, READINGS_CAP};
use crate::ir::db::IrDb;
use crate::ir::error::IrError;
use crate::ir::search_profile::{select_rule, ChildRole, InnerWhitespace, Role, Rule, RuleKind, SearchProfile, Trim};
use crate::ir::types::{NodeId, SourceFileId, ViewId};
use crate::ir::view_config::{self, Chunking, UnitModel};
use crate::ir::view_files::{self, ViewFileKind};

// The TEI structure that scopes the index: the children of `text`. These
// are the only element names the engine knows.
const TEXT: &str = "text";
const FRONT: &str = "front";
const BODY: &str = "body";
const BACK: &str = "back";

/// The attribute every reading label reads.
const WIT: &str = "wit";

/// Walks `view` (or its one bound file `only`) and calls `f` with every
/// search string; a `file_driven` view's window sets are interned into
/// `window_sets`. Returns the anchor in effect where the walk reaches the
/// node `target`; `None` when it reaches it in loose text or not at all.
#[allow(clippy::too_many_arguments)]
pub(super) fn run(
    conn: &Connection,
    view: ViewId,
    profile: &SearchProfile,
    only: Option<SourceFileId>,
    target: Option<NodeId>,
    sets: &mut AncestorSets,
    window_sets: &mut WindowSets,
    f: &mut dyn FnMut(&SearchString<'_>) -> Result<(), IrError>,
) -> Result<Option<NodeId>, IrError> {
    let model = view_config::resolve_unit_model(conn, view)?;
    let split = matches!(view_config::resolve_chunking(conn, view)?, Chunking::Split);
    let mut chunks = match model {
        UnitModel::Chunks => load_chunks(conn, view)?,
        UnitModel::Whole | UnitModel::DrivenWindows => HashMap::new(),
    };
    let files: Vec<SourceFileId> = view_files::list_bindings(conn, view)?
        .into_iter()
        .filter(|b| b.kind == ViewFileKind::Tei)
        .filter(|b| only.is_none_or(|sf| sf == b.source_file_id))
        .map(|b| b.source_file_id)
        .collect();

    let declaration = realisation::analyse(&IrDb::get_search_realisations_in_conn(conn)?);
    let mut decl_elements: HashSet<&str> = HashSet::new();
    let mut rules: HashMap<&str, Vec<&Rule>> = HashMap::new();
    let mut attr_names: BTreeSet<&str> = BTreeSet::from([WIT]);
    for place in declaration.realisations.iter().flat_map(|r| r.places()) {
        decl_elements.insert(place.element().as_str());
        if let PlaceKind::Value { attribute } = place.kind() {
            attr_names.insert(attribute.as_str());
        }
    }
    for r in &profile.rule {
        rules.entry(r.element.as_str()).or_default().push(r);
        attr_names.extend(r.attr.as_ref().map(|a| a.name.as_str()));
        attr_names.extend(r.qualifier.as_deref());
        attr_names.extend(r.normalized_from.as_deref());
    }
    let attr_query = format!(
        "SELECT a.node_id, a.name, a.value \
         FROM nodes n INDEXED BY idx_nodes_source_doc_order \
         JOIN attributes a ON a.node_id = n.id \
         WHERE n.source_file_id = ?1 AND a.name IN ({})",
        vec!["?"; attr_names.len()].join(", ")
    );
    let mut w = Walker {
        view,
        classes: CharClasses::new(&profile.chars),
        substitutions: Substitutions::new(&profile.substitution),
        rules,
        decl: &declaration,
        decl_elements,
        segment_names: view_config::resolve_search_segment_elements(conn, view)?.into_iter().collect(),
        sets,
        window_sets,
        f,
        seq: 0,
        target,
        target_anchor: None,
        sf: SourceFileId(0),
        units: Units::Whole,
        split,
        frames: Vec::new(),
        ancestor_counts: HashMap::new(),
        anchors: Vec::new(),
        seqs: vec![Vec::new()],
        mode: Target::Both,
        open_value: None,
        values: Vec::new(),
        labels: Vec::new(),
        seg_unit: 0,
        seg_kept: false,
        last_unit: 0,
        cur_unit: 0,
        pending: false,
        skip_ws_before: false,
        strip_leading: false,
    };
    for sf in files {
        let tree = load_file(conn, sf, &attr_query, &attr_names)?;
        w.sf = sf;
        w.units = match model {
            UnitModel::Whole => Units::Whole,
            UnitModel::Chunks => Units::Chunks(chunks.remove(&sf.0).unwrap_or_default()),
            UnitModel::DrivenWindows => Units::Windows(windows::load_file(conn, view, sf, w.window_sets)?),
        };
        w.skip_ws_before = false;
        let top = Ctx { scope: None, formatting: false };
        for &root in &tree.roots {
            w.visit(&tree, root, top)?;
        }
        w.close_segment(&tree)?;
    }
    Ok(w.target_anchor)
}

/// One `route_map` chunk of a file: `[start, end]` in doc order.
struct Chunk {
    start: i64,
    end: i64,
    idx: i64,
    /// The innermost earlier chunk that contains this one.
    parent: Option<usize>,
}

/// The units of the file being walked.
enum Units {
    /// The view is one whole unit, 0.
    Whole,
    /// The file's chunks sorted by start. Chunks nest or are disjoint.
    Chunks(Vec<Chunk>),
    /// From each `doc_order` until the next, the window set id; `None`
    /// for no window.
    Windows(Vec<(i64, Option<i64>)>),
}

/// Per file, the chunks sorted by start. Chunks nest or are disjoint.
fn load_chunks(conn: &Connection, view: ViewId) -> Result<HashMap<i64, Vec<Chunk>>, IrError> {
    let mut stmt = conn.prepare(
        "SELECT n.source_file_id, n.doc_order, rm.doc_order_end, rm.chunk_idx \
         FROM route_map rm JOIN nodes n ON n.id = rm.root_node_id \
         WHERE rm.view_id = ?1 ORDER BY rm.chunk_idx",
    )?;
    let mut out: HashMap<i64, Vec<Chunk>> = HashMap::new();
    let mut rows = stmt.query([view.0])?;
    while let Some(r) = rows.next()? {
        out.entry(r.get(0)?).or_default().push(Chunk {
            start: r.get(1)?,
            end: r.get(2)?,
            idx: r.get(3)?,
            parent: None,
        });
    }
    for list in out.values_mut() {
        list.sort_by_key(|c| c.start);
        let mut open: Vec<usize> = Vec::new();
        for i in 0..list.len() {
            while open.last().is_some_and(|&o| list[o].end < list[i].start) {
                open.pop();
            }
            list[i].parent = open.last().copied();
            open.push(i);
        }
    }
    Ok(out)
}

struct Node {
    id: i64,
    doc_order: i64,
    /// `None` for a text node.
    name: Option<String>,
    text: String,
    ws_before: bool,
    ws_trailing: bool,
    attrs: Vec<(String, String)>,
    children: Vec<usize>,
}

impl Node {
    fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }
}

struct FileTree {
    nodes: Vec<Node>,
    roots: Vec<usize>,
}

/// Reads file `sf`; of the attributes, only those named in `attr_names`.
fn load_file(
    conn: &Connection,
    sf: SourceFileId,
    attr_query: &str,
    attr_names: &BTreeSet<&str>,
) -> Result<FileTree, IrError> {
    let mut stmt = conn.prepare_cached(
        "SELECT id, parent_id, doc_order, kind, element_name, text_value, ws_before, ws_trailing \
         FROM nodes INDEXED BY idx_nodes_source_doc_order \
         WHERE source_file_id = ?1 ORDER BY doc_order",
    )?;
    let mut nodes: Vec<Node> = Vec::new();
    let mut roots = Vec::new();
    let mut index: HashMap<i64, usize> = HashMap::new();
    let mut rows = stmt.query([sf.0])?;
    while let Some(r) = rows.next()? {
        let id: i64 = r.get(0)?;
        let parent: Option<i64> = r.get(1)?;
        let kind: String = r.get(3)?;
        let name = if kind == "element" {
            Some(r.get::<_, Option<String>>(4)?.unwrap_or_default())
        } else {
            None
        };
        let at = nodes.len();
        nodes.push(Node {
            id,
            doc_order: r.get(2)?,
            name,
            text: r.get::<_, Option<String>>(5)?.unwrap_or_default(),
            ws_before: crate::ir::types::get_gap(r, 6)?.is_boundary(),
            ws_trailing: crate::ir::types::get_gap(r, 7)?.is_boundary(),
            attrs: Vec::new(),
            children: Vec::new(),
        });
        index.insert(id, at);
        match parent.and_then(|p| index.get(&p)) {
            Some(&p) => nodes[p].children.push(at),
            None => roots.push(at),
        }
    }
    let mut stmt = conn.prepare_cached(attr_query)?;
    let mut params: Vec<&dyn ToSql> = vec![&sf.0];
    params.extend(attr_names.iter().map(|n| n as &dyn ToSql));
    let mut rows = stmt.query(params.as_slice())?;
    while let Some(r) = rows.next()? {
        if let Some(&at) = index.get(&r.get::<_, i64>(0)?) {
            nodes[at].attrs.push((r.get(1)?, r.get(2)?));
        }
    }
    Ok(FileTree { nodes, roots })
}

/// Shortens the text piece ending `seq` to its first `keep(text)` bytes,
/// dropping the piece when nothing remains.
fn shrink_last_text(seq: &mut Vec<Item>, t: &FileTree, keep: impl FnOnce(&str) -> usize) {
    if let Some(Item::Leaf(Piece::Text { node, start, end, .. })) = seq.last_mut() {
        *end = *start + keep(&t.nodes[*node].text[*start..*end]);
        if start == end {
            seq.pop();
        }
    }
}

/// How an element carries its forms in the declaration.
#[derive(Default)]
struct Declared {
    route: Option<Route>,
    /// The first value place whose attribute the element carries.
    value: Option<DeclaredValue>,
    /// The element hosts a value place; the profile's `normalized_from`
    /// does not apply.
    has_value_place: bool,
}

enum Route {
    /// The form children of a pair place, each with whether diplomatic
    /// search finds it.
    Pair(Vec<(String, bool)>),
    /// An optional place; `found` is whether diplomatic search finds the
    /// element's own level.
    Optional { found: bool },
}

struct DeclaredValue {
    attribute: String,
    /// Diplomatic search finds the content (`text` level).
    content: bool,
    /// Diplomatic search finds the attribute's value.
    value: bool,
}

/// An element's attribute value that stands for its content in one
/// sequence, and where the content and the value go.
#[derive(Clone, Copy)]
struct ValuePlace<'a> {
    text: &'a str,
    content: Target,
    /// `None`: the value enters no sequence.
    value: Option<Target>,
}

/// The target of text inside a region read as `inner` within one read as
/// `outer`; `None` when no sequence reads it.
fn meet(outer: Target, inner: Target) -> Option<Target> {
    match (outer, inner) {
        (Target::Both, t) | (t, Target::Both) => Some(t),
        (a, b) if a == b => Some(a),
        _ => None,
    }
}

/// The attribute value an element gives in place of its content: from its
/// declared value place, else from its profile rule's `normalized_from`.
fn value_place<'a>(declared: &Declared, rule: Option<&Rule>, node: &'a Node) -> Option<ValuePlace<'a>> {
    if let Some(d) = &declared.value {
        return Some(ValuePlace {
            text: node.attr(&d.attribute)?,
            content: if d.content {
                Target::SourceOnly
            } else {
                Target::NormalizedOnly
            },
            value: match (d.content, d.value) {
                (true, true) => Some(Target::Both),
                (true, false) => Some(Target::NormalizedOnly),
                (false, true) => Some(Target::SourceOnly),
                (false, false) => None,
            },
        });
    }
    if declared.has_value_place {
        return None;
    }
    Some(ValuePlace {
        text: node.attr(rule?.normalized_from.as_deref()?)?,
        content: Target::SourceOnly,
        value: Some(Target::NormalizedOnly),
    })
}

struct Frame {
    node: usize,
    name_atom: u32,
    qualifier_atom: Option<u32>,
    /// The ancestor set of text directly inside this element.
    set: Option<u32>,
}

/// What a node inherits from its parent.
#[derive(Clone, Copy)]
struct Ctx {
    /// `Some(true)` inside `front`/`body`, `Some(false)` inside `back`.
    scope: Option<bool>,
    /// The parent's rule says `inner_whitespace = formatting`.
    formatting: bool,
}

struct Walker<'p, 's> {
    view: ViewId,
    classes: CharClasses,
    substitutions: Substitutions,
    rules: HashMap<&'p str, Vec<&'p Rule>>,
    decl: &'p Declaration,
    /// The elements that host a place of `decl`.
    decl_elements: HashSet<&'p str>,
    segment_names: HashSet<String>,
    sets: &'s mut AncestorSets,
    window_sets: &'s mut WindowSets,
    f: &'s mut dyn FnMut(&SearchString<'_>) -> Result<(), IrError>,
    /// The next segment's `segment_seq`.
    seq: u32,
    target: Option<NodeId>,
    /// The anchor in effect where the walk reached `target`.
    target_anchor: Option<NodeId>,

    sf: SourceFileId,
    units: Units,
    /// The view splits its files: an element is placed at its first leaf
    /// (see `ir::presence`), not its start tag.
    split: bool,
    frames: Vec<Frame>,
    /// Open elements per name atom, for ancestor predicates.
    ancestor_counts: HashMap<u32, u32>,
    /// Open segment elements, innermost last.
    anchors: Vec<NodeId>,
    /// The segment's items, then one entry per reading under construction.
    seqs: Vec<Vec<Item>>,
    /// The target of the text pieces pushed now: the sequences the form
    /// being walked enters.
    mode: Target,
    /// While such an element's content is walked inside the open segment,
    /// the index in `values` of the element's value: the source text nodes
    /// pushed so far are its spans.
    open_value: Option<usize>,
    /// The values of the open segment's `Piece::Value` pieces, with the
    /// source text each stands for.
    values: Vec<(String, Vec<Span>, Target)>,
    /// Reading labels per point id of the open segment.
    labels: Vec<Vec<ReadingLabel>>,
    seg_unit: i64,
    /// The open segment holds a character the tokenizer keeps; until then
    /// its unit follows the flow.
    seg_kept: bool,
    /// The unit of the open segment's last character.
    last_unit: i64,
    cur_unit: i64,
    /// A unit boundary lies inside the open segment. Set only outside
    /// variant points: opening a point closes the segment first.
    pending: bool,
    /// The next node's `ws_before` is no boundary (`trim` after).
    skip_ws_before: bool,
    /// The next node, if text, loses its leading whitespace (`trim` after).
    strip_leading: bool,
}

impl<'p> Walker<'p, '_> {
    fn visit(&mut self, t: &FileTree, idx: usize, ctx: Ctx) -> Result<(), IrError> {
        if t.nodes[idx].name.is_some() {
            self.visit_element(t, idx, ctx)
        } else {
            self.visit_text(t, idx, ctx)
        }
    }

    /// Inside a variant point.
    fn in_point(&self) -> bool {
        self.seqs.len() > 1
    }

    /// The unit of `doc_order`: for chunks, the containing chunk with the
    /// greatest start — the last chunk starting at or before `doc_order`,
    /// or the innermost chunk around it; for windows, its window set.
    fn unit_of(&self, doc_order: i64) -> Option<i64> {
        match &self.units {
            Units::Whole => Some(0),
            Units::Windows(list) => {
                let at = list.partition_point(|&(start, _)| start <= doc_order);
                at.checked_sub(1).and_then(|i| list[i].1)
            }
            Units::Chunks(list) => {
                let mut at = list.partition_point(|c| c.start <= doc_order).checked_sub(1);
                while let Some(i) = at {
                    if list[i].end >= doc_order {
                        return Some(list[i].idx);
                    }
                    at = list[i].parent;
                }
                None
            }
        }
    }

    /// Whether the node is indexed; outside variant points also records
    /// its unit. `doc_order` is a text node's own, an element's first
    /// leaf's.
    fn enter(&mut self, doc_order: i64, scope: Option<bool>) -> bool {
        if scope != Some(true) {
            return false;
        }
        if self.in_point() {
            return true;
        }
        let Some(unit) = self.unit_of(doc_order) else {
            return false;
        };
        self.cur_unit = unit;
        self.pending |= !self.seqs[0].is_empty() && unit != self.seg_unit;
        true
    }

    fn reached(&mut self, node: NodeId) {
        if self.target == Some(node) {
            self.target_anchor = self.anchors.last().copied();
        }
    }

    /// Closes the segment for a pending unit boundary when the flow sits at
    /// a token boundary: after a break, or after a separator or standalone
    /// character.
    fn settle_pending(&mut self, t: &FileTree) -> Result<(), IrError> {
        if !self.pending {
            return Ok(());
        }
        // A value piece follows the content it replaces, so the boundary is
        // the content's.
        let last = self.seqs[0]
            .iter()
            .rev()
            .find(|i| !matches!(i, Item::Leaf(Piece::Value { .. })));
        let at_boundary = match last {
            None | Some(Item::Leaf(Piece::Break | Piece::Value { .. })) => true,
            Some(Item::Leaf(Piece::Text { node, start, end, .. })) => t.nodes[*node].text[*start..*end]
                .chars()
                .rev()
                .map(|c| self.classes.classify(c))
                .find(|&class| class != CharClass::Strip)
                .is_some_and(|class| class != CharClass::Word),
            Some(Item::Point(_)) => false,
        };
        if at_boundary {
            self.close_segment(t)?;
        }
        Ok(())
    }

    fn visit_text(&mut self, t: &FileTree, idx: usize, ctx: Ctx) -> Result<(), IrError> {
        let skip_ws = std::mem::take(&mut self.skip_ws_before);
        let node = &t.nodes[idx];
        let before = (self.pending, self.cur_unit);
        if !self.enter(node.doc_order, ctx.scope) {
            if self.in_point() {
                return Ok(());
            }
            if ctx.scope == Some(true) {
                self.note_outside(&node.text);
            }
            return self.close_segment(t);
        }
        self.reached(NodeId(node.id));
        if ctx.formatting && node.text.chars().all(char::is_whitespace) {
            // Contributes nothing, so it is no unit boundary.
            (self.pending, self.cur_unit) = before;
            return Ok(());
        }
        self.settle_pending(t)?;
        if node.ws_before && !ctx.formatting && !skip_ws {
            self.push_break(t)?;
        }
        self.push_text(t, idx)
    }

    fn visit_element(&mut self, t: &FileTree, idx: usize, ctx: Ctx) -> Result<(), IrError> {
        let skip_ws = std::mem::take(&mut self.skip_ws_before);
        self.strip_leading = false;
        let node = &t.nodes[idx];
        let name = node.name.as_deref().unwrap_or_default();
        let parent_is_text = self
            .frames
            .last()
            .is_some_and(|f| t.nodes[f.node].name.as_deref() == Some(TEXT));
        let scope = if parent_is_text && matches!(name, FRONT | BODY | BACK) {
            Some(name != BACK)
        } else {
            ctx.scope
        };
        let before = (self.pending, self.cur_unit);
        let mut at = node;
        if self.split {
            // Rule-blind: the first leaf by tree position, indexed or not.
            while let Some(&child) = at.children.first() {
                at = &t.nodes[child];
            }
        }
        if !self.enter(at.doc_order, scope) {
            if self.in_point() {
                return Ok(());
            }
            self.close_segment(t)?;
            if scope == Some(true) {
                return self.visit_unitless(t, idx);
            }
            let inner = Ctx { scope, formatting: false };
            self.children(t, idx, None, inner, false, None)?;
            return self.close_segment(t);
        }

        let rule = self.rule_for(t, idx);
        let kind = rule.map_or(RuleKind::Join, |r| r.kind);
        if kind == RuleKind::Omit {
            // Contributes nothing, so it is no unit boundary.
            (self.pending, self.cur_unit) = before;
        }
        let trim = rule.and_then(|r| r.trim);
        let trim_before = matches!(trim, Some(Trim::Before | Trim::Both));
        let trim_after = matches!(trim, Some(Trim::After | Trim::Both));
        let formatting = rule.is_some_and(|r| r.inner_whitespace == Some(InnerWhitespace::Formatting));
        let qualifier = rule
            .and_then(|r| r.qualifier.as_deref())
            .and_then(|q| node.attr(q).map(|v| format!("{name}@{q}={v}")));
        let declared = self.declared(t, idx);
        let value = value_place(&declared, rule, node);
        let is_segment = !self.in_point() && self.segment_names.contains(name);

        if trim_before {
            if let Some(seq) = self.seqs.last_mut() {
                shrink_last_text(seq, t, |s| s.trim_end_matches(char::is_whitespace).len());
            }
        }
        if is_segment {
            // The anchor is identity only; the segment's unit is its first
            // item's.
            self.close_segment(t)?;
            self.anchors.push(NodeId(node.id));
        }
        self.reached(NodeId(node.id));
        if node.ws_before && !ctx.formatting && !skip_ws && !trim_before {
            self.push_break(t)?;
        }
        if kind == RuleKind::Join && node.children.is_empty() {
            let classes = &self.classes;
            if let Some(seq) = self.seqs.last_mut() {
                shrink_last_text(seq, t, |s| s.strip_suffix(|c| classes.is_join_hyphen(c)).unwrap_or(s).len());
            }
        }
        self.settle_pending(t)?;

        let inner = Ctx { scope, formatting };
        match (kind, declared.route.as_ref()) {
            (RuleKind::Omit, _) => {}
            (_, Some(Route::Pair(forms))) => self.visit_pair(t, idx, forms, qualifier, formatting, scope)?,
            (_, Some(&Route::Optional { found })) => {
                let split = kind == RuleKind::Split;
                if split {
                    self.push_break(t)?;
                }
                self.visit_optional(t, idx, qualifier, inner, !formatting, value, found)?;
                if split {
                    self.push_break(t)?;
                }
            }
            (RuleKind::Join, None) => self.children(t, idx, qualifier, inner, !formatting, value)?,
            (RuleKind::Split, None) => {
                self.push_break(t)?;
                self.children(t, idx, qualifier, inner, !formatting, value)?;
                self.push_break(t)?;
            }
            (RuleKind::Variants, None) => {
                let roles = rule.map_or(&[][..], |r| &r.children);
                self.visit_variants(t, idx, roles, qualifier, formatting, scope)?;
            }
            (RuleKind::Optional, None) => {
                self.visit_optional(t, idx, qualifier, inner, !formatting, value, true)?;
            }
        }
        if is_segment {
            self.close_segment(t)?;
            self.anchors.pop();
        }
        if trim_after {
            self.skip_ws_before = true;
            self.strip_leading = true;
        }
        Ok(())
    }

    /// An element in scope that lies in no unit, with units inside it: it
    /// keeps its rule for them. A variant point belongs to the unit where
    /// it is placed, so one placed in no unit is not indexed.
    fn visit_unitless(&mut self, t: &FileTree, idx: usize) -> Result<(), IrError> {
        let node = &t.nodes[idx];
        let name = node.name.as_deref().unwrap_or_default();
        let rule = self.rule_for(t, idx);
        let declared = self.declared(t, idx);
        match rule.map_or(RuleKind::Join, |r| r.kind) {
            RuleKind::Omit => return Ok(()),
            _ if declared.route.is_some() => {
                self.note_outside_subtree(t, idx);
                return Ok(());
            }
            RuleKind::Variants | RuleKind::Optional => {
                self.note_outside_subtree(t, idx);
                return Ok(());
            }
            RuleKind::Join | RuleKind::Split => {}
        }
        let formatting = rule.is_some_and(|r| r.inner_whitespace == Some(InnerWhitespace::Formatting));
        let qualifier = rule
            .and_then(|r| r.qualifier.as_deref())
            .and_then(|q| node.attr(q).map(|v| format!("{name}@{q}={v}")));
        let is_segment = self.segment_names.contains(name);
        if is_segment {
            self.anchors.push(NodeId(node.id));
        }
        self.reached(NodeId(node.id));
        let inner = Ctx { scope: Some(true), formatting };
        self.children(t, idx, qualifier, inner, false, value_place(&declared, rule, node))?;
        self.close_segment(t)?;
        if is_segment {
            self.anchors.pop();
        }
        Ok(())
    }

    /// Counts `text` as lying in no window when it holds a character that
    /// makes a token.
    fn note_outside(&mut self, text: &str) {
        if matches!(self.units, Units::Windows(_))
            && text
                .chars()
                .any(|c| matches!(self.classes.classify(c), CharClass::Word | CharClass::Standalone))
        {
            self.window_sets.note_outside();
        }
    }

    /// [`Self::note_outside`] for every text node under element `idx`.
    fn note_outside_subtree(&mut self, t: &FileTree, idx: usize) {
        for &c in &t.nodes[idx].children {
            if t.nodes[c].name.is_some() {
                self.note_outside_subtree(t, c);
            } else {
                self.note_outside(&t.nodes[c].text);
            }
        }
    }

    /// Walks the children of element `idx` inside its frame; with
    /// `trailing`, its `ws_trailing` is a break.
    ///
    /// With `value` (the element hosts a value place, or its rule has
    /// `normalized_from`, and the element carries the attribute) the content
    /// goes to the sequences `value.content` names, and the value enters
    /// `value.value` at the element's start, standing for the text nodes of
    /// the content that lie in the same segment as the value. The value
    /// gives nothing when it is empty or when no such text node exists:
    /// there is no source text for a hit on the value to be placed or
    /// marked on. Inside a form read by one sequence only, or inside an
    /// element with a value, a nested element's value is not used.
    fn children(
        &mut self,
        t: &FileTree,
        idx: usize,
        qualifier: Option<String>,
        inner: Ctx,
        trailing: bool,
        value: Option<ValuePlace<'_>>,
    ) -> Result<(), IrError> {
        self.push_frame(t, idx, qualifier);
        let value = value.filter(|_| self.mode == Target::Both);
        let outer_mode = value.map(|v| std::mem::replace(&mut self.mode, v.content));
        if let Some((text, target)) = value
            .and_then(|v| v.value.map(|target| (v.text, target)))
            .filter(|(v, _)| !v.is_empty())
        {
            self.values.push((text.to_string(), Vec::new(), target));
            let id = self.values.len() - 1;
            self.open_value = Some(id);
            self.push_item(Item::Leaf(Piece::Value { id }));
        }
        for &c in &t.nodes[idx].children {
            self.visit(t, c, inner)?;
        }
        if let Some(mode) = outer_mode {
            self.mode = mode;
            self.open_value = None;
        }
        self.pop_frame();
        if trailing && t.nodes[idx].ws_trailing {
            self.push_break(t)?;
        }
        Ok(())
    }

    /// An element in `declared` position `optional`: its content is one
    /// reading, absent the other. A form diplomatic search does not find
    /// (`found` false) is read by the normalized sequence only.
    #[allow(clippy::too_many_arguments)]
    fn visit_optional(
        &mut self,
        t: &FileTree,
        idx: usize,
        qualifier: Option<String>,
        inner: Ctx,
        trailing: bool,
        value: Option<ValuePlace<'_>>,
        found: bool,
    ) -> Result<(), IrError> {
        let Some(mode) = meet(self.mode, if found { Target::Both } else { Target::NormalizedOnly }) else {
            return Ok(());
        };
        let name = t.nodes[idx].name.clone().unwrap_or_default();
        let label = |role| ReadingLabel { element: name.clone(), role, wit: None };
        self.open_point(t, vec![label(ReadingRole::Present), label(ReadingRole::Absent)])?;
        self.seqs.push(Vec::new());
        let outer = std::mem::replace(&mut self.mode, mode);
        self.children(t, idx, qualifier, inner, trailing, value)?;
        self.mode = outer;
        let present = self.seqs.pop().unwrap_or_default();
        self.push_item(Item::Point(Point { readings: vec![present, Vec::new()] }));
        Ok(())
    }

    /// An element hosting a pair place: its form children that diplomatic
    /// search finds enter the source sequence, the others the normalized
    /// sequence only. Forms entering one sequence are readings of one point;
    /// forms entering different sequences are one search string.
    fn visit_pair(
        &mut self,
        t: &FileTree,
        idx: usize,
        forms: &[(String, bool)],
        qualifier: Option<String>,
        formatting: bool,
        scope: Option<bool>,
    ) -> Result<(), IrError> {
        let node = &t.nodes[idx];
        let (mut found, mut other) = (Vec::new(), Vec::new());
        for &c in &node.children {
            let Some(name) = t.nodes[c].name.as_deref() else {
                continue;
            };
            match forms.iter().find(|(form, _)| form == name) {
                Some((_, true)) => found.push(c),
                Some((_, false)) => other.push(c),
                None => {}
            }
        }
        let found_target = if other.is_empty() {
            Target::Both
        } else {
            Target::SourceOnly
        };
        self.push_frame(t, idx, qualifier);
        self.visit_forms(t, &found, found_target, formatting, scope)?;
        self.visit_forms(t, &other, Target::NormalizedOnly, formatting, scope)?;
        self.pop_frame();
        if node.ws_trailing && !formatting {
            self.push_break(t)?;
        }
        Ok(())
    }

    /// The form children `members`, read as `target`: several are the
    /// readings of one point.
    fn visit_forms(
        &mut self,
        t: &FileTree,
        members: &[usize],
        target: Target,
        formatting: bool,
        scope: Option<bool>,
    ) -> Result<(), IrError> {
        if members.is_empty() {
            return Ok(());
        }
        let Some(mode) = meet(self.mode, target) else {
            return Ok(());
        };
        let point = members.len() > 1;
        if point {
            let labels = members
                .iter()
                .map(|&c| ReadingLabel {
                    element: t.nodes[c].name.clone().unwrap_or_default(),
                    role: ReadingRole::Reading,
                    wit: t.nodes[c].attr(WIT).map(str::to_string),
                })
                .collect();
            self.open_point(t, labels)?;
        }
        let outer = std::mem::replace(&mut self.mode, mode);
        let mut alternatives = Vec::with_capacity(members.len());
        for &c in members {
            let skip_ws = std::mem::take(&mut self.skip_ws_before);
            self.strip_leading = false;
            if point {
                self.seqs.push(Vec::new());
            }
            self.reached(NodeId(t.nodes[c].id));
            if t.nodes[c].ws_before && !formatting && !skip_ws {
                self.push_break(t)?;
            }
            let inner = Ctx { scope, formatting: false };
            self.children(t, c, None, inner, true, None)?;
            if point {
                alternatives.push(self.seqs.pop().unwrap_or_default());
            }
        }
        self.mode = outer;
        if point {
            self.push_item(Item::Point(Point { readings: alternatives }));
        }
        Ok(())
    }

    /// How the declaration places element `idx`'s forms.
    fn declared(&self, t: &FileTree, idx: usize) -> Declared {
        let node = &t.nodes[idx];
        let Some(name) = node.name.as_deref().filter(|n| self.decl_elements.contains(n)) else {
            return Declared::default();
        };
        let element_names =
            |n: &Node| -> Vec<&str> { n.children.iter().filter_map(|&c| t.nodes[c].name.as_deref()).collect() };
        let children = element_names(node);
        let parent_node = self.frames.last().map(|f| &t.nodes[f.node]);
        let parent_children = parent_node.map(element_names).unwrap_or_default();
        let parent = parent_node.and_then(|p| Some(Parent { element: p.name.as_deref()?, children: &parent_children }));
        let mut out = Declared::default();
        for m in realisation::places_of(self.decl, name, &children, parent) {
            let Some(r) = self.decl.get(m.realisation) else {
                continue;
            };
            match m.place.kind() {
                PlaceKind::Pair { forms } if out.route.is_none() => {
                    out.route = Some(Route::Pair(
                        forms.iter().map(|f| (f.as_str().to_string(), r.finds(f.as_str()))).collect(),
                    ));
                }
                PlaceKind::Pair { .. } => {}
                PlaceKind::Value { attribute } => {
                    out.has_value_place = true;
                    if out.value.is_none() && node.attr(attribute.as_str()).is_some() {
                        out.value = Some(DeclaredValue {
                            attribute: attribute.as_str().to_string(),
                            content: r.finds(datei_core::config::realisation::TEXT_LEVEL),
                            value: r.finds(attribute.as_str()),
                        });
                    }
                }
                PlaceKind::Optional if out.route.is_none() => {
                    out.route = Some(Route::Optional { found: r.finds(name) });
                }
                PlaceKind::Optional => {}
            }
        }
        out
    }

    /// A `variants` element: each child element whose role is `reading` is
    /// one reading, walked without its own rule.
    fn visit_variants(
        &mut self,
        t: &FileTree,
        idx: usize,
        roles: &[ChildRole],
        qualifier: Option<String>,
        formatting: bool,
        scope: Option<bool>,
    ) -> Result<(), IrError> {
        let node = &t.nodes[idx];
        let readers: Vec<usize> = node
            .children
            .iter()
            .copied()
            .filter(|&c| {
                t.nodes[c].name.as_deref().is_some_and(|n| {
                    roles
                        .iter()
                        .find(|cr| cr.element == n)
                        .is_none_or(|cr| cr.role == Role::Reading)
                })
            })
            .collect();
        if readers.is_empty() {
            return Ok(());
        }
        let labels = readers
            .iter()
            .map(|&c| ReadingLabel {
                element: t.nodes[c].name.clone().unwrap_or_default(),
                role: ReadingRole::Reading,
                wit: t.nodes[c].attr(WIT).map(str::to_string),
            })
            .collect();
        self.open_point(t, labels)?;
        self.push_frame(t, idx, qualifier);
        let mut alternatives = Vec::with_capacity(readers.len());
        for c in readers {
            let skip_ws = std::mem::take(&mut self.skip_ws_before);
            self.strip_leading = false;
            self.seqs.push(Vec::new());
            self.reached(NodeId(t.nodes[c].id));
            if t.nodes[c].ws_before && !formatting && !skip_ws {
                self.push_break(t)?;
            }
            let inner = Ctx { scope, formatting: false };
            self.children(t, c, None, inner, true, None)?;
            alternatives.push(self.seqs.pop().unwrap_or_default());
        }
        self.pop_frame();
        self.push_item(Item::Point(Point { readings: alternatives }));
        if node.ws_trailing && !formatting {
            self.push_break(t)?;
        }
        Ok(())
    }

    fn rule_for(&self, t: &FileTree, idx: usize) -> Option<&'p Rule> {
        let node = &t.nodes[idx];
        let candidates = self.rules.get(node.name.as_deref()?)?;
        select_rule(
            candidates.iter().copied(),
            |name| node.attr(name),
            |anc| {
                self.sets
                    .find_atom(anc)
                    .and_then(|id| self.ancestor_counts.get(&id))
                    .is_some_and(|&n| n > 0)
            },
        )
    }

    fn push_frame(&mut self, t: &FileTree, idx: usize, qualifier: Option<String>) {
        let name_atom = self.sets.atom(t.nodes[idx].name.as_deref().unwrap_or_default());
        let qualifier_atom = qualifier.map(|q| self.sets.atom(&q));
        *self.ancestor_counts.entry(name_atom).or_default() += 1;
        self.frames.push(Frame { node: idx, name_atom, qualifier_atom, set: None });
    }

    fn pop_frame(&mut self) {
        if let Some(f) = self.frames.pop() {
            if let Some(n) = self.ancestor_counts.get_mut(&f.name_atom) {
                *n = n.saturating_sub(1);
            }
        }
    }

    /// The ancestor set of a text node directly inside the top frame.
    fn current_set(&mut self) -> u32 {
        if let Some(set) = self.frames.last().and_then(|f| f.set) {
            return set;
        }
        let ids = self
            .frames
            .iter()
            .flat_map(|f| std::iter::once(f.name_atom).chain(f.qualifier_atom))
            .collect();
        let set = self.sets.intern_ids(ids);
        if let Some(f) = self.frames.last_mut() {
            f.set = Some(set);
        }
        set
    }

    fn push_item(&mut self, item: Item) {
        if !self.in_point() && self.seqs[0].is_empty() {
            self.seg_unit = self.cur_unit;
            self.last_unit = self.cur_unit;
        }
        if !self.in_point() && matches!(item, Item::Point(_)) {
            self.seg_kept = true;
        }
        if let Some(seq) = self.seqs.last_mut() {
            seq.push(item);
        }
    }

    fn push_break(&mut self, t: &FileTree) -> Result<(), IrError> {
        if self.pending {
            return self.close_segment(t);
        }
        let top = !self.in_point();
        let Some(seq) = self.seqs.last_mut() else {
            return Ok(());
        };
        let redundant = match seq.last() {
            None => top,
            Some(Item::Leaf(Piece::Break)) => true,
            Some(_) => false,
        };
        if !redundant {
            seq.push(Item::Leaf(Piece::Break));
        }
        Ok(())
    }

    fn push_text(&mut self, t: &FileTree, idx: usize) -> Result<(), IrError> {
        let text = t.nodes[idx].text.as_str();
        let mut start = 0;
        let mut char_offset = 0u32;
        if std::mem::take(&mut self.strip_leading) {
            for c in text.chars().take_while(|c| c.is_whitespace()) {
                start += c.len_utf8();
                char_offset += 1;
            }
        }
        if start == text.len() {
            return Ok(());
        }
        let set = self.current_set();
        if self.pending {
            let classes = &self.classes;
            let separator = text[start..]
                .char_indices()
                .find(|&(_, c)| matches!(classes.classify(c), CharClass::Separator | CharClass::Standalone))
                .map(|(b, _)| start + b);
            if let Some(split) = separator {
                if split > start {
                    self.push_item(Item::Leaf(Piece::Text {
                        node: idx,
                        start,
                        end: split,
                        char_offset,
                        set,
                        target: self.mode,
                    }));
                    self.note_span(t, idx, set);
                    self.note_last_unit(&text[start..split]);
                }
                self.close_segment(t)?;
                char_offset += text[start..split].chars().count() as u32;
                start = split;
            }
        }
        self.push_item(Item::Leaf(Piece::Text {
            node: idx,
            start,
            end: text.len(),
            char_offset,
            set,
            target: self.mode,
        }));
        self.note_span(t, idx, set);
        self.note_last_unit(&text[start..]);
        Ok(())
    }

    /// Records text node `idx`, pushed into the open segment, as a span of
    /// the open value.
    fn note_span(&mut self, t: &FileTree, idx: usize, set: u32) {
        let Some(id) = self.open_value else {
            return;
        };
        let node = &t.nodes[idx];
        let node_id = NodeId(node.id);
        let spans = &mut self.values[id].1;
        if !spans.iter().any(|s| s.text_node_id == node_id) {
            spans.push(Span {
                text_node_id: node_id,
                doc_order: node.doc_order,
                char_start: 0,
                char_end: node.text.chars().count() as u32,
                ancestor_set_id: set,
            });
        }
    }

    /// After pushing `text` into the open segment: when it holds a
    /// character the tokenizer keeps, the segment's last character lies in
    /// the current unit, and so does its first when it is the first such.
    /// Inside a variant point the unit is the point's.
    fn note_last_unit(&mut self, text: &str) {
        if self.in_point() || !text.chars().any(|c| self.classes.classify(c) != CharClass::Strip) {
            return;
        }
        if !self.seg_kept {
            // Nothing before this lies in a unit boundary's way.
            self.seg_unit = self.cur_unit;
            self.seg_kept = true;
            self.pending = false;
        }
        self.last_unit = self.cur_unit;
    }

    fn open_point(&mut self, t: &FileTree, labels: Vec<ReadingLabel>) -> Result<(), IrError> {
        if self.pending {
            self.close_segment(t)?;
        }
        // Point ids are pre-order: a point takes its id when it opens.
        self.labels.push(labels);
        Ok(())
    }

    /// Emits the open segment's strings and starts an empty one.
    fn close_segment(&mut self, t: &FileTree) -> Result<(), IrError> {
        self.open_value = None;
        self.pending = false;
        self.seg_kept = false;
        self.strip_leading = false;
        let items = std::mem::take(&mut self.seqs[0]);
        let labels = std::mem::take(&mut self.labels);
        if items.is_empty() {
            return Ok(());
        }
        let values = std::mem::take(&mut self.values);
        let e = readings::enumerate(&items, READINGS_CAP);
        let mut reading_index = 0u32;
        for sel in &e.selections {
            let flats: Vec<Flat<'_>> = readings::flatten(&items, sel)
                .into_iter()
                .filter_map(|p| match *p {
                    Piece::Break => Some(Flat::Break),
                    Piece::Value { id } if values[id].1.is_empty() => None,
                    Piece::Text { node, start, end, char_offset, set, target } => Some(Flat::Text {
                        node: NodeId(t.nodes[node].id),
                        doc_order: t.nodes[node].doc_order,
                        text: &t.nodes[node].text[start..end],
                        char_offset,
                        ancestor_set_id: set,
                        target,
                    }),
                    Piece::Value { id } => Some(Flat::Value {
                        text: &values[id].0,
                        spans: &values[id].1,
                        target: values[id].2,
                    }),
                })
                .collect();
            let tokens = chars::tokenize(&self.classes, &flats, &self.substitutions);
            if tokens.is_empty() {
                continue;
            }
            // Without a piece that only one sequence reads, the sequences
            // are one.
            let split = flats.iter().any(|f| match f {
                Flat::Text { target, .. } => *target != Target::Both,
                Flat::Value { .. } => true,
                Flat::Break => false,
            });
            let norm_owned: Vec<Token>;
            let norm_tokens: &[Token] = if split {
                norm_owned = chars::tokenize_normalized(&self.classes, &flats, &self.substitutions);
                &norm_owned
            } else {
                &tokens
            };
            let doc_orders = tokens.iter().flat_map(|tok| &tok.spans).map(|sp| sp.doc_order);
            let doc_first = doc_orders.clone().min().unwrap_or_default();
            let doc_last = doc_orders.max().unwrap_or_default();
            let chosen: Vec<ReadingLabel> = sel
                .choices()
                .iter()
                .filter_map(|&(p, j)| labels.get(p).and_then(|l| l.get(j)).cloned())
                .collect();
            (self.f)(&SearchString {
                view_id: self.view,
                source_file_id: self.sf,
                segment_seq: self.seq,
                unit: self.seg_unit,
                last_unit: self.last_unit,
                anchor_node_id: self.anchors.last().copied(),
                doc_first,
                doc_last,
                reading_index,
                readings: &chosen,
                tokens: &tokens,
                norm_tokens,
                combinations: e.total,
                capped: e.capped,
            })?;
            reading_index += 1;
        }
        if reading_index > 0 {
            self.seq += 1;
        }
        Ok(())
    }
}
