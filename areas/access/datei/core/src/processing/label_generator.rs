//! Label generator evaluator.
//!
//! Pure function that turns a [`LabelGenerator`] configuration and an
//! [`EvalContext`] describing the target node(s) into a rendered
//! `String`.
//!
//! ## Design contract
//!
//! - **Pure.** No I/O, no database access, no logging side effects. All context (attributes on the
//!   in-scope node, descendant occurrences by name) is supplied by the caller.
//! - **No render-time XML.** The IR (`AttrView` — a map of `attribute-name → value`) is the sole
//!   source of node data. Per CLAUDE.md, source XML is never re-read at render time.
//! - **Regex is the sole normalisation primitive.** `AttrRegex::Sub` with pattern `^0+` and empty
//!   replacement strips leading zeros. Two modes are supported: `Match` extracts a substring
//!   (preferring group 1, then the full match); `Sub` substitutes every non-overlapping match using
//!   the `regex` crate's replacement template syntax (`$1`, `$name`, `${name}`).
//! - **Regex compilation is amortised per call to [`evaluate`].** The evaluator walks `gen.parts`
//!   once to build a small `HashMap<&str, Regex>` keyed by pattern string, then reuses each
//!   compiled `Regex` for every part that shares a pattern. This matters because `evaluate` runs
//!   per-node in the hot render path (`src/viewer/render.rs`) and per-chunk in the chunk-label path
//!   (`src/ir/chunk_label.rs`).
//! - **Ancestors are supplied too.** A `Target::Ancestor` part reads [`EvalContext::ancestors`]:
//!   per lower-cased element name, the enclosing elements nearest first, each with its attributes,
//!   text and the elements inside it. The evaluator only picks among them; the caller decides which
//!   ancestor names to fetch.
//! - **Missing attribute → empty string.** Both `Value` and `Name` modes yield `""` for a missing
//!   attribute, folded into the concatenation.
//! - **Counter parts** evaluate to the 1-based ordinal of the in-scope element among its siblings
//!   of the same tag name within the current chunk. If `EvalContext::counter` is `None`, counter
//!   parts contribute the empty string (same fallback rule as missing attributes).
//! - **Regex failure modes.** A regex that fails to compile yields the empty string for that part
//!   (defensive — configuration UI should validate at save time via `validate_label_generator`;
//!   this is the runtime fallback). A `Match` pattern that compiles but does not match yields empty
//!   string. A `Sub` pattern that compiles but does not match returns the input value unchanged.
//!
//! ## Scope
//!
//! This module owns only the evaluator. The chunk-select rewrite
//! (§5.4) and value-variant rendering (§5.5) invoke `evaluate` with
//! an appropriately-populated [`EvalContext`]; they own the
//! responsibility of picking the correct node and resolving
//! descendant occurrences before calling this function.
//!
//! Building the `EvalContext` from the IR is intentionally NOT this
//! module's job — that lives with the caller so the evaluator stays
//! stateless and can be exercised in isolation with pure table-
//! driven tests (see `tests/label_generator_eval.rs`).

use std::collections::HashMap;
use std::sync::Arc;

use regex::Regex;

use crate::config::{
    AncestorOccurrence, AttrMode, AttrRegex, DescendantStep, LabelGenerator, LabelPart, Occurrence, Target,
};
use crate::ir::types::{SlotPickerAttribute, SlotPickerAttributeOp};

/// Error type produced by [`validate_label_generator`]. Wraps the
/// offending `AttributeRef` index and the underlying regex parse
/// error message so handlers can surface a specific, actionable
/// error to the client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LabelGeneratorValidationError {
    /// 0-based index of the offending `LabelPart` in
    /// `LabelGenerator.parts`.
    pub part_index: usize,
    /// Which pattern failed — `"match"` or `"sub"`.
    pub mode: &'static str,
    /// The `regex-syntax` parse error message.
    pub message: String,
}

impl std::fmt::Display for LabelGeneratorValidationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "label_generator part #{} ({} regex): {}",
            self.part_index, self.mode, self.message
        )
    }
}

impl std::error::Error for LabelGeneratorValidationError {}

/// Read-only view over one node's attributes as needed by the
/// evaluator. Callers construct this from the IR.
///
/// The map is keyed by attribute name exactly as it appears in the
/// TEI source (e.g. `n`, `xml:id`). Values are the raw string
/// values. A missing key means the node does not carry that
/// attribute.
pub type AttrView = HashMap<String, String>;

/// Ordered set of descendant nodes matching a given element name,
/// used to resolve an [`Occurrence`] selector. The slice is expected
/// to be in document order.
pub type DescendantAttrs = Vec<AttrView>;

/// One ancestor of the in-scope node as a [`Target::Ancestor`] reads it:
/// its attributes and text, and the elements inside it. It carries no
/// ancestors of its own.
#[derive(Debug, Clone, Default)]
pub struct AncestorContext {
    /// Attributes on the ancestor.
    pub attrs: AttrView,
    /// Text of the ancestor, shaped like [`EvalContext::in_scope_text`].
    pub text: Option<String>,
    /// Elements inside the ancestor at any depth, keyed by lower-cased
    /// element name, each list in document order.
    pub descendants: HashMap<String, DescendantAttrs>,
    /// Text of those elements, keyed by lower-cased element name and
    /// index-aligned with [`descendants`](Self::descendants).
    pub descendant_text: HashMap<String, Vec<String>>,
}

/// Everything the evaluator needs to know about the current node
/// scope. Constructed by the caller from the IR.
#[derive(Debug, Clone, Default)]
pub struct EvalContext {
    /// Attributes on the node currently "in scope" (the chunk split-
    /// root for chunk-labels, or the matched value-variant node for
    /// value-variant labels).
    pub in_scope: AttrView,

    /// Lowercased element name of the in-scope node (e.g. `pb`), when
    /// known. Drives auto-routing: a `Target::ElementByOccurrence`
    /// part whose `name` matches this is resolved against the in-scope
    /// node PREPENDED to any same-named descendants (document order),
    /// so "split at `<pb>`, label with element `pb` + attr `n`" reaches
    /// the split node's own `@n` instead of the next descendant `<pb>`.
    /// `None` for value-variant evaluation (no split root concept).
    pub in_scope_element_name: Option<String>,

    /// Descendant occurrences, keyed by lower-cased element name. Each value is
    /// the ordered list of that element's occurrences within the
    /// current scope. Missing keys are treated as empty lists —
    /// which for a `First` / `Last` / `Nth` selector translates to
    /// "not found" and thus an empty label part.
    pub descendants: HashMap<String, DescendantAttrs>,

    /// Text of the in-scope node: whitespace collapsed and trimmed,
    /// spaced per the view's whitespace rules. `None` when the caller did not
    /// compute it; an [`ElementText`](crate::config::LabelPart::ElementText)
    /// part with an `InScope` target then contributes the empty
    /// string. Kept parallel to [`in_scope`](Self::in_scope) rather
    /// than folded into the attr map so the attribute-only callers
    /// (value-variant labels) need not fetch text they never use.
    pub in_scope_text: Option<String>,

    /// Text of descendant occurrences (whitespace collapsed and trimmed,
    /// spaced per the view's whitespace rules), keyed by lower-cased element
    /// name and index-aligned with [`descendants`](Self::descendants) (same
    /// document order). Parallel to `descendants` for the same reason
    /// `in_scope_text` is parallel to `in_scope`. A missing key or a
    /// short list yields the empty string for the selected occurrence.
    pub descendant_text: HashMap<String, Vec<String>>,

    /// How deeply each descendant occurrence sits below the scope
    /// root, keyed by lower-cased element name and index-aligned with
    /// [`descendants`](Self::descendants). Parallel to it for the same
    /// reason `descendant_text` is: the attribute-only callers need
    /// not compute a depth they never select on.
    ///
    /// A missing key or a short list leaves that occurrence's depth
    /// *unknown*, and unknown matches no `FirstAtDepth` at all — not
    /// even `depth: 0`. A caller that does not populate this therefore
    /// never satisfies a depth selector, rather than satisfying it
    /// wrongly: folding unknown to 0 would make `depth: 0` select the
    /// first entry, which is `First` under another name.
    pub descendant_depth: HashMap<String, Vec<u32>>,

    /// 1-based ordinal of the in-scope element among sibling
    /// elements of the same lowercased tag name within the current
    /// chunk. `None` means "counter is not defined in this context"
    /// (e.g. a chunk-label evaluation where the chunk-root counter
    /// is not computed); counter parts evaluate to empty string in
    /// that case. See the module docs for the counter semantics.
    pub counter: Option<u32>,

    /// The in-scope node's ancestors, keyed by lower-cased element name,
    /// each list nearest first. A missing key means no such ancestor, and
    /// a [`Target::Ancestor`] part on it contributes the empty string.
    pub ancestors: HashMap<String, Vec<Arc<AncestorContext>>>,
}

impl EvalContext {
    /// Construct a context that has only an in-scope node — the
    /// common case for value-variant evaluation, where no descendant
    /// selectors are ever used.
    pub fn from_in_scope(attrs: AttrView) -> Self {
        Self {
            in_scope: attrs,
            in_scope_element_name: None,
            descendants: HashMap::new(),
            in_scope_text: None,
            descendant_text: HashMap::new(),
            descendant_depth: HashMap::new(),
            counter: None,
            ancestors: HashMap::new(),
        }
    }
}

/// Per-evaluation regex cache. Keyed by the raw pattern string so
/// parts that share a pattern (common when the same normalisation
/// is applied to sibling attribute refs) only pay the compilation
/// cost once per call.
///
/// A `None` value means "we saw this pattern already and it did not
/// compile"; storing the negative result avoids re-parsing an
/// invalid pattern for every subsequent part that references it.
pub type RegexCache = HashMap<String, Option<Regex>>;

/// Evaluate a [`LabelGenerator`] against a context, returning the
/// concatenated label.
///
/// Empty parts (missing attribute, non-matching regex, no-such-
/// occurrence) contribute the empty string and are folded silently
/// into the concatenation.
pub fn evaluate(gen: &LabelGenerator, ctx: &EvalContext) -> String {
    evaluate_with(gen, ctx, &mut RegexCache::new())
}

/// [`evaluate`] compiling its regex patterns into `cache`, so callers
/// evaluating many generators share one compilation per pattern.
pub fn evaluate_with(gen: &LabelGenerator, ctx: &EvalContext, cache: &mut RegexCache) -> String {
    let mut out = String::new();
    for part in &gen.parts {
        out.push_str(&eval_label_part_piece(part, ctx, cache));
    }
    out
}

/// Evaluate a single [`LabelPart`] against a context and return its
/// string piece.
///
/// The label-generator entry point [`evaluate`] concatenates one call
/// per part; the sort-key evaluator ([`crate::processing::sort_key`])
/// invokes this once per key via [`SortKey::as_label_part`] so both
/// paths share the same target/regex/occurrence semantics
/// bit-for-bit.
pub fn eval_label_part_piece(part: &LabelPart, ctx: &EvalContext, cache: &mut RegexCache) -> String {
    match part {
        LabelPart::Text { value } => value.clone(),
        LabelPart::AttributeRef { target, attribute, mode, regex } => {
            eval_attribute_ref(target, attribute, *mode, regex.as_ref(), ctx, cache)
        }
        LabelPart::ElementText { target, regex } => eval_element_text(target, regex.as_ref(), ctx, cache),
        LabelPart::Counter => ctx.counter.map(|n| n.to_string()).unwrap_or_default(),
    }
}

/// Look up or compile the regex for `pattern`. Returns `None` when
/// the pattern fails to compile; this is the runtime fallback for a
/// payload that snuck past `validate_label_generator`.
fn get_regex<'c>(cache: &'c mut RegexCache, pattern: &str) -> Option<&'c Regex> {
    if !cache.contains_key(pattern) {
        cache.insert(pattern.to_string(), Regex::new(pattern).ok());
    }
    cache.get(pattern).and_then(|slot| slot.as_ref())
}

/// Evaluate a single `AttributeRef` part.
fn eval_attribute_ref(
    target: &Target,
    attribute: &str,
    mode: AttrMode,
    regex: Option<&AttrRegex>,
    ctx: &EvalContext,
    cache: &mut RegexCache,
) -> String {
    // 1. Resolve the target attribute view. `InScope` reads the in-scope node directly;
    //    `ElementByOccurrence` resolves against the effective (auto-routed) occurrence list, which
    //    prepends the in-scope node when its element name matches (see `effective_occurrences`).
    let owned_attrs;
    let attrs: Option<&AttrView> = match target {
        Target::InScope => Some(&ctx.in_scope),
        Target::ElementByOccurrence { name, occurrence } => {
            let (list, _, depths) = effective_occurrences(ctx, name);
            owned_attrs = list;
            pick_occurrence_index(&owned_attrs, &depths, occurrence).map(|i| owned_attrs[i])
        }
        Target::Ancestor { name, occurrence, then } => {
            resolve_ancestor(ctx, name, occurrence, then.as_ref()).map(|r| r.attrs)
        }
    };

    let Some(attrs) = attrs else {
        return String::new();
    };

    // 2. In `Name` mode we only need to check presence — no regex is applied (`mode` selects
    //    between value and name; the regex transform only makes sense on the value).
    if matches!(mode, AttrMode::Name) {
        return if attrs.contains_key(attribute) {
            attribute.to_string()
        } else {
            String::new()
        };
    }

    // 3. `Value` mode: fetch the raw value and apply the regex if one is configured.
    let raw = match attrs.get(attribute) {
        Some(v) => v.as_str(),
        None => return String::new(),
    };

    match regex {
        None => raw.to_string(),
        Some(AttrRegex::Match { pattern }) => apply_match(raw, pattern, cache),
        Some(AttrRegex::Sub { pattern, replacement }) => apply_sub(raw, pattern, replacement, cache),
    }
}

/// Apply an optional [`AttrRegex`] transform to a raw attribute value —
/// the crate's single regex-normalisation primitive, shared by every
/// consumer that turns a stored attribute into display text.
///
/// `None` passes the value through; `Match` extracts (group 1, else the
/// full match); `Sub` substitutes. An uncompilable pattern or a
/// non-matching `Match` yields the empty string.
/// The caller owns `cache` so a pattern compiles once across a run of
/// values rather than once per value — the same reason [`evaluate`]
/// threads one through its parts. A caller with a single value can pass
/// a fresh map.
pub fn apply_attr_regex(raw: &str, regex: Option<&AttrRegex>, cache: &mut RegexCache) -> String {
    match regex {
        None => raw.to_string(),
        Some(AttrRegex::Match { pattern }) => apply_match(raw, pattern, cache),
        Some(AttrRegex::Sub { pattern, replacement }) => apply_sub(raw, pattern, replacement, cache),
    }
}

/// Match mode: return group 1 if present, else full match, else
/// empty string.
///
/// An uncompilable pattern also returns empty string — the runtime
/// fallback for a payload that snuck past `validate_label_generator`.
fn apply_match(input: &str, pattern: &str, cache: &mut RegexCache) -> String {
    let Some(re) = get_regex(cache, pattern) else {
        return String::new();
    };
    let Some(caps) = re.captures(input) else {
        return String::new();
    };
    if let Some(g1) = caps.get(1) {
        return g1.as_str().to_string();
    }
    caps.get(0).map(|m| m.as_str().to_string()).unwrap_or_default()
}

/// Sub mode: run `Regex::replace_all` with the given replacement
/// template. Non-matching input passes through unchanged — this is
/// exactly what makes SUB useful for "strip leading zeros" style
/// normalisations (`^0+` → `""` on `"007"` gives `"7"`, on `"abc"`
/// gives `"abc"`).
///
/// An uncompilable pattern returns empty string.
fn apply_sub(input: &str, pattern: &str, replacement: &str, cache: &mut RegexCache) -> String {
    let Some(re) = get_regex(cache, pattern) else {
        return String::new();
    };
    re.replace_all(input, replacement).into_owned()
}

/// Save-time validation: reject a `LabelGenerator` whose regex
/// patterns fail to compile. Called by the handlers before
/// persisting so users get an actionable error at save time rather
/// than a silently-empty label at render time.
///
/// Walks the parts in order; returns the first offending part with
/// its index and the underlying `regex-syntax` parse error. Only
/// pattern compilation is checked — replacement templates are
/// validated implicitly by `replace_all` at runtime and passing
/// them here would require a separate parser.
pub fn validate_label_generator(gen: &LabelGenerator) -> Result<(), LabelGeneratorValidationError> {
    for (idx, part) in gen.parts.iter().enumerate() {
        let regex = match part {
            LabelPart::AttributeRef { regex, .. } => regex,
            LabelPart::ElementText { regex, .. } => regex,
            _ => continue,
        };
        let Some(kind) = regex else { continue };
        match kind {
            AttrRegex::Match { pattern } => {
                if let Err(err) = Regex::new(pattern) {
                    return Err(LabelGeneratorValidationError {
                        part_index: idx,
                        mode: "match",
                        message: err.to_string(),
                    });
                }
            }
            AttrRegex::Sub { pattern, .. } => {
                if let Err(err) = Regex::new(pattern) {
                    return Err(LabelGeneratorValidationError {
                        part_index: idx,
                        mode: "sub",
                        message: err.to_string(),
                    });
                }
            }
        }
    }
    Ok(())
}

/// Evaluate a single `ElementText` part: resolve the target node's
/// text run and apply the optional regex transform.
fn eval_element_text(target: &Target, regex: Option<&AttrRegex>, ctx: &EvalContext, cache: &mut RegexCache) -> String {
    // Resolve the target text run. `ElementByOccurrence` uses the
    // effective (auto-routed) occurrence list so the attr list (the
    // authority for occurrence resolution incl. `Specific` filters) and
    // the text runs stay index-aligned, including the prepended in-scope
    // node when its element name matches.
    let text: Option<&str> = match target {
        Target::InScope => ctx.in_scope_text.as_deref(),
        Target::ElementByOccurrence { name, occurrence } => {
            let (attr_list, text_list, depths) = effective_occurrences(ctx, name);
            pick_occurrence_index(&attr_list, &depths, occurrence).and_then(|i| text_list[i])
        }
        Target::Ancestor { name, occurrence, then } => {
            resolve_ancestor(ctx, name, occurrence, then.as_ref()).and_then(|r| r.text)
        }
    };

    let Some(raw) = text else {
        return String::new();
    };

    match regex {
        None => raw.to_string(),
        Some(AttrRegex::Match { pattern }) => apply_match(raw, pattern, cache),
        Some(AttrRegex::Sub { pattern, replacement }) => apply_sub(raw, pattern, replacement, cache),
    }
}

/// The node a [`Target::Ancestor`] selects: its attributes and text.
struct AncestorHit<'c> {
    attrs: &'c AttrView,
    text: Option<&'c str>,
}

/// Resolve a [`Target::Ancestor`]: pick the ancestor named `name` by
/// `occurrence` (nearest first), then, with `then`, pick among the
/// elements named `then.name` inside it (document order). `None` when
/// either pick finds nothing.
fn resolve_ancestor<'c>(
    ctx: &'c EvalContext,
    name: &str,
    occurrence: &AncestorOccurrence,
    then: Option<&DescendantStep>,
) -> Option<AncestorHit<'c>> {
    let candidates = ctx.ancestors.get(&name.to_ascii_lowercase())?;
    let attrs: Vec<&AttrView> = candidates.iter().map(|a| &a.attrs).collect();
    let ancestor = &candidates[pick_occurrence_index(&attrs, &[], &as_occurrence(occurrence))?];
    let Some(step) = then else {
        return Some(AncestorHit { attrs: &ancestor.attrs, text: ancestor.text.as_deref() });
    };
    let key = step.name.to_ascii_lowercase();
    let inner = ancestor.descendants.get(&key)?;
    let inner_attrs: Vec<&AttrView> = inner.iter().collect();
    let i = pick_occurrence_index(&inner_attrs, &[], &as_occurrence(&step.occurrence))?;
    Some(AncestorHit {
        attrs: &inner[i],
        text: ancestor.descendant_text.get(&key).and_then(|t| t.get(i)).map(String::as_str),
    })
}

/// The positional [`Occurrence`] an [`AncestorOccurrence`] picks like.
fn as_occurrence(occ: &AncestorOccurrence) -> Occurrence {
    match occ {
        AncestorOccurrence::First => Occurrence::First,
        AncestorOccurrence::Last => Occurrence::Last,
        AncestorOccurrence::Nth { index } => Occurrence::Nth { index: *index },
        AncestorOccurrence::Specific { filter } => Occurrence::Specific { filter: filter.clone() },
    }
}

/// Resolve an [`Occurrence`] selector to a 0-based index into an
/// ordered descendant list, or `None` when no occurrence matches.
///
/// `Specific { filter }` scans in document order and returns the
/// first entry satisfying ALL predicates (an empty filter therefore
/// matches index 0). `First` / `Last` / `Nth` are positional.
/// `FirstAtDepth { depth }` scans the index-aligned `depths` and takes
/// the first entry sitting exactly that far below the scope root.
fn pick_occurrence_index(list: &[&AttrView], depths: &[Option<u32>], occ: &Occurrence) -> Option<usize> {
    match occ {
        Occurrence::First => (!list.is_empty()).then_some(0),
        Occurrence::Last => list.len().checked_sub(1),
        Occurrence::Nth { index } => {
            if *index == 0 {
                None
            } else {
                let i = (*index - 1) as usize;
                (i < list.len()).then_some(i)
            }
        }
        Occurrence::Specific { filter } => list.iter().position(|attrs| filter.iter().all(|p| attr_matches(attrs, p))),
        // Document order among the entries at that depth, which is the
        // order `depths` already carries.
        Occurrence::FirstAtDepth { depth } => depths.iter().position(|d| *d == Some(*depth)),
    }
}

/// Build the effective, document-ordered occurrence list for an
/// `ElementByOccurrence` target — the AUTO-ROUTING core.
///
/// When `name` matches the in-scope node's element name, the in-scope
/// node (the chunk split-root, e.g. the `<pb>` a chunk splits at) is
/// PREPENDED as occurrence 0, ahead of any same-named descendants. This
/// is what lets "element `pb` + attr `n`" reach the split node's own
/// `@n` rather than the next descendant `<pb>`. When `name` does not
/// match, the list is just the descendants (strictly-below semantics,
/// unchanged).
///
/// Returns parallel vectors: attribute views (always present per
/// entry), text runs (`None` when the caller did not compute text for
/// that entry), and depths below the scope root. The three are
/// index-aligned.
fn effective_occurrences<'c>(
    ctx: &'c EvalContext,
    name: &str,
) -> (Vec<&'c AttrView>, Vec<Option<&'c str>>, Vec<Option<u32>>) {
    let mut attrs: Vec<&AttrView> = Vec::new();
    let mut texts: Vec<Option<&str>> = Vec::new();
    let mut depths: Vec<Option<u32>> = Vec::new();

    let is_in_scope = ctx
        .in_scope_element_name
        .as_deref()
        .is_some_and(|n| n.eq_ignore_ascii_case(name));
    if is_in_scope {
        attrs.push(&ctx.in_scope);
        texts.push(ctx.in_scope_text.as_deref());
        // The scope root is the scope root: it sits at depth 0, which
        // is what makes `FirstAtDepth { depth: 1 }` mean "its child"
        // and never the root itself.
        depths.push(Some(0));
    }

    let key = name.to_ascii_lowercase();
    if let Some(list) = ctx.descendants.get(&key) {
        let desc_text = ctx.descendant_text.get(&key);
        let desc_depth = ctx.descendant_depth.get(&key);
        for (i, av) in list.iter().enumerate() {
            attrs.push(av);
            texts.push(desc_text.and_then(|t| t.get(i)).map(String::as_str));
            // `None`, not 0: a caller that records no depth has an
            // *unknown* depth, and unknown must match nothing. Folding
            // it to 0 would make every such entry answer
            // `FirstAtDepth { depth: 0 }` — silently `First` by
            // another name.
            depths.push(desc_depth.and_then(|d| d.get(i)).copied());
        }
    }

    (attrs, texts, depths)
}

/// Evaluate one attribute predicate against a node's attribute view.
/// Mirrors the `Eq` / `Present` / `Absent` semantics used by the
/// Page-Setup slot picker and per-file split filters.
fn attr_matches(attrs: &AttrView, pred: &SlotPickerAttribute) -> bool {
    match pred.op {
        SlotPickerAttributeOp::Eq => attrs.get(&pred.attr).map(String::as_str) == pred.value.as_deref(),
        SlotPickerAttributeOp::Present => attrs.contains_key(&pred.attr),
        SlotPickerAttributeOp::Absent => !attrs.contains_key(&pred.attr),
    }
}
