//! Record element namespace at load time.
//!
//! Verifies the schema-v4 `nodes.namespace` column is populated by
//! `IrDb::load_source_file`:
//!
//! 1. TEI-default-namespace elements → `NULL`.
//! 2. Foreign-NS elements (e.g. `<svg xmlns="...">`) → URI stored.
//! 3. Nested foreign-NS via `xmlns` redeclaration → URI stored on every descendant inside the
//!    foreign-NS subtree.
//!
//! Per CLAUDE.md "the render contract" the renderer uses this column to emit
//! `<tei-x-{name} data-ns="{uri}">` for foreign-NS elements. This
//! test only checks the storage layer.

use std::path::PathBuf;

use datei_store_build::ir::writes::*;
use datei_store_build::ir::IrDb;
use rusqlite::Connection;
use tempfile::TempDir;

/// Helper: open a temp IR DB, register a synthetic source file, load
/// the given XML, and return a raw connection to the underlying SQLite
/// file so we can inspect `nodes.namespace` directly.
fn load_xml_and_open_conn(xml: &str) -> (TempDir, PathBuf) {
    let tmp = TempDir::new().expect("tempdir");
    let db_path = tmp.path().join("ir.sqlite");
    let xml_path = tmp.path().join("doc.xml");
    std::fs::write(&xml_path, xml).unwrap();

    let mut db = IrDb::open(&db_path).expect("open IR");
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("doc.xml").unwrap(),
            &xml_path.to_string_lossy(),
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .expect("register");
    db.load_source_file(sf, xml, &datei_store_build::odd::conflict::ConflictMap::default())
        .expect("load");
    db.close().expect("close");

    (tmp, db_path)
}

#[test]
fn tei_default_namespace_elements_store_null() {
    let xml = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
        <teiHeader><fileDesc/></teiHeader>
        <text><body><p>hello</p></body></text>
    </TEI>"#;

    let (_tmp, path) = load_xml_and_open_conn(xml);
    let conn = Connection::open(&path).unwrap();

    // Every element row must have namespace IS NULL — TEI default NS
    // collapses to NULL per the v4 contract.
    let non_null: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM nodes \
             WHERE kind = 'element' AND namespace IS NOT NULL",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(non_null, 0, "TEI-default-NS elements must store namespace=NULL");

    // Sanity: we did load some elements (otherwise the above is vacuous).
    let total: i64 = conn
        .query_row("SELECT COUNT(*) FROM nodes WHERE kind = 'element'", [], |r| r.get(0))
        .unwrap();
    assert!(total >= 5, "expected at least 5 TEI elements, got {total}");
}

#[test]
fn foreign_namespace_element_stores_uri() {
    // SVG inside TEI <figure>. The <svg> root and every descendant
    // inherit the SVG namespace.
    let xml = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
        <text><body><p>
            <figure>
                <svg xmlns="http://www.w3.org/2000/svg">
                    <g><circle/></g>
                </svg>
            </figure>
        </p></body></text>
    </TEI>"#;

    let (_tmp, path) = load_xml_and_open_conn(xml);
    let conn = Connection::open(&path).unwrap();

    // The svg element + g + circle all live in the SVG namespace.
    let svg_ns = "http://www.w3.org/2000/svg";
    for name in ["svg", "g", "circle"] {
        let ns: Option<String> = conn
            .query_row(
                "SELECT namespace FROM nodes \
                 WHERE element_name = ?1 AND kind = 'element' LIMIT 1",
                [name],
                |r| r.get(0),
            )
            .unwrap_or_else(|e| panic!("expected element `{name}` in nodes: {e}"));
        assert_eq!(ns.as_deref(), Some(svg_ns), "element `{name}` must record SVG namespace");
    }

    // The enclosing TEI-NS <figure> stays NULL.
    let figure_ns: Option<String> = conn
        .query_row(
            "SELECT namespace FROM nodes \
             WHERE element_name = 'figure' AND kind = 'element' LIMIT 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(figure_ns.is_none(), "TEI-NS <figure> must store namespace=NULL");
}

#[test]
fn nested_xmlns_redeclaration_stores_uri_on_descendants() {
    // Two foreign namespaces nested under TEI: a MathML <math> inside
    // a TEI <formula>, with an `<mrow>` descendant also in the MathML
    // namespace.
    let xml = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
        <text><body><p>
            <formula>
                <math xmlns="http://www.w3.org/1998/Math/MathML">
                    <mrow><mi>x</mi></mrow>
                </math>
            </formula>
        </p></body></text>
    </TEI>"#;

    let (_tmp, path) = load_xml_and_open_conn(xml);
    let conn = Connection::open(&path).unwrap();

    let math_ns = "http://www.w3.org/1998/Math/MathML";

    // Every MathML element must carry the MathML namespace URI.
    for name in ["math", "mrow", "mi"] {
        let ns: Option<String> = conn
            .query_row(
                "SELECT namespace FROM nodes \
                 WHERE element_name = ?1 AND kind = 'element' LIMIT 1",
                [name],
                |r| r.get(0),
            )
            .unwrap_or_else(|e| panic!("expected element `{name}` in nodes: {e}"));
        assert_eq!(ns.as_deref(), Some(math_ns), "element `{name}` must record MathML namespace");
    }

    // <formula> is in the TEI default namespace and stays NULL.
    let formula_ns: Option<String> = conn
        .query_row(
            "SELECT namespace FROM nodes \
             WHERE element_name = 'formula' AND kind = 'element' LIMIT 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(formula_ns.is_none(), "TEI-NS <formula> must store namespace=NULL");
}

#[test]
fn text_nodes_store_null_namespace() {
    // Text rows always store namespace=NULL regardless of the parent
    // element's namespace.
    let xml = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
        <text><body><p>plain</p>
            <figure>
                <svg xmlns="http://www.w3.org/2000/svg">
                    <title>chart label</title>
                </svg>
            </figure>
        </body></text>
    </TEI>"#;

    let (_tmp, path) = load_xml_and_open_conn(xml);
    let conn = Connection::open(&path).unwrap();

    let text_with_ns: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM nodes \
             WHERE kind = 'text' AND namespace IS NOT NULL",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(text_with_ns, 0, "text rows must always have namespace=NULL");
}
