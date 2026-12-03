//! Regression: `merge_models` must de-duplicate structurally-equal
//! models across multiple ODD files that declare the same elementSpec
//! with `mode="change"`.
//!
//! Real-world trigger: the `keller_sinngedicht_only` fixture has three
//! ODD files — `teipublisher.odd`, `ehkka.odd`, `ehkka_zb.odd` — each
//! declaring `<elementSpec ident="hi" mode="change">`. The latter two
//! contain byte-identical model lists. Without dedup the conflict
//! analyser saw them as distinct competing rules and emitted bloated
//! `:not()` chains plus duplicate `tei-hi[data-rend="..."]` rules
//! guarded by `:not([data-rendition])`. Output was 17–18 hi rules; the
//! PRD's worked example calls for ~8.
//!
//! See:
//! - `docs/specs/2026-06-30-odd-css-priority-translation-PRD.md` (worked example, lines 451–490)
//! - `docs/specs/2026-06-30-minimal-css-dedup-plan.md`
//!
//! All tests use raw ODD XML so the parser → merge → analyser →
//! writer chain is exercised together.

use datei_core::odd::{classify_models, merge_models, parse_odd};
use datei_core::processing::css_writer::generate_css;

/// Single ODD with the canonical 8-model `<hi>` spec — the shape
/// found in `ehkka.odd` and `ehkka_zb.odd`.
fn odd_ehkka_hi() -> &'static str {
    r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
        <schemaSpec ident="t">
            <elementSpec ident="hi" mode="change">
                <model predicate="@rend='superscript'" behaviour="inline">
                    <outputRendition>font-size: 80%; vertical-align: super;</outputRendition>
                </model>
                <model predicate="@rend='smaller'" behaviour="inline">
                    <outputRendition>font-size: 80%;</outputRendition>
                </model>
                <model predicate="@rend='letter-spaced'" behaviour="inline">
                    <outputRendition>letter-spacing: .25rem; margin-left: .2rem; margin-right: -.2rem;</outputRendition>
                </model>
                <model predicate="@rend='underline'" behaviour="inline">
                    <outputRendition>text-decoration: underline;</outputRendition>
                </model>
                <model predicate="@rend='bold'" behaviour="inline">
                    <outputRendition>font-weight: bold;</outputRendition>
                </model>
                <model predicate="@rend='antiqua'" behaviour="inline">
                    <outputRendition>font-family: sans-serif; font-size: smaller;</outputRendition>
                </model>
                <model predicate="@rendition" behaviour="inline">
                    <outputRendition>font-style: italic;</outputRendition>
                </model>
                <model predicate="not(@rendition)" behaviour="inline">
                    <outputRendition>font-style: italic;</outputRendition>
                </model>
            </elementSpec>
        </schemaSpec>
    </TEI>"##
}

/// teipublisher.odd ships a single bare `<hi>` model.
fn odd_teipublisher_hi() -> &'static str {
    r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
        <schemaSpec ident="t">
            <elementSpec ident="hi" mode="change">
                <model behaviour="inline">
                    <outputRendition>font-style: italic;</outputRendition>
                </model>
            </elementSpec>
        </schemaSpec>
    </TEI>"##
}

/// Plain duplication regression: merging two byte-identical ODDs for
/// `<hi>` must yield exactly the original model count, not double.
#[test]
fn merge_identical_change_specs_dedupes_to_original_count() {
    let a = parse_odd(odd_ehkka_hi()).expect("parse a");
    let b = parse_odd(odd_ehkka_hi()).expect("parse b");

    let merged = merge_models(vec![a, b]);
    let hi = merged.element_specs.get("hi").expect("hi present after merge");

    assert_eq!(
        hi.models.len(),
        8,
        "two byte-identical ODDs must merge to one model list of length 8; got {}: {:#?}",
        hi.models.len(),
        hi.models.iter().map(|m| &m.predicate).collect::<Vec<_>>()
    );
}

/// Three-ODD fixture mirroring the real `keller_sinngedicht_only`
/// project: teipublisher bare + ehkka 8-model + ehkka_zb identical
/// 8-model.
///
/// Expected: 9 unique models (1 bare from teipublisher + 8 from
/// ehkka/ehkka_zb dedup'd).
#[test]
fn three_odd_merge_yields_nine_unique_hi_models() {
    let tp = parse_odd(odd_teipublisher_hi()).expect("parse teipublisher");
    let ehkka = parse_odd(odd_ehkka_hi()).expect("parse ehkka");
    let zb = parse_odd(odd_ehkka_hi()).expect("parse ehkka_zb"); // byte-identical to ehkka

    let merged = merge_models(vec![tp, ehkka, zb]);
    let hi = merged.element_specs.get("hi").expect("hi present after merge");

    assert_eq!(
        hi.models.len(),
        9,
        "expected 9 unique models (1 bare + 8 predicate-bearing); got {}: {:#?}",
        hi.models.len(),
        hi.models.iter().map(|m| &m.predicate).collect::<Vec<_>>()
    );

    // Verify the unique predicate set: 1 None + 8 distinct predicates.
    let predicates: Vec<Option<&str>> = hi.models.iter().map(|m| m.predicate.as_deref()).collect();
    let none_count = predicates.iter().filter(|p| p.is_none()).count();
    assert_eq!(none_count, 1, "exactly one bare model expected");
    assert!(predicates.contains(&Some("@rend='superscript'")));
    assert!(predicates.contains(&Some("@rend='smaller'")));
    assert!(predicates.contains(&Some("@rend='letter-spaced'")));
    assert!(predicates.contains(&Some("@rend='underline'")));
    assert!(predicates.contains(&Some("@rend='bold'")));
    assert!(predicates.contains(&Some("@rend='antiqua'")));
    assert!(predicates.contains(&Some("@rendition")));
    assert!(predicates.contains(&Some("not(@rendition)")));
}

/// End-to-end: the merged 9-model `<hi>` spec, fed through the
/// conflict analyser and CSS writer, must produce the **minimal** CSS
/// set per the PRD worked example (lines 451-490 of
/// `docs/specs/2026-06-30-odd-css-priority-translation-PRD.md`).
///
/// Specifically: no bloated `:not()` chains (more than one `:not()`
/// per selector is a regression flag), no duplicate `[data-rend="X"]`
/// rules with added guards, and the bare fallback is replaced by a
/// marker-class rule.
#[test]
fn three_odd_merge_emits_minimal_css_no_bloated_not_chains() {
    let tp = parse_odd(odd_teipublisher_hi()).expect("parse teipublisher");
    let ehkka = parse_odd(odd_ehkka_hi()).expect("parse ehkka");
    let zb = parse_odd(odd_ehkka_hi()).expect("parse ehkka_zb");

    let merged = merge_models(vec![tp, ehkka, zb]);
    let cm = classify_models(&merged);
    let css = generate_css(&merged, &cm);

    // Count tei-hi rule openings (`{` at end of selector line).
    // A rule line ends with `{` so this counts emitted rules.
    let rule_count = css
        .lines()
        .filter(|l| l.contains("tei-hi") && l.trim_end().ends_with('{'))
        .count();

    // The PRD's worked example calls for at most 9 rules (8 from the
    // 8-model `<hi>` spec + 1 marker-class fallback for the bare
    // teipublisher model). We allow up to 9 to give the analyser
    // headroom for edge cases but no more.
    assert!(
        rule_count <= 9,
        "expected ≤9 tei-hi rules; got {rule_count}. The 17-variant regression has returned:\n{css}"
    );

    // Bloated `:not()` chain check: no selector should contain more
    // than ONE `:not(...)` clause. This rules out outputs like
    // `tei-hi[data-rendition]:not([data-rend="antiqua"]):not(...)`
    // that we saw before the dedup fix.
    for line in css.lines() {
        if !line.contains("tei-hi") {
            continue;
        }
        let not_count = line.matches(":not(").count();
        assert!(
            not_count <= 1,
            "selector contains {not_count} `:not(` clauses (bloated `:not()` chain regression): {line}"
        );
    }

    // Six plain `tei-hi[data-rend="X"]` rules must be present without
    // any added guards (the six @rend models are mutually exclusive
    // on the same attribute with different values, so the analyser
    // emits them unguarded).
    for value in [
        "superscript",
        "smaller",
        "letter-spaced",
        "underline",
        "bold",
        "antiqua",
    ] {
        let needle = format!("tei-hi[data-rend=\"{value}\"] ");
        assert!(
            css.contains(&needle) || css.contains(&format!("tei-hi[data-rend=\"{value}\"]\n")),
            "plain rule for @rend='{value}' missing or guarded; got:\n{css}"
        );
    }
}

/// Bare-rule conflict detection must NOT depend on source order.
///
/// The CSS cascade does not respect ODD source order: a bare
/// `tei-hi { font-style: italic; }` rule leaks onto every other
/// `tei-hi[data-rend="..."]` rule regardless of whether the bare
/// model appears before or after the predicate-bearing models in
/// the ODD source.
///
/// Regression: in the real-world `keller_sinngedicht_only` upload
/// the ehkka ODD was merged BEFORE teipublisher, so the bare model
/// ended up at index 0 — and the analyser (which only looked at
/// earlier models) emitted no guard, producing a plain
/// `tei-hi { font-style: italic; }` rule that bled onto every
/// `<hi rend="bold">`, `<hi rend="antiqua">`, etc.
///
/// Fix: when the current model is bare (predicate=None), the
/// analyser must look at ALL OTHER models in the spec, not just
/// earlier ones. Marker classes are required whenever any other
/// model in the spec restricts on an attribute.
#[test]
fn bare_model_before_predicate_bearing_still_requires_markers() {
    // ehkka 8-model ODD parsed FIRST, then teipublisher bare ODD.
    // After merge, the bare model lands at index 0.
    let ehkka = parse_odd(odd_ehkka_hi()).expect("parse ehkka");
    let tp = parse_odd(odd_teipublisher_hi()).expect("parse teipublisher");

    let merged = merge_models(vec![ehkka, tp]);
    let hi = merged.element_specs.get("hi").expect("hi present after merge");

    // The bare model should be at index 0 in this ordering.
    assert!(
        hi.models[0].predicate.is_none(),
        "expected bare model at index 0 in this merge order; got {:?}",
        hi.models[0].predicate
    );

    let cm = classify_models(&merged);
    let css = datei_core::processing::css_writer::generate_css(&merged, &cm);

    // The bare rule must NOT appear unguarded. The exact line
    // `tei-hi {` (selector with no attribute / class / pseudo) is
    // the regression flag.
    for line in css.lines() {
        let trimmed = line.trim();
        assert!(
            trimmed != "tei-hi {",
            "unguarded bare tei-hi rule emitted — bare rule will leak onto every tei-hi[data-rend=\"X\"] via CSS cascade:\n{css}"
        );
    }

    // The bare rule must appear with both marker classes.
    assert!(
        css.contains("tei-hi.datei-no-rend.datei-no-rendition")
            || css.contains("tei-hi.datei-no-rendition.datei-no-rend"),
        "expected bare rule guarded with marker classes (.datei-no-rend + .datei-no-rendition); got:\n{css}"
    );
}

/// `not(@rendition)` collapses into the bare-fallback chained-marker
/// rule when the rendition body equals the bare-fallback body.
///
/// Background: under the marker-class scheme the chained-marker
/// selector `tei-hi.datei-no-rend.datei-no-rendition` matches exactly the
/// nodes that have neither `@rend` nor `@rendition`. The HTML emitter
/// adds `.datei-no-rendition` precisely when the source has no
/// `@rendition` attribute — so `:not([data-rendition])` and
/// `.datei-no-rendition` describe the same node set.
///
/// Combined with the leak-prevention requirement that
/// `:not([data-rendition])` must also be gated by `.datei-no-rend` (so
/// it doesn't bleed onto `<hi rend="bold">`), the `not(@rendition)`
/// rule becomes:
///   `tei-hi:not([data-rendition]).datei-no-rend { ... }`
/// which selects the same nodes as the bare-fallback rule:
///   `tei-hi.datei-no-rend.datei-no-rendition { ... }`
///
/// When the two rules also share the same declaration body, the
/// `not(@rendition)` rule is redundant and must be suppressed.
///
/// Expected CSS for the merged 3-ODD `<hi>` elementSpec (the
/// `keller_sinngedicht_only` fixture):
///
/// ```css
/// tei-hi[data-rend="superscript"]   { font-size: 80%; vertical-align: super; }
/// tei-hi[data-rend="smaller"]       { font-size: 80%; }
/// tei-hi[data-rend="letter-spaced"] { letter-spacing: .25rem; ... }
/// tei-hi[data-rend="underline"]     { text-decoration: underline; }
/// tei-hi[data-rend="bold"]          { font-weight: bold; }
/// tei-hi[data-rend="antiqua"]       { font-family: sans-serif; ... }
/// tei-hi[data-rendition]            { font-style: italic; }
/// tei-hi.datei-no-rend.datei-no-rendition { font-style: italic; }
/// ```
///
/// 8 rules — no `tei-hi:not([data-rendition])` rule, no bare
/// `tei-hi { font-style: italic; }` rule.
#[test]
fn not_rendition_collapses_into_bare_fallback_when_bodies_equal() {
    let tp = parse_odd(odd_teipublisher_hi()).expect("parse teipublisher");
    let ehkka = parse_odd(odd_ehkka_hi()).expect("parse ehkka");
    let zb = parse_odd(odd_ehkka_hi()).expect("parse ehkka_zb");

    let merged = merge_models(vec![tp, ehkka, zb]);
    let cm = classify_models(&merged);
    let css = generate_css(&merged, &cm);

    // No `tei-hi:not([data-rendition])` rule must be emitted —
    // it would be redundant with the chained-marker fallback.
    assert!(
        !css.contains("tei-hi:not([data-rendition])"),
        "expected `not(@rendition)` rule collapsed into bare-fallback chained-marker rule; got:\n{css}"
    );

    // No plain unguarded `tei-hi { ... }` rule.
    for line in css.lines() {
        assert_ne!(
            line.trim(),
            "tei-hi {",
            "unguarded bare tei-hi rule emitted — would leak via CSS cascade:\n{css}"
        );
    }

    // The bare-fallback chained-marker rule MUST be present.
    assert!(
        css.contains("tei-hi.datei-no-rend.datei-no-rendition")
            || css.contains("tei-hi.datei-no-rendition.datei-no-rend"),
        "expected bare-fallback `tei-hi.datei-no-rend.datei-no-rendition` rule; got:\n{css}"
    );

    // The 6 plain `@rend='X'` rules must remain plain (no guards).
    for value in [
        "superscript",
        "smaller",
        "letter-spaced",
        "underline",
        "bold",
        "antiqua",
    ] {
        let needle = format!("tei-hi[data-rend=\"{value}\"]");
        assert!(css.contains(&needle), "plain rule for @rend='{value}' missing; got:\n{css}");
    }

    // The `@rendition` rule must remain (covers nodes WITH @rendition).
    assert!(
        css.contains("tei-hi[data-rendition]"),
        "expected `tei-hi[data-rendition]` rule for nodes with @rendition; got:\n{css}"
    );

    // Total tei-hi rule count is exactly 8.
    let rule_count = css
        .lines()
        .filter(|l| l.contains("tei-hi") && l.trim_end().ends_with('{'))
        .count();
    assert_eq!(
        rule_count, 8,
        "expected exactly 8 tei-hi rules after collapse; got {rule_count}:\n{css}"
    );
}
