//! Phase 2 of the ODD-to-CSS priority-preserving translation plan
//! (`docs/specs/2026-06-30-feat-odd-to-css-priority-preserving-translation-plan.md`).
//!
//! Verifies that:
//!
//! 1. `classify_models` emits a `tracing::warn!` when it encounters a predicate shape it cannot
//!    analyse (boolean composites, functions, unsupported axes, etc.).
//! 2. `generate_css` surfaces the `Unanalysable` guard as a pinned `complex predicate (WARN)`
//!    comment in the emitted CSS.
//! 3. The base selector is left untouched (no `:not`, no marker class) — the writer cannot do
//!    better without understanding the predicate.
//!
//! Tracing capture uses the `tracing-test` crate's `#[traced_test]`
//! attribute (chosen in plan B8 over a hand-rolled `MakeWriter`).

use datei_core::core::{Behaviour, ElementSpec, Model, OutputRendition, ProcessingModel, SpecMode};
use datei_core::odd::classify_models;
use datei_core::processing::css_writer::generate_css;
use tracing_test::traced_test;

#[traced_test]
#[test]
fn unanalysable_predicate_emits_warn_comment_and_tracing_warn() {
    // Boolean-composite predicate — `parse_predicate` does not match
    // any of `AttrEquals` / `AttrExists` / `NotAttr` and falls through
    // to `Unanalysable`.
    let mut model = ProcessingModel::new("test".to_string());
    model.element_specs.insert(
        "hi".to_string(),
        ElementSpec {
            ident: "hi".to_string(),
            mode: SpecMode::Change,
            models: vec![Model {
                behaviour: Behaviour::Inline,
                predicate: Some("@rend='bold' and @type='emph'".to_string()),
                output_renditions: vec![OutputRendition { css: "font-weight: bold;".to_string(), scope: None }],
                ..Default::default()
            }],
        },
    );

    let cm = classify_models(&model);
    let css = generate_css(&model, &cm);

    // (1) The analyser logged a tracing::warn at classification time.
    // The exact message format is defined in src/odd/conflict.rs:169.
    // `tracing-test`'s `logs_contain` searches the captured log lines
    // (prefixed by test name). Use a distinctive substring from the
    // log's message body — `ODD model has unanalysable predicate` —
    // which `tracing-subscriber::fmt`'s default formatter emits
    // verbatim.
    assert!(
        logs_contain("ODD model has unanalysable predicate"),
        "expected tracing::warn! about unanalysable predicate, captured logs did not contain it"
    );

    // (2) Pinned `complex predicate (WARN)` comment header.
    assert!(
        css.contains("/* hi model #0: complex predicate (WARN) —"),
        "expected pinned WARN comment header, got:\n{css}"
    );

    // (3) The base selector is left untouched. For an unanalysable
    // predicate the writer falls back to the bare `tei-hi` selector
    // (no attribute qualifier because `element_predicate_to_selector`
    // also rejects the shape).
    assert!(
        css.contains("tei-hi {"),
        "expected plain unguarded tei-hi selector, got:\n{css}"
    );

    // (3b) Definitely no `:not(` and no marker class — `Unanalysable`
    // must NEVER produce guard subtraction (the analyser cannot reason
    // about what the unanalysable predicate matches).
    assert!(!css.contains(":not("), "Unanalysable must not emit :not() guards, got:\n{css}");
    assert!(
        !css.contains(".datei-no-"),
        "Unanalysable must not emit marker-class guards, got:\n{css}"
    );
}
