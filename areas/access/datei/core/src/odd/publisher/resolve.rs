//! First-match-wins resolver over a Publisher `<elementSpec>`.
//!
//! Iterates `spec.models` in document order and returns the first model
//! whose predicate evaluates to `true`. When the winning model carries a
//! `level` parameter of the form `count(ancestor::NAME)`, the level is
//! evaluated against the same [`ElementContext`].
//!
//! This module is the *only* place in the codebase that knows Publisher's
//! `first-match-wins` semantics.

use crate::core::{Behaviour, ElementSpec};
use crate::odd::publisher::predicate::{evaluate, evaluate_count_ancestor};
use crate::odd::ElementContext;

/// Result of resolving one element occurrence against a Publisher elementSpec.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublisherResolved {
    pub behaviour: Behaviour,
    pub level: Option<u32>,
}

/// Return the first model in `spec.models` whose predicate evaluates to
/// `true`, translated into a [`PublisherResolved`]. A bare model (no
/// predicate) always matches.
///
/// Returns `None` only when no model matches — a defensive branch for
/// element specs that carry only attribute-conditioned models without a
/// bare fallback.
pub fn resolve_first_match(spec: &ElementSpec, ctx: &ElementContext) -> Option<PublisherResolved> {
    for model in &spec.models {
        if !evaluate(model.predicate.as_deref(), ctx) {
            continue;
        }
        // Extract level from `params["level"]` if it looks like a count()
        // call. Numeric literals (e.g. `level="2"`) are also honoured for
        // completeness, though the stock Publisher ODD only uses count().
        let level = model.params.get("level").and_then(|v| extract_level(v, ctx));
        return Some(PublisherResolved { behaviour: model.behaviour, level });
    }
    None
}

fn extract_level(value: &str, ctx: &ElementContext) -> Option<u32> {
    let v = value.trim();
    if let Some(n) = evaluate_count_ancestor(v, ctx) {
        return Some(n);
    }
    // Also accept a plain integer literal.
    v.parse::<u32>().ok()
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use indexmap::IndexMap;

    use super::*;
    use crate::core::{Behaviour, ElementSpec, Model, OutputRendition, SpecMode};

    /// Build the exact seven-model `<head>` spec from `teipublisher.odd`.
    fn stock_head_spec() -> ElementSpec {
        let m1 = Model {
            behaviour: Behaviour::Inline,
            predicate: Some("$parameters?header='short'".to_string()),
            output: None,
            css_class: None,
            output_renditions: vec![],
            params: HashMap::new(),
            pb_template: None,
            use_source_rendition: false,
        };
        let m2 = model_with_rendition("parent::figure", Behaviour::Block, "font-style: italic;");
        let m3 = model_with_rendition("parent::table", Behaviour::Block, "font-style: italic;");
        let m4 = model_with_rendition("parent::lg", Behaviour::Block, "font-style: italic;");
        let m5 = model_with_rendition("parent::list", Behaviour::Block, "font-weight: bold;");
        let mut m6_params = HashMap::new();
        m6_params.insert("level".to_string(), "count(ancestor::div)".to_string());
        let m6 = Model {
            behaviour: Behaviour::Heading,
            predicate: Some("parent::div".to_string()),
            output: None,
            css_class: None,
            output_renditions: vec![],
            params: m6_params,
            pb_template: None,
            use_source_rendition: false,
        };
        let m7 = Model {
            behaviour: Behaviour::Block,
            predicate: None,
            output: None,
            css_class: None,
            output_renditions: vec![],
            params: HashMap::new(),
            pb_template: None,
            use_source_rendition: false,
        };
        ElementSpec {
            ident: "head".to_string(),
            mode: SpecMode::Change,
            models: vec![m1, m2, m3, m4, m5, m6, m7],
        }
    }

    fn model_with_rendition(pred: &str, beh: Behaviour, css: &str) -> Model {
        Model {
            behaviour: beh,
            predicate: Some(pred.to_string()),
            output: None,
            css_class: None,
            output_renditions: vec![OutputRendition { css: css.to_string(), scope: None }],
            params: HashMap::new(),
            pb_template: None,
            use_source_rendition: false,
        }
    }

    fn ctx<'a>(ancestors: &'a [String], attrs: &'a IndexMap<String, String>) -> ElementContext<'a> {
        ElementContext {
            element_name: "head",
            attributes: attrs,
            ancestor_names: ancestors,
        }
    }

    #[test]
    fn head_under_single_div_is_heading_level_1() {
        let spec = stock_head_spec();
        let ancestors = vec!["body".to_string(), "div".to_string()];
        let attrs = IndexMap::new();
        let r = resolve_first_match(&spec, &ctx(&ancestors, &attrs)).unwrap();
        assert_eq!(r.behaviour, Behaviour::Heading);
        assert_eq!(r.level, Some(1));
    }

    #[test]
    fn head_under_nested_div_is_heading_level_2() {
        let spec = stock_head_spec();
        let ancestors = vec!["body".to_string(), "div".to_string(), "div".to_string()];
        let attrs = IndexMap::new();
        let r = resolve_first_match(&spec, &ctx(&ancestors, &attrs)).unwrap();
        assert_eq!(r.behaviour, Behaviour::Heading);
        assert_eq!(r.level, Some(2));
    }

    #[test]
    fn head_under_figure_is_block_no_level() {
        let spec = stock_head_spec();
        let ancestors = vec!["body".to_string(), "figure".to_string()];
        let attrs = IndexMap::new();
        let r = resolve_first_match(&spec, &ctx(&ancestors, &attrs)).unwrap();
        assert_eq!(r.behaviour, Behaviour::Block);
        assert_eq!(r.level, None);
    }

    #[test]
    fn head_under_lg_is_block_no_level() {
        let spec = stock_head_spec();
        let ancestors = vec!["body".to_string(), "lg".to_string()];
        let attrs = IndexMap::new();
        let r = resolve_first_match(&spec, &ctx(&ancestors, &attrs)).unwrap();
        assert_eq!(r.behaviour, Behaviour::Block);
    }

    #[test]
    fn head_orphan_falls_through_to_bare_block() {
        let spec = stock_head_spec();
        let ancestors: Vec<String> = vec![];
        let attrs = IndexMap::new();
        let r = resolve_first_match(&spec, &ctx(&ancestors, &attrs)).unwrap();
        assert_eq!(r.behaviour, Behaviour::Block);
        assert_eq!(r.level, None);
    }

    #[test]
    fn parameters_predicate_short_circuits_to_next_model() {
        // The $parameters?header='short' predicate always evaluates to
        // false in our runtime, so it's never selected — even though it
        // comes first.
        let spec = stock_head_spec();
        let ancestors = vec!["body".to_string(), "figure".to_string()];
        let attrs = IndexMap::new();
        let r = resolve_first_match(&spec, &ctx(&ancestors, &attrs)).unwrap();
        assert_eq!(r.behaviour, Behaviour::Block);
    }

    #[test]
    fn omit_behaviour_via_ehkka_style_override() {
        // Simulate an ehkka.odd change-mode override that inserts an
        // <head type="hidden"> → omit rule *before* the stock cascade.
        let mut spec = stock_head_spec();
        let mut omit_model = Model {
            behaviour: Behaviour::Omit,
            predicate: Some("@type='hidden'".to_string()),
            output: None,
            css_class: None,
            output_renditions: vec![],
            params: HashMap::new(),
            pb_template: None,
            use_source_rendition: false,
        };
        omit_model.behaviour = Behaviour::Omit;
        spec.models.insert(0, omit_model);
        let ancestors = vec!["body".to_string(), "div".to_string()];
        let mut attrs = IndexMap::new();
        attrs.insert("type".to_string(), "hidden".to_string());
        let r = resolve_first_match(&spec, &ctx(&ancestors, &attrs)).unwrap();
        assert_eq!(r.behaviour, Behaviour::Omit);
        assert_eq!(r.level, None);
    }

    #[test]
    fn plain_integer_level_param_is_accepted() {
        // Not from stock Publisher, but the resolver should tolerate a
        // hand-written `level="3"` param.
        let mut params = HashMap::new();
        params.insert("level".to_string(), "3".to_string());
        let spec = ElementSpec {
            ident: "head".to_string(),
            mode: SpecMode::Change,
            models: vec![Model {
                behaviour: Behaviour::Heading,
                predicate: None,
                output: None,
                css_class: None,
                output_renditions: vec![],
                params,
                pb_template: None,
                use_source_rendition: false,
            }],
        };
        let ancestors: Vec<String> = vec![];
        let attrs = IndexMap::new();
        let r = resolve_first_match(&spec, &ctx(&ancestors, &attrs)).unwrap();
        assert_eq!(r.behaviour, Behaviour::Heading);
        assert_eq!(r.level, Some(3));
    }
}
