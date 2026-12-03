//! Reading a stored TEI declaration into a label-generator context.
//!
//! Five shapes decide whether a declaration is read correctly: an
//! attribute on the targeted element, a namespace prefix, nested
//! markup, a same-named element nested inside another, and no match at
//! all. Each gets a test, because each is a way to label a column
//! wrongly.

use datei_core::config::{AttrMode, LabelGenerator, LabelPart, Occurrence, Target};
use datei_core::ir::declaration_context::read_declaration;
use datei_core::processing::label_generator::evaluate;

/// Label a declaration by the text of one targeted element.
fn label_text(decl: &str, name: &str, occurrence: Occurrence) -> String {
    let ctx = read_declaration(decl).expect("declaration parses");
    evaluate(
        &LabelGenerator {
            inject_at: Default::default(),
            parts: vec![LabelPart::ElementText {
                target: Target::ElementByOccurrence { name: name.to_string(), occurrence },
                regex: None,
            }],
        },
        &ctx,
    )
}

/// Label a declaration by one attribute of one targeted element.
fn label_attr(decl: &str, name: &str, attribute: &str, occurrence: Occurrence) -> String {
    let ctx = read_declaration(decl).expect("declaration parses");
    evaluate(
        &LabelGenerator {
            inject_at: Default::default(),
            parts: vec![LabelPart::AttributeRef {
                target: Target::ElementByOccurrence { name: name.to_string(), occurrence },
                attribute: attribute.to_string(),
                mode: AttrMode::Value,
                regex: None,
            }],
        },
        &ctx,
    )
}

const PLAIN: &str = r#"<witness xml:id="w1553"><abbr>1553</abbr></witness>"#;

#[test]
fn a_plain_element_reads_its_text() {
    assert_eq!(label_text(PLAIN, "abbr", Occurrence::First), "1553");
}

/// An element is matched by name, so what it carries in its
/// attributes does not hide it.
#[test]
fn an_attribute_does_not_hide_the_element() {
    let decl = r#"<witness><abbr type="siglum">F</abbr></witness>"#;
    assert_eq!(label_text(decl, "abbr", Occurrence::First), "F");
}

/// And an attribute is not merely survivable — it is selectable.
#[test]
fn an_element_can_be_chosen_by_its_attribute() {
    let decl = r#"<witness>
      <abbr type="short">F</abbr>
      <abbr type="siglum">Ferrara 1553</abbr>
    </witness>"#;
    let picked = Occurrence::Specific {
        filter: vec![datei_core::ir::types::SlotPickerAttribute {
            attr: "type".to_string(),
            op: datei_core::ir::types::SlotPickerAttributeOp::Eq,
            value: Some("siglum".to_string()),
        }],
    };
    assert_eq!(label_text(decl, "abbr", picked), "Ferrara 1553");
}

/// Matching is by local name, so a namespace prefix does not hide the
/// element either.
#[test]
fn a_namespace_prefix_does_not_hide_the_element() {
    let decl = r#"<witness xmlns:tei="http://www.tei-c.org/ns/1.0">
      <tei:abbr>1553</tei:abbr></witness>"#;
    assert_eq!(label_text(decl, "abbr", Occurrence::First), "1553");
}

/// An element's text is its descendants' text, so a nested element
/// contributes what it says and not how it is marked up.
#[test]
fn nested_markup_contributes_its_text_and_not_its_tags() {
    let decl = r#"<witness><abbr>Ferrara <hi rend="i">1553</hi></abbr></witness>"#;
    let label = label_text(decl, "abbr", Occurrence::First);
    assert_eq!(label, "Ferrara 1553");
    assert!(!label.contains('<'), "no markup leaks: {label}");
}

/// The subtlest of the five: two elements share a name, one nested
/// deeper than the other, and the deeper one comes first in document
/// order. Depth is what tells them apart.
#[test]
fn the_declarations_own_element_beats_one_nested_deeper() {
    let decl = r#"<witness>
      <bibl><abbr>WRONG</abbr></bibl>
      <abbr>right</abbr>
    </witness>"#;
    assert_eq!(label_text(decl, "abbr", Occurrence::FirstAtDepth { depth: 1 }), "right");
    assert_eq!(
        label_text(decl, "abbr", Occurrence::First),
        "WRONG",
        "while a positional selector still takes document order"
    );
}

#[test]
fn a_declaration_with_no_such_element_labels_nothing() {
    let decl = r#"<witness><bibl><title>X</title></bibl></witness>"#;
    assert_eq!(label_text(decl, "abbr", Occurrence::First), "");
}

#[test]
fn an_unparseable_declaration_reads_as_no_context() {
    assert!(read_declaration("<witness><abbr>unclosed").is_none());
    assert!(read_declaration("").is_none());
}

/// Attributes reach the context, `xml:id` keeping the prefix the rest
/// of the IR spells it with.
#[test]
fn the_declarations_own_attributes_are_in_scope() {
    let ctx = read_declaration(PLAIN).expect("parses");
    assert_eq!(ctx.in_scope.get("xml:id").map(String::as_str), Some("w1553"));
    assert_eq!(ctx.in_scope_element_name.as_deref(), Some("witness"));
}

#[test]
fn an_attribute_of_a_targeted_element_is_readable() {
    let decl = r#"<witness><abbr type="siglum">F</abbr></witness>"#;
    assert_eq!(label_attr(decl, "abbr", "type", Occurrence::First), "siglum");
}

/// Depth is relative to the declaration, so a generator written for
/// one witness reads the same on another however deeply it nests.
#[test]
fn depth_counts_from_the_declaration_not_the_document() {
    let decl = r#"<witness><bibl><series><abbr>deep</abbr></series></bibl></witness>"#;
    assert_eq!(label_text(decl, "abbr", Occurrence::FirstAtDepth { depth: 3 }), "deep");
    assert_eq!(
        label_text(decl, "abbr", Occurrence::FirstAtDepth { depth: 1 }),
        "",
        "it is not the declaration's own child"
    );
}

/// A declaration whose namespace prefix was bound by an ancestor is
/// stored wrapped in the bindings that were in scope, so the element it
/// declares still reads on its own — and the wrapper is not the scope.
#[test]
fn an_ancestor_bound_prefix_still_reads() {
    let decl = r#"<declaration xmlns:tei="http://www.tei-c.org/ns/1.0">
      <tei:witness xml:id="w1553"><tei:abbr>1553</tei:abbr></tei:witness>
    </declaration>"#;
    assert_eq!(
        label_text(decl, "abbr", Occurrence::FirstAtDepth { depth: 1 }),
        "1553",
        "the witness is the scope, so its own <abbr> is at depth 1"
    );
    let ctx = read_declaration(decl).expect("parses");
    assert_eq!(ctx.in_scope_element_name.as_deref(), Some("witness"));
    assert_eq!(
        ctx.in_scope.get("xml:id").map(String::as_str),
        Some("w1553"),
        "the witness's attributes are in scope, not the wrapper's"
    );
}
