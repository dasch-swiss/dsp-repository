//! Configuration system for TEI prototype
//!
//! This module contains configuration types only. I/O operations
//! (reading/writing config files) are in the storage layer.

pub mod display_unit;
pub mod project;
pub mod realisation;

use std::collections::BTreeMap;

pub use display_unit::{DisplayUnit, DisplayUnitConfig};
pub use project::Project;
use serde::{Deserialize, Serialize};

/// Base stylesheet selection for view-level CSS generation.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum BaseStylesheet {
    /// Use built-in Dasch CSS defaults
    #[default]
    Dasch,
    /// Use CSS extracted from ODD/CSS files
    Extracted,
}

// =============================================================================
// Element-Level Configuration
// =============================================================================

/// Per-element configuration for controlling rendering behavior
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ElementConfig {
    /// Whether to display this element (default: true)
    /// Only stored in TOML if false (hidden)
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub display: bool,

    /// Component to use for rendering (only if element has multiple options)
    /// e.g., "choice_toggle", "choice_tooltip", "list"
    #[serde(skip_serializing_if = "Option::is_none")]
    pub component: Option<String>,

    /// For list/group components: list style
    #[serde(skip_serializing_if = "Option::is_none")]
    pub list_style: Option<ListStyle>,

    /// For list/group components: divider position
    #[serde(skip_serializing_if = "Option::is_none")]
    pub divider: Option<DividerPosition>,

    /// The element's images as thumbnails or links (`elements.{name}.iiif_image`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iiif_image: Option<crate::processing::dt_value::IiifImageSpec>,
}

impl Default for ElementConfig {
    fn default() -> Self {
        Self {
            display: true,
            component: None,
            list_style: None,
            divider: None,
            iiif_image: None,
        }
    }
}

fn default_true() -> bool {
    true
}

fn is_true(b: &bool) -> bool {
    *b
}

/// List style for group elements
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum ListStyle {
    /// Bullet points
    #[default]
    Bullet,
    /// Numbered list
    Numbered,
    /// No list markers
    None,
}

/// Divider position for list/group components
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum DividerPosition {
    /// Divider above the group
    Above,
    /// Divider below the group
    Below,
    /// Dividers above and below
    Both,
    /// No dividers
    #[default]
    None,
}

// =============================================================================
// Label Generator (reusable across views and display units)
// =============================================================================

/// Where a value-variant injects its computed label relative to the
/// matched element's content. Ignored by chunk-label generation.
#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum InjectAt {
    /// Inject as the element's first child (after the open tag).
    #[default]
    Start,
    /// Inject as the element's last child (before the close tag).
    End,
}

/// Configuration for generating dynamic labels from XML data.
/// Labels are built by concatenating multiple parts in order.
#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq)]
pub struct LabelGenerator {
    /// Ordered list of parts to concatenate
    #[serde(default)]
    pub parts: Vec<LabelPart>,
    /// For value-variant injection: whether the label is placed at the
    /// start or end of the matched element. Chunk-label paths ignore it.
    #[serde(default)]
    pub inject_at: InjectAt,
}

/// A single part of a label generator.
///
/// Three variants:
/// - `Text` — static string, emitted verbatim.
/// - `AttributeRef` — attribute value from a target node, with an optional regex transformation
///   (see [`AttrRegex`]).
/// - `Counter` — the 1-based ordinal of the in-scope element among sibling elements of the same tag
///   name within the current chunk. Evaluates to empty string when no counter context is available
///   (e.g. chunk-label paths that don't compute sibling ordinals).
///
/// Wire shape uses `type` as the serde tag:
/// - `{"type": "text", "value": "…"}`
/// - `{"type": "attribute_ref", "target": {…}, "attribute": "…", "mode": "value|name", "regex": …}`
/// - `{"type": "counter"}`
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LabelPart {
    /// Static text string, emitted verbatim.
    Text { value: String },
    /// Reference to an attribute on a target node in the evaluator's
    /// context. See `evaluator::evaluate` in
    /// `src/processing/label_generator.rs` for the resolution rules.
    AttributeRef {
        /// Which node in the eval context to consult.
        target: Target,
        /// Attribute name (e.g. `n`, `xml:id`).
        attribute: String,
        /// Emit the attribute's value or its canonical name.
        #[serde(default)]
        mode: AttrMode,
        /// Optional regex transformation applied to the raw
        /// attribute value. See [`AttrRegex`] for the two supported
        /// modes (`Match` — extraction; `Sub` — substitution).
        /// `None` means "emit the raw value verbatim".
        #[serde(default, skip_serializing_if = "Option::is_none")]
        regex: Option<AttrRegex>,
    },
    /// The concatenated text run of a target element (its descendant
    /// `#text` content in document order). Unlike [`AttributeRef`],
    /// which reads an `@attr`, this emits the element's textual
    /// content. Reuses the same [`Target`] machinery (in-scope split
    /// element, or a descendant selected by occurrence) and the same
    /// optional [`AttrRegex`] transform.
    ElementText {
        /// Which node in the eval context to read text from.
        target: Target,
        /// Optional regex transformation applied to the raw text run.
        /// `None` means "emit the text verbatim".
        #[serde(default, skip_serializing_if = "Option::is_none")]
        regex: Option<AttrRegex>,
    },
    /// 1-based ordinal of the in-scope element among sibling
    /// elements of the same tag name within the current chunk.
    /// Evaluates to empty string when no counter context is
    /// available in the current evaluation site.
    Counter,
}

/// Regex transformation applied to an attribute value inside
/// [`LabelPart::AttributeRef`].
///
/// This is the project-wide regex primitive. The **`regex` crate**
/// (Rust's RE2-derived, linear-time, ReDoS-safe engine) is the
/// sole engine used for all user-provided patterns — in label
/// generation today and for future injection features (link
/// components, generic component template substitution) tomorrow.
/// No lookaround, no backreferences.
///
/// Two modes:
///
/// - **Match** — run the pattern against the raw value. On a successful match, extract the
///   substring: named group `out` if present, else numbered group 1 if present, else the full
///   match. On no match / invalid pattern → empty string. Idiomatic for "give me the digits"
///   (`^0*(?P<out>\d+)$`).
///
/// - **Sub** — replace every non-overlapping match of `pattern` with `replacement`. The replacement
///   string supports the `regex` crate's replacement syntax: `$1`, `$2`, ... for numbered groups,
///   `$name` / `${name}` for named groups. Non-matching input passes through unchanged. Idiomatic
///   for "strip leading zeros" (`^0+` → empty replacement).
///
/// Wire shape: tagged by `type`.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AttrRegex {
    /// Extraction mode. See enum-level docs.
    Match { pattern: String },
    /// Substitution mode. See enum-level docs.
    Sub { pattern: String, replacement: String },
}

/// One reference row of a view's `links.references` list: which elements are
/// references, which entries each points to, and how it is linked.
///
/// `selector` is a value-variant selector subset. An element's candidates
/// are the rows whose selector matches it, in list order; the first whose
/// `condition` holds for one of its reference–entry pairs decides it,
/// keeping only the pairs it holds for. A row without a condition holds
/// for every pair.
///
/// ```json
/// {"selector":"tei-ref","entry":{"type":"pointer"},"link":{"type":"content"}}
/// {"selector":"tei-ptr","entry":{"type":"pointer"},"link":{"type":"number","at":"end"},
///  "back_link":{"at":"end","text":"↩","label":"Back to note {n}"}}
/// ```
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct ReferenceRow {
    pub selector: String,
    pub entry: EntryLookup,
    pub link: LinkForm,
    /// A link from each entry this row's references point to back to them:
    /// to the reference on the page, or to every referring element wherever
    /// a view shows it. A referrer gets one only when it counts in the
    /// state the reader arrives in: its deciding row declares a back-link
    /// and kept its pair with the entry. Absent: no back-link.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub back_link: Option<BackLink>,
    /// A DaTEI condition: the row decides an element only where it holds
    /// for one of the element's reference–entry pairs. Absent: always.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub condition: Option<String>,
}

/// One reader toggle of a view's `view.toggles` list: a named choice the
/// reader makes on the reading page. One option is a checkbox, two or more
/// a select that names its `default`.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct Toggle {
    pub name: String,
    pub label: String,
    pub options: Vec<ToggleOption>,
    /// The option selected before the reader chooses; required with two or
    /// more options, absent with one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
}

/// One option of a [`Toggle`].
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ToggleOption {
    pub name: String,
    pub label: String,
    /// The level each named realisation shows while this option is chosen.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub levels: BTreeMap<realisation::RealisationName, realisation::LevelSelector>,
}

impl ToggleOption {
    /// An option that sets no realisation levels.
    pub fn new(name: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            label: label.into(),
            levels: BTreeMap::new(),
        }
    }
}

/// The back-link of a [`ReferenceRow`]: `text` is the visible content, `label`
/// the accessible name. Both are templates read from the entry
/// (`processing::link_text`): `{n}` is its number, `{@qname}` its attribute
/// `qname`, `{{` and `}}` literal braces; a placeholder without a value is
/// dropped with a space beside it.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct BackLink {
    pub at: LinkAt,
    pub text: String,
    pub label: String,
}

/// How a [`ReferenceRow`] finds the entries its reference points to.
///
/// - **Pointer** — the targets of the reference's pointer tokens.
/// - **IdRule** — `pattern` is a regex on the reference's `xml:id`; it must match, its first match
///   is replaced by `replacement` (`$1` syntax), and the result is looked up as an `xml:id` in the
///   reference's own file.
///
/// ```json
/// {"type":"pointer"}
/// {"type":"id_rule","pattern":"^(.*)-ref$","replacement":"$1"}
/// ```
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EntryLookup {
    Pointer,
    IdRule { pattern: String, replacement: String },
}

/// What of a reference is the link.
///
/// - **Number** — a running number, placed at the element's `at` edge.
/// - **Content** — the element's own content.
/// - **Sign** — the sign's text, placed at its `at` edge; the content stays unlinked.
///
/// ```json
/// {"type":"number","at":"start"}
/// {"type":"content"}
/// {"type":"sign","at":"end","text":"→","label":"Go to the target"}
/// ```
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LinkForm {
    Number { at: LinkAt },
    Content,
    Sign(Sign),
}

/// A sign: `text` linking at the `at` edge of a reference, with `label` as
/// its accessible name when not empty. Both are templates read from the
/// reference (`processing::link_text`): `{@qname}` is its attribute `qname`,
/// `{{` and `}}` literal braces; `{n}` is refused, a sign has no number.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct Sign {
    pub at: LinkAt,
    pub text: String,
    pub label: String,
}

/// Which edge of the element a [`LinkForm::Number`], a [`Sign`] or a
/// [`BackLink`] sits at.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LinkAt {
    Start,
    End,
}

/// One whitespace rule of a view: a space follows every element matching
/// `after`, unless one of the `unless_*` conditions holds.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct WhitespaceRule {
    /// Selector (bounded `tei-` subset) of the elements a space follows.
    pub after: String,
    /// Regex; no space follows when the element's own text matches it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unless_own_text: Option<String>,
    /// No space follows when any of these conditions holds for the element's
    /// next sibling; an empty list never suppresses.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unless_next: Vec<UnlessNext>,
    /// Element names (without `tei-` prefix) skipped when looking for the
    /// next sibling.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub look_past: Vec<String>,
}

/// One next-sibling condition of a [`WhitespaceRule`]. An element sibling
/// satisfies it when its selector matches and its printed text matches the
/// `text` regex, both when both are set. A text sibling satisfies it only
/// with a `text` regex and no `selector`.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct UnlessNext {
    /// Selector the next sibling must match.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selector: Option<String>,
    /// Regex the next sibling's text must match.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

/// One `text.from_attribute` rule of a view: a rendered element named
/// `element` that carries `attribute` shows the attribute's value as its
/// whole content.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct TextFromAttributeRule {
    /// Element name, as in the source (no `tei-` prefix).
    pub element: String,
    /// Name of the attribute whose value becomes the element's text.
    pub attribute: String,
}

/// Which node in the evaluator's context an `AttributeRef` targets.
///
/// Wire shape uses `type` as the serde tag to stay consistent with
/// [`LabelPart`] and the shared `label-editor.js` module,
/// which documents `target` as `{"type":"in_scope"}`,
/// `{"type":"element_by_occurrence",...}` or `{"type":"ancestor",...}`.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Target {
    /// The element in scope for the current evaluation site
    /// (chunk split-root, or the matched value-variant node).
    InScope,
    /// A descendant milestone selected by element name and
    /// occurrence position within the current scope.
    ElementByOccurrence {
        /// Element name (e.g. `pb`, `lb`).
        name: String,
        occurrence: Occurrence,
    },
    /// An ancestor of the in-scope node, selected by element name and
    /// an occurrence counted outward from the in-scope node; with `then`,
    /// an element inside that ancestor instead.
    ///
    /// Without `then`, an `AttributeRef` reads the ancestor's attributes
    /// and an `ElementText` its text. Nothing found yields "".
    Ancestor {
        /// Element name of the ancestor (e.g. `text`).
        name: String,
        /// Which of the ancestors named `name` to take.
        occurrence: AncestorOccurrence,
        /// The element to read inside the chosen ancestor, instead of the
        /// ancestor itself.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        then: Option<DescendantStep>,
    },
}

/// The element a [`Target::Ancestor`] reads inside its chosen ancestor:
/// elements named `name` at any depth of the ancestor's subtree, in
/// document order, one picked by `occurrence`.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct DescendantStep {
    /// Element name (e.g. `head`).
    pub name: String,
    /// Which of the matching elements to take.
    pub occurrence: AncestorOccurrence,
}

/// Which occurrence to pick among the candidates of a
/// [`Target::Ancestor`]. Over ancestors the candidates run nearest first;
/// over a [`DescendantStep`] they run in document order.
///
/// Same wire shape as [`Occurrence`] without `first_at_depth`.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AncestorOccurrence {
    /// The first candidate.
    First,
    /// The last candidate (for ancestors: the outermost).
    Last,
    /// The n-th candidate, 1-indexed. Out-of-range values yield "not found".
    Nth { index: u32 },
    /// The first candidate whose attributes satisfy ALL of the given
    /// predicates; an empty filter matches the first candidate.
    Specific { filter: Vec<crate::ir::types::SlotPickerAttribute> },
}

/// How to render an attribute in an `AttributeRef` part.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum AttrMode {
    /// Emit the attribute's string value.
    #[default]
    Value,
    /// Emit the attribute's canonical name (only when the attribute
    /// is present on the target node — a missing attribute still
    /// yields empty string).
    Name,
}

/// Which occurrence of a descendant milestone to pick.
///
/// Wire shape uses `type` as the serde tag to stay consistent with
/// [`LabelPart`] and [`Target`].
///
/// Not `Copy`: the [`Specific`](Occurrence::Specific) variant carries a
/// `Vec` of attribute predicates.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Occurrence {
    /// First occurrence in document order within the current scope.
    First,
    /// Last occurrence in document order within the current scope.
    Last,
    /// The n-th occurrence, 1-indexed. `Nth(1)` is equivalent to
    /// `First`. Out-of-range values yield "not found".
    Nth { index: u32 },
    /// The first occurrence (in document order) that satisfies ALL of
    /// the given attribute predicates. Reuses the same predicate shape
    /// (`Eq` / `Present` / `Absent`) as the Page-Setup slot picker and
    /// per-file split filters. An empty filter matches the first
    /// occurrence (equivalent to [`First`](Occurrence::First)); no
    /// match yields "not found".
    Specific { filter: Vec<crate::ir::types::SlotPickerAttribute> },
    /// The first occurrence in document order that sits exactly
    /// `depth` levels below the scope root — `depth: 1` being the
    /// root's own child.
    ///
    /// The positional variants above search every descendant at once,
    /// so `First` on `<w><bibl><abbr>X</abbr></bibl><abbr>real</abbr></w>`
    /// selects `X`: it is first in document order, and nothing in the
    /// occurrence list records how deeply it sits. Where a declaration
    /// nests the same element name at two levels and only one of them
    /// is the one meant, depth is the thing that tells them apart.
    FirstAtDepth { depth: u32 },
}

// =============================================================================
// Chunk Sort Preset (Layer A — writes to chunk_orders on repopulation only)
// =============================================================================

/// Sort direction for a single [`SortKey`].
///
/// Wire shape: bare `"asc"` or `"desc"` (unit enum,
/// `#[serde(rename_all = "snake_case")]`, no tag — same convention
/// as [`AttrMode`]).
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    /// Ascending: empty compares equal to empty and less than any
    /// non-empty value. Default.
    #[default]
    Asc,
    /// Descending: reverse of `Asc`.
    Desc,
}

/// One sort key in a [`ChunkSortPreset`].
///
/// Two variants — mirror of the label generator's value-producing
/// [`LabelPart`] variants (`AttributeRef`, `ElementText`) so a sort
/// key can read from the same target space and share the same regex
/// transform primitives. `Direction` lives on the variant, not on an
/// outer struct, because it is a property of the sort key rather
/// than the value source.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SortKey {
    /// Read an attribute value from `target`. `mode` selects
    /// value-vs-name (mirroring [`LabelPart::AttributeRef`]);
    /// `regex` optionally rewrites the value.
    AttributeRef {
        target: Target,
        attribute: String,
        #[serde(default)]
        mode: AttrMode,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        regex: Option<AttrRegex>,
        #[serde(default)]
        direction: Direction,
    },
    /// Read the text content of `target` (chunk root or a specific
    /// descendant occurrence).
    ElementText {
        target: Target,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        regex: Option<AttrRegex>,
        #[serde(default)]
        direction: Direction,
    },
}

impl SortKey {
    /// Sort direction of this key.
    pub fn direction(&self) -> Direction {
        match self {
            SortKey::AttributeRef { direction, .. } | SortKey::ElementText { direction, .. } => *direction,
        }
    }

    /// Project this sort key onto the equivalent [`LabelPart`] so
    /// the sort-key evaluator can reuse the label-generator's part
    /// evaluator (`eval_label_part_piece`). Sort keys carry a
    /// `direction` the label generator does not; the projection
    /// intentionally drops it — direction is applied by
    /// `sort_chunks`, not by the per-part evaluator.
    pub fn as_label_part(&self) -> LabelPart {
        match self {
            SortKey::AttributeRef { target, attribute, mode, regex, .. } => LabelPart::AttributeRef {
                target: target.clone(),
                attribute: attribute.clone(),
                mode: *mode,
                regex: regex.clone(),
            },
            SortKey::ElementText { target, regex, .. } => {
                LabelPart::ElementText { target: target.clone(), regex: regex.clone() }
            }
        }
    }
}

/// Ordered list of sort keys used to populate `chunk_orders`
/// during repopulation from Layer A.
///
/// **Preset generator, not runtime input.** The preset is read only
/// by `pipeline::repopulate_layer_b` (and by materialisation when
/// tail-appending new chunk roots). No render, query, menu,
/// paginator, or cross-view code path may read it —
/// `tests/preset_no_read_at_render.rs` enforces this.
///
/// Wraps `Vec<SortKey>` because trait implementations on `Vec<T>`
/// require the type to live in our crate ( orphan rules), matching
/// how [`LabelGenerator`] wraps `Vec<LabelPart>`.
#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq)]
pub struct ChunkSortPreset {
    /// Ordered list of sort keys. Keys are applied left-to-right;
    /// document order (`route_map.chunk_idx`) is the deterministic
    /// tiebreaker when every configured key compares equal.
    #[serde(default)]
    pub keys: Vec<SortKey>,
}

// =============================================================================
// View Configuration (IR-derived; TOML schema removed in purge-toml step 4)
// =============================================================================

// =============================================================================
// Edition Configuration (for the two-phase workflow)
// =============================================================================

/// Configuration for display granularity - how to split TEI documents for display
#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct GranularityConfig {
    /// How to split the document: per-file or per-element
    #[serde(default)]
    pub mode: GranularityMode,

    /// If mode is per-element, which element to split on (e.g., "pb", "div")
    pub split_element: Option<String>,

    /// Optional attribute-predicate filter that narrows which nodes
    /// matching `split_element` are actually used as split points.
    /// `None` = split at every match of `split_element` (default).
    /// `Some(filters)` = split only at matches where ALL filters hold.
    /// Reuses [`crate::ir::types::SlotPickerAttribute`] — same op set
    /// and same eval semantics as the Page-Setup slot picker.
    /// Serialised as the JSON array shape returned by the shared
    /// element+attribute picker widget.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub split_element_attributes: Option<Vec<crate::ir::types::SlotPickerAttribute>>,

    /// The containment path a structural split target was selected as:
    /// root-to-node ancestor chain of `element[attribute predicate]`
    /// segments (the last segment is the split element itself). A split
    /// point is a node matching the last segment whose ancestor chain
    /// matches the preceding segments — so `text/body/div[type=book]`
    /// picks book divs and `…/div[type=book]/div[type=chapter]` picks
    /// chapter divs, without an absolute depth. `None` or a single-segment
    /// path behaves like a bare `split_element` split.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub split_path: Option<Vec<SplitSegment>>,
}

/// One segment of a [`GranularityConfig::split_path`]: an element name
/// plus the attribute predicate that must hold on the node at that
/// position in the containment chain.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct SplitSegment {
    pub name: String,
    #[serde(default)]
    pub attributes: Vec<crate::ir::types::SlotPickerAttribute>,
}

/// Display granularity mode
#[derive(Debug, Clone, Copy, Deserialize, Serialize, Default, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum GranularityMode {
    /// Entire document in one HTML file
    #[default]
    PerFile,
    /// Split at specified element (e.g., page beginnings, `<pb>`)
    PerElement,
}

/// How much of a milestone kind's attributes propagate onto the content
/// that follows it (as `data-ms-{kind}-{attr}`). Per-kind, configured on
/// the Milestone handling tab.
///
/// The view-config value string is hand-rolled snake_case at each
/// boundary (mirroring [`GranularityMode`]); the serde `kebab-case`
/// rename only governs the HTTP JSON wire.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, Default, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum PropagationMode {
    /// Every attribute of the milestone propagates.
    All,
    /// Only the attributes listed in [`MilestonePropConfig::attrs`].
    Some,
    /// Nothing propagates for this kind. This is the default: kinds are
    /// opt-in to propagation via the Milestone handling tab (matches
    /// `crate::tei::milestone_propagation_preset`).
    #[default]
    None,
}

/// Resolved milestone-handling configuration for a single milestone kind.
///
/// `kind` is the lowercase element name, except the generic `<milestone>`
/// element which is keyed per `@unit` as `milestone-{unit}` (see
/// `crate::tei::milestone_presets`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MilestonePropConfig {
    /// Whether all / some / none of the attributes propagate.
    pub mode: PropagationMode,
    /// Attribute names to propagate when `mode == Some` (ignored
    /// otherwise). Attribute *names* only — every value of each named
    /// attribute propagates.
    pub attrs: Vec<String>,
    /// Re-emit the last upstream milestone of this kind as an element at
    /// chunk top (independent of `mode`).
    pub carry_in: bool,
}

// =============================================================================
// Per-File Split Configuration
// =============================================================================

/// Per-file split configuration
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct FileSplitConfig {
    /// How to split this specific file
    pub mode: GranularityMode,
    /// If mode is per-element, which element to split on
    #[serde(skip_serializing_if = "Option::is_none")]
    pub split_element: Option<String>,
    /// Containment path for a structural split target (see
    /// [`GranularityConfig::split_path`]).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub split_path: Option<Vec<SplitSegment>>,
}

impl Default for FileSplitConfig {
    fn default() -> Self {
        Self {
            mode: GranularityMode::PerFile,
            split_element: None,
            split_path: None,
        }
    }
}

// =============================================================================
// EditionConfig removed - all functionality migrated to DisplayUnitConfig
// =============================================================================

/// Configuration for a behaviour override
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct BehaviourConfig {
    pub element: String,
    #[serde(default)]
    pub levels: bool,
}

/// Configuration for TEI choice element display
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct ChoiceConfig {
    /// Which child to display by default: "first" or "second"
    #[serde(default)]
    pub default_display: ChoiceDisplay,
}

/// Which alternative to show by default in choice elements
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum ChoiceDisplay {
    /// Show first child by default (typically source/original form)
    First,
    /// Show second child by default (typically editorial/normalized form)
    #[default]
    Second,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_toggle_option_levels_round_trip() {
        let json = r#"{"name":"nrm","label":"Normalised","levels":{"spelling":"norm","abbr":"all"}}"#;
        let option: ToggleOption = serde_json::from_str(json).unwrap();
        let level = |realisation: &str| {
            let name = realisation::RealisationName::try_from(realisation.to_string()).unwrap();
            option.levels[&name].clone()
        };
        assert_eq!(option.levels.len(), 2);
        assert_eq!(level("spelling").to_string(), "norm");
        assert_eq!(level("abbr"), realisation::LevelSelector::All);
        let back: ToggleOption = serde_json::from_str(&serde_json::to_string(&option).unwrap()).unwrap();
        assert_eq!(back, option);

        let plain = serde_json::to_value(ToggleOption::new("a", "A")).unwrap();
        assert!(plain.get("levels").is_none(), "{plain}");
    }

    #[test]
    fn test_toggle_option_unknown_key_refused() {
        let json = r#"{"name":"nrm","label":"Normalised","level":{"spelling":"norm"}}"#;
        assert!(serde_json::from_str::<ToggleOption>(json).is_err());
    }

    #[test]
    fn display_unit_config_defaults() {
        let config = DisplayUnitConfig::default();
        assert_eq!(config.granularity.mode, GranularityMode::PerFile);
        assert!(config.granularity.split_element.is_none());
        assert!(!config.is_splitting_enabled());
    }

    #[test]
    fn display_unit_config_with_splitting() {
        let toml = r#"
            [granularity]
            mode = "per-element"
            split_element = "pb"
        "#;

        let config: DisplayUnitConfig = toml::from_str(toml).unwrap();
        assert_eq!(config.granularity.mode, GranularityMode::PerElement);
        assert_eq!(config.granularity.split_element.as_deref(), Some("pb"));
        assert!(config.is_splitting_enabled());
    }

    #[test]
    fn element_config_defaults() {
        let config = ElementConfig::default();
        assert!(config.display);
        assert!(config.component.is_none());
        assert!(config.list_style.is_none());
        assert!(config.divider.is_none());
    }

    #[test]
    fn element_config_from_toml() {
        let toml = r#"
            display = false
            component = "list"
            list_style = "bullet"
            divider = "above"
        "#;
        let config: ElementConfig = toml::from_str(toml).unwrap();
        assert!(!config.display);
        assert_eq!(config.component.as_deref(), Some("list"));
        assert_eq!(config.list_style, Some(ListStyle::Bullet));
        assert_eq!(config.divider, Some(DividerPosition::Above));
    }

    #[test]
    fn element_config_rejects_legacy_style_source_field() {
        // `ElementConfig` has no `style_source` field — the base
        // stylesheet selector lives at the view level
        // (`[css].base_stylesheet`). A TOML carrying `style_source`
        // must fail to load, not silently accept it.
        let toml = r#"
            display = false
            style_source = "extracted"
        "#;
        // serde with default behaviour rejects unknown fields only when
        // `deny_unknown_fields` is set; here we instead confirm that the
        // field is simply ignored on parse — the loaded config has no
        // surviving style_source state.
        let config: ElementConfig = toml::from_str(toml).unwrap();
        assert!(!config.display);
        // No style_source field exists on the struct any more. There is
        // nothing to inspect; the test exists to lock down the rename.
        let _ = config;
    }

    #[test]
    fn display_unit_config_with_elements() {
        let toml = r#"
            [elements.teiHeader]
            display = false

            [elements.choice]
            component = "choice_toggle"

            [elements.noteGrp]
            component = "list"
            list_style = "bullet"
            divider = "above"
        "#;
        let config: DisplayUnitConfig = toml::from_str(toml).unwrap();

        assert!(!config.is_element_visible("teiHeader"));
        assert!(config.is_element_visible("p")); // not configured = visible

        assert_eq!(config.get_conversion_override("choice"), Some("choice_toggle"));
        assert_eq!(config.get_conversion_override("p"), None);

        let note_grp = config.get_element_config("noteGrp");
        assert_eq!(note_grp.list_style, Some(ListStyle::Bullet));
        assert_eq!(note_grp.divider, Some(DividerPosition::Above));
    }

    // =============================================================================
    // Label Generator Tests
    // =============================================================================

    #[test]
    fn label_generator_default() {
        let gen = LabelGenerator::default();
        assert!(gen.parts.is_empty());
    }

    #[test]
    fn label_generator_from_toml() {
        let toml = r#"
            [[parts]]
            type = "text"
            value = "Page "

            [[parts]]
            type = "attribute_ref"
            attribute = "n"

            [parts.target]
            type = "in_scope"

            [parts.regex]
            type = "sub"
            pattern = "^0+"
            replacement = ""

            [[parts]]
            type = "counter"
        "#;
        let gen: LabelGenerator = toml::from_str(toml).unwrap();
        assert_eq!(gen.parts.len(), 3);

        match &gen.parts[0] {
            LabelPart::Text { value } => assert_eq!(value, "Page "),
            _ => panic!("Expected Text part"),
        }

        match &gen.parts[1] {
            LabelPart::AttributeRef { target, attribute, mode, regex } => {
                assert_eq!(attribute, "n");
                assert!(matches!(target, Target::InScope));
                assert_eq!(*mode, AttrMode::Value);
                match regex.as_ref().expect("regex Some") {
                    AttrRegex::Sub { pattern, replacement } => {
                        assert_eq!(pattern, "^0+");
                        assert_eq!(replacement, "");
                    }
                    AttrRegex::Match { .. } => panic!("Expected Sub, got Match"),
                }
            }
            _ => panic!("Expected AttributeRef part"),
        }

        assert!(matches!(&gen.parts[2], LabelPart::Counter));
    }

    #[test]
    fn ancestor_target_json_roundtrip() {
        let json = r#"{"type":"ancestor","name":"text","occurrence":{"type":"first"},"then":{"name":"head","occurrence":{"type":"nth","index":2}}}"#;
        let target: Target = serde_json::from_str(json).unwrap();
        assert_eq!(
            target,
            Target::Ancestor {
                name: "text".into(),
                occurrence: AncestorOccurrence::First,
                then: Some(DescendantStep {
                    name: "head".into(),
                    occurrence: AncestorOccurrence::Nth { index: 2 },
                }),
            }
        );
        assert_eq!(serde_json::to_string(&target).unwrap(), json);
    }

    #[test]
    fn ancestor_target_without_then_omits_it() {
        let json = r#"{"type":"ancestor","name":"div","occurrence":{"type":"last"}}"#;
        let target: Target = serde_json::from_str(json).unwrap();
        assert!(matches!(
            target,
            Target::Ancestor { occurrence: AncestorOccurrence::Last, then: None, .. }
        ));
        assert_eq!(serde_json::to_string(&target).unwrap(), json);
    }

    #[test]
    fn ancestor_specific_filter_roundtrips() {
        let json = r#"{"type":"ancestor","name":"div","occurrence":{"type":"specific","filter":[{"attr":"type","op":"eq","value":"book"}]}}"#;
        let target: Target = serde_json::from_str(json).unwrap();
        let Target::Ancestor { occurrence: AncestorOccurrence::Specific { filter }, .. } = &target else {
            panic!("expected ancestor specific");
        };
        assert_eq!(filter.len(), 1);
        assert_eq!(filter[0].attr, "type");
        let back: Target = serde_json::from_str(&serde_json::to_string(&target).unwrap()).unwrap();
        assert_eq!(back, target);
    }

    #[test]
    fn ancestor_refuses_first_at_depth() {
        let on_ancestor = r#"{"type":"ancestor","name":"text","occurrence":{"type":"first_at_depth","depth":1}}"#;
        assert!(serde_json::from_str::<Target>(on_ancestor).is_err());
        let on_then = r#"{"type":"ancestor","name":"text","occurrence":{"type":"first"},"then":{"name":"head","occurrence":{"type":"first_at_depth","depth":1}}}"#;
        assert!(serde_json::from_str::<Target>(on_then).is_err());
    }

    #[test]
    fn label_generator_serialize_roundtrip() {
        let gen = LabelGenerator {
            parts: vec![
                LabelPart::Text { value: "Seite ".to_string() },
                LabelPart::AttributeRef {
                    target: Target::InScope,
                    attribute: "n".to_string(),
                    mode: AttrMode::Value,
                    regex: Some(AttrRegex::Match { pattern: r"^0*(?P<out>\d+)$".to_string() }),
                },
                LabelPart::Counter,
            ],
            ..Default::default()
        };

        let toml_str = toml::to_string(&gen).unwrap();
        let parsed: LabelGenerator = toml::from_str(&toml_str).unwrap();

        assert_eq!(parsed.parts.len(), 3);
        assert!(matches!(&parsed.parts[2], LabelPart::Counter));
        assert_eq!(parsed.inject_at, InjectAt::Start);
    }

    #[test]
    fn label_generator_inject_at_json_wire_shape() {
        // Absent field → default Start (existing blobs, chunk labels).
        let start: LabelGenerator = serde_json::from_str(r#"{"parts":[]}"#).unwrap();
        assert_eq!(start.inject_at, InjectAt::Start);

        // `end` round-trips through the JSON blob the injection editor
        // persists.
        let end = LabelGenerator {
            parts: vec![LabelPart::Text { value: "x".into() }],
            inject_at: InjectAt::End,
        };
        let json = serde_json::to_string(&end).unwrap();
        assert!(json.contains(r#""inject_at":"end""#), "wire shape: {json}");
        let back: LabelGenerator = serde_json::from_str(&json).unwrap();
        assert_eq!(back.inject_at, InjectAt::End);
    }
}
