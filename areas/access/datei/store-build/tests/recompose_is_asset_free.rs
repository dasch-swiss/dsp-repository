//! Ordinary CSS recompose is a pure function of the IR: once a view is
//! loaded and configured, `recompose_view_css` takes no `ProjectFiles`, and
//! the served `processed` stylesheet it writes is unchanged (REQ-5.1 /
//! 5.3).
//!
//! The extract reads the ODD and the Project CSS through `ProjectFiles`
//! only at seed time (view-create); after that, recompose composes the
//! served layers from the IR alone.
//!
//! Uses a bare `rusqlite::Connection` for independent read-back.

use std::path::Path;

use datei_core_testing::ProjectBuilder;
use datei_store_build::files::{FileRole, LogicalPath, ProjectFiles};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{IrDb, ViewId};
use rusqlite::Connection;
use tempfile::TempDir;

const TEI: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><div><hi rend="bold">x</hi></div></body></text>
</TEI>"##;

/// Read the fixture ODD shipped for ODD→CSS tests.
fn odd_fixture() -> String {
    std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../core/tests/fixtures/hi_unconditional_fallback.odd"
    ))
    .expect("read ODD fixture")
}

/// The ODD fixture at `model.odd`, served through `ProjectFiles`.
fn odd_files() -> ProjectBuilder {
    let mut files = ProjectBuilder::new();
    files
        .insert(
            LogicalPath::new("model.odd").unwrap(),
            FileRole::Odd,
            odd_fixture().into_bytes(),
        )
        .unwrap();
    files
}

/// [`odd_files`] plus a Project CSS at `custom.css`.
fn odd_and_css_files() -> ProjectBuilder {
    let mut files = odd_files();
    files
        .insert(
            LogicalPath::new("custom.css").unwrap(),
            FileRole::Css,
            b".tei-hi { font-variant: small-caps; }\n".to_vec(),
        )
        .unwrap();
    files
}

/// Read the served (`processed`) CSS bytes for a view, via a bare
/// connection independent of the pipeline.
fn served_css(db_path: &Path, slug: &str) -> Vec<u8> {
    let conn = Connection::open(db_path).unwrap();
    let name = format!("views/{slug}/css/processed");
    let bytes: Vec<u8> = conn
        .query_row("SELECT bytes FROM output_assets WHERE name = ?1", [&name], |r| r.get(0))
        .unwrap_or_else(|e| panic!("served processed CSS row for {slug}: {e}"));
    conn.close().unwrap();
    bytes
}

#[test]
fn recompose_rebuilds_the_seeded_css_from_the_read_model_alone() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join(".tei-ir.sqlite");

    let mut db = IrDb::open(&db_path).unwrap();

    // Register + bind all three files; load the TEI.
    let tei = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("doc.xml").unwrap(),
            "doc.xml",
            ViewFileKind::Tei,
        )
        .unwrap();
    let odd = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("model.odd").unwrap(),
            "model.odd",
            ViewFileKind::Odd,
        )
        .unwrap();
    let css = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("custom.css").unwrap(),
            "custom.css",
            ViewFileKind::Css,
        )
        .unwrap();
    db.load_source_file(tei, TEI, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();

    let view = db.ensure_view("reading").unwrap();
    db.bind_view_file(view, tei, ViewFileKind::Tei, 0).unwrap();
    db.bind_view_file(view, odd, ViewFileKind::Odd, 0).unwrap();
    db.bind_view_file(view, css, ViewFileKind::Css, 0).unwrap();
    // The route map must exist: the seed-time variant filter scopes its
    // existence queries on `route_map`, so a view with TEI bound but no map
    // built looks empty and every extracted rule would be filtered out. Both
    // assertions below would still PASS in that case — `seeded == recomposed`
    // because both sides shrink equally, and `!seeded.is_empty()` because the
    // served CSS also carries the structural-default, grid and highlight
    // blocks — so the test would silently lose its subject.
    db.rebuild_route_map(view).unwrap();

    // Seed the edited-styles copy from the ODD/CSS (reads the port once,
    // writes all four output_asset layers).
    db.with_lifecycle_tx(|tx| {
        datei_store_build::pipeline::seed_edited_css_for_new_view(
            tx.conn(),
            &ProjectFiles::open(odd_and_css_files().into_source()).unwrap(),
            "reading",
            view,
        )
    })
    .expect("seed");
    db.close().unwrap();

    let seeded = served_css(&db_path, "reading");
    assert!(!seeded.is_empty(), "seed produced a served stylesheet");

    // An ordinary recompose must succeed with only the IR...
    let mut db = IrDb::open(&db_path).unwrap();
    db.with_lifecycle_tx(|tx| datei_store_build::pipeline::recompose_view_css(tx.conn(), "reading", view))
        .expect("recompose must succeed from the IR alone");
    db.close().unwrap();

    // ...and the served bytes are the ones the seed wrote.
    let recomposed = served_css(&db_path, "reading");
    assert_eq!(seeded, recomposed, "served CSS must be unchanged after recompose");
}

#[test]
fn recompose_is_idempotent() {
    // A recompose right after the seed and a second one in a fresh
    // connection yield identical served CSS.
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join(".tei-ir.sqlite");

    let mut db = IrDb::open(&db_path).unwrap();
    let tei = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("doc.xml").unwrap(),
            "doc.xml",
            ViewFileKind::Tei,
        )
        .unwrap();
    let odd = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("model.odd").unwrap(),
            "model.odd",
            ViewFileKind::Odd,
        )
        .unwrap();
    db.load_source_file(tei, TEI, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    let view: ViewId = db.ensure_view("v").unwrap();
    db.bind_view_file(view, tei, ViewFileKind::Tei, 0).unwrap();
    db.bind_view_file(view, odd, ViewFileKind::Odd, 0).unwrap();
    // Same reason as above.
    db.rebuild_route_map(view).unwrap();
    db.with_lifecycle_tx(|tx| {
        datei_store_build::pipeline::seed_edited_css_for_new_view(
            tx.conn(),
            &ProjectFiles::open(odd_files().into_source()).unwrap(),
            "v",
            view,
        )
    })
    .unwrap();
    db.with_lifecycle_tx(|tx| datei_store_build::pipeline::recompose_view_css(tx.conn(), "v", view))
        .unwrap();
    db.close().unwrap();
    let first = served_css(&db_path, "v");

    let mut db = IrDb::open(&db_path).unwrap();
    db.with_lifecycle_tx(|tx| datei_store_build::pipeline::recompose_view_css(tx.conn(), "v", view))
        .unwrap();
    db.close().unwrap();
    let second = served_css(&db_path, "v");

    assert_eq!(first, second, "recompose is idempotent: the served CSS depends on the IR alone");
}
