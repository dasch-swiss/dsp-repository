//! ODD (One Document Does it all) parsing and processing
//!
//! Contains ODD document parsing, predicate evaluation, and CSS class extraction.
//!
//! # Source-model extractors
//!
//! Some ODDs (notably those inheriting from `teipublisher.odd`) carry
//! processing-model semantics that go beyond generic TEI (`parent::`,
//! `ancestor::`, `count(ancestor::…)`, `$parameters?…`). We do NOT emulate
//! these engines. Instead, publisher-specific interpretation is quarantined
//! into subdirectories under this module (currently only [`publisher`]) and
//! exposed to the rest of the codebase through the [`SourceModelExtractor`]
//! trait boundary. Each extractor translates its source language into a
//! [`ResolvedElement`] — a neutral list of marker-class strings — that
//! load writes into `node_marker_classes` opaque of any publisher
//! vocabulary.

pub mod conflict;
pub mod css_extractor;
pub mod parser;
pub mod predicate_css;
pub mod publisher;

pub use conflict::{classify_models, ConflictMap, ModelGuard};
pub use css_extractor::{
    build_class_to_element_map, collect_odd_classes, extract_matching_classes, extract_matching_classes_with_map,
};
use indexmap::IndexMap;
pub use parser::{
    load_odd_models, merge_models, parse_odd, resolve_odd_chain, resolve_odd_chain_logged, OddSkip, OddWarning,
};
pub use predicate_css::{
    element_predicate_to_selector, is_attr_exists_predicate, is_negated_attr_predicate, predicate_display_label,
    predicate_to_css_selector,
};

use crate::core::ProcessingModel;

/// Result of *any* source-model extractor for one element occurrence.
///
/// This is the neutral contract crossing the extractor boundary. Extractors
/// translate their source language (Publisher's Processing Model, other
/// future systems) into this shape. Load treats [`marker_classes`] as
/// opaque strings and writes them into `node_marker_classes` verbatim.
///
/// An empty vector means "nothing to add" — perfectly normal.
#[derive(Debug, Clone, Default)]
pub struct ResolvedElement {
    /// Marker class names to stamp on the element, e.g.
    /// `["datei-behaviour-heading", "datei-level-2"]`. The extractor owns the
    /// naming; nothing outside the extractor should introspect these strings
    /// beyond the generic prefix-to-data-attribute projection performed by
    /// the renderer.
    pub marker_classes: Vec<String>,
}

/// Live context passed to an extractor per element during load.
pub struct ElementContext<'a> {
    /// Local element name, lowercased.
    pub element_name: &'a str,
    /// Attributes on this element (name → value), insertion-ordered.
    pub attributes: &'a IndexMap<String, String>,
    /// Ancestor element names, outermost first. This element is NOT included.
    pub ancestor_names: &'a [String],
}

/// A source-model extractor produces marker classes for element occurrences
/// during load, based on some ODD-derived processing model.
///
/// Implementors live under `src/odd/<vendor>/` (currently only
/// `src/odd/publisher/`). Nothing outside `src/odd/` should depend on any
/// concrete implementation — the rest of the codebase deals only with
/// `dyn SourceModelExtractor` and [`ResolvedElement`].
pub trait SourceModelExtractor: Send + Sync {
    /// Cheap check performed once per ODD load. If false, the extractor
    /// is skipped for every element from this ODD.
    fn applies_to(&self, model: &ProcessingModel) -> bool;

    /// Called per element during load. Returning
    /// `ResolvedElement::default()` (empty marker_classes) means "nothing to
    /// add" and is perfectly normal.
    fn resolve(&self, model: &ProcessingModel, ctx: &ElementContext) -> ResolvedElement;
}

/// Construct the registered source-model extractors.
///
/// Called once per load session by callers of `load_in_conn`. The order
/// is stable and defined by this function; extractors run in that order and
/// their marker contributions are unioned into the node's marker set (then
/// sorted and deduped).
///
/// The TEI-Publisher extractor is **always** present — it stamps the
/// `datei-behaviour-{name}` marker, which is TEI P5 spec metadata
/// (Guidelines §23.5.4.1, the `@behaviour` attribute of `<model>`) and
/// must be preserved unconditionally.
///
/// `emit_publisher_levels` gates ONLY the Publisher-specific heading-level
/// marker (`datei-level-{n}`, derived from a `count(ancestor::…)` param).
/// A project may switch it off — via `project_meta.publisher_levels_enabled`,
/// read with [`crate::ir::IrDb::get_publisher_levels_enabled_in_conn`] —
/// when its own ODD/config supplies heading structure and the Publisher
/// level heuristic would only get in the way. Behaviour markers are
/// unaffected. Either way the extractor only gathers information;
/// configuration remains the sole authority on rendering (CLAUDE.md
/// guiding principles).
pub fn extractors(emit_publisher_levels: bool) -> Vec<Box<dyn SourceModelExtractor>> {
    let extractor = if emit_publisher_levels {
        publisher::TeiPublisherExtractor::new()
    } else {
        publisher::TeiPublisherExtractor::without_levels()
    };
    vec![Box::new(extractor)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn publisher_extractor_is_always_present() {
        // `datei-behaviour-*` is non-negotiable, so the extractor exists in
        // both modes — the flag only changes what it emits, not whether it
        // runs.
        assert_eq!(extractors(true).len(), 1);
        assert_eq!(extractors(false).len(), 1);
    }
}
