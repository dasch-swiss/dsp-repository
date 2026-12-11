//! Evaluation of DaTEI Table display conditions
//! (`src/processing/dt_condition.rs`): the Parzival worked-example
//! guards against realistic bindings, the missing-value defaults, and
//! the Appendix-A error policy — every failure mode (compile failure,
//! eval error, non-boolean result) evaluates to `false`, never an
//! error surface.

use std::collections::HashMap;
use std::sync::Arc;

use datei_core::processing::dt_condition::{compile, DtConditionEnv, DtNodeBindings, Relation, RelationCall};

fn env() -> DtConditionEnv {
    DtConditionEnv {
        chunk_index: Some(3),
        file_name: Some("d.xml".into()),
        params: Arc::new(HashMap::from([("hl".to_string(), "yes".to_string())])),
    }
}

/// A unit-scoped cell's env: no sequential-chunk position.
fn unit_env() -> DtConditionEnv {
    DtConditionEnv {
        chunk_index: None,
        file_name: Some("1553.xml".into()),
        params: Arc::new(HashMap::new()),
    }
}

fn verse(id: &str) -> DtNodeBindings {
    DtNodeBindings {
        name: "l".into(),
        id: id.into(),
        durable_id: None,
        relations: Default::default(),
        attrs: Arc::new(HashMap::from([
            ("xml:id".to_string(), id.to_string()),
            ("n".to_string(), "30".to_string()),
        ])),
        // The verse starts after `<pb n="12"/>`.
        milestones: Arc::new(HashMap::from([(
            "pb".to_string(),
            HashMap::from([("n".to_string(), "12".to_string())]),
        )])),
        images: Default::default(),
    }
}

fn eval_row(source: &str, id: &str) -> bool {
    compile(source).eval(&env(), Some(&verse(id)))
}

fn eval_table(source: &str) -> bool {
    compile(source).eval(&env(), None)
}

#[test]
fn the_parzival_guards() {
    // The strophe divider: fires on verse .30, not on .29.
    assert!(eval_row(r#"matches(node.id, "\\.30$")"#, "d_1.30"));
    assert!(!eval_row(r#"matches(node.id, "\\.30$")"#, "d_1.29"));
    // Arithmetic flavor (f64 vs int literal compares cross-type).
    assert!(eval_row(r#"num(seg(node.id, ".", -1)) == 30"#, "d_1.30"));
    assert!(!eval_row(r#"num(seg(node.id, ".", -1)) == 30"#, "d_1.29"));
}

#[test]
fn bindings_and_functions() {
    assert!(eval_row("true", "d_1.01"));
    assert!(!eval_row("false", "d_1.01"));
    assert!(eval_row(r#"node.name == "l""#, "d_1.01"));
    assert!(eval_row(r#"node.id.startsWith("d_")"#, "d_1.01"));
    assert!(eval_row(r#"endsWith(node.id, ".01")"#, "d_1.01"));
    assert!(eval_row(r#"attr("n") == "30""#, "d_1.01"));
    assert!(eval_row(r#"attr("xml:id") == "d_1.01""#, "d_1.01"));
    // Missing attribute / parameter read as "".
    assert!(eval_row(r#"attr("rend") == """#, "d_1.01"));
    assert!(eval_row(r#"!exists(attr("rend")) && exists(attr("n"))"#, "d_1.01"));
    assert!(eval_table(r#"param("hl") == "yes""#));
    assert!(eval_table(r#"param("missing") == """#));
    // Table bindings.
    assert!(eval_table("chunk.index >= 2"));
    assert!(eval_table(r#"file.name == "d.xml""#));
    // seg edges: negative index, out-of-range ⇒ "".
    assert!(eval_row(r#"seg(node.id, ".", -1) == "01""#, "d_1.01"));
    assert!(eval_row(r#"seg(node.id, ".", -5) == """#, "d_1.01"));
}

#[test]
fn unit_env_leaves_chunk_index_unbound() {
    // No sequential-chunk position in a unit-scoped cell: `chunk.index`
    // is an unbound reference, so any condition touching it is false
    // (unknown-reference ⇒ false), not a guessed value. `file.name` and
    // `param(…)` still work.
    let unit = unit_env();
    assert!(!compile("chunk.index >= 0").eval(&unit, None));
    assert!(!compile("chunk.index == 0").eval(&unit, None));
    // Positive control: file.name is bound, so a condition on it still
    // evaluates — the whole env is not simply failing.
    assert!(compile(r#"file.name == "1553.xml""#).eval(&unit, None));
    // And the sequential env still reads chunk.index normally.
    assert!(compile("chunk.index >= 2").eval(&env(), None));
}

#[test]
fn every_failure_mode_is_false() {
    // Render-time compile failure (restored config that bypassed save
    // validation) — false, not a panic or error.
    assert!(!eval_row("&&& nonsense", "d_1.01"));
    // Eval error: num("") on a missing attribute.
    assert!(!eval_row(r#"num(attr("missing")) > 0"#, "d_1.01"));
    // Eval error: a `matches` pattern that only fails at eval time.
    assert!(!eval_row(r#"matches(node.id, "[")"#, "d_1.01"));
    // Non-boolean result — a string is not a firing guard.
    assert!(!eval_row(r#"param("hl")"#, "d_1.01"));
    // node bindings absent in a table evaluation.
    assert!(!eval_table(r#"node.name == "l""#));
    assert!(!eval_table(r#"attr("n") == "30""#));
}

/// A cell rendered for a unit spanning every file has no single file,
/// so `file.name` is unbound — the same treatment `chunk.index` gets.
///
/// The bug this pins: binding it to `""` instead leaves the reference
/// resolvable, and every predicate that a empty string satisfies then
/// reads TRUE — so a guard written to *narrow* by file would fire in a
/// unit cell it was meant to exclude.
#[test]
fn an_absent_file_name_leaves_file_unbound_rather_than_empty() {
    let env = DtConditionEnv {
        chunk_index: None,
        file_name: None,
        params: Arc::new(HashMap::new()),
    };
    for expr in [
        r#"file.name.matches(".*")"#,
        r#"file.name.endsWith("")"#,
        r#"file.name.startsWith("")"#,
        r#"file.name == """#,
        r#"file.name == "1553.xml""#,
    ] {
        assert!(
            !compile(expr).eval(&env, None),
            "`{expr}` must be false where there is no file, not true \
             because the name reads as empty"
        );
    }
}

// ---------------------------------------------------------------------------
// Driven-grid bindings
// ---------------------------------------------------------------------------

fn grid() -> datei_core::processing::dt_condition::DtGridBindings {
    datei_core::processing::dt_condition::DtGridBindings {
        column: Some(("w1553".to_string(), 0)),
        alignment_id: Some("GEN.1.1".to_string()),
        alignment_index: 2,
        window_id: "GEN.1".into(),
        alignment_type: None,
        columns: Vec::new(),
        ..Default::default()
    }
}

fn eval_cell(source: &str) -> bool {
    compile(source).eval_in_grid(&unit_env(), Some(&verse("l-1")), Some(&grid()))
}

/// Each of the five cell bindings is readable from a cell
/// condition, by id and by index.
#[test]
fn a_cell_condition_can_test_its_column_row_and_window() {
    assert!(eval_cell(r#"column.id == "w1553""#));
    assert!(eval_cell("column.index == 0"));
    assert!(eval_cell(r#"alignment.id == "GEN.1.1""#));
    assert!(eval_cell("alignment.index == 2"));
    assert!(eval_cell(r#"window.id == "GEN.1""#));
    // The discriminating case the binding exists for: styling the
    // first column differently from the rest.
    assert!(eval_cell(r#"column.index == 0 && window.id == "GEN.1""#));
    assert!(!eval_cell(r#"column.id == "w1611""#));
}

/// Off a grid the three are unbound, so a condition naming one is
/// false — the same unknown-reference rule that makes `chunk.index`
/// false on a unit-scoped render, not a new behaviour.
#[test]
fn the_grid_bindings_are_absent_off_a_grid() {
    for source in [
        r#"column.id == "w1553""#,
        "column.index == 0",
        r#"alignment.id == "GEN.1.1""#,
        "alignment.index == 2",
        r#"window.id == "GEN.1""#,
    ] {
        assert!(
            !compile(source).eval(&unit_env(), Some(&verse("l-1"))),
            "`{source}` must be false where there is no grid"
        );
        // Negating it does not rescue it: an unknown reference is an
        // evaluation error, so `!x` is false too rather than true.
        assert!(
            !compile(&format!("!({source})")).eval(&unit_env(), Some(&verse("l-1"))),
            "`!({source})` must be false too — an unbound reference errors"
        );
    }
}

/// A row-level condition has no single node, so `node.*` is false
/// there while the row's own bindings still read.
#[test]
fn a_row_level_condition_naming_node_is_false_but_row_bindings_hold() {
    let row_level = |source: &str| compile(source).eval_in_grid(&unit_env(), None, Some(&grid()));

    assert!(!row_level(r#"node.name == "l""#));
    assert!(!row_level(r#"attr("n") == "30""#));
    // Not a blanket false: the row's own position is bound and usable.
    assert!(row_level("alignment.index == 2"));
    assert!(row_level(r#"window.id == "GEN.1""#));
}

/// `eval` and `eval_in_grid` agree wherever no grid binding is named,
/// so adding the grid cannot change an existing condition's verdict.
#[test]
fn adding_grid_bindings_does_not_change_an_existing_condition() {
    for source in [
        r#"node.name == "l""#,
        r#"attr("n") == "30""#,
        r#"file.name == "1553.xml""#,
        "chunk.index == 3",
        r#"param("hl") == "yes""#,
    ] {
        let c = compile(source);
        assert_eq!(
            c.eval(&unit_env(), Some(&verse("l-1"))),
            c.eval_in_grid(&unit_env(), Some(&verse("l-1")), Some(&grid())),
            "`{source}` must not change verdict when a grid is bound"
        );
    }
}

/// A row-level condition has no column, and the binding is *absent*
/// rather than an empty-string sentinel: `column.id == ""` and
/// `column.id.matches(".*")` must be false, not true. Binding `""`
/// would answer a question the row cannot answer — the same reason
/// `DtConditionEnv` leaves an absent `file.name` unbound.
#[test]
fn a_row_level_condition_has_no_column_rather_than_an_empty_one() {
    let row_level = datei_core::processing::dt_condition::DtGridBindings {
        column: None,
        alignment_id: Some("GEN.1.1".into()),
        alignment_index: 0,
        window_id: "GEN.1".into(),
        alignment_type: None,
        columns: Vec::new(),
        ..Default::default()
    };
    let eval = |source: &str| compile(source).eval_in_grid(&unit_env(), None, Some(&row_level));

    for source in [
        r#"column.id == """#,
        r#"column.id.matches(".*")"#,
        r#"column.id.endsWith("")"#,
        "column.index < 0",
        "column.index == 0",
    ] {
        assert!(
            !eval(source),
            "`{source}` must be false: an absent column is silence, not a \
             sentinel that answers every loose predicate"
        );
    }
    // The bindings a row *can* answer still work.
    assert!(eval("alignment.index == 0"));
    assert!(eval(r#"alignment.id == "GEN.1.1""#));
    assert!(eval(r#"window.id == "GEN.1""#));
}

/// An absent `row.id` is unbound the same way an absent `column` is,
/// although the two reach it differently: `column` is an omitted
/// variable, while `row` is bound as a map with its `id` key left
/// out. A missing key on a bound map is an evaluation error too, so
/// both are silence — proven here rather than assumed, since only one
/// of the two is structurally an unknown *reference*.
#[test]
fn an_absent_alignment_id_is_as_unbound_as_an_absent_column() {
    let no_alignment_id = datei_core::processing::dt_condition::DtGridBindings {
        column: Some(("wA".to_string(), 0)),
        alignment_id: None,
        alignment_index: 3,
        window_id: "w1".into(),
        alignment_type: None,
        columns: Vec::new(),
        ..Default::default()
    };
    let eval = |source: &str| compile(source).eval_in_grid(&unit_env(), None, Some(&no_alignment_id));

    for source in [r#"alignment.id == """#, r#"alignment.id.matches(".*")"#] {
        assert!(
            !eval(source),
            "`{source}` must be false: a missing map key is silence, \
             not an empty string"
        );
    }
    // The siblings that ARE bound still answer.
    assert!(eval("alignment.index == 3"));
    assert!(eval(r#"column.id == "wA""#));
}

/// The binding is `alignment.*`, not `row.*`. A guard written
/// against the old name is unbound — false, not silently true —
/// which is what makes the rename safe to have done.
#[test]
fn the_old_row_binding_is_gone() {
    let grid = datei_core::processing::dt_condition::DtGridBindings {
        column: Some(("wA".to_string(), 0)),
        alignment_id: Some("GEN.1.1".to_string()),
        alignment_index: 0,
        window_id: "GEN.1".into(),
        alignment_type: None,
        columns: Vec::new(),
        ..Default::default()
    };
    let eval = |s: &str| compile(s).eval_in_grid(&unit_env(), None, Some(&grid));
    assert!(eval(r#"alignment.id == "GEN.1.1""#), "the new name binds");
    assert!(eval("alignment.index == 0"));
    assert!(!eval(r#"row.id == "GEN.1.1""#), "the old name does not");
    assert!(!eval("row.index == 0"));
}

// ---------------------------------------------------------------------------
// Band guards: selecting which alignments a band definition paints
// ---------------------------------------------------------------------------

use datei_core::processing::dt_condition::DtGridBindings;

fn node_named(name: &str, id: &str) -> DtNodeBindings {
    DtNodeBindings {
        name: name.into(),
        id: id.into(),
        durable_id: None,
        relations: Default::default(),
        attrs: Arc::new(HashMap::new()),
        milestones: Arc::new(HashMap::new()),
        images: Default::default(),
    }
}

/// A band guard sees the whole alignment: its declared type, and
/// every column's node by id.
fn band_guard(alignment_type: Option<&str>, columns: Vec<(&str, Option<&str>)>) -> DtGridBindings {
    DtGridBindings {
        column: None,
        alignment_id: Some("GEN.1.head".into()),
        alignment_index: 0,
        window_id: "GEN.1".into(),
        alignment_type: alignment_type.map(str::to_string),
        columns: columns
            .into_iter()
            .map(|(col, name)| (col.to_string(), name.map(|n| node_named(n, "x"))))
            .collect(),
        ..Default::default()
    }
}

/// The primary selector: a driving file that declares what it
/// aligned lets a band definition say which kind it paints.
#[test]
fn a_band_guard_selects_on_the_declared_alignment_type() {
    let header = band_guard(Some("header"), vec![("wA", Some("head"))]);
    let verse = band_guard(Some("verse"), vec![("wA", Some("ab"))]);
    let eval = |g: &DtGridBindings, s: &str| compile(s).eval_in_grid(&unit_env(), None, Some(g));

    assert!(eval(&header, r#"alignment.type == "header""#));
    assert!(!eval(&verse, r#"alignment.type == "header""#));
    assert!(eval(&verse, r#"alignment.type == "verse""#));
}

/// An untyped alignment leaves the binding absent, so a type guard
/// is false rather than matching an empty string — the same
/// silence-over-a-guess rule the other optional bindings keep.
#[test]
fn an_untyped_alignment_matches_no_type_guard() {
    let untyped = band_guard(None, vec![("wA", Some("head"))]);
    let eval = |s: &str| compile(s).eval_in_grid(&unit_env(), None, Some(&untyped));

    assert!(!eval(r#"alignment.type == "header""#));
    assert!(!eval(r#"alignment.type == """#), "absent is not the empty string");
    // A band with no type guard still paints it.
    assert!(eval("true"));
}

/// The escape hatch: an untyped file can still be designed against,
/// by asking what each column actually holds. This is the case the
/// Bibles corpus forces — 1553 encodes a bare `<head>` where 1611
/// and 1726 encode `<head type="bookTitle">`.
#[test]
fn a_band_guard_can_ask_what_each_column_holds() {
    let mixed = band_guard(
        None,
        vec![
            ("w1553", Some("head")),
            ("w1611", Some("head")),
            // This witness has no header at this locus.
            ("w1726", None),
        ],
    );
    let eval = |s: &str| compile(s).eval_in_grid(&unit_env(), None, Some(&mixed));

    assert!(eval(r#"colName("w1553") == "head""#));
    assert!(
        eval(r#"colName("w1553") == "head" || colName("w1726") == "head""#),
        "OR across columns is how a partially-encoded header is caught"
    );
    assert!(
        !eval(r#"colName("w1726") == "head""#),
        "a column holding nothing answers empty, so the guard is false"
    );
    assert!(
        eval(r#"colName("w1553") == "head" && colName("w1611") == "head""#),
        "AND works too — both witnesses encode it"
    );
}

/// A column the alignment does not declare answers empty rather than
/// erroring, so a guard naming a witness this window lacks is simply
/// false.
#[test]
fn a_guard_naming_an_undeclared_column_is_false_not_an_error() {
    let two = band_guard(Some("verse"), vec![("wA", Some("ab")), ("wB", Some("ab"))]);
    let eval = |s: &str| compile(s).eval_in_grid(&unit_env(), None, Some(&two));

    assert!(!eval(r#"colName("wZZZ") == "ab""#));
    assert!(
        eval(r#"colName("wZZZ") == """#),
        "an absent column reads as empty, which is checkable"
    );
    // And the real columns still answer.
    assert!(eval(r#"colName("wA") == "ab""#));
}

/// A witness `@xml:id` may contain characters no identifier grammar
/// accepts. The function form takes them as a string, so a legal id
/// is never unaddressable.
#[test]
fn a_column_id_that_is_not_an_identifier_is_still_addressable() {
    let odd = band_guard(Some("verse"), vec![("w-1553.a", Some("ab"))]);
    assert!(compile(r#"colName("w-1553.a") == "ab""#).eval_in_grid(&unit_env(), None, Some(&odd)));
}

/// `node.*` stays unbound at band level: a band spans every column,
/// so there is still no single node to name.
#[test]
fn node_remains_unbound_at_band_level() {
    let g = band_guard(Some("header"), vec![("wA", Some("head"))]);
    let eval = |s: &str| compile(s).eval_in_grid(&unit_env(), None, Some(&g));
    assert!(!eval(r#"node.name == "head""#));
    // `colName` is how you ask instead.
    assert!(eval(r#"colName("wA") == "head""#));
}

/// `milestone(kind, attr)` reads the node's looked-up milestone state:
/// `""` for a kind or attribute with no preceding occurrence.
#[test]
fn the_milestone_lookup_reads_the_node_s_milestone_state() {
    assert!(eval_row(r#"milestone("pb", "n") == "12""#, "d_1.30"));
    assert!(eval_row(r#"milestone("pb", "facs") == """#, "d_1.30"));
    assert!(eval_row(r#"milestone("cb", "n") == """#, "d_1.30"));
    assert!(!eval_row(r#"exists(milestone("cb", "n"))"#, "d_1.30"));
}

fn param_env(x: &str) -> DtConditionEnv {
    DtConditionEnv {
        params: Arc::new(HashMap::from([("x".to_string(), x.to_string())])),
        ..env()
    }
}

#[test]
fn has_token_matches_whole_whitespace_separated_tokens() {
    let eval = |s: &str| compile(s).eval(&env(), None);
    assert!(eval(r#"hasToken("gloss", "gloss")"#));
    assert!(eval(r#"hasToken("a gloss  b", "gloss")"#));
    assert!(eval(r#"hasToken("a\tb", "b")"#));
    assert!(!eval(r#"hasToken("glossary", "gloss")"#));
    assert!(!eval(r#"hasToken("", "gloss")"#));
    assert!(!eval(r#"hasToken("a b", "")"#));
    assert!(!eval(r#"hasToken("", "")"#));
}

#[test]
fn has_token_splits_on_xml_whitespace_only() {
    let eval = |s: &str| compile(s).eval(&env(), None);
    assert!(eval(r#"hasToken("a\u00a0b c", "a\u00a0b")"#));
    assert!(eval(r#"hasToken("a\u00a0b c", "c")"#));
    assert!(!eval(r#"hasToken("a\u00a0b", "b")"#));
}

#[test]
fn plus_concatenates_strings() {
    assert!(compile(r##""#" + param("x") == "#H1""##).eval(&param_env("H1"), None));
    assert!(!compile(r##""#" + param("x") == "#H2""##).eval(&param_env("H1"), None));
}

#[test]
fn plus_with_a_number_evaluates_false() {
    assert!(!compile(r#"param("x") + 1 == "H11""#).eval(&param_env("H1"), None));
}

fn call(relation: Relation, element: &str, attr: &str) -> RelationCall {
    RelationCall { relation, element: element.into(), attr: attr.into() }
}

fn with_relations(facts: Vec<(RelationCall, Vec<&str>)>) -> DtNodeBindings {
    DtNodeBindings {
        relations: Arc::new(
            facts
                .into_iter()
                .map(|(k, v)| (k, v.into_iter().map(String::from).collect()))
                .collect(),
        ),
        ..node_named("l", "v1")
    }
}

#[test]
fn relation_functions_read_the_node_s_facts() {
    let node = with_relations(vec![
        (call(Relation::Descendant, "note", "type"), vec!["gloss", "var lit"]),
        (call(Relation::Ancestor, "div", "type"), vec!["chapter"]),
    ]);
    let eval = |s: &str| compile(s).eval(&env(), Some(&node));
    assert!(eval(r#"hasDescendant("node", "note", "type", "gloss")"#));
    assert!(!eval(r#"hasDescendant("node", "note", "type", "var")"#));
    assert!(eval(r#"hasDescendantToken("node", "note", "type", "lit")"#));
    assert!(!eval(r#"hasDescendantToken("node", "note", "type", "")"#));
    assert!(eval(r#"hasAncestor("node", "div", "type", "chapter")"#));
    assert!(!eval(r#"hasAncestor("node", "div", "type", "book")"#));
    assert!(eval(r#"hasAncestorToken("node", "div", "type", "chapter")"#));
    assert!(!eval(r#"hasAncestorToken("node", "div", "type", "chap")"#));
}

#[test]
fn a_relation_call_missing_from_the_facts_has_no_relatives() {
    let node = with_relations(vec![]);
    assert!(!compile(r#"hasDescendant("node", "note", "type", "gloss")"#).eval(&env(), Some(&node)));
    assert!(!compile(r#"hasAncestorToken("node", "div", "type", "x")"#).eval(&env(), Some(&node)));
}

#[test]
fn relation_functions_read_the_entry_s_facts_for_the_entry_subject() {
    let node = with_relations(vec![(call(Relation::Descendant, "note", "type"), vec!["node-only"])]);
    let entry = with_relations(vec![
        (call(Relation::Descendant, "note", "type"), vec!["gloss"]),
        (call(Relation::Ancestor, "div", "type"), vec!["a b"]),
    ]);
    let eval = |s: &str| compile(s).eval_with_entry(&env(), Some(&node), Some(&entry));
    assert!(eval(r#"hasDescendant("entry", "note", "type", "gloss")"#));
    assert!(!eval(r#"hasDescendant("entry", "note", "type", "node-only")"#));
    assert!(eval(r#"hasDescendant("node", "note", "type", "node-only")"#));
    assert!(eval(r#"hasAncestorToken("entry", "div", "type", "b")"#));
    assert!(!eval(r#"hasAncestor("entry", "div", "type", "b")"#));
}

#[test]
fn the_entry_subject_without_an_entry_is_false() {
    let node = with_relations(vec![(call(Relation::Descendant, "note", "type"), vec!["gloss"])]);
    assert!(!compile(r#"hasDescendant("entry", "note", "type", "gloss")"#).eval_with_entry(&env(), Some(&node), None));
}

#[test]
fn entry_attr_reads_the_entry_s_attributes() {
    let entry = DtNodeBindings {
        attrs: Arc::new(HashMap::from([("type".to_string(), "chapter".to_string())])),
        ..node_named("div", "d1")
    };
    let eval = |s: &str, entry: Option<&DtNodeBindings>| {
        compile(s).eval_with_entry(&env(), Some(&node_named("l", "v1")), entry)
    };
    assert!(eval(r#"entryAttr("type") == "chapter""#, Some(&entry)));
    assert!(eval(r#"entryAttr("n") == """#, Some(&entry)));
    assert!(eval(r#"entryAttr("type") == """#, None));
}
