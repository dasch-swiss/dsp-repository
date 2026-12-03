//! Milestones are read per file: a file's milestone element names, and a
//! table's milestone lookup, which resolves a kind to the name its file
//! uses.

use datei_store_build::ir::query::list_milestone_elements_in_file;
use datei_store_build::ir::view_config::{self, ViewConfigKey};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{IrDb, IrError, SourceFileId, ViewId};
use tempfile::TempDir;

/// A view over `files` (one chunk per file), with `kinds` propagating
/// every attribute, and the source file ids in order.
fn view_of(files: &[&str], kinds: &[&str]) -> (TempDir, IrDb, ViewId, Vec<SourceFileId>) {
    let tmp = TempDir::new().unwrap();
    let mut db = IrDb::open(&tmp.path().join(".tei-ir.sqlite")).unwrap();
    let view = db.ensure_view("v").unwrap();
    let mut ids = Vec::new();
    for (i, body) in files.iter().enumerate() {
        let path = format!("{i}.xml");
        let sf = db
            .register_source_file(
                &datei_store_build::files::LogicalPath::new(&path).unwrap(),
                &path,
                ViewFileKind::Tei,
            )
            .unwrap();
        let tei = format!(r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>{body}</body></text></TEI>"#);
        db.load_source_file(sf, &tei, &datei_store_build::odd::conflict::ConflictMap::default())
            .unwrap();
        db.bind_view_file(view, sf, ViewFileKind::Tei, i as i32).unwrap();
        ids.push(sf);
    }
    db.with_lifecycle_tx(|tx| {
        for kind in kinds {
            view_config::set(
                tx,
                view,
                &ViewConfigKey::MilestonePropMode { kind: kind.to_string() },
                &"all".to_string(),
            )?;
        }
        Ok::<(), IrError>(())
    })
    .unwrap();
    (tmp, db, view, ids)
}

#[test]
fn a_file_lists_its_own_milestone_elements_in_order() {
    let (_tmp, mut db, _view, files) = view_of(&[r#"<p>a<pb n="1"/>b<lb/>c</p>"#, r#"<p>d<cb n="2"/>e</p>"#], &[]);
    let mut names = |sf| {
        db.with_lifecycle_tx(|tx| list_milestone_elements_in_file(tx.conn(), sf))
            .unwrap()
    };
    assert_eq!(names(files[0]), ["lb", "pb"]);
    assert_eq!(names(files[1]), ["cb"]);
}
