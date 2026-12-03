//! Predicate to CSS selector conversion
//!
//! Converts ODD predicates (like `@rend='superscript'`) to CSS attribute selectors
//! (like `[data-rend="superscript"]`) for use in CSS generation.

use once_cell::sync::Lazy;
use regex::Regex;

use crate::prefix::element_tag;

/// Pattern for simple attribute equals: @attr='value' or @attr="value"
static SIMPLE_ATTR_PATTERN: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#"^@(\w+)\s*=\s*['"]([^'"]+)['"]$"#).expect("valid regex"));

/// Pattern for attribute existence: @attr
static ATTR_EXISTS_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r#"^@(\w+)$"#).expect("valid regex"));

/// Pattern for not(@attr)
static NOT_ATTR_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r#"^not\(@(\w+)\)$"#).expect("valid regex"));

/// Pattern for parent::element axis
static PARENT_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r#"^parent::(\w+)$"#).expect("valid regex"));

/// Pattern for ancestor::element axis
static ANCESTOR_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r#"^ancestor::(\w+)$"#).expect("valid regex"));

/// Check if a predicate is a negated attribute check: not(@attr)
///
/// Returns the attribute name if it matches, None otherwise.
///
/// # Examples
///
/// ```
/// use datei_engine::odd::predicate_css::is_negated_attr_predicate;
///
/// assert_eq!(is_negated_attr_predicate("not(@rendition)"), Some("rendition".to_string()));
/// assert_eq!(is_negated_attr_predicate("@rend='bold'"), None);
/// assert_eq!(is_negated_attr_predicate("@rendition"), None);
/// ```
pub fn is_negated_attr_predicate(predicate: &str) -> Option<String> {
    let pred = predicate.trim();
    NOT_ATTR_PATTERN
        .captures(pred)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
}

/// Check if a predicate is an attribute existence check: @attr
///
/// Returns the attribute name if it matches, None otherwise.
///
/// # Examples
///
/// ```
/// use datei_engine::odd::predicate_css::is_attr_exists_predicate;
///
/// assert_eq!(is_attr_exists_predicate("@rendition"), Some("rendition".to_string()));
/// assert_eq!(is_attr_exists_predicate("@rend='bold'"), None);
/// assert_eq!(is_attr_exists_predicate("not(@rendition)"), None);
/// ```
pub fn is_attr_exists_predicate(predicate: &str) -> Option<String> {
    let pred = predicate.trim();
    ATTR_EXISTS_PATTERN
        .captures(pred)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
}

/// Convert an ODD predicate to a CSS attribute selector.
///
/// # Examples
///
/// ```
/// use datei_engine::odd::predicate_css::predicate_to_css_selector;
///
/// // Attribute equals value
/// assert_eq!(
///     predicate_to_css_selector("@rend='superscript'"),
///     Some(r#"[data-rend="superscript"]"#.to_string())
/// );
///
/// // Attribute existence
/// assert_eq!(
///     predicate_to_css_selector("@type"),
///     Some("[data-type]".to_string())
/// );
///
/// // Negated attribute
/// assert_eq!(
///     predicate_to_css_selector("not(@rendition)"),
///     Some(":not([data-rendition])".to_string())
/// );
///
/// // Complex predicates return None
/// assert_eq!(
///     predicate_to_css_selector("@type='verse' and @n"),
///     None
/// );
/// ```
pub fn predicate_to_css_selector(predicate: &str) -> Option<String> {
    let pred = predicate.trim();

    // Simple attribute equals: @attr='value'
    if let Some(captures) = SIMPLE_ATTR_PATTERN.captures(pred) {
        let attr_name = captures.get(1)?.as_str();
        let attr_value = captures.get(2)?.as_str();
        return Some(format!(r#"[data-{}="{}"]"#, attr_name, attr_value));
    }

    // Attribute existence: @attr
    if let Some(captures) = ATTR_EXISTS_PATTERN.captures(pred) {
        let attr_name = captures.get(1)?.as_str();
        return Some(format!("[data-{}]", attr_name));
    }

    // Negated attribute: not(@attr)
    if let Some(captures) = NOT_ATTR_PATTERN.captures(pred) {
        let attr_name = captures.get(1)?.as_str();
        return Some(format!(":not([data-{}])", attr_name));
    }

    // Complex predicates (and/or, functions, etc.) - cannot convert
    None
}

/// Build a full CSS selector for an element with optional predicate.
///
/// # Examples
///
/// ```
/// use datei_engine::odd::predicate_css::element_predicate_to_selector;
///
/// // Element without predicate
/// assert_eq!(
///     element_predicate_to_selector("hi", None),
///     "tei-hi"
/// );
///
/// // Element with simple predicate
/// assert_eq!(
///     element_predicate_to_selector("hi", Some("@rend='superscript'")),
///     r#"tei-hi[data-rend="superscript"]"#
/// );
///
/// // Element with parent axis predicate (direct child selector)
/// assert_eq!(
///     element_predicate_to_selector("head", Some("parent::figure")),
///     "tei-figure > tei-head"
/// );
///
/// // Element with ancestor axis predicate (descendant selector)
/// assert_eq!(
///     element_predicate_to_selector("p", Some("ancestor::div")),
///     "tei-div tei-p"
/// );
///
/// // Element with complex predicate (fallback to base selector)
/// assert_eq!(
///     element_predicate_to_selector("hi", Some("@type='verse' and @n")),
///     "tei-hi"
/// );
/// ```
pub fn element_predicate_to_selector(element: &str, predicate: Option<&str>) -> String {
    let base_selector = element_tag(&element.to_lowercase());

    match predicate {
        None => base_selector,
        Some(pred) => {
            let pred = pred.trim();

            // Check for parent::element pattern (direct child selector)
            if let Some(caps) = PARENT_PATTERN.captures(pred) {
                let parent_elem = caps.get(1).unwrap().as_str().to_lowercase();
                return format!("{} > {}", element_tag(&parent_elem), base_selector);
            }

            // Check for ancestor::element pattern (descendant selector)
            if let Some(caps) = ANCESTOR_PATTERN.captures(pred) {
                let ancestor_elem = caps.get(1).unwrap().as_str().to_lowercase();
                return format!("{} {}", element_tag(&ancestor_elem), base_selector);
            }

            // Attribute predicates
            if let Some(attr_selector) = predicate_to_css_selector(pred) {
                format!("{}{}", base_selector, attr_selector)
            } else {
                // Complex predicate - fall back to base selector
                tracing::debug!(
                    "Complex predicate '{}' for element '{}' cannot be converted to CSS, using base selector",
                    pred,
                    element
                );
                base_selector
            }
        }
    }
}

/// Format a predicate for human-readable display.
///
/// Returns a display label like "hi[@rend='superscript']" for use in the UI.
/// Complex predicates (those that cannot be converted to CSS) are hidden,
/// and only the element name is shown.
///
/// # Examples
///
/// ```
/// use datei_engine::odd::predicate_css::predicate_display_label;
///
/// // Simple predicates are shown
/// assert_eq!(
///     predicate_display_label("hi", Some("@rend='superscript'")),
///     "hi[@rend='superscript']"
/// );
///
/// assert_eq!(
///     predicate_display_label("hi", None),
///     "hi"
/// );
///
/// // Complex predicates are hidden (just show element name)
/// assert_eq!(
///     predicate_display_label("del", Some("@rend='erased' and @type='x'")),
///     "del"
/// );
/// ```
pub fn predicate_display_label(element: &str, predicate: Option<&str>) -> String {
    match predicate {
        Some(pred) => {
            let pred = pred.trim();
            // Only show predicate in label if we can convert it to CSS
            if predicate_to_css_selector(pred).is_some()
                || PARENT_PATTERN.is_match(pred)
                || ANCESTOR_PATTERN.is_match(pred)
            {
                format!("{}[{}]", element, pred)
            } else {
                // Complex predicate - just show element name
                element.to_string()
            }
        }
        None => element.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_simple_attr_equals_single_quotes() {
        assert_eq!(
            predicate_to_css_selector("@rend='superscript'"),
            Some(r#"[data-rend="superscript"]"#.to_string())
        );
    }

    #[test]
    fn test_simple_attr_equals_double_quotes() {
        assert_eq!(
            predicate_to_css_selector("@type=\"verse\""),
            Some(r#"[data-type="verse"]"#.to_string())
        );
    }

    #[test]
    fn test_attr_existence() {
        assert_eq!(predicate_to_css_selector("@type"), Some("[data-type]".to_string()));
    }

    #[test]
    fn test_not_attr() {
        assert_eq!(
            predicate_to_css_selector("not(@rendition)"),
            Some(":not([data-rendition])".to_string())
        );
    }

    #[test]
    fn test_complex_predicate_and() {
        // Complex predicates cannot be converted
        assert_eq!(predicate_to_css_selector("@type='verse' and @n"), None);
    }

    #[test]
    fn test_complex_predicate_or() {
        assert_eq!(predicate_to_css_selector("@type='verse' or @type='prose'"), None);
    }

    #[test]
    fn test_complex_predicate_function() {
        assert_eq!(predicate_to_css_selector("contains(@type, 'verse')"), None);
    }

    #[test]
    fn test_element_without_predicate() {
        assert_eq!(element_predicate_to_selector("hi", None), "tei-hi");
    }

    #[test]
    fn test_element_with_simple_predicate() {
        assert_eq!(
            element_predicate_to_selector("hi", Some("@rend='superscript'")),
            r#"tei-hi[data-rend="superscript"]"#
        );
    }

    #[test]
    fn test_element_with_attr_exists_predicate() {
        assert_eq!(element_predicate_to_selector("seg", Some("@type")), "tei-seg[data-type]");
    }

    #[test]
    fn test_element_with_not_predicate() {
        assert_eq!(
            element_predicate_to_selector("hi", Some("not(@rendition)")),
            "tei-hi:not([data-rendition])"
        );
    }

    #[test]
    fn test_element_with_complex_predicate_fallback() {
        // Complex predicates fall back to base selector
        assert_eq!(element_predicate_to_selector("hi", Some("@type='verse' and @n")), "tei-hi");
    }

    #[test]
    fn test_element_case_normalization() {
        // Element names should be lowercased
        assert_eq!(element_predicate_to_selector("TEI", None), "tei-tei");
        assert_eq!(
            element_predicate_to_selector("PersName", Some("@ref")),
            "tei-persname[data-ref]"
        );
    }

    #[test]
    fn test_display_label_with_predicate() {
        assert_eq!(
            predicate_display_label("hi", Some("@rend='superscript'")),
            "hi[@rend='superscript']"
        );
    }

    #[test]
    fn test_display_label_without_predicate() {
        assert_eq!(predicate_display_label("hi", None), "hi");
    }

    #[test]
    fn test_whitespace_handling() {
        // Should handle whitespace around equals sign
        assert_eq!(
            predicate_to_css_selector("@rend = 'italic'"),
            Some(r#"[data-rend="italic"]"#.to_string())
        );
        assert_eq!(predicate_to_css_selector("  @type  "), Some("[data-type]".to_string()));
    }

    #[test]
    fn test_is_negated_attr_predicate() {
        assert_eq!(is_negated_attr_predicate("not(@rendition)"), Some("rendition".to_string()));
        assert_eq!(is_negated_attr_predicate("not(@type)"), Some("type".to_string()));
        // Not a negated predicate
        assert_eq!(is_negated_attr_predicate("@rendition"), None);
        assert_eq!(is_negated_attr_predicate("@rend='bold'"), None);
    }

    #[test]
    fn test_is_attr_exists_predicate() {
        assert_eq!(is_attr_exists_predicate("@rendition"), Some("rendition".to_string()));
        assert_eq!(is_attr_exists_predicate("@type"), Some("type".to_string()));
        // Not an existence predicate
        assert_eq!(is_attr_exists_predicate("not(@rendition)"), None);
        assert_eq!(is_attr_exists_predicate("@rend='bold'"), None);
    }

    #[test]
    fn test_element_with_parent_predicate() {
        assert_eq!(
            element_predicate_to_selector("head", Some("parent::figure")),
            "tei-figure > tei-head"
        );
    }

    #[test]
    fn test_element_with_parent_predicate_preserves_case() {
        // Both element and parent should be lowercased
        assert_eq!(
            element_predicate_to_selector("HEAD", Some("parent::FIGURE")),
            "tei-figure > tei-head"
        );
    }

    #[test]
    fn test_element_with_parent_predicate_person() {
        assert_eq!(
            element_predicate_to_selector("note", Some("parent::person")),
            "tei-person > tei-note"
        );
    }

    #[test]
    fn test_element_with_ancestor_predicate() {
        // Ancestor uses descendant selector (space) instead of direct child (>)
        assert_eq!(element_predicate_to_selector("p", Some("ancestor::div")), "tei-div tei-p");
    }

    #[test]
    fn test_element_with_ancestor_predicate_preserves_case() {
        assert_eq!(element_predicate_to_selector("P", Some("ancestor::DIV")), "tei-div tei-p");
    }

    #[test]
    fn test_parent_predicate_whitespace_handling() {
        assert_eq!(
            element_predicate_to_selector("head", Some("  parent::figure  ")),
            "tei-figure > tei-head"
        );
    }

    #[test]
    fn test_display_label_shows_simple_predicates() {
        // Simple attribute predicates should be shown
        assert_eq!(
            predicate_display_label("hi", Some("@rend='superscript'")),
            "hi[@rend='superscript']"
        );
        assert_eq!(predicate_display_label("seg", Some("@type")), "seg[@type]");
        assert_eq!(predicate_display_label("hi", Some("not(@rendition)")), "hi[not(@rendition)]");
    }

    #[test]
    fn test_display_label_shows_parent_predicates() {
        // Parent axis predicates should be shown
        assert_eq!(predicate_display_label("head", Some("parent::figure")), "head[parent::figure]");
    }

    #[test]
    fn test_display_label_shows_ancestor_predicates() {
        // Ancestor axis predicates should be shown
        assert_eq!(predicate_display_label("p", Some("ancestor::div")), "p[ancestor::div]");
    }

    #[test]
    fn test_display_label_hides_complex_predicates() {
        // Complex predicates (and/or, functions) should be hidden
        assert_eq!(predicate_display_label("del", Some("@rend='erased' and @type='x'")), "del");
        assert_eq!(predicate_display_label("hi", Some("@type='verse' or @type='prose'")), "hi");
        assert_eq!(predicate_display_label("seg", Some("contains(@type, 'verse')")), "seg");
        assert_eq!(
            predicate_display_label("del", Some("(@rend='erased') and parent::add[@place='superimposed']")),
            "del"
        );
    }
}
