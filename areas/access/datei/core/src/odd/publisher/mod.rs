//! TEI Publisher source-model extractor.
//!
//! Everything TEI-Publisher-specific about our ODD interpretation lives in
//! this subtree. See [`crate::odd`] for the [`SourceModelExtractor`] trait
//! boundary and the neutral `ResolvedElement` contract.
//!
//! **Scope.** We extract *just enough* Publisher Processing Model semantics
//! to produce a styleable HTML DOM — currently: which behaviour label
//! (`heading`, `block`, `omit`, …) and heading level applies to each element
//! occurrence. We deliberately do NOT reproduce Publisher's runtime,
//! `$parameters?…` UI switches, `<pb:template>`, `content` / `url` params,
//! or the semantic-HTML mapping. See `docs/architecture/publisher-extractor.md`.
//!
//! **Isolation rule.** Nothing outside this subtree may reference publisher
//! vocabulary (`parent::`, `ancestor::`, `count(`, `heading`, `TeiPublisher`,
//! `teipublisher.odd`). The boundary test in
//! `tests/publisher_vocabulary_boundary.rs` enforces this at CI time.

use crate::core::ProcessingModel;
use crate::odd::{ElementContext, ResolvedElement, SourceModelExtractor};

pub mod applies_to;
pub mod predicate;
pub mod resolve;
pub mod vocabulary;

/// The TEI Publisher source-model extractor.
///
/// Constructed once per load session by [`crate::odd::extractors`]. Its
/// [`applies_to`](SourceModelExtractor::applies_to) check gates every call
/// to [`resolve`](SourceModelExtractor::resolve): if the model is not
/// Publisher-derived, the extractor is silently skipped for every element.
///
/// `emit_levels` gates ONLY the Publisher-specific heading-level marker
/// (`datei-level-{n}`, derived from a `count(ancestor::…)` param). The
/// `datei-behaviour-{name}` marker is TEI P5 spec metadata (Guidelines
/// §23.5.4.1 — the `@behaviour` attribute of `<model>`) and is **always**
/// stamped, regardless of this flag. Behaviour preservation is a hard,
/// non-negotiable rule; only the level implementation is optional.
pub struct TeiPublisherExtractor {
    emit_levels: bool,
}

impl TeiPublisherExtractor {
    /// Create an extractor that emits both behaviour and level markers.
    pub fn new() -> Self {
        Self { emit_levels: true }
    }

    /// Create an extractor whose level (`datei-level-{n}`) markers are
    /// suppressed. Behaviour markers are still emitted.
    pub fn without_levels() -> Self {
        Self { emit_levels: false }
    }
}

impl Default for TeiPublisherExtractor {
    fn default() -> Self {
        Self::new()
    }
}

impl SourceModelExtractor for TeiPublisherExtractor {
    fn applies_to(&self, model: &ProcessingModel) -> bool {
        applies_to::is_publisher_derived(model)
    }

    fn resolve(&self, model: &ProcessingModel, ctx: &ElementContext) -> ResolvedElement {
        let Some(spec) = model.element_specs.get(ctx.element_name) else {
            return ResolvedElement::default();
        };
        match resolve::resolve_first_match(spec, ctx) {
            None => ResolvedElement::default(),
            Some(r) => {
                let mut classes = Vec::with_capacity(2);
                // `datei-behaviour-*` is TEI P5 spec metadata — always stamped.
                classes.push(vocabulary::behaviour_class(r.behaviour.as_str()));
                // `datei-level-*` is the Publisher heading-level implementation
                // — optional, gated by config.
                if self.emit_levels {
                    if let Some(lvl) = r.level {
                        classes.push(vocabulary::level_class(lvl));
                    }
                }
                ResolvedElement { marker_classes: classes }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use indexmap::IndexMap;

    use super::*;
    use crate::core::{Behaviour, ElementSpec, Model, ProcessingModel, SpecMode};

    fn head_spec_min() -> ElementSpec {
        let mut level_params = HashMap::new();
        level_params.insert("level".to_string(), "count(ancestor::div)".to_string());
        ElementSpec {
            ident: "head".to_string(),
            mode: SpecMode::Change,
            models: vec![
                Model {
                    behaviour: Behaviour::Heading,
                    predicate: Some("parent::div".to_string()),
                    output: None,
                    css_class: None,
                    output_renditions: vec![],
                    params: level_params,
                    pb_template: None,
                    use_source_rendition: false,
                },
                Model {
                    behaviour: Behaviour::Block,
                    predicate: None,
                    output: None,
                    css_class: None,
                    output_renditions: vec![],
                    params: HashMap::new(),
                    pb_template: None,
                    use_source_rendition: false,
                },
            ],
        }
    }

    fn model_with(spec: ElementSpec) -> ProcessingModel {
        let mut m = ProcessingModel::new("test".to_string());
        m.element_specs.insert(spec.ident.clone(), spec);
        m
    }

    #[test]
    fn resolve_head_under_two_divs_yields_behaviour_heading_and_level_2() {
        let m = model_with(head_spec_min());
        let ancestors = vec!["body".to_string(), "div".to_string(), "div".to_string()];
        let attrs = IndexMap::new();
        let ctx = ElementContext {
            element_name: "head",
            attributes: &attrs,
            ancestor_names: &ancestors,
        };
        let r = TeiPublisherExtractor::new().resolve(&m, &ctx);
        assert_eq!(
            r.marker_classes,
            vec!["datei-behaviour-heading".to_string(), "datei-level-2".to_string(),]
        );
    }

    #[test]
    fn without_levels_keeps_behaviour_but_drops_level() {
        // Hard rule: `datei-behaviour-*` is TEI P5 spec metadata and is
        // stamped in every mode. Only the Publisher `datei-level-*`
        // implementation is suppressed when levels are off.
        let m = model_with(head_spec_min());
        let ancestors = vec!["body".to_string(), "div".to_string(), "div".to_string()];
        let attrs = IndexMap::new();
        let ctx = ElementContext {
            element_name: "head",
            attributes: &attrs,
            ancestor_names: &ancestors,
        };
        let r = TeiPublisherExtractor::without_levels().resolve(&m, &ctx);
        assert_eq!(
            r.marker_classes,
            vec!["datei-behaviour-heading".to_string()],
            "behaviour must survive; level must be gone"
        );
    }

    #[test]
    fn resolve_head_under_paragraph_falls_through_to_block_only() {
        let m = model_with(head_spec_min());
        let ancestors = vec!["body".to_string(), "p".to_string()];
        let attrs = IndexMap::new();
        let ctx = ElementContext {
            element_name: "head",
            attributes: &attrs,
            ancestor_names: &ancestors,
        };
        let r = TeiPublisherExtractor::new().resolve(&m, &ctx);
        // No level marker because the bare-fallback model has no level param.
        assert_eq!(r.marker_classes, vec!["datei-behaviour-block".to_string()]);
    }

    #[test]
    fn resolve_unknown_element_returns_empty() {
        let m = model_with(head_spec_min());
        let ancestors: Vec<String> = vec![];
        let attrs = IndexMap::new();
        let ctx = ElementContext {
            element_name: "unrecognised",
            attributes: &attrs,
            ancestor_names: &ancestors,
        };
        let r = TeiPublisherExtractor::new().resolve(&m, &ctx);
        assert!(r.marker_classes.is_empty());
    }

    #[test]
    fn applies_to_reflects_detector() {
        // Detector short-circuit is exercised in applies_to::tests; here
        // we just check the trait wiring reaches it.
        let mut m = ProcessingModel::new("test".to_string());
        m.source = Some("teipublisher.odd".to_string());
        assert!(TeiPublisherExtractor::new().applies_to(&m));

        let m2 = ProcessingModel::new("test".to_string());
        assert!(!TeiPublisherExtractor::new().applies_to(&m2));
    }
}
