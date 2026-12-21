//! The element inventory of a view with no chunking must not be scoped
//! through `route_map`.
//!
//! That table holds a view's chunks and is empty for a view whose one
//! unit spans every file. Any query that locates a view's files by
//! joining through it therefore answers "this view has no files", and
//! every element inventory built on that answer comes back empty: the
//! element picker offers nothing, the element listing is empty,
//! section membership is empty, and CSS seeding matches no rule.
//!
//! The file set comes from `view_files` instead, which is what "the
//! files bound to this view" means for every view.

use datei_store_build::ir::view_config::{self, ViewConfigKey};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::IrDb;
use tempfile::TempDir;

const W1: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader>
<fileDesc><titleStmt><title>A</title></titleStmt></fileDesc></teiHeader>
<text><body><div type="chapter" n="1"><ab n="1">alpha</ab></div></body></text></TEI>"#;
const W2: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader>
<fileDesc><titleStmt><title>B</title></titleStmt></fileDesc></teiHeader>
<text><body><div type="chapter" n="1"><ab n="1">beta</ab></div></body></text></TEI>"#;

/// A view with no chunking over two files, with `route_map` left empty
/// exactly as the pipeline leaves it.
fn setup() -> (TempDir, IrDb, datei_store_build::ir::ViewId) {
    let dir = TempDir::new().expect("tempdir");
    let root = dir.path().join("proj");
    std::fs::create_dir_all(&root).expect("mkdir");
    let mut db = IrDb::open(&root.join(".tei-ir.sqlite")).expect("open");

    let mut sfids = Vec::new();
    for (path, xml) in [("w1.xml", W1), ("w2.xml", W2)] {
        let sf = db
            .register_source_file(
                &datei_store_build::files::LogicalPath::new(path).unwrap(),
                path,
                ViewFileKind::Tei,
            )
            .expect("register");
        db.load_source_file(sf, xml, &datei_store_build::odd::conflict::ConflictMap::default())
            .expect("load");
        sfids.push(sf);
    }
    let view = db.ensure_view("whole").expect("view");
    for (i, sf) in sfids.iter().enumerate() {
        db.bind_view_file(view, *sf, ViewFileKind::Tei, i as i32).expect("bind");
    }
    db.with_lifecycle_tx(|tx| view_config::set(tx, view, &ViewConfigKey::ViewChunking, &"none".to_string()))
        .expect("set chunking");
    // The rebuild writes no route_map row for this view.
    db.rebuild_route_map(view).expect("route");
    (dir, db, view)
}

#[test]
fn the_element_inventory_is_not_empty_for_a_view_with_no_chunking() {
    let (_dir, mut db, view) = setup();

    let empty: i64 = db
        .with_lifecycle_tx(|tx| {
            Ok(tx
                .conn()
                .query_row("SELECT COUNT(*) FROM route_map WHERE view_id = ?1", [view.0], |r| r.get(0))?)
        })
        .expect("count");
    assert_eq!(empty, 0, "this view has no chunks — the premise");

    // The picker's list, and the element listing's.
    let names = db.list_distinct_element_names_for_view(view).expect("names");
    assert!(
        names.iter().any(|n| n == "ab"),
        "an element of the bound files must be offerable: {names:?}"
    );
    assert!(
        names.iter().any(|n| n == "div") && names.iter().any(|n| n == "title"),
        "and the rest of the view's elements, from <text> and <teiHeader> \
         alike: {names:?}"
    );

    let counted = db.list_element_names_for_view(view).expect("counted");
    assert!(
        counted.iter().any(|(n, c)| n == "ab" && *c == 2),
        "the count column reports both files: {counted:?}"
    );
}

#[test]
fn section_membership_is_not_empty_for_a_view_with_no_chunking() {
    let (_dir, mut db, view) = setup();
    db.with_lifecycle_tx(|tx| {
        datei_store_build::ir::query::rebuild_element_section_membership_in_conn(tx.conn(), view)
    })
    .expect("rebuild membership");

    let m = db.element_section_membership_for_view(view).expect("membership");
    let ab = m.get("ab").expect("<ab> has a section: {m:?}");
    assert!(ab.in_text, "<ab> occurs under <text>");
    let title = m.get("title").expect("<title> has a section");
    assert!(title.in_header, "<title> occurs under <teiHeader>");
}
