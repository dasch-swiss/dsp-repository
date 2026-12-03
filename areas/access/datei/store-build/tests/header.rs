//! The edition header's list as configuration: it round-trips through the
//! configuration document, and the check refuses each entry the header
//! cannot show, naming it by position and target.

use datei_store_build::ir::config_doc::{self, ConfigDoc, ConfigEntryDoc};
use datei_store_build::ir::header::{self, HeaderEntry};
use datei_store_build::ir::indexes::{Index, LabelPart, LabelSpec};
use datei_store_build::ir::registers::Register;
use datei_store_build::ir::search_result_sets::EntityCondition;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{IrDb, IrError};
use tempfile::TempDir;

fn entry(view: Option<&str>, index: Option<&str>, search: bool) -> HeaderEntry {
    HeaderEntry {
        view: view.map(Into::into),
        index: index.map(Into::into),
        search,
        label: None,
    }
}

fn view(name: &str) -> HeaderEntry {
    entry(Some(name), None, false)
}

fn index_entry(slug: &str) -> HeaderEntry {
    entry(None, Some(slug), false)
}

fn search() -> HeaderEntry {
    entry(None, None, true)
}

fn personen() -> Index {
    Index {
        id: "personen".into(),
        name: "Personen".into(),
        slug: "personen".into(),
        register: "persons.xml".into(),
        entity: EntityCondition {
            element: "person".into(),
            attr: None,
            ancestor: None,
            ancestor_attr: None,
            label: None,
        },
        label: LabelSpec {
            parts: vec![LabelPart::Child("persName".into())],
            separator: String::new(),
        },
        collation: "de".into(),
        page_size: 25,
        initials: false,
    }
}

/// A project with two views, `briefe` published and `entwurf` not, the
/// register and index `personen`, exported as a document.
fn doc() -> (TempDir, IrDb, ConfigDoc) {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    db.ensure_view("Briefe").expect("view");
    db.ensure_view("Entwurf").expect("view");
    let mut doc = db
        .with_lifecycle_tx(|tx| config_doc::export_config(tx.conn(), "demo"))
        .expect("export");
    let briefe = doc.views.iter_mut().find(|v| v.label == "Briefe").expect("briefe");
    briefe
        .config
        .push(ConfigEntryDoc { key: "view.published".into(), value: "true".into() });
    doc.project.registers = vec![Register {
        file: "persons.xml".into(),
        view: briefe.name.clone(),
        copies: Vec::new(),
    }];
    doc.project.indexes = vec![personen()];
    (dir, db, doc)
}

fn slug(doc: &ConfigDoc, label: &str) -> String {
    doc.views.iter().find(|v| v.label == label).expect("view").name.clone()
}

fn refusal(doc: &ConfigDoc) -> String {
    match config_doc::validate_definitions(doc) {
        Err(IrError::InvalidConfig(m)) => m,
        other => panic!("expected InvalidConfig, got {other:?}"),
    }
}

#[test]
fn the_header_list_round_trips_through_the_document() {
    let (_dir, mut db, mut doc) = doc();
    let briefe = slug(&doc, "Briefe");
    doc.project.header = vec![
        search(),
        HeaderEntry { label: Some("Letters".into()), ..view(&briefe) },
        index_entry("personen"),
    ];
    let expected = doc.project.header.clone();
    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, "demo", &doc))
        .expect("apply");
    let stored = db.with_lifecycle_tx(|tx| header::read(tx.conn())).expect("read");
    assert_eq!(stored, expected);
    let exported = db
        .with_lifecycle_tx(|tx| config_doc::export_config(tx.conn(), "demo"))
        .expect("export");
    assert_eq!(exported.project.header, expected);
    let toml = toml::to_string(&exported).expect("toml");
    let back: ConfigDoc = toml::from_str(&toml).expect("parse");
    assert_eq!(back.project.header, expected);

    let mut emptied = exported;
    emptied.project.header = Vec::new();
    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, "demo", &emptied))
        .expect("apply");
    let stored = db.with_lifecycle_tx(|tx| header::read(tx.conn())).expect("read");
    assert_eq!(stored, []);
}

#[test]
fn an_unknown_view_is_refused() {
    let (_dir, _db, mut doc) = doc();
    doc.project.header = vec![search(), view("gone")];
    let m = refusal(&doc);
    assert!(m.contains("header entry 2: view \"gone\""), "{m}");
}

#[test]
fn an_unpublished_view_is_refused() {
    let (_dir, _db, mut doc) = doc();
    doc.project.header = vec![view(&slug(&doc, "Entwurf"))];
    let m = refusal(&doc);
    assert!(m.contains("header entry 1: view") && m.contains("not published"), "{m}");
}

#[test]
fn an_unknown_index_is_refused() {
    let (_dir, _db, mut doc) = doc();
    doc.project.header = vec![index_entry("orte")];
    let m = refusal(&doc);
    assert!(m.contains("header entry 1: index \"orte\""), "{m}");
}

#[test]
fn an_entry_with_no_target_or_two_targets_is_refused() {
    let (_dir, _db, mut doc) = doc();
    let briefe = slug(&doc, "Briefe");
    for bad in [entry(None, None, false), entry(Some(&briefe), None, true)] {
        doc.project.header = vec![bad];
        let m = refusal(&doc);
        assert!(m.contains("header entry 1: names no target or more than one"), "{m}");
    }
}

#[test]
fn a_blank_label_is_refused() {
    let (_dir, _db, mut doc) = doc();
    doc.project.header = vec![HeaderEntry { label: Some("  ".into()), ..search() }];
    let m = refusal(&doc);
    assert!(m.contains("header entry 1: search: the label is blank"), "{m}");
}

#[test]
fn a_repeated_target_is_refused() {
    let (_dir, _db, mut doc) = doc();
    doc.project.header = vec![index_entry("personen"), search(), index_entry("personen")];
    let m = refusal(&doc);
    assert!(m.contains("header entry 3: index \"personen\""), "{m}");
}
