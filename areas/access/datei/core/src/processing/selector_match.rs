//! Value-variant selector matcher.
//!
//! Implements the bounded selector subset defined by the label-generator
//! for **value-variant** rows only. Style-variant rows
//! (`kind='style'`) are unaffected: their selectors continue to be emitted
//! verbatim into the composed Layer 3 CSS and matched by the browser's CSS
//! engine. This module exists solely so the server can decide, at DOM
//! emission time, which nodes should receive a `RenderEvent::LabelInsert`
//! — the decision cannot be delegated to the browser because the
//! injected DOM is authored server-side.
//!
//! # Bounded subset
//!
//! Exactly these five shapes are accepted:
//!
//! - `tei-{name}` — bare element
//! - `tei-{name}[data-{attr}]` — attribute-present
//! - `tei-{name}[data-{attr}="{value}"]` — attribute-equals
//! - `tei-{name}.datei-no-{attr}` — marker-class, single
//! - `tei-{name}.datei-no-{a}.datei-no-{b}...` — marker-class, chained
//!
//! Selectors outside this subset are rejected at save time
//! (the configurator's `src/web/handlers.rs`, dsp-incubator) with a `SelectorError`, so the
//! render-time matcher never sees them. No render-time fallback is needed because
//! the v14 → v15 schema bump wipes all pre-existing value-variant rows.
//!
//! # Grammar (informal EBNF)
//!
//! ```text
//! selector    ::= element-name qualifier?
//! element-name::= "tei-" name-body
//! name-body   ::= [A-Za-z0-9_-]+   (must not start with a digit)
//! qualifier   ::= attr-form | marker-chain
//! attr-form   ::= "[data-" attr-name attr-tail? "]"
//! attr-name   ::= [A-Za-z0-9_-]+   (must not start with a digit)
//! attr-tail   ::= "=" ("\"" attr-value "\"" | "'" attr-value "'")
//! attr-value  ::= any char except the surrounding quote
//! marker-chain::= (".datei-no-" attr-name)+
//! ```
//!
//! Whitespace is not permitted anywhere — the strict form is what the
//! save-time validator emits, and any deviation is rejected so we never
//! end up matching a slightly-different input than the user typed.
//!
//! # Match semantics
//!
//! [`matches`] is a **pure** predicate over the input pair. It performs
//! no allocation for the match itself (parsing already allocated the
//! `ParsedSelector`) and no I/O. Element-name comparison is
//! case-insensitive (TEI element names are lowercased at load, but the
//! subset does not forbid the user typing `tei-Head`); attribute names
//! are likewise compared case-insensitively; attribute VALUES are
//! compared byte-for-byte (case-sensitive), matching the CSS `="…"`
//! attribute selector semantics.
//!
//! # Non-goals
//!
//! - No general CSS selector engine — we only accept what the bounded subset grammar allows.
//! - No descendant/child combinators, no pseudo-classes or pseudo- elements, no `*`, no
//!   comma-lists, no attribute operators other than `=`.

use std::collections::{HashMap, HashSet};

use crate::prefix::{NO_PREFIX, TEI_PREFIX};

/// Facts about a single rendered node that the matcher needs.
///
/// Assembled by the caller (`src/viewer/render.rs`) from the
/// current `RenderEvent::Open` + the node's `node_marker_classes` row.
/// The matcher takes this by reference and never mutates it.
///
/// - `element_name`: the TEI element name (lowercase), without the `tei-` prefix. For a node
///   emitted as `<tei-pb …>` this is `"pb"`.
/// - `attributes`: TEI attributes as they appear on the source node. Keys are attribute names
///   WITHOUT the `data-` prefix (`"n"`, `"type"`, `"rend"`, …). Values are the raw attribute
///   values.
/// - `markers`: the node's stamped marker classes, INCLUDING the `datei-no-` prefix
///   (`"datei-no-rend"`, `"datei-no-rendition"`, …). Other `tei-*` markers (behaviour / level) are
///   allowed in the set but ignored by this matcher — only `datei-no-{attr}` markers are ever
///   consulted.
#[derive(Debug, Clone)]
pub struct NodeFacts {
    /// Lowercase element name without the `tei-` prefix (e.g. `"pb"`).
    pub element_name: String,
    /// TEI attributes on the node, keyed by attribute name (no
    /// `data-` prefix).
    pub attributes: HashMap<String, String>,
    /// Marker classes stamped on the node (with `datei-no-` prefix).
    pub markers: HashSet<String>,
}

impl NodeFacts {
    /// The facts of an element as the renderer holds it: name and attribute
    /// keys lowercased, `markers` the node's load marker classes.
    pub fn from_open(name: &str, attrs: &[(String, String)], markers: Option<&Vec<String>>) -> Self {
        Self {
            element_name: name.to_lowercase(),
            attributes: attrs.iter().map(|(k, v)| (k.to_lowercase(), v.clone())).collect(),
            markers: markers.map(|v| v.iter().cloned().collect()).unwrap_or_default(),
        }
    }

    /// Convenience constructor for tests and callers that build a
    /// facts value inline.
    pub fn new(element_name: impl Into<String>, attributes: HashMap<String, String>, markers: HashSet<String>) -> Self {
        Self { element_name: element_name.into(), attributes, markers }
    }
}

/// The parsed, structurally-valid form of a value-variant selector.
///
/// One variant per selector shape. Element names are stored WITHOUT the
/// `tei-` prefix (parsed and stripped by [`parse`]) so [`matches`] can
/// compare directly against `NodeFacts.element_name`. Attribute names
/// are stored WITHOUT the `data-` prefix for the same reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParsedSelector {
    /// `tei-{element}` — matches any node whose element name equals
    /// `element` (case-insensitive).
    Bare {
        /// Lowercased element name (without `tei-`).
        element: String,
    },
    /// `tei-{element}[data-{attr}]` — matches when the node carries an
    /// attribute named `attr` (any value).
    AttrPresent {
        /// Lowercased element name.
        element: String,
        /// Lowercased attribute name (without `data-`).
        attr: String,
    },
    /// `tei-{element}[data-{attr}="{value}"]` — matches when the node
    /// carries `attr` with an exact value match.
    AttrEquals {
        /// Lowercased element name.
        element: String,
        /// Lowercased attribute name (without `data-`).
        attr: String,
        /// Attribute value, compared byte-for-byte.
        value: String,
    },
    /// `tei-{element}.datei-no-{a}.datei-no-{b}...` — matches when the
    /// node has ALL listed marker classes stamped.
    ///
    /// The stored strings include the `datei-no-` prefix (e.g.
    /// `"datei-no-rend"`), matching the shape of `NodeFacts.markers`.
    /// The vec is normalised at parse time: markers are sorted +
    /// deduplicated so `.datei-no-a.datei-no-b` and `.datei-no-b.datei-no-a`
    /// parse to the same value (see [`ParsedSelector`] `PartialEq`).
    Markers {
        /// Lowercased element name.
        element: String,
        /// Marker classes (with `datei-no-` prefix), sorted, deduped.
        markers: Vec<String>,
    },
}

impl ParsedSelector {
    /// Return the (lowercased) element name for any variant.
    ///
    /// Small accessor kept public because callers (e.g. render.rs
    /// building a per-element lookup map) will often want to bucket
    /// selectors by element before running the full match.
    pub fn element(&self) -> &str {
        match self {
            ParsedSelector::Bare { element }
            | ParsedSelector::AttrPresent { element, .. }
            | ParsedSelector::AttrEquals { element, .. }
            | ParsedSelector::Markers { element, .. } => element,
        }
    }
}

/// Parse errors raised by [`parse`].
///
/// Each variant carries enough context for the save-time handler in
/// the configurator's `src/web/handlers.rs` (dsp-incubator) to surface a specific, actionable
/// message to the UI without leaking internal parser state. The variants are
/// deliberately narrow: unrecognised shapes collapse into
/// [`SelectorError::UnsupportedShape`] with the offending fragment
/// carried through, rather than expanding into a full CSS-parser error
/// taxonomy we do not need.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SelectorError {
    /// Input was empty or only whitespace.
    Empty,
    /// Whitespace inside the selector (e.g. a descendant combinator).
    /// The bounded subset does not permit ANY whitespace.
    UnexpectedWhitespace,
    /// Missing the required `tei-` prefix on the element part.
    MissingElementPrefix,
    /// Element name after `tei-` was empty or contained a disallowed
    /// character. `fragment` is the offending text.
    InvalidElementName { fragment: String },
    /// A `[…]` block was structurally malformed (unclosed bracket,
    /// missing `data-` prefix, empty attribute name, unmatched quotes,
    /// operator other than `=`, etc.). `reason` explains which rule
    /// was violated.
    InvalidAttributeSelector { reason: String },
    /// A `.…` marker class did not follow the required
    /// `.datei-no-{attr}` shape. `fragment` is the offending class name
    /// (without the leading dot).
    InvalidMarkerClass { fragment: String },
    /// The selector combined qualifiers we do not support (e.g. an
    /// attribute selector AND a marker chain in the same selector).
    /// The bounded subset permits at most ONE trailing qualifier.
    MixedQualifiers,
    /// Trailing text after a well-formed head — most commonly a
    /// descendant/child combinator or a pseudo-class. `remainder` is
    /// the unconsumed input for the operator log.
    UnsupportedShape { remainder: String },
}

impl std::fmt::Display for SelectorError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SelectorError::Empty => write!(f, "selector is empty"),
            SelectorError::UnexpectedWhitespace => {
                write!(f, "whitespace is not allowed in value-variant selectors")
            }
            SelectorError::MissingElementPrefix => {
                write!(f, "selector must start with `{TEI_PREFIX}` element prefix")
            }
            SelectorError::InvalidElementName { fragment } => {
                write!(f, "invalid element name `{fragment}` after `{TEI_PREFIX}`")
            }
            SelectorError::InvalidAttributeSelector { reason } => {
                write!(f, "invalid attribute selector: {reason}")
            }
            SelectorError::InvalidMarkerClass { fragment } => {
                write!(f, "invalid marker class `.{fragment}` (expected `.{NO_PREFIX}{{attr}}`)")
            }
            SelectorError::MixedQualifiers => write!(
                f,
                "value-variant selectors accept either one attribute selector or a marker chain, not both"
            ),
            SelectorError::UnsupportedShape { remainder } => {
                write!(f, "unsupported selector fragment: `{remainder}`")
            }
        }
    }
}

impl std::error::Error for SelectorError {}

/// Parse a value-variant selector into its structured form.
///
/// Called at save time from the configurator's `src/web/handlers.rs` (dsp-incubator) when a
/// `kind='value'` row is added or updated. Rejection with a `SelectorError` short-
/// circuits the CRUD and is surfaced verbatim to the UI. No
/// I/O, no allocation past the returned enum + its owned strings.
///
/// This is intentionally NOT a full CSS parser — see the module doc
/// grammar. Anything outside the grammar returns an error.
pub fn parse(input: &str) -> Result<ParsedSelector, SelectorError> {
    if input.is_empty() {
        return Err(SelectorError::Empty);
    }
    // The bounded subset is space-free by construction. Reject early
    // so `foo bar` (descendant), `foo > bar` (child), and stray tabs
    // all fall out here with a single, specific error.
    if input.chars().any(char::is_whitespace) {
        return Err(SelectorError::UnexpectedWhitespace);
    }

    // Head: `tei-{name}`. We scan the element-name run then hand off
    // to the qualifier parser.
    let rest = input.strip_prefix(TEI_PREFIX).ok_or(SelectorError::MissingElementPrefix)?;

    // Element name runs up to the first `[`, `.`, or end of input.
    let name_end = rest.find(['[', '.']).unwrap_or(rest.len());
    let (element_raw, tail) = rest.split_at(name_end);
    if element_raw.is_empty() {
        return Err(SelectorError::InvalidElementName { fragment: String::new() });
    }
    if !is_valid_name(element_raw) {
        return Err(SelectorError::InvalidElementName { fragment: element_raw.to_ascii_lowercase() });
    }
    let element = element_raw.to_ascii_lowercase();

    if tail.is_empty() {
        return Ok(ParsedSelector::Bare { element });
    }

    // Qualifier: exactly one attribute selector OR a marker chain.
    // Mixing them is rejected as MixedQualifiers.
    match tail.as_bytes()[0] {
        b'[' => parse_attr_selector(&element, tail),
        b'.' => parse_marker_chain(&element, tail),
        // Should be unreachable — we only split on `[` or `.` above,
        // and empty tail was handled. Kept for defence-in-depth so a
        // future refactor of the split logic can't fall through to a
        // silent "Bare" return.
        _ => Err(SelectorError::UnsupportedShape { remainder: tail.to_string() }),
    }
}

/// Parse `[data-{attr}]` or `[data-{attr}="{value}"]`.
///
/// The tail we receive starts with `[` and must be entirely consumed —
/// anything after the closing `]` is a MixedQualifiers or
/// UnsupportedShape depending on what follows.
fn parse_attr_selector(element: &str, tail: &str) -> Result<ParsedSelector, SelectorError> {
    // Locate the closing bracket.
    let close = tail
        .find(']')
        .ok_or_else(|| SelectorError::InvalidAttributeSelector { reason: format!("unclosed `[` in `{tail}`") })?;
    let inner = &tail[1..close];
    let after = &tail[close + 1..];

    // Reject trailing chained qualifier or anything else.
    if !after.is_empty() {
        // A dot here means "attribute selector followed by marker
        // chain", which the subset forbids. Anything else is an
        // unsupported fragment.
        if after.starts_with('.') || after.starts_with('[') {
            return Err(SelectorError::MixedQualifiers);
        }
        return Err(SelectorError::UnsupportedShape { remainder: after.to_string() });
    }

    // `inner` is either `data-{attr}` or `data-{attr}="…"`.
    let attr_body = inner
        .strip_prefix("data-")
        .ok_or_else(|| SelectorError::InvalidAttributeSelector {
            reason: format!("attribute name must begin with `data-` (got `{inner}`)"),
        })?;

    // Split on `=` if present.
    if let Some(eq_idx) = attr_body.find('=') {
        let attr_raw = &attr_body[..eq_idx];
        let value_part = &attr_body[eq_idx + 1..];
        if attr_raw.is_empty() {
            return Err(SelectorError::InvalidAttributeSelector {
                reason: "attribute name is empty before `=`".into(),
            });
        }
        if !is_valid_name(attr_raw) {
            return Err(SelectorError::InvalidAttributeSelector {
                reason: format!("invalid attribute name `{attr_raw}`"),
            });
        }
        let value = strip_quotes(value_part).ok_or_else(|| SelectorError::InvalidAttributeSelector {
            reason: format!("attribute value must be quoted (got `{value_part}`)"),
        })?;
        Ok(ParsedSelector::AttrEquals {
            element: element.to_string(),
            attr: attr_raw.to_ascii_lowercase(),
            value: value.to_string(),
        })
    } else {
        // Attribute-present form.
        if attr_body.is_empty() {
            return Err(SelectorError::InvalidAttributeSelector { reason: "attribute name is empty".into() });
        }
        if !is_valid_name(attr_body) {
            return Err(SelectorError::InvalidAttributeSelector {
                reason: format!("invalid attribute name `{attr_body}`"),
            });
        }
        Ok(ParsedSelector::AttrPresent {
            element: element.to_string(),
            attr: attr_body.to_ascii_lowercase(),
        })
    }
}

/// Parse `.datei-no-{a}.datei-no-{b}…`. The tail we receive starts with
/// `.`. Any embedded `[` triggers MixedQualifiers so the caller does
/// not have to re-check.
fn parse_marker_chain(element: &str, tail: &str) -> Result<ParsedSelector, SelectorError> {
    let mut markers: Vec<String> = Vec::new();
    // Split on `.` while carrying the leading empty piece (the tail
    // begins with `.`, so `split('.')` yields one leading `""`).
    for piece in tail.split('.').skip(1) {
        if piece.is_empty() {
            return Err(SelectorError::InvalidMarkerClass { fragment: String::new() });
        }
        if piece.contains('[') {
            return Err(SelectorError::MixedQualifiers);
        }
        let attr = piece
            .strip_prefix(NO_PREFIX)
            .ok_or_else(|| SelectorError::InvalidMarkerClass { fragment: piece.to_string() })?;
        if attr.is_empty() || !is_valid_name(attr) {
            return Err(SelectorError::InvalidMarkerClass { fragment: piece.to_string() });
        }
        markers.push(format!("{NO_PREFIX}{}", attr.to_ascii_lowercase()));
    }
    if markers.is_empty() {
        return Err(SelectorError::InvalidMarkerClass { fragment: String::new() });
    }
    // Normalise: sort + dedup so `.datei-no-a.datei-no-b` and
    // `.datei-no-b.datei-no-a` collapse to one canonical form.
    markers.sort();
    markers.dedup();
    Ok(ParsedSelector::Markers { element: element.to_string(), markers })
}

/// Decide whether `node` satisfies `selector`.
///
/// Pure predicate. Element-name and attribute-name comparisons are
/// case-insensitive. Attribute-value comparisons are byte-for-byte,
/// matching the CSS `="…"` semantics.
pub fn matches(selector: &ParsedSelector, node: &NodeFacts) -> bool {
    // Element name is compared case-insensitively — the parser
    // already lowercased the selector side, and TEI load lowercases
    // element names on the node side. The eq_ignore_ascii_case check
    // is defensive: if a caller ever supplies a mixed-case name we
    // still get a correct answer.
    if !selector.element().eq_ignore_ascii_case(&node.element_name) {
        return false;
    }
    match selector {
        ParsedSelector::Bare { .. } => true,
        ParsedSelector::AttrPresent { attr, .. } => attribute_present(&node.attributes, attr),
        ParsedSelector::AttrEquals { attr, value, .. } => attribute_equals(&node.attributes, attr, value),
        ParsedSelector::Markers { markers, .. } => markers.iter().all(|m| node.markers.contains(m)),
    }
}

/// Case-insensitive attribute lookup.
///
/// TEI attribute names on `NodeFacts` are expected to be lowercased at
/// load, but this helper is defensive and lowercases the key on the
/// fly if a direct lookup misses. The two-step approach keeps the fast
/// path allocation-free for the common case.
fn attribute_present(attrs: &HashMap<String, String>, name: &str) -> bool {
    if attrs.contains_key(name) {
        return true;
    }
    attrs.keys().any(|k| k.eq_ignore_ascii_case(name))
}

fn attribute_equals(attrs: &HashMap<String, String>, name: &str, value: &str) -> bool {
    if let Some(v) = attrs.get(name) {
        return v == value;
    }
    attrs.iter().any(|(k, v)| k.eq_ignore_ascii_case(name) && v == value)
}

/// True if `s` is a syntactically valid element / attribute name for
/// this subset: `[A-Za-z_][A-Za-z0-9_-]*`. TEI element names are lower
/// ASCII in practice; the underscore + hyphen allowance covers
/// namespaced attributes that load normalises via `-`.
fn is_valid_name(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return false;
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// Strip a matching pair of single or double quotes. Returns the inner
/// slice, or None if the input is not a well-formed quoted string.
fn strip_quotes(s: &str) -> Option<&str> {
    if s.len() < 2 {
        return None;
    }
    let bytes = s.as_bytes();
    let first = bytes[0];
    let last = bytes[s.len() - 1];
    if (first == b'"' && last == b'"') || (first == b'\'' && last == b'\'') {
        Some(&s[1..s.len() - 1])
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(element: &str, attrs: &[(&str, &str)], markers: &[&str]) -> NodeFacts {
        NodeFacts {
            element_name: element.to_string(),
            attributes: attrs.iter().map(|(k, v)| ((*k).to_string(), (*v).to_string())).collect(),
            markers: markers.iter().map(|m| (*m).to_string()).collect(),
        }
    }

    #[test]
    fn parses_bare_element() {
        assert_eq!(parse("tei-pb").unwrap(), ParsedSelector::Bare { element: "pb".into() });
    }

    #[test]
    fn parses_attr_present() {
        assert_eq!(
            parse("tei-pb[data-n]").unwrap(),
            ParsedSelector::AttrPresent { element: "pb".into(), attr: "n".into() }
        );
    }

    #[test]
    fn parses_attr_equals_double_quoted() {
        assert_eq!(
            parse(r#"tei-hi[data-rend="italic"]"#).unwrap(),
            ParsedSelector::AttrEquals {
                element: "hi".into(),
                attr: "rend".into(),
                value: "italic".into(),
            }
        );
    }

    #[test]
    fn parses_attr_equals_single_quoted() {
        assert_eq!(
            parse("tei-hi[data-rend='italic']").unwrap(),
            ParsedSelector::AttrEquals {
                element: "hi".into(),
                attr: "rend".into(),
                value: "italic".into(),
            }
        );
    }

    #[test]
    fn parses_single_marker() {
        assert_eq!(
            parse("tei-hi.datei-no-rend").unwrap(),
            ParsedSelector::Markers { element: "hi".into(), markers: vec!["datei-no-rend".into()] }
        );
    }

    #[test]
    fn parses_chained_markers_and_normalises_order() {
        // The parser sorts markers alphabetically so callers can
        // compare parsed selectors for equality regardless of the
        // author's original chain order.
        let a = parse("tei-hi.datei-no-rend.datei-no-rendition").unwrap();
        let b = parse("tei-hi.datei-no-rendition.datei-no-rend").unwrap();
        assert_eq!(a, b);
        assert_eq!(
            a,
            ParsedSelector::Markers {
                element: "hi".into(),
                markers: vec!["datei-no-rend".into(), "datei-no-rendition".into()],
            }
        );
    }

    #[test]
    fn parses_chained_markers_deduplicates() {
        assert_eq!(
            parse("tei-hi.datei-no-rend.datei-no-rend").unwrap(),
            ParsedSelector::Markers { element: "hi".into(), markers: vec!["datei-no-rend".into()] }
        );
    }

    #[test]
    fn lowercases_element_and_attr_names() {
        // The user is allowed to type mixed case; we normalise on parse
        // so the matcher's element-name compare is trivial.
        assert_eq!(
            parse(r#"tei-Head[data-Type="chapter"]"#).unwrap(),
            ParsedSelector::AttrEquals {
                element: "head".into(),
                attr: "type".into(),
                value: "chapter".into(),
            }
        );
    }

    #[test]
    fn rejects_empty_input() {
        assert_eq!(parse(""), Err(SelectorError::Empty));
    }

    #[test]
    fn rejects_whitespace() {
        assert_eq!(parse("tei-div tei-pb"), Err(SelectorError::UnexpectedWhitespace));
        assert_eq!(parse("tei-div > tei-pb"), Err(SelectorError::UnexpectedWhitespace));
        assert_eq!(parse("tei-pb "), Err(SelectorError::UnexpectedWhitespace));
    }

    #[test]
    fn rejects_missing_element_prefix() {
        assert_eq!(parse("pb"), Err(SelectorError::MissingElementPrefix));
        assert_eq!(parse("div[data-n]"), Err(SelectorError::MissingElementPrefix));
    }

    #[test]
    fn rejects_empty_element_name() {
        assert_eq!(
            parse("tei-"),
            Err(SelectorError::InvalidElementName { fragment: String::new() })
        );
        assert_eq!(
            parse("tei-[data-n]"),
            Err(SelectorError::InvalidElementName { fragment: String::new() })
        );
    }

    #[test]
    fn rejects_invalid_element_name_leading_digit() {
        // First char must be alphabetic (or underscore); a digit
        // triggers InvalidElementName.
        let err = parse("tei-1pb").unwrap_err();
        assert!(matches!(err, SelectorError::InvalidElementName { .. }));
    }

    #[test]
    fn rejects_attr_without_data_prefix() {
        let err = parse("tei-pb[n]").unwrap_err();
        assert!(matches!(err, SelectorError::InvalidAttributeSelector { .. }), "got: {err:?}");
    }

    #[test]
    fn rejects_unclosed_bracket() {
        let err = parse("tei-pb[data-n").unwrap_err();
        assert!(matches!(err, SelectorError::InvalidAttributeSelector { .. }), "got: {err:?}");
    }

    #[test]
    fn rejects_unquoted_value() {
        let err = parse("tei-pb[data-n=42]").unwrap_err();
        assert!(matches!(err, SelectorError::InvalidAttributeSelector { .. }));
    }

    #[test]
    fn rejects_mismatched_quotes() {
        let err = parse(r#"tei-pb[data-n="42']"#).unwrap_err();
        assert!(matches!(err, SelectorError::InvalidAttributeSelector { .. }));
    }

    #[test]
    fn rejects_operator_other_than_eq() {
        // The subset accepts only `=`. `~=`, `^=`, `*=` should all
        // land in InvalidAttributeSelector because the `=`-index scan
        // finds the `=` inside the operator and the preceding name
        // fails is_valid_name.
        let err = parse(r#"tei-pb[data-n~="42"]"#).unwrap_err();
        assert!(matches!(err, SelectorError::InvalidAttributeSelector { .. }));
    }

    #[test]
    fn rejects_marker_without_datei_no_prefix() {
        let err = parse("tei-hi.datei-behaviour-x").unwrap_err();
        assert!(matches!(err, SelectorError::InvalidMarkerClass { .. }));
        let err = parse("tei-hi.other").unwrap_err();
        assert!(matches!(err, SelectorError::InvalidMarkerClass { .. }));
    }

    #[test]
    fn rejects_empty_marker() {
        let err = parse("tei-hi.datei-no-").unwrap_err();
        assert!(matches!(err, SelectorError::InvalidMarkerClass { .. }));
        let err = parse("tei-hi..datei-no-rend").unwrap_err();
        assert!(matches!(err, SelectorError::InvalidMarkerClass { .. }));
    }

    #[test]
    fn rejects_mixed_qualifiers_attr_then_markers() {
        assert_eq!(parse("tei-hi[data-rend].datei-no-rend"), Err(SelectorError::MixedQualifiers));
    }

    #[test]
    fn rejects_mixed_qualifiers_markers_then_attr() {
        assert_eq!(parse("tei-hi.datei-no-rend[data-type]"), Err(SelectorError::MixedQualifiers));
    }

    #[test]
    fn rejects_pseudo_classes_and_elements() {
        // `:hover`, `::before` etc. show up as unsupported trailing
        // fragments AFTER a valid attribute selector, or as invalid
        // element-name characters when they follow `tei-{name}`.
        let err = parse("tei-pb:hover").unwrap_err();
        assert!(matches!(err, SelectorError::InvalidElementName { .. }));
        let err = parse("tei-pb::before").unwrap_err();
        assert!(matches!(err, SelectorError::InvalidElementName { .. }));
    }

    #[test]
    fn rejects_wildcard_and_comma() {
        let err = parse("*").unwrap_err();
        assert!(matches!(err, SelectorError::MissingElementPrefix));
        let err = parse("tei-pb,tei-div").unwrap_err();
        assert!(matches!(err, SelectorError::InvalidElementName { .. }));
    }

    // ---- matches() ----

    #[test]
    fn matches_bare_on_element_name() {
        let sel = parse("tei-pb").unwrap();
        assert!(matches(&sel, &facts("pb", &[], &[])));
        assert!(!matches(&sel, &facts("div", &[], &[])));
    }

    #[test]
    fn matches_bare_regardless_of_attributes_and_markers() {
        let sel = parse("tei-pb").unwrap();
        assert!(matches(&sel, &facts("pb", &[("n", "42")], &["datei-no-type"])));
    }

    #[test]
    fn matches_attr_present() {
        let sel = parse("tei-pb[data-n]").unwrap();
        assert!(matches(&sel, &facts("pb", &[("n", "42")], &[])));
        // Value doesn't matter for AttrPresent.
        assert!(matches(&sel, &facts("pb", &[("n", "")], &[])));
        assert!(!matches(&sel, &facts("pb", &[], &[])));
        assert!(!matches(&sel, &facts("pb", &[("rend", "italic")], &[])));
    }

    #[test]
    fn matches_attr_equals_case_sensitive_value() {
        let sel = parse(r#"tei-hi[data-rend="italic"]"#).unwrap();
        assert!(matches(&sel, &facts("hi", &[("rend", "italic")], &[])));
        assert!(!matches(&sel, &facts("hi", &[("rend", "Italic")], &[])));
        assert!(!matches(&sel, &facts("hi", &[("rend", "bold")], &[])));
        assert!(!matches(&sel, &facts("hi", &[], &[])));
    }

    #[test]
    fn matches_single_marker() {
        let sel = parse("tei-hi.datei-no-rend").unwrap();
        assert!(matches(&sel, &facts("hi", &[], &["datei-no-rend"])));
        assert!(!matches(&sel, &facts("hi", &[], &["datei-no-rendition"])));
        assert!(!matches(&sel, &facts("hi", &[], &[])));
    }

    #[test]
    fn matches_chained_markers_requires_all() {
        let sel = parse("tei-hi.datei-no-rend.datei-no-rendition").unwrap();
        assert!(matches(&sel, &facts("hi", &[], &["datei-no-rend", "datei-no-rendition"])));
        // Extra markers on the node are ignored.
        assert!(matches(
            &sel,
            &facts("hi", &[], &["datei-no-rend", "datei-no-rendition", "datei-no-type"])
        ));
        // Missing one marker fails.
        assert!(!matches(&sel, &facts("hi", &[], &["datei-no-rend"])));
    }

    #[test]
    fn matches_rejects_wrong_element() {
        let sel = parse("tei-pb[data-n]").unwrap();
        assert!(!matches(&sel, &facts("div", &[("n", "42")], &[])));
    }

    #[test]
    fn matches_element_name_case_insensitive() {
        let sel = parse("tei-pb").unwrap();
        // The parser lowercased "pb"; the node happens to carry a
        // mixed-case name (defensive check).
        assert!(matches(&sel, &facts("PB", &[], &[])));
    }

    #[test]
    fn matches_attr_name_case_insensitive() {
        let sel = parse("tei-pb[data-N]").unwrap();
        // Node attribute stored lowercase by load.
        assert!(matches(&sel, &facts("pb", &[("n", "42")], &[])));
    }

    #[test]
    fn element_accessor_returns_element_name() {
        assert_eq!(parse("tei-pb").unwrap().element(), "pb");
        assert_eq!(parse("tei-pb[data-n]").unwrap().element(), "pb");
        assert_eq!(parse(r#"tei-pb[data-n="1"]"#).unwrap().element(), "pb");
        assert_eq!(parse("tei-pb.datei-no-rend").unwrap().element(), "pb");
    }
}
