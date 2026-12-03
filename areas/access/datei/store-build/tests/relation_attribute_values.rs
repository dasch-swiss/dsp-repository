//! `relation_attribute_values` gathers the attribute values of a node's
//! relatives in document order.

use std::collections::HashMap;

use datei_store_build::ir::query::{relation_attribute_values, relation_attribute_values_sql, RelativeAxis};
use datei_store_build::ir::types::NodeId;
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::IrDb;
use rusqlite::Connection;
use tempfile::NamedTempFile;

const XML: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<teiHeader><fileDesc><titleStmt><title>T</title></titleStmt></fileDesc></teiHeader>
<text><body>
<div type="outer" xml:id="d1"><div type="inner" xml:id="d2">
<app xml:id="a1"><rdg wit="#A">x</rdg><rdg>none</rdg><rdg wit="#B">y</rdg></app>
</div></div>
<app xml:id="a2"><rdg wit="#C">z</rdg></app>
</body></text>
</TEI>"##;

fn seed() -> (NamedTempFile, Connection) {
    let tmp = NamedTempFile::new().unwrap();
    let mut db = IrDb::open(tmp.path()).unwrap();
    let view = db.ensure_view("v").unwrap();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("doc.xml").unwrap(),
            "doc.xml",
            ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, XML, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    db.bind_view_file(view, sf, ViewFileKind::Tei, 0).unwrap();
    drop(db);
    let conn = Connection::open(tmp.path()).unwrap();
    (tmp, conn)
}

fn node_by_xml_id(conn: &Connection, id: &str) -> NodeId {
    NodeId(
        conn.query_row("SELECT id FROM nodes WHERE xml_id = ?", [id], |r| r.get(0))
            .unwrap(),
    )
}

fn spell(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| n.to_string()).collect()
}

fn down(conn: &Connection, nodes: &[NodeId], element: &str, attr: &str) -> HashMap<NodeId, Vec<String>> {
    relation_attribute_values(conn, RelativeAxis::Descendant, nodes, &spell(&[element]), attr).unwrap()
}

fn up(conn: &Connection, nodes: &[NodeId], element: &str, attr: &str) -> HashMap<NodeId, Vec<String>> {
    relation_attribute_values(conn, RelativeAxis::Ancestor, nodes, &spell(&[element]), attr).unwrap()
}

fn values(map: &HashMap<NodeId, Vec<String>>, n: NodeId) -> Vec<&str> {
    map.get(&n).map(|v| v.iter().map(String::as_str).collect()).unwrap_or_default()
}

#[test]
fn descendants_in_document_order_skipping_missing_attr() {
    let (_t, conn) = seed();
    let a1 = node_by_xml_id(&conn, "a1");
    let a2 = node_by_xml_id(&conn, "a2");
    let got = down(&conn, &[a1, a2], "rdg", "wit");
    assert_eq!(values(&got, a1), vec!["#A", "#B"]);
    assert_eq!(values(&got, a2), vec!["#C"]);
}

#[test]
fn descendants_exclude_the_subject() {
    let (_t, conn) = seed();
    let d1 = node_by_xml_id(&conn, "d1");
    let got = down(&conn, &[d1], "div", "type");
    assert_eq!(values(&got, d1), vec!["inner"]);
}

#[test]
fn ancestors_run_to_the_root() {
    let (_t, conn) = seed();
    let a1 = node_by_xml_id(&conn, "a1");
    let got = up(&conn, &[a1], "div", "type");
    assert_eq!(values(&got, a1), vec!["outer", "inner"]);
}

#[test]
fn every_given_spelling_matches() {
    let (_t, conn) = seed();
    let d1 = node_by_xml_id(&conn, "d1");
    let got =
        relation_attribute_values(&conn, RelativeAxis::Descendant, &[d1], &spell(&["div", "app"]), "xml:id").unwrap();
    assert_eq!(values(&got, d1), vec!["d2", "a1"]);
}

#[test]
fn xml_id_is_read_from_the_node_row() {
    let (_t, conn) = seed();
    let d1 = node_by_xml_id(&conn, "d1");
    let a1 = node_by_xml_id(&conn, "a1");
    let below = down(&conn, &[d1], "app", "xml:id");
    assert_eq!(values(&below, d1), vec!["a1"]);
    let above = up(&conn, &[a1], "div", "xml:id");
    assert_eq!(values(&above, a1), vec!["d1", "d2"]);
}

#[test]
fn no_spellings_give_an_empty_map() {
    let (_t, conn) = seed();
    let a1 = node_by_xml_id(&conn, "a1");
    let none: Vec<String> = Vec::new();
    for axis in [RelativeAxis::Descendant, RelativeAxis::Ancestor] {
        let got = relation_attribute_values(&conn, axis, &[a1], &none, "wit").unwrap();
        assert!(got.is_empty());
    }
}

#[test]
fn each_axis_uses_its_range_index_without_scanning_relatives() {
    let (_t, conn) = seed();
    for (axis, index) in [
        (RelativeAxis::Descendant, "idx_nodes_source_doc_order"),
        (RelativeAxis::Ancestor, "idx_nodes_source_element_doc_order"),
    ] {
        for xml_id in [false, true] {
            let sql = relation_attribute_values_sql(axis, xml_id, 1, 1);
            let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
            let plan: Vec<String> = stmt
                .query_map(
                    rusqlite::params_from_iter(
                        std::iter::repeat_n("x", if xml_id { 2 } else { 3 }).map(|s| s.to_string()),
                    ),
                    |r| r.get::<_, String>(3),
                )
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap();
            assert!(
                plan.iter().any(|d| d.starts_with("SEARCH r USING") && d.contains(index)),
                "{axis:?} xml_id={xml_id}: {plan:?}"
            );
        }
    }
}
