//! DOM-equivalence comparator with whitespace-significance carve-outs.
//!
//! The comparator gates the legacy-vs-IR golden corpus diff (display
//! cutover). It is **only** used in tests — never on the production
//! render path.
//!
//! ## Surface
//!
//! - [`compare`] takes two HTML strings and returns `Ok(())` on equivalence or `Err(Diff)` on
//!   divergence.
//! - [`Diff`] is structured: `path`, `expected`, `actual`, plus a pretty `Display` impl that
//!   renders 2 lines of context above and below the divergence.
//!
//! Never returns a `bool`. The comparator parses both HTML strings,
//! produces a normalized representation, and returns a structured
//! `Diff { path, expected, actual }` on mismatch.
//!
//! ## Normalization rules
//!
//! Normalization rules:
//!
//! 1. **Inter-tag whitespace** runs collapse to a single space, *except* inside any subtree where
//!    `xml:space="preserve"` is in effect (inherited from any ancestor).
//! 2. **Adjacent to milestone-class elements** (`lb`, `pb`, `cb`, `milestone`, `space`, `gap`,
//!    `fw`, `anchor`) inter-tag whitespace is preserved — verse / drama / transcription corpora
//!    rely on it.
//! 3. **Attribute order** is irrelevant within a tag. `scraper` sorts attributes on parse (without
//!    the `deterministic` feature), so this falls out for free; we still re-sort in our normalized
//!    representation for explicitness.
//! 4. **`class` and `data-behaviour`** token lists compare as sets.
//! 5. **Self-closing vs paired-empty** equivalent for any element with no children.
//! 6. **Non-whitespace text-node runs** compare byte-for-byte.
//!
//! ## Carve-outs (intentional non-normalization)
//!
//! - **Duplicate `id`** surfaces as a diff (the *count* differs; we do not "smart-merge").
//! - **Hidden whitespace in attribute values** (NBSP, etc.) is not collapsed — attribute values
//!   compare byte-for-byte.
//! - **Comments** and **processing instructions** are stripped (they are never semantically
//!   significant in our `tei-*` output and `process_unit` does not emit them).
//!
//! ## Path format
//!
//! `/html/body/tei-div[3]/tei-head` — element-name-only path
//! components, 1-indexed siblings. Index is omitted when there is
//! exactly one same-named sibling at that level (matches typical XPath
//! ergonomics).

// Shared test-support module: `mod support;` compiles this comparator into
// every integration-test crate that includes it, but only some of those
// crates call into it. Dead-code analysis is per-crate, so the unused
// portions would warn in the crates that pull the module in solely for the
// page-setup helper. This is test-only scaffolding, so silence it here.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::fmt;

use scraper::{ElementRef, Html, Node};

// ============================================================================
// Public API
// ============================================================================

/// Structured DOM divergence. Returned by [`compare`].
///
/// `path` points at the divergence; `expected` and `actual` are
/// short human-readable summaries (rendered in full by the [`Display`]
/// impl, which also surfaces 2 lines of context above/below).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diff {
    /// XPath-ish path to the divergence, e.g.
    /// `/html/body/tei-div[2]/tei-head`.
    pub path: String,
    /// Short summary of the expected node/value.
    pub expected: String,
    /// Short summary of the actual node/value.
    pub actual: String,
    /// Context lines around the divergence: `(above, focus, below)`.
    /// Up to 2 lines each side. The `focus` line is the divergence
    /// itself rendered once for each side (so the pretty formatter
    /// can label "expected:" / "actual:" blocks).
    pub context: DiffContext,
}

/// Context window around a divergence (2 lines above + focus + 2 lines below).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffContext {
    /// Lines above the divergence, oldest first. May be `< 2` near
    /// the start of the tree.
    pub expected_above: Vec<String>,
    /// The diverging line on the expected side.
    pub expected_focus: String,
    /// Lines below the divergence on the expected side.
    pub expected_below: Vec<String>,
    /// Lines above the divergence on the actual side.
    pub actual_above: Vec<String>,
    /// The diverging line on the actual side.
    pub actual_focus: String,
    /// Lines below the divergence on the actual side.
    pub actual_below: Vec<String>,
}

/// Compare two HTML strings under the normalization rules described in
/// the module docs.
///
/// `Ok(())` on equivalence, `Err(Diff)` on the first divergence.
#[allow(clippy::result_large_err)]
pub fn compare(expected: &str, actual: &str) -> Result<(), Diff> {
    let exp_norm = parse_and_normalize(expected);
    let act_norm = parse_and_normalize(actual);
    let exp_lines = render_lines(&exp_norm);
    let act_lines = render_lines(&act_norm);
    diff_nodes(&exp_norm, &act_norm, "", &exp_lines, &act_lines)
}

// ============================================================================
// Normalized representation
// ============================================================================

/// Normalized DOM node. We strip comments and processing instructions
/// at parse time and merge adjacent text nodes into a single string.
#[derive(Debug, Clone, PartialEq, Eq)]
enum NNode {
    Element(NElement),
    Text(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct NElement {
    name: String,
    /// Attributes as a BTreeMap so the `Eq` comparison ignores source
    /// order. (scraper already sorts on parse, but we re-sort to make
    /// the contract explicit.)
    attrs: BTreeMap<String, AttrValue>,
    children: Vec<NNode>,
    /// Tracked for the `xml:space="preserve"` inheritance rule (1)
    /// during normalization. The flag is set on every descendant
    /// inside a `preserve` subtree.
    in_preserve: bool,
}

/// Attribute value representation. `class` and `data-behaviour`
/// collapse to a sorted token *set*; all others are kept byte-exact
/// (NBSP-in-attr detection rule).
#[derive(Debug, Clone, PartialEq, Eq)]
enum AttrValue {
    /// Sorted-deduplicated set of tokens (whitespace-split).
    TokenSet(Vec<String>),
    /// Byte-exact value.
    Exact(String),
}

/// Milestone-class elements (rule 2). Inter-tag whitespace adjacent
/// to one of these is preserved.
const MILESTONES: &[&str] = &[
    "lb",
    "pb",
    "cb",
    "milestone",
    "space",
    "gap",
    "fw",
    "anchor",
    // The `tei-*` mirrors — our prototype renders TEI elements as
    // `tei-{name}` custom elements (CLAUDE.md "the render contract"). Adjacency must work
    // on either spelling so that legacy HTML and IR-rendered HTML
    // compare under the same carve-out.
    "tei-lb",
    "tei-pb",
    "tei-cb",
    "tei-milestone",
    "tei-space",
    "tei-gap",
    "tei-fw",
    "tei-anchor",
];

/// Attributes whose values are tokenized into sets (rule 4).
const TOKEN_SET_ATTRS: &[&str] = &["class", "data-behaviour"];

// ============================================================================
// Parse + normalize
// ============================================================================

fn parse_and_normalize(html: &str) -> NNode {
    let doc = Html::parse_document(html);
    let root = doc.root_element();
    build_nnode_element(root, /* in_preserve= */ false)
}

fn build_nnode_element(elt: ElementRef<'_>, parent_in_preserve: bool) -> NNode {
    let value = elt.value();
    let name = value.name().to_string();

    // `xml:space` may be on this element OR inherited.
    let in_preserve = parent_in_preserve || elt.attr("xml:space").map(|v| v == "preserve").unwrap_or(false);

    // Attributes.
    let mut attrs = BTreeMap::new();
    for (k, v) in value.attrs() {
        if TOKEN_SET_ATTRS.contains(&k) {
            let mut tokens: Vec<String> = v.split_whitespace().map(|s| s.to_string()).collect();
            tokens.sort();
            tokens.dedup();
            attrs.insert(k.to_string(), AttrValue::TokenSet(tokens));
        } else {
            attrs.insert(k.to_string(), AttrValue::Exact(v.to_string()));
        }
    }

    // Children: walk node-by-node, merge adjacent text, strip comments
    // and processing instructions, apply whitespace rules.
    let mut raw_children: Vec<NodeRaw> = Vec::new();
    for child in elt.children() {
        match child.value() {
            Node::Element(_) => {
                let child_ref = ElementRef::wrap(child).expect("element");
                raw_children.push(NodeRaw::Element {
                    nnode: build_nnode_element(child_ref, in_preserve),
                    name: child_ref.value().name().to_string(),
                });
            }
            Node::Text(t) => {
                raw_children.push(NodeRaw::Text(t.text.to_string()));
            }
            // Strip comments and PIs (documented carve-out).
            Node::Comment(_) | Node::ProcessingInstruction(_) => {}
            // Document / fragment / doctype shouldn't appear as
            // children of an element, but if they do, ignore.
            _ => {}
        }
    }

    let children = collapse_text_runs(raw_children, in_preserve);

    NNode::Element(NElement { name, attrs, children, in_preserve })
}

/// Intermediate child representation that keeps element names
/// available for the milestone-adjacency check during text-run
/// collapsing.
enum NodeRaw {
    Element { nnode: NNode, name: String },
    Text(String),
}

/// Apply rules 1 + 2:
/// - Outside `xml:space="preserve"` AND not adjacent to a milestone: collapse pure-whitespace text
///   to a single space, OR drop entirely if both neighbours are elements.
/// - Inside `preserve` OR adjacent to a milestone: keep the text byte-for-byte.
fn collapse_text_runs(raw: Vec<NodeRaw>, in_preserve: bool) -> Vec<NNode> {
    // Pre-compute the per-position milestone mask. After this, `raw`
    // can be consumed by value in the main loop without aliasing.
    let milestone_mask: Vec<bool> = raw
        .iter()
        .map(|item| match item {
            NodeRaw::Element { name, .. } => MILESTONES.contains(&name.as_str()),
            NodeRaw::Text(_) => false,
        })
        .collect();
    let is_milestone = |i: Option<usize>| -> bool {
        match i {
            Some(i) if i < milestone_mask.len() => milestone_mask[i],
            _ => false,
        }
    };

    let mut out: Vec<NNode> = Vec::with_capacity(raw.len());
    // Merge adjacent text nodes in a small accumulator so a sequence
    // of `Text("  ") Text("hi")` becomes one text node before we
    // decide whether to collapse it.
    let mut text_acc: Option<(usize, String)> = None; // (start_index, accumulated)
    for (idx, item) in raw.into_iter().enumerate() {
        match item {
            NodeRaw::Text(t) => {
                let start = text_acc.as_ref().map(|(s, _)| *s).unwrap_or(idx);
                let mut acc = text_acc.take().map(|(_, a)| a).unwrap_or_default();
                acc.push_str(&t);
                text_acc = Some((start, acc));
            }
            NodeRaw::Element { nnode, .. } => {
                // Flush accumulated text first.
                if let Some((start, acc)) = text_acc.take() {
                    let prev_idx = if start == 0 { None } else { Some(start - 1) };
                    push_normalized_text(&mut out, acc, in_preserve, is_milestone(prev_idx), is_milestone(Some(idx)));
                }
                out.push(nnode);
            }
        }
    }
    // Trailing text run.
    if let Some((start, acc)) = text_acc.take() {
        let prev_idx = if start == 0 { None } else { Some(start - 1) };
        push_normalized_text(&mut out, acc, in_preserve, is_milestone(prev_idx), false);
    }

    out
}

/// Append `acc` to `out`, applying rules 1 + 2.
fn push_normalized_text(
    out: &mut Vec<NNode>,
    acc: String,
    in_preserve: bool,
    prev_is_milestone: bool,
    next_is_milestone: bool,
) {
    if acc.is_empty() {
        return;
    }
    // `preserve` OR adjacent to milestone → byte-exact.
    if in_preserve || prev_is_milestone || next_is_milestone {
        out.push(NNode::Text(acc));
        return;
    }
    // Otherwise collapse whitespace.
    let all_ws = acc.chars().all(|c| c.is_ascii_whitespace());
    if all_ws {
        // Pure inter-tag whitespace: drop entirely if both neighbours
        // are elements (i.e. there is at least one element neighbour
        // already in `out` and we expect another to come). To keep the
        // logic simple and conservative, we drop it always when out is
        // non-empty and the last item is an element — pure leading/
        // trailing whitespace becomes a single space.
        if matches!(out.last(), Some(NNode::Element(_))) {
            // Will become a single space only if a non-element follows;
            // for the simple "between two elements" case we drop. We
            // pre-emptively drop here; a following text run will be
            // visible. Net effect: `<a/> <b/>` and `<a/>  <b/>`
            // compare equal, which matches the rule.
            return;
        }
        // Leading whitespace before any element — drop too (no
        // semantic content).
        return;
    }
    // Mixed text + whitespace: collapse runs of whitespace into a
    // single space, trim leading/trailing whitespace.
    let collapsed = collapse_internal_whitespace(&acc);
    if !collapsed.is_empty() {
        out.push(NNode::Text(collapsed));
    }
}

fn collapse_internal_whitespace(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_ws = false;
    for c in s.chars() {
        if c.is_ascii_whitespace() {
            if !in_ws {
                out.push(' ');
                in_ws = true;
            }
        } else {
            out.push(c);
            in_ws = false;
        }
    }
    // Trim leading/trailing single spaces produced by the collapse.
    out.trim().to_string()
}

// ============================================================================
// Recursive diff
// ============================================================================

#[allow(clippy::result_large_err)]
fn diff_nodes(
    expected: &NNode,
    actual: &NNode,
    path: &str,
    exp_lines: &[String],
    act_lines: &[String],
) -> Result<(), Diff> {
    match (expected, actual) {
        (NNode::Element(e), NNode::Element(a)) => diff_elements(e, a, path, exp_lines, act_lines),
        (NNode::Text(e), NNode::Text(a)) => {
            if e == a {
                Ok(())
            } else {
                Err(make_diff(
                    path,
                    format!("text {:?}", e),
                    format!("text {:?}", a),
                    exp_lines,
                    act_lines,
                ))
            }
        }
        (NNode::Element(e), NNode::Text(a)) => Err(make_diff(
            path,
            format!("element <{}>", e.name),
            format!("text {:?}", a),
            exp_lines,
            act_lines,
        )),
        (NNode::Text(e), NNode::Element(a)) => Err(make_diff(
            path,
            format!("text {:?}", e),
            format!("element <{}>", a.name),
            exp_lines,
            act_lines,
        )),
    }
}

#[allow(clippy::result_large_err)]
fn diff_elements(
    expected: &NElement,
    actual: &NElement,
    parent_path: &str,
    exp_lines: &[String],
    act_lines: &[String],
) -> Result<(), Diff> {
    let path = format!("{parent_path}/{}", expected.name);
    if expected.name != actual.name {
        return Err(make_diff(
            &path,
            format!("<{}>", expected.name),
            format!("<{}>", actual.name),
            exp_lines,
            act_lines,
        ));
    }
    if expected.attrs != actual.attrs {
        // Find the first differing attribute key for a more useful summary.
        let differing_key = expected
            .attrs
            .iter()
            .find(|(k, v)| actual.attrs.get(*k) != Some(*v))
            .map(|(k, _)| k.clone())
            .or_else(|| {
                actual
                    .attrs
                    .iter()
                    .find(|(k, _)| !expected.attrs.contains_key(*k))
                    .map(|(k, _)| k.clone())
            })
            .unwrap_or_else(|| "<attr>".to_string());
        return Err(make_diff(
            &path,
            format!(
                "attr {differing_key}={:?}",
                expected
                    .attrs
                    .get(&differing_key)
                    .map(format_attr_value)
                    .unwrap_or_else(|| "<absent>".into())
            ),
            format!(
                "attr {differing_key}={:?}",
                actual
                    .attrs
                    .get(&differing_key)
                    .map(format_attr_value)
                    .unwrap_or_else(|| "<absent>".into())
            ),
            exp_lines,
            act_lines,
        ));
    }
    if expected.children.len() != actual.children.len() {
        return Err(make_diff(
            &path,
            format!("{} children", expected.children.len()),
            format!("{} children", actual.children.len()),
            exp_lines,
            act_lines,
        ));
    }
    // Sibling indexing: 1-indexed, name-qualified, omit the index
    // when there's exactly one same-named sibling.
    let counts = sibling_counts(&expected.children);
    let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
    for (i, (e_child, a_child)) in expected.children.iter().zip(&actual.children).enumerate() {
        let child_path = match (e_child, a_child) {
            (NNode::Element(e), _) => {
                let n = seen.entry(e.name.as_str()).or_insert(0);
                *n += 1;
                if counts.get(e.name.as_str()).copied().unwrap_or(0) > 1 {
                    format!("{path}/{}[{}]", e.name, n)
                } else {
                    format!("{path}/{}", e.name)
                }
            }
            (NNode::Text(_), _) => format!("{path}/text()[{}]", i + 1),
        };
        diff_nodes(e_child, a_child, &child_path, exp_lines, act_lines)?;
    }
    Ok(())
}

fn sibling_counts(children: &[NNode]) -> BTreeMap<&str, usize> {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for c in children {
        if let NNode::Element(e) = c {
            *counts.entry(e.name.as_str()).or_insert(0) += 1;
        }
    }
    counts
}

fn format_attr_value(v: &AttrValue) -> String {
    match v {
        AttrValue::Exact(s) => s.clone(),
        AttrValue::TokenSet(tokens) => format!("{{{}}}", tokens.join(" ")),
    }
}

// ============================================================================
// Line rendering for context window
// ============================================================================

/// Render the normalized tree as a flat list of lines. Used to build
/// the 2-lines-of-context window around a divergence. The lines are
/// `<tag …>`, `</tag>`, and `text: "…"` entries — they're not actual
/// HTML, just human-readable summaries.
fn render_lines(root: &NNode) -> Vec<String> {
    let mut lines = Vec::new();
    render_node_lines(root, 0, &mut lines);
    lines
}

fn render_node_lines(node: &NNode, depth: usize, out: &mut Vec<String>) {
    let indent = "  ".repeat(depth);
    match node {
        NNode::Element(e) => {
            let attrs_str = if e.attrs.is_empty() {
                String::new()
            } else {
                let parts: Vec<String> =
                    e.attrs.iter().map(|(k, v)| format!("{k}={:?}", format_attr_value(v))).collect();
                format!(" {}", parts.join(" "))
            };
            if e.children.is_empty() {
                out.push(format!("{indent}<{name}{attrs_str}/>", name = e.name));
            } else {
                out.push(format!("{indent}<{name}{attrs_str}>", name = e.name));
                for c in &e.children {
                    render_node_lines(c, depth + 1, out);
                }
                out.push(format!("{indent}</{name}>", name = e.name));
            }
        }
        NNode::Text(t) => {
            out.push(format!("{indent}text: {:?}", t));
        }
    }
}

fn make_diff(
    path: &str,
    expected_summary: String,
    actual_summary: String,
    exp_lines: &[String],
    act_lines: &[String],
) -> Diff {
    // Find the first line in each rendering that matches the summary.
    // Falls back to the line at index 0 if not found.
    let exp_idx = find_line_for_summary(exp_lines, &expected_summary).unwrap_or(0);
    let act_idx = find_line_for_summary(act_lines, &actual_summary).unwrap_or(0);
    let exp_ctx = context_window(exp_lines, exp_idx);
    let act_ctx = context_window(act_lines, act_idx);
    Diff {
        path: path.to_string(),
        expected: expected_summary,
        actual: actual_summary,
        context: DiffContext {
            expected_above: exp_ctx.0,
            expected_focus: exp_ctx.1,
            expected_below: exp_ctx.2,
            actual_above: act_ctx.0,
            actual_focus: act_ctx.1,
            actual_below: act_ctx.2,
        },
    }
}

fn find_line_for_summary(lines: &[String], summary: &str) -> Option<usize> {
    // Heuristic: match any line that contains a salient fragment.
    let token = summary
        .split_whitespace()
        .next()
        .unwrap_or(summary)
        .trim_start_matches('<')
        .trim_end_matches('>');
    lines.iter().position(|l| l.contains(token))
}

fn context_window(lines: &[String], focus: usize) -> (Vec<String>, String, Vec<String>) {
    let above_start = focus.saturating_sub(2);
    let above: Vec<String> = lines[above_start..focus].to_vec();
    let focus_line = lines.get(focus).cloned().unwrap_or_else(|| "<no line>".to_string());
    let below_end = (focus + 3).min(lines.len());
    let below: Vec<String> = if focus + 1 < lines.len() {
        lines[focus + 1..below_end].to_vec()
    } else {
        Vec::new()
    };
    (above, focus_line, below)
}

// ============================================================================
// Display
// ============================================================================

impl fmt::Display for Diff {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "DOM divergence at {}:", self.path)?;
        writeln!(f, "  expected: {}", self.expected)?;
        for l in &self.context.expected_above {
            writeln!(f, "    {l}")?;
        }
        writeln!(f, "  > {}", self.context.expected_focus)?;
        for l in &self.context.expected_below {
            writeln!(f, "    {l}")?;
        }
        writeln!(f, "  actual: {}", self.actual)?;
        for l in &self.context.actual_above {
            writeln!(f, "    {l}")?;
        }
        writeln!(f, "  > {}", self.context.actual_focus)?;
        for l in &self.context.actual_below {
            writeln!(f, "    {l}")?;
        }
        Ok(())
    }
}

impl std::error::Error for Diff {}
