//! Per-view reference rows (`links.references`): normalisation and
//! compilation.
//!
//! [`normalize`] trims a list; [`compile`] parses the selectors, the
//! regexes, the link-text placeholders and the conditions, which validates
//! it.

use regex::Regex;

use crate::config::{BackLink, EntryLookup, LinkAt, LinkForm, ReferenceRow, Sign};
use crate::processing::dt_condition::{self, CompiledCondition, ExprContext};
use crate::processing::link_text::LinkText;
use crate::processing::selector_match::{matches, parse, NodeFacts, ParsedSelector};

/// A row rejected by [`compile`].
#[derive(Debug, Clone, thiserror::Error)]
#[error("reference row {index}: {message}")]
pub struct ReferenceRowError {
    /// 0-based position of the row in the submitted list.
    pub index: usize,
    pub message: String,
}

impl ReferenceRowError {
    fn new(index: usize, message: impl Into<String>) -> Self {
        Self { index, message: message.into() }
    }
}

/// One compiled [`ReferenceRow`].
#[derive(Debug)]
pub struct CompiledRow {
    pub selector: ParsedSelector,
    pub entry: CompiledEntry,
    pub link: CompiledLink,
    pub back_link: Option<CompiledBackLink>,
    pub condition: Option<RowCondition>,
}

/// A row's condition: its source, which names the relation facts and
/// milestone kinds the render gathers for it, and its compiled form.
#[derive(Debug)]
pub struct RowCondition {
    pub source: String,
    pub compiled: CompiledCondition,
}

/// Compiled [`LinkForm`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompiledLink {
    Number { at: LinkAt },
    Content,
    Sign(CompiledSign),
}

/// Compiled [`Sign`]: its text and label as templates read from the
/// reference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompiledSign {
    pub at: LinkAt,
    pub text: LinkText,
    pub label: LinkText,
}

/// Compiled [`BackLink`]: its text and label as templates read from the
/// entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompiledBackLink {
    pub at: LinkAt,
    pub text: LinkText,
    pub label: LinkText,
}

/// Compiled [`EntryLookup`].
#[derive(Debug, Clone)]
pub enum CompiledEntry {
    Pointer,
    IdRule {
        re: Regex,
        replacement: String,
        /// Set when the rule names exactly the referrer's `xml:id` minus
        /// this literal prefix (see [`inverse_prefix`]): an entry `E` is
        /// then named by the referrer whose `xml:id` is `prefix` + `E`.
        inverse_prefix: Option<String>,
    },
}

impl CompiledEntry {
    /// The `xml:id` an `id_rule` lookup names for an element with
    /// `xml_id`: its first match replaced; `None` for a `pointer` lookup
    /// and for an id the rule does not match.
    pub fn named_id(&self, xml_id: &str) -> Option<String> {
        match self {
            CompiledEntry::IdRule { re, replacement, .. } if re.is_match(xml_id) => {
                Some(re.replace(xml_id, replacement.as_str()).into_owned())
            }
            _ => None,
        }
    }
}

/// The literal `L` of an id rule `^L(.+)$` or `^L(.*)$` (with `L` free of
/// regex metacharacters but for escapes of them) whose replacement is
/// `$1` or `${1}`: it names, for a referrer with `xml:id` `x`, the id `x`
/// minus `L`, so an entry `E` is named only by the id `L` + `E`.
fn inverse_prefix(pattern: &str, replacement: &str) -> Option<String> {
    if replacement != "$1" && replacement != "${1}" {
        return None;
    }
    let body = pattern.strip_prefix('^')?;
    let literal = body.strip_suffix("(.+)$").or_else(|| body.strip_suffix("(.*)$"))?;
    let mut out = String::new();
    let mut chars = literal.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                let escaped = chars.next()?;
                if !r"\.+*?()|[]{}^$#&-~".contains(escaped) {
                    return None;
                }
                out.push(escaped);
            }
            '.' | '+' | '*' | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '|' | '^' | '$' => return None,
            _ => out.push(c),
        }
    }
    Some(out)
}

/// The candidate rows of an element with `facts`: the indices of the rows
/// whose selector matches it, in row order, up to and including the first
/// without a condition, which always decides. Only these could decide it
/// in some state.
pub fn candidate_rows(rows: &[CompiledRow], facts: &NodeFacts) -> Vec<usize> {
    let mut out = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        if matches(&row.selector, facts) {
            out.push(i);
            if row.condition.is_none() {
                break;
            }
        }
    }
    out
}

/// Trim `rows`: a selector, an id rule's pattern, a sign's text and a
/// back-link's text and label are required, an id rule's replacement and a
/// sign's label may be empty. Selectors and regexes are checked by
/// [`compile`].
pub fn normalize(rows: Vec<ReferenceRow>) -> Result<Vec<ReferenceRow>, ReferenceRowError> {
    let mut out = Vec::with_capacity(rows.len());
    for (index, row) in rows.into_iter().enumerate() {
        // Destructured in full: a new field is a compile error here, not a
        // silent drop on save.
        let ReferenceRow { selector, entry, link, back_link, condition } = row;
        let condition = condition.map(|c| c.trim().to_string()).filter(|c| !c.is_empty());
        let selector = selector.trim().to_string();
        if selector.is_empty() {
            return Err(ReferenceRowError::new(index, "`selector` is required"));
        }
        let entry = match entry {
            EntryLookup::Pointer => EntryLookup::Pointer,
            EntryLookup::IdRule { pattern, replacement } => {
                let pattern = pattern.trim().to_string();
                if pattern.is_empty() {
                    return Err(ReferenceRowError::new(index, "`entry.pattern` is required"));
                }
                EntryLookup::IdRule { pattern, replacement: replacement.trim().to_string() }
            }
        };
        let link = match link {
            LinkForm::Sign(Sign { at, text, label }) => {
                let text = text.trim().to_string();
                if text.is_empty() {
                    return Err(ReferenceRowError::new(index, "`link.text` is required"));
                }
                LinkForm::Sign(Sign { at, text, label: label.trim().to_string() })
            }
            other => other,
        };
        let back_link = match back_link {
            None => None,
            Some(BackLink { at, text, label }) => {
                let text = text.trim().to_string();
                if text.is_empty() {
                    return Err(ReferenceRowError::new(index, "`back_link.text` is required"));
                }
                let label = label.trim().to_string();
                if label.is_empty() {
                    return Err(ReferenceRowError::new(index, "`back_link.label` is required"));
                }
                Some(BackLink { at, text, label })
            }
        };
        out.push(ReferenceRow { selector, entry, link, back_link, condition });
    }
    Ok(out)
}

/// Parse the selectors, the regexes, the link-text placeholders and the
/// conditions of `rows`. A sign has no entry number, so `{n}` in a sign field is refused.
pub fn compile(rows: &[ReferenceRow]) -> Result<Vec<CompiledRow>, ReferenceRowError> {
    let mut out = Vec::with_capacity(rows.len());
    for (index, row) in rows.iter().enumerate() {
        let ReferenceRow { selector, entry, link, back_link, condition } = row;
        let condition = match condition {
            None => None,
            Some(src) => {
                let errors = dt_condition::validate(src, ExprContext::Reference);
                if let Some(first) = errors.first() {
                    return Err(ReferenceRowError::new(index, format!("invalid condition: {}", first.message)));
                }
                Some(RowCondition { source: src.clone(), compiled: dt_condition::compile(src) })
            }
        };
        let selector = parse(selector).map_err(|e| ReferenceRowError::new(index, format!("invalid selector: {e}")))?;
        let entry = match entry {
            EntryLookup::Pointer => CompiledEntry::Pointer,
            EntryLookup::IdRule { pattern, replacement } => CompiledEntry::IdRule {
                inverse_prefix: inverse_prefix(pattern, replacement),
                re: Regex::new(pattern)
                    .map_err(|e| ReferenceRowError::new(index, format!("invalid regex in entry.pattern: {e}")))?,
                replacement: replacement.clone(),
            },
        };
        let parse_field = |field: &str, value: &str| {
            LinkText::parse(value)
                .map_err(|e| ReferenceRowError::new(index, format!("invalid placeholder in {field}: {e}")))
        };
        let sign_field = |field: &str, value: &str| {
            let text = parse_field(field, value)?;
            if text.uses_number() {
                return Err(ReferenceRowError::new(
                    index,
                    format!("`{{n}}` in {field}: a sign has no entry number"),
                ));
            }
            Ok(text)
        };
        let link = match link {
            LinkForm::Number { at } => CompiledLink::Number { at: *at },
            LinkForm::Content => CompiledLink::Content,
            LinkForm::Sign(Sign { at, text, label }) => CompiledLink::Sign(CompiledSign {
                at: *at,
                text: sign_field("link.text", text)?,
                label: sign_field("link.label", label)?,
            }),
        };
        let back_link = match back_link {
            None => None,
            Some(BackLink { at, text, label }) => Some(CompiledBackLink {
                at: *at,
                text: parse_field("back_link.text", text)?,
                label: parse_field("back_link.label", label)?,
            }),
        };
        out.push(CompiledRow { selector, entry, link, back_link, condition });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(selector: &str, entry: EntryLookup) -> ReferenceRow {
        ReferenceRow {
            selector: selector.into(),
            entry,
            link: LinkForm::Content,
            back_link: None,
            condition: None,
        }
    }

    fn back(text: &str, label: &str) -> BackLink {
        BackLink { at: LinkAt::End, text: text.into(), label: label.into() }
    }

    fn id_rule(pattern: &str) -> EntryLookup {
        EntryLookup::IdRule { pattern: pattern.into(), replacement: "$1".into() }
    }

    #[test]
    fn an_exactly_invertible_id_rule_has_its_prefix() {
        for (pattern, replacement, expected) in [
            (r"^ref\.to\.(.+)$", "$1", Some("ref.to.")),
            (r"^ref\.to\.(.+)$", "${1}", Some("ref.to.")),
            ("^a(.*)$", "$1", Some("a")),
            ("^(.+)$", "$1", Some("")),
            ("^a.b(.+)$", "$1", None),
            ("ref(.+)$", "$1", None),
            ("^a(.+)$", "x$1", None),
            ("^a(.+)$", "", None),
            (r"^r(\d+)x(.+)$", "$1", None),
            (r"^a\d(.+)$", "$1", None),
            (r"^ref-\<(.+)$", "$1", None),
            (r"^a\>(.+)$", "$1", None),
            ("^a(.+)", "$1", None),
        ] {
            assert_eq!(
                inverse_prefix(pattern, replacement).as_deref(),
                expected,
                "{pattern} -> {replacement}"
            );
        }
    }

    #[test]
    fn entry_lookup_wire_shape() {
        let pointer = serde_json::to_string(&EntryLookup::Pointer).unwrap();
        assert_eq!(pointer, r#"{"type":"pointer"}"#);
        assert_eq!(serde_json::from_str::<EntryLookup>(&pointer).unwrap(), EntryLookup::Pointer);
        let rule = id_rule("^(.*)-ref$");
        let json = serde_json::to_string(&rule).unwrap();
        assert_eq!(json, r#"{"type":"id_rule","pattern":"^(.*)-ref$","replacement":"$1"}"#);
        assert_eq!(serde_json::from_str::<EntryLookup>(&json).unwrap(), rule);
    }

    #[test]
    fn link_form_wire_shape() {
        for (form, expected) in [
            (LinkForm::Number { at: LinkAt::Start }, r#"{"type":"number","at":"start"}"#),
            (LinkForm::Number { at: LinkAt::End }, r#"{"type":"number","at":"end"}"#),
            (LinkForm::Content, r#"{"type":"content"}"#),
            (
                LinkForm::Sign(Sign { at: LinkAt::End, text: "→".into(), label: "Go".into() }),
                r#"{"type":"sign","at":"end","text":"→","label":"Go"}"#,
            ),
        ] {
            let json = serde_json::to_string(&form).unwrap();
            assert_eq!(json, expected);
            assert_eq!(serde_json::from_str::<LinkForm>(&json).unwrap(), form);
        }
    }

    #[test]
    fn a_valid_list_compiles() {
        let rows = [
            row("tei-ref", EntryLookup::Pointer),
            row("tei-ref", id_rule("^(.*)-x$")),
        ];
        let compiled = compile(&rows).expect("compiles");
        assert_eq!(compiled.len(), 2);
        assert!(matches!(compiled[0].entry, CompiledEntry::Pointer));
        assert!(matches!(compiled[1].entry, CompiledEntry::IdRule { .. }));
    }

    #[test]
    fn a_bad_selector_names_the_row() {
        let rows = [
            row("tei-ref", EntryLookup::Pointer),
            row("tei-ref > > (", EntryLookup::Pointer),
        ];
        let err = compile(&rows).unwrap_err();
        assert_eq!(err.index, 1);
        assert!(err.message.contains("selector"), "{}", err.message);
    }

    #[test]
    fn a_bad_regex_names_the_row() {
        let rows = [row("tei-ref", EntryLookup::Pointer), row("tei-ref", id_rule("("))];
        let err = compile(&rows).unwrap_err();
        assert_eq!(err.index, 1);
        assert!(err.message.contains("entry.pattern"), "{}", err.message);
    }

    #[test]
    fn normalize_trims_selectors_and_id_rules() {
        let rows = vec![
            row("  tei-ref ", EntryLookup::Pointer),
            row(
                "tei-ref",
                EntryLookup::IdRule { pattern: " ^(.*)-x$ ".into(), replacement: " $1 ".into() },
            ),
        ];
        let out = normalize(rows).expect("normalises");
        assert_eq!(out[0].selector, "tei-ref");
        assert_eq!(
            out[1].entry,
            EntryLookup::IdRule { pattern: "^(.*)-x$".into(), replacement: "$1".into() }
        );
    }

    #[test]
    fn normalize_allows_an_empty_replacement() {
        let rows = vec![row(
            "tei-ref",
            EntryLookup::IdRule { pattern: "x".into(), replacement: "  ".into() },
        )];
        let out = normalize(rows).expect("normalises");
        assert_eq!(
            out[0].entry,
            EntryLookup::IdRule { pattern: "x".into(), replacement: String::new() }
        );
    }

    #[test]
    fn normalize_names_the_row_with_an_empty_selector_or_pattern() {
        let empty_selector = vec![row("tei-ref", EntryLookup::Pointer), row("  ", EntryLookup::Pointer)];
        let err = normalize(empty_selector).unwrap_err();
        assert_eq!(err.index, 1);
        assert!(err.message.contains("selector"), "{}", err.message);

        let empty_pattern = vec![row("tei-ref", id_rule("  "))];
        let err = normalize(empty_pattern).unwrap_err();
        assert_eq!(err.index, 0);
        assert!(err.message.contains("pattern"), "{}", err.message);
    }

    #[test]
    fn a_back_link_survives_normalize_and_compile_trimmed() {
        let mut with_back = row("tei-ptr", EntryLookup::Pointer);
        with_back.back_link = Some(back(" ↩ ", " Back to note {n} "));
        let out = normalize(vec![with_back]).expect("normalises");
        assert_eq!(out[0].back_link, Some(back("↩", "Back to note {n}")));
        let compiled = compile(&out).expect("compiles");
        assert_eq!(
            compiled[0].back_link,
            Some(CompiledBackLink {
                at: LinkAt::End,
                text: LinkText::parse("↩").unwrap(),
                label: LinkText::parse("Back to note {n}").unwrap(),
            })
        );
    }

    fn with_sign(text: &str, label: &str) -> ReferenceRow {
        ReferenceRow {
            link: LinkForm::Sign(Sign { at: LinkAt::Start, text: text.into(), label: label.into() }),
            ..row("tei-ptr", EntryLookup::Pointer)
        }
    }

    #[test]
    fn a_sign_survives_normalize_trimmed_and_may_have_an_empty_label() {
        let out = normalize(vec![with_sign(" → ", " Go "), with_sign("→", "  ")]).expect("normalises");
        assert_eq!(out, vec![with_sign("→", "Go"), with_sign("→", "")]);
    }

    #[test]
    fn normalize_names_the_row_with_an_empty_sign_text() {
        let err = normalize(vec![row("tei-ref", EntryLookup::Pointer), with_sign(" ", "Go")]).unwrap_err();
        assert_eq!(err.index, 1);
        assert!(err.message.contains("link.text"), "{}", err.message);
    }

    #[test]
    fn back_link_wire_shape() {
        let mut with_back = row("tei-ptr", EntryLookup::Pointer);
        with_back.back_link = Some(back("↩", "Back"));
        let json = serde_json::to_string(&with_back).unwrap();
        assert_eq!(
            json,
            r#"{"selector":"tei-ptr","entry":{"type":"pointer"},"link":{"type":"content"},"back_link":{"at":"end","text":"↩","label":"Back"}}"#
        );
        assert_eq!(serde_json::from_str::<ReferenceRow>(&json).unwrap(), with_back);
    }

    #[test]
    fn normalize_names_the_row_with_an_empty_back_link_text_or_label() {
        let mut empty_text = row("tei-ptr", EntryLookup::Pointer);
        empty_text.back_link = Some(back("  ", "Back"));
        let err = normalize(vec![row("tei-ref", EntryLookup::Pointer), empty_text]).unwrap_err();
        assert_eq!(err.index, 1);
        assert!(err.message.contains("back_link.text"), "{}", err.message);

        let mut empty_label = row("tei-ptr", EntryLookup::Pointer);
        empty_label.back_link = Some(back("↩", " "));
        let err = normalize(vec![empty_label]).unwrap_err();
        assert_eq!(err.index, 0);
        assert!(err.message.contains("back_link.label"), "{}", err.message);
    }

    #[test]
    fn a_malformed_placeholder_names_the_row_and_field() {
        let mut bad_back = row("tei-ptr", EntryLookup::Pointer);
        bad_back.back_link = Some(back("↩", "Back to {note}"));
        for (rows, field) in [
            (vec![row("tei-ref", EntryLookup::Pointer), bad_back], "back_link.label"),
            (
                vec![row("tei-ref", EntryLookup::Pointer), with_sign("{@ n}", "Go")],
                "link.text",
            ),
            (vec![row("tei-ref", EntryLookup::Pointer), with_sign("→", "Go {")], "link.label"),
        ] {
            let err = compile(&rows).unwrap_err();
            assert_eq!(err.index, 1);
            assert!(err.message.contains(field), "{}", err.message);
        }
    }

    #[test]
    fn the_number_in_a_sign_field_is_refused() {
        for (text, label, field) in [("{n}", "Go", "link.text"), ("→", "Go to {n}", "link.label")] {
            let mut sign_and_back = with_sign(text, label);
            sign_and_back.back_link = Some(back("↩", "Back to note {n}"));
            let err = compile(&[sign_and_back]).unwrap_err();
            assert_eq!(err.index, 0);
            assert!(err.message.contains(field), "{}", err.message);
            assert!(err.message.contains("{n}"), "{}", err.message);
        }
    }

    #[test]
    fn the_number_and_attributes_are_accepted_in_back_link_fields() {
        let mut with_back = with_sign("{@n}", "Go to {@n}");
        with_back.back_link = Some(back("{n} {{↩}}", "Back to note {n} {@xml:id}"));
        compile(&[with_back]).expect("compiles");
    }

    fn with_condition(src: &str) -> ReferenceRow {
        ReferenceRow {
            condition: Some(src.into()),
            ..row("tei-ptr", EntryLookup::Pointer)
        }
    }

    #[test]
    fn a_condition_round_trips_through_serde_and_normalize() {
        let row = with_condition("true");
        let json = serde_json::to_string(&row).unwrap();
        assert_eq!(
            json,
            r#"{"selector":"tei-ptr","entry":{"type":"pointer"},"link":{"type":"content"},"condition":"true"}"#
        );
        let back: ReferenceRow = serde_json::from_str(&json).unwrap();
        let out = normalize(vec![back]).expect("normalises");
        assert_eq!(out, vec![row]);
        assert!(compile(&out).expect("compiles")[0].condition.is_some());
    }

    #[test]
    fn a_condition_is_trimmed_and_a_blank_one_becomes_none() {
        let out = normalize(vec![with_condition("  true  "), with_condition("   ")]).expect("normalises");
        assert_eq!(out[0].condition.as_deref(), Some("true"));
        assert_eq!(out[1].condition, None);
    }

    #[test]
    fn an_invalid_condition_is_refused_naming_the_row() {
        for bad in ["entryAttr(x)", r#"colName("a")"#] {
            let err = compile(&[row("tei-ref", EntryLookup::Pointer), with_condition(bad)]).unwrap_err();
            assert_eq!(err.index, 1, "{bad}");
            assert!(err.message.contains("invalid condition"), "{}", err.message);
        }
    }
}
