//! Unicode and entity handling at load.
//!
//! Text rows decode named entities and numeric refs but do **not**
//! apply NFC normalization. The combining-acute sequence `e` +
//! `\u{0301}` must remain two code points.
//!
//! This test only covers what is stored in `nodes.text_value` and
//! `attributes.value`.
//!
//! Uses raw `rusqlite::Connection::open` to inspect IR DB state independently
//! of `IrDb`.

use std::path::PathBuf;

use datei_store_build::ir::writes::*;
use datei_store_build::ir::IrDb;
use rusqlite::Connection;
use tempfile::NamedTempFile;

fn fresh_db() -> (NamedTempFile, PathBuf, IrDb) {
    let tmp = NamedTempFile::new().unwrap();
    let path = tmp.path().to_path_buf();
    let db = IrDb::open(&path).unwrap();
    (tmp, path, db)
}

#[test]
fn named_entities_decode_in_text() {
    // The five named entities all appear as text content.
    let xml = "<TEI xmlns=\"http://www.tei-c.org/ns/1.0\"><a>&amp; &lt; &gt; &apos; &quot;</a></TEI>";
    let (_tmp, path, mut db) = fresh_db();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("u.xml").unwrap(),
            "u.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, xml, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();
    let text: String = conn
        .query_row("SELECT text_value FROM nodes WHERE kind='text'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(text, "& < > ' \"");
}

#[test]
fn numeric_refs_decode_to_unicode() {
    // &#x017F; and &#383; both decode to LATIN SMALL LETTER LONG S (U+017F = ſ).
    let xml = "<TEI xmlns=\"http://www.tei-c.org/ns/1.0\"><a>&#x017F;-&#383;</a></TEI>";
    let (_tmp, path, mut db) = fresh_db();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("u.xml").unwrap(),
            "u.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, xml, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();
    let text: String = conn
        .query_row("SELECT text_value FROM nodes WHERE kind='text'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(text, "ſ-ſ");
}

#[test]
fn literal_unicode_is_preserved_unnormalized() {
    // Mixed Latin / Greek / punctuation. Crucially, `e\u{0301}` (combining
    // acute over `e`) must remain decomposed; we do NOT apply NFC.
    let xml = "<TEI xmlns=\"http://www.tei-c.org/ns/1.0\"><a>ſ ä ü ß à é Γ α ¬ – « e\u{0301}</a></TEI>";
    let (_tmp, path, mut db) = fresh_db();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("u.xml").unwrap(),
            "u.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, xml, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();
    let text: String = conn
        .query_row("SELECT text_value FROM nodes WHERE kind='text'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(text, "ſ ä ü ß à é Γ α ¬ – « e\u{0301}");

    // Check that the combining sequence remained two code points (no NFC).
    let chars: Vec<char> = text.chars().collect();
    assert!(
        chars.contains(&'\u{0301}'),
        "combining-acute U+0301 must be present as a separate scalar"
    );
}

#[test]
fn entities_in_attribute_values_decode() {
    let xml = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><a n="&amp; &lt; &gt;"/></TEI>"#;
    let (_tmp, path, mut db) = fresh_db();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("u.xml").unwrap(),
            "u.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, xml, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();
    let value: String = conn
        .query_row("SELECT value FROM attributes WHERE name='n'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(value, "& < >");
}

#[test]
fn g_element_with_attributes_round_trips() {
    // <g ref="…"> is a TEI Glyph element. We just need to verify that
    // an element with a single attribute is stored normally.
    let xml = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><a><g ref="#aelig">æ</g></a></TEI>"##;
    let (_tmp, path, mut db) = fresh_db();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("u.xml").unwrap(),
            "u.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, xml, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();

    let g_id: i64 = conn
        .query_row("SELECT id FROM nodes WHERE element_name='g'", [], |r| r.get(0))
        .unwrap();
    let ref_value: String = conn
        .query_row("SELECT value FROM attributes WHERE node_id=?1 AND name='ref'", [g_id], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(ref_value, "#aelig");
    let text: String = conn
        .query_row("SELECT text_value FROM nodes WHERE parent_id=?1 AND kind='text'", [g_id], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(text, "æ");
}
