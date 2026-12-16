//! What an apply tells the operator about the loaded artefacts it drops.
//!
//! The configuration document names driving files and TOCs by path (image
//! maps too; `image_map_load.rs` covers their drop);
//! `apply_config` — the one step every configuration apply runs — takes
//! the loaded ones with the views it wipes. It returns each one as its registry row
//! recorded it, read just before the wipe, so the CLI can name what to load
//! again; `pipeline::load_driving_file` is the load the CLI then runs.

use datei_store_build::ir::config_doc::{self, DroppedArtefact};
use datei_store_build::ir::edited_css_seed::FILE_DRIVEN_LAYOUT_GROUP;
use datei_store_build::ir::view_config::{self, DisplayUnitKind, ViewConfigKey};
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{toc, view_edited_styles, IrDb, IrError, ViewId};
use tempfile::TempDir;

const PROJECT_ID: &str = "demo-project";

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
    <linkGrp type="alignment" xml:id="w1" domains="#wA #wB">
      <link xml:id="w1.1" target="a.xml#p1 b.xml#p1"/>
    </linkGrp>
  </standOff>
</TEI>"##;

const TOC: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><standOff>
  <list type="toc"><item corresp="driven#w1"/></list>
</standOff></TEI>"##;

fn open() -> (TempDir, IrDb) {
    let dir = TempDir::new().expect("tempdir");
    let root = dir.path().join("proj");
    std::fs::create_dir_all(&root).expect("mkdir");
    let db = IrDb::open(&root.join(".tei-ir.sqlite")).expect("open");
    (dir, db)
}

fn view_of_kind(db: &mut IrDb, name: &str, kind: DisplayUnitKind) -> ViewId {
    let view = db.ensure_view(name).expect("view");
    db.with_lifecycle_tx(|tx| {
        view_config::set::<String>(tx, view, &ViewConfigKey::ViewDisplayUnitKind, &kind.as_sql().to_string())
    })
    .expect("kind");
    view
}

fn apply_exported(db: &mut IrDb) -> Vec<DroppedArtefact> {
    let exported = db
        .with_lifecycle_tx(|tx| config_doc::export_config(tx.conn(), PROJECT_ID))
        .expect("export");
    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &exported))
        .expect("apply")
        .dropped
}

/// Each dropped artefact is named as it was loaded — path and hash — so
/// the operator can tell which file to load back.
#[test]
fn an_apply_returns_every_loaded_artefact_it_drops() {
    let (_dir, mut db) = open();
    let view = view_of_kind(&mut db, "driven", DisplayUnitKind::FileDriven);
    db.with_lifecycle_tx(|tx| datei_store_build::pipeline::load_driving_file(tx, view, "d.xml", DRIVING))
        .expect("load driving file");
    db.with_lifecycle_tx(|tx| {
        toc::load(tx.conn(), "books", datei_store_build::ir::toc::TocRole::Panel, "books.xml", TOC)
    })
    .expect("load toc");

    // The slug `load-driving-file --view` takes, not the label.
    let (slug, driving_hash, toc_hash): (String, String, String) = db
        .with_lifecycle_tx(|tx| {
            Ok::<_, IrError>(tx.conn().query_row(
                "SELECT (SELECT name FROM views WHERE id = ?1), \
                        (SELECT content_hash FROM driving_file_registry), \
                        (SELECT content_hash FROM toc)",
                [view.0],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?)
        })
        .expect("slug and hashes");

    let dropped = apply_exported(&mut db);
    assert_eq!(
        dropped,
        vec![
            DroppedArtefact::DrivingFile {
                view: slug,
                original_path: "d.xml".into(),
                content_hash: driving_hash,
            },
            DroppedArtefact::Toc {
                name: "books".into(),
                landing: false,
                original_path: "books.xml".into(),
                content_hash: toc_hash,
            },
        ]
    );

    let windows: i64 = db
        .with_lifecycle_tx(|tx| {
            Ok::<_, IrError>(tx.conn().query_row("SELECT COUNT(*) FROM driven_window", [], |r| r.get(0))?)
        })
        .expect("count");
    assert_eq!(windows, 0, "and they are gone, as reported");
}

#[test]
fn an_apply_over_a_project_without_artefacts_reports_nothing() {
    let (_dir, mut db) = open();
    view_of_kind(&mut db, "driven", DisplayUnitKind::FileDriven);
    assert!(apply_exported(&mut db).is_empty());
}

/// The CLI and the Configurator's (dsp-incubator) upload share one load: it seeds the
/// layout a file-driven view needs, so a CLI re-load paints like an upload.
#[test]
fn loading_a_driving_file_seeds_the_view_s_layout() {
    let (_dir, mut db) = open();
    let view = view_of_kind(&mut db, "driven", DisplayUnitKind::FileDriven);
    let report = db
        .with_lifecycle_tx(|tx| datei_store_build::pipeline::load_driving_file(tx, view, "d.xml", DRIVING))
        .expect("load");
    assert_eq!((report.windows, report.rows), (1, 1));

    let layout = db
        .with_lifecycle_tx(|tx| view_edited_styles::list_for_element(tx.conn(), view, FILE_DRIVEN_LAYOUT_GROUP))
        .expect("layout rows");
    assert!(!layout.is_empty(), "the layout rows are seeded");
}

#[test]
fn a_driving_file_is_refused_by_a_view_whose_files_declare_its_units() {
    let (_dir, mut db) = open();
    let view = view_of_kind(&mut db, "plain", DisplayUnitKind::FileBased);
    let err = db
        .with_lifecycle_tx(|tx| datei_store_build::pipeline::load_driving_file(tx, view, "d.xml", DRIVING))
        .expect_err("a file_based view takes no driving file");
    assert!(matches!(err, IrError::InvalidConfig(_)), "{err:?}");
}

/// A landing TOC is named as one, so the operator loads it back with
/// `--landing` rather than as a panel.
#[test]
fn a_dropped_landing_toc_is_named_as_the_landing_toc() {
    let (_dir, mut db) = open();
    db.with_lifecycle_tx(|tx| {
        toc::load(tx.conn(), "inhalt", toc::TocRole::Landing, "i.xml", TOC)?;
        toc::load(tx.conn(), "panel", toc::TocRole::Panel, "p.xml", TOC)
    })
    .expect("load tocs");
    let landing: Vec<(String, bool)> = apply_exported(&mut db)
        .into_iter()
        .filter_map(|d| match d {
            DroppedArtefact::Toc { name, landing, .. } => Some((name, landing)),
            _ => None,
        })
        .collect();
    assert_eq!(landing, vec![("inhalt".to_string(), true), ("panel".to_string(), false)]);
}
