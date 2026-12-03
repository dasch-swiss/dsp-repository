//! The project's whitespace configuration: its JSON shape in
//! `project_meta.whitespace_config_json` and how `IrDb` stores and reads it.

use std::path::PathBuf;

use datei_store_build::ir::writes::*;
use datei_store_build::ir::{ContentModel, IrDb, WhitespaceConfig};
use rusqlite::Connection;
use tempfile::NamedTempFile;

fn fresh_db() -> (NamedTempFile, PathBuf, IrDb) {
    let tmp = NamedTempFile::new().unwrap();
    let path = tmp.path().to_path_buf();
    let db = IrDb::open(&path).unwrap();
    (tmp, path, db)
}

fn stored_json(path: &PathBuf) -> String {
    Connection::open(path)
        .unwrap()
        .query_row("SELECT value FROM project_meta WHERE key='whitespace_config_json'", [], |r| {
            r.get(0)
        })
        .unwrap()
}

fn not_honouring_with_bibl_element_only() -> WhitespaceConfig {
    WhitespaceConfig {
        honour_xml_space: false,
        content_model: [("bibl".to_string(), ContentModel::ElementOnly)].into(),
        ..WhitespaceConfig::default()
    }
}

#[test]
fn the_default_honours_xml_space_and_overrides_nothing() {
    let cfg = WhitespaceConfig::default();
    assert!(cfg.honour_xml_space);
    assert!(cfg.content_model.is_empty());
    assert_eq!(serde_json::to_string(&cfg).unwrap(), r#"{"honour_xml_space":true}"#);
}

#[test]
fn a_content_model_override_serializes_by_element_name() {
    assert_eq!(
        serde_json::to_string(&not_honouring_with_bibl_element_only()).unwrap(),
        r#"{"honour_xml_space":false,"content_model":{"bibl":"element-only"}}"#
    );
}

#[test]
fn a_configuration_without_the_switch_honours_xml_space() {
    let cfg: WhitespaceConfig = serde_json::from_str("{}").unwrap();
    assert_eq!(cfg, WhitespaceConfig::default());
}

#[test]
fn an_unknown_key_is_refused() {
    assert!(serde_json::from_str::<WhitespaceConfig>(r#"{"mode":"strict"}"#).is_err());
}

#[test]
fn a_fresh_database_holds_the_default() {
    let (_tmp, path, db) = fresh_db();
    db.close().unwrap();
    assert_eq!(stored_json(&path), r#"{"honour_xml_space":true}"#);
}

#[test]
fn an_absent_row_reads_as_the_default() {
    let (_tmp, path, db) = fresh_db();
    db.close().unwrap();
    Connection::open(&path)
        .unwrap()
        .execute("DELETE FROM project_meta WHERE key='whitespace_config_json'", [])
        .unwrap();
    let db = IrDb::open(&path).unwrap();
    assert_eq!(db.get_whitespace_config().unwrap(), WhitespaceConfig::default());
}

#[test]
fn set_then_get_round_trips_and_survives_reopening() {
    let (_tmp, path, mut db) = fresh_db();
    let cfg = not_honouring_with_bibl_element_only();
    db.set_whitespace_config(&cfg).unwrap();
    assert_eq!(db.get_whitespace_config().unwrap(), cfg);
    db.close().unwrap();
    let db = IrDb::open(&path).unwrap();
    assert_eq!(db.get_whitespace_config().unwrap(), cfg);
}

#[test]
fn setting_it_again_replaces_the_row() {
    let (_tmp, path, mut db) = fresh_db();
    db.set_whitespace_config(&not_honouring_with_bibl_element_only()).unwrap();
    db.set_whitespace_config(&WhitespaceConfig::default()).unwrap();
    db.close().unwrap();
    let rows: i64 = Connection::open(&path)
        .unwrap()
        .query_row(
            "SELECT COUNT(*) FROM project_meta WHERE key='whitespace_config_json'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(rows, 1);
    assert_eq!(stored_json(&path), r#"{"honour_xml_space":true}"#);
}

#[test]
fn the_loaded_data_is_out_of_date_while_the_saved_configuration_differs() {
    let (_tmp, _path, mut db) = fresh_db();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("a.xml").unwrap(),
            "a.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    let load = |db: &mut IrDb| {
        db.load_source_file(
            sf,
            r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body><p>a</p></body></text></TEI>"#,
            &datei_store_build::odd::conflict::ConflictMap::default(),
        )
        .unwrap();
    };
    load(&mut db);
    assert!(!db.whitespace_out_of_date().unwrap());
    db.set_whitespace_config(&not_honouring_with_bibl_element_only()).unwrap();
    assert!(db.whitespace_out_of_date().unwrap());
    load(&mut db);
    assert!(!db.whitespace_out_of_date().unwrap());
}

#[test]
fn one_file_loaded_under_an_older_configuration_makes_the_loaded_data_out_of_date() {
    let (_tmp, _path, mut db) = fresh_db();
    let tei = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body><p>a</p></body></text></TEI>"#;
    let mut files = Vec::new();
    for name in ["a.xml", "b.xml", "unloaded.xml"] {
        files.push(
            db.register_source_file(
                &datei_store_build::files::LogicalPath::new(name).unwrap(),
                name,
                datei_store_build::ir::view_files::ViewFileKind::Tei,
            )
            .unwrap(),
        );
    }
    let conflicts = datei_store_build::odd::conflict::ConflictMap::default();
    db.load_source_file(files[0], tei, &conflicts).unwrap();
    db.set_whitespace_config(&not_honouring_with_bibl_element_only()).unwrap();
    db.load_source_file(files[1], tei, &conflicts).unwrap();
    assert!(db.whitespace_out_of_date().unwrap());
    db.load_source_file(files[0], tei, &conflicts).unwrap();
    assert!(!db.whitespace_out_of_date().unwrap());
}
