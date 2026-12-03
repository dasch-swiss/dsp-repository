//! Publisher-flavoured predicate evaluator.
//!
//! Evaluates a Publisher-dialect predicate against an
//! [`crate::odd::ElementContext`] at load time. Grammar:
//!
//! ```text
//! atom      := "@" NAME EQ_VAL
//!            | "@" NAME
//!            | "not(" ATOM ")"
//!            | "parent::" NAME
//!            | "ancestor::" NAME
//!            | "count(ancestor::" NAME ")" OP INT
//!            | "(" EXPR ")"
//! EQ_VAL    := "=" ("'" ... "'" | "\"" ... "\"")
//! OP        := "=" | "!=" | ">" | ">=" | "<" | "<="
//! EXPR      := ATOM (("and"|"or") ATOM)*      (with `not > and > or` precedence)
//! ```
//!
//! `$parameters?…` is explicitly out of scope and evaluates to `false`.
//! Any unrecognised atom (including XPath functions like `contains()`,
//! `starts-with()`, multi-step paths like `ancestor::div[@type='chapter']`,
//! etc.) short-circuits to `false`.

use crate::odd::ElementContext;

/// Evaluate a Publisher-flavoured predicate against the given element
/// context.
///
/// Returns `true` for `None` (unconditional match — a bare fallback
/// `<model/>` with no predicate).
pub fn evaluate(pred: Option<&str>, ctx: &ElementContext) -> bool {
    let Some(raw) = pred else {
        return true;
    };
    let pred = raw.trim();
    if pred.is_empty() {
        return true;
    }
    eval_or(pred, ctx)
}

/// If `expr` is exactly `count(ancestor::NAME)` (nothing else), return the
/// number of ancestors of `NAME` in `ctx`. Otherwise, `None`.
///
/// Used by [`crate::odd::publisher::resolve`] to compute the `level`
/// param when it takes the form `count(ancestor::div)`.
pub fn evaluate_count_ancestor(expr: &str, ctx: &ElementContext) -> Option<u32> {
    let expr = expr.trim();
    let inner = expr.strip_prefix("count(")?.strip_suffix(')')?.trim();
    let name = inner.strip_prefix("ancestor::")?.trim();
    if name.is_empty() || !name.chars().all(is_name_char) {
        return None;
    }
    Some(count_ancestors(ctx, name))
}

// ---------------------------------------------------------------------------
// Boolean layer (`or` outermost, `and` inner, `not` binds tightest)
// ---------------------------------------------------------------------------

fn eval_or(expr: &str, ctx: &ElementContext) -> bool {
    for term in split_top_level(expr, " or ") {
        if eval_and(term.trim(), ctx) {
            return true;
        }
    }
    false
}

fn eval_and(expr: &str, ctx: &ElementContext) -> bool {
    let parts = split_top_level(expr, " and ");
    if parts.is_empty() {
        return false;
    }
    for term in parts {
        if !eval_atom(term.trim(), ctx) {
            return false;
        }
    }
    true
}

fn eval_atom(expr: &str, ctx: &ElementContext) -> bool {
    let expr = expr.trim();
    if expr.is_empty() {
        return false;
    }
    // Explicit false for Publisher UI parameters.
    if expr.contains("$parameters") {
        return false;
    }

    // Parenthesised expression: strip one level and re-enter at `or`.
    if let Some(inner) = strip_matching_parens(expr) {
        return eval_or(inner, ctx);
    }

    // not(ATOM)
    if let Some(inner) = expr.strip_prefix("not(").and_then(|s| s.strip_suffix(')')) {
        return !eval_atom(inner, ctx);
    }

    // @attr='value' / @attr="value"
    if let Some((name, value)) = parse_attr_eq(expr) {
        return ctx.attributes.get(name).map(|v| v == value).unwrap_or(false);
    }

    // @attr (existence check)
    if let Some(name) = expr.strip_prefix('@') {
        // Guard: must be a plain name, no further operators.
        if !name.is_empty() && name.chars().all(is_name_char) {
            return ctx.attributes.contains_key(name);
        }
        return false;
    }

    // parent::name
    if let Some(name) = expr.strip_prefix("parent::") {
        let name = name.trim();
        if name.is_empty() || !name.chars().all(is_name_char) {
            return false;
        }
        return ctx.ancestor_names.last().map(|p| p.eq_ignore_ascii_case(name)).unwrap_or(false);
    }

    // ancestor::name
    if let Some(name) = expr.strip_prefix("ancestor::") {
        let name = name.trim();
        if name.is_empty() || !name.chars().all(is_name_char) {
            return false;
        }
        return ctx.ancestor_names.iter().any(|a| a.eq_ignore_ascii_case(name));
    }

    // count(ancestor::name) OP N
    if expr.starts_with("count(") {
        if let Some((name, op, n)) = parse_count_ancestor_compare(expr) {
            let actual = count_ancestors(ctx, name);
            return apply_op(actual, op, n);
        }
        return false;
    }

    // Unknown atom.
    false
}

// ---------------------------------------------------------------------------
// Atomic parsers
// ---------------------------------------------------------------------------

fn parse_attr_eq(expr: &str) -> Option<(&str, &str)> {
    // Must start with @NAME, then =, then a quoted literal.
    let rest = expr.strip_prefix('@')?;
    let eq_pos = rest.find('=')?;
    let (name, tail) = rest.split_at(eq_pos);
    let name = name.trim();
    if name.is_empty() || !name.chars().all(is_name_char) {
        return None;
    }
    let tail = tail[1..].trim_start(); // drop '=' + leading whitespace
    let bytes = tail.as_bytes();
    let quote = *bytes.first()?;
    if quote != b'\'' && quote != b'"' {
        return None;
    }
    let close = tail[1..].find(quote as char)? + 1;
    if close + 1 != tail.len() {
        // Extra text after closing quote — reject.
        return None;
    }
    Some((name, &tail[1..close]))
}

/// Parse `count(ancestor::NAME) OP N`.
fn parse_count_ancestor_compare(expr: &str) -> Option<(&str, Op, u32)> {
    let inner_start = expr.find("count(")? + "count(".len();
    let inner_end = find_matching_paren(&expr[inner_start..])? + inner_start;
    let inner = expr[inner_start..inner_end].trim();
    let name = inner.strip_prefix("ancestor::")?.trim();
    if name.is_empty() || !name.chars().all(is_name_char) {
        return None;
    }
    let after = expr[inner_end + 1..].trim_start();
    let (op, rest) = if let Some(r) = after.strip_prefix(">=") {
        (Op::Ge, r)
    } else if let Some(r) = after.strip_prefix("<=") {
        (Op::Le, r)
    } else if let Some(r) = after.strip_prefix("!=") {
        (Op::Ne, r)
    } else if let Some(r) = after.strip_prefix('>') {
        (Op::Gt, r)
    } else if let Some(r) = after.strip_prefix('<') {
        (Op::Lt, r)
    } else if let Some(r) = after.strip_prefix('=') {
        (Op::Eq, r)
    } else {
        return None;
    };
    let n_str = rest.trim();
    let n: u32 = n_str.parse().ok()?;
    Some((name, op, n))
}

#[derive(Debug, Clone, Copy)]
enum Op {
    Eq,
    Ne,
    Gt,
    Ge,
    Lt,
    Le,
}

fn apply_op(actual: u32, op: Op, expected: u32) -> bool {
    match op {
        Op::Eq => actual == expected,
        Op::Ne => actual != expected,
        Op::Gt => actual > expected,
        Op::Ge => actual >= expected,
        Op::Lt => actual < expected,
        Op::Le => actual <= expected,
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn count_ancestors(ctx: &ElementContext, name: &str) -> u32 {
    ctx.ancestor_names.iter().filter(|a| a.eq_ignore_ascii_case(name)).count() as u32
}

fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == ':'
}

/// If `expr` is fully wrapped in one pair of matching parens (`(EXPR)` where
/// the opening paren matches the closing one at the very end), return the
/// inner text. Otherwise `None`. This is only meaningful for parenthesised
/// expressions — `count(...)` etc. are handled by their dedicated parsers.
fn strip_matching_parens(expr: &str) -> Option<&str> {
    let expr = expr.trim();
    if !expr.starts_with('(') || !expr.ends_with(')') {
        return None;
    }
    // Ensure the outer parens match — reject things like `(a) and (b)`.
    let inner = &expr[1..expr.len() - 1];
    let mut depth = 0i32;
    for (i, c) in inner.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth < 0 {
                    // Closed the outer paren early — not a whole-expr wrap.
                    return None;
                }
                // If we return to depth 0 before end, the outer parens
                // don't wrap the whole expression.
                if depth == -1 || (depth == 0 && i + 1 < inner.len()) {
                    return None;
                }
            }
            _ => {}
        }
    }
    if depth != 0 {
        return None;
    }
    Some(inner)
}

fn find_matching_paren(after_open: &str) -> Option<usize> {
    // `after_open` starts *after* the opening `(`. Return the byte offset of
    // the matching `)`.
    let mut depth = 1i32;
    for (i, c) in after_open.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

/// Split `expr` on `sep` at top level (paren depth 0, outside string
/// literals). Empty terms are skipped.
fn split_top_level<'a>(expr: &'a str, sep: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut in_squote = false;
    let mut in_dquote = false;
    let mut last = 0usize;
    let bytes = expr.as_bytes();
    let sep_bytes = sep.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        if in_squote {
            if c == b'\'' {
                in_squote = false;
            }
            i += 1;
            continue;
        }
        if in_dquote {
            if c == b'"' {
                in_dquote = false;
            }
            i += 1;
            continue;
        }
        match c {
            b'\'' => {
                in_squote = true;
                i += 1;
                continue;
            }
            b'"' => {
                in_dquote = true;
                i += 1;
                continue;
            }
            b'(' => {
                depth += 1;
                i += 1;
                continue;
            }
            b')' => {
                depth -= 1;
                i += 1;
                continue;
            }
            _ => {}
        }
        if depth == 0 && i + sep_bytes.len() <= bytes.len() && &bytes[i..i + sep_bytes.len()] == sep_bytes {
            let seg = &expr[last..i];
            if !seg.trim().is_empty() {
                out.push(seg);
            }
            last = i + sep_bytes.len();
            i = last;
            continue;
        }
        i += 1;
    }
    let tail = &expr[last..];
    if !tail.trim().is_empty() {
        out.push(tail);
    }
    out
}

#[cfg(test)]
mod tests {
    use indexmap::IndexMap;

    use super::*;

    fn ctx<'a>(element: &'a str, ancestors: &'a [String], attrs: &'a IndexMap<String, String>) -> ElementContext<'a> {
        ElementContext {
            element_name: element,
            attributes: attrs,
            ancestor_names: ancestors,
        }
    }

    fn attrs(pairs: &[(&str, &str)]) -> IndexMap<String, String> {
        let mut m = IndexMap::new();
        for (k, v) in pairs {
            m.insert(k.to_string(), v.to_string());
        }
        m
    }

    // --- primitive atoms ---------------------------------------------------

    #[test]
    fn none_predicate_matches() {
        let a = attrs(&[]);
        let c = ctx("head", &[], &a);
        assert!(evaluate(None, &c));
    }

    #[test]
    fn empty_predicate_matches() {
        let a = attrs(&[]);
        let c = ctx("head", &[], &a);
        assert!(evaluate(Some(""), &c));
        assert!(evaluate(Some("   "), &c));
    }

    #[test]
    fn attr_equals_value() {
        let a = attrs(&[("type", "chapter")]);
        let c = ctx("head", &[], &a);
        assert!(evaluate(Some("@type='chapter'"), &c));
        assert!(evaluate(Some("@type=\"chapter\""), &c));
        assert!(!evaluate(Some("@type='verse'"), &c));
    }

    #[test]
    fn attr_existence() {
        let a = attrs(&[("n", "1")]);
        let c = ctx("head", &[], &a);
        assert!(evaluate(Some("@n"), &c));
        assert!(!evaluate(Some("@type"), &c));
    }

    #[test]
    fn not_attr() {
        let a = attrs(&[("n", "1")]);
        let c = ctx("head", &[], &a);
        assert!(!evaluate(Some("not(@n)"), &c));
        assert!(evaluate(Some("not(@type)"), &c));
    }

    #[test]
    fn parent_axis() {
        let ancestors = vec!["body".to_string(), "div".to_string()];
        let a = attrs(&[]);
        let c = ctx("head", &ancestors, &a);
        assert!(evaluate(Some("parent::div"), &c));
        assert!(!evaluate(Some("parent::body"), &c));
        assert!(!evaluate(Some("parent::figure"), &c));
    }

    #[test]
    fn parent_axis_case_insensitive() {
        let ancestors = vec!["Body".to_string(), "DIV".to_string()];
        let a = attrs(&[]);
        let c = ctx("head", &ancestors, &a);
        assert!(evaluate(Some("parent::div"), &c));
    }

    #[test]
    fn ancestor_axis() {
        let ancestors = vec!["body".to_string(), "div".to_string(), "div".to_string()];
        let a = attrs(&[]);
        let c = ctx("head", &ancestors, &a);
        assert!(evaluate(Some("ancestor::div"), &c));
        assert!(evaluate(Some("ancestor::body"), &c));
        assert!(!evaluate(Some("ancestor::TEI"), &c));
    }

    #[test]
    fn count_ancestor_equality_and_comparisons() {
        let ancestors = vec!["body".to_string(), "div".to_string(), "div".to_string()];
        let a = attrs(&[]);
        let c = ctx("head", &ancestors, &a);
        assert!(evaluate(Some("count(ancestor::div) = 2"), &c));
        assert!(evaluate(Some("count(ancestor::div) >= 2"), &c));
        assert!(evaluate(Some("count(ancestor::div) > 1"), &c));
        assert!(evaluate(Some("count(ancestor::div) <= 2"), &c));
        assert!(evaluate(Some("count(ancestor::div) < 3"), &c));
        assert!(evaluate(Some("count(ancestor::div) != 3"), &c));
        assert!(!evaluate(Some("count(ancestor::div) = 3"), &c));
    }

    #[test]
    fn count_ancestor_value() {
        let ancestors = vec!["body".to_string(), "div".to_string(), "div".to_string()];
        let a = attrs(&[]);
        let c = ctx("head", &ancestors, &a);
        assert_eq!(evaluate_count_ancestor("count(ancestor::div)", &c), Some(2));
        assert_eq!(evaluate_count_ancestor("count(ancestor::body)", &c), Some(1));
        assert_eq!(evaluate_count_ancestor("count(ancestor::TEI)", &c), Some(0));
        assert_eq!(evaluate_count_ancestor("count(ancestor::)", &c), None);
        // Not just a count(...) call.
        assert_eq!(evaluate_count_ancestor("count(ancestor::div) + 1", &c), None);
    }

    // --- boolean composition ----------------------------------------------

    #[test]
    fn and_composition() {
        let ancestors = vec!["div".to_string()];
        let a = attrs(&[("type", "chapter")]);
        let c = ctx("head", &ancestors, &a);
        assert!(evaluate(Some("parent::div and @type='chapter'"), &c));
        assert!(!evaluate(Some("parent::div and @type='foo'"), &c));
    }

    #[test]
    fn or_composition() {
        let ancestors = vec!["figure".to_string()];
        let a = attrs(&[]);
        let c = ctx("head", &ancestors, &a);
        assert!(evaluate(Some("parent::div or parent::figure"), &c));
        assert!(!evaluate(Some("parent::div or parent::table"), &c));
    }

    #[test]
    fn not_around_axis_atom() {
        let ancestors = vec!["div".to_string()];
        let a = attrs(&[]);
        let c = ctx("head", &ancestors, &a);
        assert!(!evaluate(Some("not(parent::div)"), &c));
        assert!(evaluate(Some("not(parent::figure)"), &c));
    }

    #[test]
    fn parens_group_or() {
        // (a or b) and c
        let ancestors = vec!["figure".to_string()];
        let a = attrs(&[("type", "chapter")]);
        let c = ctx("head", &ancestors, &a);
        assert!(evaluate(Some("(parent::div or parent::figure) and @type='chapter'"), &c));
        assert!(!evaluate(Some("(parent::div or parent::table) and @type='chapter'"), &c));
    }

    // --- unrecognised / out-of-scope atoms --------------------------------

    #[test]
    fn parameters_returns_false() {
        let a = attrs(&[]);
        let c = ctx("head", &[], &a);
        assert!(!evaluate(Some("$parameters?header='short'"), &c));
    }

    #[test]
    fn unknown_atom_returns_false() {
        let a = attrs(&[]);
        let c = ctx("head", &[], &a);
        assert!(!evaluate(Some("contains(., 'foo')"), &c));
        assert!(!evaluate(Some("ancestor::div[@type='chapter']"), &c));
        assert!(!evaluate(Some("child::head"), &c));
    }

    #[test]
    fn unknown_atom_in_and_makes_whole_false() {
        let ancestors = vec!["div".to_string()];
        let a = attrs(&[]);
        let c = ctx("head", &ancestors, &a);
        // parent::div is true, but the contains() atom short-circuits to
        // false; `and` requires both.
        assert!(!evaluate(Some("parent::div and contains(., 'foo')"), &c));
    }

    // --- the exact teipublisher.odd <head> predicates ---------------------

    #[test]
    fn head_publisher_stock_predicates() {
        // Under <div> alone
        let ancestors1 = vec!["body".to_string(), "div".to_string()];
        let a = attrs(&[]);
        let c1 = ctx("head", &ancestors1, &a);
        assert!(evaluate(Some("parent::div"), &c1));
        assert_eq!(evaluate_count_ancestor("count(ancestor::div)", &c1), Some(1));

        // Under <div><div>
        let ancestors2 = vec!["body".to_string(), "div".to_string(), "div".to_string()];
        let c2 = ctx("head", &ancestors2, &a);
        assert!(evaluate(Some("parent::div"), &c2));
        assert_eq!(evaluate_count_ancestor("count(ancestor::div)", &c2), Some(2));

        // Under <figure>
        let ancestors3 = vec!["body".to_string(), "figure".to_string()];
        let c3 = ctx("head", &ancestors3, &a);
        assert!(evaluate(Some("parent::figure"), &c3));
        assert!(!evaluate(Some("parent::div"), &c3));
    }
}
