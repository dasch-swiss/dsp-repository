//! `search_index::clear` and `search_index::fingerprint`.

use datei_store_build::ir::search_profile::{SearchProfile, Substitution};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{search_index, IrDb, IrError, ViewId};
use datei_store_build::odd::conflict::ConflictMap;
use rusqlite::Connection;
use tempfile::TempDir;

const CONTENT_TABLES: [&str; 11] = [
    "search_segments",
    "search_rows",
    "search_vocab",
    "search_norm_vocab",
    "search_ancestor_atoms",
    "search_ancestor_sets",
    "search_window_sets",
    "search_fst",
    "search_diagnostics",
    "search_index_meta",
    "search_index_inputs",
];

fn open() -> (TempDir, IrDb) {
    let dir = TempDir::new().expect("tempdir");
    let db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    (dir, db)
}

fn count(conn: &Connection, sql: &str) -> i64 {
    conn.query_row(sql, [], |r| r.get(0)).expect(sql)
}

/// One segment with the given forms, indexed.
fn insert_segment(conn: &Connection, dipl: &str, norm: &str) {
    conn.execute(
        "INSERT INTO search_segments (view_id, file_id, segment_seq, reading_index, unit, \
         readings, case_forms, dipl, norm, spans, norm_case, src_norm, src_norm_case) \
         VALUES (1, 1, 0, 0, 0, '', ?1, ?1, ?2, x'', ?2, '', '')",
        [dipl, norm],
    )
    .expect("segment");
    conn.execute_batch("INSERT INTO search_fts(search_fts) VALUES('rebuild');")
        .expect("rebuild");
}

/// Every `search_*` table outside the FTS indexes is a content table that
/// `clear` empties.
#[test]
fn every_search_table_is_a_content_table() {
    let (_dir, mut db) = open();
    let mut tables: Vec<String> = db
        .with_lifecycle_tx(|tx| {
            let mut stmt = tx.conn().prepare(
                "SELECT name FROM sqlite_master WHERE type = 'table' \
                 AND name LIKE 'search\\_%' ESCAPE '\\' AND name NOT LIKE 'search\\_fts%' ESCAPE '\\' \
                 AND name NOT LIKE 'search\\_case\\_fts%' ESCAPE '\\' \
                 AND name NOT LIKE 'search\\_norm\\_case\\_fts%' ESCAPE '\\'",
            )?;
            let out = stmt.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
            Ok::<_, IrError>(out)
        })
        .expect("tables");
    tables.sort();
    let mut content = CONTENT_TABLES.map(String::from).to_vec();
    content.sort();
    assert_eq!(tables, content);
}

#[test]
fn clear_empties_every_content_table_and_the_fts_indexes() {
    let (_dir, mut db) = open();
    db.with_lifecycle_tx(|tx| {
        let c = tx.conn();
        insert_segment(c, "wort", "wort");
        c.execute_batch(
            "INSERT INTO search_rows VALUES (1, 1, 1, 0, 0, 0, -1, 0, 0);
             INSERT INTO search_vocab VALUES ('Wort', 'wort', 'wort', 1);
             INSERT INTO search_ancestor_atoms VALUES (0, 'p');
             INSERT INTO search_ancestor_sets VALUES (0, 0);
             INSERT INTO search_window_sets VALUES (1, 0, 'w1');
             INSERT INTO search_fst VALUES (1, x'00');
             INSERT INTO search_diagnostics VALUES ('cap', 1, 1, 0, 'm');
             INSERT INTO search_index_meta VALUES (1, 'ab', 1, 't', 1, 1, 1, 0);
             INSERT INTO search_index_inputs VALUES ('engine', 'ab');
             INSERT INTO search_case_fts (rowid, case_forms) VALUES (1, 'Wort');",
        )?;
        c.execute_batch(
            "CREATE VIRTUAL TABLE temp.vocab USING fts5vocab(main, search_fts, row);
             CREATE VIRTUAL TABLE temp.case_vocab USING fts5vocab(main, search_case_fts, row);",
        )?;
        let terms = "SELECT count(*) FROM temp.vocab";
        let case_terms = "SELECT count(*) FROM temp.case_vocab";
        assert_eq!(count(c, terms), 1);
        assert_eq!(count(c, case_terms), 1);

        search_index::clear(c)?;

        for table in CONTENT_TABLES {
            assert_eq!(count(c, &format!("SELECT count(*) FROM {table}")), 0, "{table}");
        }
        assert_eq!(count(c, terms), 0);
        assert_eq!(count(c, case_terms), 0);
        c.execute_batch(
            "INSERT INTO search_fts(search_fts, rank) VALUES('integrity-check', 1);
             INSERT INTO search_case_fts(search_case_fts, rank) VALUES('integrity-check', 1);",
        )?;
        Ok(())
    })
    .expect("tx");
}

/// A project with one loaded file bound to one split view.
fn project() -> (TempDir, IrDb, ViewId) {
    let (dir, mut db) = open();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("a.xml").unwrap(),
            "a.xml",
            ViewFileKind::Tei,
        )
        .expect("register");
    db.load_source_file(
        sf,
        r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body><p>Wort</p></body></text></TEI>"#,
        &ConflictMap::default(),
    )
    .expect("load");
    let view = db.ensure_view("Reading").expect("view");
    db.bind_view_file(view, sf, ViewFileKind::Tei, 0).expect("bind");
    db.rebuild_route_map(view).expect("route map");
    (dir, db, view)
}

fn fingerprint(db: &mut IrDb) -> String {
    db.with_lifecycle_tx(|tx| search_index::fingerprint(tx.conn()))
        .expect("fingerprint")
        .overall
}

fn change(db: &mut IrDb, sql: &str) {
    db.with_lifecycle_tx(|tx| Ok(tx.conn().execute_batch(sql)?)).expect(sql);
}

fn set_profile(db: &mut IrDb, profile: &SearchProfile) {
    db.with_lifecycle_tx(|tx| IrDb::set_search_profile_in_conn(tx.conn(), profile))
        .expect("profile");
}

const SEGMENTS: &str = "INSERT INTO view_config (view_id, key, value) \
     VALUES (1, 'search.segment_elements', '[\"ab\"]')";

#[test]
fn fingerprint_is_deterministic_and_a_stored_default_profile_matches_an_absent_one() {
    let (_dir, mut db, _view) = project();
    let first = fingerprint(&mut db);
    assert_eq!(first.len(), 64);
    assert_eq!(fingerprint(&mut db), first);
    set_profile(&mut db, &SearchProfile::default_profile());
    assert_eq!(fingerprint(&mut db), first);
}

#[test]
fn fingerprint_changes_with_each_input_of_a_searched_view() {
    let (_dir, mut db, _view) = project();
    let mut seen = vec![fingerprint(&mut db)];
    let mut assert_new = |db: &mut IrDb| {
        let fp = fingerprint(db);
        assert!(!seen.contains(&fp), "fingerprint did not change");
        seen.push(fp);
    };

    change(&mut db, SEGMENTS);
    assert_new(&mut db);

    let mut profile = SearchProfile::default_profile();
    profile.substitution.push(Substitution { from: "v".into(), to: "u".into() });
    set_profile(&mut db, &profile);
    assert_new(&mut db);

    change(&mut db, "UPDATE source_files SET content_hash = 'other'");
    assert_new(&mut db);

    change(
        &mut db,
        "INSERT INTO view_config (view_id, key, value) VALUES (1, 'search.exclude', 'true')",
    );
    assert_new(&mut db);
}

#[test]
fn an_excluded_views_segment_elements_leave_the_fingerprint_unchanged() {
    let (_dir, mut db, _view) = project();
    change(
        &mut db,
        "INSERT INTO view_config (view_id, key, value) VALUES (1, 'search.exclude', 'true')",
    );
    let before = fingerprint(&mut db);
    change(&mut db, SEGMENTS);
    assert_eq!(fingerprint(&mut db), before);
}

#[test]
fn fingerprint_refuses_a_bound_file_without_content_hash() {
    let (_dir, mut db, _view) = project();
    change(&mut db, "UPDATE source_files SET content_hash = NULL");
    let err = db
        .with_lifecycle_tx(|tx| search_index::fingerprint(tx.conn()))
        .expect_err("refused");
    assert!(
        matches!(&err, IrError::SearchSourceNotLoaded { path } if path == "a.xml"),
        "{err}"
    );
}
