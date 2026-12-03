//! Verifies that `generate_css` emits BOTH plain rules for a
//! cross-attribute predicate-vs-predicate pair on the same element
//! (no `:not()` guard, no cross-attribute-conflict comment).
//!
//! Per the PRD's worked example
//! (`docs/specs/2026-06-30-odd-css-priority-translation-PRD.md`
//! lines 451-490) and the dedup plan
//! (`docs/specs/2026-06-30-minimal-css-dedup-plan.md` §"Problem B"),
//! cross-attribute pairs are intentionally NOT guarded — the analyser
//! emits both rules plain and the CSS cascade resolves any actual
//! overlap. This trades strict first-match-wins for minimal,
//! readable preset CSS.
//!
//! Shape: two predicate-bearing models on `<hi>`, the first on
//! `@rend='bold'`, the second on `@type='emph'`. The second model's
//! selector must NOT carry `:not([data-rend="bold"])`.

use datei_core::core::{Behaviour, ElementSpec, Model, OutputRendition, ProcessingModel, SpecMode};
use datei_core::odd::classify_models;
use datei_core::processing::css_writer::generate_css;

#[test]
fn cross_attribute_predicate_pair_emits_plain_rules_no_not_clause() {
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
                Model {
                    behaviour: Behaviour::Inline,
                    predicate: Some("@type='emph'".to_string()),
                    output_renditions: vec![OutputRendition { css: "color: red;".to_string(), scope: None }],
                    ..Default::default()
                },
            ],
        },
    );

    let cm = classify_models(&model);
    let css = generate_css(&model, &cm);

    // Both rules emitted plain — no `:not()` guard.
    assert!(
        css.contains(r#"tei-hi[data-rend="bold"]"#),
        "expected plain selector for the first model, got:\n{css}"
    );
    assert!(
        css.contains(r#"tei-hi[data-type="emph"]"#),
        "expected plain selector for the second model, got:\n{css}"
    );

    // No `:not()` guard anywhere in the hi rules.
    assert!(
        !css.contains(r#":not([data-rend="bold"])"#),
        "expected NO :not() guard on the second model, got:\n{css}"
    );

    // No cross-attribute-conflict comment anymore.
    assert!(
        !css.contains("cross-attribute conflict"),
        "expected NO cross-attribute-conflict comment, got:\n{css}"
    );
}
