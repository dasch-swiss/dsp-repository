//! Duplicate `xml:id` handling at the row level.
//!
//! Assert that duplicate `xml:id` values are stored as suffixed
//! `__dup{N}` strings with the original-keyed `xml_id_collision`
//! occurrence number. Source XML is **never** modified —
//! `content_hash` must equal `sha256` of the on-disk bytes.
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
fn synthetic_three_occurrences_get_suffixed_correctly() {
    // First wins (xml_id_collision = 0); second / third get __dup2 / __dup3
    // and xml_id_collision = 2 / 3.
    let xml = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body>
<lb xml:id="x"/>
<lb xml:id="x"/>
<lb xml:id="x"/>
</body></text>
</TEI>"#;
    let (_tmp, path, mut db) = fresh_db();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("synth.xml").unwrap(),
            "synth.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    let stats = db
        .load_source_file(sf, xml, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    assert_eq!(stats.xml_id_collisions, 2, "two collisions for three duplicates");
    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();

    // Three lb rows, in document order, with the documented suffixes.
    let rows: Vec<(Option<String>, u32)> = {
        let mut stmt = conn
            .prepare(
                "SELECT xml_id, xml_id_collision FROM nodes \
                 WHERE element_name='lb' ORDER BY doc_order",
            )
            .unwrap();
        let r = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        r.collect::<Result<Vec<_>, _>>().unwrap()
    };
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0], (Some("x".to_string()), 0));
    assert_eq!(rows[1], (Some("x__dup2".to_string()), 2));
    assert_eq!(rows[2], (Some("x__dup3".to_string()), 3));
}

#[test]
fn reload_resets_collision_counter() {
    // Reloading the same file re-runs the duplicate detection from
    // scratch. The `xml_id_seen` map is a per-call HashMap, so the
    // suffix sequence on reload must look identical.
    let xml = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><lb xml:id="x"/><lb xml:id="x"/></body></text>
</TEI>"#;
    let (_tmp, path, mut db) = fresh_db();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("synth.xml").unwrap(),
            "synth.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();

    db.load_source_file(sf, xml, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    db.load_source_file(sf, xml, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap(); // reload

    db.close().unwrap();
    let conn = Connection::open(&path).unwrap();
    let rows: Vec<(Option<String>, u32)> = {
        let mut stmt = conn
            .prepare(
                "SELECT xml_id, xml_id_collision FROM nodes \
                 WHERE element_name='lb' ORDER BY doc_order",
            )
            .unwrap();
        let r = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        r.collect::<Result<Vec<_>, _>>().unwrap()
    };
    // Only the most recent load's rows survive — the previous batch
    // was deleted in the pre-flight step.
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0], (Some("x".to_string()), 0));
    assert_eq!(rows[1], (Some("x__dup2".to_string()), 2));
}
