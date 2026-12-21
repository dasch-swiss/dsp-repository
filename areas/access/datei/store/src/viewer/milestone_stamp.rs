//! Render-time milestone propagation (`docs/src/datei/milestones.md`).
//!
//! For each milestone *kind* configured to propagate, this pass stamps
//! `data-ms-{kind}-{attr}` attributes onto every element following a
//! milestone of that kind, until the next same-kind milestone — and
//! seeds the chunk from the last upstream occurrence that lives *before*
//! the chunk (carry-in). It optionally re-emits that upstream
//! occurrence as an element at chunk top (the carry-in element).
//!
//! It runs on the unit's event stream (chain opens first)
//! produced by the chunk render paths, and on each node a
//! table or band cell paints ([`NodeStamper`]), and only *adds*
//! attributes to `RenderEvent::Open` (CLAUDE.md "the render contract": the milestone
//! element's own shape never changes; propagation never wraps siblings).
//! The emitter is agnostic — it renders whatever attribute pairs it is
//! handed, so no emitter change is needed.
//!
//! Reads only persisted IR rows + view-config (no source XML at render
//! time — `tests/ir_no_xml_at_render.rs`).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::RangeInclusive;

use rusqlite::Connection;

use crate::config::{MilestonePropConfig, PropagationMode};
use crate::ir::error::IrError;
use crate::ir::query::{
    fetch_attributes_bulk, fetch_node, milestone_occurrences_in_range, milestone_seed_before,
    milestone_unit_seeds_before, milestone_with_unit_in_range,
};
use crate::ir::types::{NodeId, RenderEvent, ViewId};
use crate::ir::view_config;
use crate::tei::milestone_kind_for_unit;

/// One raw milestone occurrence returned by the occurrence queries:
/// `(node_id, doc_order, xml_id)`. `xml_id` is folded in by the query
/// (never re-fetched per occurrence).
type RawOccurrence = (NodeId, i64, Option<String>);

/// One milestone occurrence with whatever the user of [`Covered`] keeps
/// per occurrence.
#[derive(Clone)]
struct Occ<T> {
    node_id: NodeId,
    doc_order: i64,
    data: T,
}

/// One kind's share of a [`Covered`] range: `rows` are its occurrences
/// inside the range in document order; `seed` is its last occurrence
/// before the range, if any. The seed is never one of the rows.
struct KindRows<T> {
    seed: Option<Occ<T>>,
    rows: Vec<Occ<T>>,
}

impl<T> Default for KindRows<T> {
    fn default() -> Self {
        Self { seed: None, rows: Vec::new() }
    }
}

/// One read [`Covered::grow`] asks its fetcher for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Read {
    /// Per kind, its last occurrence with `doc_order < x`.
    SeedsBefore(i64),
    /// Every occurrence with `from <= doc_order < to_excl`, per kind in
    /// document order.
    Range { from: i64, to_excl: i64 },
}

/// What a request `[start, end_excl)` must read, given the covered
/// half-open range `[lo, hi)` (if any), and the range after the reads.
/// `end_excl >= start` is required. The reads never overlap each other
/// or the covered range: callers append the rows without sorting or
/// de-duplicating, so an overlap here would corrupt the rows silently.
fn reads_for(range: Option<(i64, i64)>, start: i64, end_excl: i64) -> (Vec<Read>, (i64, i64)) {
    debug_assert!(start <= end_excl);
    match range {
        None => {
            let mut reads = vec![Read::SeedsBefore(start)];
            if start < end_excl {
                reads.push(Read::Range { from: start, to_excl: end_excl });
            }
            (reads, (start, end_excl))
        }
        Some((lo, hi)) => {
            let mut reads = Vec::new();
            if start < lo {
                reads.push(Read::SeedsBefore(start));
                reads.push(Read::Range { from: start, to_excl: lo });
            }
            if end_excl > hi {
                reads.push(Read::Range { from: hi, to_excl: end_excl });
            }
            (reads, (lo.min(start), hi.max(end_excl)))
        }
    }
}

/// A growing window `[lo, hi)` (document order) over a file's milestone
/// occurrences, per kind: the occurrences inside it plus the last one
/// before it. One window per file: it becomes the hull of every request
/// made against the file. A kind enters `kinds` when the caller adds it
/// or when a read returns it (a `<milestone>` unit kind).
struct Covered<K, T> {
    range: Option<(i64, i64)>,
    kinds: BTreeMap<K, KindRows<T>>,
}

impl<K: Ord + Clone, T: Clone> Covered<K, T> {
    fn new() -> Self {
        Self { range: None, kinds: BTreeMap::new() }
    }

    /// Make `[start, end_excl)` covered, reading only what is not.
    /// `fetch` answers one [`Read`]; range reads must return each kind's
    /// rows in document order. Returns the rows this call added (never
    /// seeds) — including a former seed that the downward range reads
    /// back as a row.
    fn grow<F>(&mut self, start: i64, end_excl: i64, mut fetch: F) -> Result<Vec<(K, Occ<T>)>, IrError>
    where
        F: FnMut(Read) -> Result<Vec<(K, Occ<T>)>, IrError>,
    {
        let end_excl = end_excl.max(start);
        let below_lo = self.range.map(|(lo, _)| lo);
        let (reads, new_range) = reads_for(self.range, start, end_excl);
        let mut added = Vec::new();
        for read in reads {
            let got = fetch(read)?;
            match read {
                Read::SeedsBefore(_) => {
                    // The new seed replaces the old one: the old seed is
                    // either read back as a row of the downward range or
                    // summarised by the new seed.
                    for kind in self.kinds.values_mut() {
                        kind.seed = None;
                    }
                    for (key, occ) in got {
                        self.kinds.entry(key).or_default().seed = Some(occ);
                    }
                }
                Read::Range { to_excl, .. } => {
                    added.extend(got.iter().cloned());
                    let mut by_kind: BTreeMap<K, Vec<Occ<T>>> = BTreeMap::new();
                    for (key, occ) in got {
                        by_kind.entry(key).or_default().push(occ);
                    }
                    let prepend = below_lo.is_some_and(|lo| to_excl <= lo);
                    for (key, mut new_rows) in by_kind {
                        let kind = self.kinds.entry(key).or_default();
                        if prepend {
                            new_rows.append(&mut kind.rows);
                            kind.rows = new_rows;
                        } else {
                            kind.rows.append(&mut new_rows);
                        }
                    }
                }
            }
        }
        self.range = Some(new_range);
        Ok(added)
    }

    /// `kind`'s last occurrence with `doc_order < x`; `x` must lie in
    /// `[lo, hi]`, because before `lo` only the seed is known.
    fn last_before(&self, kind: &K, x: i64) -> Option<&Occ<T>> {
        debug_assert!(
            self.range.is_some_and(|(lo, hi)| lo <= x && x <= hi),
            "last_before({x}) outside the covered range {:?}",
            self.range
        );
        let kind = self.kinds.get(kind)?;
        let n = kind.rows.partition_point(|o| o.doc_order < x);
        match n.checked_sub(1) {
            Some(i) => kind.rows.get(i),
            None => kind.seed.as_ref(),
        }
    }
}

/// A propagating kind's identity within a file: the position of its
/// element name in the file's name list, then the kind token. Ordering by
/// this reproduces the order the kinds are processed in — the file's
/// element names in byte order (`PB` before `lb`), a `<milestone>`'s
/// unit kinds sorted in place of it — which fixes the order carry-in
/// elements are emitted in.
type KindKey = (usize, String);

/// Enabled `(attr_name_lowercased, value)` pairs for propagation.
type Attrs = Vec<(String, String)>;

/// A named milestone element of the file that propagates or carries in.
struct NamedKind {
    element_name: String,
    key: KindKey,
}

/// Everything resolved once per file: which kinds exist and how each is
/// configured, and the reads that fill a [`Covered`] window.
struct KindSetup {
    source_file_id: crate::ir::types::SourceFileId,
    named: Vec<NamedKind>,
    /// Position of the generic `<milestone>` in the file's name list;
    /// `None` when absent or when it is the split axis.
    milestone_at: Option<usize>,
    stored: HashMap<String, MilestonePropConfig>,
    /// Config of every kind that propagates or carries in.
    cfg_of: HashMap<KindKey, MilestonePropConfig>,
    /// `<milestone>` unit kinds that neither propagate nor carry in.
    skipped_units: HashSet<String>,
}

/// The config of `kind` (stored, else the preset), or `None` when the
/// kind neither propagates nor carries in.
fn kind_config(stored: &HashMap<String, MilestonePropConfig>, kind: &str) -> Option<MilestonePropConfig> {
    let cfg = stored
        .get(kind)
        .cloned()
        .unwrap_or_else(|| view_config::milestone_prop_preset_config(kind));
    (cfg.mode != PropagationMode::None || cfg.carry_in).then_some(cfg)
}

impl KindSetup {
    fn resolve(
        conn: &Connection,
        view_id: ViewId,
        source_file_id: crate::ir::types::SourceFileId,
    ) -> Result<Self, IrError> {
        // The milestone kind this file is split on is already contained by
        // the chunk boundary — suppress its propagation.
        let split_element = view_config::resolve_granularity(conn, view_id, source_file_id)?
            .split_element
            .map(|e| e.to_lowercase());

        // Per-kind config stored for the view; kinds absent from the map
        // fall back to the preset.
        let stored = view_config::list_milestone_props_for_view(conn, view_id)?;

        // The milestone element names present in the file; `milestone`
        // is expanded per `@unit` as occurrences are read.
        let element_names = crate::ir::query::list_milestone_elements_in_file(conn, source_file_id)?;

        let mut named = Vec::new();
        let mut milestone_at = None;
        let mut cfg_of = HashMap::new();
        for (pos, element_name) in element_names.iter().enumerate() {
            let lower = element_name.to_lowercase();
            // Never propagate the file's split kind (for `<milestone>`
            // the per-unit kinds share that suppression).
            if split_element.as_deref() == Some(lower.as_str()) {
                continue;
            }
            if lower == "milestone" {
                milestone_at = Some(pos);
                continue;
            }
            if let Some(cfg) = kind_config(&stored, &lower) {
                let key = (pos, lower);
                cfg_of.insert(key.clone(), cfg);
                named.push(NamedKind { element_name: element_name.clone(), key });
            }
        }
        Ok(Self {
            source_file_id,
            named,
            milestone_at,
            stored,
            cfg_of,
            skipped_units: HashSet::new(),
        })
    }

    /// Whether the `<milestone>` unit kind `key` is kept; resolves its
    /// config the first time the kind is seen.
    fn keep_unit(&mut self, key: &KindKey) -> bool {
        if self.cfg_of.contains_key(key) {
            return true;
        }
        if self.skipped_units.contains(&key.1) {
            return false;
        }
        match kind_config(&self.stored, &key.1) {
            Some(cfg) => {
                self.cfg_of.insert(key.clone(), cfg);
                true
            }
            None => {
                self.skipped_units.insert(key.1.clone());
                false
            }
        }
    }

    /// Answer one [`Read`] for [`Covered::grow`].
    fn fetch(&mut self, conn: &Connection, read: Read) -> Result<Vec<(KindKey, Occ<Attrs>)>, IrError> {
        let sf = self.source_file_id;
        let mut raw: Vec<(KindKey, RawOccurrence)> = Vec::new();
        for n in &self.named {
            let rows = match read {
                Read::SeedsBefore(x) => milestone_seed_before(conn, sf, &n.element_name, x)?.into_iter().collect(),
                Read::Range { from, to_excl } => {
                    milestone_occurrences_in_range(conn, sf, &n.element_name, from, to_excl)?
                }
            };
            raw.extend(rows.into_iter().map(|r| (n.key.clone(), r)));
        }
        if let Some(pos) = self.milestone_at {
            let rows = match read {
                Read::SeedsBefore(x) => milestone_unit_seeds_before(conn, sf, x)?,
                Read::Range { from, to_excl } => milestone_with_unit_in_range(conn, sf, from, to_excl)?,
            };
            for (id, doc_order, unit, xml_id) in rows {
                let key = (pos, milestone_kind_for_unit(unit.as_deref()));
                if self.keep_unit(&key) {
                    raw.push((key, (id, doc_order, xml_id)));
                }
            }
        }

        let ids: Vec<NodeId> = raw.iter().map(|(_, (id, _, _))| *id).collect();
        let attrs_by_node = fetch_attributes_bulk(conn, &ids)?;
        let mut out = Vec::with_capacity(raw.len());
        for (key, (node_id, doc_order, xml_id)) in raw {
            let cfg = &self.cfg_of[&key];
            // `xml:id` is stored in the dedicated `nodes.xml_id` column
            // (never in the `attributes` table); the occurrence queries
            // fold it in so no per-occurrence `fetch_node` is needed.
            let mut source: Vec<(String, String)> = Vec::new();
            if let Some(id) = xml_id {
                source.push(("xml:id".to_string(), id));
            }
            if let Some(rows) = attrs_by_node.get(&node_id) {
                source.extend(rows.iter().map(|r| (r.name.clone(), r.value.clone())));
            }
            let data = propagated_attrs(cfg, source);
            out.push((key, Occ { node_id, doc_order, data }));
        }
        Ok(out)
    }
}

/// The attributes of one occurrence that `cfg` propagates.
fn propagated_attrs(cfg: &MilestonePropConfig, source: Vec<(String, String)>) -> Attrs {
    source
        .into_iter()
        .filter(|(name, _)| match cfg.mode {
            PropagationMode::All => true,
            // `some` matches on the raw source attribute name (e.g. `n`,
            // `facs`, `xml:id`) as set in the milestone handling configuration.
            PropagationMode::Some => cfg.attrs.iter().any(|a| a == name),
            PropagationMode::None => false,
        })
        // Normalise the attribute name the same way the emitter does
        // (`attr_name_to_data`): lowercase + `:` → `-`, so `xml:id` →
        // `xml-id`, `xml:lang` → `xml-lang`.
        .map(|(name, value)| (name.to_lowercase().replace(':', "-"), value))
        .collect()
}

/// The propagating milestone kinds of one file, read on demand for the
/// range the render touches and reused for every render position in that
/// file — a chunk's start, or each node a table cell paints. The kinds
/// named in the file are fixed at build; a `<milestone>`'s unit kinds join
/// as reads return them, so `seed` and `carry_in_before` iterate the kinds
/// present at call time. [`stamp`](Self::stamp) and
/// [`carry_in_before`](Self::carry_in_before) cover what they ask of the
/// plan themselves.
pub struct FilePlans {
    setup: KindSetup,
    covered: Covered<KindKey, Attrs>,
    /// The occurrence a node id starts, for the "replace from here"
    /// transition during the walk. Holds exactly the covered rows, never
    /// a seed.
    occ_by_node: HashMap<NodeId, (String, Attrs)>,
}

impl FilePlans {
    /// Resolve the file's propagating kinds under the view's Milestone
    /// Handling configuration. Reads no occurrences.
    pub fn build(
        conn: &Connection,
        view_id: ViewId,
        source_file_id: crate::ir::types::SourceFileId,
    ) -> Result<Self, IrError> {
        let setup = KindSetup::resolve(conn, view_id, source_file_id)?;
        let mut covered = Covered::new();
        // A kind with no occurrence in the range stays a kind.
        for key in setup.cfg_of.keys() {
            covered.kinds.entry(key.clone()).or_default();
        }
        Ok(Self { setup, covered, occ_by_node: HashMap::new() })
    }

    /// Cover `[start, end_excl)` (document order, half-open): afterwards
    /// the kinds' state is known at every position in `[start, end_excl]`.
    fn grow(&mut self, conn: &Connection, start: i64, end_excl: i64) -> Result<(), IrError> {
        let Self { setup, covered, occ_by_node } = self;
        let added = covered.grow(start, end_excl, |read| setup.fetch(conn, read))?;
        for (key, occ) in added {
            occ_by_node.insert(occ.node_id, (key.1, occ.data));
        }
        Ok(())
    }

    /// Per kind with carry-in-element enabled, its last occurrence
    /// strictly before `start`, in the kinds' processing order.
    pub fn carry_in_before(&mut self, conn: &Connection, start: i64) -> Result<Vec<NodeId>, IrError> {
        self.grow(conn, start, start)?;
        Ok(self
            .covered
            .kinds
            .keys()
            .filter(|key| self.setup.cfg_of[*key].carry_in)
            .filter_map(|key| self.covered.last_before(key, start))
            .map(|occ| occ.node_id)
            .collect())
    }

    /// Per kind, the attributes of its last occurrence strictly before
    /// `start` in document order. `BTreeMap` (not `HashMap`) so the
    /// stamped `data-ms-*` order is deterministic across renders —
    /// `render_html_for_chunk` MUST be byte-deterministic
    /// (`tests/ir_determinism.rs`).
    fn seed(&self, start: i64) -> BTreeMap<String, Attrs> {
        let mut current = BTreeMap::new();
        for key in self.covered.kinds.keys() {
            if let Some(occ) = self.covered.last_before(key, start) {
                current.insert(key.1.clone(), occ.data.clone());
            }
        }
        current
    }

    /// Stamp `events` from the kinds' state just before `start`. The
    /// events come from the inclusive `doc_order` span `rendered`; the plan
    /// is grown over it and over `start` first.
    ///
    /// Propagation targets the content that *follows* milestones — never
    /// a milestone element itself. Milestones are indicators / context
    /// carriers, not text phenomena: the phenomenon a milestone marks
    /// belongs to the content it governs, not to a sibling indicator. So
    /// NO milestone element (any `is_milestone` registry element)
    /// receives `data-ms-*`, from its own kind or any other. A milestone
    /// occurrence still *updates* its kind's current set — that takes
    /// effect on the following (non-milestone) elements.
    pub fn stamp(
        &mut self,
        conn: &Connection,
        start: i64,
        rendered: RangeInclusive<i64>,
        events: &mut [RenderEvent],
    ) -> Result<(), IrError> {
        self.grow(conn, start.min(*rendered.start()), (*rendered.end() + 1).max(start))?;
        if self.covered.kinds.is_empty() {
            return Ok(());
        }
        let mut current = self.seed(start);
        for ev in events.iter_mut() {
            if let RenderEvent::Open { node_id, name, attrs, .. } = ev {
                let is_milestone = crate::tei::get_element_def(name).map(|d| d.is_milestone).unwrap_or(false);
                if !is_milestone {
                    for (kind, kind_attrs) in &current {
                        for (attr_name, value) in kind_attrs {
                            attrs.push((format!("ms-{kind}-{attr_name}"), value.clone()));
                        }
                    }
                }
                if let Some((kind, occ_attrs)) = self.occ_by_node.get(node_id) {
                    current.insert(kind.clone(), occ_attrs.clone());
                }
            }
        }
        Ok(())
    }
}

/// Stamp `data-ms-*` propagation onto `events` (mutated in place) and,
/// for kinds with carry-in-element enabled, return the synthetic
/// `Open`/`Close` event pairs to splice at the body top (right after the
/// reopened ancestor chain).
///
/// Returns the carry-in element events (possibly empty). Attribute
/// stamping is applied to `events` directly.
///
/// `source_file_id` and `chunk_start` say where the rendered text
/// starts: a chunk's root, or — for the one unit of a view with no
/// chunking — the rendered node itself. Carry-in is the last occurrence
/// of each kind before that point in document order, in that file.
/// `events` come from the `doc_order` span `rendered` (inclusive):
/// milestones inside it update the stamped state as the walk passes them.
pub fn stamp_and_carry_in(
    conn: &impl crate::Reads,
    view_id: ViewId,
    source_file_id: crate::ir::types::SourceFileId,
    chunk_start: i64,
    rendered: RangeInclusive<i64>,
    events: &mut [RenderEvent],
) -> Result<Vec<RenderEvent>, IrError> {
    let conn = crate::handle::conn(conn);
    let mut file = FilePlans::build(conn, view_id, source_file_id)?;
    file.stamp(conn, chunk_start, rendered, events)?;
    let mut carry_events: Vec<RenderEvent> = Vec::new();
    for node_id in file.carry_in_before(conn, chunk_start)? {
        if let Some((open, close)) = carry_in_element_events(conn, node_id)? {
            carry_events.push(open);
            carry_events.push(close);
        }
    }
    Ok(carry_events)
}

/// Build the synthetic `Open`/`Close` pair re-emitting a carried-in
/// milestone element (with its own real attributes as `data-{attr}`,
/// NOT `data-ms-*` — it *is* the milestone). Returns `None` if the node
/// is not an element (defensive).
fn carry_in_element_events(conn: &Connection, node_id: NodeId) -> Result<Option<(RenderEvent, RenderEvent)>, IrError> {
    let node = fetch_node(conn, node_id)?;
    let Some(name) = node.element_name else {
        return Ok(None);
    };
    let attrs_by_node = fetch_attributes_bulk(conn, &[node_id])?;
    let attrs = attrs_by_node
        .get(&node_id)
        .map(|v| v.iter().map(|r| (r.name.clone(), r.value.clone())).collect::<Vec<_>>())
        .unwrap_or_default();
    let open = RenderEvent::Open {
        node_id,
        name: name.clone(),
        namespace: node.namespace.clone(),
        xml_id: node.xml_id.clone(),
        durable_id: node.durable_id.clone(),
        datei_attrs: vec![],
        attrs,
    };
    let close = RenderEvent::Close { name, namespace: node.namespace };
    Ok(Some((open, close)))
}

/// Milestone stamping for the nodes a table or band cell paints. Each
/// file's kind setup is resolved when the file is first used, and its
/// occurrences are read in a window that grows as needed and is reused
/// for the rest of the render. A caller covers every position it will
/// paint before the first `stamp_node`; without that the answers are the
/// same, but each extension of the window costs a read.
pub struct NodeStamper {
    view_id: ViewId,
    files: HashMap<crate::ir::types::SourceFileId, FilePlans>,
    /// Per file, the half-open hull of the spans passed to
    /// [`cover`](Self::cover) and not yet read. The next use of the file
    /// reads it, so a file nothing is painted from costs nothing.
    pending: HashMap<crate::ir::types::SourceFileId, (i64, i64)>,
}

/// Merge `spans` into `pending`: per file, the smallest start and the
/// largest end.
fn merge_spans(
    pending: &mut HashMap<crate::ir::types::SourceFileId, (i64, i64)>,
    spans: impl IntoIterator<Item = (crate::ir::types::SourceFileId, i64, i64)>,
) {
    for (file, from, to_excl) in spans {
        let hull = pending.entry(file).or_insert((from, to_excl));
        hull.0 = hull.0.min(from);
        hull.1 = hull.1.max(to_excl);
    }
}

impl NodeStamper {
    pub fn new(view_id: ViewId) -> Self {
        Self { view_id, files: HashMap::new(), pending: HashMap::new() }
    }

    /// Record the spans a caller will paint, `(file, from, to_excl)` with
    /// `to_excl` exclusive. The hull per file is read once, when the file
    /// is next used. Nodes outside the spans are still stamped correctly.
    pub fn cover(&mut self, spans: impl IntoIterator<Item = (crate::ir::types::SourceFileId, i64, i64)>) {
        merge_spans(&mut self.pending, spans);
    }

    /// Stamp `events`, painted from `node_id` on, seeded from the last
    /// occurrence of each kind strictly before the node. The events end at
    /// the node's `subtree_end`, or at `rendered_end` (inclusive) when the
    /// paint is cut at a unit's end.
    pub fn stamp_node(
        &mut self,
        conn: &Connection,
        node_id: NodeId,
        rendered_end: Option<i64>,
        events: &mut [RenderEvent],
    ) -> Result<(), IrError> {
        let (source_file_id, doc_order, subtree_end): (i64, i64, i64) = conn
            .prepare_cached("SELECT source_file_id, doc_order, subtree_end FROM nodes WHERE id = ?1")?
            .query_row([node_id.0], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        let source_file_id = crate::ir::types::SourceFileId(source_file_id);
        self.file(conn, source_file_id)?
            .stamp(conn, doc_order, doc_order..=rendered_end.unwrap_or(subtree_end), events)
    }

    /// The milestones carried into a chunk that starts at `start`: for
    /// each kind with "carry in as element" on, its last occurrence
    /// strictly before `start`, in the file — what a text slot re-emits
    /// at the chunk's top.
    pub fn carried_before(
        &mut self,
        conn: &Connection,
        source_file_id: crate::ir::types::SourceFileId,
        start: i64,
    ) -> Result<Vec<NodeId>, IrError> {
        self.file(conn, source_file_id)?.carry_in_before(conn, start)
    }

    fn file(
        &mut self,
        conn: &Connection,
        source_file_id: crate::ir::types::SourceFileId,
    ) -> Result<&mut FilePlans, IrError> {
        let plans = match self.files.entry(source_file_id) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(e) => {
                e.insert(FilePlans::build(conn, self.view_id, source_file_id)?)
            }
        };
        if let Some((from, to_excl)) = self.pending.remove(&source_file_id) {
            plans.grow(conn, from, to_excl)?;
        }
        Ok(plans)
    }
}

/// One occurrence's source attributes, `xml:id` folded in.
type SourceAttrs = HashMap<String, String>;

/// The looked-up kinds of one file and the reads that fill a [`Covered`]
/// window, resolved once when the file is first seen.
struct LookupPlan {
    source_file_id: crate::ir::types::SourceFileId,
    /// `(kind, element name)` for each looked-up kind other than the
    /// `<milestone>` unit kinds that the file spells.
    named: Vec<(String, String)>,
    /// The looked-up `milestone` / `milestone-*` kinds, when the file has
    /// `<milestone>` elements.
    unit_kinds: HashSet<String>,
}

impl LookupPlan {
    fn fetch(&self, conn: &Connection, read: Read) -> Result<Vec<(String, Occ<SourceAttrs>)>, IrError> {
        let sf = self.source_file_id;
        let mut raw: Vec<(String, RawOccurrence)> = Vec::new();
        for (kind, name) in &self.named {
            let rows = match read {
                Read::SeedsBefore(x) => milestone_seed_before(conn, sf, name, x)?.into_iter().collect(),
                Read::Range { from, to_excl } => milestone_occurrences_in_range(conn, sf, name, from, to_excl)?,
            };
            raw.extend(rows.into_iter().map(|r| (kind.clone(), r)));
        }
        if !self.unit_kinds.is_empty() {
            let rows = match read {
                Read::SeedsBefore(x) => milestone_unit_seeds_before(conn, sf, x)?,
                Read::Range { from, to_excl } => milestone_with_unit_in_range(conn, sf, from, to_excl)?,
            };
            for (id, doc_order, unit, xml_id) in rows {
                let kind = milestone_kind_for_unit(unit.as_deref());
                if self.unit_kinds.contains(&kind) {
                    raw.push((kind, (id, doc_order, xml_id)));
                }
            }
        }

        let ids: Vec<NodeId> = raw.iter().map(|(_, (id, _, _))| *id).collect();
        let attrs_by_node = fetch_attributes_bulk(conn, &ids)?;
        Ok(raw
            .into_iter()
            .map(|(kind, (node_id, doc_order, xml_id))| {
                let mut data: SourceAttrs = attrs_by_node
                    .get(&node_id)
                    .map(|rows| rows.iter().map(|r| (r.name.clone(), r.value.clone())).collect())
                    .unwrap_or_default();
                if let Some(xml_id) = xml_id {
                    data.insert("xml:id".to_string(), xml_id);
                }
                (kind, Occ { node_id, doc_order, data })
            })
            .collect())
    }
}

struct LookupFile {
    plan: LookupPlan,
    covered: Covered<String, SourceAttrs>,
}

impl LookupFile {
    fn grow(&mut self, conn: &Connection, start: i64, end_excl: i64) -> Result<(), IrError> {
        let Self { plan, covered } = self;
        covered.grow(start, end_excl, |read| plan.fetch(conn, read))?;
        Ok(())
    }
}

/// What the `milestone` value part and the `milestone(…)` condition
/// binding read: per kind a cell looks up, the attributes of its last
/// occurrence strictly before a node, in the node's file. Every source
/// attribute is available, whatever the milestone handling configuration
/// propagates. Reads go through one [`Covered`] window per file. A caller
/// covers every position it will look up before the first `before`;
/// without that the answers are the same, but each extension of the
/// window costs a read.
pub struct MilestoneLookup {
    kinds: Vec<String>,
    files: HashMap<crate::ir::types::SourceFileId, LookupFile>,
    /// Per file, the hull not yet read; see [`NodeStamper`]'s `pending`.
    pending: HashMap<crate::ir::types::SourceFileId, (i64, i64)>,
    empty: std::sync::Arc<HashMap<String, HashMap<String, String>>>,
}

impl MilestoneLookup {
    pub fn new(kinds: impl IntoIterator<Item = String>) -> Self {
        let mut kinds: Vec<String> = kinds.into_iter().collect();
        kinds.sort();
        kinds.dedup();
        Self {
            kinds,
            files: HashMap::new(),
            pending: HashMap::new(),
            empty: std::sync::Arc::new(HashMap::new()),
        }
    }

    /// Record the positions a caller will look up, one `(file, x, x)` per
    /// position. A lookup at `x` needs `[x, x)` covered, so the hull per
    /// file is read once, when the file is next used. Lookups outside the
    /// spans are still answered correctly.
    pub fn cover(&mut self, spans: impl IntoIterator<Item = (crate::ir::types::SourceFileId, i64, i64)>) {
        if !self.kinds.is_empty() {
            merge_spans(&mut self.pending, spans);
        }
    }

    /// The looked-up kinds' state just before `doc_order` in
    /// `source_file_id`.
    #[allow(clippy::type_complexity)]
    pub fn before(
        &mut self,
        conn: &impl crate::Reads,
        source_file_id: crate::ir::types::SourceFileId,
        doc_order: i64,
    ) -> Result<std::sync::Arc<HashMap<String, HashMap<String, String>>>, IrError> {
        let conn = crate::handle::conn(conn);
        if self.kinds.is_empty() {
            return Ok(std::sync::Arc::clone(&self.empty));
        }
        let file = self.file(conn, source_file_id)?;
        file.grow(conn, doc_order, doc_order)?;
        let mut out = HashMap::new();
        for kind in file.covered.kinds.keys() {
            if let Some(occ) = file.covered.last_before(kind, doc_order) {
                out.insert(kind.clone(), occ.data.clone());
            }
        }
        Ok(std::sync::Arc::new(out))
    }

    fn file(
        &mut self,
        conn: &Connection,
        source_file_id: crate::ir::types::SourceFileId,
    ) -> Result<&mut LookupFile, IrError> {
        let lookup = match self.files.entry(source_file_id) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(e) => e.insert(LookupFile {
                plan: Self::plan(conn, &self.kinds, source_file_id)?,
                covered: Covered::new(),
            }),
        };
        if let Some((from, to_excl)) = self.pending.remove(&source_file_id) {
            lookup.grow(conn, from, to_excl)?;
        }
        Ok(lookup)
    }

    fn plan(
        conn: &Connection,
        kinds: &[String],
        source_file_id: crate::ir::types::SourceFileId,
    ) -> Result<LookupPlan, IrError> {
        let is_milestone_kind = |kind: &str| kind == "milestone" || kind.starts_with("milestone-");
        // The file's own spellings, read when a kind other than
        // `milestone` needs them: a kind resolves to the name this file
        // uses — the first in byte order when it spells one element two
        // ways (`PB` before `pb`).
        let element_names = if kinds.iter().any(|k| !is_milestone_kind(k)) {
            crate::ir::query::list_milestone_elements_in_file(conn, source_file_id)?
        } else {
            Vec::new()
        };
        let mut named = Vec::new();
        let mut unit_kinds = HashSet::new();
        for kind in kinds {
            if is_milestone_kind(kind) {
                unit_kinds.insert(kind.clone());
            } else if let Some(name) = element_names.iter().find(|n| n.to_lowercase() == *kind) {
                named.push((kind.clone(), name.clone()));
            }
        }
        Ok(LookupPlan { source_file_id, named, unit_kinds })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    /// Synthetic occurrences: (kind, doc_order). Two kinds with gaps,
    /// occurrences at likely range edges, and a kind that is sparse.
    fn world() -> Vec<(&'static str, i64)> {
        let mut v = vec![];
        for d in [0, 3, 4, 10, 11, 20, 29, 30, 31, 50, 60, 61, 99] {
            v.push(("lb", d));
        }
        for d in [5, 10, 30, 45, 70, 98] {
            v.push(("pb", d));
        }
        v
    }

    fn fetch(world: &[(&'static str, i64)], calls: &mut usize, read: Read) -> Result<Vec<(String, Occ<i64>)>, IrError> {
        *calls += 1;
        let occ = |k: &str, d: i64| {
            (
                k.to_string(),
                Occ {
                    node_id: NodeId(d * 10 + if k == "lb" { 1 } else { 2 }),
                    doc_order: d,
                    data: d,
                },
            )
        };
        let mut out = Vec::new();
        for kind in ["lb", "pb"] {
            let mut of_kind: Vec<i64> = world.iter().filter(|(k, _)| *k == kind).map(|(_, d)| *d).collect();
            of_kind.sort();
            match read {
                Read::SeedsBefore(x) => {
                    if let Some(d) = of_kind.iter().rev().find(|d| **d < x) {
                        out.push(occ(kind, *d));
                    }
                }
                Read::Range { from, to_excl } => {
                    out.extend(of_kind.iter().filter(|d| **d >= from && **d < to_excl).map(|d| occ(kind, *d)));
                }
            }
        }
        Ok(out)
    }

    fn check_sequence(requests: &[(i64, i64)]) {
        let world = world();
        let mut covered: Covered<String, i64> = Covered::new();
        // Kinds are fixed up front, as `FilePlans::build` does.
        for kind in ["lb", "pb"] {
            covered.kinds.entry(kind.to_string()).or_default();
        }
        let mut all_added: Vec<(String, i64)> = Vec::new();
        for &(start, end_excl) in requests {
            let end_excl = end_excl.max(start);
            let before = covered.range;
            let mut calls = 0;
            let added = covered.grow(start, end_excl, |read| fetch(&world, &mut calls, read)).unwrap();
            if before.is_some_and(|(lo, hi)| start >= lo && end_excl <= hi) {
                assert_eq!(calls, 0, "covered request {start}..{end_excl} read");
                assert!(added.is_empty());
            }
            let (lo, hi) = covered.range.unwrap();
            assert!(lo <= start && end_excl <= hi);
            for (kind, occ) in &added {
                assert!(
                    !all_added.contains(&(kind.clone(), occ.doc_order)),
                    "row {kind}@{} added twice",
                    occ.doc_order
                );
                all_added.push((kind.clone(), occ.doc_order));
            }
            for kind in ["lb", "pb"] {
                let rows: Vec<i64> = covered.kinds[kind].rows.iter().map(|o| o.doc_order).collect();
                let want: Vec<i64> = world
                    .iter()
                    .filter(|(k, d)| *k == kind && *d >= lo && *d < hi)
                    .map(|(_, d)| *d)
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect();
                assert_eq!(rows, want, "{kind} rows in [{lo}, {hi})");
                if let Some(seed) = &covered.kinds[kind].seed {
                    assert!(seed.doc_order < lo, "seed inside the range");
                }
                for x in lo..=hi {
                    let got = covered.last_before(&kind.to_string(), x).map(|o| o.doc_order);
                    let brute = world.iter().filter(|(k, d)| *k == kind && *d < x).map(|(_, d)| *d).max();
                    assert_eq!(got, brute, "{kind} last_before({x}) in [{lo}, {hi})");
                }
            }
        }
        // Every row currently held was reported as added exactly once.
        let mut held: Vec<(String, i64)> = covered
            .kinds
            .iter()
            .flat_map(|(k, r)| r.rows.iter().map(|o| (k.clone(), o.doc_order)))
            .collect();
        held.sort();
        all_added.sort();
        assert_eq!(held, all_added);
    }

    #[test]
    fn ascending() {
        check_sequence(&[(0, 5), (5, 12), (12, 31), (31, 100)]);
    }

    #[test]
    fn descending() {
        check_sequence(&[(60, 70), (45, 60), (11, 45), (0, 11)]);
    }

    #[test]
    fn interleaved() {
        check_sequence(&[(30, 32), (10, 11), (50, 52), (4, 5), (99, 100), (20, 21)]);
    }

    #[test]
    fn repeated() {
        check_sequence(&[(10, 31), (10, 31), (11, 20), (10, 10), (31, 31), (10, 31)]);
    }

    #[test]
    fn far_apart() {
        check_sequence(&[(3, 4), (98, 99), (0, 1), (99, 100)]);
    }

    #[test]
    fn lookup_style_empty_ranges() {
        check_sequence(&[(30, 30), (10, 10), (60, 60), (30, 30), (0, 0), (100, 100)]);
    }

    #[test]
    fn grows_down_and_up_at_once() {
        check_sequence(&[(30, 31), (10, 60)]);
        check_sequence(&[(30, 30), (0, 100)]);
        check_sequence(&[(30, 31), (29, 32), (5, 99)]);
    }

    #[test]
    fn reads_are_disjoint_and_cover_the_request() {
        assert_eq!(
            reads_for(Some((10, 20)), 5, 30),
            (
                vec![
                    Read::SeedsBefore(5),
                    Read::Range { from: 5, to_excl: 10 },
                    Read::Range { from: 20, to_excl: 30 }
                ],
                (5, 30)
            )
        );
        assert!(reads_for(Some((10, 20)), 10, 20).0.is_empty());
    }
}
