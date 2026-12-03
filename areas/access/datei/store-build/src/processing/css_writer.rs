//! The writes of `processing/css_writer`; its reads are `datei_store`'s.

pub use datei_store::processing::css_writer::*;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{Behaviour, ElementSpec, Model, OutputRendition, ProcessingModel, RenditionScope, SpecMode};

    /// Build a `ConflictMap` from a test model. The in-file tests
    /// don't construct cross-attribute or bare-after-predicate
    /// conflicts (they exercise the predicate-to-selector path), so
    /// feeding the analyser output through is the most realistic
    /// shim: any guard the analyser does emit is what the rule
    /// emitter will see in production too. See `tests/css_writer_*`
    /// for dedicated guard-shape integration tests.
    fn cm(model: &ProcessingModel) -> crate::odd::conflict::ConflictMap {
        crate::odd::conflict::classify_models(model)
    }

    #[test]
    fn generate_empty_css() {
        let model = ProcessingModel::new("test".to_string());
        let css = generate_css(&model, &cm(&model));
        assert!(css.is_empty());
    }

    #[test]
    fn generate_css_with_output_rendition() {
        let mut model = ProcessingModel::new("test".to_string());
        model.element_specs.insert(
            "pb".to_string(),
            ElementSpec {
                ident: "pb".to_string(),
                mode: SpecMode::Change,
                models: vec![Model {
                    behaviour: Behaviour::Inline,
                    output_renditions: vec![OutputRendition {
                        css: "content: '|';".to_string(),
                        scope: Some(RenditionScope::After),
                    }],
                    ..Default::default()
                }],
            },
        );

        let css = generate_css(&model, &cm(&model));
        assert!(css.contains("tei-pb::after"));
        assert!(css.contains("content: '|';"));
    }

    #[test]
    fn generate_css_with_predicate() {
        let mut model = ProcessingModel::new("test".to_string());
        model.element_specs.insert(
            "hi".to_string(),
            ElementSpec {
                ident: "hi".to_string(),
                mode: SpecMode::Change,
                models: vec![
                    Model {
                        behaviour: Behaviour::Inline,
                        predicate: Some("@rend='superscript'".to_string()),
                        output_renditions: vec![OutputRendition {
                            css: "font-size: 80%; vertical-align: super;".to_string(),
                            scope: None,
                        }],
                        ..Default::default()
                    },
                    Model {
                        behaviour: Behaviour::Inline,
                        predicate: Some("@rend='underline'".to_string()),
                        output_renditions: vec![OutputRendition {
                            css: "text-decoration: underline;".to_string(),
                            scope: None,
                        }],
                        ..Default::default()
                    },
                ],
            },
        );

        let css = generate_css(&model, &cm(&model));
        // Should generate predicate-qualified selectors
        assert!(
            css.contains(r#"tei-hi[data-rend="superscript"]"#),
            "Expected superscript selector, got: {}",
            css
        );
        assert!(
            css.contains(r#"tei-hi[data-rend="underline"]"#),
            "Expected underline selector, got: {}",
            css
        );
        assert!(css.contains("font-size: 80%"));
        assert!(css.contains("text-decoration: underline"));
    }

    #[test]
    fn generate_css_with_predicate_and_scope() {
        let mut model = ProcessingModel::new("test".to_string());
        model.element_specs.insert(
            "pb".to_string(),
            ElementSpec {
                ident: "pb".to_string(),
                mode: SpecMode::Change,
                models: vec![Model {
                    behaviour: Behaviour::Inline,
                    predicate: Some("@type='edition'".to_string()),
                    output_renditions: vec![OutputRendition {
                        css: "content: '|';".to_string(),
                        scope: Some(RenditionScope::After),
                    }],
                    ..Default::default()
                }],
            },
        );

        let css = generate_css(&model, &cm(&model));
        // Should combine predicate selector with pseudo-element
        assert!(
            css.contains(r#"tei-pb[data-type="edition"]::after"#),
            "Expected predicate+pseudo selector, got: {}",
            css
        );
    }

    #[test]
    fn generate_css_includes_both_attr_and_not_attr_predicates() {
        // When both @attr and not(@attr) exist, both generate CSS
        // (both are emitted for UI transparency).
        let mut model = ProcessingModel::new("test".to_string());
        model.element_specs.insert(
            "hi".to_string(),
            ElementSpec {
                ident: "hi".to_string(),
                mode: SpecMode::Change,
                models: vec![
                    // Various @rend predicates
                    Model {
                        behaviour: Behaviour::Inline,
                        predicate: Some("@rend='bold'".to_string()),
                        output_renditions: vec![OutputRendition { css: "font-weight: bold;".to_string(), scope: None }],
                        ..Default::default()
                    },
                    // @rendition predicate
                    Model {
                        behaviour: Behaviour::Inline,
                        predicate: Some("@rendition".to_string()),
                        output_renditions: vec![OutputRendition {
                            css: "font-style: italic;".to_string(),
                            scope: None,
                        }],
                        ..Default::default()
                    },
                    // not(@rendition) - now also generates CSS
                    Model {
                        behaviour: Behaviour::Inline,
                        predicate: Some("not(@rendition)".to_string()),
                        output_renditions: vec![OutputRendition {
                            css: "font-style: italic;".to_string(),
                            scope: None,
                        }],
                        ..Default::default()
                    },
                ],
            },
        );

        let css = generate_css(&model, &cm(&model));

        // Should have @rend='bold' selector
        assert!(
            css.contains(r#"tei-hi[data-rend="bold"]"#),
            "Expected @rend='bold' selector, got: {}",
            css
        );
        // Should have @rendition selector
        assert!(
            css.contains("tei-hi[data-rendition]"),
            "Expected @rendition selector, got: {}",
            css
        );
        // Should ALSO have not(@rendition) selector now
        assert!(
            css.contains(":not([data-rendition])"),
            "Expected :not([data-rendition]) selector, got: {}",
            css
        );
    }

    #[test]
    fn generate_css_includes_not_predicate_standalone() {
        // When only not(@attr) exists (no @attr), it should generate CSS
        let mut model = ProcessingModel::new("test".to_string());
        model.element_specs.insert(
            "hi".to_string(),
            ElementSpec {
                ident: "hi".to_string(),
                mode: SpecMode::Change,
                models: vec![
                    Model {
                        behaviour: Behaviour::Inline,
                        predicate: Some("@rend='bold'".to_string()),
                        output_renditions: vec![OutputRendition { css: "font-weight: bold;".to_string(), scope: None }],
                        ..Default::default()
                    },
                    // not(@rendition) - generates CSS
                    Model {
                        behaviour: Behaviour::Inline,
                        predicate: Some("not(@rendition)".to_string()),
                        output_renditions: vec![OutputRendition {
                            css: "font-style: italic;".to_string(),
                            scope: None,
                        }],
                        ..Default::default()
                    },
                ],
            },
        );

        let css = generate_css(&model, &cm(&model));

        // Should have not(@rendition) selector
        assert!(
            css.contains(":not([data-rendition])"),
            "Expected :not([data-rendition]) selector, got: {}",
            css
        );
    }

    #[test]
    fn generate_css_with_definitions_only_emits_odd_styles() {
        // After Step 2, `generate_css_with_definitions` is purely
        // ODD-derived: no display lists, no whitespace, no base typography.
        // Elements without ODD models therefore do not appear here.
        let mut model = ProcessingModel::new("test".to_string());
        model.element_specs.insert(
            "p".to_string(),
            ElementSpec {
                ident: "p".to_string(),
                mode: SpecMode::Change,
                models: vec![Model::default()],
            },
        );

        let css = super::generate_css_with_definitions(&model, &cm(&model));
        // Structural display-block rules now live in Default, not extracted.
        assert!(!css.contains("tei-p { display: block; }"));
        // No whitespace block in extracted output.
        assert!(!css.contains("::after { content: ' '; }"));
        // No base typography block.
        assert!(!css.contains("#tei-preview-content"));
    }

    #[test]
    fn structural_default_css_carries_all_global_rules() {
        // Global rules (`:root`, `[data-*]`) live in the
        // structural Default layer. The Dasch theme contributes only colors
        // and decorative content markers; data-attribute selectors and CSS
        // variables come from Default.
        use crate::output::default_css::generate_structural_default_css;

        let default_css = generate_structural_default_css();

        assert!(default_css.contains(":root"), "Default should contain :root block");
        assert!(default_css.contains(&format!("{}supplied-style", crate::prefix::THEME_VAR_PREFIX)));
        assert!(default_css.contains("[data-list-style="));
        assert!(default_css.contains("[data-divider="));
    }

    #[test]
    fn test_get_element_variants_returns_all_predicates() {
        // When both @attr and not(@attr) exist, both variants should be returned
        // with is_redundant always false (redundancy now handled in handler layer)
        let mut model = ProcessingModel::new("test".to_string());
        model.element_specs.insert(
            "hi".to_string(),
            ElementSpec {
                ident: "hi".to_string(),
                mode: SpecMode::Change,
                models: vec![
                    Model {
                        behaviour: Behaviour::Inline,
                        predicate: Some("@rendition".to_string()),
                        output_renditions: vec![OutputRendition {
                            css: "font-style: italic;".to_string(),
                            scope: None,
                        }],
                        ..Default::default()
                    },
                    Model {
                        behaviour: Behaviour::Inline,
                        predicate: Some("not(@rendition)".to_string()),
                        output_renditions: vec![OutputRendition {
                            css: "font-style: italic;".to_string(),
                            scope: None,
                        }],
                        ..Default::default()
                    },
                ],
            },
        );

        let variants = get_element_variants("hi", &model);

        // Should have both variants
        assert_eq!(variants.len(), 2, "Expected 2 variants, got: {:?}", variants);

        // Find the @rendition variant - is_redundant should be false
        let rendition_variant = variants
            .iter()
            .find(|(pred, _, _, _)| pred.as_deref() == Some("@rendition"))
            .expect("Should have @rendition variant");
        assert!(!rendition_variant.3, "@rendition variant should have is_redundant=false");

        // Find the not(@rendition) variant - is_redundant should also be false
        let not_rendition_variant = variants
            .iter()
            .find(|(pred, _, _, _)| pred.as_deref() == Some("not(@rendition)"))
            .expect("Should have not(@rendition) variant");
        assert!(
            !not_rendition_variant.3,
            "not(@rendition) variant should have is_redundant=false"
        );
    }

    #[test]
    fn test_get_element_variants_single_not_predicate() {
        // When only not(@attr) exists (no @attr), is_redundant should be false
        let mut model = ProcessingModel::new("test".to_string());
        model.element_specs.insert(
            "hi".to_string(),
            ElementSpec {
                ident: "hi".to_string(),
                mode: SpecMode::Change,
                models: vec![Model {
                    behaviour: Behaviour::Inline,
                    predicate: Some("not(@rendition)".to_string()),
                    output_renditions: vec![OutputRendition { css: "font-style: italic;".to_string(), scope: None }],
                    ..Default::default()
                }],
            },
        );

        let variants = get_element_variants("hi", &model);

        assert_eq!(variants.len(), 1);
        let (_, _, _, is_redundant) = &variants[0];
        assert!(!is_redundant, "is_redundant should always be false");
    }

    #[test]
    fn test_is_valid_css_element_name() {
        use super::is_valid_css_element_name;

        // Valid names
        assert!(is_valid_css_element_name("hi"));
        assert!(is_valid_css_element_name("persName"));
        assert!(is_valid_css_element_name("pers-name"));

        // Invalid names (XPath constructs)
        assert!(!is_valid_css_element_name("node()"));
        assert!(!is_valid_css_element_name("element()"));
        assert!(!is_valid_css_element_name("text()"));

        // Invalid names (other)
        assert!(!is_valid_css_element_name("foo[bar]"));
        assert!(!is_valid_css_element_name("foo bar"));
        assert!(!is_valid_css_element_name(""));
        assert!(!is_valid_css_element_name("foo:bar"));
    }

    #[test]
    fn test_generate_css_filters_invalid_element_names() {
        // Verify the underlying `generate_css` (ODD-only) skips XPath-style
        // names like `node()` even when the model contains them with rules.
        let mut model = ProcessingModel::new("test".to_string());

        // Valid element with a rendition that produces output.
        model.element_specs.insert(
            "hi".to_string(),
            ElementSpec {
                ident: "hi".to_string(),
                mode: SpecMode::Add,
                models: vec![Model {
                    css_class: Some("italic".to_string()),
                    output_renditions: vec![OutputRendition { css: "font-style: italic".to_string(), scope: None }],
                    ..Default::default()
                }],
            },
        );

        // Invalid element name (XPath node test) — must be filtered out.
        model.element_specs.insert(
            "node()".to_string(),
            ElementSpec {
                ident: "node()".to_string(),
                mode: SpecMode::Add,
                models: vec![Model {
                    css_class: Some("foo".to_string()),
                    output_renditions: vec![OutputRendition { css: "color: red".to_string(), scope: None }],
                    ..Default::default()
                }],
            },
        );

        let css = generate_css_with_definitions(&model, &cm(&model));

        // Should contain valid element (via ODD rule)
        assert!(css.contains("tei-hi"), "CSS should contain tei-hi from ODD rule");
        // Should NOT contain invalid elements
        assert!(!css.contains("tei-node()"), "CSS should not contain invalid element tei-node()");
    }

    #[test]
    fn test_get_element_variants_deduplicates_by_selector() {
        // Multiple models with complex predicates that all produce the same selector
        let mut model = ProcessingModel::new("test".to_string());
        model.element_specs.insert(
            "add".to_string(),
            ElementSpec {
                ident: "add".to_string(),
                mode: SpecMode::Change,
                models: vec![
                    Model {
                        predicate: Some("$parameters?type='version'".to_string()),
                        ..Default::default()
                    },
                    Model {
                        predicate: Some("@place = 'superimposed' and parent::fw".to_string()),
                        ..Default::default()
                    },
                    Model {
                        predicate: Some("parent::metamark and @place='above'".to_string()),
                        ..Default::default()
                    },
                ],
            },
        );

        let variants = get_element_variants("add", &model);

        // All complex predicates produce "tei-add", so should be deduplicated to 1
        assert_eq!(variants.len(), 1, "Expected 1 variant after deduplication, got: {:?}", variants);
        assert_eq!(variants[0].2, "tei-add"); // CSS selector
        assert_eq!(variants[0].1, "add"); // display label
    }

    #[test]
    fn test_get_element_variants_keeps_distinct_selectors() {
        // Models with simple predicates that produce different selectors
        let mut model = ProcessingModel::new("test".to_string());
        model.element_specs.insert(
            "hi".to_string(),
            ElementSpec {
                ident: "hi".to_string(),
                mode: SpecMode::Change,
                models: vec![
                    Model {
                        predicate: Some("@rend='superscript'".to_string()),
                        ..Default::default()
                    },
                    Model {
                        predicate: Some("@rend='subscript'".to_string()),
                        ..Default::default()
                    },
                    Model { predicate: None, ..Default::default() },
                ],
            },
        );

        let variants = get_element_variants("hi", &model);

        // Each produces a different selector, so 3 variants
        assert_eq!(
            variants.len(),
            3,
            "Expected 3 variants for distinct selectors, got: {:?}",
            variants
        );
    }
}
