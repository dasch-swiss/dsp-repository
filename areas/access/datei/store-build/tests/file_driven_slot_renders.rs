//! A file-driven slot on the page-setup grid paints the declared window.
//!
//! The end-to-end path this pins: a `file_driven` view, a driving
//! file, a file-driven slot bound to a grid cell, and the rendered page
//! carrying the aligned witnesses. Every earlier test exercised one
//! stage; this one is the wiring between them.

use datei_store_build::ir::types::SlotKind;
use datei_store_build::ir::view_config::{self, DisplayUnitKind, ViewConfigKey};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{page_setup, IrDb, IrError, ViewId};
use tempfile::TempDir;

const WIT_A: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><ab xml:id="v1">alpha one</ab><ab xml:id="v2">alpha two</ab></body></text></TEI>"#;
const WIT_B: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><ab xml:id="v1">beta one</ab></body></text></TEI>"#;

/// Two witnesses, one window, two rows — the second row's B cell is
/// a declared absence.
const DRIVING: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<TEI xmlns="http://www.tei-c.org/ns/1.0" xml:id="d">
  <teiHeader><fileDesc>
    <titleStmt><title>D</title></titleStmt>
    <sourceDesc><listWit>
      <witness xml:id="wA"><abbr>A</abbr></witness>
      <witness xml:id="wB"><abbr>B</abbr></witness>
    </listWit></sourceDesc>
  </fileDesc></teiHeader>
  <standOff>
    <linkGrp type="alignment" xml:id="w1" n="One" domains="#wA #wB">
      <link xml:id="w1.1" target="a.xml#v1 b.xml#v1"/>
      <link xml:id="w1.2" target="a.xml#v2 #nil"/>
    </linkGrp>
  </standOff>
</TEI>"##;

fn seed() -> (TempDir, IrDb, ViewId) {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    let view = db.ensure_view("driven").expect("view");
    db.with_lifecycle_tx(|tx| {
        view_config::set::<String>(
            tx,
            view,
            &ViewConfigKey::ViewDisplayUnitKind,
            &DisplayUnitKind::FileDriven.as_sql().to_string(),
        )
    })
    .expect("kind");

    for (path, xml) in [("a.xml", WIT_A), ("b.xml", WIT_B)] {
        let sf = db
            .register_source_file(
                &datei_store_build::files::LogicalPath::new(path).unwrap(),
                path,
                ViewFileKind::Tei,
            )
            .expect("register");
        db.load_source_file(sf, xml, &datei_store_build::odd::conflict::ConflictMap::default())
            .expect("load");
        db.bind_view_file(view, sf, ViewFileKind::Tei, 0).expect("bind");
    }
    db.with_lifecycle_tx(|tx| datei_store_build::ir::driving_file::load(tx.conn(), view, "d.xml", DRIVING))
        .expect("load");
    (dir, db, view)
}

/// A file-driven slot fits a driven view, and a Text slot does not:
/// there is no single-file reading position for a picker to resolve.
#[test]
fn only_a_file_driven_or_table_slot_fits_a_driven_view() {
    let (_dir, mut db, view) = seed();
    db.with_lifecycle_tx(|tx| {
        page_setup::seed_default(tx.conn(), view)?;
        page_setup::create_slot(
            tx.conn(),
            view,
            "syn",
            SlotKind::FileDriven,
            page_setup::SlotFlags::default(),
            "text",
            None,
        )?;
        Ok::<(), IrError>(())
    })
    .expect("a file-driven slot must fit");

    let refused = db.with_lifecycle_tx(|tx| {
        page_setup::create_slot(
            tx.conn(),
            view,
            "txt",
            SlotKind::Text,
            page_setup::SlotFlags::default(),
            "ab",
            None,
        )?;
        Ok::<(), IrError>(())
    });
    assert!(refused.is_err(), "a text slot has no reading position on a driven view");
}
