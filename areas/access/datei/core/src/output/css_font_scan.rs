//! CSS `font-family` name extractor.
//!
//! Scans a CSS string for `font-family: …;` declarations and returns
//! a de-duplicated list of non-generic family names in first-seen-
//! casing order. Plain `Vec<String>` — callers (e.g. the preview
//! `<head>` builder) partition into cataloged vs. uncataloged via
//! [`crate::output::available_fonts_catalog::is_available`].
//!
//! Regex strategy:
//!
//! - Anchored on a leading whitespace/semicolon/`{` so we don't match the `font-family` substring
//!   inside CSS custom property names like `--my-font-family`.
//! - Captures everything up to the next `;` or `}` so multi-token stacks (`'EB Garamond', Georgia,
//!   serif`) come through as one string that we split on commas afterwards.
//!
//! Generic CSS keywords (system stacks, inherit/initial/unset/revert
//! family) are filtered out — they're not font names.

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;

static FONT_FAMILY_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|[\s;{])font-family\s*:\s*([^;}]+)").expect("font-family regex must compile"));

/// CSS generic/keyword family names that are not real fonts.
///
/// Includes the standard CSS generics (`serif`, `sans-serif`, …),
/// the system-stack `ui-*` family, the `math`/`emoji`/`fangsong`
/// generics introduced in CSS Fonts 4, and the CSS-wide property
/// values (`inherit`, `initial`, `unset`, `revert`, `revert-layer`).
///
/// Note: `system` is intentionally NOT included — it's not a real
/// CSS generic. The correct generic is `system-ui`.
const GENERIC_KEYWORDS: &[&str] = &[
    "serif",
    "sans-serif",
    "monospace",
    "cursive",
    "fantasy",
    "system-ui",
    "ui-serif",
    "ui-sans-serif",
    "ui-monospace",
    "ui-rounded",
    "math",
    "emoji",
    "fangsong",
    "inherit",
    "initial",
    "unset",
    "revert",
    "revert-layer",
];

fn is_generic(name: &str) -> bool {
    let lower = name.to_lowercase();
    GENERIC_KEYWORDS.iter().any(|g| *g == lower)
}

/// Strip exactly one pair of matching outer single or double quotes,
/// if present. `'EB Garamond'` -> `EB Garamond`. Mismatched or
/// asymmetric quotes are left as-is (the regex will just not catch
/// them, but we don't strip half a pair).
fn strip_outer_quotes(s: &str) -> &str {
    let trimmed = s.trim();
    if trimmed.len() >= 2 {
        let bytes = trimmed.as_bytes();
        let first = bytes[0];
        let last = bytes[trimmed.len() - 1];
        if (first == b'\'' || first == b'"') && first == last {
            return &trimmed[1..trimmed.len() - 1];
        }
    }
    trimmed
}

/// Extract de-duplicated, non-generic `font-family` names from a CSS
/// string. Preserves first-seen casing for each unique name (matched
/// case-insensitively). Returns names in first-seen order.
pub fn extract_family_names(css: &str) -> Vec<String> {
    let mut seen_lower: HashSet<String> = HashSet::new();
    let mut out: Vec<String> = Vec::new();

    for caps in FONT_FAMILY_RE.captures_iter(css) {
        let value = caps.get(1).map(|m| m.as_str()).unwrap_or("");
        // Split a comma-separated stack into individual tokens.
        for token in value.split(',') {
            let name = strip_outer_quotes(token).trim();
            if name.is_empty() {
                continue;
            }
            if is_generic(name) {
                continue;
            }
            let key = name.to_lowercase();
            if seen_lower.insert(key) {
                out.push(name.to_string());
            }
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_simple_quoted_family() {
        let css = "body { font-family: 'EB Garamond', serif; }";
        assert_eq!(extract_family_names(css), vec!["EB Garamond"]);
    }

    #[test]
    fn filters_all_generic_keywords() {
        let css = r#"
            .a { font-family: serif; }
            .b { font-family: sans-serif; }
            .c { font-family: monospace; }
            .d { font-family: cursive; }
            .e { font-family: fantasy; }
            .f { font-family: system-ui; }
            .g { font-family: ui-serif; }
            .h { font-family: ui-sans-serif; }
            .i { font-family: ui-monospace; }
            .j { font-family: ui-rounded; }
            .k { font-family: math; }
            .l { font-family: emoji; }
            .m { font-family: fangsong; }
            .n { font-family: inherit; }
            .o { font-family: initial; }
            .p { font-family: unset; }
            .q { font-family: revert; }
            .r { font-family: revert-layer; }
        "#;
        assert!(extract_family_names(css).is_empty());
    }

    #[test]
    fn splits_comma_stack_into_tokens() {
        let css = "body { font-family: 'EB Garamond', Georgia, 'Times New Roman', serif; }";
        let out = extract_family_names(css);
        assert_eq!(out, vec!["EB Garamond", "Georgia", "Times New Roman"]);
    }

    #[test]
    fn deduplicates_case_insensitively_first_casing_wins() {
        let css = r#"
            .a { font-family: 'EB Garamond'; }
            .b { font-family: 'eb garamond'; }
            .c { font-family: 'EB GARAMOND'; }
        "#;
        assert_eq!(extract_family_names(css), vec!["EB Garamond"]);
    }

    #[test]
    fn handles_font_face_declarations() {
        let css = r#"
            @font-face {
                font-family: 'Custom Webfont';
                src: url('/fonts/custom.woff2');
            }
            body { font-family: 'Custom Webfont', sans-serif; }
        "#;
        // Both the @font-face declaration and the body rule reference
        // the same family name; should appear exactly once.
        assert_eq!(extract_family_names(css), vec!["Custom Webfont"]);
    }

    #[test]
    fn ignores_custom_property_names() {
        // The regex anchor requires a whitespace/semicolon/`{`
        // immediately before `font-family`, so `--my-font-family`
        // does NOT match — the preceding char is `-`, not a boundary.
        let css = r#"
            :root { --my-font-family: 'EB Garamond'; }
            .a { font-family: var(--my-font-family); }
        "#;
        // The `var(--my-font-family)` value is captured by the regex
        // (the leading whitespace/space/semicolon matches), but it's
        // not a real font name and gets passed through verbatim.
        // What we DON'T want: the custom-property declaration on the
        // first line being picked up as a font-family declaration.
        let out = extract_family_names(css);
        assert!(
            !out.iter().any(|s| s == "EB Garamond"),
            "must not extract custom-property name as font: {out:?}"
        );
    }

    #[test]
    fn word_boundary_at_start_of_input() {
        // No leading whitespace before `font-family` — must still match.
        let css = "font-family: 'EB Garamond';";
        assert_eq!(extract_family_names(css), vec!["EB Garamond"]);
    }

    #[test]
    fn empty_and_irrelevant_css() {
        assert!(extract_family_names("").is_empty());
        assert!(extract_family_names("body { color: red; }").is_empty());
        assert!(extract_family_names("/* font-family in a comment */").is_empty());
    }

    #[test]
    fn malformed_missing_trailing_semicolon() {
        // No `;` after the declaration, but the `}` terminator catches it.
        let css = "body { font-family: 'EB Garamond' }";
        assert_eq!(extract_family_names(css), vec!["EB Garamond"]);
    }

    #[test]
    fn unquoted_single_word_name() {
        let css = "body { font-family: Inter; }";
        assert_eq!(extract_family_names(css), vec!["Inter"]);
    }

    #[test]
    fn double_quoted_names() {
        let css = r#"body { font-family: "EB Garamond"; }"#;
        assert_eq!(extract_family_names(css), vec!["EB Garamond"]);
    }

    #[test]
    fn mixed_quote_styles_dedup_to_one() {
        let css = r#"
            .a { font-family: 'EB Garamond'; }
            .b { font-family: "EB Garamond"; }
        "#;
        assert_eq!(extract_family_names(css), vec!["EB Garamond"]);
    }

    #[test]
    fn extracts_xss_payload_verbatim() {
        // The scanner does NOT sanitize — that's the caller's job.
        // Verify the raw name comes through so the JSON-encoding step
        // downstream is what makes it safe.
        let css = r#"body { font-family: '</script><img src=x>'; }"#;
        let out = extract_family_names(css);
        assert_eq!(out, vec!["</script><img src=x>"]);
    }

    /// Wall-clock perf check. Marked `#[ignore]` because shared CI
    /// runners produce false positives — a real regression would be
    /// orders of magnitude, not a 50 ms threshold. Run with
    /// `cargo test -- --ignored` (or via a dedicated bench).
    #[test]
    #[ignore = "wall-clock test; run with --ignored on a quiet machine"]
    fn performance_under_50ms_for_50kb_css() {
        // Build a ~50 KB CSS string with mixed declarations.
        let mut css = String::with_capacity(50_000);
        for i in 0..600 {
            css.push_str(&format!(
                ".sel-{i} {{ font-family: 'EB Garamond', 'Roboto Mono', Georgia, serif; color: #abc; font-size: 14px; }}\n"
            ));
        }
        assert!(css.len() >= 50_000, "test fixture too small: {} bytes", css.len());
        let start = std::time::Instant::now();
        let out = extract_family_names(&css);
        let elapsed = start.elapsed();
        assert_eq!(out, vec!["EB Garamond", "Roboto Mono", "Georgia"]);
        // 10× headroom per plan acceptance criteria.
        assert!(
            elapsed.as_millis() < 50,
            "extract_family_names took {:?} for {} bytes",
            elapsed,
            css.len()
        );
    }
}
