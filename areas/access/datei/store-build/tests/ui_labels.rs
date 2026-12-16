//! The words of the presenter's controls as configuration: they round-trip
//! through the configuration document, and the check refuses a blank label
//! and a placeholder the label does not take.

use datei_store_build::ir::config_doc::{self, ConfigDoc};
use datei_store_build::ir::ui_labels::{self, UiLabels};
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{IrDb, IrError};
use tempfile::TempDir;

fn doc() -> (TempDir, IrDb, ConfigDoc) {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    db.ensure_view("Briefe").expect("view");
    let doc = db
        .with_lifecycle_tx(|tx| config_doc::export_config(tx.conn(), "demo"))
        .expect("export");
    (dir, db, doc)
}

#[test]
fn the_labels_round_trip_through_the_document() {
    let (_dir, mut db, mut doc) = doc();
    assert_eq!(doc.project.ui_labels, None);
    let labels = UiLabels {
        search: Some("Suche".into()),
        page_of: Some("Seite {number} von {count}".into()),
        ..UiLabels::default()
    };
    doc.project.ui_labels = Some(labels.clone());
    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, "demo", &doc))
        .expect("apply");
    let stored = db.with_lifecycle_tx(|tx| ui_labels::read(tx.conn())).expect("read");
    assert_eq!(stored, labels);
    let exported = db
        .with_lifecycle_tx(|tx| config_doc::export_config(tx.conn(), "demo"))
        .expect("export");
    assert_eq!(exported.project.ui_labels.as_ref(), Some(&labels));
    let toml = toml::to_string(&exported).expect("toml");
    assert!(toml.contains("[project.ui_labels]"), "{toml}");
    let back = ConfigDoc::parse(&toml).expect("parse");
    assert_eq!(back.project.ui_labels, Some(labels));

    let mut emptied = exported;
    emptied.project.ui_labels = None;
    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, "demo", &emptied))
        .expect("apply");
    let stored = db.with_lifecycle_tx(|tx| ui_labels::read(tx.conn())).expect("read");
    assert_eq!(stored, UiLabels::default());
}

#[test]
fn an_unknown_key_is_refused_by_name() {
    let (_dir, _db, doc) = doc();
    let toml = toml::to_string(&doc).expect("toml") + "\n[project.ui_labels]\nprevious = \"Zurück\"\n";
    let message = ConfigDoc::parse(&toml).expect_err("unknown key").to_string();
    assert!(message.contains("previous"), "{message}");
}

#[test]
fn a_foreign_placeholder_is_refused() {
    let (_dir, _db, mut doc) = doc();
    doc.project.ui_labels = Some(UiLabels { page_of: Some("Seite {page}".into()), ..UiLabels::default() });
    match config_doc::validate_definitions(&doc) {
        Err(IrError::InvalidConfig(m)) => assert!(m.contains("ui_labels: page_of: {page} is no placeholder"), "{m}"),
        other => panic!("expected InvalidConfig, got {other:?}"),
    }
}
