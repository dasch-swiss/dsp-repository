//! Table-driven unit tests for the label-generator evaluator (v17).
//!
//! Covers evaluator contract:
//! 1. Text parts emitted verbatim.
//! 2. AttributeRef with Value mode reads raw attribute.
//! 3. Missing attribute → empty string (folded silently).
//! 4. AttrRegex::Match extracts substring (named `out` group → group 1 → full match); non-match
//!    yields empty string.
//! 5. AttrRegex::Sub runs `replace_all`; non-matching input passes through unchanged (this is the
//!    idiomatic "strip leading zeros" replacement now that the dedicated flag is gone).
//! 6. AttrMode::Name → attribute name if present, else empty; regex is ignored in Name mode.
//! 7. Target::ElementByOccurrence resolves First / Last / Nth.
//! 8. Counter parts render the 1-based sibling ordinal from `EvalContext::counter`, or empty string
//!    when None.
//!
//! These tests exercise only the pure evaluator; they do not touch
//! the IR or the database.

use std::collections::HashMap;
use std::sync::Arc;

use datei_core::config::{
    AncestorOccurrence, AttrMode, AttrRegex, DescendantStep, LabelGenerator, LabelPart, Occurrence, Target,
};
use datei_core::ir::types::{SlotPickerAttribute, SlotPickerAttributeOp};
use datei_core::processing::label_generator::{
    evaluate, evaluate_with, AncestorContext, AttrView, EvalContext, RegexCache,
};

// -----------------------------------------------------------------
// Helpers
// -----------------------------------------------------------------

fn attrs(pairs: &[(&str, &str)]) -> AttrView {
    pairs.iter().map(|(k, v)| ((*k).to_string(), (*v).to_string())).collect()
}

fn ctx_in_scope(pairs: &[(&str, &str)]) -> EvalContext {
    EvalContext::from_in_scope(attrs(pairs))
}

fn text(s: &str) -> LabelPart {
    LabelPart::Text { value: s.to_string() }
}

fn attr_in_scope(name: &str, mode: AttrMode, regex: Option<AttrRegex>) -> LabelPart {
    LabelPart::AttributeRef {
        target: Target::InScope,
        attribute: name.to_string(),
        mode,
        regex,
    }
}

fn gen(parts: Vec<LabelPart>) -> LabelGenerator {
    LabelGenerator { parts, ..Default::default() }
}

fn re_match(pat: &str) -> AttrRegex {
    AttrRegex::Match { pattern: pat.to_string() }
}

fn re_sub(pat: &str, repl: &str) -> AttrRegex {
    AttrRegex::Sub { pattern: pat.to_string(), replacement: repl.to_string() }
}

// -----------------------------------------------------------------
// 1. Text-only labels
// -----------------------------------------------------------------

#[test]
fn text_only_emitted_verbatim() {
    let g = gen(vec![text("Hello"), text(" "), text("world")]);
    assert_eq!(evaluate(&g, &EvalContext::default()), "Hello world");
}

#[test]
fn empty_label_generator_yields_empty_string() {
    assert_eq!(evaluate(&gen(vec![]), &EvalContext::default()), "");
}

// -----------------------------------------------------------------
// 2. Simple attribute reference (Value mode, no transforms)
// -----------------------------------------------------------------

#[test]
fn attribute_ref_value_mode_reads_raw() {
    let ctx = ctx_in_scope(&[("n", "42")]);
    let g = gen(vec![text("Page "), attr_in_scope("n", AttrMode::Value, None)]);
    assert_eq!(evaluate(&g, &ctx), "Page 42");
}

// -----------------------------------------------------------------
// 3. Missing attribute → empty string
// -----------------------------------------------------------------

#[test]
fn missing_attribute_yields_empty_part() {
    let ctx = ctx_in_scope(&[("other", "x")]);
    let g = gen(vec![text("Page "), attr_in_scope("n", AttrMode::Value, None)]);
    assert_eq!(evaluate(&g, &ctx), "Page ");
}

#[test]
fn missing_attribute_name_mode_yields_empty() {
    let ctx = ctx_in_scope(&[]);
    let g = gen(vec![attr_in_scope("rend", AttrMode::Name, None)]);
    assert_eq!(evaluate(&g, &ctx), "");
}

// -----------------------------------------------------------------
// 4. AttrRegex::Match — extract substring
// -----------------------------------------------------------------

#[test]
fn regex_match_no_match_yields_empty() {
    let ctx = ctx_in_scope(&[("n", "foo")]);
    let g = gen(vec![attr_in_scope("n", AttrMode::Value, Some(re_match(r"\d+")))]);
    assert_eq!(evaluate(&g, &ctx), "");
}

#[test]
fn regex_match_full_match_returns_full_match() {
    let ctx = ctx_in_scope(&[("n", "abc42def")]);
    let g = gen(vec![attr_in_scope("n", AttrMode::Value, Some(re_match(r"\d+")))]);
    assert_eq!(evaluate(&g, &ctx), "42");
}

#[test]
fn regex_match_with_group_returns_group_one() {
    let ctx = ctx_in_scope(&[("n", "page-15")]);
    let g = gen(vec![attr_in_scope("n", AttrMode::Value, Some(re_match(r"page-(\d+)")))]);
    assert_eq!(evaluate(&g, &ctx), "15");
}

#[test]
fn regex_match_named_group_is_not_special_group_one_wins() {
    // Post-YAGNI (2026-07-08): the named-`out` capture group ladder
    // is gone. Group 1 always wins over a later named capture; the
    // name has no semantic role.
    let ctx = ctx_in_scope(&[("n", "page-15-suffix")]);
    let g = gen(vec![attr_in_scope(
        "n",
        AttrMode::Value,
        Some(re_match(r"page-(\d+)-(?P<out>\w+)")),
    )]);
    assert_eq!(evaluate(&g, &ctx), "15");
}

#[test]
fn invalid_match_regex_yields_empty() {
    let ctx = ctx_in_scope(&[("n", "42")]);
    // Unbalanced bracket → compile failure
    let g = gen(vec![attr_in_scope("n", AttrMode::Value, Some(re_match(r"[")))]);
    assert_eq!(evaluate(&g, &ctx), "");
}

// -----------------------------------------------------------------
// 5. AttrRegex::Sub — replace-all
// -----------------------------------------------------------------

#[test]
fn regex_sub_strips_leading_zeros() {
    // The idiomatic replacement for the removed `strip_leading_zeros` flag.
    let ctx = ctx_in_scope(&[("n", "007")]);
    let g = gen(vec![attr_in_scope("n", AttrMode::Value, Some(re_sub(r"^0+", "")))]);
    assert_eq!(evaluate(&g, &ctx), "7");
}

#[test]
fn regex_sub_no_match_passes_through() {
    let ctx = ctx_in_scope(&[("n", "abc")]);
    let g = gen(vec![attr_in_scope("n", AttrMode::Value, Some(re_sub(r"^0+", "")))]);
    assert_eq!(evaluate(&g, &ctx), "abc");
}

#[test]
fn regex_sub_replacement_template_group_one() {
    let ctx = ctx_in_scope(&[("n", "page-15")]);
    let g = gen(vec![attr_in_scope("n", AttrMode::Value, Some(re_sub(r"page-(\d+)", "$1")))]);
    assert_eq!(evaluate(&g, &ctx), "15");
}

#[test]
fn invalid_sub_regex_yields_empty() {
    let ctx = ctx_in_scope(&[("n", "42")]);
    let g = gen(vec![attr_in_scope("n", AttrMode::Value, Some(re_sub(r"[", "")))]);
    assert_eq!(evaluate(&g, &ctx), "");
}

// -----------------------------------------------------------------
// 6. AttrMode::Name
// -----------------------------------------------------------------

#[test]
fn attr_mode_name_emits_attribute_name_when_present() {
    let ctx = ctx_in_scope(&[("rend", "italic")]);
    let g = gen(vec![attr_in_scope("rend", AttrMode::Name, None)]);
    assert_eq!(evaluate(&g, &ctx), "rend");
}

#[test]
fn attr_mode_name_ignores_regex() {
    // Regex only applies to the value; in Name mode it's irrelevant
    // — the emitted string is always the attribute name.
    let ctx = ctx_in_scope(&[("rend", "italic")]);
    let g = gen(vec![attr_in_scope("rend", AttrMode::Name, Some(re_match(r"\d+")))]);
    assert_eq!(evaluate(&g, &ctx), "rend");
}

// -----------------------------------------------------------------
// 7. Target::ElementByOccurrence
// -----------------------------------------------------------------

/// A descendant's occurrences, each as its attributes `(name, value)`.
type Occurrences<'a> = Vec<Vec<(&'a str, &'a str)>>;

fn ctx_with_descendants(in_scope: &[(&str, &str)], descendants: &[(&str, Occurrences)]) -> EvalContext {
    let mut map = HashMap::new();
    for (name, occurrences) in descendants {
        let list: Vec<AttrView> = occurrences.iter().map(|pairs| attrs(pairs)).collect();
        map.insert((*name).to_string(), list);
    }
    EvalContext {
        in_scope: attrs(in_scope),
        descendants: map,
        counter: None,
        ..Default::default()
    }
}

#[test]
fn occurrence_first_picks_first_descendant() {
    let ctx = ctx_with_descendants(&[], &[("pb", vec![vec![("n", "10")], vec![("n", "11")], vec![("n", "12")]])]);
    let g = gen(vec![LabelPart::AttributeRef {
        target: Target::ElementByOccurrence { name: "pb".to_string(), occurrence: Occurrence::First },
        attribute: "n".to_string(),
        mode: AttrMode::Value,
        regex: None,
    }]);
    assert_eq!(evaluate(&g, &ctx), "10");
}

#[test]
fn occurrence_last_picks_last_descendant() {
    let ctx = ctx_with_descendants(&[], &[("pb", vec![vec![("n", "10")], vec![("n", "11")], vec![("n", "12")]])]);
    let g = gen(vec![LabelPart::AttributeRef {
        target: Target::ElementByOccurrence { name: "pb".to_string(), occurrence: Occurrence::Last },
        attribute: "n".to_string(),
        mode: AttrMode::Value,
        regex: None,
    }]);
    assert_eq!(evaluate(&g, &ctx), "12");
}

#[test]
fn occurrence_nth_is_one_indexed() {
    let ctx = ctx_with_descendants(&[], &[("pb", vec![vec![("n", "10")], vec![("n", "11")], vec![("n", "12")]])]);
    let g = gen(vec![LabelPart::AttributeRef {
        target: Target::ElementByOccurrence {
            name: "pb".to_string(),
            occurrence: Occurrence::Nth { index: 2 },
        },
        attribute: "n".to_string(),
        mode: AttrMode::Value,
        regex: None,
    }]);
    assert_eq!(evaluate(&g, &ctx), "11");
}

#[test]
fn occurrence_out_of_range_yields_empty() {
    let ctx = ctx_with_descendants(&[], &[("pb", vec![vec![("n", "10")]])]);
    let g = gen(vec![LabelPart::AttributeRef {
        target: Target::ElementByOccurrence {
            name: "pb".to_string(),
            occurrence: Occurrence::Nth { index: 99 },
        },
        attribute: "n".to_string(),
        mode: AttrMode::Value,
        regex: None,
    }]);
    assert_eq!(evaluate(&g, &ctx), "");
}

#[test]
fn occurrence_missing_element_yields_empty() {
    let ctx = ctx_in_scope(&[]);
    let g = gen(vec![LabelPart::AttributeRef {
        target: Target::ElementByOccurrence { name: "pb".to_string(), occurrence: Occurrence::First },
        attribute: "n".to_string(),
        mode: AttrMode::Value,
        regex: None,
    }]);
    assert_eq!(evaluate(&g, &ctx), "");
}

// -----------------------------------------------------------------
// 8. Counter part
// -----------------------------------------------------------------

#[test]
fn counter_renders_1_based_ordinal() {
    let ctx = EvalContext {
        in_scope: attrs(&[]),
        descendants: HashMap::new(),
        counter: Some(3),
        ..Default::default()
    };
    let g = gen(vec![text("#"), LabelPart::Counter]);
    assert_eq!(evaluate(&g, &ctx), "#3");
}

#[test]
fn counter_none_yields_empty_string() {
    let ctx = EvalContext {
        in_scope: attrs(&[]),
        descendants: HashMap::new(),
        counter: None,
        ..Default::default()
    };
    let g = gen(vec![text("Item "), LabelPart::Counter, text(".")]);
    // Counter contributes empty; surrounding text stays.
    assert_eq!(evaluate(&g, &ctx), "Item .");
}

// -----------------------------------------------------------------
// 9. Composed label with multiple parts
// -----------------------------------------------------------------

#[test]
fn composed_text_and_attribute() {
    let ctx = ctx_in_scope(&[("n", "007"), ("xml:id", "letter-1")]);
    let g = gen(vec![
        text("Letter "),
        attr_in_scope("n", AttrMode::Value, Some(re_sub(r"^0+", ""))),
        text(" ("),
        attr_in_scope("xml:id", AttrMode::Value, None),
        text(")"),
    ]);
    assert_eq!(evaluate(&g, &ctx), "Letter 7 (letter-1)");
}

#[test]
fn composed_label_with_missing_middle_part() {
    // Missing attribute contributes empty; surrounding text stays.
    let ctx = ctx_in_scope(&[("n", "5")]);
    let g = gen(vec![
        text("["),
        attr_in_scope("missing", AttrMode::Value, None),
        text("] "),
        attr_in_scope("n", AttrMode::Value, None),
    ]);
    assert_eq!(evaluate(&g, &ctx), "[] 5");
}

// -----------------------------------------------------------------
// 10. ElementText parts (PR-B item B)
// -----------------------------------------------------------------

#[test]
fn element_text_in_scope_emits_text_run() {
    let ctx = EvalContext {
        in_scope_text: Some("Chapter One".to_string()),
        ..Default::default()
    };
    let g = gen(vec![LabelPart::ElementText { target: Target::InScope, regex: None }]);
    assert_eq!(evaluate(&g, &ctx), "Chapter One");
}

#[test]
fn element_text_in_scope_none_yields_empty() {
    // No text supplied → empty part, folded silently.
    let ctx = EvalContext::default();
    let g = gen(vec![
        text("["),
        LabelPart::ElementText { target: Target::InScope, regex: None },
        text("]"),
    ]);
    assert_eq!(evaluate(&g, &ctx), "[]");
}

#[test]
fn element_text_applies_regex() {
    let ctx = EvalContext {
        in_scope_text: Some("  Heading 42  ".to_string()),
        ..Default::default()
    };
    let g = gen(vec![LabelPart::ElementText {
        target: Target::InScope,
        regex: Some(re_match(r"\d+")),
    }]);
    assert_eq!(evaluate(&g, &ctx), "42");
}

#[test]
fn element_text_descendant_by_occurrence() {
    use std::collections::HashMap;
    let mut descendants: HashMap<String, Vec<AttrView>> = HashMap::new();
    descendants.insert("head".to_string(), vec![attrs(&[]), attrs(&[])]);
    let mut descendant_text: HashMap<String, Vec<String>> = HashMap::new();
    descendant_text.insert("head".to_string(), vec!["First head".to_string(), "Second head".to_string()]);
    let ctx = EvalContext { descendants, descendant_text, ..Default::default() };
    let g = gen(vec![LabelPart::ElementText {
        target: Target::ElementByOccurrence { name: "head".to_string(), occurrence: Occurrence::Last },
        regex: None,
    }]);
    assert_eq!(evaluate(&g, &ctx), "Second head");
}

#[test]
fn element_text_finds_a_descendant_named_with_capitals() {
    use std::collections::HashMap;
    let mut descendants: HashMap<String, Vec<AttrView>> = HashMap::new();
    descendants.insert("listbibl".to_string(), vec![attrs(&[])]);
    let mut descendant_text: HashMap<String, Vec<String>> = HashMap::new();
    descendant_text.insert("listbibl".to_string(), vec!["Meier Briefe".to_string()]);
    let ctx = EvalContext { descendants, descendant_text, ..Default::default() };
    let g = gen(vec![LabelPart::ElementText {
        target: Target::ElementByOccurrence { name: "listBibl".to_string(), occurrence: Occurrence::First },
        regex: None,
    }]);
    assert_eq!(evaluate(&g, &ctx), "Meier Briefe");
}

// -----------------------------------------------------------------
// 11. Occurrence::Specific — attribute-predicate filter (PR-B item C)
// -----------------------------------------------------------------

#[test]
fn occurrence_specific_picks_first_matching_descendant() {
    use datei_core::ir::types::{SlotPickerAttribute, SlotPickerAttributeOp};
    let ctx = ctx_with_descendants(
        &[],
        &[(
            "pb",
            vec![
                vec![("n", "1"), ("type", "recto")],
                vec![("n", "2"), ("type", "verso")],
                vec![("n", "3"), ("type", "verso")],
            ],
        )],
    );
    let g = gen(vec![LabelPart::AttributeRef {
        target: Target::ElementByOccurrence {
            name: "pb".to_string(),
            occurrence: Occurrence::Specific {
                filter: vec![SlotPickerAttribute {
                    attr: "type".to_string(),
                    op: SlotPickerAttributeOp::Eq,
                    value: Some("verso".to_string()),
                }],
            },
        },
        attribute: "n".to_string(),
        mode: AttrMode::Value,
        regex: None,
    }]);
    // First descendant whose @type='verso' is the second pb (n=2).
    assert_eq!(evaluate(&g, &ctx), "2");
}

#[test]
fn occurrence_specific_no_match_yields_empty() {
    use datei_core::ir::types::{SlotPickerAttribute, SlotPickerAttributeOp};
    let ctx = ctx_with_descendants(&[], &[("pb", vec![vec![("n", "1")]])]);
    let g = gen(vec![LabelPart::AttributeRef {
        target: Target::ElementByOccurrence {
            name: "pb".to_string(),
            occurrence: Occurrence::Specific {
                filter: vec![SlotPickerAttribute {
                    attr: "type".to_string(),
                    op: SlotPickerAttributeOp::Present,
                    value: None,
                }],
            },
        },
        attribute: "n".to_string(),
        mode: AttrMode::Value,
        regex: None,
    }]);
    assert_eq!(evaluate(&g, &ctx), "");
}

// -----------------------------------------------------------------
// 12. Serde round-trip for the new wire shapes
// -----------------------------------------------------------------

#[test]
fn serde_roundtrip_element_text_and_specific() {
    use datei_core::ir::types::{SlotPickerAttribute, SlotPickerAttributeOp};
    let g = gen(vec![
        LabelPart::ElementText { target: Target::InScope, regex: None },
        LabelPart::AttributeRef {
            target: Target::ElementByOccurrence {
                name: "pb".to_string(),
                occurrence: Occurrence::Specific {
                    filter: vec![SlotPickerAttribute {
                        attr: "type".to_string(),
                        op: SlotPickerAttributeOp::Eq,
                        value: Some("verso".to_string()),
                    }],
                },
            },
            attribute: "n".to_string(),
            mode: AttrMode::Value,
            regex: None,
        },
    ]);
    let json = serde_json::to_string(&g).expect("serialize");
    // Wire tags are snake_case.
    assert!(json.contains("\"element_text\""));
    assert!(json.contains("\"specific\""));
    let back: LabelGenerator = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back, g);
}

// -----------------------------------------------------------------
// 13. Auto-routing: ElementByOccurrence naming the split element reaches the in-scope (chunk-root)
//     node itself.
//
// The editor no longer emits Target::InScope; it always emits
// ElementByOccurrence{name, occurrence}. When `name` equals the chunk
// root's element name, the evaluator prepends the in-scope node as
// occurrence 0 (document order) ahead of same-named descendants. This
// is what makes "split at <pb>, label with element pb + attr n" read
// the split pb's own @n — the common page-number case.
// -----------------------------------------------------------------

/// Context modelling a `<pb>`-split chunk: the in-scope node IS the
/// split `<pb>` (element name "pb", attrs `in_scope`), plus any
/// same-or-other-named descendants.
fn ctx_split(in_scope_name: &str, in_scope: &[(&str, &str)], descendants: &[(&str, Occurrences)]) -> EvalContext {
    let mut map = HashMap::new();
    for (name, occ) in descendants {
        let list: Vec<AttrView> = occ.iter().map(|p| attrs(p)).collect();
        map.insert((*name).to_string(), list);
    }
    EvalContext {
        in_scope: attrs(in_scope),
        in_scope_element_name: Some(in_scope_name.to_string()),
        descendants: map,
        counter: None,
        ..Default::default()
    }
}

fn attr_occ(name: &str, occ: Occurrence, attribute: &str) -> LabelPart {
    LabelPart::AttributeRef {
        target: Target::ElementByOccurrence { name: name.to_string(), occurrence: occ },
        attribute: attribute.to_string(),
        mode: AttrMode::Value,
        regex: None,
    }
}

// THE KEY TEST: split at <pb>, part = element pb + attr n (First) →
// the split pb's own @n (the page number), via auto-routing — NOT a
// descendant pb.
#[test]
fn autoroute_split_element_first_reads_in_scope_node() {
    // In-scope pb has n=42; a descendant pb (the NEXT page) has n=43.
    let ctx = ctx_split("pb", &[("n", "42")], &[("pb", vec![vec![("n", "43")]])]);
    let g = gen(vec![text("Page "), attr_occ("pb", Occurrence::First, "n")]);
    assert_eq!(evaluate(&g, &ctx), "Page 42");
}

// Element text run of the split element likewise reads the in-scope
// node's text via auto-routing.
#[test]
fn autoroute_split_element_first_reads_in_scope_text() {
    let ctx = EvalContext {
        in_scope: attrs(&[]),
        in_scope_element_name: Some("head".to_string()),
        in_scope_text: Some("Chapter One".to_string()),
        descendants: {
            let mut m = HashMap::new();
            m.insert("head".to_string(), vec![attrs(&[])]);
            m
        },
        descendant_text: {
            let mut m = HashMap::new();
            m.insert("head".to_string(), vec!["Subhead".to_string()]);
            m
        },
        counter: None,
        descendant_depth: HashMap::new(),
        ancestors: HashMap::new(),
    };
    let g = gen(vec![LabelPart::ElementText {
        target: Target::ElementByOccurrence { name: "head".to_string(), occurrence: Occurrence::First },
        regex: None,
    }]);
    assert_eq!(evaluate(&g, &ctx), "Chapter One");
}

// Nth/Last cross the combined [root ++ descendants] list: Nth{2} and
// Last both reach the descendant when the root is occurrence 1.
#[test]
fn autoroute_nth_and_last_span_root_plus_descendants() {
    let ctx = ctx_split("pb", &[("n", "42")], &[("pb", vec![vec![("n", "43")], vec![("n", "44")]])]);
    // Occurrence 1 = root (42), 2 = first descendant (43), 3/Last = 44.
    let g2 = gen(vec![attr_occ("pb", Occurrence::Nth { index: 2 }, "n")]);
    assert_eq!(evaluate(&g2, &ctx), "43");
    let gl = gen(vec![attr_occ("pb", Occurrence::Last, "n")]);
    assert_eq!(evaluate(&gl, &ctx), "44");
}

// A non-split element referenced by occurrence still reads descendants
// only (root is a <pb>, part names <fw>) — auto-routing does not fire.
#[test]
fn autoroute_non_split_element_reads_descendants_only() {
    let ctx = ctx_split("pb", &[("n", "42")], &[("fw", vec![vec![("n", "hdr")]])]);
    let g = gen(vec![attr_occ("fw", Occurrence::First, "n")]);
    assert_eq!(evaluate(&g, &ctx), "hdr");
}

// Specific-by-filter includes the root as a candidate: a filter that
// only the root satisfies selects the root.
#[test]
fn autoroute_specific_filter_matches_root() {
    use datei_core::ir::types::{SlotPickerAttribute, SlotPickerAttributeOp};
    let ctx = ctx_split(
        "pb",
        &[("n", "42"), ("type", "recto")],
        &[("pb", vec![vec![("n", "43"), ("type", "verso")]])],
    );
    let g = gen(vec![LabelPart::AttributeRef {
        target: Target::ElementByOccurrence {
            name: "pb".to_string(),
            occurrence: Occurrence::Specific {
                filter: vec![SlotPickerAttribute {
                    attr: "type".to_string(),
                    op: SlotPickerAttributeOp::Eq,
                    value: Some("recto".to_string()),
                }],
            },
        },
        attribute: "n".to_string(),
        mode: AttrMode::Value,
        regex: None,
    }]);
    assert_eq!(evaluate(&g, &ctx), "42");
}

// When in_scope_element_name is None (value-variant context), an
// ElementByOccurrence part reads descendants only — no root prepend.
#[test]
fn autoroute_absent_when_no_in_scope_element_name() {
    let ctx = ctx_with_descendants(&[("n", "root")], &[("pb", vec![vec![("n", "d1")]])]);
    // ctx has no in_scope_element_name → First = descendant, not root.
    let g = gen(vec![attr_occ("pb", Occurrence::First, "n")]);
    assert_eq!(evaluate(&g, &ctx), "d1");
}

// -----------------------------------------------------------------
// Depth-selected occurrences (`Occurrence::FirstAtDepth`)
//
// The positional selectors search every descendant at once, so on a
// declaration nesting one element name at two levels they take
// whichever comes first in document order — which is the deeper one
// when the nest precedes the sibling. Depth is what tells the two
// apart.
// -----------------------------------------------------------------

/// `<w><bibl><abbr>nested</abbr></bibl><abbr>own</abbr></w>` — the
/// nested occurrence is first in document order, the scope root's own
/// child is second.
fn ctx_nested_then_own() -> EvalContext {
    EvalContext {
        in_scope: attrs(&[]),
        descendants: HashMap::from([("abbr".to_string(), vec![attrs(&[("k", "nested")]), attrs(&[("k", "own")])])]),
        descendant_depth: HashMap::from([("abbr".to_string(), vec![2_u32, 1])]),
        ..Default::default()
    }
}

fn pick(ctx: &EvalContext, occurrence: Occurrence) -> String {
    evaluate(
        &LabelGenerator {
            inject_at: Default::default(),
            parts: vec![LabelPart::AttributeRef {
                target: Target::ElementByOccurrence { name: "abbr".to_string(), occurrence },
                attribute: "k".to_string(),
                mode: AttrMode::Value,
                regex: None,
            }],
        },
        ctx,
    )
}

#[test]
fn first_at_depth_picks_the_scope_root_s_own_child() {
    assert_eq!(pick(&ctx_nested_then_own(), Occurrence::FirstAtDepth { depth: 1 }), "own");
}

/// The bug this variant exists for: `First` takes the nested one,
/// because document order is all it has to go on.
#[test]
fn first_still_picks_the_nested_occurrence() {
    assert_eq!(pick(&ctx_nested_then_own(), Occurrence::First), "nested");
}

#[test]
fn first_at_depth_reaches_a_deeper_level_when_asked() {
    assert_eq!(pick(&ctx_nested_then_own(), Occurrence::FirstAtDepth { depth: 2 }), "nested");
}

#[test]
fn a_depth_no_occurrence_sits_at_selects_nothing() {
    assert_eq!(pick(&ctx_nested_then_own(), Occurrence::FirstAtDepth { depth: 7 }), "");
}

/// A caller that computes no depths must not accidentally satisfy a
/// depth selector — it finds nothing rather than the wrong occurrence.
#[test]
fn without_depths_a_depth_selector_finds_nothing() {
    let ctx = ctx_with_descendants(&[], &[("abbr", vec![vec![("k", "only")]])]);
    assert_eq!(pick(&ctx, Occurrence::FirstAtDepth { depth: 1 }), "");
    assert_eq!(pick(&ctx, Occurrence::First), "only", "while First still works");
}

/// The scope root is prepended at depth 0, so `depth: 1` never
/// selects it — "its child" means the child.
#[test]
fn the_scope_root_itself_sits_at_depth_zero() {
    let ctx = EvalContext {
        in_scope: attrs(&[("k", "root")]),
        in_scope_element_name: Some("abbr".to_string()),
        descendants: HashMap::from([("abbr".to_string(), vec![attrs(&[("k", "child")])])]),
        descendant_depth: HashMap::from([("abbr".to_string(), vec![1_u32])]),
        ..Default::default()
    };
    assert_eq!(pick(&ctx, Occurrence::FirstAtDepth { depth: 1 }), "child");
    assert_eq!(pick(&ctx, Occurrence::FirstAtDepth { depth: 0 }), "root");
    assert_eq!(pick(&ctx, Occurrence::First), "root", "auto-routing unchanged");
}

/// The value-variant render path builds its context with
/// `from_in_scope`, which populates no descendants — so an
/// `ElementByOccurrence` target finds nothing there whatever the
/// occurrence form, depth included. Pinned because Phase 1 widened
/// the occurrence machinery and this is the other consumer of it:
/// the property that makes the widening unable to reach this path is
/// the absence of descendants, not anything about the selectors.
#[test]
fn the_value_variant_context_has_no_descendants_to_select_from() {
    let ctx = EvalContext::from_in_scope(attrs(&[("k", "in-scope")]));
    assert!(ctx.descendants.is_empty());
    assert!(ctx.descendant_depth.is_empty());

    for occurrence in [
        Occurrence::First,
        Occurrence::Last,
        Occurrence::Nth { index: 1 },
        Occurrence::FirstAtDepth { depth: 1 },
    ] {
        assert_eq!(
            pick(&ctx, occurrence.clone()),
            "",
            "{occurrence:?} must find nothing in a value-variant context"
        );
    }
}

/// The trap the `Option` closes: with no depths recorded, folding
/// "unknown" to 0 would make `FirstAtDepth { depth: 0 }` select index
/// 0 — `First` by another name, and indistinguishable from a genuine
/// depth-0 match. Unknown matches nothing instead.
#[test]
fn depth_zero_does_not_degenerate_to_first() {
    let ctx = ctx_with_descendants(&[], &[("abbr", vec![vec![("k", "first")], vec![("k", "second")]])]);
    assert_eq!(pick(&ctx, Occurrence::FirstAtDepth { depth: 0 }), "");
    assert_eq!(pick(&ctx, Occurrence::First), "first", "while First is unaffected");
}

// -----------------------------------------------------------------
// Target::Ancestor
// -----------------------------------------------------------------

/// An ancestor named `text` with two `head` children (`h1`, `h2`).
fn text_ancestor(n: &str, body: &str, heads: [(&str, &str); 2]) -> Arc<AncestorContext> {
    Arc::new(AncestorContext {
        attrs: attrs(&[("n", n), ("kind", "part")]),
        text: Some(body.to_string()),
        descendants: HashMap::from([(
            "head".to_string(),
            heads.iter().map(|(id, _)| attrs(&[("id", id), ("kind", "h")])).collect(),
        )]),
        descendant_text: HashMap::from([("head".to_string(), heads.iter().map(|(_, t)| (*t).to_string()).collect())]),
    })
}

/// Two `text` ancestors, nearest first: `inner`, then `outer`.
fn ancestor_ctx() -> EvalContext {
    let inner = text_ancestor("inner", "Inner body", [("i1", "Inner A"), ("i2", "Inner B")]);
    let outer = text_ancestor("outer", "Outer body", [("o1", "Outer A"), ("o2", "Outer B")]);
    EvalContext {
        ancestors: HashMap::from([("text".to_string(), vec![inner, outer])]),
        ..Default::default()
    }
}

fn ancestor_target(occurrence: AncestorOccurrence, then: Option<DescendantStep>) -> Target {
    Target::Ancestor { name: "text".to_string(), occurrence, then }
}

fn ancestor_attr(target: Target, attribute: &str) -> String {
    let g = gen(vec![LabelPart::AttributeRef {
        target,
        attribute: attribute.to_string(),
        mode: AttrMode::Value,
        regex: None,
    }]);
    evaluate(&g, &ancestor_ctx())
}

fn ancestor_text(target: Target) -> String {
    let g = gen(vec![LabelPart::ElementText { target, regex: None }]);
    evaluate(&g, &ancestor_ctx())
}

fn step(occurrence: AncestorOccurrence) -> Option<DescendantStep> {
    Some(DescendantStep { name: "head".to_string(), occurrence })
}

fn eq_filter(attr: &str, value: &str) -> Vec<SlotPickerAttribute> {
    vec![SlotPickerAttribute {
        attr: attr.to_string(),
        op: SlotPickerAttributeOp::Eq,
        value: Some(value.to_string()),
    }]
}

#[test]
fn ancestor_first_is_the_nearest() {
    let t = ancestor_target(AncestorOccurrence::First, None);
    assert_eq!(ancestor_attr(t.clone(), "n"), "inner");
    assert_eq!(ancestor_text(t), "Inner body");
}

#[test]
fn ancestor_last_is_the_outermost() {
    let t = ancestor_target(AncestorOccurrence::Last, None);
    assert_eq!(ancestor_attr(t.clone(), "n"), "outer");
    assert_eq!(ancestor_text(t), "Outer body");
}

#[test]
fn ancestor_nth_counts_outward_from_one() {
    let at = |index| ancestor_target(AncestorOccurrence::Nth { index }, None);
    assert_eq!(ancestor_attr(at(1), "n"), "inner");
    assert_eq!(ancestor_attr(at(2), "n"), "outer");
    assert_eq!(ancestor_attr(at(3), "n"), "");
    assert_eq!(ancestor_attr(at(0), "n"), "");
}

#[test]
fn ancestor_specific_takes_the_nearest_satisfying_the_filter() {
    let spec = |value| ancestor_target(AncestorOccurrence::Specific { filter: eq_filter("n", value) }, None);
    assert_eq!(ancestor_text(spec("outer")), "Outer body");
    assert_eq!(ancestor_text(spec("inner")), "Inner body");
    assert_eq!(ancestor_text(spec("none")), "");
}

#[test]
fn ancestor_specific_takes_the_nearer_of_two_satisfying_ancestors() {
    let t = ancestor_target(AncestorOccurrence::Specific { filter: eq_filter("kind", "part") }, None);
    assert_eq!(ancestor_attr(t.clone(), "n"), "inner");
    assert_eq!(ancestor_text(t), "Inner body");
}

#[test]
fn ancestor_then_specific_takes_the_first_of_two_matches() {
    let t = ancestor_target(
        AncestorOccurrence::Last,
        step(AncestorOccurrence::Specific { filter: eq_filter("kind", "h") }),
    );
    assert_eq!(ancestor_attr(t.clone(), "id"), "o1");
    assert_eq!(ancestor_text(t), "Outer A");
}

#[test]
fn ancestor_specific_with_empty_filter_is_the_nearest() {
    let t = ancestor_target(AncestorOccurrence::Specific { filter: vec![] }, None);
    assert_eq!(ancestor_attr(t, "n"), "inner");
}

#[test]
fn ancestor_then_first_and_last_read_inside_the_chosen_ancestor() {
    let first = ancestor_target(AncestorOccurrence::First, step(AncestorOccurrence::First));
    assert_eq!(ancestor_text(first.clone()), "Inner A");
    assert_eq!(ancestor_attr(first, "id"), "i1");

    let last = ancestor_target(AncestorOccurrence::First, step(AncestorOccurrence::Last));
    assert_eq!(ancestor_text(last.clone()), "Inner B");
    assert_eq!(ancestor_attr(last, "id"), "i2");

    let outer = ancestor_target(AncestorOccurrence::Last, step(AncestorOccurrence::First));
    assert_eq!(ancestor_text(outer.clone()), "Outer A");
    assert_eq!(ancestor_attr(outer, "id"), "o1");
}

#[test]
fn ancestor_then_nth_and_specific() {
    let nth = |index| ancestor_target(AncestorOccurrence::Last, step(AncestorOccurrence::Nth { index }));
    assert_eq!(ancestor_text(nth(2)), "Outer B");
    assert_eq!(ancestor_text(nth(3)), "");

    let spec = ancestor_target(
        AncestorOccurrence::Last,
        step(AncestorOccurrence::Specific { filter: eq_filter("id", "o2") }),
    );
    assert_eq!(ancestor_text(spec), "Outer B");
    // The filter is evaluated inside the chosen ancestor only.
    let elsewhere = ancestor_target(
        AncestorOccurrence::First,
        step(AncestorOccurrence::Specific { filter: eq_filter("id", "o2") }),
    );
    assert_eq!(ancestor_text(elsewhere), "");
}

#[test]
fn ancestor_missing_yields_empty() {
    let g = gen(vec![LabelPart::ElementText {
        target: ancestor_target(AncestorOccurrence::First, None),
        regex: None,
    }]);
    assert_eq!(evaluate(&g, &EvalContext::default()), "");

    let other_name = Target::Ancestor {
        name: "div".to_string(),
        occurrence: AncestorOccurrence::First,
        then: None,
    };
    assert_eq!(ancestor_text(other_name), "");

    let no_such_then = Target::Ancestor {
        name: "text".to_string(),
        occurrence: AncestorOccurrence::First,
        then: Some(DescendantStep {
            name: "front".to_string(),
            occurrence: AncestorOccurrence::First,
        }),
    };
    assert_eq!(ancestor_text(no_such_then), "");
}

/// One cache serving several evaluations of the same `sub` pattern gives
/// each element the label a fresh cache gives it.
#[test]
fn a_shared_cache_labels_each_element_as_a_fresh_one_does() {
    let g = gen(vec![attr_in_scope("n", AttrMode::Value, Some(re_sub("^0+", "")))]);
    let mut shared = RegexCache::new();
    for raw in ["007", "0100", "12"] {
        let ctx = ctx_in_scope(&[("n", raw)]);
        assert_eq!(evaluate_with(&g, &ctx, &mut shared), evaluate(&g, &ctx), "label of n={raw}");
    }
    assert_eq!(shared.len(), 1);
}
