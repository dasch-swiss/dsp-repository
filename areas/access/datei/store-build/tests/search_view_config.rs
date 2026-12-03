//! Per-view search configuration: `search.exclude`, `search.segment_elements`
//! and the reserved view names `search` and `index`.

use datei_store_build::ir::writes::*;
use datei_store_build::ir::{view_config, IrDb, IrError};
use tempfile::TempDir;

fn open() -> (TempDir, IrDb) {
    let dir = TempDir::new().expect("tempdir");
    let db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    (dir, db)
}

fn names(v: &[&str]) -> Vec<String> {
    v.iter().map(|n| n.to_string()).collect()
}

fn put(conn: &rusqlite::Connection, vid: datei_store_build::ir::ViewId, key: &str, value: &str) {
    conn.execute(
        "INSERT INTO view_config (view_id, key, value) VALUES (?1, ?2, ?3) \
         ON CONFLICT (view_id, key) DO UPDATE SET value = excluded.value",
        rusqlite::params![vid.0, key, value],
    )
    .expect("upsert");
}

#[test]
fn exclude_reads_false_when_absent_and_true_when_stored() {
    let (_dir, mut db) = open();
    db.with_lifecycle_tx(|tx| {
        let vid = datei_store_build::ir::db::ensure_view_with_name_in_conn(tx.conn(), "reading", "Reading")?;
        assert!(!view_config::resolve_search_excluded(tx.conn(), vid)?);
        put(tx.conn(), vid, "search.exclude", "true");
        assert!(view_config::resolve_search_excluded(tx.conn(), vid)?);
        Ok(())
    })
    .expect("tx");
}

#[test]
fn segment_elements_accept_unknown_and_camel_case_names_and_refuse_bad_ones() {
    let (_dir, mut db) = open();
    db.with_lifecycle_tx(|tx| {
        let vid = datei_store_build::ir::db::ensure_view_with_name_in_conn(tx.conn(), "reading", "Reading")?;
        let ok = names(&["listBibl", "noSuchElement"]);
        put(tx.conn(), vid, "search.segment_elements", &serde_json::to_string(&ok).unwrap());
        assert_eq!(view_config::resolve_search_segment_elements(tx.conn(), vid)?, ok);
        for bad in [names(&["p q"]), names(&[""]), names(&["p", "a/b"]), names(&[])] {
            put(tx.conn(), vid, "search.segment_elements", &serde_json::to_string(&bad).unwrap());
            assert!(
                matches!(
                    view_config::resolve_search_segment_elements(tx.conn(), vid),
                    Err(IrError::InvalidConfig(_))
                ),
                "{bad:?} must be refused"
            );
        }
        Ok(())
    })
    .expect("tx");
}

#[test]
fn the_view_names_of_the_presenter_s_routes_are_reserved() {
    let (_dir, mut db) = open();
    db.with_lifecycle_tx(|tx| {
        let err = datei_store_build::ir::db::ensure_view_with_name_in_conn(tx.conn(), "search", "Search")
            .expect_err("search is reserved");
        assert!(matches!(&err, IrError::ReservedViewName { name } if name == "search"));
        assert_eq!(err.to_string(), "view name `search` is reserved");
        assert!(datei_store_build::ir::db::find_view_id_by_name_in_conn(tx.conn(), "search")?.is_none());
        for variant in ["Search", "SEARCH"] {
            let err = datei_store_build::ir::db::ensure_view_with_name_in_conn(tx.conn(), variant, variant)
                .expect_err("the reservation ignores ASCII case");
            assert!(matches!(&err, IrError::ReservedViewName { name } if name == variant));
        }
        datei_store_build::ir::db::ensure_view_with_name_in_conn(tx.conn(), "searching", "Searching")?;
        for name in ["index", "Index", "theme.css", "Theme.CSS", "logo.svg", ".", ".."] {
            let err = datei_store_build::ir::db::ensure_view_with_name_in_conn(tx.conn(), name, name)
                .expect_err("the presenter's routes and the dot-segments are reserved");
            assert!(matches!(&err, IrError::ReservedViewName { name: n } if n == name));
        }
        Ok(())
    })
    .expect("tx");
}
