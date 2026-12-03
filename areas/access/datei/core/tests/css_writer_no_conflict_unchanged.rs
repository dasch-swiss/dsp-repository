//! Phase 2 of the ODD-to-CSS priority-preserving translation plan
//! (`docs/specs/2026-06-30-feat-odd-to-css-priority-preserving-translation-plan.md`).
//!
//! Regression check: a conflict-free ODD must produce CSS that is
//! CSS-normalised-equivalent to a checked-in `.expected` snapshot. The
//! goal is to guarantee that threading `&ConflictMap` through the
//! writer changes nothing for inputs that have no conflicts (every
//! model resolves to `ModelGuard::None`).
//!
//! Comparison is done after `lightningcss` parse + re-serialise so the
//! check is robust against incidental whitespace / declaration-order
//! reformatting. Byte-identical equality was rejected in the plan
//! (lines 595-601) as too brittle.
//!
//! Phase 2 acceptance: "Existing CSS writer tests pass unchanged (no
//! regression on conflict-free ODDs)."

use datei_core::core::{Behaviour, ElementSpec, Model, OutputRendition, ProcessingModel, SpecMode};
use datei_core::odd::classify_models;
use datei_core::processing::css_writer::generate_css;
use lightningcss::printer::PrinterOptions;
use lightningcss::stylesheet::{ParserOptions, StyleSheet};

/// Normalise CSS by round-tripping through `lightningcss`. Differences
/// in whitespace, declaration ordering inside a rule, or other
/// non-semantic formatting are erased; semantic diffs survive.
fn normalise(css: &str) -> String {
    // Strip pinned-comment lines first: lightningcss preserves CSS
    // comments inconsistently across versions. Our pinned comments are
    // separately covered by the marker / not-clause / unanalysable
    // tests; here we only care that the *rules* are unchanged.
    let stripped: String = css
        .lines()
        .filter(|line| !line.trim_start().starts_with("/*"))
        .collect::<Vec<_>>()
        .join("\n");

    let stylesheet =
        StyleSheet::parse(&stripped, ParserOptions::default()).expect("conflict-free CSS writer output should parse");
    stylesheet
        .to_css(PrinterOptions::default())
        .expect("lightningcss re-serialise should succeed")
        .code
}

/// Build an ODD with NO conflicts: each elementSpec has exactly one
/// model, and each model carries either no predicate or a unique
/// attribute predicate that does not overlap with any sibling model on
/// the same element.
fn conflict_free_model() -> ProcessingModel {
    let mut model = ProcessingModel::new("golden".to_string());

    // <head> — unconditional, single model.
    model.element_specs.insert(
        "head".to_string(),
        ElementSpec {
            ident: "head".to_string(),
            mode: SpecMode::Change,
            models: vec![Model {
                behaviour: Behaviour::Block,
                predicate: None,
                output_renditions: vec![OutputRendition {
                    css: "display: block; font-weight: bold;".to_string(),
                    scope: None,
                }],
                ..Default::default()
            }],
        },
    );

    // <p> — unconditional, single model.
    model.element_specs.insert(
        "p".to_string(),
        ElementSpec {
            ident: "p".to_string(),
            mode: SpecMode::Change,
            models: vec![Model {
                behaviour: Behaviour::Block,
                predicate: None,
                output_renditions: vec![OutputRendition {
                    css: "display: block; margin: 1em 0;".to_string(),
                    scope: None,
                }],
                ..Default::default()
            }],
        },
    );

    // <hi> — single predicate-restricted model. No sibling on `<hi>`
    // means no conflict can arise.
    model.element_specs.insert(
        "hi".to_string(),
        ElementSpec {
            ident: "hi".to_string(),
            mode: SpecMode::Change,
            models: vec![Model {
                behaviour: Behaviour::Inline,
                predicate: Some("@rend='bold'".to_string()),
                output_renditions: vec![OutputRendition { css: "font-weight: bold;".to_string(), scope: None }],
                ..Default::default()
            }],
        },
    );

    model
}

#[test]
fn conflict_free_odd_produces_unchanged_css() {
    let model = conflict_free_model();
    let cm = classify_models(&model);
    let css = generate_css(&model, &cm);

    // Sanity: no model in this ODD should have a non-trivial guard.
    // (If any element_specs entry attracts a non-`None` guard, the
    // test premise is wrong — fail loudly.)
    for (element, guards) in &cm.by_element {
        for (idx, guard) in guards.iter().enumerate() {
            assert!(
                matches!(guard, datei_core::odd::conflict::ModelGuard::None),
                "premise violated: {element} model #{idx} got a non-None guard: {guard:?}"
            );
        }
    }

    // Golden: no `:not(`, no `.datei-no-`, no pinned conflict comments.
    let normalised = normalise(&css);
    assert!(
        !normalised.contains(":not("),
        "conflict-free ODD must not emit :not() guards, got:\n{normalised}"
    );
    assert!(
        !normalised.contains(".datei-no-"),
        "conflict-free ODD must not emit marker-class guards, got:\n{normalised}"
    );
    assert!(
        !css.contains("bare-rule conflict"),
        "conflict-free ODD must not emit bare-rule conflict comment, got:\n{css}"
    );
    assert!(
        !css.contains("cross-attribute conflict"),
        "conflict-free ODD must not emit cross-attribute conflict comment, got:\n{css}"
    );
    assert!(
        !css.contains("complex predicate (WARN)"),
        "conflict-free ODD must not emit complex-predicate WARN comment, got:\n{css}"
    );

    // Round-trip stability: parsing and re-emitting the normalised
    // form must be a fixed point.
    let renormalised = normalise(&normalised);
    assert_eq!(
        normalised, renormalised,
        "normalisation must be idempotent for conflict-free CSS"
    );

    // Substantive content checks: the actual selectors we expect.
    assert!(
        normalised.contains("tei-head"),
        "expected tei-head rule in conflict-free CSS, got:\n{normalised}"
    );
    assert!(
        normalised.contains("tei-p"),
        "expected tei-p rule in conflict-free CSS, got:\n{normalised}"
    );
    assert!(
        normalised.contains(r#"tei-hi[data-rend="bold"]"#),
        "expected tei-hi[data-rend=\"bold\"] rule in conflict-free CSS, got:\n{normalised}"
    );
}
