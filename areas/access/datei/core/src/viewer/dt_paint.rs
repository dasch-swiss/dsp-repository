//! The DaTEI Table printer's painting: a table's firings into rows of cell markup, from what
//! `datei-store` read for them. It runs no SQL (ADR-0009): the reads a painting needs (a `node`
//! part's events, a link's text) are asked for through a [`ReadCursor`].
//!
//! A painting runs twice. The first, with [`ReadCursor::record`], answers every read with nothing
//! and records what was asked, in order; the store performs those reads; the second, with
//! [`ReadCursor::replay`], paints with the answers. Which reads a painting asks for depends only on
//! the table, the firings and the conditions, never on an answer, so both runs ask the same reads
//! in the same order, and a replay that is asked for another read than it recorded is an error.
//!
//! The firing order, the guards and the markers are those of the printer (see `dt_printer`):
//! one row per firing whose row condition passes, one cell per cell whose condition passes, a
//! unit link's carried suffix, a link's current marks and an entity link's project root painted
//! as markers that applying the rows fills.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::ir::cross_view::NodeTarget;
use crate::ir::driven_grid::DrivenGridDef;
use crate::ir::dt_tables::DtTableDef;
use crate::ir::error::CoreError;
use crate::ir::nav_prepared::{PreparedRow, PreparedTable, ARIA_MARK, CLASS_MARK, SUFFIX_MARK};
use crate::ir::types::{AttrRow, NodeId, RenderEvent, SourceFileId, SplitPathSegment};
use crate::prefix::{datei_name, LINK_CLASS};
use crate::processing::dom_generator_ir::{
    attr_escape, render_events_to_html_dedup, text_escape, ElementLinkMap, MarkMap,
};
use crate::processing::dt_condition::{
    self, CompiledCondition, DtConditionEnv, DtNodeBindings, RelationCall, RelationSubject,
};
use crate::processing::dt_filter::{self, CompiledFilter};
use crate::processing::dt_value::{parse_value_json, DtValuePart};
use crate::processing::label_generator::{apply_attr_regex, RegexCache};
use crate::processing::references::{candidate_rows, CompiledRow as ReferenceRow};
use crate::processing::selector_match::NodeFacts;
use crate::viewer::iiif_image::{paint_images, TriggerContext};

/// The unit a restricted table of a split view paints within: the chunk's root, its end
/// `doc_order`, and its file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnitClip {
    pub chunk_root: NodeId,
    pub chunk_end: i64,
    pub source_file_id: SourceFileId,
}

/// Whether the table's markup or rows can differ between requests for one unit: a condition
/// reads a query parameter, or, for a table that paints the same rows in every unit, the chunk or
/// file fact of the unit.
///
/// The test is on the condition text, and over-approximates: a condition that merely contains
/// `param`, `chunk` or `file` (in a string literal or a longer word) keeps its table live.
pub fn depends_on_request(def: &DtTableDef) -> bool {
    let conditions = std::iter::once(def.condition.as_str()).chain(def.rows.iter().flat_map(|row| {
        std::iter::once(row.condition.as_str()).chain(row.cells.iter().map(|cell| cell.condition.as_str()))
    }));
    conditions
        .into_iter()
        .any(|c| c.contains("param") || (!def.restrict_to_current_chunk && (c.contains("chunk") || c.contains("file"))))
}

/// One row's compiled expressions, reused across every firing of this render. `filter: None`
/// means the row's filter failed to compile: the row then matches nothing.
pub struct CompiledRow {
    /// The row definition's class token.
    pub token: String,
    pub picker_element: String,
    pub filter: Option<CompiledFilter>,
    pub condition: CompiledCondition,
    pub cells: Vec<CompiledCondition>,
}

/// A table definition with every expression compiled once per render.
pub struct CompiledTable {
    pub rows: Vec<CompiledRow>,
    /// The milestone kinds its row and cell conditions and its `milestone` value parts look up.
    pub milestone_kinds: Vec<String>,
    /// The node-subject relation calls of its row and cell conditions.
    pub relation_calls: Vec<RelationCall>,
    /// Whether any cell paints a `unit_link`, so the render places its firings in the view's
    /// units.
    pub has_unit_link: bool,
    /// Whether any cell paints an `iiif_image`, so the read binds the images governing each
    /// firing's node.
    pub has_iiif_image: bool,
}

impl CompiledTable {
    pub fn new(def: &DtTableDef) -> Self {
        let rows = def
            .rows
            .iter()
            .map(|row| {
                let predicates = row
                    .filter_json
                    .as_deref()
                    .map(dt_filter::parse_filter_json)
                    .transpose()
                    .ok()
                    .flatten()
                    .unwrap_or_default();
                CompiledRow {
                    token: row.name.clone(),
                    picker_element: row.picker_element.clone(),
                    filter: dt_filter::compile(&predicates).ok(),
                    condition: dt_condition::compile(&row.condition),
                    cells: row.cells.iter().map(|c| dt_condition::compile(&c.condition)).collect(),
                }
            })
            .collect();
        let milestone_kinds = def
            .rows
            .iter()
            .flat_map(|row| {
                let cells = row
                    .cells
                    .iter()
                    .flat_map(|cell| cell_milestone_kinds(&cell.condition, cell.value_json.as_deref()));
                dt_condition::milestone_kinds(&row.condition).into_iter().chain(cells)
            })
            .collect();
        let relation_calls = subject_relation_calls(
            RelationSubject::Node,
            def.rows.iter().flat_map(|row| {
                std::iter::once(row.condition.as_str()).chain(row.cells.iter().map(|cell| cell.condition.as_str()))
            }),
        );
        let has_unit_link = def.rows.iter().any(|row| {
            row.cells.iter().any(|cell| {
                cell.value_json
                    .as_deref()
                    .and_then(|j| parse_value_json(j).ok())
                    .is_some_and(|parts| contains_unit_link(&parts))
            })
        });
        let has_iiif_image = def
            .rows
            .iter()
            .any(|row| row.cells.iter().any(|cell| paints_images(cell.value_json.as_deref())));
        Self {
            rows,
            milestone_kinds,
            relation_calls,
            has_unit_link,
            has_iiif_image,
        }
    }
}

/// The distinct relation calls of `conditions` on `subject`, in source order.
pub fn subject_relation_calls<'a>(
    subject: RelationSubject,
    conditions: impl IntoIterator<Item = &'a str>,
) -> Vec<RelationCall> {
    let mut calls: Vec<RelationCall> = Vec::new();
    for source in conditions {
        for (found, call) in dt_condition::relation_calls(source) {
            if found == subject && !calls.contains(&call) {
                calls.push(call);
            }
        }
    }
    calls
}

/// The milestone kinds one cell looks up: in its condition, and in its `milestone` value parts.
pub fn cell_milestone_kinds(condition: &str, value_json: Option<&str>) -> Vec<String> {
    let mut kinds = dt_condition::milestone_kinds(condition);
    if let Some(parts) = value_json.and_then(|j| parse_value_json(j).ok()) {
        collect_milestone_kinds(&parts, &mut kinds);
    }
    kinds
}

/// Whether a cell's value paints an `iiif_image` part. One inside a link paints nothing, so only
/// the top level is searched.
pub fn paints_images(value_json: Option<&str>) -> bool {
    value_json
        .and_then(|j| parse_value_json(j).ok())
        .is_some_and(|parts| parts.iter().any(|part| matches!(part, DtValuePart::IiifImage(_))))
}

/// Whether a cell of a band, its default cell included, paints an `iiif_image` part: the one
/// answer both the band reads and the band painting ask.
pub fn bands_paint_images(def: &DrivenGridDef) -> bool {
    def.bands.iter().any(|band| {
        band.cells
            .iter()
            .chain(band.default_cell.as_ref())
            .any(|cell| paints_images(cell.value_json.as_deref()))
    })
}

fn contains_unit_link(parts: &[DtValuePart]) -> bool {
    parts
        .iter()
        .any(|part| matches!(part, DtValuePart::UnitLink {}) || part.nested().any(contains_unit_link))
}

/// The relative URL that opens the unit holding a node: it asks for the node's durable id,
/// carrying the reading state in `carried_suffix`.
pub fn unit_link_url(durable_id: &str, carried_suffix: &str) -> String {
    format!("?at={}{carried_suffix}", urlencoding::encode(durable_id))
}

fn collect_milestone_kinds(parts: &[DtValuePart], kinds: &mut Vec<String>) {
    for part in parts {
        if let DtValuePart::Milestone { kind, .. } = part {
            kinds.push(kind.clone());
        }
        for field in part.nested() {
            collect_milestone_kinds(field, kinds);
        }
    }
}

/// One matched node paired with the row that matched it, carrying the node's condition
/// bindings.
pub struct Firing {
    pub row_index: usize,
    pub target: NodeTarget,
    pub bindings: DtNodeBindings,
    /// A milestone carried in from before the chunk: it paints whole, as no part of it lies in the
    /// unit.
    pub carried_in: bool,
}

/// Build one node's condition bindings from its row fields and its bulk-fetched attributes.
///
/// `xml:id` lives on the `nodes` row, never in `attributes`, so it is inserted under its TEI name
/// here: the one place both printers get it from, so a condition reads `attr("xml:id")` the same
/// way whichever painted the cell.
pub fn node_bindings(
    element_name: String,
    xml_id: Option<String>,
    durable_id: Option<String>,
    attr_rows: Option<&Vec<AttrRow>>,
) -> DtNodeBindings {
    let mut attrs: HashMap<String, String> = attr_rows
        .map(|rows| rows.iter().map(|a| (a.name.clone(), a.value.clone())).collect())
        .unwrap_or_default();
    if let Some(xml_id) = &xml_id {
        attrs.insert("xml:id".to_string(), xml_id.clone());
    }
    DtNodeBindings {
        name: element_name,
        id: xml_id.unwrap_or_default(),
        durable_id,
        relations: Default::default(),
        attrs: Arc::new(attrs),
        milestones: Arc::new(HashMap::new()),
        images: Default::default(),
    }
}

/// `dt_tables.containment_path` as path segments. An unparseable blob reads as "whole file".
pub fn parse_containment_path(json: Option<&str>) -> Option<Vec<SplitPathSegment>> {
    serde_json::from_str(json?).ok()
}

/// A read a painting asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Read {
    /// A `node` part: the node's events as the cell paints them, with the load markers of their
    /// elements and, when `claim_ids`, the entity links of the page.
    Node {
        node_id: NodeId,
        /// The unit a restricted table of a split view paints the node over; `None` paints its
        /// whole subtree.
        clip: Option<UnitClip>,
        /// The elements whose whole subtrees are dropped; the node itself is exempt.
        exclude: Vec<String>,
        /// Whether the node may claim its elements' HTML ids. A node inside a link does not: it
        /// is not the element's place.
        claim_ids: bool,
    },
    /// A `node` part inside a link's `href`, `target` or `title`: the node's text run.
    TextRun(NodeId),
}

/// A `node` part's events, ready to paint: stamped with the milestones in force, pruned of the
/// excluded elements, without HTML ids unless claimed, with the view's text-from-attribute and
/// whitespace rules applied; the load markers of their elements; their entity links.
#[derive(Debug, Clone, Default)]
pub struct NodePaint {
    pub events: Vec<RenderEvent>,
    pub markers: HashMap<NodeId, Vec<String>>,
    pub link_map: Option<ElementLinkMap>,
}

/// The answer to one [`Read`].
#[derive(Debug, Clone)]
pub enum ReadResult {
    Node(NodePaint),
    TextRun(String),
}

/// Where a painting gets its reads: recorded, answered with nothing, or replayed from the
/// answers the store read.
pub enum ReadCursor {
    Record(Vec<Read>),
    Replay(std::vec::IntoIter<(Read, ReadResult)>),
}

impl ReadCursor {
    pub fn record() -> Self {
        ReadCursor::Record(Vec::new())
    }

    /// Replays `answers`, each with the read it answers, in the order they were recorded.
    pub fn replay(answers: Vec<(Read, ReadResult)>) -> Self {
        ReadCursor::Replay(answers.into_iter())
    }

    /// The reads recorded; empty for a replay.
    pub fn into_reads(self) -> Vec<Read> {
        match self {
            ReadCursor::Record(reads) => reads,
            ReadCursor::Replay(_) => Vec::new(),
        }
    }

    fn read(&mut self, read: Read) -> Result<ReadResult, CoreError> {
        match self {
            ReadCursor::Record(reads) => {
                let empty = match read {
                    Read::Node { .. } => ReadResult::Node(NodePaint::default()),
                    Read::TextRun(_) => ReadResult::TextRun(String::new()),
                };
                reads.push(read);
                Ok(empty)
            }
            ReadCursor::Replay(answers) => match answers.next() {
                Some((asked, answer)) if asked == read => Ok(answer),
                _ => Err(CoreError::Invariant("a table painting asked for a read it did not record")),
            },
        }
    }
}

/// What one painting of a table is painted from: the table's compiled expressions, the condition
/// environment, the firings in order, and the unit each firing's node is placed in.
pub struct TablePaint<'a> {
    pub def: &'a DtTableDef,
    pub compiled: &'a CompiledTable,
    pub env: &'a DtConditionEnv,
    pub firings: &'a [Firing],
    pub unit_positions: &'a HashMap<NodeId, usize>,
    /// The unit of a restricted table in a split view; a carried-in firing paints whole.
    pub clip: Option<UnitClip>,
    /// The view's reference rows, given when preparing, to note whether a cell paints an element
    /// they match.
    pub reference_rows: Option<&'a [ReferenceRow]>,
    /// The viewers an `iiif_image` part's links may target.
    pub triggers: &'a TriggerContext,
}

/// Paint a table into rows: the table guard and the ordered firing loop. The firings are those of
/// a table whose guard passed; a table whose guard fails paints no row.
pub fn paint_table(
    paint: &TablePaint<'_>,
    emitted_ids: &mut HashSet<String>,
    reads: &mut ReadCursor,
) -> Result<PreparedTable, CoreError> {
    let TablePaint {
        def,
        compiled,
        env,
        firings,
        unit_positions,
        clip,
        reference_rows,
        triggers,
    } = *paint;
    let probe = reference_rows.map(ReferenceProbe::new);
    let mut table = PreparedTable {
        name: def.name.clone(),
        guard: true,
        reference_bound: false,
        claimed_ids: Vec::new(),
        rows: Vec::new(),
    };
    // The table guard: no node bindings at table level.
    if !table_guard_passes(def, env) {
        table.guard = false;
        return Ok(table);
    }

    let mut per_row_counters = vec![0_u32; def.rows.len()];
    // One regex cache for the whole cell: an `attribute_ref` part's pattern is configuration, so
    // it compiles once here rather than once per firing.
    let mut regex_cache = RegexCache::new();
    for firing in firings {
        let compiled_row = &compiled.rows[firing.row_index];
        if !compiled_row.condition.eval(env, Some(&firing.bindings)) {
            continue;
        }
        let row = &def.rows[firing.row_index];
        let bindings = &firing.bindings;
        // A candidate's unit link resolves by presence, to the first unit it is present in: a
        // candidate carried over from an earlier unit links there, so in a later unit it is
        // current only as an outline's section entry on an earlier unit.
        let unit_pos = unit_positions.get(&firing.target.node_id).copied();
        let firing_paint = FiringPaint {
            unit_link: match (&bindings.durable_id, unit_pos) {
                (Some(id), Some(_)) => Some(unit_link_url(id, &SUFFIX_MARK.to_string())),
                _ => None,
            },
            marks_current: true,
        };
        per_row_counters[firing.row_index] += 1;
        let counter = per_row_counters[firing.row_index];

        // A firing whose row condition passes is an emitted row even when every cell is filtered
        // out: it matches the Inspect-button gate.
        let mut cells: Vec<(usize, String)> = Vec::new();
        for (cell_idx, cell) in row.cells.iter().enumerate() {
            if !compiled_row.cells[cell_idx].eval(env, Some(bindings)) {
                continue;
            }
            let mut cell_env = PaintEnv {
                node_id: Some(firing.target.node_id),
                bindings,
                paint: &firing_paint,
                counter,
                emitted_ids: &mut *emitted_ids,
                regex_cache: &mut regex_cache,
                reference_probe: probe.as_ref(),
                clip: if firing.carried_in { None } else { clip },
                marks: None,
                triggers,
                reads: &mut *reads,
            };
            let body = paint_cell_value(&mut cell_env, cell.value_json.as_deref())?;
            cells.push((cell_idx + 1, body));
        }
        table.rows.push(PreparedRow {
            row_token: compiled_row.token.clone(),
            level: row.level,
            durable_id: bindings.durable_id.clone(),
            unit_pos,
            cells,
        });
    }
    table.reference_bound = probe.is_some_and(|p| p.bound());
    Ok(table)
}

/// Whether the table guard passes: no node bindings at table level.
pub fn table_guard_passes(def: &DtTableDef, env: &DtConditionEnv) -> bool {
    dt_condition::compile(&def.condition).eval(env, None)
}

/// Whether the elements a table paints would be linked by the view's reference rows: an element
/// with a candidate row has a link that depends on the page.
struct ReferenceProbe<'a> {
    rows: &'a [ReferenceRow],
    bound: std::cell::Cell<bool>,
}

impl<'a> ReferenceProbe<'a> {
    fn new(rows: &'a [ReferenceRow]) -> Self {
        ReferenceProbe { rows, bound: std::cell::Cell::new(false) }
    }

    /// Whether an element among `events`' opens has a candidate row; `markers` are the load
    /// markers of the elements.
    fn see(&self, events: &[RenderEvent], markers: &HashMap<NodeId, Vec<String>>) {
        if self.bound.get() {
            return;
        }
        for ev in events {
            if let RenderEvent::Open { node_id, name, attrs, .. } = ev {
                let facts = NodeFacts::from_open(name, attrs, markers.get(node_id));
                if !candidate_rows(self.rows, &facts).is_empty() {
                    self.bound.set(true);
                    return;
                }
            }
        }
    }

    fn bound(&self) -> bool {
        self.bound.get()
    }
}

/// Render state of one firing that no condition reads, so it stays off the condition bindings.
#[derive(Debug, Clone, Default)]
pub struct FiringPaint {
    /// The relative URL of the unit holding the node, which a `unit_link` value part prints;
    /// `None` where no unit link applies.
    unit_link: Option<String>,
    /// Whether a link whose `href` holds a `unit_link` part carries [`CLASS_MARK`] and
    /// [`ARIA_MARK`] where a current link's attributes go; which link is current is decided when
    /// the rows are applied.
    marks_current: bool,
}

/// The state one cell paint reads and updates: the firing it paints for, and the render state
/// shared by every cell of the page.
pub struct PaintEnv<'a> {
    /// The firing's node; with none, a `node` part emits nothing (the other part kinds read the
    /// bindings).
    node_id: Option<NodeId>,
    bindings: &'a DtNodeBindings,
    paint: &'a FiringPaint,
    counter: u32,
    emitted_ids: &'a mut HashSet<String>,
    regex_cache: &'a mut RegexCache,
    /// Set when preparing: notes whether a `node` part paints an element the view's reference
    /// rows match.
    reference_probe: Option<&'a ReferenceProbe<'a>>,
    /// The unit of a restricted table in a split view: a `node` part paints its node over the
    /// unit's range. `None` paints the whole subtree.
    clip: Option<UnitClip>,
    /// The hits a landing marks, drawn into the text a `node` part paints.
    marks: Option<&'a MarkMap>,
    /// The viewers an `iiif_image` part's links may target.
    triggers: &'a TriggerContext,
    reads: &'a mut ReadCursor,
}

impl<'a> PaintEnv<'a> {
    /// The state of a cell painted outside a table (a file-driven grid's): no reference rows to
    /// probe, and every `node` part painted whole.
    #[allow(clippy::too_many_arguments)]
    pub fn for_cell(
        node_id: Option<NodeId>,
        bindings: &'a DtNodeBindings,
        paint: &'a FiringPaint,
        counter: u32,
        emitted_ids: &'a mut HashSet<String>,
        regex_cache: &'a mut RegexCache,
        marks: Option<&'a MarkMap>,
        triggers: &'a TriggerContext,
        reads: &'a mut ReadCursor,
    ) -> Self {
        Self {
            node_id,
            bindings,
            paint,
            counter,
            emitted_ids,
            regex_cache,
            reference_probe: None,
            clip: None,
            marks,
            triggers,
            reads,
        }
    }
}

/// Whether the parts paint inside a link's text. An element's id is unique per screen, so a `node`
/// part there omits its elements' HTML ids: it is not the element's place, and must not take the id
/// from the paint that is. An `iiif_image` part there paints nothing, since each image is a link
/// and a link cannot hold one; validation refuses such a part, so this holds only for a value
/// stored without it.
#[derive(Clone, Copy)]
enum Ids {
    /// Outside a link.
    Claim,
    /// Inside a link's text.
    Omit,
}

/// Paint one cell's value parts. An absent or unparseable value blob paints an empty cell. A
/// `unit_link` part prints the firing's `unit_link`, or nothing when it is `None`.
pub fn paint_cell_value(env: &mut PaintEnv<'_>, value_json: Option<&str>) -> Result<String, CoreError> {
    let Some(parts) = value_json.and_then(|j| parse_value_json(j).ok()) else {
        return Ok(String::new());
    };
    paint_parts(env, &parts, Ids::Claim)
}

/// Paint a part list as cell HTML.
fn paint_parts(env: &mut PaintEnv<'_>, parts: &[DtValuePart], ids: Ids) -> Result<String, CoreError> {
    let mut out = String::new();
    for part in parts {
        // What the part prints, before it is wrapped. Escaping happens here, so a part's own
        // content reads the same whether or not a class wraps it.
        let painted = match part {
            DtValuePart::Node { exclude } => match env.node_id {
                Some(node_id) => paint_node_part(env, node_id, exclude, ids)?,
                None => String::new(),
            },
            DtValuePart::DurableId { .. } => env.bindings.durable_id.as_deref().map(text_escape).unwrap_or_default(),
            DtValuePart::Link { href, text, target, title } => {
                let current = env.paint.marks_current && contains_unit_link(href);
                let href = plain_value(env, href)?;
                let target = plain_value(env, target)?;
                let title = plain_value(env, title)?;
                let text_html = paint_parts(env, text, Ids::Omit)?;
                link_html(&href, &text_html, &target, &title, current)
            }
            DtValuePart::IiifImage(spec) => match ids {
                Ids::Claim => paint_images(spec, &env.bindings.images, env.triggers),
                Ids::Omit => String::new(),
            },
            scalar => text_escape(&raw_value(scalar, env)),
        };

        match part.class() {
            // A part that printed nothing is not there to style: an empty wrapper would be a box a
            // reader can see around a value that never arrived.
            Some(class) if !painted.is_empty() => {
                let class_attr = attr_escape(class);
                out.push_str(&format!("<span class=\"{class_attr}\">{painted}</span>"));
            }
            _ => out.push_str(&painted),
        }
    }
    Ok(out)
}

/// The unescaped value of a part that prints text. `node`, `link` and `iiif_image` print markup,
/// which their callers build.
fn raw_value(part: &DtValuePart, env: &mut PaintEnv<'_>) -> String {
    match part {
        DtValuePart::Text { value, .. } => value.clone(),
        DtValuePart::Counter { .. } => env.counter.to_string(),
        DtValuePart::AttributeRef { attribute, regex, .. } => env
            .bindings
            .attrs
            .get(attribute)
            .map(|raw| apply_attr_regex(raw, regex.as_ref(), env.regex_cache))
            .unwrap_or_default(),
        DtValuePart::Milestone { kind, attribute, .. } => env
            .bindings
            .milestones
            .get(kind)
            .and_then(|a| a.get(attribute))
            .cloned()
            .unwrap_or_default(),
        DtValuePart::DurableId { .. } => env.bindings.durable_id.clone().unwrap_or_default(),
        DtValuePart::UnitLink {} => env.paint.unit_link.clone().unwrap_or_default(),
        DtValuePart::Node { .. } | DtValuePart::Link { .. } | DtValuePart::IiifImage(_) => String::new(),
    }
}

/// A part list as plain text, for a link's `href`, `target` and `title` attributes: each part's
/// value unescaped, classes ignored.
fn plain_value(env: &mut PaintEnv<'_>, parts: &[DtValuePart]) -> Result<String, CoreError> {
    let mut out = String::new();
    for part in parts {
        match part {
            DtValuePart::Node { .. } => {
                if let Some(node_id) = env.node_id {
                    match env.reads.read(Read::TextRun(node_id))? {
                        ReadResult::TextRun(text) => out.push_str(&text),
                        ReadResult::Node(_) => return Err(mismatched_answer()),
                    }
                }
            }
            // Validation refuses a link inside a link.
            DtValuePart::Link { .. } => {}
            scalar => out.push_str(&raw_value(scalar, env)),
        }
    }
    Ok(out)
}

fn mismatched_answer() -> CoreError {
    CoreError::Invariant("a table painting got another kind of answer than it asked for")
}

/// Whether a link's `href` may become an `<a href>`: an absolute URL must be `http`, `https` or
/// `mailto`; a relative reference must not start with `/` or `\` and must resolve onto the fixed
/// base's host. A root-relative reference (`/x`) would leave the presenter's base path, and a
/// network-path reference (`//host`, `\\host`) another host.
pub fn href_allowed(href: &str) -> bool {
    match url::Url::parse(href) {
        Ok(url) => matches!(url.scheme(), "http" | "https" | "mailto"),
        Err(url::ParseError::RelativeUrlWithoutBase) => {
            if href.starts_with(['/', '\\']) {
                return false;
            }
            const HOST: &str = concat!(datei_name!("link"), ".invalid");
            const BASE: &str = concat!("https://", datei_name!("link"), ".invalid/");
            url::Url::parse(BASE)
                .and_then(|base| base.join(href))
                .is_ok_and(|url| url.host_str() == Some(HOST))
        }
        Err(_) => false,
    }
}

/// The `datei-link` markup. `text_html` is already HTML; the other fields are plain text, escaped
/// here. An empty text shows the href; an empty or refused href leaves the text without an anchor.
pub fn link_html(href: &str, text_html: &str, target: &str, title: &str, marks_current: bool) -> String {
    let href = href.trim_matches(|c: char| c.is_ascii_whitespace());
    if href.is_empty() || !href_allowed(href) {
        return format!("<{LINK_CLASS}>{text_html}</{LINK_CLASS}>");
    }
    let text_html = if text_html.is_empty() {
        text_escape(href)
    } else {
        text_html.to_string()
    };
    let mut attrs = format!(" href=\"{}\"", attr_escape(href));
    if !target.is_empty() {
        attrs.push_str(&format!(" target=\"{}\" rel=\"noopener noreferrer\"", attr_escape(target)));
    }
    if !title.is_empty() {
        attrs.push_str(&format!(" title=\"{}\"", attr_escape(title)));
    }
    if marks_current {
        format!("<{LINK_CLASS}{CLASS_MARK}><a{attrs}{ARIA_MARK}>{text_html}</a></{LINK_CLASS}>")
    } else {
        format!("<{LINK_CLASS}><a{attrs}>{text_html}</a></{LINK_CLASS}>")
    }
}

/// Paint a `node` part from the events the store read for it (see [`Read::Node`]) through the
/// shared emitter, so element wrappers keep their classes and contents stay stylable.
fn paint_node_part(env: &mut PaintEnv<'_>, node_id: NodeId, exclude: &[String], ids: Ids) -> Result<String, CoreError> {
    let read = Read::Node {
        node_id,
        clip: env.clip,
        exclude: exclude.to_vec(),
        claim_ids: matches!(ids, Ids::Claim),
    };
    let NodePaint { events, markers, link_map } = match env.reads.read(read)? {
        ReadResult::Node(paint) => paint,
        ReadResult::TextRun(_) => return Err(mismatched_answer()),
    };
    if let (Ids::Claim, Some(probe)) = (&ids, env.reference_probe) {
        probe.see(&events, &markers);
    }
    Ok(render_events_to_html_dedup(
        &events,
        &markers,
        None,
        env.marks,
        link_map.as_ref(),
        None,
        env.emitted_ids,
    ))
}

/// Drop whole subtrees of the excluded elements. The matched root is exempt: it is the firing's
/// subject.
pub fn prune_excluded(events: Vec<RenderEvent>, exclude: &[String]) -> Vec<RenderEvent> {
    if exclude.is_empty() {
        return events;
    }
    let mut out = Vec::with_capacity(events.len());
    // Depth of the open element we are skipping, if any.
    let mut skipping: Option<usize> = None;
    let mut depth = 0_usize;
    for (i, ev) in events.into_iter().enumerate() {
        match &ev {
            RenderEvent::Open { name, .. } => {
                depth += 1;
                if skipping.is_none() && i > 0 && exclude.iter().any(|e| e == name) {
                    skipping = Some(depth);
                    continue;
                }
            }
            RenderEvent::Close { .. } => {
                let closing_depth = depth;
                depth = depth.saturating_sub(1);
                if skipping == Some(closing_depth) {
                    skipping = None;
                    continue;
                }
            }
            _ => {}
        }
        if skipping.is_none() {
            out.push(ev);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hrefs_are_allowed_by_scheme_or_by_staying_on_the_base_host() {
        for href in [
            "https://example.org/x",
            "http://example.org",
            "mailto:a@b.c",
            "page.html",
            "../x",
            "?q=1",
            "#frag",
        ] {
            assert!(href_allowed(href), "{href:?} must pass");
        }
        for href in [
            "javascript:alert(1)",
            "JAVA\tSCRIPT:alert(1)",
            " javascript:alert(1)",
            "data:text/html,x",
            "vbscript:x",
            "//evil.example",
            "\\\\evil.example",
            "/\\evil.example",
            "/x",
            "\\x",
            "/edition/086A",
        ] {
            assert!(!href_allowed(href), "{href:?} must be refused");
        }
    }

    #[test]
    fn a_refused_href_leaves_the_text_without_an_anchor() {
        for href in ["javascript:alert(1)", " javascript:alert(1)", "//evil.example", "/x"] {
            assert_eq!(link_html(href, "t", "", "", false), "<datei-link>t</datei-link>");
        }
    }

    #[test]
    fn a_link_href_is_trimmed_and_attribute_escaped() {
        assert_eq!(
            link_html(" https://x.org/\"a ", "t", "_b\"", "ti\"tle", false),
            "<datei-link><a href=\"https://x.org/&quot;a\" target=\"_b&quot;\" \
             rel=\"noopener noreferrer\" title=\"ti&quot;tle\">t</a></datei-link>"
        );
    }

    #[test]
    fn a_unit_link_encodes_the_id_in_the_query_and_the_fragment() {
        assert_eq!(unit_link_url("a b/c", ""), "?at=a%20b%2Fc");
    }

    #[test]
    fn a_unit_link_carries_the_reading_state_before_the_fragment() {
        assert_eq!(unit_link_url("x", "&hide=w1&hide-slot=toc"), "?at=x&hide=w1&hide-slot=toc");
    }
}
