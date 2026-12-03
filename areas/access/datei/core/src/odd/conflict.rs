//! ODD model-conflict analyser.
//!
//! Pure data → data. No I/O, no DB, no mutation of the input.
//!
//! The CSS writer consumes a [`ConflictMap`] to decide what guard (if any)
//! every model needs so that the emitted CSS preserves ODD's
//! first-match-wins semantics under the cascade. See
//! `docs/architecture/odd-to-css.md` for the full contract.
//!
//! # Classification rules
//!
//! For each [`ElementSpec`], the analyser walks `models` in declaration
//! order. Each model `i` is classified against all earlier models
//! `j < i` (those have priority over `i` per first-match-wins):
//!
//! * [`ModelGuard::None`] — no earlier model conflicts with `i` (either nothing earlier, or every
//!   earlier collision is provably mutually exclusive on the same attribute with a different value,
//!   e.g. `@rend='bold'` vs `@rend='italic'`).
//! * [`ModelGuard::NotSelectors`] — earlier conflicts are all on *simple* attribute predicates that
//!   we can encode as `:not([data-x="y"])` clauses. The writer appends them after the element
//!   selector so the cascade respects the priority.
//! * [`ModelGuard::MarkerClasses`] — `i` is unconditional (no predicate) or its predicate cannot
//!   reduce the collision set on its own, and at least one earlier model has an attribute-bearing
//!   simple predicate. The writer replaces the bare `tei-{name}` selector with
//!   `tei-{name}.datei-no-{attr1}.datei-no-{attr2}…` and the load stage stamps `datei-no-{attr}` on
//!   every TEI node whose `elementSpec` references `{attr}` and that does NOT carry `{attr}`.
//! * [`ModelGuard::Unanalysable`] — at least one earlier or current model uses a predicate form we
//!   don't understand (functions, axes other than `parent::` / `ancestor::`, boolean composites).
//!   The writer emits the plain rule and the analyser logs a `tracing::warn!` so operators see
//!   uncovered shapes in production.
//!
//! # Marker-class naming
//!
//! `datei-no-{lowercase-attr}` — attribute *name* only, not value.
//! Encoding the attribute name (not the value) is what makes
//! the cascade work: a node with any value for `{attr}` will not carry
//! `.datei-no-{attr}`, so the unconditional rule (which lives behind
//! `.datei-no-{attr}`) will not apply.
//!
//! # Element-name casing
//!
//! Keys in [`ConflictMap::by_element`] and
//! [`ConflictMap::attrs_referenced`] are stored lowercased so the IR
//! join (`lower(nodes.element_name) = lower(?key)`) at load and
//! render time is symmetrical with the analyser's key. The IR
//! preserves XML DOM casing per CLAUDE.md "the render contract"; the analyser pre-lowers
//! so callers do not have to.

use std::collections::{HashMap, HashSet};

use crate::core::{Model, ProcessingModel};
use crate::prefix::NO_PREFIX;

/// Guard the CSS writer must apply to a single `<model>`'s rule.
///
/// One [`ModelGuard`] per model, indexed by the model's position in
/// [`ElementSpec::models`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelGuard {
    /// Emit the rule unchanged. Either no earlier model conflicts with
    /// this one, or every collision is mutually exclusive on the same
    /// attribute with a different value (CSS attribute selectors cannot
    /// match two distinct values simultaneously, so no guard needed).
    None,
    /// Append `:not(...)` clauses to the rule's selector — one per
    /// distinct earlier `[data-attr="value"]` collision. The strings
    /// in the `Vec` are the CSS selector fragments WITHOUT the leading
    /// `:not(...)` wrapper (e.g. `[data-rend="bold"]`); the writer
    /// wraps each in `:not(...)` and appends.
    NotSelectors(Vec<String>),
    /// Replace the bare `tei-{name}` selector with `tei-{name}.datei-no-
    /// {attr1}.datei-no-{attr2}…`. The strings are the marker class
    /// names (without the leading `.`), e.g. `datei-no-rend`. Sorted
    /// alphabetically for stable output.
    MarkerClasses(Vec<String>),
    /// Predicate form not supported. The writer emits the plain rule
    /// and the analyser logs a `tracing::warn!` at construction time so
    /// the unsupported shape is visible in production logs. `reason`
    /// is a short human-readable string for diagnostics.
    Unanalysable { reason: String },
}

/// Output of [`classify_models`].
///
/// `by_element` is keyed by *lowercased* element name (CLAUDE.md "the render contract").
/// Element specs with zero models map to an empty `Vec` so callers can
/// distinguish "element absent from ODD" from "element present, no
/// models".
///
/// `Default` produces an empty map. Load callers that do not have an
/// ODD context can pass `&ConflictMap::default()` to opt out of marker
/// stamping; the `attrs_referenced` lookup will return `None` for every
/// element, and no rows are written to `node_marker_classes`.
#[derive(Debug, Clone, Default)]
pub struct ConflictMap {
    /// Lowercased element name → one guard per model, in declaration
    /// order.
    pub by_element: HashMap<String, Vec<ModelGuard>>,
    /// Lowercased element name → set of attribute names referenced by
    /// at least one model's predicate in that elementSpec. Source set
    /// for load-time marker eligibility.
    pub attrs_referenced: HashMap<String, HashSet<String>>,
}

/// Classify every model in `parsed` against the earlier models in its
/// `elementSpec`. Pure function: no I/O, no mutation of input.
///
/// Complexity: O(Σ_e n_e²) where `n_e` is the model count of
/// elementSpec `e`.
#[must_use]
pub fn classify_models(parsed: &ProcessingModel) -> ConflictMap {
    let mut by_element: HashMap<String, Vec<ModelGuard>> = HashMap::new();
    let mut attrs_referenced: HashMap<String, HashSet<String>> = HashMap::new();

    for spec in parsed.element_specs.values() {
        let element_key = spec.ident.to_ascii_lowercase();

        // Pre-parse every model's predicate once so the O(n²) inner
        // loop doesn't re-parse the same string.
        let parsed_predicates: Vec<ParsedPredicate> = spec.models.iter().map(parse_predicate).collect();

        // Collect referenced attribute names.
        let mut attrs: HashSet<String> = HashSet::new();
        for pp in &parsed_predicates {
            if let ParsedPredicate::AttrEquals { attr, .. } = pp {
                attrs.insert(attr.clone());
            } else if let ParsedPredicate::AttrExists { attr } = pp {
                attrs.insert(attr.clone());
            } else if let ParsedPredicate::NotAttr { attr } = pp {
                attrs.insert(attr.clone());
            }
        }
        attrs_referenced.insert(element_key.clone(), attrs);

        let mut guards: Vec<ModelGuard> = Vec::with_capacity(spec.models.len());
        for (i, current_pp) in parsed_predicates.iter().enumerate() {
            // For a bare (predicate-less) model, look at ALL other
            // models in the spec — not just earlier ones. The CSS
            // cascade does not respect ODD source order: a bare
            // `tei-hi { ... }` rule leaks onto every other `tei-hi[...]`
            // rule regardless of whether the bare model appears before
            // or after the predicate-bearing models in the ODD.
            // Marker classes are required either way.
            //
            // For predicate-bearing models we keep the first-match-wins
            // semantics and only look at earlier predicates.
            let others: Vec<ParsedPredicate> = if matches!(current_pp, ParsedPredicate::None) {
                parsed_predicates
                    .iter()
                    .enumerate()
                    .filter_map(|(j, p)| if j == i { None } else { Some(p.clone()) })
                    .collect()
            } else {
                parsed_predicates[..i].to_vec()
            };
            guards.push(classify_one(&spec.ident, i, current_pp, &others));
        }
        by_element.insert(element_key, guards);
    }

    ConflictMap { by_element, attrs_referenced }
}

/// Classify model `i` (parsed predicate `current`) against all earlier
/// parsed predicates `earlier` for the same elementSpec. `ident` and
/// `index` are used only for tracing diagnostics.
fn classify_one(ident: &str, index: usize, current: &ParsedPredicate, earlier: &[ParsedPredicate]) -> ModelGuard {
    // If the current model itself is Unanalysable, surface it
    // regardless of whether earlier models exist — operators need to
    // see every unsupported predicate shape in the logs, and the
    // writer needs the variant to decide on a sane fallback (plain
    // rule + comment).
    if let ParsedPredicate::Unanalysable { reason } = current {
        tracing::warn!(
            element = %ident,
            model_index = index,
            reason = %reason,
            "ODD model has unanalysable predicate — emitting plain CSS rule without conflict guard"
        );
        return ModelGuard::Unanalysable { reason: reason.clone() };
    }

    // Short-circuit: no earlier models means no conflict (only after
    // the Unanalysable check above so a sole Unanalysable model still
    // surfaces).
    if earlier.is_empty() {
        return ModelGuard::None;
    }

    // Collect all earlier predicates that actually *collide* with
    // current (i.e. could match the same node). Mutually exclusive
    // earlier predicates do not need to be guarded against.
    //
    // Note: cross-attribute predicate-vs-predicate pairs intentionally
    // emit NO guard. The `ModelGuard::NotSelectors` variant is kept
    // for future use but currently never emitted by this analyser.
    let mut marker_attrs: HashSet<String> = HashSet::new();
    let mut saw_unanalysable_earlier = false;

    for prev in earlier {
        match (prev, current) {
            // Two AttrEquals on the SAME attribute with DIFFERENT
            // values are mutually exclusive — a TEI node cannot have
            // `@rend` equal to both 'bold' and 'italic'. No guard
            // required for this pairing.
            (
                ParsedPredicate::AttrEquals { attr: a1, value: v1 },
                ParsedPredicate::AttrEquals { attr: a2, value: v2 },
            ) if a1 == a2 && v1 != v2 => {
                // mutually exclusive — skip
            }
            // Two AttrEquals on the SAME attribute with the SAME
            // value: the current rule is structurally dead (the
            // earlier model already claimed every matching node). No
            // guard helps; emit plain (the writer will produce a
            // duplicate rule, which is harmless but worth flagging in
            // future).
            (
                ParsedPredicate::AttrEquals { attr: a1, value: v1 },
                ParsedPredicate::AttrEquals { attr: a2, value: v2 },
            ) if a1 == a2 && v1 == v2 => {
                // identical predicate — no guard helps.
            }
            // Earlier was AttrEquals on attr X; current is bare:
            // require a marker class `datei-no-X` because the bare rule
            // would otherwise leak onto every node, including those
            // the earlier rule already claimed.
            (ParsedPredicate::AttrEquals { attr, value: _ }, ParsedPredicate::None) => {
                // Marker name encodes the attr only — the earlier
                // rule's specific value doesn't matter, because
                // a node with ANY value for `attr` will not carry
                // `.datei-no-{attr}` and so the unconditional rule's
                // selector won't apply to it.
                marker_attrs.insert(attr.clone());
            }
            // Earlier AttrEquals + current is some other predicate
            // (different attribute, or AttrExists, or NotAttr).
            // Cross-attribute predicate-vs-predicate pairs emit NO
            // guard — under first-match-wins the cascade is correct enough for the
            // preset, and the configurer can refine if a real conflict
            // surfaces in their CSS.
            (ParsedPredicate::AttrEquals { .. }, _) => {
                // no guard
            }
            // Earlier was AttrExists; current is bare → marker.
            (ParsedPredicate::AttrExists { attr }, ParsedPredicate::None) => {
                marker_attrs.insert(attr.clone());
            }
            // Earlier AttrExists + current is some other predicate:
            // no guard. Same rationale as the AttrEquals case above.
            (ParsedPredicate::AttrExists { .. }, _) => {
                // no guard
            }
            // Earlier was NotAttr (`not(@attr)`); current is bare →
            // marker so the unconditional rule does not override
            // `not(@attr)` on attr-missing nodes.
            (ParsedPredicate::NotAttr { attr }, ParsedPredicate::None) => {
                marker_attrs.insert(attr.clone());
            }
            // Earlier NotAttr + current is some other predicate:
            // no guard. Same rationale.
            (ParsedPredicate::NotAttr { .. }, _) => {
                // no guard
            }
            // Earlier unanalysable: we cannot reason about overlap.
            // Conservative: surface a warning and fall through. If no
            // other earlier predicate forces a marker or :not, the
            // current model emits plain (we cannot do better without
            // understanding the earlier predicate).
            (ParsedPredicate::Unanalysable { reason }, _) => {
                saw_unanalysable_earlier = true;
                tracing::warn!(
                    element = %ident,
                    model_index = index,
                    earlier_reason = %reason,
                    "earlier ODD model has unanalysable predicate; cannot prove non-overlap with this model"
                );
            }
            // Earlier is None (unconditional) — that's a structural
            // problem in the ODD (an unconditional model followed by
            // anything is dead code from the ODD evaluator's POV).
            // The analyser cannot fix authoring bugs; emit plain.
            (ParsedPredicate::None, _) => {
                tracing::warn!(
                    element = %ident,
                    model_index = index,
                    "earlier ODD model is unconditional — later models are unreachable in first-match-wins"
                );
            }
        }
    }

    // Decide final guard. Markers gate bare rules; cross-attribute
    // predicate pairs intentionally emit plain rules (see comment at
    // the top of this function).
    if !marker_attrs.is_empty() {
        let mut classes: Vec<String> = marker_attrs
            .into_iter()
            .map(|a| format!("{NO_PREFIX}{}", a.to_ascii_lowercase()))
            .collect();
        classes.sort(); // stable alphabetical order — invariant
        ModelGuard::MarkerClasses(classes)
    } else if saw_unanalysable_earlier {
        ModelGuard::Unanalysable {
            reason: "earlier model has unanalysable predicate".to_string(),
        }
    } else {
        ModelGuard::None
    }
}

/// Internal: a model's predicate parsed into one of the shapes the
/// analyser knows how to reason about.
#[derive(Debug, Clone)]
enum ParsedPredicate {
    /// `predicate` is `None` on the `<model>` — the model fires on
    /// every node of the element.
    None,
    /// `@attr='value'` (single or double quotes).
    AttrEquals { attr: String, value: String },
    /// Bare `@attr` (existence check).
    AttrExists { attr: String },
    /// `not(@attr)`.
    NotAttr { attr: String },
    /// Anything else — boolean composites, functions, axes other than
    /// the simple forms above, multiple conditions, etc.
    Unanalysable { reason: String },
}

fn parse_predicate(m: &Model) -> ParsedPredicate {
    let raw = match m.predicate.as_deref() {
        None => return ParsedPredicate::None,
        Some(s) => s.trim(),
    };
    if raw.is_empty() {
        return ParsedPredicate::None;
    }

    // `is_attr_exists_predicate`, `is_negated_attr_predicate`, and the
    // simple-equals regex live in `predicate_css.rs`. Reuse the
    // existence/negation helpers; for `@attr='value'` we parse locally
    // to access both captures without an extra public surface.
    if let Some(attr) = crate::odd::predicate_css::is_negated_attr_predicate(raw) {
        return ParsedPredicate::NotAttr { attr };
    }
    if let Some(attr) = crate::odd::predicate_css::is_attr_exists_predicate(raw) {
        return ParsedPredicate::AttrExists { attr };
    }
    if let Some((attr, value)) = parse_attr_equals(raw) {
        return ParsedPredicate::AttrEquals { attr, value };
    }

    ParsedPredicate::Unanalysable { reason: format!("unsupported predicate shape: {raw}") }
}

/// Parse `@attr='value'` or `@attr="value"` into `(attr, value)`.
/// Mirrors `SIMPLE_ATTR_PATTERN` in `predicate_css.rs` but exposes both
/// captures.
fn parse_attr_equals(raw: &str) -> Option<(String, String)> {
    use once_cell::sync::Lazy;
    use regex::Regex;
    static RE: Lazy<Regex> = Lazy::new(|| Regex::new(r#"^@(\w+)\s*=\s*['"]([^'"]+)['"]$"#).expect("valid regex"));
    let caps = RE.captures(raw.trim())?;
    Some((caps.get(1)?.as_str().to_string(), caps.get(2)?.as_str().to_string()))
}
