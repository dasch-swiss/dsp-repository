//! The milestone readers in `src/ir/query.rs` must search `nodes` through
//! `idx_nodes_source_element_doc_order`, never scan it; the seed and range
//! readers seek within a doc_order bound. Each statement here is an exact
//! copy of the reader's SQL; a source guard asserts the reader still
//! carries the same text.

use rusqlite::Connection;

const INDEX: &str = "idx_nodes_source_element_doc_order";

const SEED: &str = "SELECT id, doc_order, xml_id FROM nodes \
         INDEXED BY idx_nodes_source_element_doc_order \
         WHERE source_file_id = ?1 AND element_name = ?2 AND doc_order < ?3 \
         ORDER BY doc_order DESC LIMIT 1";

const RANGE: &str = "SELECT id, doc_order, xml_id FROM nodes \
         INDEXED BY idx_nodes_source_element_doc_order \
         WHERE source_file_id = ?1 AND element_name = ?2 \
           AND doc_order >= ?3 AND doc_order < ?4 \
         ORDER BY doc_order";

const WITH_UNIT_RANGE: &str = "SELECT n.id, n.doc_order, a.value, n.xml_id \
         FROM nodes n INDEXED BY idx_nodes_source_element_doc_order \
         LEFT JOIN attributes a ON a.node_id = n.id AND a.name = 'unit' \
         WHERE n.source_file_id = ?1 AND n.element_name = 'milestone' \
           AND n.doc_order >= ?2 AND n.doc_order < ?3 \
         ORDER BY n.doc_order";

const UNIT_SEEDS: &str = "SELECT a.value, MAX(n.doc_order), n.id, n.xml_id \
         FROM nodes n INDEXED BY idx_nodes_source_element_doc_order \
         LEFT JOIN attributes a ON a.node_id = n.id AND a.name = 'unit' \
         WHERE n.source_file_id = ?1 AND n.element_name = 'milestone' \
           AND n.doc_order < ?2 \
         GROUP BY a.value \
         ORDER BY MAX(n.doc_order)";

fn conn() -> (tempfile::NamedTempFile, Connection) {
    let tmp = tempfile::NamedTempFile::new().unwrap();
    let db = datei_store::ir::IrDb::open(tmp.path()).unwrap();
    db.close().unwrap();
    let conn = Connection::open(tmp.path()).unwrap();
    (tmp, conn)
}

fn plan(conn: &Connection, sql: &str, args: &[rusqlite::types::Value]) -> Vec<String> {
    let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
    let rows = stmt
        .query_map(rusqlite::params_from_iter(args.iter()), |r| r.get::<_, String>(3))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    rows
}

/// The step that reads `nodes` (alias `nodes` or `n`).
fn nodes_step(steps: &[String]) -> &String {
    steps
        .iter()
        .find(|s| s.contains(" nodes") || s.contains(" n "))
        .unwrap_or_else(|| panic!("no step reads nodes: {steps:?}"))
}

fn assert_seek(steps: &[String]) {
    let step = nodes_step(steps);
    assert!(
        step.starts_with("SEARCH") && step.contains(INDEX),
        "must SEARCH nodes via {INDEX}: {steps:?}"
    );
    assert!(
        !steps.iter().any(|s| s.contains("SCAN nodes") || s.contains("SCAN n")),
        "must not scan nodes: {steps:?}"
    );
}

#[test]
fn seed_seeks_the_element_doc_order_index() {
    let (_tmp, conn) = conn();
    let steps = plan(&conn, SEED, &[1.into(), "pb".to_string().into(), 10.into()]);
    assert_seek(&steps);
    assert!(
        nodes_step(&steps).contains("doc_order<"),
        "doc_order must bound the seek: {steps:?}"
    );
}

#[test]
fn range_seeks_the_element_doc_order_index() {
    let (_tmp, conn) = conn();
    let steps = plan(&conn, RANGE, &[1.into(), "pb".to_string().into(), 10.into(), 20.into()]);
    assert_seek(&steps);
    assert!(
        nodes_step(&steps).contains("doc_order>"),
        "doc_order must bound the seek: {steps:?}"
    );
}

#[test]
fn with_unit_range_seeks_the_element_doc_order_index() {
    let (_tmp, conn) = conn();
    let steps = plan(&conn, WITH_UNIT_RANGE, &[1.into(), 10.into(), 20.into()]);
    assert_seek(&steps);
    assert!(
        nodes_step(&steps).contains("doc_order>"),
        "doc_order must bound the seek: {steps:?}"
    );
}

#[test]
fn unit_seeds_search_nodes_through_the_element_doc_order_index() {
    let (_tmp, conn) = conn();
    let steps = plan(&conn, UNIT_SEEDS, &[1.into(), 10.into()]);
    assert_seek(&steps);
}

#[test]
fn the_readers_carry_the_statements_checked_here() {
    let src = datei_core_testing::engine_source::read("src/ir/query.rs");
    // The Rust source joins literal lines with `\` + newline + indent.
    let flat = src.replace("\\\n", "");
    let squash = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let flat = squash(&flat);
    for sql in [SEED, RANGE, WITH_UNIT_RANGE, UNIT_SEEDS] {
        let needle = squash(sql);
        assert!(flat.contains(&needle), "reader SQL drifted: {needle}");
    }
}
