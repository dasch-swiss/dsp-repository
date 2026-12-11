//! Save-time validation of DaTEI Table display conditions
//! (`src/processing/dt_condition.rs`): the v1 CEL subset accepts
//! exactly the surface that module documents and rejects everything else with a
//! specific message — reserved growth names, macros/comprehensions,
//! out-of-surface operators, unknown bindings/functions, context
//! violations (`node.*` in table conditions), and uncompilable
//! `matches` pattern literals.

use datei_core::processing::dt_condition::{validate, ExprContext};

fn ok(source: &str, ctx: ExprContext) {
    let findings = validate(source, ctx);
    assert!(findings.is_empty(), "`{source}` must validate in {ctx:?}, got: {findings:?}");
}

fn rejected(source: &str, ctx: ExprContext, expect_in_message: &str) {
    let findings = validate(source, ctx);
    assert!(
        findings.iter().any(|f| f.message.contains(expect_in_message)),
        "`{source}` in {ctx:?} must be rejected with `{expect_in_message}`, got: {findings:?}"
    );
}

#[test]
fn the_v1_surface_validates() {
    use ExprContext::*;
    // Worked-example expressions.
    ok("true", Table);
    ok(r#"matches(node.id, "\\.30$")"#, Row);
    ok(r#"num(seg(node.id, ".", -1)) == 30"#, Row);
    ok(r#"param("show_pagebreaks") == "yes""#, Table);
    // The rest of the surface.
    ok("!false || true && true", Cell);
    ok("chunk.index >= 2", Table);
    ok(r#"file.name != "d.xml""#, Table);
    ok(r#"attr("n") != """#, Row);
    ok(r#"attr("xml:id") == "d_1.30""#, Cell);
    ok(r#"node.id.startsWith("d_")"#, Row);
    ok(r#"node.id.endsWith(".30") && node.name == "l""#, Row);
    ok(r#"exists(attr("n"))"#, Cell);
    ok(r#"node.id.matches("^d_")"#, Row);
}

#[test]
fn parse_errors_carry_positions() {
    let findings = validate("&&& nonsense", ExprContext::Table);
    assert!(!findings.is_empty());
    assert!(findings[0].message.contains("parse error at"));
}

#[test]
fn reserved_growth_names_are_not_yet_available() {
    use ExprContext::*;
    rejected(r#"var("witness") == "d""#, Table, "not yet available");
    rejected(r#"key == "421""#, Row, "not yet available");
    rejected(r#"date(attr("when")) < date("1500")"#, Row, "not yet available");
    rejected(r#"duration("24h") == duration("24h")"#, Table, "not yet available");
}

#[test]
fn macros_and_literals_outside_the_subset_are_rejected() {
    use ExprContext::*;
    rejected("[1, 2].all(x, x > 0)", Table, "not in the condition subset");
    rejected(r#"node.id in ["a", "b"]"#, Row, "not in the condition subset");
    // A field selection on anything but the named bindings is refused
    // before the map literal itself is even reached.
    rejected(
        r#"{"a": 1}.a == 1"#,
        Table,
        "field selection is only available on the named bindings",
    );
}

#[test]
fn out_of_surface_operators_are_rejected() {
    use ExprContext::*;
    rejected("1 - 1 == 0", Table, "not yet available");
    rejected("chunk.index % 30 == 0", Table, "not yet available");
    rejected("true ? true : false", Table, "not yet available");
}

#[test]
fn context_violations_and_unknowns() {
    use ExprContext::*;
    // Table conditions have no matched node.
    rejected(r#"node.name == "l""#, Table, "not available in a table condition");
    rejected(r#"attr("n") == "1""#, Table, "not available in a table condition");
    // Unknown fields on known roots, unknown roots, unknown functions.
    rejected(r#"node.depth == "1""#, Row, "has no binding");
    rejected(r#"witness.name == "d""#, Row, "unknown binding");
    rejected(r#"lower(node.id) == "x""#, Row, "unknown function");
    // A bare root is not a boolean expression.
    rejected("node", Row, "unknown binding");
}

#[test]
fn literal_matches_patterns_precompile() {
    use ExprContext::*;
    rejected(r#"matches(node.id, "[")"#, Row, "invalid pattern");
    rejected(r#"node.id.matches("(")"#, Row, "invalid pattern");
    // A non-literal pattern cannot be pre-checked — accepted at save,
    // and an eval-time failure is `false` per the error policy.
    ok(r#"matches(node.id, attr("pat"))"#, Row);
}

/// The file-driven contexts. A band guard has the grid bindings but
/// no node; a band cell has both, plus `column.*`.
#[test]
fn a_band_guard_validates_the_grid_bindings() {
    use ExprContext::*;
    ok(r#"alignment.type == "header""#, BandGuard);
    ok("alignment.index == 0", BandGuard);
    ok(r#"alignment.id == "a1""#, BandGuard);
    ok(r#"window.id == "w1""#, BandGuard);
    ok(r#"colName("w1553") == "head""#, BandGuard);
    ok(r#"colId("w1553") != """#, BandGuard);
    // The composite forms the designer's insert buttons produce.
    ok(r#"alignment.type == "header" && colName("w1553") != """#, BandGuard);
    ok(r#"colName("w1553") == "head" || colName("w1611") == "head""#, BandGuard);
    ok(r#"matches(alignment.id, "^v\\.")"#, BandGuard);
}

/// The trap this validation exists for: the printer evaluates a band
/// guard with `node: None`, so a `node.*` guard is silently false and
/// the band paints nothing. It must be a save-time rejection, not a
/// mystery at render time.
#[test]
fn a_band_guard_rejects_node_bindings() {
    use ExprContext::*;
    rejected(
        r#"node.name == "head""#,
        BandGuard,
        "`node` bindings are not available in a band guard",
    );
    rejected(
        r#"attr("rend") == "note""#,
        BandGuard,
        "`attr(…)` is not available in a band guard",
    );
    // A band spans every column, so there is no single column either.
    rejected(
        "column.index == 0",
        BandGuard,
        "`column` bindings are not available in a band guard",
    );
}

/// A band cell has its own node and its own column, so everything the
/// guard rejects is legal one level down.
#[test]
fn a_band_cell_has_node_and_column() {
    use ExprContext::*;
    ok(r#"node.name == "head""#, BandCell);
    ok(r#"attr("rend") == "note""#, BandCell);
    ok("column.index == 0", BandCell);
    ok(r#"column.id == "w1553""#, BandCell);
    // and still the grid bindings
    ok(r#"alignment.type == "verse""#, BandCell);
    ok(r#"colName("w1611") != """#, BandCell);
}

/// The grid bindings do not leak into the sequential table, whose
/// printer never binds them.
#[test]
fn a_sequential_table_has_no_grid_bindings() {
    use ExprContext::*;
    for ctx in [Table, Row, Cell] {
        rejected(r#"alignment.type == "header""#, ctx, "only available in a file-driven view");
        rejected(r#"window.id == "w1""#, ctx, "only available in a file-driven view");
        rejected(
            r#"colName("w1") == "head""#,
            ctx,
            "`colName(…)` is only available in a file-driven view",
        );
    }
}

/// An unknown field on a known grid root is named, not swallowed.
#[test]
fn a_band_guard_names_an_unknown_grid_field() {
    use ExprContext::*;
    rejected(
        r#"alignment.label == "header""#,
        BandGuard,
        "`alignment` has no binding `.label`",
    );
    rejected("window.index == 0", BandGuard, "`window` has no binding `.index`");
}

/// The evaluation environment is split in two for speed, and both
/// halves have to stay correct.
///
/// The six context-free functions live on a shared root context; the
/// four that capture per-firing data (`param`, `attr`, `colName`,
/// `colId`) cannot, because `Context::add_function` in cel 0.14 is a
/// silent no-op on a child scope. A condition calling one of them must
/// therefore get its own root — and the thing that decides is a
/// substring test on the source, so this pins that every one of them
/// still resolves.
#[test]
fn every_dynamic_function_still_resolves() {
    use std::collections::HashMap;
    use std::sync::Arc;

    use datei_core::processing::dt_condition::{compile, DtConditionEnv, DtGridBindings, DtNodeBindings};

    let mut params = HashMap::new();
    params.insert("mode".to_string(), "on".to_string());
    let env = DtConditionEnv { chunk_index: None, file_name: None, params: Arc::new(params) };

    let mut attrs = HashMap::new();
    attrs.insert("rend".to_string(), "note".to_string());
    let node = DtNodeBindings {
        name: "head".into(),
        id: "h1".into(),
        durable_id: None,
        relations: Default::default(),
        attrs: Arc::new(attrs),
        milestones: Arc::new(HashMap::new()),
        images: Default::default(),
    };

    let grid = DtGridBindings {
        column: Some(("wA".into(), 0)),
        alignment_id: Some("a1".into()),
        alignment_index: 3,
        window_id: "w1".into(),
        alignment_type: Some("header".into()),
        columns: vec![(
            "wA".to_string(),
            Some(DtNodeBindings {
                name: "l".into(),
                id: "x1".into(),
                durable_id: None,
                relations: Default::default(),
                attrs: Arc::new(HashMap::new()),
                milestones: Arc::new(HashMap::new()),
                images: Default::default(),
            }),
        )],
        ..Default::default()
    };

    // Each of the four, and a static function beside it to prove the
    // shared root is still reachable from the same evaluation.
    for source in [
        r#"param("mode") == "on""#,
        r#"attr("rend") == "note""#,
        r#"colName("wA") == "l""#,
        r#"colId("wA") == "x1""#,
        r#"param("mode") == "on" && num("3") == 3"#,
        r#"colName("wA") == "l" && matches(node.id, "^h")"#,
    ] {
        assert!(
            compile(source).eval_in_grid(&env, Some(&node), Some(&grid)),
            "`{source}` must be true — a function that silently fails to \
             register reads as false with nothing reported"
        );
    }

    // …and the static functions alone, on the cheap path that takes a
    // child of the shared root.
    for source in [
        r#"matches(node.name, "^he")"#,
        r#"startsWith(node.name, "he")"#,
        r#"endsWith(node.name, "ad")"#,
        r#"num("42") == 42"#,
        r#"exists(node.id)"#,
        r#"seg("a.b.c", ".", 1) == "b""#,
    ] {
        assert!(
            compile(source).eval_in_grid(&env, Some(&node), Some(&grid)),
            "`{source}` must be true on the shared-root path"
        );
    }
}

/// The cached bindings must describe the alignment they were built
/// for.
///
/// `DtGridBindings` caches its `alignment` and `window` maps on first
/// evaluation and never invalidates them, so reusing one struct across
/// alignments would evaluate every later one against the first one's
/// values — silently, with no error. This pins that two distinct
/// alignments give two distinct answers.
#[test]
fn cached_bindings_do_not_leak_between_alignments() {
    use std::collections::HashMap;
    use std::sync::Arc;

    use datei_core::processing::dt_condition::{compile, DtConditionEnv, DtGridBindings};

    let env = DtConditionEnv {
        chunk_index: None,
        file_name: None,
        params: Arc::new(HashMap::new()),
    };
    let first = compile("alignment.index == 0");

    let a0 = DtGridBindings {
        alignment_index: 0,
        window_id: "w1".into(),
        ..Default::default()
    };
    let a1 = DtGridBindings {
        alignment_index: 1,
        window_id: "w1".into(),
        ..Default::default()
    };

    // Evaluate the first one twice, so its cache is certainly warm
    // before the second is touched.
    assert!(first.eval_in_grid(&env, None, Some(&a0)));
    assert!(first.eval_in_grid(&env, None, Some(&a0)));
    assert!(
        !first.eval_in_grid(&env, None, Some(&a1)),
        "alignment 1 is not alignment 0 — a cache shared between them \
         would say it is"
    );
}

/// A condition must be a **test**, not a value.
///
/// Evaluation is `matches!(program.execute(…), Ok(Value::Bool(true)))`,
/// so anything that is not a boolean — including a perfectly valid
/// string — is false. `colName("wD")` therefore reads as a guard that
/// never fires, not as a filter keeping witness D.
///
/// Reported from the running server: an operator set exactly that guard
/// on the Parzival alignment and nothing painted, with nothing anywhere
/// saying why. Every name in it resolves, so the name-level checks were
/// silent and the save succeeded.
#[test]
fn a_condition_that_is_a_value_is_rejected() {
    use ExprContext::*;
    for source in [
        r#"colName("wD")"#,
        r#"colId("wD")"#,
        r#"param("mode")"#,
        r#"seg("a.b", ".", 0)"#,
        r#""header""#,
        "42",
    ] {
        rejected(source, BandGuard, "must be a test, not a value");
    }
    // Node/grid field access is a value too.
    rejected("alignment.type", BandGuard, "must be a test, not a value");
    rejected("node.name", BandCell, "must be a test, not a value");
    rejected(r#"attr("rend")"#, BandCell, "must be a test, not a value");
}

/// …and the shapes that *are* tests keep validating. This is the half
/// that matters: a check like the one above is only worth having if it
/// rejects nothing an operator legitimately writes.
#[test]
fn every_boolean_shape_is_still_accepted() {
    use ExprContext::*;
    for source in [
        // literals and comparisons
        "true",
        "false",
        r#"colName("wD") != """#,
        r#"alignment.type == "header""#,
        "alignment.index >= 2",
        // the boolean-valued functions, bare
        r#"exists(colName("wD"))"#,
        r#"matches(alignment.id, "^GEN")"#,
        r#"startsWith(alignment.id, "GEN")"#,
        r#"endsWith(alignment.id, ".1")"#,
        // composition and negation
        r#"!exists(colName("wD"))"#,
        r#"colName("wD") != "" && alignment.type == "verse""#,
        r#"colName("wD") == "l" || colName("wm") == "l""#,
        // a number-valued function *inside* a comparison is fine
        r#"num(seg(alignment.id, ".", -1)) == 30"#,
    ] {
        ok(source, BandGuard);
    }
}

/// The new check must not drown out the name-level ones: an expression
/// whose bindings do not resolve gets that finding, not a complaint
/// about its shape.
#[test]
fn an_unresolvable_name_is_reported_before_its_shape() {
    use ExprContext::*;
    let findings = validate("nonsuch", BandGuard);
    assert!(
        findings.iter().any(|f| f.message.contains("unknown binding")),
        "the unresolvable name is the real problem: {findings:?}"
    );
    assert!(
        !findings.iter().any(|f| f.message.contains("must be a test")),
        "…and the shape complaint would be noise about a symptom: {findings:?}"
    );
}

/// The context-free function list has one writer.
///
/// It is applied twice — to the shared static root, and to the per-call
/// root a condition gets when it also needs `param`/`attr`/`colName`/
/// `colId`. It used to be two hand-copied blocks, so a seventh function
/// added to one would be unresolvable in exactly half the conditions:
/// the CEL error reads `false`, with nothing reported.
#[test]
fn the_static_function_list_is_written_once() {
    let src = datei_core_testing::engine_source::read("src/processing/dt_condition.rs");
    assert_eq!(
        src.matches("add_function(\"matches\"").count(),
        1,
        "the six context-free functions must be registered from one \
         place — see `register_static_functions`"
    );
    assert!(
        src.contains("fn register_static_functions("),
        "…and that place is a named function both roots call"
    );
    // Both roots must use it, or the split it exists for is broken.
    let root = src.find("fn static_root(").expect("the shared root must exist");
    let root_body = &src[root..root + src[root..].find("\n}").expect("a closed fn")];
    assert!(
        root_body.contains("register_static_functions("),
        "the shared root registers through the one writer:\n{root_body}"
    );
}

/// `alignment.kind` is a guard surface of its own.
///
/// `type` is what the generator says an alignment *means* and is
/// unbound when the file declares none; `kind` is which element *wrote*
/// it and is always bound. A guard can select on either, or on both —
/// which is how a `type="header"` carried by pointers is told apart
/// from one carried by links.
#[test]
fn a_band_guard_selects_on_alignment_kind() {
    use ExprContext::*;
    ok(r#"alignment.kind == "ptr""#, BandGuard);
    ok(r#"alignment.kind == "link""#, BandCell);
    ok(r#"alignment.kind == "ptr" && alignment.type == "header""#, BandGuard);
    // Same context rule as the rest of the `alignment` root: there is
    // no alignment to name outside a driven grid.
    rejected(
        r#"alignment.kind == "ptr""#,
        Row,
        "`alignment` bindings are only available in a file-driven view",
    );
}

/// `milestone(…)` has a matched node to look from in a row or cell
/// condition only, and takes two quoted arguments, so the kinds a table
/// looks up are known before it renders.
#[test]
fn the_milestone_lookup_is_a_row_and_cell_binding_with_quoted_arguments() {
    use ExprContext::*;
    ok(r#"milestone("pb", "n") == "12""#, Row);
    ok(r#"exists(milestone("milestone-chapter", "n"))"#, Cell);
    rejected(
        r#"milestone("pb", "n") == "12""#,
        Table,
        "`milestone(…)` is not available in a table condition",
    );
    rejected(r#"milestone(param("k"), "n") == "12""#, Row, "both quoted");
    rejected(r#"milestone("pb") == "12""#, Row, "both quoted");
}

#[test]
fn the_looked_up_kinds_are_read_from_the_source() {
    use datei_core::processing::dt_condition::milestone_kinds;
    assert_eq!(
        milestone_kinds(r#"milestone("pb", "n") == "3" || exists(milestone("cb", "n"))"#),
        ["pb", "cb"]
    );
    assert!(milestone_kinds(r#"attr("n") == "3""#).is_empty());
}

#[test]
fn the_reference_context_has_a_node_and_no_grid() {
    use ExprContext::*;
    ok(r#"attr("type") == "x""#, Reference);
    ok(r#"node.name == "ref""#, Reference);
    rejected(r#"alignment.index == 0"#, Reference, "only available in a file-driven view");
    rejected(r#"colName("wA") == "l""#, Reference, "only available in a file-driven view");
}

#[test]
fn has_token_validates_with_two_arguments() {
    use ExprContext::*;
    ok(r#"hasToken(attr("rend"), "bold")"#, Row);
    ok(r#"hasToken("a b", param("x"))"#, Table);
    rejected(r#"hasToken("a")"#, Table, "`hasToken(…)` takes");
    rejected(r#"hasToken("a", "b", "c")"#, Table, "`hasToken(…)` takes");
}

#[test]
fn plus_joins_strings_and_refuses_a_numeric_literal() {
    use ExprContext::*;
    ok(r#"param("x") + "y" == "ay""#, Table);
    ok(r#""a" + param("x") == "ab""#, Table);
    rejected(r#""a" + 1 == "a1""#, Table, "`+` joins strings only");
    rejected(r#"1 + "a" == "1a""#, Table, "`+` joins strings only");
    rejected(r#""a" + 1.5 == "a""#, Table, "`+` joins strings only");
    rejected(r#""a" + 1u == "a""#, Table, "`+` joins strings only");
    rejected(r#"num("1") + num("2") == 3.0"#, Table, "`+` joins strings only");
}

#[test]
fn relation_functions_validate_where_their_subject_is_available() {
    use ExprContext::*;
    for f in ["hasDescendant", "hasDescendantToken", "hasAncestor", "hasAncestorToken"] {
        ok(&format!(r#"{f}("node", "note", "type", "gloss")"#), Row);
        ok(&format!(r#"{f}("node", "note", "type", param("x"))"#), Cell);
        ok(&format!(r#"{f}("node", "note", "type", "g")"#), Reference);
        ok(&format!(r#"{f}("entry", "note", "type", "g")"#), Reference);
        ok(&format!(r#"{f}("entry", "note", "type", entryAttr("n"))"#), Reference);
    }
}

#[test]
fn relation_functions_refuse_bad_subjects_and_shapes() {
    use ExprContext::*;
    rejected(
        r#"hasDescendant("entry", "note", "type", "g")"#,
        Row,
        "only available in a reference condition",
    );
    rejected(
        r#"hasAncestor("node", "div", "type", "g")"#,
        Table,
        "not available in a table condition",
    );
    rejected(r#"hasDescendant("other", "note", "type", "g")"#, Reference, "subject must be");
    rejected(r#"hasDescendant(param("s"), "note", "type", "g")"#, Reference, "all quoted");
    rejected(r#"hasDescendant("node", param("e"), "type", "g")"#, Row, "all quoted");
    rejected(r#"hasDescendantToken("node", "note", param("a"), "g")"#, Row, "all quoted");
    rejected(r#"hasAncestor("node", "div", "type")"#, Row, "all quoted");
    rejected(r#"hasAncestorToken("node", "div", "type", "a", "b")"#, Row, "all quoted");
}

#[test]
fn entry_attr_validates_only_in_a_reference_condition() {
    use ExprContext::*;
    ok(r#"entryAttr("type") == "chapter""#, Reference);
    ok(r#"hasToken(entryAttr("type"), "a")"#, Reference);
    rejected(
        r#"entryAttr("type") == "x""#,
        Row,
        "`entryAttr(…)` is not available in a row condition",
    );
    rejected(
        r#"entryAttr("type") == "x""#,
        Table,
        "`entryAttr(…)` is not available in a table condition",
    );
    rejected(r#"entryAttr(param("a")) == "x""#, Reference, "one quoted attribute name");
    rejected(r#"entryAttr("a", "b") == "x""#, Reference, "one quoted attribute name");
}

#[test]
fn relation_calls_are_extracted_distinct_and_in_source_order() {
    use datei_core::processing::dt_condition::{relation_calls, Relation, RelationCall, RelationSubject};
    let calls = relation_calls(
        r#"hasAncestor("entry", "div", "type", "a")
           && (hasDescendant("node", "note", "n", "1") || hasDescendantToken("node", "note", "n", "2"))
           && hasAncestorToken("entry", "div", "type", "b")"#,
    );
    let rc =
        |relation, element: &str, attr: &str| RelationCall { relation, element: element.into(), attr: attr.into() };
    assert_eq!(
        calls,
        vec![
            (RelationSubject::Entry, rc(Relation::Ancestor, "div", "type")),
            (RelationSubject::Node, rc(Relation::Descendant, "note", "n")),
        ]
    );
}
