//! Phase 2 of the ODD-to-CSS priority-preserving translation plan
//! (`docs/specs/2026-06-30-feat-odd-to-css-priority-preserving-translation-plan.md`).
//!
//! Verifies that `generate_css` emits a marker-class guard plus the
//! pinned `bare-rule conflict` comment when a bare model follows one
//! or more attribute-restricted models for the same elementSpec
//! (REQ-3.1 / REQ-3.2).
//!
//! The canonical shape: `<hi>` has two predicate-restricted models on
//! `@rend` followed by an unconditional fallback. The fallback must
//! be guarded by `.datei-no-rend` so that nodes carrying any `@rend`
//! value escape the fallback rule (load stamps `.datei-no-rend` only
//! on `<hi>` nodes that DO NOT have `@rend`).
//!
//! Substring asserts only — exact byte equality is reserved for the
//! conflict-free golden in `css_writer_no_conflict_unchanged.rs`.

use datei_core::core::{Behaviour, ElementSpec, Model, OutputRendition, ProcessingModel, SpecMode};
use datei_core::odd::classify_models;
use datei_core::processing::css_writer::generate_css;

#[test]
fn bare_model_after_attr_predicate_emits_marker_class_guard_and_comment() {
    // Two predicate-restricted models + an unconditional fallback.
    // The fallback's selector must carry the `.datei-no-rend` marker
    // and a pinned `bare-rule conflict` comment must precede the
    // model's emission.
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
                    predicate: Some("@rend='smaller'".to_string()),
                    output_renditions: vec![OutputRendition { css: "font-size: 80%;".to_string(), scope: None }],
                    ..Default::default()
                },
                Model {
                    behaviour: Behaviour::Inline,
                    predicate: None,
                    output_renditions: vec![OutputRendition { css: "color: green;".to_string(), scope: None }],
                    ..Default::default()
                },
            ],
        },
    );

    let cm = classify_models(&model);
    let css = generate_css(&model, &cm);

    // Pinned comment header for the conflicted model (#2 — the bare
    // fallback). The plan's substring contract is the prefix up to
    // and including the conflict kind.
    assert!(
        css.contains("/* hi model #2: bare-rule conflict —"),
        "expected pinned bare-rule comment header, got:\n{css}"
    );

    // Marker-class selector on the bare fallback. Load stamps
    // `.datei-no-rend` on `<hi>` nodes without `@rend`; together with
    // the `tei-hi.datei-no-rend { color: green; }` rule this restricts
    // the fallback to nodes that do not carry `@rend`.
    assert!(
        css.contains("tei-hi.datei-no-rend"),
        "expected tei-hi.datei-no-rend selector, got:\n{css}"
    );
    assert!(
        css.contains("color: green;"),
        "expected fallback declaration to be present, got:\n{css}"
    );

    // The earlier predicate-restricted models should still emit
    // their plain attribute-qualified selectors (no `:not` chain,
    // no marker — they have priority).
    assert!(
        css.contains(r#"tei-hi[data-rend="bold"]"#),
        "expected unguarded selector for the first model, got:\n{css}"
    );
    assert!(
        css.contains(r#"tei-hi[data-rend="smaller"]"#),
        "expected unguarded selector for the second model, got:\n{css}"
    );
}
