//! CSS generation from ODD outputRendition elements
//!
//! Generates scoped CSS rules from processing model specifications.

use std::collections::HashSet;
use std::fmt::Write;

use crate::core::ProcessingModel;
use crate::odd::conflict::{ConflictMap, ModelGuard};
use crate::odd::predicate_css::{element_predicate_to_selector, is_negated_attr_predicate};
use crate::prefix::{datei_name, element_tag, NO_PREFIX};

/// Generate CSS from a processing model, applying priority-preserving
/// conflict guards per the supplied [`ConflictMap`].
///
/// Uses predicate-qualified selectors when models have predicates.
/// For example, `<model predicate="@rend='superscript'">` generates
/// `tei-hi[data-rend="superscript"]` instead of just `tei-hi`.
///
/// Both `@attr` and `not(@attr)` predicates generate CSS when they both exist,
/// even though they together cover all elements. This is necessary for:
/// 1. UI transparency - users can see both variants and their styles
/// 2. Warning detection - cross-variant analysis can detect always-applied styles
///
/// # Conflict guards
///
/// For each `(element, model_index)` pair the writer consults
/// `conflicts.by_element[element_name_lowercased][model_index]`:
///
/// - [`ModelGuard::None`] → emit plain rule (no diff vs. pre-translation output).
/// - [`ModelGuard::NotSelectors(selectors)`] → append `:not(...)` clauses to the base selector to
///   subtract earlier predicates' match sets, plus a pinned `cross-attribute conflict` comment.
/// - [`ModelGuard::MarkerClasses(classes)`] → append `.datei-no-{attr}` marker classes to the base
///   selector (forcing the bare rule to apply only to nodes that carry the marker, which load
///   stamps onto nodes whose referenced attribute is absent), plus a pinned `bare-rule conflict`
///   comment.
/// - [`ModelGuard::Unanalysable { reason }`] → emit plain rule + a pinned `complex predicate
///   (WARN)` comment. The analyser itself already issued the `tracing::warn!` at classification
///   time; we surface the reason in the CSS so the operator can see it at the point of emission.
pub fn generate_css(model: &ProcessingModel, conflicts: &ConflictMap) -> String {
    let mut rules = Vec::new();
    let mut seen_selectors: HashSet<String> = HashSet::new();

    for (element_name, spec) in &model.element_specs {
        // Skip elements with invalid CSS names (e.g., XPath constructs like "node()")
        if !is_valid_css_element_name(element_name) {
            continue;
        }
        // Per-element guard slice; indexed by model position. If the
        // analyser saw no models for this element (defensive — every
        // element with rendered models should have a slot), treat all
        // models as `None` to fall through to the unchanged emission
        // path and preserve byte-identical output on conflict-free
        // inputs.
        let element_key = element_name.to_ascii_lowercase();
        let guards: &[ModelGuard] = conflicts.by_element.get(&element_key).map(Vec::as_slice).unwrap_or(&[]);

        // Pre-pass: detect `NotAttr { attr }` models that are
        // semantically redundant with a bare-fallback chained-marker
        // rule.
        //
        // Rationale: the HTML emitter adds `.datei-no-{attr}` to every
        // node missing `@{attr}`. So `tei-X:not([data-attr])` and
        // `tei-X.datei-no-attr` describe the same node set. When a bare
        // model carries `MarkerClasses` that include `attr` AND the
        // bodies of the two models are identical, the
        // `tei-X:not([data-attr])` rule is redundant — the
        // bare-fallback's chained-marker rule already covers exactly
        // the same nodes with the same declarations.
        //
        // Worked example: `<model predicate="not(@rendition)">` with
        // body `font-style: italic;` collapses into
        // `tei-hi.datei-no-rend.datei-no-rendition { font-style: italic; }`
        // because the bare-fallback's marker set already names
        // `rendition`.
        let suppress: HashSet<usize> = {
            let mut out = HashSet::new();
            // Bodies of bare-fallback (predicate=None) models keyed
            // by their MarkerClasses set, mapping to body.
            // We materialise body as the joined `output_renditions`
            // CSS text (trimmed) — same as what the emission loop
            // emits per rule.
            let bare_fallbacks: Vec<(HashSet<String>, String)> = spec
                .models
                .iter()
                .enumerate()
                .filter(|(_, m)| m.predicate.is_none())
                .filter_map(|(idx, m)| {
                    if let Some(ModelGuard::MarkerClasses(classes)) = guards.get(idx) {
                        let attrs: HashSet<String> = classes
                            .iter()
                            .filter_map(|c| c.strip_prefix(NO_PREFIX).map(str::to_string))
                            .collect();
                        let body = m
                            .output_renditions
                            .iter()
                            .map(|r| r.css.trim().to_string())
                            .collect::<Vec<_>>()
                            .join("\n");
                        Some((attrs, body))
                    } else {
                        None
                    }
                })
                .collect();

            if !bare_fallbacks.is_empty() {
                for (idx, m) in spec.models.iter().enumerate() {
                    let Some(pred) = m.predicate.as_deref() else {
                        continue;
                    };
                    let Some(attr) = is_negated_attr_predicate(pred) else {
                        continue;
                    };
                    let body = m
                        .output_renditions
                        .iter()
                        .map(|r| r.css.trim().to_string())
                        .collect::<Vec<_>>()
                        .join("\n");
                    let redundant = bare_fallbacks.iter().any(|(attrs, b)| attrs.contains(&attr) && b == &body);
                    if redundant {
                        out.insert(idx);
                    }
                }
            }
            out
        };

        for (model_index, model_spec) in spec.models.iter().enumerate() {
            if suppress.contains(&model_index) {
                continue;
            }
            // Generate predicate-aware base selector for this element.
            let raw_base = element_predicate_to_selector(element_name, model_spec.predicate.as_deref());

            // Resolve the guard for this (element, model_index). A
            // missing slot (out-of-bounds) is treated as `None` — same
            // rationale as the empty-slice case above.
            let guard = guards.get(model_index).unwrap_or(&ModelGuard::None);

            // Apply the guard to the base selector. Marker classes
            // attach directly to the bare `tei-{name}` portion; `:not`
            // clauses chain onto the full attribute-aware selector.
            // `Unanalysable` and `None` leave the selector untouched.
            let (guarded_base, guard_comment) = apply_guard(&raw_base, element_name, model_index, guard);

            // One comment per (element, model_index) when the guard
            // contributes one — emitted before the rules so it
            // documents the entire model's emission block.
            if let Some(ref comment) = guard_comment {
                rules.push(comment.clone());
            }

            // Add cssClass rule if present
            if let Some(css_class) = &model_spec.css_class {
                let selector = format!("{}.{}", guarded_base, css_class.replace(' ', "."));
                if seen_selectors.insert(selector.clone()) {
                    // Just define the class existence, actual styles come from outputRendition
                    rules.push(format!("/* {} with class {} */", element_name, css_class));
                }
            }

            // Add outputRendition rules
            for rendition in &model_spec.output_renditions {
                let selector = match &rendition.scope {
                    Some(scope) => format!("{}{}", guarded_base, scope.as_css_pseudo()),
                    None => guarded_base.clone(),
                };

                if seen_selectors.insert(selector.clone()) {
                    let css = rendition.css.trim();
                    if !css.is_empty() {
                        rules.push(format!("{} {{\n  {}\n}}", selector, css));
                    }
                }
            }
        }
    }

    rules.join("\n\n")
}

/// Apply a [`ModelGuard`] to a base selector and produce the matching
/// pinned-format comment when the guard contributes one.
///
/// The base selector is the output of
/// [`element_predicate_to_selector`] — either bare (`tei-name`) or
/// attribute-qualified (`tei-name[data-attr="value"]`,
/// `tei-name:not([data-attr])`, etc.).
///
/// Per-guard transformations:
///
/// * `None` → selector unchanged, no comment.
/// * `NotSelectors(sels)` → append every `:not(...)` clause to the base; comment uses
///   `cross-attribute conflict`.
/// * `MarkerClasses(classes)` → append `.datei-no-{attr}` markers. The plan names markers from the
///   attribute name only, so classes are emitted verbatim from the analyser. Comment uses
///   `bare-rule conflict`.
/// * `Unanalysable { reason }` → selector unchanged; comment uses `complex predicate (WARN)` and
///   carries the reason. The analyser already emitted the `tracing::warn!`; we don't double-log
///   here so a busy run isn't dominated by per-rule duplicates.
///
/// Pinned format (substring-matchable in tests):
///
/// ```text
/// /* {element_name} model #{model_index}: {conflict_kind} — {explanation} */
/// ```
fn apply_guard(
    base_selector: &str,
    element_name: &str,
    model_index: usize,
    guard: &ModelGuard,
) -> (String, Option<String>) {
    match guard {
        ModelGuard::None => (base_selector.to_string(), None),
        ModelGuard::NotSelectors(sels) => {
            let mut s = base_selector.to_string();
            for clause in sels {
                s.push_str(":not(");
                s.push_str(clause);
                s.push(')');
            }
            let explanation = format!("subtract earlier predicate match-sets via {}", sels.join(" "));
            let comment = format!(
                "/* {} model #{}: cross-attribute conflict — {} */",
                element_name, model_index, explanation
            );
            (s, Some(comment))
        }
        ModelGuard::MarkerClasses(classes) => {
            let mut s = base_selector.to_string();
            for class in classes {
                s.push('.');
                s.push_str(class);
            }
            let explanation = format!(
                "bare model collides with attribute-restricted model(s); require {}",
                classes.iter().map(|c| format!(".{}", c)).collect::<Vec<_>>().join(" + ")
            );
            let comment = format!(
                "/* {} model #{}: bare-rule conflict — {} */",
                element_name, model_index, explanation
            );
            (s, Some(comment))
        }
        ModelGuard::Unanalysable { reason } => {
            let comment = format!(
                "/* {} model #{}: complex predicate (WARN) — {} */",
                element_name, model_index, reason
            );
            (base_selector.to_string(), Some(comment))
        }
    }
}

/// Generate CSS with custom element definitions, applying priority-
/// preserving conflict guards from `conflicts`.
pub fn generate_css_with_definitions(model: &ProcessingModel, conflicts: &ConflictMap) -> String {
    // `extracted.css` is purely project-derived: only ODD-derived element
    // styles. Structural concerns (display lists, base typography) live in
    // Default.
    let mut output = String::new();
    output.push_str("/* ODD-derived styles */\n\n");
    output.push_str(&generate_css(model, conflicts));
    output
}

/// Check if an element name is valid for use in CSS selectors.
/// Invalid names include XPath constructs like "node()" or "element()".
pub fn is_valid_css_element_name(name: &str) -> bool {
    // Must not be empty
    if name.is_empty() {
        return false;
    }
    // Must not contain parentheses, brackets, or other invalid chars
    !name.contains('(')
        && !name.contains(')')
        && !name.contains('[')
        && !name.contains(']')
        && !name.contains('{')
        && !name.contains('}')
        && !name.contains(':')
        && !name.contains(' ')
}

/// Append `:where(.{class_name}) { … }` for one part's `style_json`,
/// or nothing when it carries no declarations.
pub fn push_dt_rule(out: &mut String, class_name: &str, style_json: Option<&str>) {
    let Some(decls) = style_json.and_then(dt_declarations) else {
        return;
    };
    writeln!(out, ":where(.{class_name}) {{ {decls} }}").unwrap();
}

/// The declaration text of one `style_json` blob, or `None` when it
/// yields none.
///
/// Map entries are emitted in **sorted property order**, which makes the
/// composed asset byte-deterministic (`tests/ir_determinism.rs`). The
/// entries are sorted here rather than taken in `Map` iteration order:
/// with `serde_json`'s `preserve_order` feature, which cargo feature
/// unification can switch on from any other crate in the build, `Map`
/// iterates in insertion order. The free-form `raw` declarations follow
/// the map entries.
///
/// A malformed blob is `None` — the save path validates `style_json`
/// with [`style_json_findings`], so reaching here with one means a
/// definition was written outside that path (an applied configuration) and the
/// only alternative would be failing a render over stored config.
pub fn dt_declarations(style_json: &str) -> Option<String> {
    let map: serde_json::Map<String, serde_json::Value> = match serde_json::from_str(style_json) {
        Ok(map) => map,
        Err(e) => {
            tracing::warn!(error = %e, "style_json is not a JSON object; part styles skipped");
            return None;
        }
    };
    let mut entries: Vec<_> = map.iter().collect();
    entries.sort_unstable_by_key(|(a, _)| *a);
    let mut decls = Vec::new();
    for (property, value) in entries {
        if property == "raw" {
            continue;
        }
        let Some(value) = value.as_str().map(str::trim).filter(|v| !v.is_empty()) else {
            continue;
        };
        let property = property.trim();
        if !css_property_is_ident(property) || !css_value_is_safe(value) {
            tracing::warn!(property, "unsafe style declaration skipped");
            continue;
        }
        decls.push(format!("{property}: {value};"));
    }
    if let Some(raw) = map.get("raw").and_then(|v| v.as_str()) {
        for declaration in raw.split(';') {
            if let Some((property, value)) = split_declaration(declaration) {
                decls.push(format!("{property}: {value};"));
            }
        }
    }
    if decls.is_empty() {
        return None;
    }
    Some(decls.join(" "))
}

/// One `raw` segment as a safe `(property, value)` pair, or `None` when
/// it is blank or would not compose safely.
pub fn split_declaration(declaration: &str) -> Option<(&str, &str)> {
    let (property, value) = declaration.split_once(':')?;
    let (property, value) = (property.trim(), value.trim());
    if property.is_empty() || value.is_empty() {
        return None;
    }
    if !css_property_is_ident(property) || !css_value_is_safe(value) {
        tracing::warn!(property, "unsafe raw declaration skipped");
        return None;
    }
    Some((property, value))
}

/// `true` iff `property` is a CSS property ident — an ASCII letter or
/// `-` followed by letters, digits or `-` (so custom properties and
/// vendor prefixes pass, and nothing that could close a rule does).
pub fn css_property_is_ident(property: &str) -> bool {
    let mut chars = property.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '-') {
        return false;
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// `true` iff `value` cannot leave its declaration or its base path.
///
/// `{` and `}` would close the composer's rule and open another; `@`
/// admits an at-rule (`@import` fetches a remote stylesheet from the
/// reader's browser); `<` and `>` admit a `</style>` break-out in an
/// inline-style context; `/*` and `*/` let a value comment out the rest
/// of the block. A `url()` whose target is root-relative (`/…`, `//…`)
/// escapes the base path the presenter is mounted under. Values are
/// dropped rather than escaped: CSS escaping rules differ per context and
/// a dropped declaration is a visible, diagnosable outcome.
///
/// Other `url()` targets pass: the Layer-2 path
/// ([`crate::processing::css_body_validator::validate_css_body`]) admits
/// them too, rejecting only at-rules, braces and root-relative targets. A
/// remote `url()` (another host) is admitted on every path by design;
/// restricting it must cover `style_json` as well as the Layer-2 validator.
pub fn css_value_is_safe(value: &str) -> bool {
    !value.contains(['{', '}', '@', '<', '>', ';'])
        && !value.contains("/*")
        && !value.contains("*/")
        // A value is not a declaration; any property name frames it for the parse.
        && super::css_root_url::ensure_none(&format!("x: {value}")).is_ok()
}

/// Save-time findings for one `style_json` blob: the messages a
/// definition must not carry, in the order the blob presents them.
/// Empty = the blob composes safely.
///
/// The same predicates [`dt_declarations`] applies at compose time, run
/// at save time so a rejected style never reaches storage and the
/// authoring surface can mark the offending field.
pub fn style_json_findings(style_json: &str) -> Vec<String> {
    let map: serde_json::Map<String, serde_json::Value> = match serde_json::from_str(style_json) {
        Ok(map) => map,
        Err(e) => return vec![format!("not a JSON object: {e}")],
    };
    let mut findings = Vec::new();
    for (property, value) in &map {
        if property == "raw" {
            let Some(raw) = value.as_str() else {
                findings.push("`raw` must be a string".to_string());
                continue;
            };
            for declaration in raw.split(';') {
                let trimmed = declaration.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let Some((property, value)) = trimmed.split_once(':') else {
                    findings.push(format!("`{trimmed}` is not a declaration"));
                    continue;
                };
                if !css_property_is_ident(property.trim()) {
                    findings.push(format!("`{}` is not a CSS property", property.trim()));
                } else if !css_value_is_safe(value.trim()) {
                    findings.push(format!("unsafe value for `{}`", property.trim()));
                }
            }
            continue;
        }
        if !css_property_is_ident(property.trim()) {
            findings.push(format!("`{}` is not a CSS property", property.trim()));
            continue;
        }
        match value.as_str() {
            None => findings.push(format!("value for `{property}` must be a string")),
            Some(v) if !css_value_is_safe(v.trim()) => findings.push(format!("unsafe value for `{property}`")),
            Some(_) => {}
        }
    }
    findings
}

/// Whether a stored `processed` asset was composed by the CURRENT composer.
///
/// [`compose_styles_css`] emits its derived blocks unconditionally, so a stored
/// asset that lacks one of them predates the code that added it. That makes the
/// blocks a version marker without a schema column: a stale asset is served
/// verbatim by the CSS routes, which is how a shipped feature can look broken on
/// every existing view even though the DOM is correct.
///
/// Checked against the highlight block, [`DT_WRITER_MARKER`] and
/// [`COLUMN_CONTROL_WRITER_MARKER`]. Add the next derived block's marker here when it
/// lands, or the same class of bug returns.
///
/// Every marker is checked, not just the newest, because the derived blocks
/// themselves can be absent — a view with no styled table parts or no control
/// CSS emits none — so the markers, which the writer always emits, carry the
/// version.
pub fn is_composed_by_current_writer(css: &str) -> bool {
    css.contains(HIGHLIGHT_MARKER_SELECTOR)
        && css.contains(DT_WRITER_MARKER)
        && css.contains(COLUMN_CONTROL_WRITER_MARKER)
}

/// Emitted unconditionally by [`compose_styles_css`] ahead of the operator's
/// column-control CSS (`view.column_control_css`), which is conditional.
pub const COLUMN_CONTROL_WRITER_MARKER: &str = "/* driven column control */";

/// Emitted unconditionally by [`compose_styles_css`] so
/// [`is_composed_by_current_writer`] can tell a current asset from one composed
/// before the DaTEI Table part styles existed — the table block itself is
/// conditional and absent on views without styled parts.
pub const DT_WRITER_MARKER: &str = concat!("/* ", datei_name!("table"), " part styles */");

/// Default-hide rule for the empty-table marker
/// (`dt_printer::render_table_cell` emits `<div class="datei-table-empty" …>` for an
/// assigned table that matched nothing). Composed into the served
/// stylesheet — which both the presenter and the Configurator (dsp-incubator)
/// load — so production shows nothing. A bare class (specificity 0,1,0); the
/// Configurator's inspect reveal qualifies it with `.dt-inspect`
/// (0,2,0) so the reveal wins.
pub const DT_EMPTY_HIDE_CSS: &str = concat!(
    "/* empty DaTEI-table marker, revealed only while inspecting */\n\
     .",
    datei_name!("table-empty"),
    " { display: none; }\n"
);

/// The selector the highlight block is keyed on — the token
/// [`is_composed_by_current_writer`] looks for, kept next to the block that
/// emits it so the two cannot drift.
pub const HIGHLIGHT_MARKER_SELECTOR: &str = concat!(":where(.", datei_name!("highlight"), ")");

/// The derived default highlight rule.
///
/// Targets `datei-highlight`, the marker class `src/viewer` stamps on nodes a
/// request's highlight params select. The class is spelled with
/// `datei_name!` rather than imported from `crate::prefix` because
/// `concat!` takes literals only; `tests/highlight_css_pairing.rs` asserts
/// the CSS targets `HIGHLIGHT_CLASS`, so the two cannot drift.
///
/// `:where()` contributes **zero** specificity, and that is
/// load-bearing. Layer-2 rows are overwhelmingly bare `tei-{element}`
/// selectors (0,0,1), which a plain `.datei-highlight` class (0,1,0) would beat
/// — so an operator restyling the highlight would lose to this default.
/// Source order only breaks ties at equal specificity, so ordering alone
/// cannot fix that; zero specificity can.
///
/// The fill and edge read the presenter's `--datei-hit` / `--datei-hit-edge`
/// chrome tokens when the chrome stylesheet is loaded and fall back to the
/// same values elsewhere (the Configurator's preview). The fill and edge fade
/// to transparent after 2s; nothing changes the layout.
///
/// Reads nothing. Not Layer 1 (extracted CSS), not Layer 2
/// (`view_edited_styles`). The three-layer invariant is preserved.
pub const HIGHLIGHT_CSS: &str = concat!(
    ":where(.",
    datei_name!("highlight"),
    ") {\n",
    "    background-color: var(--",
    datei_name!("hit"),
    ", rgba(190, 120, 80, 0.22));\n",
    "    box-shadow: 0 0 0 1px var(--",
    datei_name!("hit-edge"),
    ", rgba(150, 90, 55, 0.55));\n",
    "    border-radius: 2px;\n",
    // A highlight that wraps across lines gets its fill and edge on every
    // fragment rather than one box spanning the break.
    "    box-decoration-break: clone;\n",
    "    -webkit-box-decoration-break: clone;\n",
    "    animation: ",
    datei_name!("highlight-fade"),
    " 1s ease-out 2s forwards;\n",
    "}\n",
    "@keyframes ",
    datei_name!("highlight-fade"),
    " {\n",
    "    to { background-color: transparent; box-shadow: 0 0 0 1px transparent; }\n",
    "}\n",
);

/// Get all predicate variants for an element from a ProcessingModel.
///
/// Returns a list of variants, each with its predicate, display label,
/// CSS selector, and a boolean flag (always false).
///
/// # Arguments
///
/// * `element` - The element name to look up
/// * `model` - The ProcessingModel containing element specs
///
/// # Returns
///
/// A vector of (predicate, display_label, css_selector, is_redundant) tuples.
pub fn get_element_variants(element: &str, model: &ProcessingModel) -> Vec<(Option<String>, String, String, bool)> {
    use crate::odd::predicate_css::{element_predicate_to_selector, predicate_display_label};

    let mut variants = Vec::new();
    let mut seen_selectors: HashSet<String> = HashSet::new();

    if let Some(spec) = model.element_specs.get(element) {
        for model_spec in &spec.models {
            let predicate = model_spec.predicate.clone();
            let display_label = predicate_display_label(element, predicate.as_deref());
            let css_selector = element_predicate_to_selector(element, predicate.as_deref());

            // Deduplicate by CSS selector (not predicate)
            // This collapses models with complex predicates that all produce the same selector
            if seen_selectors.insert(css_selector.clone()) {
                variants.push((predicate, display_label, css_selector, false));
            }
        }
    }

    // If no variants found, return the base element as a single variant
    if variants.is_empty() {
        let display_label = element.to_string();
        let css_selector = element_tag(&element.to_lowercase());
        variants.push((None, display_label, css_selector, false));
    }

    variants
}
