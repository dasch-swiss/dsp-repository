//! `nodes.durable_id` as written by load.
//!
//! Asserts the population contract (`docs/src/datei/architecture.md`,
//! *Every element carries a durable `id`*):
//! every element node gets an id, text nodes get none, the body comes
//! from `@xml:id` where the edition supplied a usable one and from an
//! element-only ordinal otherwise, and the ordinal ignores text nodes so
//! reformatting the XML cannot renumber anything.
//!
//! Uses raw `rusqlite::Connection::open` to inspect IR DB state
//! independently of `IrDb`.

use std::path::PathBuf;

use datei_store_build::ir::durable_id::{self, IdBody};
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

/// Load `xml` as `name` and hand back a connection to the closed DB.
fn load(name: &str, xml: &str) -> (NamedTempFile, Connection) {
    let (tmp, path, mut db) = fresh_db();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new(name).unwrap(),
            name,
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, xml, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    db.close().unwrap();
    (tmp, Connection::open(&path).unwrap())
}

const NAME: &str = "letter.xml";

#[test]
fn every_element_gets_an_id_and_no_text_node_does() {
    let xml = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><p>Hello <hi>world</hi></p></body></text>
</TEI>"#;
    let (_tmp, conn) = load(NAME, xml);

    let (elements, keyed): (i64, i64) = conn
        .query_row(
            "SELECT COUNT(*), COUNT(durable_id) FROM nodes WHERE kind = 'element'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(elements, keyed, "every element node must carry a durable_id");
    assert!(elements >= 5, "fixture should have several elements");

    let text_keyed: i64 = conn
        .query_row("SELECT COUNT(durable_id) FROM nodes WHERE kind = 'text'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(text_keyed, 0, "text nodes carry no HTML id, so they must have no durable_id");
}

#[test]
fn an_xml_id_becomes_the_body_verbatim() {
    let xml = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><p xml:id="KELLER.G">x</p></body></text>
</TEI>"#;
    let (_tmp, conn) = load(NAME, xml);

    let got: String = conn
        .query_row("SELECT durable_id FROM nodes WHERE xml_id = 'KELLER.G'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(got, durable_id::build(&durable_id::file_token(NAME), IdBody::XmlId("KELLER.G")));
}

/// The ordinal counts element nodes only. If it counted text nodes (as
/// `nodes.ordinal` does), pretty-printing the XML would renumber every id
/// in the file.
#[test]
fn the_ordinal_body_ignores_text_nodes() {
    let dense = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body><p>a</p><p>b</p></body></text></TEI>"#;
    let spaced = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
    <text>
        <body>
            <p>a</p>
            <p>b</p>
        </body>
    </text>
</TEI>"#;

    let ids = |xml: &str| -> Vec<String> {
        let (_tmp, conn) = load(NAME, xml);
        let mut stmt = conn
            .prepare("SELECT durable_id FROM nodes WHERE kind = 'element' ORDER BY doc_order")
            .unwrap();
        let out = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        out
    };

    assert_eq!(
        ids(dense),
        ids(spaced),
        "whitespace-only reformatting must not change any durable_id"
    );
}

/// A self-closing element is still an element. Both `Start` and `Empty`
/// reach the same insert, so one increment covers them.
#[test]
fn a_self_closing_element_is_numbered_too() {
    let xml = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><p>a<lb/>b</p></body></text>
</TEI>"#;
    let (_tmp, conn) = load(NAME, xml);

    let lb: Option<String> = conn
        .query_row("SELECT durable_id FROM nodes WHERE element_name = 'lb'", [], |r| r.get(0))
        .unwrap();
    assert!(lb.is_some(), "an Empty element must get a durable_id");

    // Ordinals are dense across the file — no gap where the `lb` sits.
    let mut stmt = conn
        .prepare("SELECT durable_id FROM nodes WHERE kind='element' ORDER BY doc_order")
        .unwrap();
    let ids: Vec<String> = stmt.query_map([], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap();
    let token = durable_id::file_token(NAME);
    let expected: Vec<String> = (1..=ids.len() as u64)
        .map(|n| durable_id::build(&token, IdBody::Ordinal(n)))
        .collect();
    assert_eq!(ids, expected, "ordinals must be dense and in document order");
}

/// A duplicated `@xml:id` is not a usable anchor — `__dup{n}` is
/// assigned by document-order occurrence, so inserting an earlier
/// duplicate would renumber the later ones. The collided element falls
/// back to an ordinal body; the first occurrence keeps its `@xml:id`.
#[test]
fn a_collided_xml_id_falls_back_to_an_ordinal_body() {
    let xml = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><lb xml:id="x"/><lb xml:id="x"/></body></text>
</TEI>"#;
    let (_tmp, conn) = load(NAME, xml);
    let token = durable_id::file_token(NAME);

    let rows: Vec<(String, u32, String)> = {
        let mut stmt = conn
            .prepare(
                "SELECT xml_id, xml_id_collision, durable_id FROM nodes \
                 WHERE element_name = 'lb' ORDER BY doc_order",
            )
            .unwrap();
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    assert_eq!(rows.len(), 2);

    // First occurrence: clean id, so the edition's name is the body.
    assert_eq!(rows[0].1, 0);
    assert_eq!(
        rows[0].2,
        durable_id::build(&token, IdBody::XmlId("x")),
        "the uncollided first occurrence keeps its @xml:id"
    );

    // Second: collided, so an ordinal body — and NOT the __dup2 string.
    assert_eq!(rows[1].1, 2);
    assert!(
        !rows[1].2.contains("__dup"),
        "a collided id must not carry the unstable __dup suffix: {}",
        rows[1].2
    );
    assert!(rows[1].2.starts_with(&format!("{token}~")), "still file-scoped: {}", rows[1].2);
}

/// The two body spaces are disjoint because NCName forbids a leading
/// digit. An `@xml:id` of `e1` is just an `@xml:id`; it cannot be
/// mistaken for, or collide with, an ordinal. Real corpus data: `e1` and
/// `e2` are `<witness>` ids, and one sits at element-ordinal 34.
#[test]
fn an_xml_id_that_looks_like_an_ordinal_does_not_collide() {
    let xml = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><p>a</p><p>b</p><witness xml:id="e1">w</witness></body></text>
</TEI>"#;
    let (_tmp, conn) = load(NAME, xml);

    // No UNIQUE-index violation means the load above already succeeded.
    let distinct: i64 = conn
        .query_row("SELECT COUNT(DISTINCT durable_id) FROM nodes WHERE kind = 'element'", [], |r| {
            r.get(0)
        })
        .unwrap();
    let total: i64 = conn
        .query_row("SELECT COUNT(*) FROM nodes WHERE kind = 'element'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(distinct, total, "every durable_id in a file must be distinct");

    let witness: String = conn
        .query_row("SELECT durable_id FROM nodes WHERE element_name = 'witness'", [], |r| r.get(0))
        .unwrap();
    assert!(witness.ends_with("~e1"), "the @xml:id body is used verbatim: {witness}");
}

/// Two files sharing an `@xml:id` get different ids, because the file
/// token differs. The corpus does this 801 times — `KELLER.G` is a
/// `<person>` in 4,206 files.
#[test]
fn the_same_xml_id_in_two_files_yields_different_ids() {
    let xml = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><person xml:id="KELLER.G">x</person></body></text>
</TEI>"#;
    let (_tmp, path, mut db) = fresh_db();
    for name in ["a.xml", "b.xml"] {
        let sf = db
            .register_source_file(
                &datei_store_build::files::LogicalPath::new(name).unwrap(),
                name,
                datei_store_build::ir::view_files::ViewFileKind::Tei,
            )
            .unwrap();
        db.load_source_file(sf, xml, &datei_store_build::odd::conflict::ConflictMap::default())
            .unwrap();
    }
    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();

    let ids: Vec<String> = {
        let mut stmt = conn
            .prepare("SELECT durable_id FROM nodes WHERE xml_id = 'KELLER.G' ORDER BY durable_id")
            .unwrap();
        stmt.query_map([], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap()
    };
    assert_eq!(ids.len(), 2, "one per file");
    assert_ne!(ids[0], ids[1], "a shared @xml:id must not resolve to one id across files");
    assert!(ids.iter().all(|i| i.ends_with("~KELLER.G")));
}

/// Reload reports the ids it dropped, from the old rows read
/// inside the same transaction that replaces them — no snapshot involved.
#[test]
fn reload_reports_lost_ids_and_stays_quiet_when_nothing_moved() {
    let before = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><p xml:id="keep">a</p><p xml:id="gone">b</p></body></text>
</TEI>"#;
    // Same document minus one element: the `gone` id stops resolving.
    let after = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><p xml:id="keep">a</p></body></text>
</TEI>"#;

    let (_tmp, _path, mut db) = fresh_db();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new(NAME).unwrap(),
            NAME,
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    let cm = datei_store_build::odd::conflict::ConflictMap::default();

    // First load: nothing existed before, so nothing can be lost.
    let first = db.load_source_file(sf, before, &cm).unwrap();
    assert_eq!(
        first.durable_ids_lost, 0,
        "a first load has no prior ids, so it must report no loss"
    );

    // Reloading the identical bytes must lose nothing.
    let same = db.load_source_file(sf, before, &cm).unwrap();
    assert_eq!(same.durable_ids_lost, 0, "byte-identical reload must be lossless");

    // Dropping an element loses exactly its id.
    let shrunk = db.load_source_file(sf, after, &cm).unwrap();
    assert_eq!(shrunk.durable_ids_lost, 1, "the removed element's id must be reported lost");
    db.close().unwrap();
}

/// Editing text does not move any id — the whole point of the ordinal
/// being element-only.
#[test]
fn a_text_edit_loses_nothing() {
    let v1 = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><p>original wording</p></body></text>
</TEI>"#;
    let v2 = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><p>revised wording entirely</p></body></text>
</TEI>"#;

    let (_tmp, _path, mut db) = fresh_db();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new(NAME).unwrap(),
            NAME,
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    let cm = datei_store_build::odd::conflict::ConflictMap::default();
    db.load_source_file(sf, v1, &cm).unwrap();
    let stats = db.load_source_file(sf, v2, &cm).unwrap();
    assert_eq!(stats.durable_ids_lost, 0, "a changed text run must not disturb any durable id");
    db.close().unwrap();
}

/// A non-ASCII `@xml:id` survives into the id and through a URL round-trip.
///
/// NCName permits Unicode letters, and the corpus has 147 such ids
/// (`H1.textlayer.α`). The `?at=` param is percent-decoded by the web
/// framework's query extractor, so this pins the property rather than the
/// mechanism: whatever decodes, the id that comes out must equal the id
/// that went in.
#[test]
fn a_non_ascii_xml_id_round_trips_through_percent_encoding() {
    let xml = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><p xml:id="H1.textlayer.α">greek</p></body></text>
</TEI>"#;
    let (_tmp, conn) = load(NAME, xml);

    let stored: String = conn
        .query_row("SELECT durable_id FROM nodes WHERE xml_id = 'H1.textlayer.α'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(
        stored,
        durable_id::build(&durable_id::file_token(NAME), IdBody::XmlId("H1.textlayer.α")),
        "the Greek letter must survive into the stored id verbatim"
    );

    let encoded = urlencoding::encode(&stored).into_owned();
    assert!(
        encoded.contains("%CE%B1"),
        "the Greek letter must percent-encode for a URL: {encoded}"
    );
    assert_eq!(
        urlencoding::decode(&encoded).expect("valid encoding"),
        stored,
        "decoding must recover the id byte-for-byte"
    );
}
