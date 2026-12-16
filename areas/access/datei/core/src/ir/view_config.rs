//! Typed accessor over the `view_config` KV bag.
//!
//! # Wire format
//!
//! `view_config` is a per-view KV bag: `(view_id, key, value)` where
//! `key` is a *dotted path* (e.g. `"css.base_stylesheet"`, `"elements.head.display"`,
//! `"behaviours.persName.target_field"`) and `value` is a string. Most
//! values are scalar-per-row (one row per leaf field); these keys are
//! JSON-at-leaf ([`ViewConfigKey::is_json_at_leaf`] is the predicate):
//!
//! - `view.label_generator` → a `LabelGenerator` struct serialised as JSON.
//! - `view.chunk_sort_preset` → a `ChunkSortPreset` serialised as JSON.
//! - `elements.{name}.disabled_styles` → a `Vec<String>` serialised as JSON.
//! - `elements.{name}.iiif_image` → the element's thumbnails or links, an
//!   [`IiifImageSpec`](crate::processing::dt_value::IiifImageSpec) as JSON.
//! - `milestone_prop.{kind}.attrs` → a `Vec<String>` serialised as JSON.
//! - `container.filter_json` → the attribute-predicate array as JSON.
//! - `search.segment_elements` → a `Vec<String>` serialised as JSON.
//! - `search.result_sets` → the list of result sets as JSON.
//! - `search.unit_listing` → the unit listing's settings as JSON.
//! - `search.scoped_filters` → the dimension ids the view-scoped search offers as filters, as a
//!   JSON list.
//! - `whitespace.rules` → the whitespace rule list as JSON.
//! - `text.from_attribute` → the element/attribute rule list as JSON.
//! - `links.entities` → the element names that link to their register entity, as a JSON list.
//! - `links.references` → the reference rows as JSON.
//! - `view.popover_slots` → the slots shown in a popover, as a JSON list.
//! - `view.image_viewers` → the view's image viewers, as a JSON list.
//! - `view.toggles` → the reader toggles, as a JSON list.
//! - `view.realisation` → the view's realisation settings, as a JSON object.
//! - `finder.fields` → the view's field definitions, as a JSON list.
//!
//! `finder.label` (a string), `finder.page_size` (an integer ≥ 1),
//! `finder.unavailable` (`disable` or `hide`), `finder.layout` (`columns` or
//! `stacked`), `finder.free_text` (a string),
//! `finder.view_order_label` (a string), `finder.count_label` (a string),
//! `panel.table` (a table name), `panel.label` (a string) and
//! `panel.filter_label` (a string) are scalar rows beside it.
//!
//! All other keys decompose scalar fields one-per-row so per-field
//! updates do not require read-modify-write.
//!
//! # Storage convention rules
//!
//! 1. **Closed key universe.** Every legal key is a [`ViewConfigKey`] variant. Unknown keys
//!    discovered on read are *logged and skipped*, not errors (forward compatibility for newer DBs
//!    read by an older binary).
//! 2. **Default = absent.** Writing a value that equals its type's default DELETEs the row. Reads
//!    return `Ok(None)` for absent keys; the caller maps `None` to the type's default. This keeps
//!    the table small and the diff easy to read.
//! 3. **No NULLs.** `value` is `TEXT NOT NULL`. Optional semantics are encoded by row presence
//!    (rule 2).
//! 4. **Element-name discipline.** Element-name segments in dotted keys (e.g. the `head` in
//!    `elements.head.display`) must satisfy [`validate_element_name`] (lowercase ASCII letters /
//!    digits / `-`, starting with a letter, ≤ 64 chars). Same rule applies to filename segments in
//!    `split_config.{filename}.*`. Mirrors TEI's lowercase element convention and prevents key
//!    ambiguity.

use super::container::ContainerDef;
use super::error::CoreError;
use super::types::SourceFileId;

// ---------------------------------------------------------------
// Key universe
// ---------------------------------------------------------------

/// Closed enum: the universe of valid `view_config` keys.
///
/// New keys require a variant here. Unknown keys found on read are
/// logged and skipped; they never panic or surface as errors to
/// callers.
///
/// Variants carrying `element` / `field` / `filename` arguments must
/// pass [`validate_element_name`] (or equivalent) at construction; this
/// is enforced by [`ViewConfigKey::parse`] and by [`set`] / [`delete`]
/// at write-time.
#[derive(Debug, Clone, Hash, PartialEq, Eq)]
pub enum ViewConfigKey {
    // ----- CSS selection -----------------------------------------
    /// `css.base_stylesheet` — name of the project-level base
    /// stylesheet to inherit. Scalar string.
    CssBaseStylesheet,
    /// `css.active` — name of the view's active stylesheet. Scalar

    // ----- Granularity (view-wide) -------------------------------
    /// `granularity.preamble_as_separate_chunk` — when `true`, content
    /// before the first boundary element (milestone or structural)
    /// becomes its own chunk; when `false` (default) it is merged into
    /// the first chunk. Never dropped either way. Scalar bool.
    ///
    /// This is the only view-wide granularity key. Every file carries
    /// its own split rule as
    /// first-class per-file state (`SplitConfig*` variants below),
    /// seeded at bind time by `seed_per_file_split_defaults`.
    GranularityPreambleAsSeparateChunk,

    /// `view.slot_relocation_stale` — set to `true` when a page-setup
    /// slot change (flags, picker, or binding) has invalidated the
    /// `slot_relocation_membership` table, which is too heavy to rebuild
    /// inline on an interactive save. The Page-Setup tab shows a
    /// "recompute layout" control while this is set; the recompute
    /// endpoint rebuilds the table and clears it. Absent/`false` means
    /// the table matches the current slot config. Scalar bool.
    SlotRelocationStale,

    /// `view.display_unit_kind` — how the view is divided into units
    /// (`"file_based"` / `"file_driven"`).
    /// Scalar string, written once at view creation and never updated:
    /// the kind decides which pipeline produces the view's units, so
    /// changing it would mean converting one routing representation
    /// into another.
    ///
    /// `file_based` takes its units from the bound files, as its
    /// [`ViewChunking`](Self::ViewChunking) says. `file_driven` takes them from a loaded driving
    /// file, which declares them — so no key here configures them.
    ///
    /// A view whose row is absent reads as `file_based`, which is what
    /// every view predating the key in fact is; see
    /// `resolve_display_unit_kind`.
    ViewDisplayUnitKind,

    /// `view.chunking` — how a `file_based` view divides its bound files
    /// into units (`"split"` / `"container"` / `"none"`). Scalar string,
    /// written when the view is inserted and never changed afterwards,
    /// like the kind. Read it through [`resolve_chunking`].
    ViewChunking,

    /// `view.column_axis` — which columns a `file_driven` view's
    /// windows show (`"union"` / `"per_window"`). Scalar string.
    ///
    /// `@domains` is declared per window, so two windows of one
    /// driving file may name different column sets — a fragmentary
    /// work aligning a different witness set per window. `union` gives
    /// the view one axis, the ordered union across its windows, with a
    /// column a window does not declare rendered blank; `per_window`
    /// shows each window only what it declares.
    ///
    /// Absent reads as `union`; see [`resolve_column_axis`].
    ViewColumnAxis,

    /// `view.column_control_label` — the text on a `file_driven` view's
    /// column-control button. Scalar string; absent (or whitespace-only)
    /// means the view has no control. See [`resolve_column_control_label`].
    ViewColumnControlLabel,

    /// `view.column_control_css` — author CSS for the column control,
    /// composed into the view stylesheet verbatim. Scalar string; empty means absent. See
    /// [`resolve_column_control_css`].
    ViewColumnControlCss,

    /// `view.unit_select_label` — the label of the reading page's filter of
    /// the view's units. Scalar string; absent (or whitespace-only) means
    /// the view has no filter. See [`resolve_unit_select_label`].
    ViewUnitSelectLabel,

    /// `view.unit_nav` — whether the reading page shows the unit
    /// navigation's Prev, unit label or filter and Next. Scalar `shown`
    /// (default when absent) or `hidden`. See [`resolve_unit_nav`].
    ViewUnitNav,

    /// `view.heading` — the heading of the view's reading pages. Scalar
    /// string; absent (or whitespace-only) means the heading is the view's
    /// label. See [`resolve_view_heading`].
    ViewHeading,

    /// `view.page_width` — whether the view's text is set on a page-width
    /// measure (`page`) or fills the space beside the panel (`full`).
    /// Absent reads as `full`. See [`resolve_page_width`].
    ViewPageWidth,
    /// `view.popover_slots` — the slots a reading page shows in a popover
    /// instead of a grid column. JSON-at-leaf: a list of slot names.
    /// Absent reads as none. Read it through [`resolve_popover_slots`].
    ViewPopoverSlots,
    /// `view.image_viewers` — the image viewers of a reading page: the
    /// image pane beside the text and modal viewers. JSON-at-leaf: a list
    /// of viewers, each with a name, a place, a label, roles, an initial
    /// image and options. Absent reads as none. Parsed and read by
    /// `datei-store`'s `ir::image_viewer`, which validates the options.
    ViewImageViewers,
    /// `view.toggles` — the reader toggles of a reading page. JSON-at-leaf:
    /// a list of [`Toggle`](crate::config::Toggle)s. Absent reads as none.
    /// Read it through [`resolve_toggles`].
    ViewToggles,
    /// `view.realisation` — what the view sets per realisation. JSON-at-leaf:
    /// an object from realisation name to `{level, substitute}`. Absent
    /// reads as none.
    ViewRealisation,

    /// `view.published` — whether the view is published. Scalar bool; absent
    /// (and `false`) means unpublished. Read it through [`resolve_published`].
    ViewPublished,

    // ----- Search ------------------------------------------------
    /// `search.exclude` — whether the view is left out of search. Scalar
    /// bool; absent (and `false`) means the view is searched. Read it
    /// through [`resolve_search_excluded`].
    /// Like every key the index build reads, it is part of
    /// `search_index::fingerprint`.
    SearchExclude,
    /// `search.segment_elements` — names of the elements whose text
    /// becomes search segments. JSON-at-leaf: serialised `Vec<String>`,
    /// never empty, every name case-preserving (TEI names keep their
    /// source case). Absent reads as [`DEFAULT_SEARCH_SEGMENT_ELEMENTS`].
    /// Read it through [`resolve_search_segment_elements`].
    /// Like every key the index build reads, it is part of
    /// `search_index::fingerprint`.
    SearchSegmentElements,
    /// `whitespace.rules` — the view's whitespace rules.
    /// JSON-at-leaf: the list of [`WhitespaceRule`](crate::config::WhitespaceRule)s.
    /// Absent reads as the empty rule set. Read it through
    /// [`resolve_whitespace_rules`].
    WhitespaceRules,
    /// `text.from_attribute` — the elements whose rendered content is the
    /// value of one of their attributes. JSON-at-leaf: the list of
    /// [`TextFromAttributeRule`](crate::config::TextFromAttributeRule)s, at
    /// most one per element. Absent reads as no rules. Read it through
    /// [`resolve_text_from_attribute`].
    TextFromAttribute,
    /// `links.entities` — the elements whose pointer, resolving to one
    /// register entity, renders as a link to it. JSON-at-leaf: a list of
    /// element names. Absent reads as none. Read it through
    /// [`resolve_entity_link_elements`].
    LinksEntities,
    /// `links.references` — the view's reference rows. JSON-at-leaf: the
    /// list of [`ReferenceRow`](crate::config::ReferenceRow)s. Absent reads
    /// as none. Read it through [`resolve_reference_rows`].
    LinksReferences,
    /// `finder.label` — the label that switches the view's finder on.
    /// Scalar string; absent (or whitespace-only) means no finder. Read it
    /// through [`resolve_finder`].
    FinderLabel,
    /// `finder.page_size` — how many units the finder lists at once.
    /// Scalar integer ≥ 1; required when `finder.label` is set. Read it
    /// through [`resolve_finder`].
    FinderPageSize,
    /// `finder.unavailable` — what the finder does with the options of a
    /// text filter that cannot combine with the current query. Scalar
    /// `disable` (default when absent) or `hide`; needs `finder.label`.
    /// Read it through [`resolve_finder`].
    FinderUnavailable,
    /// `finder.layout` — whether the finder's filters and results sit side
    /// by side on a wide viewport. Scalar `columns` (default when absent) or
    /// `stacked`; needs `finder.label`. Read it through [`resolve_finder`].
    FinderLayout,
    /// `finder.free_text` — switches on the finder's free-text filter and is
    /// its label. Scalar string; blank or absent reads as none; needs
    /// `finder.label`. Read it through [`resolve_finder`].
    FinderFreeText,
    /// `finder.view_order_label` — the name of the view's own order of
    /// units in the finder's sort select. Scalar string; blank or absent
    /// reads as [`DEFAULT_VIEW_ORDER_LABEL`]; needs `finder.label`. Read it
    /// through [`resolve_finder`].
    FinderViewOrderLabel,
    /// `finder.count_label` — what the finder's result count counts, shown
    /// after the number. Scalar string; blank or absent reads as none; needs
    /// `finder.label`. Read it through [`resolve_finder`].
    FinderCountLabel,
    /// `finder.fields` — the view's field definitions. JSON-at-leaf: a list
    /// of [`FieldDef`](super::fields::FieldDef)s. Absent reads as none. Read
    /// it through [`resolve_finder_fields`].
    FinderFields,
    /// `panel.table` — the name of one of the view's tables that fills the
    /// start-edge panel. Scalar string; absent (or whitespace-only) leaves
    /// the panel to the panel TOC. Read it through [`resolve_panel_table`].
    PanelTable,
    /// `panel.label` — the panel's name on its switch button and as its
    /// summary; overrides a panel TOC's own name. Scalar string; absent
    /// (or whitespace-only) means the table's or TOC's name. Read it
    /// through [`resolve_panel_label`].
    PanelLabel,
    /// `panel.filter_label` — the label and placeholder of the input that
    /// narrows the panel's entries by typed text; its presence gives the
    /// panel that input. Scalar string; absent (or whitespace-only) means
    /// no input. Read it through [`resolve_panel_filter_label`].
    PanelFilterLabel,
    /// `search.result_sets` — the view's reader-search result sets.
    /// JSON-at-leaf: the list of [`ResultSet`](super::search_result_sets::ResultSet)s.
    /// Absent reads as the empty list. Read it through
    /// [`resolve_search_result_sets`]. Evaluated at query time, so it is not
    /// part of `search_index::fingerprint`.
    SearchResultSets,
    /// `search.unit_listing` — the settings of the view's unit listing.
    /// JSON-at-leaf: a [`UnitListing`](super::search_dimensions::UnitListing).
    /// Absent reads as the default listing. It takes effect only while the
    /// view configures no result set, and is kept otherwise. Read it
    /// through [`resolve_search_unit_listing`]. Evaluated at query time, so
    /// it is not part of `search_index::fingerprint`.
    SearchUnitListing,
    /// `search.scoped_label` — the label of the view's view-scoped search.
    /// Scalar string; absent (or whitespace-only) means the view has none.
    /// Read it through [`resolve_search_scoped_label`]. Evaluated at query
    /// time, so it is not part of `search_index::fingerprint`.
    SearchScopedLabel,
    /// `search.scoped_result_name` — what one result of the view-scoped
    /// search is, named for its help (e.g. "a letter"). Scalar string;
    /// absent (or whitespace-only) means the help describes a result in
    /// general. Needs `search.scoped_label`. Read it through
    /// [`resolve_search_scoped_result_name`]; read at render.
    SearchScopedResultName,
    /// `search.scoped_filters` — the filter dimensions the view-scoped
    /// search offers, in the order offered. JSON-at-leaf: a list of
    /// dimension ids, each a filter dimension of the project, none twice.
    /// Absent reads as none. Read it through
    /// [`resolve_search_scoped_filters`]. Evaluated at query time, so it is
    /// not part of `search_index::fingerprint`.
    SearchScopedFilters,

    // ----- Container definition (container chunking) -------------
    // Meaningful only for a `file_based` view whose chunking is
    // `container`; the save path rejects a container write against any
    // other view.
    /// `container.element` — the element whose occurrences are the
    /// view's chunks. Scalar string.
    ContainerElement,
    /// `container.filter_json` — JSON array of `{attr, op, value?}`
    /// predicates narrowing which occurrences count. JSON at leaf.
    ContainerFilterJson,

    // ----- Per-file split rules (first-class post-PR-B) ----------
    /// `split_config.{source_file_id}.mode` — per-file chunking mode
    /// (`"per_file"` / `"per_element"`). Scalar string. Keyed by
    /// numeric IR `source_file_id` (stable across renames) rather
    /// than filename.
    SplitConfigMode { source_file_id: SourceFileId },
    /// `split_config.{source_file_id}.split_element` — per-file
    /// split-element name. Scalar string.
    SplitConfigSplitElement { source_file_id: SourceFileId },
    /// `split_config.{source_file_id}.split_path` — per-file containment
    /// path for a structural split target. JSON-at-leaf: serialised
    /// `Vec<crate::config::SplitSegment>` (root-to-node
    /// `element[attributes]` chain, last segment = split element). Absent
    /// or single-segment behaves like a bare `split_element` split.
    SplitConfigSplitPath { source_file_id: SourceFileId },
    /// `split_config.{source_file_id}.split_element_attributes` —
    /// optional attribute-predicate filter narrowing which nodes
    /// matching `split_element` count as split points. JSON-at-leaf:
    /// serialised `Vec<SlotPickerAttribute>` (same shape as the
    /// Page-Setup slot picker's `picker_attributes_json`). Absent /
    /// empty means "no filter".
    SplitConfigSplitElementAttributes { source_file_id: SourceFileId },

    // ----- Behaviour configuration -------------------------------
    /// `behaviours.{element}.{field}` — per-element behaviour
    /// field (e.g. `target_field`, `display`). Scalar string.
    BehaviourField { element: String, field: String },

    // ----- Choice element configuration --------------------------
    /// `choice.{field}` — global choice rendering field (e.g.
    /// `preferred_child`). Scalar string.
    ChoiceField { field: String },

    // ----- Font configuration ------------------------------------
    /// `font.{field}` — global font field (e.g. `family`, `size`).
    /// Scalar string.
    FontField { field: String },

    // ----- Per-element overrides ---------------------------------
    /// `elements.{name}.{field}` — per-element scalar override (e.g.
    /// `display`, `font_weight`, `margin_top`). Scalar string.
    ElementScalar { name: String, field: String },

    // ----- View metadata -----------------------------------------
    /// `view.label_generator` — full `LabelGenerator` struct.
    /// **JSON-at-leaf** (struct with internal lists).
    ViewLabelGenerator,
    /// `view.column_heading_generator` — full `LabelGenerator` struct,
    /// evaluated against a column's stored declaration rather than a
    /// node of the corpus. **JSON-at-leaf**.
    ViewColumnHeadingGenerator,
    /// `view.chunk_sort_preset` — full [`crate::config::ChunkSortPreset`]
    /// struct (ordered list of [`crate::config::SortKey`]).
    /// **JSON-at-leaf** (struct with internal list). Layer A (chunk
    /// preset): preset generator that populates
    /// `chunk_orders` on repopulation only, never read at render
    /// time (see `tests/preset_no_read_at_render.rs`).
    ViewChunkSortPreset,

    // ----- Milestone handling (per-kind) -------------------------
    /// `milestone_prop.{kind}.mode` — per-milestone-kind propagation
    /// mode (`"all"` / `"some"` / `"none"`). Scalar string. `{kind}` is
    /// the lowercase milestone element name, or `milestone-{unit}` for
    /// the generic `<milestone>` element keyed per `@unit`.
    MilestonePropMode { kind: String },
    /// `milestone_prop.{kind}.attrs` — attribute names to propagate
    /// when the mode is `some`. JSON-at-leaf: serialised `Vec<String>`.
    MilestonePropAttrs { kind: String },
    /// `milestone_prop.{kind}.carry_in` — re-emit the last upstream
    /// milestone of this kind as an element at chunk top. Scalar bool.
    MilestonePropCarryIn { kind: String },
}

/// Errors returned by [`ViewConfigKey::parse`].
///
/// Surfaced to callers that walk arbitrary rows (boot-time scan,
/// [`read_all`]); both of those translate `parse` errors into a
/// log-and-skip per the unknown-key contract.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseKeyError {
    /// Top-level prefix is not a known key family. E.g.
    /// `parse("futurekey.foo")`.
    UnknownPrefix(String),
    /// Within a known prefix, the structural arity or the leaf
    /// field name was unexpected. E.g.
    /// `parse("css.unknown_field")` or `parse("elements.head")`.
    UnknownLeaf(String),
    /// An element-name (or filename) segment failed
    /// [`validate_element_name`]. E.g. `parse("elements.HEAD.display")`.
    InvalidElementName(String),
}

impl std::fmt::Display for ParseKeyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ParseKeyError::UnknownPrefix(s) => write!(f, "unknown view_config key prefix: {s}"),
            ParseKeyError::UnknownLeaf(s) => write!(f, "unknown view_config key leaf: {s}"),
            ParseKeyError::InvalidElementName(s) => {
                write!(f, "invalid element/file name in view_config key: {s}")
            }
        }
    }
}

impl std::error::Error for ParseKeyError {}

/// Errors returned by [`FromConfigValue`] implementations.
///
/// The set is intentionally small — typed config values are
/// produced by the binary's own writers (no human-edited strings),
/// so the only failure mode in practice is "binary read a row written
/// by a newer binary using a newer format".
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseError {
    /// String could not be parsed into the target scalar type.
    /// Carries the input verbatim for diagnostics.
    InvalidScalar { input: String, target: &'static str },
    /// JSON-at-leaf value failed to deserialise.
    InvalidJson(String),
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ParseError::InvalidScalar { input, target } => {
                write!(f, "cannot parse {input:?} as {target}")
            }
            ParseError::InvalidJson(msg) => write!(f, "invalid json: {msg}"),
        }
    }
}

impl std::error::Error for ParseError {}

impl From<ParseError> for CoreError {
    fn from(e: ParseError) -> Self {
        CoreError::InvalidConfig(e.to_string())
    }
}

// ---------------------------------------------------------------
// Element-name validation
// ---------------------------------------------------------------

/// Maximum byte length of an element-name / filename segment in a
/// dotted key. 64 is plenty for TEI element names (longest standard
/// ones are < 20 chars) and for reasonable filenames.
pub const MAX_SEGMENT_LEN: usize = 64;

/// Validate an element-name segment.
///
/// Rule: lowercase ASCII letters,
/// digits, and `-` only; must start with a letter; ≤ 64 chars.
///
/// - Accepts: `head`, `pers-name`, `div2`.
/// - Rejects: `HEAD` (uppercase), `Hēad` (non-ASCII), `head!` (punctuation), `1head` (digit-start),
///   `""` (empty), `aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa` (65 chars).
///
/// This mirrors TEI's lowercase-element convention and prevents
/// SQL-key ambiguity in the dotted representation
/// (`elements.head.display` vs `elements.head` would clash without
/// a structural rule on segment shapes).
pub fn validate_element_name(name: &str) -> Result<(), ParseKeyError> {
    if name.is_empty() || name.len() > MAX_SEGMENT_LEN {
        return Err(ParseKeyError::InvalidElementName(name.to_string()));
    }
    let mut chars = name.chars();
    let first = chars.next().unwrap();
    if !first.is_ascii_lowercase() {
        return Err(ParseKeyError::InvalidElementName(name.to_string()));
    }
    for ch in chars {
        if !(ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-') {
            return Err(ParseKeyError::InvalidElementName(name.to_string()));
        }
    }
    Ok(())
}

/// Validate a *field-name* segment (e.g. `default_display`,
/// `font_weight`, `target_field`).
///
/// Field names are language-level identifiers (snake_case Rust
/// fields), not TEI element names, so they may contain underscores.
/// Same shape otherwise: lowercase ASCII letters, digits, `-`, `_`;
/// must start with a letter; ≤ 64 chars.
///
/// Accepts: `display`, `default_display`, `font-weight`,
/// `target_field`.
/// Rejects: `Display` (uppercase), `1display` (digit-start),
/// `display!` (punctuation), `""` (empty).
pub fn validate_field_name(name: &str) -> Result<(), ParseKeyError> {
    if name.is_empty() || name.len() > MAX_SEGMENT_LEN {
        return Err(ParseKeyError::InvalidElementName(name.to_string()));
    }
    let mut chars = name.chars();
    let first = chars.next().unwrap();
    if !first.is_ascii_lowercase() {
        return Err(ParseKeyError::InvalidElementName(name.to_string()));
    }
    for ch in chars {
        if !(ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-' || ch == '_') {
            return Err(ParseKeyError::InvalidElementName(name.to_string()));
        }
    }
    Ok(())
}

/// Validate a numeric `source_file_id` segment in
/// `split_config.{source_file_id}.*`.
///
/// Must be a non-empty string of ASCII digits parsing to a positive
/// `i64` (matches `SourceFileId(i64)` in the IR). Length ≤ 64.
///
/// Accepts: `1`, `42`, `999999`.
/// Rejects: `` (empty), `0`, `-1`, `1.5`, `a1`, `01` (leading zero).
fn validate_source_file_id_segment(name: &str) -> Result<SourceFileId, ParseKeyError> {
    if name.is_empty() || name.len() > MAX_SEGMENT_LEN {
        return Err(ParseKeyError::InvalidElementName(name.to_string()));
    }
    // Reject leading zeros (other than the single-char "0" which we
    // also reject below as non-positive) — canonical decimal only.
    if name.starts_with('0') {
        return Err(ParseKeyError::InvalidElementName(name.to_string()));
    }
    if !name.bytes().all(|b| b.is_ascii_digit()) {
        return Err(ParseKeyError::InvalidElementName(name.to_string()));
    }
    let n: i64 = name.parse().map_err(|_| ParseKeyError::InvalidElementName(name.to_string()))?;
    if n <= 0 {
        return Err(ParseKeyError::InvalidElementName(name.to_string()));
    }
    Ok(SourceFileId(n))
}

// ---------------------------------------------------------------
// Key serialisation
// ---------------------------------------------------------------

impl ViewConfigKey {
    /// Encode the key as its dotted-path representation. Round-trips
    /// through [`ViewConfigKey::parse`] for every legal variant.
    pub fn to_dotted(&self) -> String {
        match self {
            // CSS
            ViewConfigKey::CssBaseStylesheet => "css.base_stylesheet".into(),
            // Granularity (view-wide) — only `preamble_as_separate_chunk` remains
            ViewConfigKey::GranularityPreambleAsSeparateChunk => "granularity.preamble_as_separate_chunk".into(),
            // Per-file split (keyed by numeric source_file_id)
            ViewConfigKey::SplitConfigMode { source_file_id } => {
                format!("split_config.{}.mode", source_file_id.0)
            }
            ViewConfigKey::SplitConfigSplitElement { source_file_id } => {
                format!("split_config.{}.split_element", source_file_id.0)
            }
            ViewConfigKey::SplitConfigSplitPath { source_file_id } => {
                format!("split_config.{}.split_path", source_file_id.0)
            }
            ViewConfigKey::SplitConfigSplitElementAttributes { source_file_id } => {
                format!("split_config.{}.split_element_attributes", source_file_id.0)
            }
            // Behaviours / choice / font
            ViewConfigKey::BehaviourField { element, field } => {
                format!("behaviours.{element}.{field}")
            }
            ViewConfigKey::ChoiceField { field } => format!("choice.{field}"),
            ViewConfigKey::FontField { field } => format!("font.{field}"),
            // Elements
            ViewConfigKey::ElementScalar { name, field } => {
                format!("elements.{name}.{field}")
            }
            // View metadata
            ViewConfigKey::ViewLabelGenerator => "view.label_generator".into(),
            ViewConfigKey::ViewColumnHeadingGenerator => "view.column_heading_generator".into(),
            ViewConfigKey::ViewChunkSortPreset => "view.chunk_sort_preset".into(),
            ViewConfigKey::SlotRelocationStale => "view.slot_relocation_stale".into(),
            ViewConfigKey::ViewDisplayUnitKind => "view.display_unit_kind".into(),
            ViewConfigKey::ViewChunking => "view.chunking".into(),
            ViewConfigKey::ViewColumnAxis => "view.column_axis".into(),
            ViewConfigKey::ViewColumnControlLabel => "view.column_control_label".into(),
            ViewConfigKey::ViewColumnControlCss => "view.column_control_css".into(),
            ViewConfigKey::ViewUnitSelectLabel => "view.unit_select_label".into(),
            ViewConfigKey::ViewUnitNav => "view.unit_nav".into(),
            ViewConfigKey::ViewHeading => "view.heading".into(),
            ViewConfigKey::ViewPageWidth => "view.page_width".into(),
            ViewConfigKey::ViewPublished => "view.published".into(),
            ViewConfigKey::ViewPopoverSlots => "view.popover_slots".into(),
            ViewConfigKey::ViewImageViewers => "view.image_viewers".into(),
            ViewConfigKey::ViewToggles => "view.toggles".into(),
            ViewConfigKey::ViewRealisation => "view.realisation".into(),
            ViewConfigKey::SearchExclude => "search.exclude".into(),
            ViewConfigKey::SearchSegmentElements => "search.segment_elements".into(),
            ViewConfigKey::SearchResultSets => "search.result_sets".into(),
            ViewConfigKey::WhitespaceRules => "whitespace.rules".into(),
            ViewConfigKey::TextFromAttribute => "text.from_attribute".into(),
            ViewConfigKey::LinksEntities => "links.entities".into(),
            ViewConfigKey::LinksReferences => "links.references".into(),
            ViewConfigKey::FinderLabel => "finder.label".into(),
            ViewConfigKey::FinderPageSize => "finder.page_size".into(),
            ViewConfigKey::FinderUnavailable => "finder.unavailable".into(),
            ViewConfigKey::FinderLayout => "finder.layout".into(),
            ViewConfigKey::FinderFreeText => "finder.free_text".into(),
            ViewConfigKey::FinderViewOrderLabel => "finder.view_order_label".into(),
            ViewConfigKey::FinderCountLabel => "finder.count_label".into(),
            ViewConfigKey::FinderFields => "finder.fields".into(),
            ViewConfigKey::PanelTable => "panel.table".into(),
            ViewConfigKey::PanelLabel => "panel.label".into(),
            ViewConfigKey::PanelFilterLabel => "panel.filter_label".into(),
            ViewConfigKey::SearchUnitListing => "search.unit_listing".into(),
            ViewConfigKey::SearchScopedLabel => "search.scoped_label".into(),
            ViewConfigKey::SearchScopedResultName => "search.scoped_result_name".into(),
            ViewConfigKey::SearchScopedFilters => "search.scoped_filters".into(),
            ViewConfigKey::ContainerElement => "container.element".into(),
            ViewConfigKey::ContainerFilterJson => "container.filter_json".into(),
            // Milestone handling (keyed by milestone kind)
            ViewConfigKey::MilestonePropMode { kind } => {
                format!("milestone_prop.{kind}.mode")
            }
            ViewConfigKey::MilestonePropAttrs { kind } => {
                format!("milestone_prop.{kind}.attrs")
            }
            ViewConfigKey::MilestonePropCarryIn { kind } => {
                format!("milestone_prop.{kind}.carry_in")
            }
        }
    }

    /// Parse a dotted-path back into a [`ViewConfigKey`].
    ///
    /// Returns:
    /// - [`ParseKeyError::UnknownPrefix`] for unknown top-level families (e.g. `"futurekey.foo"`).
    /// - [`ParseKeyError::UnknownLeaf`] for known prefixes with an unrecognised leaf or wrong
    ///   arity.
    /// - [`ParseKeyError::InvalidElementName`] when an element / filename / field segment fails
    ///   [`validate_element_name`].
    pub fn parse(dotted: &str) -> Result<Self, ParseKeyError> {
        let parts: Vec<&str> = dotted.split('.').collect();
        if parts.is_empty() || parts[0].is_empty() {
            return Err(ParseKeyError::UnknownPrefix(dotted.to_string()));
        }
        match parts[0] {
            "css" => match parts.as_slice() {
                ["css", "base_stylesheet"] => Ok(ViewConfigKey::CssBaseStylesheet),
                _ => Err(ParseKeyError::UnknownLeaf(dotted.to_string())),
            },
            "granularity" => match parts.as_slice() {
                ["granularity", "preamble_as_separate_chunk"] => Ok(ViewConfigKey::GranularityPreambleAsSeparateChunk),
                _ => Err(ParseKeyError::UnknownLeaf(dotted.to_string())),
            },
            "search" => match parts.as_slice() {
                ["search", "exclude"] => Ok(ViewConfigKey::SearchExclude),
                ["search", "segment_elements"] => Ok(ViewConfigKey::SearchSegmentElements),
                ["search", "result_sets"] => Ok(ViewConfigKey::SearchResultSets),
                ["search", "unit_listing"] => Ok(ViewConfigKey::SearchUnitListing),
                ["search", "scoped_label"] => Ok(ViewConfigKey::SearchScopedLabel),
                ["search", "scoped_result_name"] => Ok(ViewConfigKey::SearchScopedResultName),
                ["search", "scoped_filters"] => Ok(ViewConfigKey::SearchScopedFilters),
                _ => Err(ParseKeyError::UnknownLeaf(dotted.to_string())),
            },
            "whitespace" => match parts.as_slice() {
                ["whitespace", "rules"] => Ok(ViewConfigKey::WhitespaceRules),
                _ => Err(ParseKeyError::UnknownLeaf(dotted.to_string())),
            },
            "text" => match parts.as_slice() {
                ["text", "from_attribute"] => Ok(ViewConfigKey::TextFromAttribute),
                _ => Err(ParseKeyError::UnknownLeaf(dotted.to_string())),
            },
            "links" => match parts.as_slice() {
                ["links", "entities"] => Ok(ViewConfigKey::LinksEntities),
                ["links", "references"] => Ok(ViewConfigKey::LinksReferences),
                _ => Err(ParseKeyError::UnknownLeaf(dotted.to_string())),
            },
            "finder" => match parts.as_slice() {
                ["finder", "label"] => Ok(ViewConfigKey::FinderLabel),
                ["finder", "page_size"] => Ok(ViewConfigKey::FinderPageSize),
                ["finder", "unavailable"] => Ok(ViewConfigKey::FinderUnavailable),
                ["finder", "layout"] => Ok(ViewConfigKey::FinderLayout),
                ["finder", "free_text"] => Ok(ViewConfigKey::FinderFreeText),
                ["finder", "view_order_label"] => Ok(ViewConfigKey::FinderViewOrderLabel),
                ["finder", "count_label"] => Ok(ViewConfigKey::FinderCountLabel),
                ["finder", "fields"] => Ok(ViewConfigKey::FinderFields),
                _ => Err(ParseKeyError::UnknownLeaf(dotted.to_string())),
            },
            "panel" => match parts.as_slice() {
                ["panel", "table"] => Ok(ViewConfigKey::PanelTable),
                ["panel", "label"] => Ok(ViewConfigKey::PanelLabel),
                ["panel", "filter_label"] => Ok(ViewConfigKey::PanelFilterLabel),
                _ => Err(ParseKeyError::UnknownLeaf(dotted.to_string())),
            },
            "container" => match parts.as_slice() {
                ["container", "element"] => Ok(ViewConfigKey::ContainerElement),
                ["container", "filter_json"] => Ok(ViewConfigKey::ContainerFilterJson),
                _ => Err(ParseKeyError::UnknownLeaf(dotted.to_string())),
            },
            "split_config" => {
                // split_config.{source_file_id}.{leaf} — exactly three
                // segments, with the middle one a canonical positive
                // decimal i64.
                if parts.len() != 3 {
                    return Err(ParseKeyError::UnknownLeaf(dotted.to_string()));
                }
                let source_file_id = validate_source_file_id_segment(parts[1])?;
                match parts[2] {
                    "mode" => Ok(ViewConfigKey::SplitConfigMode { source_file_id }),
                    "split_element" => Ok(ViewConfigKey::SplitConfigSplitElement { source_file_id }),
                    "split_path" => Ok(ViewConfigKey::SplitConfigSplitPath { source_file_id }),
                    "split_element_attributes" => {
                        Ok(ViewConfigKey::SplitConfigSplitElementAttributes { source_file_id })
                    }
                    _ => Err(ParseKeyError::UnknownLeaf(dotted.to_string())),
                }
            }
            "behaviours" => {
                // behaviours.{element}.{field}
                if parts.len() != 3 {
                    return Err(ParseKeyError::UnknownLeaf(dotted.to_string()));
                }
                validate_element_name(parts[1])?;
                validate_field_name(parts[2])?;
                Ok(ViewConfigKey::BehaviourField { element: parts[1].to_string(), field: parts[2].to_string() })
            }
            "choice" => {
                if parts.len() != 2 {
                    return Err(ParseKeyError::UnknownLeaf(dotted.to_string()));
                }
                validate_field_name(parts[1])?;
                Ok(ViewConfigKey::ChoiceField { field: parts[1].to_string() })
            }
            "font" => {
                if parts.len() != 2 {
                    return Err(ParseKeyError::UnknownLeaf(dotted.to_string()));
                }
                validate_field_name(parts[1])?;
                Ok(ViewConfigKey::FontField { field: parts[1].to_string() })
            }
            "elements" => {
                // elements.{name}.{field}  -- scalar
                if parts.len() != 3 {
                    return Err(ParseKeyError::UnknownLeaf(dotted.to_string()));
                }
                validate_element_name(parts[1])?;
                let name = parts[1].to_string();
                validate_field_name(parts[2])?;
                Ok(ViewConfigKey::ElementScalar { name, field: parts[2].to_string() })
            }
            "view" => match parts.as_slice() {
                ["view", "label_generator"] => Ok(ViewConfigKey::ViewLabelGenerator),
                ["view", "column_heading_generator"] => Ok(ViewConfigKey::ViewColumnHeadingGenerator),
                ["view", "chunk_sort_preset"] => Ok(ViewConfigKey::ViewChunkSortPreset),
                ["view", "slot_relocation_stale"] => Ok(ViewConfigKey::SlotRelocationStale),
                ["view", "display_unit_kind"] => Ok(ViewConfigKey::ViewDisplayUnitKind),
                ["view", "chunking"] => Ok(ViewConfigKey::ViewChunking),
                ["view", "column_axis"] => Ok(ViewConfigKey::ViewColumnAxis),
                ["view", "column_control_label"] => Ok(ViewConfigKey::ViewColumnControlLabel),
                ["view", "unit_select_label"] => Ok(ViewConfigKey::ViewUnitSelectLabel),
                ["view", "unit_nav"] => Ok(ViewConfigKey::ViewUnitNav),
                ["view", "heading"] => Ok(ViewConfigKey::ViewHeading),
                ["view", "page_width"] => Ok(ViewConfigKey::ViewPageWidth),
                ["view", "published"] => Ok(ViewConfigKey::ViewPublished),
                ["view", "popover_slots"] => Ok(ViewConfigKey::ViewPopoverSlots),
                ["view", "image_viewers"] => Ok(ViewConfigKey::ViewImageViewers),
                ["view", "toggles"] => Ok(ViewConfigKey::ViewToggles),
                ["view", "realisation"] => Ok(ViewConfigKey::ViewRealisation),
                ["view", "column_control_css"] => Ok(ViewConfigKey::ViewColumnControlCss),
                _ => Err(ParseKeyError::UnknownLeaf(dotted.to_string())),
            },
            "milestone_prop" => {
                // milestone_prop.{kind}.{leaf} — exactly three segments.
                // `{kind}` is a lowercase element name or a
                // `milestone-{unit}` per-unit kind; both satisfy
                // `validate_element_name` ([a-z][a-z0-9-]*).
                if parts.len() != 3 {
                    return Err(ParseKeyError::UnknownLeaf(dotted.to_string()));
                }
                validate_element_name(parts[1])?;
                let kind = parts[1].to_string();
                match parts[2] {
                    "mode" => Ok(ViewConfigKey::MilestonePropMode { kind }),
                    "attrs" => Ok(ViewConfigKey::MilestonePropAttrs { kind }),
                    "carry_in" => Ok(ViewConfigKey::MilestonePropCarryIn { kind }),
                    _ => Err(ParseKeyError::UnknownLeaf(dotted.to_string())),
                }
            }
            _ => Err(ParseKeyError::UnknownPrefix(dotted.to_string())),
        }
    }

    /// Returns `true` for the JSON-at-leaf variants — the match arms
    /// below are the authoritative list, mirrored in the module
    /// header. Used by callers that need to switch between scalar and
    /// JSON wire formats without a manual `match`.
    pub fn is_json_at_leaf(&self) -> bool {
        if let ViewConfigKey::ElementScalar { field, .. } = self {
            return field == ELEMENT_IIIF_IMAGE_FIELD;
        }
        matches!(
            self,
            ViewConfigKey::ViewLabelGenerator
                | ViewConfigKey::ViewColumnHeadingGenerator
                | ViewConfigKey::ViewChunkSortPreset
                | ViewConfigKey::MilestonePropAttrs { .. }
                | ViewConfigKey::ContainerFilterJson
                | ViewConfigKey::SearchSegmentElements
                | ViewConfigKey::SearchResultSets
                | ViewConfigKey::SearchUnitListing
                | ViewConfigKey::SearchScopedFilters
                | ViewConfigKey::WhitespaceRules
                | ViewConfigKey::TextFromAttribute
                | ViewConfigKey::LinksEntities
                | ViewConfigKey::ViewPopoverSlots
                | ViewConfigKey::ViewImageViewers
                | ViewConfigKey::ViewToggles
                | ViewConfigKey::ViewRealisation
                | ViewConfigKey::LinksReferences
                | ViewConfigKey::FinderFields
        )
    }
}

// ---------------------------------------------------------------
// Typed value traits
// ---------------------------------------------------------------

/// Convert a stored `value` column into a typed Rust value.
///
/// Implementations should:
/// - Be a total inverse of [`ToConfigValue::to_config_value`] over the type's full domain.
/// - Reject malformed input with [`ParseError::InvalidScalar`] / [`ParseError::InvalidJson`]; never
///   panic.
pub trait FromConfigValue: Sized {
    fn from_config_value(s: &str) -> Result<Self, ParseError>;
}

/// Convert a typed Rust value into the stored `value` string.
///
/// `is_default` returns `true` iff the value equals the type's
/// "default representation"; when [`set`] sees a default value it
/// DELETEs the row rather than writing it (the default-is-absent
/// rule). Document each `is_default` per impl (e.g. `false` for
/// `bool`, `None` for `Option<T>`).
pub trait ToConfigValue {
    fn to_config_value(&self) -> String;
    fn is_default(&self) -> bool;
}

// --- bool: "true" / "false". Default = false. -------------------
impl FromConfigValue for bool {
    fn from_config_value(s: &str) -> Result<Self, ParseError> {
        match s {
            "true" => Ok(true),
            "false" => Ok(false),
            _ => Err(ParseError::InvalidScalar { input: s.to_string(), target: "bool" }),
        }
    }
}
impl ToConfigValue for bool {
    fn to_config_value(&self) -> String {
        if *self { "true" } else { "false" }.into()
    }
    /// Default for `bool` is `false`.
    fn is_default(&self) -> bool {
        !*self
    }
}

// --- String: identity. Default = empty. -------------------------
impl FromConfigValue for String {
    fn from_config_value(s: &str) -> Result<Self, ParseError> {
        Ok(s.to_string())
    }
}
impl ToConfigValue for String {
    fn to_config_value(&self) -> String {
        self.clone()
    }
    /// Default for `String` is the empty string.
    fn is_default(&self) -> bool {
        self.is_empty()
    }
}

// --- i64 / u32 / f64 -------------------------------------------
impl FromConfigValue for i64 {
    fn from_config_value(s: &str) -> Result<Self, ParseError> {
        s.parse()
            .map_err(|_| ParseError::InvalidScalar { input: s.to_string(), target: "i64" })
    }
}
impl ToConfigValue for i64 {
    fn to_config_value(&self) -> String {
        self.to_string()
    }
    /// Default for `i64` is `0`.
    fn is_default(&self) -> bool {
        *self == 0
    }
}

impl FromConfigValue for u32 {
    fn from_config_value(s: &str) -> Result<Self, ParseError> {
        s.parse()
            .map_err(|_| ParseError::InvalidScalar { input: s.to_string(), target: "u32" })
    }
}
impl ToConfigValue for u32 {
    fn to_config_value(&self) -> String {
        self.to_string()
    }
    /// Default for `u32` is `0`.
    fn is_default(&self) -> bool {
        *self == 0
    }
}

impl FromConfigValue for f64 {
    fn from_config_value(s: &str) -> Result<Self, ParseError> {
        s.parse()
            .map_err(|_| ParseError::InvalidScalar { input: s.to_string(), target: "f64" })
    }
}
impl ToConfigValue for f64 {
    fn to_config_value(&self) -> String {
        // Use Display, which gives round-trippable representations
        // for the f64 values we actually store (small em sizes).
        self.to_string()
    }
    /// Default for `f64` is `0.0`. NaN is treated as non-default
    /// (callers shouldn't store NaN; if they do, the row is kept).
    fn is_default(&self) -> bool {
        *self == 0.0
    }
}

// --- Option<T> --------------------------------------------------
// `None` is the default; `Some(x)` writes via T's encoding.
impl<T: FromConfigValue> FromConfigValue for Option<T> {
    fn from_config_value(s: &str) -> Result<Self, ParseError> {
        // An empty string round-trips to None to keep the wire
        // format minimal; concrete leaf types that need to
        // distinguish empty-string from None should NOT be wrapped
        // in Option<String> (use String + rule 2 instead).
        if s.is_empty() {
            Ok(None)
        } else {
            T::from_config_value(s).map(Some)
        }
    }
}
impl<T: ToConfigValue> ToConfigValue for Option<T> {
    fn to_config_value(&self) -> String {
        match self {
            None => String::new(),
            Some(t) => t.to_config_value(),
        }
    }
    /// Default for `Option<T>` is `None`.
    fn is_default(&self) -> bool {
        self.is_none()
    }
}

// --- JSON-at-leaf: Vec<String> ---------------------------------
// Stored as a JSON array. Default = empty array (deleted on write).
impl FromConfigValue for Vec<String> {
    fn from_config_value(s: &str) -> Result<Self, ParseError> {
        serde_json::from_str(s).map_err(|e| ParseError::InvalidJson(e.to_string()))
    }
}
impl ToConfigValue for Vec<String> {
    fn to_config_value(&self) -> String {
        serde_json::to_string(self).expect("Vec<String> always serialises")
    }
    /// Default for `Vec<String>` is the empty list.
    fn is_default(&self) -> bool {
        self.is_empty()
    }
}

// --- JSON-at-leaf: LabelGenerator (full struct) ----------------
// Wraps the `crate::config::LabelGenerator` definition.
impl FromConfigValue for crate::config::LabelGenerator {
    fn from_config_value(s: &str) -> Result<Self, ParseError> {
        serde_json::from_str(s).map_err(|e| ParseError::InvalidJson(e.to_string()))
    }
}
impl ToConfigValue for crate::config::LabelGenerator {
    fn to_config_value(&self) -> String {
        serde_json::to_string(self).expect("LabelGenerator always serialises")
    }
    /// A view-level label generator is "default" when it has no parts
    /// (empty label). `inject_at` is a value-variant injection concern
    /// and irrelevant to the chunk-label config stored here.
    fn is_default(&self) -> bool {
        self.parts.is_empty()
    }
}

// --- JSON-at-leaf: ChunkSortPreset (full struct) ---------------
// Sibling to `LabelGenerator` — Layer A of the chunks two-stage
// design. Read only by `pipeline::repopulate_layer_b`; never by
// any render/query/menu/paginator/cross-view path.
impl FromConfigValue for crate::config::ChunkSortPreset {
    fn from_config_value(s: &str) -> Result<Self, ParseError> {
        serde_json::from_str(s).map_err(|e| ParseError::InvalidJson(e.to_string()))
    }
}
impl ToConfigValue for crate::config::ChunkSortPreset {
    fn to_config_value(&self) -> String {
        serde_json::to_string(self).expect("ChunkSortPreset always serialises")
    }
    /// Default is "no keys" (empty `keys` vector). Matches the
    /// `#[derive(Default)]` on the type.
    fn is_default(&self) -> bool {
        self.keys.is_empty()
    }
}

/// How a view is divided into units — the display-unit kind.
///
/// `FileBased` takes its units from the bound files, divided as its
/// [`Chunking`] says.
///
/// `FileDriven` takes its units from a loaded driving file: a
/// `driven_window` row is one unit, and the artefact declares both its
/// order and its label. That is the difference that matters when
/// branching on the kind — a `FileBased` view derives its units from
/// configuration the operator edits, so it carries operator state a
/// re-derive has to preserve; a `FileDriven` view has none to preserve,
/// because the artefact is the statement.
///
/// One unit is what the rest of the codebase calls a **chunk** — the
/// persisted and URL-facing word, whichever kind produced it. A
/// `driven_window` row is a unit of a `FileDriven` view.
///
/// A view's kind is written once at creation and never updated: it
/// decides which pipeline produces the units, so the two routing
/// representations never have to convert into one another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayUnitKind {
    FileBased,
    FileDriven,
}

impl DisplayUnitKind {
    /// The `view.display_unit_kind` column value.
    pub fn as_sql(self) -> &'static str {
        match self {
            DisplayUnitKind::FileBased => "file_based",
            DisplayUnitKind::FileDriven => "file_driven",
        }
    }

    /// Parse a stored value. An unrecognised one is an error: reading
    /// it as some kind would page the view by a pipeline it was not
    /// created for.
    pub fn from_sql(s: &str) -> Result<Self, CoreError> {
        match s {
            "file_based" => Ok(DisplayUnitKind::FileBased),
            "file_driven" => Ok(DisplayUnitKind::FileDriven),
            other => Err(CoreError::InvalidConfig(format!("unknown view.display_unit_kind: {other:?}"))),
        }
    }
}

/// How a `file_based` view divides its bound files into units, read
/// from `view.chunking`.
#[derive(Debug, Clone, PartialEq)]
pub enum Chunking {
    /// Each file divided by its own split rule (`split_config.*`).
    Split,
    /// One chunk per node matching the container definition, in every
    /// bound file. `None` until a definition is saved: the view then has
    /// no chunks.
    Container(Option<ContainerDef>),
    /// One unit spanning every bound file.
    None,
}

impl Chunking {
    /// The `view.chunking` column value.
    pub fn as_sql(&self) -> &'static str {
        match self {
            Chunking::Split => "split",
            Chunking::Container(_) => "container",
            Chunking::None => "none",
        }
    }
}

/// How a view's units are made, and so where they are read from.
///
/// The display-unit kind decides the pipeline; inside `file_based` the
/// chunking decides between chunks and a single unit. Sites that
/// produce, enumerate or address units branch on this.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnitModel {
    /// `route_map` chunks: a `file_based` view that splits or chunks by
    /// container.
    Chunks,
    /// One unit spanning every bound file: a `file_based` view with
    /// chunking `none`. No single node roots it, so it has no
    /// `route_map` rows.
    Whole,
    /// `driven_window`: a `file_driven` view.
    DrivenWindows,
}

/// Which columns a `file_driven` view's windows show.
///
/// `@domains` is per window, so the two readings differ only for a
/// driving file whose windows declare different column sets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColumnAxis {
    /// One axis for the view: the ordered union across its windows. A
    /// column a window does not declare renders blank, so the columns
    /// line up vertically from window to window.
    Union,
    /// Each window shows only the columns it declares, so a window's
    /// width is its own.
    PerWindow,
}

impl ColumnAxis {
    /// The `view.column_axis` column value.
    pub fn as_sql(self) -> &'static str {
        match self {
            ColumnAxis::Union => "union",
            ColumnAxis::PerWindow => "per_window",
        }
    }

    /// Parse a stored value. An unrecognised one reads as
    /// [`Union`](ColumnAxis::Union) — the default — and is logged:
    /// absence is a documented state, a present-but-unrecognised value
    /// is corruption, and the two must not be indistinguishable. A wrong
    /// axis only changes which blank columns show, so it degrades
    /// rather than failing the page.
    pub fn from_sql(s: &str) -> Self {
        match s {
            "union" => ColumnAxis::Union,
            "per_window" => ColumnAxis::PerWindow,
            other => {
                tracing::warn!(value = other, "unrecognised view.column_axis; reading as union");
                ColumnAxis::Union
            }
        }
    }
}

/// How wide the view's text is set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageWidth {
    /// The text fills the space beside the panel.
    Full,
    /// The text is set on an A4-like page, centred in that space.
    Page,
}

impl PageWidth {
    /// The `view.page_width` column value.
    pub fn as_sql(self) -> &'static str {
        match self {
            PageWidth::Full => "full",
            PageWidth::Page => "page",
        }
    }

    /// Parse a stored value. An unrecognised one reads as
    /// [`Full`](PageWidth::Full) — the default — and is logged, so a
    /// present-but-unrecognised value is not mistaken for absence.
    pub fn from_sql(s: &str) -> Self {
        match s {
            "full" => PageWidth::Full,
            "page" => PageWidth::Page,
            other => {
                tracing::warn!(value = other, "unrecognised view.page_width; reading as full");
                PageWidth::Full
            }
        }
    }
}

/// Whether a reading page shows its unit navigation (Prev, the unit's
/// label or the unit filter, Next).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UnitNav {
    /// Shown.
    #[default]
    Shown,
    /// Left out.
    Hidden,
}

/// A stored `view.unit_nav`: `shown` or `hidden`.
pub fn parse_unit_nav(view: &str, raw: &str) -> Result<UnitNav, CoreError> {
    match raw {
        "shown" => Ok(UnitNav::Shown),
        "hidden" => Ok(UnitNav::Hidden),
        _ => Err(CoreError::InvalidConfig(format!(
            "view {view:?}: view.unit_nav must be \"shown\" or \"hidden\", got {raw:?}"
        ))),
    }
}

/// The segment elements a view searches when it stores none.
pub const DEFAULT_SEARCH_SEGMENT_ELEMENTS: [&str; 6] = ["p", "l", "ab", "head", "item", "cell"];

/// The `elements.{name}.{field}` field that paints the images governing an
/// element as thumbnails or links.
pub const ELEMENT_IIIF_IMAGE_FIELD: &str = "iiif_image";

/// Parse `elements.{element}.iiif_image` as
/// [`IiifImageSpec::parse`](crate::processing::dt_value::IiifImageSpec::parse)
/// does, naming the view and the element in a refusal.
pub fn parse_element_iiif_image(
    view: &str,
    element: &str,
    json: &str,
) -> Result<crate::processing::dt_value::IiifImageSpec, CoreError> {
    crate::processing::dt_value::IiifImageSpec::parse(json)
        .map_err(|problem| CoreError::InvalidConfig(format!("view {view:?}: elements.{element}.iiif_image: {problem}")))
}

/// Parse a view's `text.from_attribute`: a JSON list of element/attribute
/// pairs, both valid XML names, one rule per element. Every refusal names
/// the view.
pub fn parse_text_from_attribute_syntax(
    view: &str,
    json: &str,
) -> Result<Vec<crate::config::TextFromAttributeRule>, CoreError> {
    let invalid = |problem: String| CoreError::InvalidConfig(format!("view {view:?}: text.from_attribute: {problem}"));
    let rules: Vec<crate::config::TextFromAttributeRule> =
        serde_json::from_str(json).map_err(|e| invalid(e.to_string()))?;
    for (i, rule) in rules.iter().enumerate() {
        if !super::search_profile::valid_name(&rule.element) {
            return Err(invalid(format!(
                "rule {i}: element {:?} is not a valid element name",
                rule.element
            )));
        }
        if !super::search_profile::valid_name(&rule.attribute) {
            return Err(invalid(format!(
                "rule {i} ({:?}): attribute {:?} is not a valid attribute name",
                rule.element, rule.attribute
            )));
        }
        if rules[..i].iter().any(|r| r.element == rule.element) {
            return Err(invalid(format!("element {:?} has more than one rule", rule.element)));
        }
    }
    Ok(rules)
}

/// Parse a view's `view.popover_slots`: a JSON list of strings.
pub fn parse_popover_slots(view: &str, json: &str) -> Result<Vec<String>, CoreError> {
    serde_json::from_str(json).map_err(|e| CoreError::InvalidConfig(format!("view {view:?}: view.popover_slots: {e}")))
}

/// Parse, normalise and validate a view's `view.toggles`. Every refusal
/// names the view, and the toggle where one is at fault.
pub fn parse_toggles(view: &str, json: &str) -> Result<Vec<crate::config::Toggle>, CoreError> {
    let invalid = |problem: String| CoreError::InvalidConfig(format!("view {view:?}: view.toggles: {problem}"));
    let toggles: Vec<crate::config::Toggle> = serde_json::from_str(json).map_err(|e| invalid(e.to_string()))?;
    let toggles = crate::processing::toggles::normalize(toggles);
    crate::processing::toggles::validate(&toggles).map_err(|e| invalid(e.to_string()))?;
    Ok(toggles)
}

/// Parse a view's `view.realisation`: an object from realisation name to
/// `{level, substitute}`. Every refusal names the view.
pub fn parse_view_realisations(
    view: &str,
    json: &str,
) -> Result<crate::config::realisation::ViewRealisations, CoreError> {
    serde_json::from_str(json).map_err(|e| CoreError::InvalidConfig(format!("view {view:?}: view.realisation: {e}")))
}

/// Parse, normalise and compile a view's stored reference rows. Every refusal
/// names the view.
pub fn parse_reference_rows_syntax(
    view: &str,
    json: &str,
) -> Result<Vec<crate::processing::references::CompiledRow>, CoreError> {
    let invalid = |problem: String| CoreError::InvalidConfig(format!("view {view:?}: links.references: {problem}"));
    let rows: Vec<crate::config::ReferenceRow> = serde_json::from_str(json).map_err(|e| invalid(e.to_string()))?;
    let rows = crate::processing::references::normalize(rows).map_err(|e| invalid(e.to_string()))?;
    crate::processing::references::compile(&rows).map_err(|e| invalid(e.to_string()))
}

/// What the finder does with the options of a text filter that cannot
/// combine with the current query.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Unavailable {
    /// Show them as not available.
    #[default]
    Disable,
    /// Leave them out.
    Hide,
}

/// How the finder lays out its filters and results on a wide viewport.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FinderLayout {
    /// Side by side.
    #[default]
    Columns,
    /// One above the other.
    Stacked,
}

impl FinderLayout {
    /// The configuration value, also the `data-layout` the finder renders.
    pub fn as_str(self) -> &'static str {
        match self {
            FinderLayout::Columns => "columns",
            FinderLayout::Stacked => "stacked",
        }
    }
}

/// A view's finder: the label that switches it on, how many units it lists
/// at once, what it does with unavailable options and the label of its
/// free-text filter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FinderSettings {
    pub label: String,
    /// At least 1.
    pub page_size: u32,
    /// What a text filter does with an option that cannot combine with the query.
    pub unavailable: Unavailable,
    /// How the filters and results sit on a wide viewport (`finder.layout`).
    pub layout: FinderLayout,
    /// The label of the free-text filter (`finder.free_text`); `None` when
    /// absent or whitespace-only, and then the finder has no such filter.
    pub free_text: Option<String>,
    /// The name of the view's own order in the sort select
    /// (`finder.view_order_label`, else [`DEFAULT_VIEW_ORDER_LABEL`]).
    pub view_order_label: String,
    /// What the result count counts, shown after the number
    /// (`finder.count_label`); `None` when absent or whitespace-only, and
    /// then the count stands alone.
    pub count_label: Option<String>,
}

/// The name of the view's own order in the finder's sort select when the
/// view sets none.
pub const DEFAULT_VIEW_ORDER_LABEL: &str = "View order";

/// What `panel.table` named `name` finds in the view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelTableState {
    /// The view has no table of that name.
    Missing,
    /// The table exists and has no rows.
    Empty,
    /// The table exists and has rows.
    Ready(super::types::DtTableId),
}

/// A stored `finder.page_size`: an integer of at least 1.
pub fn parse_finder_page_size(view: &str, raw: &str) -> Result<u32, CoreError> {
    match raw.trim().parse::<u32>() {
        Ok(n) if n >= 1 => Ok(n),
        _ => Err(CoreError::InvalidConfig(format!(
            "view {view:?}: finder.page_size must be an integer of at least 1, got {raw:?}"
        ))),
    }
}

/// A stored `finder.unavailable`: `disable` or `hide`.
pub fn parse_finder_unavailable(view: &str, raw: &str) -> Result<Unavailable, CoreError> {
    match raw {
        "disable" => Ok(Unavailable::Disable),
        "hide" => Ok(Unavailable::Hide),
        _ => Err(CoreError::InvalidConfig(format!(
            "view {view:?}: finder.unavailable must be \"disable\" or \"hide\", got {raw:?}"
        ))),
    }
}

/// A stored `finder.layout`: `columns` or `stacked`.
pub fn parse_finder_layout(view: &str, raw: &str) -> Result<FinderLayout, CoreError> {
    match raw {
        "columns" => Ok(FinderLayout::Columns),
        "stacked" => Ok(FinderLayout::Stacked),
        _ => Err(CoreError::InvalidConfig(format!(
            "view {view:?}: finder.layout must be \"columns\" or \"stacked\", got {raw:?}"
        ))),
    }
}

/// Parse a view's `links.entities`: a list of element names, none empty,
/// none twice. Every refusal names the view.
pub fn parse_entity_link_elements_syntax(view: &str, json: &str) -> Result<Vec<String>, CoreError> {
    let invalid = |problem: String| CoreError::InvalidConfig(format!("view {view:?}: links.entities: {problem}"));
    let names: Vec<String> = serde_json::from_str(json).map_err(|e| invalid(e.to_string()))?;
    for (i, name) in names.iter().enumerate() {
        if name.trim().is_empty() {
            return Err(invalid("an element name is empty".into()));
        }
        if names[..i].contains(name) {
            return Err(invalid(format!("{name:?} is named twice")));
        }
    }
    Ok(names)
}

/// Parse, normalise and compile a view's stored whitespace rules. Every
/// refusal names the view.
pub fn parse_whitespace_rules_syntax(
    view: &str,
    json: &str,
) -> Result<crate::processing::whitespace::WhitespaceRules, CoreError> {
    let invalid = |problem: String| CoreError::InvalidConfig(format!("view {view:?}: whitespace.rules: {problem}"));
    let rules: Vec<crate::config::WhitespaceRule> = serde_json::from_str(json).map_err(|e| invalid(e.to_string()))?;
    let rules = crate::processing::whitespace::normalize(rules).map_err(|e| invalid(e.to_string()))?;
    crate::processing::whitespace::compile(&rules).map_err(|e| invalid(e.to_string()))
}

/// Parse the JSON-array shape stored in `split_config.{sf}.split_path`
/// into the typed segment list. Returns `None` for an absent/empty/
/// unparseable value or an empty array — all meaning "no path". Never
/// errors: a malformed path degrades to no path rather than failing the
/// route build.
pub fn parse_split_path(raw: Option<&str>) -> Option<Vec<crate::config::SplitSegment>> {
    let raw = raw?.trim();
    if raw.is_empty() {
        return None;
    }
    let parsed: Vec<crate::config::SplitSegment> = serde_json::from_str(raw).ok()?;
    if parsed.is_empty() {
        None
    } else {
        Some(parsed)
    }
}

/// Parse the JSON-array shape stored in
/// `split_config.{sf}.split_element_attributes` into the typed filter
/// list. Returns `None` for an absent key, an empty/whitespace value,
/// an empty array, or an unparseable value — all of which mean
/// "no filter". Never errors: a malformed filter degrades to no filter
/// rather than failing the whole route build.
pub fn parse_split_attrs(raw: Option<&str>) -> Option<Vec<crate::ir::types::SlotPickerAttribute>> {
    let raw = raw?.trim();
    if raw.is_empty() {
        return None;
    }
    let parsed: Vec<crate::ir::types::SlotPickerAttribute> = serde_json::from_str(raw).ok()?;
    if parsed.is_empty() {
        None
    } else {
        Some(parsed)
    }
}

/// Parse a stored `PropagationMode` value string. Absent / unrecognised
/// falls back to the code-level preset for `kind`
/// ([`crate::tei::milestone_propagation_preset`]). Never errors.
pub fn resolve_prop_mode(raw: Option<&str>, kind: &str) -> crate::config::PropagationMode {
    match raw {
        Some("all") => crate::config::PropagationMode::All,
        Some("some") => crate::config::PropagationMode::Some,
        Some("none") => crate::config::PropagationMode::None,
        _ => crate::tei::milestone_propagation_preset(kind),
    }
}

/// Parse the JSON-array `milestone_prop.{kind}.attrs` value into a list
/// of attribute names. Absent / empty / unparseable → empty list.
pub fn parse_prop_attrs(raw: Option<&str>) -> Vec<String> {
    let Some(raw) = raw.map(str::trim) else {
        return Vec::new();
    };
    if raw.is_empty() {
        return Vec::new();
    }
    serde_json::from_str::<Vec<String>>(raw).unwrap_or_default()
}

/// The `MilestonePropConfig` to use for a kind that has no stored row
/// in this view — the code-level preset for `mode`, everything else
/// off. Single source of truth for the "absent → preset" fallback:
/// callers of [`list_milestone_props_for_view`] use this when a kind
/// is not in the returned map.
pub fn milestone_prop_preset_config(kind: &str) -> crate::config::MilestonePropConfig {
    crate::config::MilestonePropConfig {
        mode: crate::tei::milestone_propagation_preset(kind),
        attrs: Vec::new(),
        carry_in: false,
    }
}

/// Internal: revalidate every element-name segment in a `ViewConfigKey`
/// before SQL execution. Belt-and-braces — variants constructed via
/// [`ViewConfigKey::parse`] are already validated, but variants
/// constructed in code (e.g. by handlers building a key from a user-
/// supplied element name) get checked here.
pub fn validate_key_segments(key: &ViewConfigKey) -> Result<(), ParseKeyError> {
    match key {
        ViewConfigKey::SplitConfigMode { source_file_id }
        | ViewConfigKey::SplitConfigSplitElement { source_file_id }
        | ViewConfigKey::SplitConfigSplitPath { source_file_id }
        | ViewConfigKey::SplitConfigSplitElementAttributes { source_file_id } => {
            // Positive i64 only — mirrors the parse-time check.
            if source_file_id.0 <= 0 {
                return Err(ParseKeyError::InvalidElementName(format!("{}", source_file_id.0)));
            }
            Ok(())
        }
        ViewConfigKey::BehaviourField { element, field } => {
            validate_element_name(element)?;
            validate_field_name(field)
        }
        ViewConfigKey::ChoiceField { field } | ViewConfigKey::FontField { field } => validate_field_name(field),
        ViewConfigKey::ElementScalar { name, field } => {
            validate_element_name(name)?;
            validate_field_name(field)
        }
        ViewConfigKey::MilestonePropMode { kind }
        | ViewConfigKey::MilestonePropAttrs { kind }
        | ViewConfigKey::MilestonePropCarryIn { kind } => {
            // `kind` is a lowercase element name or a `milestone-{unit}`
            // per-unit kind; both satisfy `validate_element_name`.
            validate_element_name(kind)
        }
        // All other variants are arity-fixed and segment-free.
        _ => Ok(()),
    }
}

impl From<ParseKeyError> for CoreError {
    fn from(e: ParseKeyError) -> Self {
        CoreError::InvalidConfig(e.to_string())
    }
}
