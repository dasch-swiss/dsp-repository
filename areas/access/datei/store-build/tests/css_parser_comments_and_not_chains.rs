//! Regression: the CSS parser must skip `/* ... */` blocks in selector
//! position, and the selector → element-name mapper must strip ALL
//! chained `:not()` pseudo-classes (not just the first).
//!
//! Both bugs were dropping analyser-emitted rules silently:
//!
//! - The analyser writes explanatory comments above marker-class and `:not()`-chain rules (`/* hi
//!   model #9: bare-rule conflict ... */`). Without comment-skipping, those comments got glued onto
//!   the next selector and `selector_to_element_name` returned `None`.
//! - The analyser also emits selectors with many chained `:not()` blocks. Stripping only the first
//!   left garbage like `"hi:not("` which doesn't map to any element bucket.
//!
//! Together these caused 11 of 17 `tei-hi` rules to vanish from the
//! per-element rule listing — in particular the `not(@rendition)` predicate
//! variant (`tei-hi.datei-no-rend.datei-no-rendition`) and the bare
//! `tei-hi { font-style: italic; }` rule.

use datei_store_build::processing::css_parser::{parse_css_to_ordered_rules, selector_to_element_name};

#[test]
fn parser_skips_block_comments_in_selector_position() {
    // The comment is in selector position. Without comment-skipping
    // the parser would emit one rule with selector
    // "/* explanation */\ntei-hi" which doesn't start with "tei-".
    let css = "\
/* hi model #9: bare-rule conflict */
tei-hi.datei-no-rend.datei-no-rendition {
  font-style: italic;
}
";
    let rules = parse_css_to_ordered_rules(css);
    assert_eq!(rules.len(), 1, "exactly one rule expected; got: {rules:#?}");
    assert_eq!(rules[0].0, "tei-hi.datei-no-rend.datei-no-rendition");
    assert_eq!(rules[0].1, "font-style: italic;");
}

#[test]
fn parser_skips_multiple_comments_between_rules() {
    let css = "\
/* preamble note */
tei-hi { font-style: italic; }
/* between-rule comment */
tei-hi[data-rend=\"bold\"] { font-weight: bold; }
";
    let rules = parse_css_to_ordered_rules(css);
    assert_eq!(rules.len(), 2);
    assert_eq!(rules[0].0, "tei-hi");
    assert_eq!(rules[1].0, "tei-hi[data-rend=\"bold\"]");
}

#[test]
fn parser_preserves_comments_inside_rule_body() {
    // Comments in body are part of declarations and round-trip
    // verbatim so the user can keep them.
    let css = "\
tei-hi {
  /* user note */
  font-style: italic;
}
";
    let rules = parse_css_to_ordered_rules(css);
    assert_eq!(rules.len(), 1);
    assert!(rules[0].1.contains("user note"));
}

#[test]
fn selector_to_element_strips_all_chained_not_pseudo_classes() {
    // The crucial regression test: a `not(@rendition)` predicate row
    // emitted by the analyser as a long :not() chain must still map
    // to bucket "hi", not the broken "hi:not(" garbage we saw before.
    let sel = "tei-hi:not([data-rendition]):not([data-rend=\"bold\"]):not([data-rendition])";
    assert_eq!(selector_to_element_name(sel).as_deref(), Some("hi"));
}

#[test]
fn selector_to_element_handles_chained_not_with_pseudo_element() {
    let sel = "tei-hi:not([data-rendition]):not([data-rend=\"bold\"])::after";
    assert_eq!(
        selector_to_element_name(sel).as_deref(),
        Some("hi::after"),
        "chained :not()s must strip cleanly even with pseudo-element"
    );
}

#[test]
fn end_to_end_all_seventeen_tei_hi_rules_bucket_to_hi() {
    // Mirror of the analyser's actual output shape: 17 tei-hi rules,
    // each preceded by an explanatory comment. Without both fixes,
    // only the comment-free rules survived.
    let css = "\
tei-hi { font-style: italic; }
tei-hi[data-rend=\"superscript\"] { font-size: 80%; }
tei-hi[data-rend=\"smaller\"] { font-size: 80%; }
tei-hi[data-rend=\"letter-spaced\"] { letter-spacing: .25rem; }
tei-hi[data-rend=\"underline\"] { text-decoration: underline; }
tei-hi[data-rend=\"bold\"] { font-weight: bold; }
tei-hi[data-rend=\"antiqua\"] { font-family: sans-serif; }
/* hi model #7 */
tei-hi[data-rendition]:not([data-rend=\"antiqua\"]):not([data-rend=\"bold\"]) { font-style: italic; }
/* hi model #8 */
tei-hi:not([data-rendition]):not([data-rend=\"bold\"]):not([data-rendition]) { font-style: italic; }
/* hi model #9 */
tei-hi.datei-no-rend.datei-no-rendition { font-style: italic; }
/* hi model #10 */
tei-hi[data-rend=\"superscript\"]:not([data-rendition]) { font-size: 80%; }
/* hi model #11 */
tei-hi[data-rend=\"smaller\"]:not([data-rendition]) { font-size: 80%; }
/* hi model #12 */
tei-hi[data-rend=\"letter-spaced\"]:not([data-rendition]) { letter-spacing: .25rem; }
/* hi model #13 */
tei-hi[data-rend=\"underline\"]:not([data-rendition]) { text-decoration: underline; }
/* hi model #14 */
tei-hi[data-rend=\"bold\"]:not([data-rendition]) { font-weight: bold; }
/* hi model #15 */
tei-hi[data-rend=\"antiqua\"]:not([data-rendition]) { font-family: sans-serif; }
/* hi model #16 */
tei-hi[data-rendition]:not([data-rend=\"antiqua\"]):not([data-rend=\"bold\"]):not([data-rendition]) { font-style: italic; }
";

    let rules = parse_css_to_ordered_rules(css);
    assert_eq!(rules.len(), 17, "all 17 rules must be parsed");

    let mapped: Vec<_> = rules
        .iter()
        .filter_map(|(sel, _)| selector_to_element_name(sel))
        // The seeder's own derivation, not a copy of it — a hand-copied
        // version would silently drift from the code it claims to mirror.
        .map(|name| datei_store_build::ir::edited_css_seed::bucket_for_element_name(&name))
        .collect();

    assert_eq!(mapped.len(), 17, "all rules must map to a bucket");
    assert!(
        mapped.iter().all(|b| b == "hi"),
        "every rule must land in bucket 'hi'; got: {mapped:?}"
    );
}
