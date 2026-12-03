//! Round-trip test for the project-level adopted font list.
//!
//! The list is persisted in the IR DB under
//! `project_meta.adopted_fonts_json` (`IrDb::set_adopted_fonts` /
//! `get_adopted_fonts`) — there is no `project.toml`. This covers the two
//! ends of the info page's "Save" -> next-request cycle.

use datei_store_build::ir::writes::*;
use datei_store_build::ir::IrDb;
use tempfile::NamedTempFile;

fn fresh_db() -> (IrDb, NamedTempFile) {
    let tmp = NamedTempFile::new().expect("tempfile");
    let db = IrDb::open(tmp.path()).expect("open IR DB");
    (db, tmp)
}

#[test]
fn adopted_fonts_persist_and_reload() {
    let tmp = NamedTempFile::new().expect("tempfile");
    let path = tmp.path().to_path_buf();

    {
        let mut db = IrDb::open(&path).expect("open");
        assert!(
            db.get_adopted_fonts().expect("read default").is_empty(),
            "a fresh project has no adopted fonts"
        );
        db.set_adopted_fonts(&["EB Garamond".to_string(), "Roboto Mono".to_string()])
            .expect("persist fonts");
        db.close().expect("close");
    }

    // Re-open and confirm the list survived the round-trip.
    let db = IrDb::open(&path).expect("reopen");
    assert_eq!(
        db.get_adopted_fonts().expect("read after reopen"),
        vec!["EB Garamond".to_string(), "Roboto Mono".to_string()]
    );
}

#[test]
fn set_adopted_fonts_replaces_existing_list() {
    let (mut db, _tmp) = fresh_db();
    db.set_adopted_fonts(&["EB Garamond".to_string()]).expect("initial set");
    db.set_adopted_fonts(&["Roboto".to_string()]).expect("replace set");
    assert_eq!(db.get_adopted_fonts().expect("read"), vec!["Roboto".to_string()]);
}

#[test]
fn set_adopted_fonts_empty_clears_list() {
    let (mut db, _tmp) = fresh_db();
    db.set_adopted_fonts(&["Inter".to_string()]).expect("initial set");
    assert_eq!(db.get_adopted_fonts().expect("read"), vec!["Inter".to_string()]);

    db.set_adopted_fonts(&[]).expect("clear");
    assert!(db.get_adopted_fonts().expect("read cleared").is_empty());
}
