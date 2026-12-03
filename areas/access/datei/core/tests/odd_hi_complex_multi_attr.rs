//! Golden test: complex `<hi>` elementSpec with multiple attributes,
//! exercising the full priority-preserving translation:
//!
//! - Same-attribute different-values → mutually exclusive → plain rules (no guards)
//! - Cross-attribute predicate pairs → no guard (per PRD worked example
//!   `2026-06-30-odd-css-priority-translation-PRD.md` lines 466-467)
//! - `not(@attr)` with same body as bare fallback whose markers include `attr` → suppressed
//!   (redundant with chained-marker rule)
//! - Bare model with predicate-bearing peers → MarkerClasses guard collecting every referenced
//!   attribute
//!
//! See also:
//! - `docs/specs/2026-06-30-minimal-css-dedup-plan.md` §"Problem B"
//! - `tests/odd_merge_dedup_minimal_hi.rs` for the simpler 8-model case
//!
//! The ODD input mirrors the shape a real project might ship: 4
//! `@rend` values, 2 `@type` values, `@rendition` presence/absence,
//! one `@n` existence check, and an unconditional fallback.

use datei_core::odd::{classify_models, parse_odd};
use datei_core::processing::css_writer::generate_css;

fn complex_hi_odd() -> &'static str {
    r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
        <schemaSpec ident="t">
            <elementSpec ident="hi" mode="change">
                <!-- 4 mutually-exclusive @rend values -->
                <model predicate="@rend='bold'" behaviour="inline">
                    <outputRendition>font-weight: bold;</outputRendition>
                </model>
                <model predicate="@rend='italic'" behaviour="inline">
                    <outputRendition>font-style: italic;</outputRendition>
                </model>
                <model predicate="@rend='underline'" behaviour="inline">
                    <outputRendition>text-decoration: underline;</outputRendition>
                </model>
                <model predicate="@rend='smallcaps'" behaviour="inline">
                    <outputRendition>font-variant: small-caps;</outputRendition>
                </model>

                <!-- 2 mutually-exclusive @type values -->
                <model predicate="@type='foreign'" behaviour="inline">
                    <outputRendition>font-family: serif; color: #555;</outputRendition>
                </model>
                <model predicate="@type='technical'" behaviour="inline">
                    <outputRendition>font-family: monospace;</outputRendition>
                </model>

                <!-- @rendition presence -->
                <model predicate="@rendition" behaviour="inline">
                    <outputRendition>font-style: italic;</outputRendition>
                </model>

                <!-- not(@rendition) — same body as bare fallback; must collapse -->
                <model predicate="not(@rendition)" behaviour="inline">
                    <outputRendition>letter-spacing: .02rem;</outputRendition>
                </model>

                <!-- @n existence -->
                <model predicate="@n" behaviour="inline">
                    <outputRendition>quotes: '«' '»';</outputRendition>
                </model>

                <!-- unconditional fallback -->
                <model behaviour="inline">
                    <outputRendition>letter-spacing: .02rem;</outputRendition>
                </model>
            </elementSpec>
        </schemaSpec>
    </TEI>"##
}

/// Full end-to-end: 10 models in, 9 rules out (one collapsed).
///
/// Locks in the exact rule set — additions or omissions trip this test.
#[test]
fn complex_hi_emits_expected_rule_set() {
    let parsed = parse_odd(complex_hi_odd()).expect("parse complex hi ODD");
    let cm = classify_models(&parsed);
    let css = generate_css(&parsed, &cm);

    // --- 6 plain predicate rules on same-attr different-values ---
    let expected_plain = [
        (r#"tei-hi[data-rend="bold"]"#, "font-weight: bold;"),
        (r#"tei-hi[data-rend="italic"]"#, "font-style: italic;"),
        (r#"tei-hi[data-rend="underline"]"#, "text-decoration: underline;"),
        (r#"tei-hi[data-rend="smallcaps"]"#, "font-variant: small-caps;"),
        (r#"tei-hi[data-type="foreign"]"#, "font-family: serif; color: #555;"),
        (r#"tei-hi[data-type="technical"]"#, "font-family: monospace;"),
    ];
    for (sel, body) in &expected_plain {
        let needle = format!("{sel} {{\n  {body}\n}}");
        assert!(
            css.contains(&needle),
            "missing plain rule `{sel}` with body `{body}`; got:\n{css}"
        );
    }

    // --- @rendition present: plain (no guard) ---
    assert!(
        css.contains("tei-hi[data-rendition] {\n  font-style: italic;\n}"),
        "missing plain rule for @rendition; got:\n{css}"
    );

    // --- @n exists: plain (no guard) ---
    assert!(
        css.contains("tei-hi[data-n] {\n  quotes: '«' '»';\n}"),
        "missing plain rule for @n; got:\n{css}"
    );

    // --- not(@rendition) SUPPRESSED (body matches bare fallback,
    // bare's markers include `rendition`) ---
    assert!(
        !css.contains("tei-hi:not([data-rendition])"),
        "expected `not(@rendition)` rule suppressed (redundant with chained-marker fallback); got:\n{css}"
    );

    // --- Bare fallback: MarkerClasses for every referenced attr ---
    // Order of marker classes is alphabetical (per conflict analyser
    // invariant, plan §3): n, rend, rendition, type
    assert!(
        css.contains(
            "tei-hi.datei-no-n.datei-no-rend.datei-no-rendition.datei-no-type {\n  letter-spacing: .02rem;\n}"
        ),
        "missing chained-marker bare-fallback rule; got:\n{css}"
    );

    // --- No plain unguarded `tei-hi { ... }` rule ---
    for line in css.lines() {
        assert_ne!(
            line.trim(),
            "tei-hi {",
            "unguarded bare tei-hi rule emitted — would leak via CSS cascade:\n{css}"
        );
    }

    // --- Total `tei-hi` rule count is exactly 9 ---
    let rule_count = css
        .lines()
        .filter(|l| l.contains("tei-hi") && l.trim_end().ends_with('{'))
        .count();
    assert_eq!(
        rule_count, 9,
        "expected exactly 9 tei-hi rules (10 models with 1 suppressed); got {rule_count}:\n{css}"
    );

    // --- No selector should carry more than one `:not(` clause ---
    for line in css.lines() {
        if !line.contains("tei-hi") {
            continue;
        }
        let not_count = line.matches(":not(").count();
        assert!(
            not_count <= 1,
            "selector has {not_count} `:not(` clauses (bloated chain regression): {line}"
        );
    }
}

/// Attribute-referenced set: the analyser must have collected all
/// four attributes that appear in predicates.
#[test]
fn complex_hi_analyser_collects_all_referenced_attrs() {
    let parsed = parse_odd(complex_hi_odd()).expect("parse");
    let cm = classify_models(&parsed);

    let attrs = cm.attrs_referenced.get("hi").expect("hi in attrs_referenced");

    for expected in ["rend", "type", "rendition", "n"] {
        assert!(
            attrs.contains(expected),
            "expected `{expected}` in attrs_referenced for hi; got {:?}",
            attrs
        );
    }
}
