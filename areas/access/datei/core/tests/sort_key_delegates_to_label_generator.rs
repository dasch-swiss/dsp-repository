//! REQ-6.3 gate for PRD 03 (sort preset flexibility).
//!
//! The sort-key evaluator must delegate to the label-generator's
//! part evaluator via `SortKey::as_label_part` +
//! `eval_label_part_piece`. If someone re-introduces a bespoke
//! sort-key evaluator (e.g. by reading `ctx.in_scope` directly or
//! by calling a `pick_occurrence` helper that lives outside
//! `label_generator.rs`), the two evaluators drift apart and the
//! "sort by element_text" story silently breaks.
//!
//! The gate is a source-level grep: `src/processing/sort_key.rs`
//! must not contain any of the substrings the pre-delegation
//! implementation used (`ctx.in_scope.get`, `ctx.in_scope_text`,
//! `pick_occurrence`). It must contain `eval_label_part_piece` +
//! `as_label_part` — the two symbols that constitute the
//! delegation.

use datei_core_testing::engine_source;

const SORT_KEY_PATH: &str = "src/processing/sort_key.rs";

#[test]
fn sort_key_source_does_not_evaluate_targets_directly() {
    let src = engine_source::read(SORT_KEY_PATH);

    // Strip comments/doc-comments before grepping so this gate doesn't
    // fire on prose that references the forbidden symbols. Lines whose
    // first non-whitespace glyph is `//` are skipped.
    let code: String = src
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");

    for forbidden in ["ctx.in_scope.get", "ctx.in_scope_text", "pick_occurrence"] {
        assert!(
            !code.contains(forbidden),
            "sort_key.rs contains forbidden substring `{}` — the sort \
             evaluator must delegate to label_generator via \
             `SortKey::as_label_part` + `eval_label_part_piece`, not \
             reach into the eval context directly",
            forbidden
        );
    }

    assert!(
        code.contains("eval_label_part_piece"),
        "sort_key.rs must call `eval_label_part_piece` (delegation to \
         label_generator)"
    );
    assert!(
        code.contains("as_label_part"),
        "sort_key.rs must call `SortKey::as_label_part` (projection to \
         a LabelPart before delegating)"
    );
}
