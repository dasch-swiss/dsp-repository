//! Public types for the IR layer.
//!
//! Strong newtype IDs prevent mixing across tables; row types mirror the
//! storage rows defined in `schema.rs`; configuration enums (`PointerConfig`,
//! `SplitRule`) round-trip via JSON in `project_meta`.
//!
//! Render types (`RenderEvent`, `RenderIter`) drive the render layer in
//! `render.rs`.

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

/// Identifier for a project (slug). Newtype around `String` because the
/// project identifier is a human-readable slug, not a database row id.
///
/// Used by `ProjectState`, the per-project lock map, the view cache
/// invalidation counter.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ProjectId(pub String);

/// Strong newtype for `source_files.id`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SourceFileId(pub i64);

/// Strong newtype for `nodes.id`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(pub i64);

/// Strong newtype for `views.id`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ViewId(pub i64);

/// Pointer-attribute scope for load-time tokenisation and resolve-time
/// classification.
///
/// Stored under `project_meta.pointer_config_json` and reloaded once at
/// load TX start. Modes:
///
/// - `None` — skip pointer capture entirely; no `pending_pointers` rows.
/// - `PositiveList` — only capture the listed attributes; optional `elements` filter restricts to
///   specific element names.
/// - `All` — capture the built-in TEI `data.pointer` set: `target, corresp, hand, facs, change,
///   sameAs, source, spanTo, synch, next, prev, ref, resp, who, wit, new, old`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum PointerConfig {
    None,
    PositiveList {
        attributes: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        elements: Option<Vec<String>>,
    },
    All,
}

impl Default for PointerConfig {
    /// Default: capture only the four TEI pointer attributes the
    /// page-setup slot model's `keep_only_*` ref flags rely on.
    /// `elements: None` means "no element-name filter"
    /// — i.e. these four attributes are picked up on every element
    /// that carries them.
    fn default() -> Self {
        PointerConfig::PositiveList {
            attributes: vec![
                "target".to_string(),
                "ref".to_string(),
                "from".to_string(),
                "to".to_string(),
            ],
            elements: None,
        }
    }
}

impl PointerConfig {
    /// Default TEI `data.pointer` attribute list used by `PointerConfig::All`.
    pub const ALL_TEI_POINTERS: &'static [&'static str] = &[
        "target", "corresp", "hand", "facs", "change", "sameAs", "source", "spanTo", "synch", "next", "prev", "ref",
        "resp", "who", "wit", "new", "old",
    ];

    /// Returns true if `attr_name` on an element of name `element_name`
    /// should be tokenised as pointer attribute.
    pub fn matches(&self, attr_name: &str, element_name: &str) -> bool {
        match self {
            PointerConfig::None => false,
            PointerConfig::All => Self::ALL_TEI_POINTERS.contains(&attr_name),
            PointerConfig::PositiveList { attributes, elements } => {
                let attr_match = attributes.iter().any(|a| a == attr_name);
                if !attr_match {
                    return false;
                }
                match elements {
                    None => true,
                    Some(list) => list.iter().any(|e| e == element_name),
                }
            }
        }
    }
}

/// The project's whitespace configuration, stored under
/// `project_meta.whitespace_config_json` and read by load. Load follows
/// TEI P5's whitespace model (`ir::load`); this configuration says whether
/// it honours `xml:space="preserve"` and which elements' content model
/// differs from the TEI P5 table ([`super::content_model`]), and how the
/// operator corrects the gaps ([`super::spacing`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct WhitespaceConfig {
    /// Whether whitespace inside an `xml:space="preserve"` scope is kept.
    pub honour_xml_space: bool,
    /// Content models that replace the table's, by element local name.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub content_model: BTreeMap<String, ContentModel>,
    /// The operator's corrections to the gaps load gives, in list order
    /// ([`super::spacing`]).
    #[serde(rename = "override", skip_serializing_if = "Vec::is_empty")]
    pub overrides: Vec<SpacingOverride>,
}

/// One spacing override: the gap `at` the elements `selector` matches gets
/// a space or none (`space`), where `pattern` matches; or the spaces at
/// their edges are moved outside them (`move_edges_out`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpacingOverride {
    pub selector: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Position>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<bool>,
    /// Matched against the element's own text for `before`, and against
    /// the text that follows it for `after`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub move_edges_out: bool,
}

/// Which gaps of an element an override decides.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Position {
    Before,
    After,
    Around,
}

impl Default for WhitespaceConfig {
    fn default() -> Self {
        Self {
            honour_xml_space: true,
            content_model: BTreeMap::new(),
            overrides: Vec::new(),
        }
    }
}

/// An element's content model, as the operator sets it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ContentModel {
    /// The content admits text.
    Mixed,
    /// The content admits elements only; whitespace in it is no content.
    ElementOnly,
}

/// What load decided for a gap between two nodes: stored in
/// `nodes.ws_before` (the gap before the node) and `nodes.ws_trailing`
/// (the gap before an element's end tag). Read and written only through
/// this type.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum Gap {
    /// Nothing between the two nodes.
    #[default]
    None = 0,
    /// A space; the reading text prints it.
    Space = 1,
    /// A word boundary that prints nothing: the gap between two children
    /// of an element-only element.
    Boundary = 2,
}

impl Gap {
    /// Whether the reading text prints a space here.
    pub fn prints_space(self) -> bool {
        self == Gap::Space
    }

    /// Whether this gap separates two words: a space or a boundary.
    pub fn is_boundary(self) -> bool {
        self != Gap::None
    }
}

impl Gap {
    /// The value stored in `nodes.gap_before`.
    #[must_use]
    pub fn as_i64(self) -> i64 {
        self as i64
    }

    /// The gap a stored `nodes.gap_before` value names; `None` for any other value.
    #[must_use]
    pub fn from_i64(value: i64) -> Option<Self> {
        match value {
            0 => Some(Gap::None),
            1 => Some(Gap::Space),
            2 => Some(Gap::Boundary),
            _ => None,
        }
    }
}

/// Discriminator for `nodes.kind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NodeKind {
    Element,
    Text,
}

impl NodeKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            NodeKind::Element => "element",
            NodeKind::Text => "text",
        }
    }
}

/// Display-unit splitting rule, resolved per file from `view_config`'s
/// `split_config.*` keys.
///
/// - `PerFile` — one chunk per bound source file.
/// - `PerElementMilestone` — one chunk between consecutive sibling milestones (e.g. `<pb/>`);
///   preamble before the first milestone is chunk 0. Optional `attributes` filter narrows which
///   milestone matches count as split points.
/// - `PerElementStructural` — one chunk per node matching the last segment of `path` whose ancestor
///   chain matches the preceding segments (e.g. `text/body/div[type=book]/div[type=chapter]` picks
///   chapter divs under book divs). The containment path pins the tier, so nested same-name
///   elements are distinguished without a depth.
///
/// The `attributes` field on `PerElementMilestone` carries zero or more
/// [`SlotPickerAttribute`] predicates (same op set as a page-setup slot's
/// attribute filter: `Eq`, `Present`, `Absent`); empty means "match on element name
/// only". `PerElementStructural` carries the same predicates per path
/// segment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SplitRule {
    PerFile,
    PerElementMilestone {
        element_name: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        attributes: Vec<SlotPickerAttribute>,
    },
    PerElementStructural {
        /// Root-to-node containment path; the last segment is the split
        /// element. Never empty.
        path: Vec<SplitPathSegment>,
    },
}

/// One segment of a [`SplitRule::PerElementStructural`] path: an element
/// name plus the attribute predicate that must hold at that position in
/// the containment chain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SplitPathSegment {
    pub name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attributes: Vec<SlotPickerAttribute>,
}

/// One row from `source_files`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceFileRow {
    pub id: SourceFileId,
    pub original_path: String,
    pub storage_path: String,
    pub registered: bool,
    pub loaded_at: Option<String>,
    pub content_hash: Option<String>,
    /// File category: `tei`, `odd`, or `css`. Persisted in the
    /// `source_files.category` column.
    pub category: crate::ir::view_files::ViewFileKind,
}

/// One row from `nodes`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeRow {
    pub id: NodeId,
    pub source_file_id: SourceFileId,
    pub parent_id: Option<NodeId>,
    pub ordinal: i64,
    pub doc_order: i64,
    pub subtree_end: i64,
    pub kind: NodeKind,
    pub element_name: Option<String>,
    pub xml_id: Option<String>,
    pub xml_id_collision: u32,
    pub text_value: Option<String>,
    /// Element namespace URI, or `None` for the TEI default namespace
    /// and for unbound element names. Stored in `nodes.namespace`.
    pub namespace: Option<String>,
}

/// One row from `attributes`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttrRow {
    pub node_id: NodeId,
    pub name: String,
    pub value: String,
}

/// One row from `ref_edges`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EdgeRow {
    pub source_node_id: NodeId,
    pub attr_name: String,
    pub position: i64,
    pub target_node_id: Option<NodeId>,
    pub target_external_path: Option<String>,
    pub target_unresolved: bool,
    pub unresolved_reason: Option<String>,
}

/// One diagnostic row for the cross-ref panel on the view
/// config page. Each entry describes one unresolved (or partially
/// resolved) ref-edge whose source node lives in a source file bound
/// to the view.
///
/// Fields cover both pure-unresolved cases (the panel's primary
/// audience) and the "did you mean…?" alternate-match hint:
///
/// * `source_path` — the `original_path` of the source file containing the offending pointer (used
///   to deep-link into the `/projects/{p}/files` page via the `id="file-…"` anchor).
/// * `attr_name`, `position` — locate the failing pointer within the source attribute's
///   space-separated token list.
/// * `raw_target` — the verbatim pointer string as written in the TEI source (e.g.
///   `letters.xml#foo`). Preserved even when the edge ultimately resolved so the operator sees what
///   was attempted.
/// * `target_external_path` — the post-prefix-expansion target string used as a fallback display
///   when `raw_target` is `NULL`.
/// * `unresolved_reason` — classification code: `no_xml_id`, `unregistered_path`, `deregistered`,
///   `unknown_prefix`, `prefix_no_match`, `ambiguous_register`. `None` for a resolved edge or an
///   external-URL edge (external links are recorded but not unresolved).
/// * `resolved_by` — `"rel"` / `"root"` / `"xml_id"` / `None`. Lets the panel distinguish
///   unresolved edges from alternate-match diagnostics.
/// * `alternate_path` — `original_path` of the runner-up source file when both stages matched
///   different files. `None` otherwise.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnresolvedRefDiagnostic {
    pub source_path: String,
    pub attr_name: String,
    pub position: i64,
    pub raw_target: Option<String>,
    pub target_external_path: Option<String>,
    pub unresolved_reason: Option<String>,
    pub resolved_by: Option<String>,
    pub alternate_path: Option<String>,
}

/// Strong newtype for `page_setup_slots.id`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SlotId(pub i64);

/// Strong newtype for `page_setup_grid_items.id`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct GridItemId(pub i64);

/// Strong newtype for `dt_tables.id`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DtTableId(pub i64);

/// Which render pipeline a page-setup slot drives: `Text` renders the
/// picker-resolved subtree; `Table` renders the DaTEI Table the slot's
/// `dt_table_id` references.
///
/// A kind is available per view kind, not universally, and
/// `page_setup::create_slot` / `set_slot_kind` refuse a mismatch:
/// `Text` needs a single-file reading position, so it fits only a
/// `file_based` view. `Table` fits every kind — it resolves its own
/// scope. `FileDriven` paints the window a driving file declared, so it
/// fits only a `file_driven` view, which is the only kind that has
/// one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlotKind {
    Text,
    Table,
    FileDriven,
}

impl SlotKind {
    /// The `page_setup_slots.kind` column value (matches the DDL CHECK).
    pub fn as_sql(self) -> &'static str {
        match self {
            SlotKind::Text => "text",
            SlotKind::Table => "table",
            SlotKind::FileDriven => "file_driven",
        }
    }

    /// Parse a `page_setup_slots.kind` column value.
    pub fn from_sql(s: &str) -> Result<Self, super::error::CoreError> {
        match s {
            "text" => Ok(SlotKind::Text),
            "table" => Ok(SlotKind::Table),
            "file_driven" => Ok(SlotKind::FileDriven),
            other => Err(super::error::CoreError::InvalidConfig(format!("unknown slot kind `{other}`"))),
        }
    }
}

/// One row from `dt_tables` — the stable identity of a DaTEI Table
/// definition. Rows and cells hang off it and are read/written as one
/// definition by `crate::ir::dt_tables`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DtTable {
    pub id: DtTableId,
    pub view_id: ViewId,
    pub name: String,
    /// Optional containment path (`TEI > text > body`); `None` = whole file.
    pub containment_path: Option<String>,
    /// Optional JSON array of `source_file_id`s; `None` = all TEI files
    /// bound to the view.
    pub file_ids_json: Option<String>,
    pub restrict_to_current_chunk: bool,
    /// Table-level display condition (raw CEL-subset text).
    pub condition: String,
    /// Optional JSON blob of table-level style definitions.
    pub style_json: Option<String>,
}

/// One row from `page_setup_grids`. One row per view;
/// presence means the view has a page setup. Layout data lives in
/// `page_setup_grid_items` (row_index/col_start/col_span in a flat
/// 12-column subgrid); the grid name is hardcoded to `"main"` at
/// composer/render time and no dimensions are stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageSetupGrid {
    pub view_id: ViewId,
}

/// Whether a footnote slot renders the entries no reference of the unit
/// reaches, after the linked ones (`Show`) or not at all (`Hide`). An entry
/// reached only through inactive pairs never renders, whatever the setting.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnreachedEntries {
    #[default]
    Show,
    Hide,
}

impl UnreachedEntries {
    /// The `page_setup_slots.unreached_entries` column value (matches the
    /// DDL CHECK).
    pub fn as_sql(self) -> &'static str {
        match self {
            UnreachedEntries::Show => "show",
            UnreachedEntries::Hide => "hide",
        }
    }

    /// Parse a `page_setup_slots.unreached_entries` column value.
    pub fn from_sql(s: &str) -> Result<Self, super::error::CoreError> {
        match s {
            "show" => Ok(UnreachedEntries::Show),
            "hide" => Ok(UnreachedEntries::Hide),
            other => Err(super::error::CoreError::InvalidConfig(format!(
                "unknown unreached_entries `{other}`"
            ))),
        }
    }
}

/// What an image viewer shows when its unit opens: the first of its
/// images (`First`), or nothing until a trigger gives it one (`Empty`,
/// written `none`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ViewerInitial {
    #[default]
    #[serde(rename = "first")]
    First,
    #[serde(rename = "none")]
    Empty,
}

/// One row from `page_setup_slots`. A named slot with
/// flags + picker pattern within a view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageSetupSlot {
    pub id: SlotId,
    pub view_id: ViewId,
    pub name: String,
    /// Which render pipeline the slot drives. `Table` slots render the
    /// DaTEI Table in `dt_table_id` and ignore the picker columns.
    pub kind: SlotKind,
    /// The DaTEI Table a `Table`-kind slot renders. `None` (table
    /// deleted, or not yet assigned) renders an empty cell.
    pub dt_table_id: Option<DtTableId>,
    pub ignore_chunk_boundaries: bool,
    pub dom_equivalent: bool,
    pub keep_only_targets_of_chunk_refs: bool,
    pub keep_only_sources_linking_to_chunk: bool,
    pub unreached_entries: UnreachedEntries,
    pub picker_element: String,
    /// Optional JSON blob (verbatim from `page_setup_slots.picker_attributes_json`).
    /// Deserialised into [`SlotPickerAttribute`] on demand by the slot renderer.
    pub picker_attributes_json: Option<String>,
}

impl PageSetupSlot {
    /// Whether the slot holds footnote entries: a keep-only ref flag is set.
    pub fn is_footnote_slot(&self) -> bool {
        self.keep_only_targets_of_chunk_refs || self.keep_only_sources_linking_to_chunk
    }
}

/// One picker attribute filter — the bounded subset that
/// [`crate::processing::selector_match`] evaluates. Stored as a JSON
/// array of these records in `page_setup_slots.picker_attributes_json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlotPickerAttribute {
    pub attr: String,
    pub op: SlotPickerAttributeOp,
    /// Present iff `op == Eq`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
}

/// Attribute-filter operator. Mirrors the three shapes the
/// value-variant matcher accepts on a per-node basis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SlotPickerAttributeOp {
    /// `@attr='value'` — requires `value` on the record.
    Eq,
    /// `@attr` — attribute present, any value.
    Present,
    /// `not(@attr)` — attribute absent.
    Absent,
}

/// One row from `page_setup_grid_items`. Cells live in
/// the list-of-rows 12-column subgrid model. `row_index` is 0-based
/// and dense across a view; `col_start` is `0..12`; `col_span` is
/// `1..=12`. An item covers `row_span` rows from `row_index`, and every
/// position of the grid is covered by exactly one item (enforced at write
/// time in `page_setup.rs`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageSetupGridItem {
    pub id: GridItemId,
    pub view_id: ViewId,
    pub row_index: u32,
    pub col_start: u32,
    pub col_span: u32,
    /// Rows covered from `row_index` downward; `1` for an ordinary cell.
    pub row_span: u32,
    pub slot_id: Option<SlotId>,
    /// Whether the reader can hide this item behind a toggle.
    pub hideable: bool,
    /// Label of the toggle for a hideable item.
    pub toggle_label: String,
}

/// One chunk from `route_map` — `(root, doc_order_end)` defines the
/// inclusive doc_order range covered by this chunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RouteChunk {
    pub root_node_id: NodeId,
    pub doc_order_end: i64,
}

/// Statistics returned by `IrDb::load_source_file`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LoadStats {
    pub elements: u64,
    pub text_nodes: u64,
    pub attributes: u64,
    pub prefix_defs: u64,
    pub pending_pointers: u64,
    pub xml_id_collisions: u64,
    /// Durable ids this load dropped: ids the file carried before and
    /// does not carry now, so a URL naming one has stopped resolving.
    /// Counted on reload only — on a first load every id is new.
    pub durable_ids_lost: u64,
}

impl std::ops::AddAssign for LoadStats {
    /// Field-wise sum. Centralised so that adding a new field to
    /// `LoadStats` forces every aggregation site to recompile
    /// against this impl (rather than silently dropping the new
    /// field from per-file → per-view → per-project rollups).
    fn add_assign(&mut self, rhs: Self) {
        let LoadStats {
            elements,
            text_nodes,
            attributes,
            prefix_defs,
            pending_pointers,
            xml_id_collisions,
            durable_ids_lost,
        } = rhs;
        self.elements += elements;
        self.text_nodes += text_nodes;
        self.attributes += attributes;
        self.prefix_defs += prefix_defs;
        self.pending_pointers += pending_pointers;
        self.xml_id_collisions += xml_id_collisions;
        self.durable_ids_lost += durable_ids_lost;
    }
}

/// Statistics returned by `IrDb::resolve_references`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ResolveStats {
    pub resolved: u64,
    pub unresolved: u64,
    /// External-URL targets (`http(s)://`, `mailto:`, `ftp://`) — recorded
    /// but neither resolved nor flagged unresolved (we have no authority
    /// over them). Not part of `resolved` or `unresolved`.
    pub external: u64,
    pub unresolved_no_xml_id: u64,
    pub unresolved_unregistered_path: u64,
    pub unresolved_deregistered: u64,
    pub unresolved_unknown_prefix: u64,
    pub unresolved_prefix_no_match: u64,
    /// Resolved by a declared register (`resolved_by = "register"`); part
    /// of `resolved`.
    pub resolved_register: u64,
    /// An id held more than once by the registers; part of `unresolved`.
    pub unresolved_ambiguous_register: u64,
}

/// Type alias used by `query.rs::fetch_attributes_bulk`.
pub type AttrsByNode = HashMap<NodeId, Vec<AttrRow>>;

/// One event emitted by `render_subtree` / `render_range`.
///
/// The IR-backed renderer walks the subtree in document order and emits
/// these events; consumers (e.g. `dom_generator_ir`) translate them to
/// HTML. The renderer never re-parses XML — events are produced from
/// `nodes` + `attributes` rows alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RenderEvent {
    /// Element opening tag. `name` is the raw element name (e.g. `"p"`,
    /// `"persName"`). `xml_id` carries the suffixed `nodes.xml_id` when
    /// the source had `xml:id` (suffixed only on collision). `attrs` is
    /// every attribute row from `attributes` for this node, in stored
    /// order (excluding `xml:id`, which lives in `nodes.xml_id`).
    ///
    /// `namespace` is the element's namespace URI: `None`
    /// for TEI default namespace and unbound elements; `Some(uri)` for
    /// foreign-NS elements (SVG, MathML, …). The emitter uses this to
    /// choose between `<tei-{name}>` and `<tei-x-{name} data-ns="…">`.
    ///
    /// `node_id` is the IR node id (`nodes.id`) — the renderer uses it
    /// to look up per-node marker classes (the `node_marker_classes`
    /// table) at emit time without re-querying the DB. See
    /// `src/ir/node_marker_classes.rs`.
    ///
    /// `durable_id` carries `nodes.durable_id`, the citable identity the
    /// emitter writes as the HTML `id`. It rides on the event for the
    /// same reason `xml_id` does: the emitter must not query per node.
    Open {
        node_id: NodeId,
        name: String,
        namespace: Option<String>,
        xml_id: Option<String>,
        durable_id: Option<String>,
        attrs: Vec<(String, String)>,
        /// Attributes DaTEI itself puts on the element, as full HTML
        /// attribute names (`data-datei-…`) with their values. Written
        /// after the TEI attributes, never mapped through `data-{name}`.
        datei_attrs: Vec<(String, String)>,
    },
    /// Element closing tag matching a prior `Open`. `namespace` must
    /// match the corresponding `Open`'s `namespace` so the emitter can
    /// produce a matching `</tei-{name}>` or `</tei-x-{name}>` tag.
    Close { name: String, namespace: Option<String> },
    /// The text of the text node `node_id`. Whitespace is preserved
    /// verbatim from `nodes.text_value`.
    Text { node_id: NodeId, text: String },
    /// Value-variant label injection (value-variant injection). Emitted by the
    /// renderer immediately after an `Open` when the node matched a
    /// `kind='value'` variant. The `text` field carries the pre-
    /// evaluated label string; the DOM emitter wraps it in
    /// `<datei-label class="datei-label">…</datei-label>`.
    ///
    /// Tiebreak: among all `kind='value'` variants matching
    /// the same node, only the one with the highest `order_idx`
    /// contributes a `LabelInsert`. Zero matches → no injection.
    LabelInsert { text: String },
    /// The thumbnails or links of the images governing the element whose
    /// `Open` precedes it (`elements.{name}.iiif_image`), already painted
    /// and escaped by `viewer::iiif_image::paint_images`; the emitter writes
    /// it verbatim. It prints no text.
    IiifImages { html: String },
    /// A single space: a gap load recorded as [`Gap::Space`] (and, in a
    /// label's events, as [`Gap::Boundary`]), emitted before the node it
    /// precedes or before an element's end tag, or one inserted
    /// by the view's whitespace rules (`crate::processing::whitespace`)
    /// after an element's end tag. Serialised as a bare `" "`.
    Space,
}
