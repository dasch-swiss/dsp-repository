//! Row data filters (`src/processing/dt_filter.rs`): validation
//! findings per predicate, evaluation semantics per op, the `xml:id`
//! special case (stored on the node row, not in `attributes`), and the
//! pinned `matches` semantics (unanchored `regex`-crate search).

use std::collections::HashMap;

use datei_core::processing::dt_filter::{
    compile, parse_filter_json, validate_filter, DtFilterOp, DtFilterPredicate, DtNodeFacts,
};

fn pred(attr: &str, op: DtFilterOp, value: Option<&str>) -> DtFilterPredicate {
    DtFilterPredicate { attr: attr.into(), op, value: value.map(String::from) }
}

fn attrs(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

#[test]
fn parses_the_wire_shape() {
    let parsed = parse_filter_json(
        r#"[{"attr":"xml:id","op":"matches","value":"^d_\\d+\\.\\d+$"},
            {"attr":"rend","op":"present"}]"#,
    )
    .expect("parse");
    assert_eq!(parsed.len(), 2);
    assert_eq!(parsed[0].op, DtFilterOp::Matches);
    assert_eq!(parsed[1].value, None);

    assert!(parse_filter_json(r#"[{"attr":"n","op":"between"}]"#).is_err());
}

#[test]
fn validation_findings_are_predicate_indexed() {
    let errors = validate_filter(&[
        pred("n", DtFilterOp::Eq, Some("1")),          // ok
        pred("n", DtFilterOp::Eq, None),               // missing value
        pred("n", DtFilterOp::Matches, Some("[")),     // bad pattern
        pred("n", DtFilterOp::Present, Some("stray")), // value not allowed
        pred("", DtFilterOp::Present, None),           // empty attr
    ]);
    let indexes: Vec<usize> = errors.iter().map(|e| e.predicate_index).collect();
    assert_eq!(indexes, vec![1, 2, 3, 4]);
    assert!(errors[1].message.contains("invalid pattern"));
}

#[test]
fn evaluation_semantics_per_op() {
    let attrs = attrs(&[("n", "421"), ("rend", "italic")]);
    let facts = DtNodeFacts { xml_id: Some("d_1.30"), attrs: &attrs };

    let case = |p: DtFilterPredicate| compile(&[p]).expect("compile").matches_all(&facts);

    assert!(case(pred("n", DtFilterOp::Eq, Some("421"))));
    assert!(!case(pred("n", DtFilterOp::Eq, Some("422"))));
    assert!(!case(pred("missing", DtFilterOp::Eq, Some("x"))));
    assert!(case(pred("rend", DtFilterOp::Present, None)));
    assert!(!case(pred("missing", DtFilterOp::Present, None)));
    assert!(case(pred("missing", DtFilterOp::Absent, None)));
    assert!(!case(pred("rend", DtFilterOp::Absent, None)));

    // `matches` is an unanchored search — anchor explicitly.
    assert!(case(pred("n", DtFilterOp::Matches, Some("2"))));
    assert!(!case(pred("n", DtFilterOp::Matches, Some("^2"))));
    assert!(!case(pred("missing", DtFilterOp::Matches, Some(".*"))));

    // All predicates must hold.
    let both = compile(&[
        pred("n", DtFilterOp::Eq, Some("421")),
        pred("rend", DtFilterOp::Absent, None),
    ])
    .expect("compile");
    assert!(!both.matches_all(&facts));
}

#[test]
fn xml_id_reads_the_node_fact_not_the_attribute_map() {
    // The attrs map deliberately carries a WRONG xml:id row to prove
    // the lookup uses the dedicated fact (load never writes xml:id
    // into `attributes`, so a map hit would be a bug).
    let attrs = attrs(&[("xml:id", "wrong")]);
    let facts = DtNodeFacts { xml_id: Some("d_1.30"), attrs: &attrs };
    let f = compile(&[pred("xml:id", DtFilterOp::Matches, Some(r"^d_\d+\.\d+$"))]).expect("compile");
    assert!(f.matches_all(&facts));

    let f = compile(&[pred("xml:id", DtFilterOp::Eq, Some("d_1.30"))]).expect("compile");
    assert!(f.matches_all(&facts));

    // No xml:id fact ⇒ absent, regardless of the map.
    let facts = DtNodeFacts { xml_id: None, attrs: &attrs };
    let f = compile(&[pred("xml:id", DtFilterOp::Absent, None)]).expect("compile");
    assert!(f.matches_all(&facts));
}

#[test]
fn render_time_compile_failure_is_an_error_not_a_panic() {
    // Reachable only via a restored definition that bypassed save
    // validation; the printer treats it as "row matches nothing".
    let e = compile(&[pred("n", DtFilterOp::Matches, Some("["))]).expect_err("must not compile");
    assert_eq!(e.predicate_index, 0);
}
