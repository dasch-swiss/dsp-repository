//! Unit tests for the DOM-equivalence comparator.
//!
//! Each test pins down one normalization rule or carve-out:
//!
//! 1. identical input matches
//! 2. reordered attrs match
//! 3. class token-set match
//! 4. data-behaviour token-set match
//! 5. text-content mismatch FAILS
//! 6. element-name mismatch FAILS
//! 7. whitespace divergence inside `xml:space="preserve"` FAILS
//! 8. whitespace divergence adjacent to `<lb/>` FAILS
//! 9. duplicate `id` is surfaced as a diff (not normalized away)
//! 10. NBSP in attribute value is detected
//! 11. self-closing vs paired-empty equivalent
//! 12. inter-tag whitespace (outside preserve / milestones) collapses

use support::dom_compare::compare;

use crate::support;

// ---- 1. identical input matches -----------------------------------------

#[test]
fn identical_input_matches() {
    let html = "<html><body><tei-head>Hello</tei-head></body></html>";
    compare(html, html).expect("identical input must match");
}

// ---- 2. reordered attrs match -------------------------------------------

#[test]
fn reordered_attrs_match() {
    let a = r#"<html><body><tei-date data-when="1834" data-cert="high">x</tei-date></body></html>"#;
    let b = r#"<html><body><tei-date data-cert="high" data-when="1834">x</tei-date></body></html>"#;
    compare(a, b).expect("attribute order must be irrelevant");
}

// ---- 3. class token-set match -------------------------------------------

#[test]
fn class_token_set_match() {
    let a = r#"<html><body><tei-p class="one two three">x</tei-p></body></html>"#;
    let b = r#"<html><body><tei-p class="three one two">x</tei-p></body></html>"#;
    compare(a, b).expect("class tokens must compare as a set");
}

// ---- 4. data-behaviour token-set match ----------------------------------

#[test]
fn data_behaviour_token_set_match() {
    let a = r#"<html><body><tei-head data-behaviour="heading inline">x</tei-head></body></html>"#;
    let b = r#"<html><body><tei-head data-behaviour="inline heading">x</tei-head></body></html>"#;
    compare(a, b).expect("data-behaviour tokens must compare as a set");
}

// ---- 5. text-content mismatch FAILS -------------------------------------

#[test]
fn text_content_mismatch_fails() {
    let a = "<html><body><tei-head>Hello</tei-head></body></html>";
    let b = "<html><body><tei-head>Helo</tei-head></body></html>";
    let diff = compare(a, b).expect_err("text content divergence must fail");
    assert!(
        diff.path.contains("tei-head"),
        "diff path should point at the diverging element, got: {}",
        diff.path
    );
}

// ---- 6. element-name mismatch FAILS -------------------------------------

#[test]
fn element_name_mismatch_fails() {
    let a = "<html><body><tei-head>x</tei-head></body></html>";
    let b = "<html><body><tei-p>x</tei-p></body></html>";
    let diff = compare(a, b).expect_err("element name divergence must fail");
    assert!(
        diff.expected.contains("tei-head") || diff.actual.contains("tei-p"),
        "diff should mention the diverging tag names, got: {} vs {}",
        diff.expected,
        diff.actual
    );
}

// ---- 7. whitespace inside xml:space="preserve" is significant -----------

#[test]
fn whitespace_in_xml_space_preserve_is_significant() {
    let a = r#"<html><body><tei-pre xml:space="preserve">a  b</tei-pre></body></html>"#;
    let b = r#"<html><body><tei-pre xml:space="preserve">a b</tei-pre></body></html>"#;
    let diff = compare(a, b).expect_err("whitespace divergence inside xml:space=preserve must fail (carve-out)");
    assert!(
        diff.path.contains("tei-pre") || diff.path.contains("text"),
        "diff path should point inside preserve subtree, got: {}",
        diff.path
    );
}

// ---- 8. whitespace adjacent to milestone is significant -----------------

#[test]
fn whitespace_adjacent_to_milestone_is_significant() {
    let a = "<html><body><tei-p>foo <tei-lb/> bar</tei-p></body></html>";
    let b = "<html><body><tei-p>foo<tei-lb/>bar</tei-p></body></html>";
    let diff = compare(a, b).expect_err("whitespace adjacent to <tei-lb/> must be significant (carve-out)");
    assert!(
        diff.path.contains("tei-p") || diff.path.contains("text"),
        "diff path should point near the milestone, got: {}",
        diff.path
    );
}

// ---- 9. duplicate id is surfaced as a diff ------------------------------

#[test]
fn duplicate_id_is_surfaced_as_diff() {
    // Two ids `dup` in `a`, only one in `b`. The comparator must
    // surface this — we do NOT normalize duplicate ids away (explicit
    // carve-out).
    let a = r#"<html><body><tei-p id="dup">x</tei-p><tei-p id="dup">y</tei-p></body></html>"#;
    let b = r#"<html><body><tei-p id="dup">x</tei-p><tei-p id="other">y</tei-p></body></html>"#;
    let diff = compare(a, b).expect_err("duplicate-id divergence must be surfaced");
    assert!(
        diff.path.contains("tei-p"),
        "diff should point at the differing element, got: {}",
        diff.path
    );
}

// ---- 10. NBSP in attribute value is detected ----------------------------

#[test]
fn nbsp_in_attribute_value_is_detected() {
    // `data-onclick="foo\u{00A0}bar"` vs `data-onclick="foo bar"` —
    // the NBSP is not collapsed (attribute values are byte-exact for
    // non-token-set attrs).
    let nbsp = "\u{00A0}";
    let a = format!(
        r#"<html><body><tei-btn data-onclick="foo{}bar">x</tei-btn></body></html>"#,
        nbsp
    );
    let b = r#"<html><body><tei-btn data-onclick="foo bar">x</tei-btn></body></html>"#;
    let diff = compare(&a, b).expect_err("NBSP in attribute value must be detected as divergence");
    assert!(
        diff.expected.contains("data-onclick") || diff.actual.contains("data-onclick"),
        "diff should mention the offending attribute, got: {} vs {}",
        diff.expected,
        diff.actual
    );
}

// ---- 11. self-closing vs paired-empty equivalent ------------------------

#[test]
fn self_closing_vs_paired_empty_equivalent() {
    // html5ever normalizes both spellings on parse, so this test
    // also exercises that the parser carries no spelling-related
    // residue. (TEI elements have no children in either form.)
    let a = "<html><body><tei-lb/></body></html>";
    let b = "<html><body><tei-lb></tei-lb></body></html>";
    compare(a, b).expect("self-closing and paired-empty must compare equal");
}

// ---- 12. inter-tag whitespace (default context) collapses ---------------

#[test]
fn inter_tag_whitespace_outside_preserve_and_milestones_collapses() {
    // Multiple spaces between regular elements, no milestone, no
    // `xml:space=preserve` — should compare equal.
    let a = "<html><body><tei-p>a</tei-p>   <tei-p>b</tei-p></body></html>";
    let b = "<html><body><tei-p>a</tei-p><tei-p>b</tei-p></body></html>";
    compare(a, b).expect("inter-tag whitespace must collapse in default context");
}

// ---- bonus: nested preserve inheritance ---------------------------------

/// `xml:space="preserve"` inherits down the subtree (rule 1).
/// The leaf text-node difference is significant because its ancestor
/// has `xml:space=preserve`.
#[test]
fn xml_space_preserve_inherits_to_descendants() {
    let a = r#"<html><body><tei-pre xml:space="preserve"><tei-line>a  b</tei-line></tei-pre></body></html>"#;
    let b = r#"<html><body><tei-pre xml:space="preserve"><tei-line>a b</tei-line></tei-pre></body></html>"#;
    let diff =
        compare(a, b).expect_err("xml:space=preserve must inherit; descendant text whitespace stays significant");
    assert!(
        diff.path.contains("tei-line") || diff.path.contains("text"),
        "diff should be in the tei-line subtree, got: {}",
        diff.path
    );
}

// ---- bonus: Display formatter renders structured output -----------------

#[test]
fn diff_display_renders_structured_output() {
    let a = "<html><body><tei-head>Hello</tei-head></body></html>";
    let b = "<html><body><tei-head>World</tei-head></body></html>";
    let diff = compare(a, b).expect_err("text divergence");
    let rendered = format!("{diff}");
    assert!(
        rendered.starts_with("DOM divergence at"),
        "Display should start with the divergence header, got:\n{rendered}"
    );
    assert!(
        rendered.contains("expected:"),
        "Display should include expected block, got:\n{rendered}"
    );
    assert!(
        rendered.contains("actual:"),
        "Display should include actual block, got:\n{rendered}"
    );
}
