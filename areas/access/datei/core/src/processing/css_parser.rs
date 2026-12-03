//! CSS selector and rule helpers: mapping `tei-*` selectors to element names
//! and tokenizing CSS into ordered `(selector, body)` rules.

use crate::prefix::TEI_PREFIX;

/// The single attribute predicate on a selector compound, if any, plus the
/// compound with the predicate removed.
///
/// Returns `(head, attr, value)`:
/// - `[data-x="y"]` → `attr = Some("x")`, `value = Some("y")`
/// - `[data-x]`     → `attr = Some("x")`, `value = None` (presence-only)
/// - no bracket     → both `None`, `head` is the input unchanged
///
/// The `data-` prefix is stripped, quotes are trimmed from the value, and a
/// trailing pseudo-element after the predicate (`[data-x]::before`) is handled.
///
/// **Callers must pass a `:not()`-stripped selector.** A negation body contains
/// brackets, so parsing the predicate first captures the *negated* one and
/// inverts the meaning — see [`strip_not_blocks`], whose doc records the same
/// ordering requirement. This function cannot enforce it, because a stripped
/// selector is indistinguishable from one that never had a negation.
///
/// Shared by the Elements tab's jump target and the seed-time variant filter.
/// Their *policies* differ — jump maps an unreadable selector to "no
/// affordance", the filter to "leave the row alone" — but that difference
/// belongs in the callers, not in two parsers over one grammar.
pub fn attr_predicate(compound: &str) -> (&str, Option<String>, Option<String>) {
    match compound.split_once('[') {
        Some((before, rest)) => {
            let inner = rest.strip_suffix(']').unwrap_or_else(|| {
                // `[…]::before` — take up to the closing bracket.
                rest.split_once(']').map(|(i, _)| i).unwrap_or(rest)
            });
            let (name, value) = match inner.split_once('=') {
                Some((name, raw)) => {
                    // Quotes must go, or the value never matches a stored one.
                    let unquoted = raw.trim().trim_matches(['"', '\'']);
                    (name.trim(), Some(unquoted.to_string()))
                }
                None => (inner.trim(), None),
            };
            let name = name.strip_prefix("data-").unwrap_or(name);
            (before, Some(name.to_string()), value)
        }
        None => (compound, None, None),
    }
}

/// Extract element name from selector
///
/// Examples:
/// - "tei-hi" -> Some("hi")
/// - "tei-hi::after" or "tei-hi:after" -> Some("hi::after")
/// - "tei-pers-name" -> Some("pers-name")
/// - "tei-hi:not([data-rendition])" -> Some("hi")
/// - ":root" -> None
///
/// Note: lightningcss normalizes `::after` to `:after`, so we handle both.
/// Remove every `:not(...)` block from a selector, brackets and all.
///
/// **Must run before any attribute-predicate parsing.** A `:not()` body
/// contains `[` and `]`, so splitting on those first captures the
/// *negated* predicate and yields the complement of what the rule
/// matches. The analyser emits chained negations
/// (`tei-hi:not([data-rendition]):not([data-rend="bold"])`), hence the
/// loop.
///
/// Shared with the Elements tab's jump-target parser
/// ([`crate::ir::selector_tokens::selector_jump_target`]), which needs
/// the same guarantee for the same reason.
pub fn strip_not_blocks(selector: &str) -> String {
    let mut out = selector.to_string();
    while let Some(not_idx) = out.find(":not(") {
        // Find the matching closing paren, allowing nesting.
        let after_not = &out[not_idx + 5..]; // skip ":not("
        let mut depth = 1;
        let mut end_idx = 0;
        for (i, c) in after_not.char_indices() {
            match c {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        end_idx = i;
                        break;
                    }
                }
                _ => {}
            }
        }
        let before = &out[..not_idx];
        let after = &after_not[end_idx + 1..];
        out = format!("{}{}", before, after);
    }
    out
}

pub fn selector_to_element_name(selector: &str) -> Option<String> {
    // Strip ALL :not(...) first — see `strip_not_blocks` for why the
    // ordering is load-bearing.
    let selector_without_not = strip_not_blocks(selector);

    // Peel any leading compound(s) joined by descendant / child /
    // sibling combinators. The CSS writer emits selectors like
    // `tei-figure > tei-head` and `tei-div tei-p` when a `<model>`
    // has an axis-based predicate; the rule's *subject* is the
    // rightmost compound. Without this step,
    // `edited_css_seed::copy_from_css` would group the rule under the
    // spurious element key `figure > tei-head` (never displayed in
    // the Elements tab) instead of `head`.
    //
    // Split on ASCII whitespace, `>`, `+`, `~` and keep the trailing
    // non-empty token. Attribute predicates are stripped further
    // below, so bracketed values with spaces (e.g. `[data-x=" y "]`)
    // are handled in the next step and cannot contribute a bogus
    // split here (they always follow the subject compound).
    let selector_last_compound = {
        let s = selector_without_not.as_str();
        let mut cut = 0usize;
        for (i, c) in s.char_indices() {
            if c == ' ' || c == '\t' || c == '\n' || c == '>' || c == '+' || c == '~' {
                cut = i + c.len_utf8();
            }
        }
        &s[cut..]
    };

    // Now strip attribute predicates like [data-rend="value"]
    // This allows variant selectors (e.g., tei-hi[data-rend="superscript"]) to match
    // their element configs (e.g., "hi")
    let selector_without_attrs = if let Some(bracket_idx) = selector_last_compound.find('[') {
        &selector_last_compound[..bracket_idx]
    } else {
        selector_last_compound
    };

    // Handle pseudo-elements (both :: and : formats)
    // Check for :: first (CSS3 syntax)
    if let Some(idx) = selector_without_attrs.find("::") {
        let base = selector_without_attrs[..idx].strip_prefix(TEI_PREFIX)?;
        let pseudo = &selector_without_attrs[idx..];
        Some(format!("{}{}", base, pseudo))
    // Check for single : pseudo-elements (lightningcss normalized format)
    } else if let Some(idx) = selector_without_attrs
        .find(":after")
        .or_else(|| selector_without_attrs.find(":before"))
    {
        let base = selector_without_attrs[..idx].strip_prefix(TEI_PREFIX)?;
        let pseudo = &selector_without_attrs[idx..];
        // Normalize to double colon
        Some(format!("{}:{}", base, pseudo))
    } else {
        selector_without_attrs.strip_prefix(TEI_PREFIX).map(|s| s.to_string())
    }
}

/// Tokenize a CSS string into `(selector, body)` pairs in source order.
///
/// The rules keep their source order, which lets the per-card "reset to
/// extracted" endpoint map a stored variant back to its original snapshot
/// rule by position and selector.
///
/// The tokenizer is intentionally minimal: it walks the input char by
/// char, accumulating into a `selector` buffer until it sees an opening
/// brace, then into a `body` buffer until the matching closing brace
/// (depth-aware so balanced braces inside `url(...)` etc. don't trip
/// it). It does NOT validate CSS syntax — malformed input yields a
/// best-effort split. `@`-rules and global rules pass through; the
/// migration ignores rules whose selector does not produce a known
/// element name via [`selector_to_element_name`].
///
/// Both `selector` and `body` are returned trimmed of surrounding
/// whitespace. Empty bodies are preserved (a snapshot rule with no
/// declarations is rare but legal).
pub fn parse_css_to_ordered_rules(css: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut selector = String::new();
    let mut body = String::new();
    let mut in_body = false;
    let mut depth: i32 = 0;
    // Byte-indexed walk so we can peek-ahead for `/*` and skip to `*/`.
    // `/* ... */` blocks in selector position would otherwise be glued
    // onto the next real selector and break selector → element mapping
    // (the analyser emits explanatory comments above marker-class and
    // :not()-chain rules).
    let bytes = css.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let ch = bytes[i] as char;
        // CSS comment: skip from `/*` to the next `*/` (or to EOF if
        // unterminated). Comments inside a rule body are preserved —
        // bodies are stored verbatim and the user may legitimately
        // want comments to round-trip.
        if !in_body && ch == '/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            // Consume the closing `*/` if present.
            if i + 1 < bytes.len() {
                i += 2;
            } else {
                i = bytes.len();
            }
            continue;
        }
        if !in_body {
            if ch == '{' {
                in_body = true;
                depth = 1;
            } else {
                selector.push(ch);
            }
        } else {
            match ch {
                '{' => {
                    depth += 1;
                    body.push(ch);
                }
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        let sel = selector.trim().to_string();
                        let bod = body.trim().to_string();
                        if !sel.is_empty() {
                            out.push((sel, bod));
                        }
                        selector.clear();
                        body.clear();
                        in_body = false;
                    } else {
                        body.push(ch);
                    }
                }
                _ => body.push(ch),
            }
        }
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_selector_to_element_name() {
        assert_eq!(selector_to_element_name("tei-hi"), Some("hi".to_string()));
        // Both :: and : formats should work
        assert_eq!(selector_to_element_name("tei-hi::after"), Some("hi::after".to_string()));
        // lightningcss normalized format (:after instead of ::after)
        assert_eq!(selector_to_element_name("tei-hi:after"), Some("hi::after".to_string()));
        assert_eq!(selector_to_element_name("tei-pers-name"), Some("pers-name".to_string()));
        assert_eq!(selector_to_element_name(":root"), None);
        assert_eq!(selector_to_element_name(".tei-content"), None);
    }

    #[test]
    fn test_lightningcss_normalized_roundtrip() {
        // lightningcss outputs :after, we should normalize to ::after
        assert_eq!(selector_to_element_name("tei-hi:after"), Some("hi::after".to_string()));
        assert_eq!(selector_to_element_name("tei-hi:before"), Some("hi::before".to_string()));
    }

    #[test]
    fn test_selector_to_element_name_strips_descendant_and_child_prefixes() {
        // Child combinator: `tei-figure > tei-head`. The subject is
        // the rightmost compound (`tei-head`), so the element key
        // must be `head` — not `"figure > tei-head"`, which would hide
        // the variant from the Elements tab.
        assert_eq!(selector_to_element_name("tei-figure > tei-head"), Some("head".to_string()));
        // Descendant combinator: `tei-div tei-p` → element key `p`.
        assert_eq!(selector_to_element_name("tei-div tei-p"), Some("p".to_string()));
        // Combinators without surrounding whitespace still peel.
        assert_eq!(selector_to_element_name("tei-head>tei-bibl"), Some("bibl".to_string()));
        // Attribute predicates on the subject compound still work
        // after the peel.
        assert_eq!(
            selector_to_element_name("tei-figure > tei-head[data-type=\"main\"]"),
            Some("head".to_string())
        );
        // Sibling combinators are treated the same way.
        assert_eq!(selector_to_element_name("tei-p + tei-p"), Some("p".to_string()));
        assert_eq!(selector_to_element_name("tei-p ~ tei-note"), Some("note".to_string()));
    }

    #[test]
    fn test_selector_to_element_name_strips_attribute_predicates() {
        // Variant selectors with attribute predicates should map to the base element name
        assert_eq!(
            selector_to_element_name("tei-hi[data-rend=\"superscript\"]"),
            Some("hi".to_string())
        );
        assert_eq!(
            selector_to_element_name("tei-del[data-type=\"struck\"]"),
            Some("del".to_string())
        );
        // Should also work with pseudo-elements after attributes (though unusual)
        assert_eq!(
            selector_to_element_name("tei-hi[data-rend=\"sup\"]::after"),
            Some("hi".to_string())
        );
        // Multiple attribute predicates
        assert_eq!(
            selector_to_element_name("tei-hi[data-rend=\"sup\"][data-type=\"foo\"]"),
            Some("hi".to_string())
        );
    }

    #[test]
    fn test_selector_to_element_name_handles_not_pseudo_class() {
        // :not() pseudo-class should be stripped, returning base element name
        assert_eq!(selector_to_element_name("tei-hi:not([data-rendition])"), Some("hi".to_string()));
        // Combined :not() and attribute predicates
        assert_eq!(
            selector_to_element_name("tei-hi:not([data-foo])[data-bar]"),
            Some("hi".to_string())
        );
        // Nested :not() (edge case)
        assert_eq!(selector_to_element_name("tei-hi:not(:not([data-x]))"), Some("hi".to_string()));
    }
}
