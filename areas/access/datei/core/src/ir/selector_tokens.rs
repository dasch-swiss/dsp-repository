//! Layer-2 selector readers and rewriters.
//!
//! Pure string manipulation over `view_edited_styles.selector`, a value
//! the IR stores.
//!
//! **Why it lives here and not in a web crate.** Both the configurator's
//! GUI (dsp-incubator) and the Rebuild's slot-lifecycle step
//! (`datei-store-build`'s `pipeline`) read and rewrite these selectors,
//! so the shared code sits in `datei-core`.
//!
//! Two concerns, both "read a fact out of a selector string":
//!
//! 1. Extract `.grid-*` class-selector tokens (the grid container/cell classes and `.datei-slot-*`)
//!    — the original purpose.
//! 2. Derive a [`JumpTarget`] (element + optional attribute predicate) for the "jump to chunk"
//!    control.
//!
//! Plus one writer, [`rewrite_variant_slot_scope`], which splices a slot
//! scope on or off a selector and refuses what it cannot parse.
//!
//! Used by:
//! - `handlers::update_variant_handler` to diff pre-save vs. new selectors and return the changed
//!   grid/slot tokens in the response body.
//! - `ui::elements_tab` (via `element_slot_grid_tokens_for_view`) to pre-compute `data-slot-refs`
//!   for the Elements-tab chip filter fast path.
//! - `pipeline`'s slot-CSS reconciliation, which rewrites the scope on a deleted or renamed slot's
//!   rules.
//!
//! Implementation is a plain character walker that scans for the
//! `.grid-` prefix. It does NOT parse the
//! surrounding selector — negation, combinators, and pseudo-classes
//! are treated as opaque terminators. Similar in spirit to the
//! display-only tokenizer in `elements-tab.js`, though not identical:
//! this lexer (the authoritative one for the token diff) terminates on
//! a fuller set of characters (`, ) > + ~` and whitespace) than the JS
//! colouring pass, which only breaks on `[ . :`.

use std::collections::BTreeSet;

use crate::prefix::{is_grid_or_slot_class, SLOT_CLASS_PREFIX};
use crate::processing::toggles::lex_state_prefix;

/// Return the sorted, deduplicated set of `grid-*` class-selector
/// tokens (grid container/cell + `datei-slot-*`) referenced by `selector`.
///
/// Tokens are returned WITHOUT the leading dot. `":not(.datei-slot-body)"`
/// yields `{"datei-slot-body"}` — the lexer does not understand `:not`
/// (design §4.2 lexical stance).
pub fn extract_grid_slot_tokens(selector: &str) -> BTreeSet<String> {
    let bytes = selector.as_bytes();
    let mut out = BTreeSet::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'.' {
            // Class-selector token starts here.
            let start = i + 1;
            let mut j = start;
            while j < bytes.len() && !is_class_terminator(bytes[j]) {
                j += 1;
            }
            if j > start {
                let tok = &selector[start..j];
                if is_grid_or_slot_class(tok) {
                    out.insert(tok.to_string());
                }
            }
            i = j;
        } else {
            i += 1;
        }
    }
    out
}

/// Bytes that end a CSS class-selector identifier. Matches the
/// client-side tokenizer's terminator set so the two stay in
/// lockstep.
fn is_class_terminator(b: u8) -> bool {
    matches!(
        b,
        b'[' | b'.' | b':' | b',' | b')' | b'>' | b'+' | b'~' | b' ' | b'\t' | b'\n' | b'\r'
    )
}

/// Classification of a variant selector's slot scope.
///
/// A variant carries at most one slot scope. This is a hard
/// architectural constraint: a CSS selector cannot have two
/// `.datei-slot-*` classes on the same element (a DOM node only has
/// one slot marker per stamp — although in practice slot markers
/// are stamped on every node in the subtree).
///
/// The canonical shape is a COMPOUND selector: the slot class sits
/// on the leading element of the selector, e.g. `tei-p.datei-slot-body`.
/// Rationale: `text_cell_events` in `src/viewer/render_chunk.rs` stamps
/// `datei-slot-{name}` on every rendered element inside the slot subtree,
/// INCLUDING the picker root. So `.datei-slot-body tei-p` (descendant
/// combinator, requires an ancestor with the class) would fail to
/// match the picker root itself; the compound form matches both the
/// root and any descendants of the same tag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlotScope {
    /// No `.datei-slot-*` token found at the leading position. The
    /// variant applies across all slots (unscoped).
    None,
    /// Exactly one leading `TAG.datei-slot-NAME` compound scope. The
    /// `String` holds `NAME` (without the `.datei-slot-` prefix).
    Named(String),
    /// Selector contains slot tokens but not in the canonical
    /// leading position (e.g. inside `:not(...)`, mid-selector, or
    /// multiple slot tokens). Chip-based rewriting is refused.
    Custom,
}

/// Classify the slot scope of a variant selector.
///
/// Canonical shape recognised: `TAG.datei-slot-NAME<rest>` where `TAG`
/// is a plain element identifier (letters, digits, `-`, `_`) and the
/// `.datei-slot-NAME` class sits IMMEDIATELY after the tag on the same
/// compound. Any other placement of a `.datei-slot-*` token → `Custom`.
pub fn variant_slot_scope(selector: &str) -> SlotScope {
    let selector = &selector[state_prefix_len(selector)..];
    let tokens = extract_grid_slot_tokens(selector);
    let slot_tokens: Vec<&String> = tokens.iter().filter(|t| t.starts_with(SLOT_CLASS_PREFIX)).collect();

    if slot_tokens.is_empty() {
        return SlotScope::None;
    }
    if slot_tokens.len() > 1 {
        return SlotScope::Custom;
    }

    let tok = slot_tokens[0];
    // Walk the leading tag identifier, then require an immediate
    // `.datei-slot-NAME` (no space, no combinator, no other class in
    // between). The tag chars are the inverse of `is_class_terminator`
    // minus `.` (which starts the class).
    let bytes = selector.as_bytes();
    let mut i = 0;
    while i < bytes.len() && is_ident_char(bytes[i]) {
        i += 1;
    }
    if i == 0 {
        // No leading tag → not canonical.
        return SlotScope::Custom;
    }
    let expected = format!(".{tok}");
    if selector[i..].starts_with(&expected) {
        // After the .datei-slot-NAME, the next char must be a legal
        // class terminator (or EOF) — otherwise we might have matched
        // .datei-slot-body-1 as .datei-slot-body, etc.
        let after = i + expected.len();
        let ok_boundary = after >= bytes.len() || is_class_terminator(bytes[after]);
        if ok_boundary {
            let name = tok.trim_start_matches(SLOT_CLASS_PREFIX).to_string();
            return SlotScope::Named(name);
        }
    }
    SlotScope::Custom
}

fn is_ident_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'-' || b == b'_'
}

/// Rewrite the leading slot scope of a variant selector.
///
/// The rewrite operates on the LEADING TAG of the selector by
/// splicing a `.datei-slot-NAME` class onto (or off) it:
///
/// - `new = Some(name)`: strip any existing `.datei-slot-X` from the leading compound, then insert
///   `.datei-slot-{name}` immediately after the leading tag.
/// - `new = None`: strip any existing `.datei-slot-X` from the leading compound; leave the rest of
///   the selector untouched.
///
/// Returns `None` when the selector is `SlotScope::Custom` — chip
/// editing must refuse to touch non-canonical selectors.
///
/// Examples:
///   `("tei-p", Some("body"))` → `"tei-p.datei-slot-body"`
///   `("tei-p.datei-slot-body", Some("lead"))` → `"tei-p.datei-slot-lead"`
///   `("tei-p.datei-slot-body", None)` → `"tei-p"`
///   `("tei-head[data-type=\"main\"]", Some("lead"))`
///     → `"tei-head.datei-slot-lead[data-type=\"main\"]"`
pub fn rewrite_variant_slot_scope(selector: &str, new: Option<&str>) -> Option<String> {
    // A leading reader-toggle state prefix stays in front, untouched.
    let (prefix, selector) = selector.split_at(state_prefix_len(selector));
    let rewritten = rewrite_unprefixed_slot_scope(selector, new)?;
    Some(format!("{prefix}{rewritten}"))
}

/// Byte length of the leading `[data-datei-toggle-…="…"]` state prefix and
/// the whitespace after it, or 0 when the selector has none. Lexical only:
/// the prefix is validated against the view's toggles elsewhere.
fn state_prefix_len(selector: &str) -> usize {
    let Some(Ok((_, _, after))) = lex_state_prefix(selector) else {
        return 0;
    };
    let spaces = after.len() - after.trim_start().len();
    if spaces == 0 {
        return 0;
    }
    selector.len() - after.len() + spaces
}

fn rewrite_unprefixed_slot_scope(selector: &str, new: Option<&str>) -> Option<String> {
    let scope = variant_slot_scope(selector);
    // A stripped selector is one with any leading .datei-slot-* class
    // removed from the leading compound. For None + Named we can
    // compute it; Custom refuses.
    let stripped = match &scope {
        SlotScope::None => selector.to_string(),
        SlotScope::Named(name) => {
            let bytes = selector.as_bytes();
            let mut i = 0;
            while i < bytes.len() && is_ident_char(bytes[i]) {
                i += 1;
            }
            let to_strip = format!(".{SLOT_CLASS_PREFIX}{name}");
            let mut out = String::with_capacity(selector.len());
            out.push_str(&selector[..i]);
            out.push_str(&selector[i + to_strip.len()..]);
            out
        }
        SlotScope::Custom => return None,
    };

    match new {
        None => Some(stripped),
        Some(name) => {
            // Insert `.datei-slot-{name}` right after the leading tag.
            let bytes = stripped.as_bytes();
            let mut i = 0;
            while i < bytes.len() && is_ident_char(bytes[i]) {
                i += 1;
            }
            if i == 0 {
                // Selector has no leading tag — refuse rather than
                // producing an invalid selector like `.datei-slot-x .foo`
                // (which would revert to descendant semantics and
                // wouldn't match the stamped root).
                return None;
            }
            let mut out = String::with_capacity(stripped.len() + name.len() + 10);
            out.push_str(&stripped[..i]);
            out.push('.');
            out.push_str(SLOT_CLASS_PREFIX);
            out.push_str(name);
            out.push_str(&stripped[i..]);
            Some(out)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prefix::TOGGLE_ATTR_PREFIX;

    #[test]
    fn a_state_prefix_stays_in_front_of_a_slot_scope_rewrite() {
        let pre = format!("[{TOGGLE_ATTR_PREFIX}notes=\"on\"] ");
        let scoped = rewrite_variant_slot_scope(&format!("{pre}tei-ab"), Some("links")).unwrap();
        assert_eq!(scoped, format!("{pre}tei-ab.datei-slot-links"));
        assert_eq!(variant_slot_scope(&scoped), SlotScope::Named("links".to_string()));
        assert_eq!(
            rewrite_variant_slot_scope(&scoped, Some("lead")).unwrap(),
            format!("{pre}tei-ab.datei-slot-lead")
        );
        assert_eq!(rewrite_variant_slot_scope(&scoped, None).unwrap(), format!("{pre}tei-ab"));
    }

    fn set(items: &[&str]) -> BTreeSet<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn empty_string_returns_empty_set() {
        assert!(extract_grid_slot_tokens("").is_empty());
    }

    #[test]
    fn plain_element_returns_empty_set() {
        assert!(extract_grid_slot_tokens("tei-p").is_empty());
    }

    #[test]
    fn single_slot_class_extracted() {
        assert_eq!(extract_grid_slot_tokens("tei-p.datei-slot-body"), set(&["datei-slot-body"]));
    }

    #[test]
    fn grid_and_slot_both_extracted() {
        assert_eq!(
            extract_grid_slot_tokens("tei-p.datei-slot-body.datei-grid"),
            set(&["datei-grid", "datei-slot-body"])
        );
    }

    #[test]
    fn not_pseudo_is_ignored_by_lexer() {
        assert_eq!(
            extract_grid_slot_tokens("tei-p:not(.datei-slot-body)"),
            set(&["datei-slot-body"])
        );
    }

    #[test]
    fn comma_separated_selectors_do_not_merge() {
        assert_eq!(
            extract_grid_slot_tokens("tei-p.datei-slot-body-1, tei-q.datei-slot-body-2"),
            set(&["datei-slot-body-1", "datei-slot-body-2"])
        );
    }

    #[test]
    fn datei_no_marker_is_not_a_grid_slot_token() {
        assert!(extract_grid_slot_tokens("tei-p.datei-no-rend").is_empty());
    }

    #[test]
    fn descendant_combinator_terminates_token() {
        assert_eq!(extract_grid_slot_tokens(".datei-slot-body tei-p"), set(&["datei-slot-body"]));
    }

    #[test]
    fn child_combinator_terminates_token() {
        assert_eq!(extract_grid_slot_tokens(".datei-grid > tei-p"), set(&["datei-grid"]));
    }

    #[test]
    fn attribute_selector_terminates_token() {
        assert_eq!(
            extract_grid_slot_tokens(".datei-slot-body[data-rend='italic']"),
            set(&["datei-slot-body"])
        );
    }

    #[test]
    fn duplicate_tokens_deduplicated() {
        assert_eq!(
            extract_grid_slot_tokens(".datei-slot-body, .datei-slot-body tei-p"),
            set(&["datei-slot-body"])
        );
    }

    #[test]
    fn slot_scope_none_for_plain_selector() {
        assert_eq!(variant_slot_scope("tei-p"), SlotScope::None);
    }

    #[test]
    fn slot_scope_none_when_no_slot_token() {
        assert_eq!(variant_slot_scope("tei-p.datei-grid"), SlotScope::None);
    }

    #[test]
    fn slot_scope_named_for_compound_scope() {
        assert_eq!(
            variant_slot_scope("tei-p.datei-slot-body"),
            SlotScope::Named("body".to_string())
        );
    }

    #[test]
    fn slot_scope_named_for_compound_scope_with_attribute() {
        assert_eq!(
            variant_slot_scope("tei-head.datei-slot-lead[data-type=\"main\"]"),
            SlotScope::Named("lead".to_string())
        );
    }

    #[test]
    fn slot_scope_named_for_compound_scope_with_extra_class() {
        // Compound with an extra non-slot class after datei-slot-body.
        assert_eq!(
            variant_slot_scope("tei-p.datei-slot-body.datei-no-rend"),
            SlotScope::Named("body".to_string())
        );
    }

    #[test]
    fn slot_scope_custom_for_descendant_combinator_shape() {
        // A descendant-combinator shape is Custom — it would not
        // match a picker root that carries the class itself. Users
        // who edit a selector to this shape by hand must edit it
        // out; the chip flow refuses to touch it.
        assert_eq!(variant_slot_scope(".datei-slot-body tei-p"), SlotScope::Custom);
    }

    #[test]
    fn slot_scope_custom_when_slot_class_not_on_leading_tag() {
        // Class in a later compound: tei-head then descendant tei-p
        // with the class. Not canonical.
        assert_eq!(variant_slot_scope("tei-head tei-p.datei-slot-body"), SlotScope::Custom);
    }

    #[test]
    fn slot_scope_custom_for_multiple_slot_tokens() {
        assert_eq!(variant_slot_scope("tei-p.datei-slot-a.datei-slot-b"), SlotScope::Custom);
    }

    #[test]
    fn slot_scope_custom_for_slot_inside_not() {
        assert_eq!(variant_slot_scope("tei-p:not(.datei-slot-body)"), SlotScope::Custom);
    }

    #[test]
    fn rewrite_appends_scope_on_unscoped_selector() {
        assert_eq!(
            rewrite_variant_slot_scope("tei-p", Some("body")),
            Some("tei-p.datei-slot-body".to_string())
        );
    }

    #[test]
    fn rewrite_replaces_existing_compound_scope() {
        assert_eq!(
            rewrite_variant_slot_scope("tei-p.datei-slot-body", Some("lead")),
            Some("tei-p.datei-slot-lead".to_string())
        );
    }

    #[test]
    fn rewrite_strips_scope_when_new_is_none() {
        assert_eq!(
            rewrite_variant_slot_scope("tei-p.datei-slot-body", None),
            Some("tei-p".to_string())
        );
    }

    #[test]
    fn rewrite_leaves_unscoped_selector_untouched_when_stripping() {
        assert_eq!(rewrite_variant_slot_scope("tei-p", None), Some("tei-p".to_string()));
    }

    #[test]
    fn rewrite_preserves_attribute_predicate_position() {
        // .datei-slot-lead is inserted BEFORE the attribute predicate,
        // right after the leading tag — so the attribute selector
        // still targets the same element.
        assert_eq!(
            rewrite_variant_slot_scope("tei-head[data-type=\"main\"]", Some("lead"),),
            Some("tei-head.datei-slot-lead[data-type=\"main\"]".to_string())
        );
    }

    #[test]
    fn rewrite_preserves_extra_classes_when_scoping() {
        // Non-slot classes on the leading tag are preserved and the
        // slot class is inserted immediately after the tag.
        assert_eq!(
            rewrite_variant_slot_scope("tei-p.datei-no-rend", Some("body")),
            Some("tei-p.datei-slot-body.datei-no-rend".to_string())
        );
    }

    #[test]
    fn rewrite_refuses_custom_selector() {
        assert_eq!(rewrite_variant_slot_scope(".datei-slot-body tei-p", Some("lead")), None);
        assert_eq!(rewrite_variant_slot_scope("tei-p:not(.datei-slot-body)", None), None);
        assert_eq!(
            rewrite_variant_slot_scope("tei-p.datei-slot-a.datei-slot-b", Some("lead")),
            None
        );
    }

    #[test]
    fn rewrite_refuses_selector_without_leading_tag() {
        // No leading tag → refuse rather than producing an invalid
        // selector.
        assert_eq!(rewrite_variant_slot_scope(".datei-no-rend", Some("body")), None);
    }
}

/// What a variant's selector jumps to: a TEI element, optionally
/// narrowed by one attribute predicate.
///
/// Deliberately coarser than the selector. Jump and highlight are
/// decoupled: jump only has to reach a chunk that contains
/// an occurrence, so it drops everything a node query cannot express.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JumpTarget {
    /// TEI local name, lowercased.
    pub element: String,
    /// Attribute name without the `data-` prefix, when the selector
    /// carries an attribute predicate.
    pub attr: Option<String>,
    /// Attribute value, when the predicate is `[data-x="y"]` rather than
    /// the presence-only `[data-x]`.
    pub value: Option<String>,
}

/// Parse a Layer-2 selector into the element (and optional attribute
/// predicate) a jump should look for.
///
/// This is **not** `selector_match::parse`. That matcher answers "does
/// this node match this rule exactly?" over a deliberately bounded
/// five-shape subset, and rejects anything outside it. Jump asks the much
/// weaker question "where does this element occur?", so it accepts every
/// selector the CSS layer can hold and discards what it cannot use:
///
/// | Selector | Jumps to | Dropped |
/// |---|---|---|
/// | `tei-add` | `add` | — |
/// | `tei-hi[data-rend="bold"]` | `hi` + `rend=bold` | — |
/// | `tei-gap[data-extent]` | `gap` + `extent` present | — |
/// | `tei-anchor::before` | `anchor` | the pseudo-element (it has no node) |
/// | `tei-head > tei-bibl` | `bibl` | the ancestor constraint |
/// | `tei-hi.datei-no-rend` | `hi` | the marker class |
///
/// The dropped parts are why a jump can land on a chunk whose occurrence
/// the *rule* would not style — accepted by §6.1, since highlighting is
/// allowed to be imprecise and the operator is inspecting, not asserting.
///
/// Returns `None` for a selector with no `tei-` element at all (e.g.
/// `:root`), which has nothing to jump to.
pub fn selector_jump_target(selector: &str) -> Option<JumpTarget> {
    // A comma list has no single subject. Picking one branch would
    // present an arbitrary choice as the answer, so decline instead —
    // "if we cannot decide for certain, we emit nothing".
    if selector.contains(',') {
        return None;
    }

    // Strip `:not(...)` BEFORE looking for an attribute predicate. A
    // negation body contains brackets, so splitting on `[` first would
    // capture the NEGATED predicate and invert the target: the jump
    // would land on precisely the nodes the rule excludes.
    let selector = crate::processing::css_parser::strip_not_blocks(selector);

    // The rule's subject is the RIGHTMOST compound: `tei-head > tei-bibl`
    // styles the `bibl`. Split on combinators and whitespace and keep the
    // last piece that names an element.
    let subject = selector
        .split(['>', '+', '~', ' ', '\t', '\n'])
        .rfind(|piece| piece.contains("tei-"))?
        .trim();

    // Attribute predicate, if any. Shared with the seed-time variant filter,
    // which needs the identical parse over the same grammar — see
    // `css_parser::attr_predicate`.
    let (head, attr, value) = crate::processing::css_parser::attr_predicate(subject);

    // Strip the pseudo-element (no node of its own) and any marker-class
    // chain, then the `tei-` prefix.
    let element = head.split([':', '.']).next()?.trim().strip_prefix("tei-")?.to_lowercase();

    if element.is_empty() {
        return None;
    }
    Some(JumpTarget { element, attr, value })
}

#[cfg(test)]
mod jump_target_tests {
    use super::*;

    fn t(selector: &str) -> (String, Option<String>, Option<String>) {
        let j = selector_jump_target(selector).expect("parses");
        (j.element, j.attr, j.value)
    }

    #[test]
    fn bare_element() {
        assert_eq!(t("tei-add"), ("add".into(), None, None));
        assert_eq!(t("tei-pers-name"), ("pers-name".into(), None, None));
    }

    /// A pseudo-element has no node of its own, so it jumps via its base.
    #[test]
    fn pseudo_elements_jump_via_their_base() {
        assert_eq!(t("tei-anchor::before"), ("anchor".into(), None, None));
        assert_eq!(t("tei-w::after"), ("w".into(), None, None));
        // lightningcss normalises `::after` to `:after`.
        assert_eq!(t("tei-w:after"), ("w".into(), None, None));
    }

    /// §6.1: the ancestor constraint is dropped — jump reaches the
    /// subject element, and highlighting there may be imprecise.
    #[test]
    fn combinators_resolve_to_the_rightmost_subject() {
        assert_eq!(t("tei-head > tei-bibl"), ("bibl".into(), None, None));
        assert_eq!(t("tei-note > tei-bibl"), ("bibl".into(), None, None));
        assert_eq!(t("tei-div tei-p"), ("p".into(), None, None));
        assert_eq!(t("tei-teiheader tei-edition::before"), ("edition".into(), None, None));
    }

    #[test]
    fn attribute_predicates_narrow_the_target() {
        assert_eq!(
            t(r#"tei-hi[data-rend="bold"]"#),
            ("hi".into(), Some("rend".into()), Some("bold".into()))
        );
        // Presence-only: an attribute with any value.
        assert_eq!(t("tei-gap[data-extent]"), ("gap".into(), Some("extent".into()), None));
        // Predicate AND pseudo-element together.
        assert_eq!(t("tei-gap[data-extent]::before"), ("gap".into(), Some("extent".into()), None));
        assert_eq!(
            t(r#"tei-div[data-type="title_page"]"#),
            ("div".into(), Some("type".into()), Some("title_page".into()))
        );
    }

    /// Marker classes are a cascade-preservation device, not a node
    /// property a jump can query — dropped.
    #[test]
    fn marker_class_chains_are_dropped() {
        assert_eq!(t("tei-hi.datei-no-rend.datei-no-rendition"), ("hi".into(), None, None));
    }

    /// A value may contain the characters used as separators elsewhere,
    /// so the predicate has to be read before any trimming.
    #[test]
    fn a_value_containing_separators_survives() {
        assert_eq!(
            t(r##"tei-persname[data-ref="#KELLER.G"]"##),
            ("persname".into(), Some("ref".into()), Some("#KELLER.G".to_string()))
        );
        assert_eq!(
            t(r#"tei-lb[data-n="004"]"#),
            ("lb".into(), Some("n".into()), Some("004".into()))
        );
    }

    /// Real Layer-2 rows in `054e3e42` carry leftover CSS comment tails
    /// and embedded newlines (an extractor artefact). The parse must find
    /// the element rather than produce garbage from the noise.
    #[test]
    fn a_selector_with_a_comment_tail_and_newlines_still_resolves() {
        assert_eq!(t("*) gt 1 */\n\n\n\ntei-corr::before"), ("corr".into(), None, None));
        assert_eq!(t("*) gt 1 */\n\n\n\ntei-sic::before"), ("sic".into(), None, None));
    }

    /// ⚠️ The inversion case. A `:not()` body contains brackets, so parsing
    /// the attribute predicate before stripping the negation captures the
    /// EXCLUDED value — the jump would then land on exactly the nodes the
    /// rule does not style. `src/odd/predicate_css.rs` emits these, so the
    /// input is real even where a given corpus happens not to contain one.
    #[test]
    fn a_negated_predicate_is_dropped_not_inverted() {
        assert_eq!(
            t(r#"tei-hi:not([data-rend="bold"])"#),
            ("hi".into(), None, None),
            "the negated predicate must be DROPPED — returning \
             `rend=bold` would target the complement of the rule"
        );
        assert_eq!(t("tei-hi:not([data-rendition])"), ("hi".into(), None, None));
        // The analyser emits chained negations.
        assert_eq!(
            t(r#"tei-hi:not([data-rendition]):not([data-rend="bold"])"#),
            ("hi".into(), None, None)
        );
        // A real predicate alongside a negation: keep the real one.
        assert_eq!(
            t(r#"tei-hi[data-rend="antiqua"]:not([data-rendition])"#),
            ("hi".into(), Some("rend".into()), Some("antiqua".into())),
            "a positive predicate survives; only the negation is dropped"
        );
    }

    /// A comma list has no single subject, so guessing one would present an
    /// arbitrary branch as the answer.
    #[test]
    fn a_comma_list_has_no_single_jump_target() {
        assert_eq!(selector_jump_target("tei-add, tei-del"), None);
        assert_eq!(selector_jump_target("tei-hi, tei-emph::before"), None);
    }

    #[test]
    fn selectors_with_no_element_have_nothing_to_jump_to() {
        assert_eq!(selector_jump_target(":root"), None);
        assert_eq!(selector_jump_target("body"), None);
        assert_eq!(selector_jump_target(""), None);
    }
}
