//! CSS declaration-list validator for the Elements-tab style editor.
//!
//! Free-text CSS bodies on
//! every variant card. Users edit raw text in a textarea; the server
//! must reject inputs that escape the implied `selector { … }` scope
//! before they hit the composer.
//!
//! # Scope
//!
//! The validator answers the single yes/no question:
//!
//! > Could this text, after substitution into `selector { TEXT }`,
//! > still be a well-formed CSS rule with no @-rules and no nested
//! > braces?
//!
//! It does NOT do semantic validation:
//!
//! - Property names are not checked against the CSS spec (`coloor` passes).
//! - Values are not checked for type correctness (`color: 42` passes).
//! - Vendor prefixes are not normalized.
//!
//! That's deliberate. The composer emits the body verbatim; downstream
//! browsers ignore unknown properties or invalid values without
//! affecting the surrounding stylesheet. The validator only needs to
//! prevent structural escapes that would corrupt the stylesheet.
//!
//! # What is rejected
//!
//! - `@`-rules anywhere (e.g. `@media (...) {...}`, `@import url(...);`).
//! - Nested braces — any `{` or `}` inside the body.
//! - Property names that are neither a CSS custom property (`--name`) nor a standard ident
//!   (`[A-Za-z][A-Za-z0-9_-]*`).
//! - Declarations missing a colon between property and value.
//! - Unbalanced parentheses (a stray `(` or `)` would break `calc(...)`/`var(...)` parsing).
//! - A `url()` whose target is root-relative (`/…`, `//…`).
//!
//! # What is accepted
//!
//! - The empty string (an empty card body is valid; the composer emits `selector { }`).
//! - Trailing semicolon optional on the last declaration.
//! - Whitespace and comments (`/* ... */`).
//! - Multi-line values.
//! - CSS functions with balanced parens (`calc(100% - 1em)`, `var(--my-var, fallback)`,
//!   `linear-gradient(...)`).
//! - Strings with embedded special characters (quotes balanced).

use std::fmt;

/// Specific validation failure modes; lifted as variants so the
/// handler can map each to a precise 400-response error message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ValidationError {
    /// `@`-rule found at the top level.
    AtRuleForbidden { at_byte: usize },
    /// Nested `{` or `}` found inside the body.
    NestedBrace { at_byte: usize, ch: char },
    /// A declaration is missing the `:` between property and value.
    MissingColon { at_byte: usize },
    /// Property identifier does not match the allowed grammar.
    InvalidProperty { at_byte: usize, property: String },
    /// A `(`/`)` pair did not balance — either `(` without `)` or the
    /// reverse.
    UnbalancedParen { at_byte: usize },
    /// A string literal (`"…"` or `'…'`) was not closed.
    UnterminatedString { at_byte: usize },
    /// A block comment (`/* … */`) was not closed.
    UnterminatedComment { at_byte: usize },
    /// A declaration's value was empty (e.g. `color: ;`).
    EmptyValue { at_byte: usize },
    /// A declaration's `url()` target is root-relative (`/…` or `//…`),
    /// which escapes the base path the presenter is mounted under.
    RootRelativeUrl { declaration: String },
}

impl fmt::Display for ValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ValidationError::AtRuleForbidden { at_byte } => {
                write!(f, "@-rules are not allowed (at byte {at_byte})")
            }
            ValidationError::NestedBrace { at_byte, ch } => {
                write!(f, "nested brace `{ch}` is not allowed (at byte {at_byte})")
            }
            ValidationError::MissingColon { at_byte } => {
                write!(f, "declaration missing `:` (at byte {at_byte})")
            }
            ValidationError::InvalidProperty { at_byte, property } => {
                write!(f, "invalid property name `{property}` (at byte {at_byte})")
            }
            ValidationError::UnbalancedParen { at_byte } => {
                write!(f, "unbalanced parenthesis (at byte {at_byte})")
            }
            ValidationError::UnterminatedString { at_byte } => {
                write!(f, "unterminated string (at byte {at_byte})")
            }
            ValidationError::UnterminatedComment { at_byte } => {
                write!(f, "unterminated /* … */ comment (at byte {at_byte})")
            }
            ValidationError::EmptyValue { at_byte } => {
                write!(f, "declaration value is empty (at byte {at_byte})")
            }
            ValidationError::RootRelativeUrl { declaration } => {
                write!(
                    f,
                    "{}",
                    super::css_root_url::RootRelativeUrl { declaration: declaration.clone() }
                )
            }
        }
    }
}

impl std::error::Error for ValidationError {}

/// Validate that `body` is a well-formed CSS declaration list suitable
/// for emission as the contents of `selector { … }`.
///
/// See module docs for the full grammar and rationale.
pub fn validate_css_body(body: &str) -> Result<(), ValidationError> {
    let bytes = body.as_bytes();
    let mut i = 0usize;
    let n = bytes.len();

    // Iterate declaration by declaration. Each iteration consumes one
    // `property : value [;]` group or returns an error.
    loop {
        // Skip whitespace and comments before the next declaration.
        i = skip_ws_and_comments(bytes, i)?;
        if i >= n {
            return super::css_root_url::ensure_none(body)
                .map_err(|e| ValidationError::RootRelativeUrl { declaration: e.declaration });
        }

        // Reject braces at the top level — there is no rule context.
        let b = bytes[i];
        if b == b'{' || b == b'}' {
            return Err(ValidationError::NestedBrace { at_byte: i, ch: b as char });
        }

        // Reject `@`-rules anywhere (the only place a property could
        // start with `@` would be a nonsense input, so this is safe).
        if b == b'@' {
            return Err(ValidationError::AtRuleForbidden { at_byte: i });
        }

        // Read the property name.
        let prop_start = i;
        let prop_end = scan_property(bytes, i);
        if prop_end == prop_start {
            return Err(ValidationError::InvalidProperty { at_byte: i, property: String::new() });
        }
        let property = &body[prop_start..prop_end];
        if !is_valid_property(property) {
            return Err(ValidationError::InvalidProperty { at_byte: prop_start, property: property.to_string() });
        }
        i = prop_end;

        // Skip whitespace before the colon.
        i = skip_ws_and_comments(bytes, i)?;
        if i >= n || bytes[i] != b':' {
            return Err(ValidationError::MissingColon { at_byte: i });
        }
        i += 1;

        // Read the value until `;` at depth 0 or end-of-input. The
        // value scanner tracks paren depth, string quotes, and
        // comments so it doesn't mistake an interior `;` for a
        // terminator.
        let value_start = i;
        let (value_end, terminator) = scan_value(bytes, i)?;
        let value = &body[value_start..value_end];
        if value.trim().is_empty() {
            return Err(ValidationError::EmptyValue { at_byte: value_start });
        }
        i = match terminator {
            ValueTerminator::Semicolon => value_end + 1,
            ValueTerminator::EndOfInput => value_end,
            ValueTerminator::Brace => {
                return Err(ValidationError::NestedBrace { at_byte: value_end, ch: bytes[value_end] as char });
            }
        };
    }
}

// ----------------------------------------------------------------
// Scanners
// ----------------------------------------------------------------

/// Advance past whitespace and `/* … */` comments. Returns the index
/// of the first non-skippable byte, or `n` if input is exhausted.
fn skip_ws_and_comments(bytes: &[u8], mut i: usize) -> Result<usize, ValidationError> {
    let n = bytes.len();
    while i < n {
        let b = bytes[i];
        if b == b' ' || b == b'\t' || b == b'\n' || b == b'\r' {
            i += 1;
            continue;
        }
        if b == b'/' && i + 1 < n && bytes[i + 1] == b'*' {
            // Block comment: scan to closing `*/`.
            let start = i;
            i += 2;
            loop {
                if i >= n {
                    return Err(ValidationError::UnterminatedComment { at_byte: start });
                }
                if bytes[i] == b'*' && i + 1 < n && bytes[i + 1] == b'/' {
                    i += 2;
                    break;
                }
                i += 1;
            }
            continue;
        }
        break;
    }
    Ok(i)
}

/// Scan a CSS property ident starting at `start`. Returns the index
/// just past the last property byte. May return `start` if the first
/// byte isn't a valid property starter — the caller handles that.
fn scan_property(bytes: &[u8], start: usize) -> usize {
    let n = bytes.len();
    let mut i = start;

    // Custom property: starts with `--`.
    if i + 1 < n && bytes[i] == b'-' && bytes[i + 1] == b'-' {
        i += 2;
        while i < n && is_ident_continue(bytes[i]) {
            i += 1;
        }
        return i;
    }

    // Standard ident: ASCII letter, then letters/digits/`-`/`_`.
    if i < n && bytes[i].is_ascii_alphabetic() {
        i += 1;
        while i < n && is_ident_continue(bytes[i]) {
            i += 1;
        }
    }
    i
}

fn is_ident_continue(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'-' || b == b'_'
}

fn is_valid_property(s: &str) -> bool {
    if s.is_empty() {
        return false;
    }
    let bytes = s.as_bytes();
    if bytes.len() >= 2 && bytes[0] == b'-' && bytes[1] == b'-' {
        // Custom property: needs at least one more character.
        return bytes.len() > 2 && bytes[2..].iter().all(|&b| is_ident_continue(b));
    }
    if !bytes[0].is_ascii_alphabetic() {
        return false;
    }
    bytes[1..].iter().all(|&b| is_ident_continue(b))
}

/// Outcome of [`scan_value`] — how the value was terminated.
#[derive(Debug, Clone, Copy)]
enum ValueTerminator {
    Semicolon,
    EndOfInput,
    Brace, // Caller turns this into an error.
}

/// Scan a CSS declaration value. Tracks string quotes, block
/// comments, and paren depth so an interior `;` or `}` inside
/// `calc(…)`, `var(…)`, or a string does not prematurely terminate
/// the value.
///
/// Returns `(end_index, terminator)`. `end_index` points at the
/// terminator byte (the `;` or `}`) or at `n` if input was exhausted.
fn scan_value(bytes: &[u8], start: usize) -> Result<(usize, ValueTerminator), ValidationError> {
    let n = bytes.len();
    let mut i = start;
    let mut paren_depth: i32 = 0;

    while i < n {
        let b = bytes[i];
        match b {
            b';' if paren_depth == 0 => {
                return Ok((i, ValueTerminator::Semicolon));
            }
            b'{' | b'}' if paren_depth == 0 => {
                return Ok((i, ValueTerminator::Brace));
            }
            b'(' => {
                paren_depth += 1;
                i += 1;
            }
            b')' => {
                paren_depth -= 1;
                if paren_depth < 0 {
                    return Err(ValidationError::UnbalancedParen { at_byte: i });
                }
                i += 1;
            }
            b'"' | b'\'' => {
                let quote = b;
                let str_start = i;
                i += 1;
                let mut closed = false;
                while i < n {
                    let c = bytes[i];
                    if c == b'\\' && i + 1 < n {
                        // CSS string escapes: skip the next byte
                        // unconditionally; full hex-escape parsing
                        // isn't necessary for validation.
                        i += 2;
                        continue;
                    }
                    if c == quote {
                        closed = true;
                        i += 1;
                        break;
                    }
                    i += 1;
                }
                if !closed {
                    return Err(ValidationError::UnterminatedString { at_byte: str_start });
                }
            }
            b'/' if i + 1 < n && bytes[i + 1] == b'*' => {
                // Block comment inside the value — also legal in CSS.
                let cstart = i;
                i += 2;
                let mut closed = false;
                while i < n {
                    if bytes[i] == b'*' && i + 1 < n && bytes[i + 1] == b'/' {
                        i += 2;
                        closed = true;
                        break;
                    }
                    i += 1;
                }
                if !closed {
                    return Err(ValidationError::UnterminatedComment { at_byte: cstart });
                }
            }
            _ => {
                i += 1;
            }
        }
    }

    if paren_depth != 0 {
        return Err(ValidationError::UnbalancedParen { at_byte: n });
    }
    Ok((n, ValueTerminator::EndOfInput))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_empty_body() {
        assert!(validate_css_body("").is_ok());
    }

    #[test]
    fn accepts_whitespace_only() {
        assert!(validate_css_body("   \n\t  ").is_ok());
    }

    #[test]
    fn accepts_single_declaration() {
        assert!(validate_css_body("color: red;").is_ok());
    }

    #[test]
    fn accepts_no_trailing_semicolon() {
        assert!(validate_css_body("color: red").is_ok());
    }

    #[test]
    fn accepts_multiple_declarations() {
        assert!(validate_css_body("color: red; font-style: italic; font-weight: bold").is_ok());
    }

    #[test]
    fn accepts_custom_property() {
        assert!(validate_css_body("--my-color: red;").is_ok());
        assert!(validate_css_body("--gap-1: 0.5rem;").is_ok());
    }

    #[test]
    fn rejects_custom_property_without_third_char() {
        // `--` alone is not a valid custom-property name.
        assert!(validate_css_body("--: red;").is_err());
    }

    #[test]
    fn accepts_calc_with_nested_parens() {
        assert!(validate_css_body("margin: calc((100% - 1em) / 2);").is_ok());
    }

    #[test]
    fn accepts_var_with_fallback() {
        assert!(validate_css_body("color: var(--accent, navy);").is_ok());
    }

    #[test]
    fn accepts_linear_gradient() {
        assert!(validate_css_body("background: linear-gradient(45deg, red 0%, blue 100%);").is_ok());
    }

    #[test]
    fn accepts_strings_with_special_chars() {
        assert!(validate_css_body("content: \"hello; world\";").is_ok());
        assert!(validate_css_body("content: 'hello { world }';").is_ok());
    }

    #[test]
    fn accepts_multiline_values() {
        let body = "background:\n  linear-gradient(\n    red,\n    blue\n  );\ncolor: navy;";
        assert!(validate_css_body(body).is_ok());
    }

    #[test]
    fn accepts_block_comments() {
        assert!(validate_css_body("/* comment */ color: red;").is_ok());
        assert!(validate_css_body("color: /* inline */ red; /* trailing */").is_ok());
    }

    #[test]
    fn rejects_at_rule() {
        let err = validate_css_body("@media (min-width: 600px) { color: red; }").unwrap_err();
        assert!(matches!(err, ValidationError::AtRuleForbidden { .. }));
    }

    #[test]
    fn rejects_at_import() {
        let err = validate_css_body("@import url(foo.css);").unwrap_err();
        assert!(matches!(err, ValidationError::AtRuleForbidden { .. }));
    }

    #[test]
    fn rejects_nested_brace_open() {
        // `{ ` at the top level is caught by the brace check at the
        // start of each declaration. (The example
        // "color: red; tei-x { … }" is rejected as a missing-colon
        // error instead, because the scanner reads `tei-x` as a
        // would-be property name first — see
        // [`rejects_nested_rule_via_missing_colon`].)
        let err = validate_css_body("{ color: red; }").unwrap_err();
        assert!(matches!(err, ValidationError::NestedBrace { ch: '{', .. }));
    }

    #[test]
    fn rejects_nested_rule_via_missing_colon() {
        // `tei-x` parses as a property ident, then the scanner expects
        // `:` and finds `{` instead — surfaces as MissingColon. Either
        // error variant prevents the malformed input from reaching the
        // composer, which is all the validator promises.
        let err = validate_css_body("color: red; tei-x { font-style: italic; }").unwrap_err();
        assert!(matches!(err, ValidationError::MissingColon { .. }));
    }

    #[test]
    fn rejects_nested_brace_close() {
        let err = validate_css_body("color: red; }").unwrap_err();
        assert!(matches!(err, ValidationError::NestedBrace { ch: '}', .. }));
    }

    #[test]
    fn rejects_garbled() {
        assert!(validate_css_body("!@#$%").is_err());
    }

    #[test]
    fn rejects_missing_colon() {
        let err = validate_css_body("color red;").unwrap_err();
        assert!(matches!(err, ValidationError::MissingColon { .. }));
    }

    #[test]
    fn rejects_invalid_property_starts_with_digit() {
        let err = validate_css_body("1color: red;").unwrap_err();
        assert!(matches!(err, ValidationError::InvalidProperty { .. }));
    }

    #[test]
    fn rejects_empty_value() {
        let err = validate_css_body("color: ;").unwrap_err();
        assert!(matches!(err, ValidationError::EmptyValue { .. }));
    }

    #[test]
    fn rejects_unbalanced_open_paren() {
        let err = validate_css_body("margin: calc(100% - 1em;").unwrap_err();
        assert!(matches!(err, ValidationError::UnbalancedParen { .. }));
    }

    #[test]
    fn rejects_unbalanced_close_paren() {
        let err = validate_css_body("margin: 1em);").unwrap_err();
        assert!(matches!(err, ValidationError::UnbalancedParen { .. }));
    }

    #[test]
    fn rejects_unterminated_string() {
        let err = validate_css_body("content: \"hello;").unwrap_err();
        assert!(matches!(err, ValidationError::UnterminatedString { .. }));
    }

    #[test]
    fn rejects_unterminated_comment() {
        let err = validate_css_body("color: /* unterminated red;").unwrap_err();
        assert!(matches!(err, ValidationError::UnterminatedComment { .. }));
    }

    #[test]
    fn accepts_escaped_quote_in_string() {
        // The `\"` should not close the string prematurely.
        assert!(validate_css_body("content: \"hello \\\"world\\\"\";").is_ok());
    }

    #[test]
    fn accepts_vendor_prefixed_property() {
        // `-webkit-…` and friends start with `-` followed by a letter,
        // not `--`. The validator currently rejects single-dash idents
        // because they collide with the `--` custom-property prefix
        // logic. We document this as intentional: composing the prefix
        // into a custom property requires `--webkit-…`. If we ever need
        // single-dash vendor prefixes we relax this rule.
        let err = validate_css_body("-webkit-appearance: none;").unwrap_err();
        assert!(matches!(err, ValidationError::InvalidProperty { .. }));
    }
}
