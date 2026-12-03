//! The placeholder grammar of a reference row's back-link and sign fields.
//!
//! A field is read once, left to right:
//! - `{{` and `}}` are a literal `{` and `}`;
//! - `{n}` is the entry's number;
//! - `{@qname}` is the host's attribute `qname` (an NCName, optionally `prefix:local`);
//! - any other brace is an error.
//!
//! [`LinkText::render`] substitutes the values. A part without a value drops
//! the U+0020 space of the field's text right before it, or, when it starts
//! the field, the one right after it. A substituted value is never read as a
//! placeholder.

/// A parsed back-link or sign field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkText(Vec<Part>);

#[derive(Debug, Clone, PartialEq, Eq)]
enum Part {
    Literal(String),
    Number,
    Attr(String),
}

/// The element a back-link or sign is written on: the entry for a
/// back-link, the reference for a sign.
#[derive(Debug, Clone, Copy)]
pub struct LinkHost<'a> {
    /// The element's attributes as loaded.
    pub attrs: &'a [(String, String)],
    /// The value `data-xml-id` carries, which `{@xml:id}` reads.
    pub xml_id: Option<&'a str>,
}

/// A field [`LinkText::parse`] refuses. Positions count characters.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LinkTextError {
    #[error("unmatched `{{` at character {at}")]
    UnmatchedOpen { at: usize },
    #[error("unmatched `}}` at character {at}")]
    UnmatchedClose { at: usize },
    #[error("`{text}` is not a placeholder")]
    InvalidPlaceholder { text: String },
}

impl LinkText {
    /// Parse `field`.
    pub fn parse(field: &str) -> Result<Self, LinkTextError> {
        let chars: Vec<char> = field.chars().collect();
        let mut parts = Vec::new();
        let mut literal = String::new();
        let mut i = 0;
        while i < chars.len() {
            match chars[i] {
                '{' if chars.get(i + 1) == Some(&'{') => {
                    literal.push('{');
                    i += 2;
                }
                '}' if chars.get(i + 1) == Some(&'}') => {
                    literal.push('}');
                    i += 2;
                }
                '}' => return Err(LinkTextError::UnmatchedClose { at: i }),
                '{' => {
                    // A placeholder holds no brace, so a `{` before the
                    // closing `}` leaves this one unmatched.
                    let close = chars[i + 1..]
                        .iter()
                        .position(|&c| c == '}' || c == '{')
                        .filter(|&at| chars[i + 1 + at] == '}')
                        .ok_or(LinkTextError::UnmatchedOpen { at: i })?;
                    let inner: String = chars[i + 1..i + 1 + close].iter().collect();
                    let part = if inner == "n" {
                        Part::Number
                    } else if let Some(name) = inner.strip_prefix('@').filter(|n| is_qname(n)) {
                        Part::Attr(name.to_string())
                    } else {
                        return Err(LinkTextError::InvalidPlaceholder { text: format!("{{{inner}}}") });
                    };
                    if !literal.is_empty() {
                        parts.push(Part::Literal(std::mem::take(&mut literal)));
                    }
                    parts.push(part);
                    i += close + 2;
                }
                c => {
                    literal.push(c);
                    i += 1;
                }
            }
        }
        if !literal.is_empty() {
            parts.push(Part::Literal(literal));
        }
        Ok(Self(parts))
    }

    /// Whether the field holds `{n}`.
    pub fn uses_number(&self) -> bool {
        self.0.iter().any(|p| matches!(p, Part::Number))
    }

    /// The field with `number` and the `host`'s attributes substituted.
    pub fn render(&self, number: Option<usize>, host: LinkHost<'_>) -> String {
        let mut out = String::new();
        // Where the literal text at the end of `out` starts: only a space of
        // the field's own text is dropped, never one of a value.
        let mut literal_from = 0;
        // A missing part starting the field takes the space after it.
        let mut drop_next_space = false;
        for part in &self.0 {
            let value = match part {
                Part::Literal(text) => {
                    let text = match text.strip_prefix(' ') {
                        Some(rest) if drop_next_space => rest,
                        _ => text,
                    };
                    out.push_str(text);
                    drop_next_space = false;
                    continue;
                }
                Part::Number => number.map(|n| n.to_string()),
                Part::Attr(name) => attr_value(host, name).map(str::to_string),
            };
            match value {
                Some(value) => {
                    out.push_str(&value);
                    literal_from = out.len();
                    drop_next_space = false;
                }
                None if out.len() > literal_from && out.ends_with(' ') => {
                    out.pop();
                }
                None if out.is_empty() => drop_next_space = true,
                None => {}
            }
        }
        out
    }

    /// The field rendered, or `None` when it reads empty (whitespace only):
    /// a link writes no such text, and no such `aria-label`.
    pub fn render_visible(&self, number: Option<usize>, host: LinkHost<'_>) -> Option<String> {
        let rendered = self.render(number, host);
        (!rendered.trim().is_empty()).then_some(rendered)
    }
}

/// The host's non-empty value of `name`.
fn attr_value<'a>(host: LinkHost<'a>, name: &str) -> Option<&'a str> {
    let value = if name == "xml:id" {
        host.xml_id
    } else {
        host.attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    };
    value.filter(|v| !v.is_empty())
}

fn is_qname(name: &str) -> bool {
    let mut parts = name.split(':');
    let first = parts.next().is_some_and(is_ncname);
    match (parts.next(), parts.next()) {
        (None, _) => first,
        (Some(local), None) => first && is_ncname(local),
        _ => false,
    }
}

fn is_ncname(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_alphabetic() || c == '_')
        && chars.all(|c| c.is_alphanumeric() || matches!(c, '-' | '.' | '_'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn attrs(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn render(field: &str, number: Option<usize>, pairs: &[(&str, &str)]) -> String {
        render_with_id(field, number, pairs, None)
    }

    fn render_with_id(field: &str, number: Option<usize>, pairs: &[(&str, &str)], xml_id: Option<&str>) -> String {
        let attrs = attrs(pairs);
        LinkText::parse(field)
            .expect("parses")
            .render(number, LinkHost { attrs: &attrs, xml_id })
    }

    #[test]
    fn a_literal_renders_as_written() {
        assert_eq!(render("↩ back", None, &[]), "↩ back");
    }

    #[test]
    fn the_number_is_substituted() {
        assert_eq!(render("Back to note {n}", Some(3), &[]), "Back to note 3");
    }

    #[test]
    fn an_attribute_is_substituted_verbatim() {
        assert_eq!(
            render("Back to note {@n}", None, &[("type", "x"), ("n", " a ")]),
            "Back to note  a "
        );
        assert_eq!(render("{@ref}", None, &[("ref", "#n1")]), "#n1");
    }

    #[test]
    fn a_prefixed_name_is_matched_as_written() {
        assert_eq!(render("{@xlink:href}", None, &[("xlink:href", "u")]), "u");
    }

    #[test]
    fn a_non_ascii_name_is_accepted() {
        assert_eq!(render("{@é}", None, &[("é", "v")]), "v");
    }

    #[test]
    fn xml_id_reads_the_host_id() {
        assert_eq!(render_with_id("{@xml:id}", None, &[("xml:id", "raw")], Some("n1-2")), "n1-2");
        assert_eq!(render_with_id("to {@xml:id}", None, &[], None), "to");
    }

    #[test]
    fn doubled_braces_are_literal() {
        assert_eq!(render("{{n}}", Some(3), &[]), "{n}");
        assert_eq!(render("{{↩}}", None, &[]), "{↩}");
    }

    #[test]
    fn a_substituted_value_is_not_read_again() {
        assert_eq!(render("{@n}", Some(3), &[("n", "{n}")]), "{n}");
    }

    #[test]
    fn a_missing_number_drops_the_space_before_it() {
        assert_eq!(render("Back to note {n}", None, &[]), "Back to note");
        assert_eq!(render("Back {n} to", None, &[]), "Back to");
    }

    #[test]
    fn a_missing_part_at_the_start_drops_the_space_after_it() {
        assert_eq!(render("{n} Back", None, &[]), "Back");
    }

    #[test]
    fn a_missing_part_inside_a_word_keeps_the_space_after_it() {
        assert_eq!(render("a{@x} b", None, &[]), "a b");
        assert_eq!(render("Note{n} (see)", None, &[]), "Note (see)");
    }

    #[test]
    fn adjacent_missing_parts_each_drop_one_space() {
        assert_eq!(render("a {n} {@x} b", None, &[]), "a b");
        assert_eq!(render("{@a}{@b}", None, &[]), "");
    }

    #[test]
    fn a_missing_part_keeps_the_space_of_a_value_before_it() {
        assert_eq!(render("{@a}{@b}", None, &[("a", "x ")]), "x ");
        assert_eq!(render("{@a}{@b} c", None, &[("a", "x ")]), "x  c");
    }

    #[test]
    fn an_empty_attribute_is_missing() {
        assert_eq!(render("note {@n}", None, &[("n", "")]), "note");
    }

    #[test]
    fn a_whitespace_attribute_is_a_value() {
        assert_eq!(render("note {@n}", None, &[("n", " ")]), "note  ");
    }

    #[test]
    fn a_non_breaking_space_is_kept() {
        assert_eq!(render("note\u{a0}{n}", None, &[]), "note\u{a0}");
    }

    #[test]
    fn a_field_reading_only_whitespace_is_not_visible() {
        let attrs = attrs(&[("n", " ")]);
        let host = LinkHost { attrs: &attrs, xml_id: None };
        let visible = |field: &str| LinkText::parse(field).unwrap().render_visible(None, host);
        assert_eq!(visible("{@n}"), None);
        assert_eq!(visible("{@x}"), None);
        assert_eq!(visible("to {@n}"), Some("to  ".to_string()));
    }

    #[test]
    fn uses_number_reports_the_number_only() {
        assert!(LinkText::parse("a {n}").unwrap().uses_number());
        assert!(!LinkText::parse("a {{n}} {@n}").unwrap().uses_number());
    }

    #[test]
    fn malformed_placeholders_are_refused() {
        for (field, expected) in [
            ("{x}", "{x}"),
            ("{@}", "{@}"),
            ("{@ n}", "{@ n}"),
            ("{@a:b:c}", "{@a:b:c}"),
            ("{@:x}", "{@:x}"),
            ("{@x:}", "{@x:}"),
            ("{@1a}", "{@1a}"),
        ] {
            assert_eq!(
                LinkText::parse(field),
                Err(LinkTextError::InvalidPlaceholder { text: expected.into() }),
                "{field}"
            );
        }
    }

    #[test]
    fn unmatched_braces_are_refused_at_their_position() {
        assert_eq!(LinkText::parse("ab {@n"), Err(LinkTextError::UnmatchedOpen { at: 3 }));
        assert_eq!(LinkText::parse("é {"), Err(LinkTextError::UnmatchedOpen { at: 2 }));
        assert_eq!(LinkText::parse("é }"), Err(LinkTextError::UnmatchedClose { at: 2 }));
        assert_eq!(LinkText::parse("}}}"), Err(LinkTextError::UnmatchedClose { at: 2 }));
        assert_eq!(LinkText::parse("{@n {{}}"), Err(LinkTextError::UnmatchedOpen { at: 0 }));
    }
}
