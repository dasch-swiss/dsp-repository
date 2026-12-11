//! Cell value expressions (`src/processing/dt_value.rs`): the wire
//! shape parses (label-generator part vocabulary + the `node` part),
//! round-trips through serde, and save-time validation reports
//! part-indexed findings.

use datei_core::config::AttrRegex;
use datei_core::processing::dt_value::{
    parse_value_json, validate_value, DtValuePart, IiifImageDisplay, IiifImageSpec,
};

#[test]
fn the_parzival_pagebreak_value_parses() {
    // "--- Blatt " + xml:id with the leading `d`+zeros stripped + " ---"
    let parts = parse_value_json(
        r#"[
            {"type":"text","value":"--- Blatt "},
            {"type":"attribute_ref","attribute":"xml:id",
             "regex":{"type":"sub","pattern":"^d0*","replacement":""}},
            {"type":"text","value":" ---"}
        ]"#,
    )
    .expect("parse");
    assert_eq!(parts.len(), 3);
    assert!(validate_value(&parts).is_empty());
}

#[test]
fn the_node_part_defaults_and_exclusions() {
    let parts = parse_value_json(r#"[{"type":"node"}]"#).expect("parse");
    assert_eq!(parts, vec![DtValuePart::Node { exclude: vec![] }]);

    let parts = parse_value_json(r#"[{"type":"node","exclude":["note","fw"]}]"#).expect("parse");
    assert_eq!(parts, vec![DtValuePart::Node { exclude: vec!["note".into(), "fw".into()] }]);
    assert!(validate_value(&parts).is_empty());

    // The empty sequence is legal: an empty, painted cell.
    let parts = parse_value_json("[]").expect("parse");
    assert!(parts.is_empty());
    assert!(validate_value(&parts).is_empty());

    // Unknown part types fail to parse.
    assert!(parse_value_json(r#"[{"type":"hyperlink"}]"#).is_err());
}

#[test]
fn serde_round_trip_is_stable() {
    let parts = vec![
        DtValuePart::Text { value: "--- Blatt ".into(), class: None },
        DtValuePart::AttributeRef {
            attribute: "xml:id".into(),
            regex: Some(AttrRegex::Match { pattern: r"^0*(?P<out>\d+)$".into() }),
            class: None,
        },
        DtValuePart::Counter { class: None },
        DtValuePart::Node { exclude: vec!["note".into()] },
    ];
    let json = serde_json::to_string(&parts).expect("serialize");
    assert_eq!(parse_value_json(&json).expect("reparse"), parts);
}

#[test]
fn validation_findings_are_part_indexed() {
    let parts = vec![
        DtValuePart::Counter { class: None }, // ok
        DtValuePart::AttributeRef {
            attribute: String::new(), // empty attribute
            regex: None,
            class: None,
        },
        DtValuePart::AttributeRef {
            attribute: "n".into(),
            regex: Some(AttrRegex::Match {
                pattern: "[".into(), // bad pattern
            }),
            class: None,
        },
        DtValuePart::AttributeRef {
            attribute: "n".into(),
            regex: Some(AttrRegex::Sub {
                pattern: "(".into(), // bad pattern
                replacement: String::new(),
            }),
            class: None,
        },
        DtValuePart::Node {
            exclude: vec![String::new()], // empty element name
        },
    ];
    let errors = validate_value(&parts);
    let indexes: Vec<usize> = errors.iter().map(|e| e.part_index).collect();
    assert_eq!(indexes, vec![1, 2, 3, 4]);
    assert!(errors[1].message.contains("invalid pattern"));
}

/// A `milestone` part names both its kind and its attribute.
#[test]
fn a_milestone_part_needs_a_kind_and_an_attribute() {
    let parts = parse_value_json(r#"[{"type":"milestone","kind":"pb","attribute":"n"}]"#).expect("parse");
    assert_eq!(
        parts,
        vec![DtValuePart::Milestone { kind: "pb".into(), attribute: "n".into(), class: None }]
    );
    assert!(validate_value(&parts).is_empty());

    let incomplete = parse_value_json(r#"[{"type":"milestone","kind":"","attribute":""}]"#).expect("parse");
    let messages: Vec<String> = validate_value(&incomplete).into_iter().map(|e| e.message).collect();
    assert_eq!(
        messages,
        [
            "milestone kind must not be empty",
            "milestone attribute must not be empty"
        ]
    );
}

#[test]
fn a_link_parses_with_all_or_some_fields_and_validates() {
    let parts = parse_value_json(
        r#"[{"type":"link",
             "href":[{"type":"text","value":"/u/"},{"type":"durable_id"}],
             "text":[{"type":"counter"}],
             "target":[{"type":"text","value":"_blank"}],
             "title":[{"type":"attribute_ref","attribute":"n"}]}]"#,
    )
    .expect("parse");
    assert!(matches!(&parts[0], DtValuePart::Link { href, .. } if href.len() == 2));
    assert!(validate_value(&parts).is_empty());

    let parts = parse_value_json(r#"[{"type":"link","text":[{"type":"counter"}]}]"#).expect("parse");
    assert_eq!(
        parts,
        vec![DtValuePart::Link {
            href: vec![],
            text: vec![DtValuePart::Counter { class: None }],
            target: vec![],
            title: vec![],
        }]
    );
    assert!(validate_value(&parts).is_empty());
    let json = serde_json::to_string(&parts).expect("serialize");
    assert_eq!(parse_value_json(&json).expect("reparse"), parts);
}

#[test]
fn a_durable_id_part_parses_with_and_without_class() {
    let parts = parse_value_json(r#"[{"type":"durable_id"},{"type":"durable_id","class":"id"}]"#).expect("parse");
    assert_eq!(
        parts,
        vec![
            DtValuePart::DurableId { class: None },
            DtValuePart::DurableId { class: Some("id".into()) }
        ]
    );
    assert!(validate_value(&parts).is_empty());
}

#[test]
fn a_unit_link_part_parses_validates_and_declares_no_class() {
    let parts = parse_value_json(r#"[{"type":"unit_link"}]"#).expect("parse");
    assert_eq!(parts, vec![DtValuePart::UnitLink {}]);
    assert!(validate_value(&parts).is_empty());
    assert_eq!(parts[0].class(), None);
    assert_eq!(serde_json::to_string(&parts).expect("serialize"), r#"[{"type":"unit_link"}]"#);
}

#[test]
fn a_link_cannot_contain_a_link_and_nested_findings_use_the_outer_index() {
    for field in ["href", "text", "target", "title"] {
        let json = format!(r#"[{{"type":"counter"}},{{"type":"link","{field}":[{{"type":"link"}}]}}]"#);
        let errors = validate_value(&parse_value_json(&json).expect("parse"));
        assert_eq!(errors.len(), 1, "{field}");
        assert_eq!(errors[0].part_index, 1);
        assert!(errors[0].message.contains("link"));
    }

    let parts = parse_value_json(
        r#"[{"type":"link","text":[{"type":"attribute_ref","attribute":"n",
             "regex":{"type":"match","pattern":"["}}]}]"#,
    )
    .expect("parse");
    let errors = validate_value(&parts);
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].part_index, 0);
    assert!(errors[0].message.contains("invalid pattern"));
}

#[test]
fn test_iiif_image_part_parses_with_its_defaults() {
    let parts = parse_value_json(r#"[{"type":"iiif_image","display":"thumbnail"}]"#).expect("parse");
    let DtValuePart::IiifImage(spec) = &parts[0] else {
        panic!("{parts:?}");
    };
    assert_eq!(spec.display, IiifImageDisplay::Thumbnail);
    assert_eq!((spec.height(), spec.viewer(), spec.text()), (120, None, None));
    assert!(validate_value(&parts).is_empty());
    let json = serde_json::to_string(&parts).expect("serialise");
    assert_eq!(json, r#"[{"type":"iiif_image","display":"thumbnail"}]"#);
}

#[test]
fn test_iiif_image_part_refuses_an_unbounded_height_and_empty_filters() {
    let spec = IiifImageSpec {
        display: IiifImageDisplay::Thumbnail,
        roles: Some(vec![]),
        labels: Some(vec![" ".into()]),
        height: Some(5000),
        text: None,
        viewer: None,
        class: None,
    };
    let messages: Vec<String> = validate_value(&[DtValuePart::IiifImage(spec)])
        .into_iter()
        .map(|e| e.message)
        .collect();
    assert_eq!(messages.len(), 3, "{messages:?}");
    assert!(messages[0].contains("16 to 800"), "{messages:?}");
}

#[test]
fn test_a_link_cannot_contain_an_image() {
    let parts =
        parse_value_json(r#"[{"type":"link","text":[{"type":"iiif_image","display":"link"}]}]"#).expect("parse");
    let errors = validate_value(&parts);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].message.contains("cannot contain an image"));
}
