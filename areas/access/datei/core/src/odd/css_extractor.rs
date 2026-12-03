//! CSS class extraction from project stylesheets
//!
//! Extracts CSS class definitions referenced in ODD files from project CSS.
//! Ignores Tailwind/PostCSS directives like @apply, @tailwind, etc.

use std::collections::{HashMap, HashSet};

use crate::core::ProcessingModel;
use crate::prefix::element_tag;

/// Collect all cssClass values from the processing model
pub fn collect_odd_classes(model: &ProcessingModel) -> HashSet<String> {
    let mut classes = HashSet::new();
    for spec in model.element_specs.values() {
        for m in &spec.models {
            if let Some(css_class) = &m.css_class {
                // Handle space-separated classes: "entity person" -> ["entity", "person"]
                for class in css_class.split_whitespace() {
                    classes.insert(class.to_string());
                }
            }
        }
    }
    classes
}

/// Build a mapping from cssClass names to TEI element names.
///
/// For example: "deleted" -> "del", "subst" -> "subst"
///
/// This is used to transform nested CSS selectors from class-based to
/// custom element-based selectors (e.g., `.subst .deleted` -> `.subst tei-del`).
pub fn build_class_to_element_map(model: &ProcessingModel) -> HashMap<String, String> {
    let mut map = HashMap::new();

    for (element_name, spec) in &model.element_specs {
        for m in &spec.models {
            if let Some(css_class) = &m.css_class {
                // Map each class to its element
                for class in css_class.split_whitespace() {
                    // Only insert if not already present (first-match wins)
                    map.entry(class.to_string()).or_insert_with(|| element_name.clone());
                }
            }
        }
    }

    map
}

/// Extract matching class definitions from CSS content
///
/// Parses CSS and extracts rules for classes that are in the provided set.
/// Ignores @apply, @tailwind, @import, @source directives.
/// Converts Tailwind @apply directives to plain CSS where possible.
pub fn extract_matching_classes(css_content: &str, classes: &HashSet<String>) -> String {
    extract_matching_classes_with_map(css_content, classes, &HashMap::new())
}

/// Extract matching class definitions with element mapping for selector transformation.
///
/// The `class_to_element` map is used to convert nested class selectors to custom element
/// selectors. For example, if "deleted" maps to "del", then `.subst .deleted` becomes
/// `.subst tei-del`.
pub fn extract_matching_classes_with_map(
    css_content: &str,
    classes: &HashSet<String>,
    class_to_element: &HashMap<String, String>,
) -> String {
    let mut output = HashSet::new();

    // Find all class rules in the CSS
    for class in classes {
        if let Some(rules) = extract_class_rules_with_map(css_content, class, class_to_element) {
            for rule in rules {
                output.insert(rule);
            }
        }
    }

    if output.is_empty() {
        String::new()
    } else {
        let mut sorted: Vec<_> = output.into_iter().collect();
        sorted.sort();
        sorted.join("\n\n")
    }
}

/// Extract CSS rules for a specific class name with element mapping for selector transformation.
fn extract_class_rules_with_map(
    css: &str,
    class_name: &str,
    class_to_element: &HashMap<String, String>,
) -> Option<Vec<String>> {
    // Use HashSet to deduplicate rules found through multiple extraction paths
    let mut rules = HashSet::new();

    // Pattern 1: Direct class selector .classname { ... }
    // Pattern 2: Nested in .tei-content { .classname { ... } }

    let patterns = [format!(".{}", class_name), format!(".tei-content .{}", class_name)];

    for pattern in &patterns {
        // find_and_extract_rule_with_map now returns Vec<String> for individual rules
        for rule in find_and_extract_rule_with_map(css, pattern, class_name, class_to_element) {
            rules.insert(rule);
        }
    }

    // Also look for nested rules inside .tei-content block
    if let Some(tei_content_rules) = extract_nested_class_with_map(css, class_name, class_to_element) {
        for rule in tei_content_rules {
            rules.insert(rule);
        }
    }

    if rules.is_empty() {
        None
    } else {
        Some(rules.into_iter().collect())
    }
}

/// Find a CSS rule block with element mapping for selector transformation.
/// Returns individual rules as separate strings for proper deduplication.
fn find_and_extract_rule_with_map(
    css: &str,
    selector_pattern: &str,
    class_name: &str,
    class_to_element: &HashMap<String, String>,
) -> Vec<String> {
    // Simple approach: find selector { and match braces
    let search = format!("{} {{", selector_pattern);

    if let Some(start_idx) = css.find(&search) {
        let after_brace = start_idx + search.len();
        if let Some(content) = extract_brace_content(css, after_brace) {
            let extracted = extract_css_with_nesting_and_map(&content, Some(class_name), class_to_element);

            let mut result_parts = Vec::new();

            // Add main rule if it has properties
            if !extracted.properties.is_empty() {
                result_parts.push(format!(".{} {{\n{}\n}}", class_name, extracted.properties));
            }

            // Add nested rules as individual entries
            result_parts.extend(extracted.nested_rules);

            return result_parts;
        }
    }

    Vec::new()
}

/// Extract nested class rules with element mapping for selector transformation.
fn extract_nested_class_with_map(
    css: &str,
    class_name: &str,
    class_to_element: &HashMap<String, String>,
) -> Option<Vec<String>> {
    let mut rules = Vec::new();

    // Find .tei-content { block
    let tei_content_start = ".tei-content {";
    if let Some(start_idx) = css.find(tei_content_start) {
        let after_brace = start_idx + tei_content_start.len();
        if let Some(block_content) = extract_brace_content(css, after_brace) {
            // Now search within this block for .classname
            let nested_search = format!(".{} {{", class_name);
            if let Some(nested_start) = block_content.find(&nested_search) {
                let nested_after = nested_start + nested_search.len();
                if let Some(nested_content) = extract_brace_content(&block_content, nested_after) {
                    let extracted =
                        extract_css_with_nesting_and_map(&nested_content, Some(class_name), class_to_element);
                    if !extracted.properties.is_empty() {
                        rules.push(format!(".{} {{\n{}\n}}", class_name, extracted.properties));
                    }
                    rules.extend(extracted.nested_rules);
                }
            }

            // Also check for comma-separated selectors (possibly multi-line)
            // Join lines until we see a { to handle multi-line selectors
            let mut current_selector = String::new();
            for line in block_content.lines() {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }

                current_selector.push_str(trimmed);
                current_selector.push(' ');

                // Check if this completes a selector (ends with {)
                if trimmed.ends_with('{') {
                    // Check if our class is in this complete selector
                    if is_exact_class_in_selector(&current_selector, class_name) {
                        // Find where the { appears in the original content
                        if let Some(brace_pos) = block_content.find(trimmed) {
                            let after_brace = brace_pos + trimmed.len();
                            if let Some(rule_content) = extract_brace_content(&block_content, after_brace) {
                                let extracted =
                                    extract_css_with_nesting_and_map(&rule_content, Some(class_name), class_to_element);
                                if !extracted.properties.is_empty() {
                                    rules.push(format!(".{} {{\n{}\n}}", class_name, extracted.properties));
                                }
                                rules.extend(extracted.nested_rules);
                            }
                        }
                    }
                    current_selector.clear();
                }
            }
        }
    }

    if rules.is_empty() {
        None
    } else {
        Some(rules)
    }
}

/// Check if a CSS selector contains an exact class name match
/// Returns true if the selector contains `.classname` followed by a non-alphanumeric char
fn is_exact_class_in_selector(selector: &str, class_name: &str) -> bool {
    let pattern = format!(".{}", class_name);
    let mut search_from = 0;

    while let Some(pos) = selector[search_from..].find(&pattern) {
        let abs_pos = search_from + pos;
        let after_pos = abs_pos + pattern.len();

        // Check what comes after the class name
        if after_pos >= selector.len() {
            // End of string - exact match
            return true;
        }

        let next_char = selector.chars().nth(after_pos).unwrap_or(' ');
        // Valid if followed by space, comma, {, :, or end
        if !next_char.is_alphanumeric() && next_char != '-' && next_char != '_' {
            return true;
        }

        search_from = after_pos;
    }

    false
}

/// Extract content between matching braces
fn extract_brace_content(css: &str, start_after_open_brace: usize) -> Option<String> {
    let chars: Vec<char> = css[start_after_open_brace..].chars().collect();
    let mut depth = 1;
    let mut end_idx = 0;

    for (i, c) in chars.iter().enumerate() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    end_idx = i;
                    break;
                }
            }
            _ => {}
        }
    }

    if depth == 0 {
        Some(chars[..end_idx].iter().collect())
    } else {
        None
    }
}

/// Extracted CSS result containing top-level properties and nested rules
struct ExtractedCss {
    /// Top-level CSS properties (indented)
    properties: String,
    /// Nested rules expanded to full selectors
    nested_rules: Vec<String>,
}

/// Extract CSS with nesting support and element mapping for selector transformation.
///
/// The `class_to_element` map is used to convert nested class selectors to custom element
/// selectors. For example, if "deleted" maps to "del", then `.subst .deleted` becomes
/// `.subst tei-del`.
fn extract_css_with_nesting_and_map(
    content: &str,
    parent_class: Option<&str>,
    class_to_element: &HashMap<String, String>,
) -> ExtractedCss {
    let mut output_lines = Vec::new();
    let mut nested_rules: Vec<String> = Vec::new();

    let mut i = 0;
    let lines: Vec<&str> = content.lines().collect();

    while i < lines.len() {
        let trimmed = lines[i].trim();

        // Skip empty lines
        if trimmed.is_empty() {
            i += 1;
            continue;
        }

        // Skip @ directives (Tailwind, PostCSS, etc.) except @apply
        if trimmed.starts_with('@') {
            if trimmed.starts_with("@apply") {
                if let Some(converted) = convert_tailwind_apply(trimmed) {
                    output_lines.push(format!("  {}", converted));
                }
            }
            i += 1;
            continue;
        }

        // Check for nested selector (starts with . or &)
        if (trimmed.starts_with('.') || trimmed.starts_with('&')) && trimmed.contains('{') {
            // Extract nested selector name
            let selector = trimmed.trim_end_matches('{').trim();
            let selector = if selector.starts_with('&') {
                // & means append to parent (e.g., &::before becomes parent::before)
                selector.trim_start_matches('&')
            } else {
                selector
            };

            // Find matching closing brace
            let start_line = i;
            let mut depth = 1;
            i += 1;
            while i < lines.len() && depth > 0 {
                let line = lines[i].trim();
                depth += line.matches('{').count();
                depth -= line.matches('}').count();
                i += 1;
            }

            // Extract nested content (between { and })
            let nested_content: String = lines[start_line + 1..i - 1].to_vec().join("\n");

            // Build full selector for nested rule
            // Check if the nested selector is a class that maps to a TEI element
            let full_selector = if let Some(parent) = parent_class {
                if selector.starts_with(':') || selector.starts_with('[') {
                    // Pseudo-elements/attribute selectors: .parent::before
                    format!(".{}{}", parent, selector)
                } else if selector.starts_with('.') {
                    // Nested class selector - check if it maps to a TEI element
                    let child_class = selector.trim_start_matches('.');
                    if let Some(element_name) = class_to_element.get(child_class) {
                        // Transform to custom element selector: .parent tei-element
                        format!(".{} {}", parent, element_tag(&element_name.to_lowercase()))
                    } else {
                        // Keep as class selector: .parent .child
                        format!(".{} {}", parent, selector)
                    }
                } else {
                    // Other descendant selector: .parent .child
                    format!(".{} {}", parent, selector)
                }
            } else {
                selector.to_string()
            };

            // Recursively extract from nested content
            let nested_extracted = extract_css_with_nesting_and_map(
                &nested_content,
                Some(full_selector.trim_start_matches('.')),
                class_to_element,
            );

            // Add the nested rule if it has properties
            if !nested_extracted.properties.is_empty() {
                nested_rules.push(format!("{} {{\n{}\n}}", full_selector, nested_extracted.properties));
            }

            // Add any deeply nested rules
            nested_rules.extend(nested_extracted.nested_rules);
            continue;
        }

        // Check for nested selector on next line (selector without {)
        if (trimmed.starts_with('.') || trimmed.starts_with('&')) && !trimmed.contains('{') {
            // Could be a multi-line selector, skip for now
            i += 1;
            continue;
        }

        // Keep plain CSS properties (property: value;)
        if trimmed.contains(':') && !trimmed.contains('{') {
            let prop = if trimmed.ends_with(';') || trimmed.ends_with(',') {
                trimmed.to_string()
            } else {
                format!("{};", trimmed)
            };
            output_lines.push(format!("  {}", prop));
        }

        i += 1;
    }

    ExtractedCss { properties: output_lines.join("\n"), nested_rules }
}

/// Convert common Tailwind @apply directives to plain CSS
fn convert_tailwind_apply(apply_line: &str) -> Option<String> {
    // Extract the utility classes from @apply
    let classes_part = apply_line.strip_prefix("@apply")?.trim().trim_end_matches(';').trim();

    let mut css_parts = Vec::new();

    for class in classes_part.split_whitespace() {
        if let Some(css) = tailwind_to_css(class) {
            css_parts.push(css);
        }
    }

    if css_parts.is_empty() {
        None
    } else {
        Some(css_parts.join(" "))
    }
}

/// Convert a single Tailwind utility class to CSS
fn tailwind_to_css(class: &str) -> Option<&'static str> {
    // Common Tailwind utilities
    match class {
        "italic" => Some("font-style: italic;"),
        "font-bold" => Some("font-weight: bold;"),
        "font-black" => Some("font-weight: 900;"),
        "underline" => Some("text-decoration: underline;"),
        "line-through" => Some("text-decoration: line-through;"),
        "inline" => Some("display: inline;"),
        "block" => Some("display: block;"),
        "hidden" => Some("display: none;"),
        "text-base" => Some("font-size: 1rem;"),
        "text-lg" => Some("font-size: 1.125rem;"),
        "text-xl" => Some("font-size: 1.25rem;"),
        "text-2xl" => Some("font-size: 1.5rem;"),
        "ml-2" => Some("margin-left: 0.5rem;"),
        "ml-4" => Some("margin-left: 1rem;"),
        "mb-2" => Some("margin-bottom: 0.5rem;"),
        "mb-4" => Some("margin-bottom: 1rem;"),
        _ => {
            // Handle color classes like text-red-500
            if class.starts_with("text-red-") {
                return Some("color: #ef4444;");
            }
            if class.starts_with("text-green-") {
                return Some("color: #22c55e;");
            }
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_exact_class_in_selector() {
        // Exact match at end
        assert!(is_exact_class_in_selector(".subst {", "subst"));
        // Exact match with comma
        assert!(is_exact_class_in_selector(".subst, .other {", "subst"));
        // Exact match followed by space
        assert!(is_exact_class_in_selector(".subst .child {", "subst"));
        // Should NOT match subst_sr when looking for subst
        assert!(!is_exact_class_in_selector(".subst_sr {", "subst"));
        // Should NOT match when subst is part of another class
        assert!(!is_exact_class_in_selector(".subst-variant {", "subst"));
    }

    #[test]
    fn test_extract_brace_content() {
        let css = "selector { color: red; }";
        let result = extract_brace_content(css, 10); // after the {
        assert!(result.is_some());
        assert!(result.unwrap().contains("color: red;"));
    }

    #[test]
    fn test_convert_tailwind_apply() {
        let result = convert_tailwind_apply("@apply italic font-bold;");
        assert!(result.is_some());
        let css = result.unwrap();
        assert!(css.contains("font-style: italic;"));
        assert!(css.contains("font-weight: bold;"));
    }

    #[test]
    fn test_collect_odd_classes() {
        use crate::core::{ElementSpec, Model, SpecMode};

        let mut model = ProcessingModel::new("test".to_string());
        model.element_specs.insert(
            "hi".to_string(),
            ElementSpec {
                ident: "hi".to_string(),
                mode: SpecMode::Change,
                models: vec![Model {
                    css_class: Some("red underline".to_string()),
                    ..Default::default()
                }],
            },
        );

        let classes = collect_odd_classes(&model);
        assert!(classes.contains("red"));
        assert!(classes.contains("underline"));
    }

    #[test]
    fn test_extract_nested_tei_content_class() {
        let css = r#"
.tei-content {
    .image {
        @apply italic;
    }
    .sr {
        color: green;
    }
    .red {
        color: #f60;
        @apply decoration-red-500;
    }
}
"#;
        let mut classes = HashSet::new();
        classes.insert("image".to_string());
        classes.insert("sr".to_string());
        classes.insert("red".to_string());

        let result = extract_matching_classes(css, &classes);
        println!("Extracted CSS:\n{}", result);
        assert!(result.contains(".image"));
        assert!(result.contains(".sr"));
        assert!(result.contains(".red"));
    }

    #[test]
    fn test_extract_multiline_comma_separated_selectors() {
        // This is the actual pattern from app.css that's not being extracted
        let css = r#"
.tei-content {
	.subst,
	.subst_sr {
		color: green;
		.deleted {
			color: #666;
		}
	}
	.subst_ls {
		color: #8cfff4;
	}
}
"#;
        let mut classes = HashSet::new();
        classes.insert("subst".to_string());
        classes.insert("subst_sr".to_string());
        classes.insert("subst_ls".to_string());

        let result = extract_matching_classes(css, &classes);
        println!("Extracted CSS for subst classes:\n{}", result);

        // All three classes should be extracted
        assert!(result.contains(".subst"), "Expected .subst to be extracted");
        assert!(result.contains(".subst_sr"), "Expected .subst_sr to be extracted");
        assert!(result.contains(".subst_ls"), "Expected .subst_ls to be extracted");

        // The color should be extracted (not nested .deleted)
        assert!(
            result.contains("color: green") || result.contains("color: #8cfff4"),
            "Expected color property to be extracted"
        );
    }

    #[test]
    fn test_build_class_to_element_map() {
        use crate::core::{ElementSpec, Model, SpecMode};

        let mut model = ProcessingModel::new("test".to_string());
        model.element_specs.insert(
            "del".to_string(),
            ElementSpec {
                ident: "del".to_string(),
                mode: SpecMode::Change,
                models: vec![Model { css_class: Some("deleted".to_string()), ..Default::default() }],
            },
        );
        model.element_specs.insert(
            "subst".to_string(),
            ElementSpec {
                ident: "subst".to_string(),
                mode: SpecMode::Change,
                models: vec![Model {
                    css_class: Some("subst subst_ls".to_string()),
                    ..Default::default()
                }],
            },
        );

        let map = build_class_to_element_map(&model);

        // "deleted" should map to "del"
        assert_eq!(map.get("deleted"), Some(&"del".to_string()));
        // "subst" should map to "subst"
        assert_eq!(map.get("subst"), Some(&"subst".to_string()));
        // "subst_ls" should also map to "subst" (from the same spec)
        assert_eq!(map.get("subst_ls"), Some(&"subst".to_string()));
    }

    #[test]
    fn test_nested_selector_transformation_to_custom_element() {
        // Test that nested class selectors are transformed to custom element selectors
        let css = r#"
.subst_ls {
    color: #8cfff4;
    .deleted {
        color: #666;
    }
}
"#;
        let mut classes = HashSet::new();
        classes.insert("subst_ls".to_string());
        classes.insert("deleted".to_string());

        // Build mapping: "deleted" -> "del"
        let mut class_to_element = HashMap::new();
        class_to_element.insert("deleted".to_string(), "del".to_string());

        let result = extract_matching_classes_with_map(css, &classes, &class_to_element);
        println!("Transformed CSS:\n{}", result);

        // Should contain the parent class
        assert!(result.contains(".subst_ls"), "Expected .subst_ls to be present");

        // Should contain custom element selector, NOT class selector
        assert!(result.contains("tei-del"), "Expected 'tei-del' custom element selector");
        // The nested selector should NOT remain as .deleted inside .subst_ls
        // (It may still appear as a standalone .deleted rule though)
    }

    #[test]
    fn test_nested_selector_without_mapping_stays_as_class() {
        // If a nested class doesn't have a mapping, it should stay as a class selector
        let css = r#"
.parent {
    color: blue;
    .unknown {
        color: red;
    }
}
"#;
        let mut classes = HashSet::new();
        classes.insert("parent".to_string());

        // Empty mapping - no transformations
        let class_to_element = HashMap::new();

        let result = extract_matching_classes_with_map(css, &classes, &class_to_element);
        println!("Untransformed CSS:\n{}", result);

        // Should keep as class selector since no mapping exists
        assert!(
            result.contains(".parent .unknown"),
            "Expected '.parent .unknown' class selector to be preserved"
        );
    }

    #[test]
    fn test_no_duplicate_css_rules() {
        // Test that CSS rules are not duplicated when found through multiple extraction paths
        // This can happen when a rule is both a direct selector AND nested in .tei-content
        let css = r#"
.subst_sr {
    color: green;
    .deleted {
        color: #666;
    }
}

.tei-content {
    .subst_sr {
        color: green;
        .deleted {
            color: #666;
        }
    }
}
"#;
        let mut classes = HashSet::new();
        classes.insert("subst_sr".to_string());
        classes.insert("deleted".to_string());

        let mut class_to_element = HashMap::new();
        class_to_element.insert("deleted".to_string(), "del".to_string());

        let result = extract_matching_classes_with_map(css, &classes, &class_to_element);

        // Count occurrences of ".subst_sr {" - should be exactly 1
        let subst_sr_count = result.matches(".subst_sr {").count();
        assert_eq!(subst_sr_count, 1, "Expected exactly 1 .subst_sr rule, found {}", subst_sr_count);

        // Count occurrences of "tei-del" selector - should be exactly 1
        let tei_del_count = result.matches("tei-del").count();
        assert_eq!(tei_del_count, 1, "Expected exactly 1 tei-del rule, found {}", tei_del_count);
    }
}
