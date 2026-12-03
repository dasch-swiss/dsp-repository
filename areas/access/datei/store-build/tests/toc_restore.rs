//! What a restore does to a loaded TOC.
//!
//! A TOC is project-scoped, so the `DELETE FROM views` that clears
//! every per-view table does not reach it. That divergence is decided
//! here rather than inherited: a restore clears it too, because its
//! entries name views the restore is replacing and keeping it would
//! leave every entry pointing at nothing. Re-loading a TOC is part of
//! restoring a project that has one — exactly as re-loading a driving
//! file is.

use datei_store_build::ir::toc_read::read_toc;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{config_doc, toc, IrDb};
use tempfile::TempDir;

const PROJECT_ID: &str = "demo-project";

const DECLARATION: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><standOff>
  <list type="toc">
    <item><list><head>Génesis</head>
      <item corresp="bibles#GEN.1"/>
      <item corresp="bibles#GEN.2"/>
    </list></item>
  </list>
</standOff></TEI>"##;

#[test]
fn a_restore_clears_a_loaded_toc() {
    let dir = TempDir::new().expect("tempdir");
    let root = dir.path().join("proj");
    std::fs::create_dir_all(&root).expect("mkdir");
    let mut db = IrDb::open(&root.join(".tei-ir.sqlite")).expect("open");

    let report = db
        .with_lifecycle_tx(|tx| {
            toc::load(
                tx.conn(),
                "books",
                datei_store_build::ir::toc::TocRole::Panel,
                "books.xml",
                DECLARATION,
            )
        })
        .expect("load");
    assert_eq!(report.leaves, 2);

    let exported = db
        .with_lifecycle_tx(|tx| config_doc::export_config(tx.conn(), PROJECT_ID))
        .expect("export");
    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &exported))
        .expect("apply");

    let tocs = db.with_lifecycle_tx(|tx| toc::list_tocs(tx.conn())).expect("list");
    assert!(tocs.is_empty(), "a restore takes the TOC with the views its entries name");
    let rows = db.with_lifecycle_tx(|tx| read_toc(tx.conn(), report.toc_id)).expect("read");
    assert!(rows.is_empty(), "its entries go with it");
}

/// Re-loading after a restore is an ordinary operation, not a repair.
#[test]
fn a_toc_reloads_after_a_restore() {
    let dir = TempDir::new().expect("tempdir");
    let root = dir.path().join("proj");
    std::fs::create_dir_all(&root).expect("mkdir");
    let mut db = IrDb::open(&root.join(".tei-ir.sqlite")).expect("open");

    db.with_lifecycle_tx(|tx| {
        toc::load(
            tx.conn(),
            "books",
            datei_store_build::ir::toc::TocRole::Panel,
            "books.xml",
            DECLARATION,
        )
    })
    .expect("load");
    let exported = db
        .with_lifecycle_tx(|tx| config_doc::export_config(tx.conn(), PROJECT_ID))
        .expect("export");
    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &exported))
        .expect("apply");

    let report = db
        .with_lifecycle_tx(|tx| {
            toc::load(
                tx.conn(),
                "books",
                datei_store_build::ir::toc::TocRole::Panel,
                "books.xml",
                DECLARATION,
            )
        })
        .expect("reload");
    assert_eq!(report.leaves, 2, "the declaration loads as it did before");
}
