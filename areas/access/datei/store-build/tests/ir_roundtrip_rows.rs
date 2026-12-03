//! Row-shape gate.
//!
//! Load only; assert the contents of `nodes` and `attributes` match
//! the source XML on a 30-line fixture.
//!
//! Uses raw `rusqlite::Connection::open` to inspect IR DB state independently
//! of `IrDb`.

use std::path::PathBuf;

use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{IrDb, SourceFileId};
use rusqlite::Connection;
use tempfile::NamedTempFile;

const FIXTURE: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
  <teiHeader>
    <fileDesc>
      <titleStmt><title>Roundtrip Fixture</title></titleStmt>
      <publicationStmt><p>For test #2a.</p></publicationStmt>
      <sourceDesc><p>Inline source.</p></sourceDesc>
    </fileDesc>
  </teiHeader>
  <text>
    <body>
      <p xml:id="p1">
        On <date when="1834-08-08" cert="high">8 August 1834</date>
        <persName type="historical">Jeremias Gotthelf</persName> wrote.
      </p>
      <list type="bullet">
        <item>first</item>
        <item>second</item>
      </list>
    </body>
  </text>
</TEI>
"#;

/// Open a fresh IrDb backed by a NamedTempFile. Returns the keep-alive
/// tempfile, the path (so tests can re-open with raw rusqlite), and the
/// IrDb itself. The tempfile must outlive both the IrDb and any raw
/// `Connection` opened against the same path.
fn fresh_db() -> (NamedTempFile, PathBuf, IrDb) {
    let tmp = NamedTempFile::new().unwrap();
    let path = tmp.path().to_path_buf();
    let db = IrDb::open(&path).unwrap();
    (tmp, path, db)
}

#[test]
fn load_writes_one_node_per_element() {
    let (_tmp, path, mut db) = fresh_db();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("fixture.xml").unwrap(),
            "fixture.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();

    let stats = db
        .load_source_file(sf, FIXTURE, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();

    // Source elements:
    //   TEI, teiHeader, fileDesc, titleStmt, title, publicationStmt, p,
    //   sourceDesc, p, text, body, p, date, persName, list, item, item
    // = 17 elements
    assert_eq!(stats.elements, 17, "stats.elements");
    assert!(stats.text_nodes > 0, "stats.text_nodes > 0");

    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();
    let n_elements: i64 = conn
        .query_row("SELECT COUNT(*) FROM nodes WHERE kind='element'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n_elements, 17);
}

#[test]
fn load_writes_attributes_excluding_xml_id() {
    let (_tmp, path, mut db) = fresh_db();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("fixture.xml").unwrap(),
            "fixture.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, FIXTURE, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();

    // Source non-xml:id attributes:
    //   <date when="…" cert="…">    -> 2
    //   <persName type="…">          -> 1
    //   <list type="…">              -> 1
    // Total: 4. xml:id="p1" is in nodes.xml_id, NOT in attributes.
    let n_attrs: i64 = conn.query_row("SELECT COUNT(*) FROM attributes", [], |r| r.get(0)).unwrap();
    assert_eq!(n_attrs, 4, "non-xml:id attribute count");

    // No attribute row should be named "id" (xml:id goes elsewhere).
    let n_id_attrs: i64 = conn
        .query_row("SELECT COUNT(*) FROM attributes WHERE name='id'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n_id_attrs, 0, "xml:id must NOT be stored in attributes");

    // xml:id="p1" is present on the <p> element.
    let xml_id: String = conn
        .query_row(
            "SELECT xml_id FROM nodes WHERE element_name='p' AND xml_id IS NOT NULL",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(xml_id, "p1");

    // Specific attribute lookups by name.
    let when: String = conn
        .query_row("SELECT value FROM attributes WHERE name='when'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(when, "1834-08-08");
    let cert: String = conn
        .query_row("SELECT value FROM attributes WHERE name='cert'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(cert, "high");
}

#[test]
fn load_assigns_doc_order_and_subtree_end() {
    let (_tmp, path, mut db) = fresh_db();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("fixture.xml").unwrap(),
            "fixture.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, FIXTURE, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();

    // Root (TEI) has no parent.
    let (root_id, root_doc_order, root_subtree_end): (i64, i64, i64) = conn
        .query_row(
            "SELECT id, doc_order, subtree_end FROM nodes \
             WHERE parent_id IS NULL AND kind='element'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(root_doc_order, 1, "root doc_order is 1");

    // subtree_end of root must equal MAX(doc_order) over all rows for
    // this file.
    let max_doc_order: i64 = conn.query_row("SELECT MAX(doc_order) FROM nodes", [], |r| r.get(0)).unwrap();
    assert_eq!(
        root_subtree_end, max_doc_order,
        "root.subtree_end must cover the whole document"
    );

    // Every element's subtree_end >= its doc_order.
    let bad: i64 = conn
        .query_row("SELECT COUNT(*) FROM nodes WHERE subtree_end < doc_order", [], |r| r.get(0))
        .unwrap();
    assert_eq!(bad, 0, "no row may have subtree_end < doc_order");

    // First element child of root is teiHeader.
    let first_child: String = conn
        .query_row(
            "SELECT element_name FROM nodes \
             WHERE parent_id = ?1 AND kind='element' \
             ORDER BY ordinal LIMIT 1",
            [root_id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(first_child, "teiHeader");
}

#[test]
fn load_writes_text_nodes_for_significant_text() {
    let (_tmp, path, mut db) = fresh_db();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("fixture.xml").unwrap(),
            "fixture.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, FIXTURE, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();

    // The literal "8 August 1834" lives inside <date>.
    let n: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM nodes WHERE kind='text' AND text_value LIKE '%8 August 1834%'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(n, 1, "expected exactly one text node containing '8 August 1834'");

    // <item>first</item> and <item>second</item> become text rows.
    let item_texts: Vec<String> = {
        let mut stmt = conn
            .prepare(
                "SELECT text_value FROM nodes WHERE kind='text' \
                 AND parent_id IN (SELECT id FROM nodes WHERE element_name='item') \
                 ORDER BY doc_order",
            )
            .unwrap();
        let rows = stmt.query_map([], |r| r.get::<_, String>(0)).unwrap();
        rows.collect::<Result<Vec<_>, _>>().unwrap()
    };
    assert_eq!(item_texts, vec!["first".to_string(), "second".to_string()]);
}

#[test]
fn load_stamps_content_hash_and_loaded_at() {
    let (_tmp, _path, mut db) = fresh_db();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("fixture.xml").unwrap(),
            "fixture.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, FIXTURE, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();

    let files = db.list_source_files().unwrap();
    assert_eq!(files.len(), 1);
    let row = &files[0];
    assert_eq!(row.id, SourceFileId(sf.0));
    assert!(row.content_hash.as_deref().map(|h| !h.is_empty()).unwrap_or(false));
    assert!(row.loaded_at.as_deref().map(|s| !s.is_empty()).unwrap_or(false));

    // sha256 of the fixture, hex-encoded, is exactly the stored hash.
    use sha2::{Digest, Sha256};
    let expected = format!("{:x}", Sha256::digest(FIXTURE.as_bytes()));
    assert_eq!(row.content_hash.as_deref(), Some(expected.as_str()));
}

/// Directory upload: `original_path` now carries the full upload-relative
/// path (e.g. `"chapters/ch1/intro.xml"`) and `category` is persisted in
/// `source_files`. Round-trip register -> list and assert both survive
/// verbatim. Also covers the Odd and Css categories so the category
/// column is exercised across all three allowed values.
#[test]
fn register_source_file_round_trips_nested_path_and_category() {
    let (_tmp, _path, mut db) = fresh_db();

    let sf_tei = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("chapters/ch1/intro.xml").unwrap(),
            "chapters/ch1/intro.xml",
            ViewFileKind::Tei,
        )
        .unwrap();
    let sf_odd = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("schemas/main.odd").unwrap(),
            "schemas/main.odd",
            ViewFileKind::Odd,
        )
        .unwrap();
    let sf_css = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("styles/print.css").unwrap(),
            "styles/print.css",
            ViewFileKind::Css,
        )
        .unwrap();

    let files = db.list_source_files().unwrap();
    assert_eq!(files.len(), 3, "three sources registered");

    let by_id = |id: SourceFileId| {
        files
            .iter()
            .find(|r| r.id == id)
            .unwrap_or_else(|| panic!("missing row for id {id:?}"))
    };

    let tei_row = by_id(SourceFileId(sf_tei.0));
    assert_eq!(tei_row.original_path, "chapters/ch1/intro.xml");
    assert_eq!(tei_row.storage_path, "chapters/ch1/intro.xml");
    assert_eq!(tei_row.category, ViewFileKind::Tei);

    let odd_row = by_id(SourceFileId(sf_odd.0));
    assert_eq!(odd_row.original_path, "schemas/main.odd");
    assert_eq!(odd_row.category, ViewFileKind::Odd);

    let css_row = by_id(SourceFileId(sf_css.0));
    assert_eq!(css_row.original_path, "styles/print.css");
    assert_eq!(css_row.category, ViewFileKind::Css);
}

#[test]
fn reload_replaces_rows_for_same_source_file() {
    let (_tmp, path, mut db) = fresh_db();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("fixture.xml").unwrap(),
            "fixture.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();

    db.load_source_file(sf, FIXTURE, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();

    // Reload with a smaller fixture should drop the previous rows.
    let smaller = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><a/></TEI>"#;
    let stats = db
        .load_source_file(sf, smaller, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    assert_eq!(stats.elements, 2, "TEI + a only");

    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();
    let total: i64 = conn.query_row("SELECT COUNT(*) FROM nodes", [], |r| r.get(0)).unwrap();
    assert_eq!(total, 2);
}
