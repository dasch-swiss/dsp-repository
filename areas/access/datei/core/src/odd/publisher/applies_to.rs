//! Detect whether a [`ProcessingModel`] derives from `teipublisher.odd`.
//!
//! Two independent signals, either sufficient:
//!
//! 1. **Source chain.** The `schemaSpec/@source` value points to a URL or filename that ends in
//!    `teipublisher.odd` (case-insensitive). This is the fast, positive-identification path for
//!    ODDs that carry an explicit inheritance edge.
//! 2. **Heuristic.** Any element spec has a `<model>` whose `predicate` contains a
//!    Publisher-flavoured XPath axis (`parent::`, `ancestor::`) or the `count(` function. This
//!    catches ODDs shipped without a resolvable source chain (e.g. `ehkka.odd` in our test asset)
//!    that still speak Publisher's dialect verbatim.
//!
//! We deliberately do NOT try to walk the full `resolve_odd_chain` here —
//! the model may already be merged by the time the extractor sees it, and
//! at that point the `source` field carries the leaf ODD's source only.

use crate::core::ProcessingModel;

/// Return true if the model was authored against `teipublisher.odd`
/// (directly or transitively).
pub fn is_publisher_derived(model: &ProcessingModel) -> bool {
    source_names_teipublisher(model.source.as_deref()) || uses_publisher_predicate_dialect(model)
}

/// Signal 1: the top-level source URL / filename ends in `teipublisher.odd`.
fn source_names_teipublisher(source: Option<&str>) -> bool {
    let Some(s) = source else {
        return false;
    };
    // Grab the trailing path segment (after the last `/`) and compare
    // case-insensitively. We accept both bare file names and URLs.
    let leaf = s.rsplit(['/', '\\']).next().unwrap_or(s);
    leaf.eq_ignore_ascii_case("teipublisher.odd")
}

/// Signal 2: at least one model uses a Publisher-flavoured axis or function.
fn uses_publisher_predicate_dialect(model: &ProcessingModel) -> bool {
    for spec in model.element_specs.values() {
        for m in &spec.models {
            let Some(pred) = m.predicate.as_deref() else {
                continue;
            };
            if predicate_is_publisher_flavoured(pred) {
                return true;
            }
        }
        // `count(ancestor::…)` also shows up in <param> values, notably
        // for level="count(ancestor::div)". Treat that as a Publisher
        // signal too — it means the ODD is authored against the
        // Processing Model runtime.
        for m in &spec.models {
            for v in m.params.values() {
                if predicate_is_publisher_flavoured(v) {
                    return true;
                }
            }
        }
    }
    false
}

fn predicate_is_publisher_flavoured(s: &str) -> bool {
    s.contains("parent::") || s.contains("ancestor::") || s.contains("count(")
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use indexmap::IndexMap;

    use super::*;
    use crate::core::{Behaviour, ElementSpec, Model, ProcessingModel, SpecMode};

    fn spec_with_predicate(predicate: Option<&str>) -> ElementSpec {
        ElementSpec {
            ident: "head".to_string(),
            mode: SpecMode::Change,
            models: vec![Model {
                behaviour: Behaviour::Block,
                predicate: predicate.map(str::to_string),
                output: None,
                css_class: None,
                output_renditions: vec![],
                params: HashMap::new(),
                pb_template: None,
                use_source_rendition: false,
            }],
        }
    }

    fn model_with_source(source: Option<&str>) -> ProcessingModel {
        ProcessingModel {
            ident: "odd".to_string(),
            source: source.map(str::to_string),
            element_specs: IndexMap::new(),
        }
    }

    #[test]
    fn pure_publisher_source_url_enables() {
        let m = model_with_source(Some("https://teipublisher.org/schema/teipublisher.odd"));
        assert!(is_publisher_derived(&m));
    }

    #[test]
    fn bare_filename_source_enables() {
        let m = model_with_source(Some("teipublisher.odd"));
        assert!(is_publisher_derived(&m));
    }

    #[test]
    fn case_insensitive_source_match() {
        let m = model_with_source(Some("path/to/TeiPublisher.ODD"));
        assert!(is_publisher_derived(&m));
    }

    #[test]
    fn heuristic_parent_axis_enables_without_source_chain() {
        let mut m = model_with_source(None);
        m.element_specs
            .insert("head".to_string(), spec_with_predicate(Some("parent::div")));
        assert!(is_publisher_derived(&m));
    }

    #[test]
    fn heuristic_ancestor_axis_enables() {
        let mut m = model_with_source(None);
        m.element_specs
            .insert("head".to_string(), spec_with_predicate(Some("ancestor::div")));
        assert!(is_publisher_derived(&m));
    }

    #[test]
    fn heuristic_count_function_enables() {
        let mut m = model_with_source(None);
        m.element_specs
            .insert("head".to_string(), spec_with_predicate(Some("count(ancestor::div) > 1")));
        assert!(is_publisher_derived(&m));
    }

    #[test]
    fn count_in_param_value_enables() {
        // Even if no predicate mentions count(), a `level="count(...)"`
        // param is a Publisher signal.
        let mut m = model_with_source(None);
        let mut params = HashMap::new();
        params.insert("level".to_string(), "count(ancestor::div)".to_string());
        let spec = ElementSpec {
            ident: "head".to_string(),
            mode: SpecMode::Change,
            models: vec![Model {
                behaviour: Behaviour::Heading,
                predicate: Some("@type='chapter'".to_string()),
                output: None,
                css_class: None,
                output_renditions: vec![],
                params,
                pb_template: None,
                use_source_rendition: false,
            }],
        };
        m.element_specs.insert("head".to_string(), spec);
        assert!(is_publisher_derived(&m));
    }

    #[test]
    fn plain_attr_predicate_only_does_not_enable() {
        let mut m = model_with_source(None);
        m.element_specs
            .insert("hi".to_string(), spec_with_predicate(Some("@rend='italic'")));
        assert!(!is_publisher_derived(&m));
    }

    #[test]
    fn empty_model_does_not_enable() {
        let m = model_with_source(None);
        assert!(!is_publisher_derived(&m));
    }
}
