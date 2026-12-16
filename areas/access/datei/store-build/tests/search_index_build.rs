//! `search_index::build`: what it writes from loaded fixtures, that FTS
//! terms are the engine's tokens, the ancestor masks, the refusals, the
//! busy refusal, the rollback on failure and the diagnostics.

use std::collections::BTreeSet;

use datei_store_build::ir::search_index::{self, BuildReport, Diagnostic};
use datei_store_build::ir::search_profile::{Rule, SearchProfile};
use datei_store_build::ir::search_strings::{for_each_search_string, AncestorSets, WindowSets};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{IrDb, IrError, SourceFileId, ViewId};
use datei_store_build::odd::conflict::ConflictMap;
use datei_store_build_testing::support;
use rusqlite::Connection;
use tempfile::TempDir;

fn tei(body: &str) -> String {
    format!(r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body>{body}</body></text></TEI>"#)
}

type Configure = fn(&Connection, ViewId, i64);

/// One view binding one loaded file per `(path, body)`, in order.
/// `configure` runs per file before the route map is rebuilt.
fn project(files: &[(&str, &str)], configure: Configure) -> (TempDir, IrDb, ViewId) {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    db.with_lifecycle_tx(|tx| support::choices_as_readings(tx.conn()))
        .expect("choice readings");
    let view = db.ensure_view("view-1").expect("view");
    for (i, (path, body)) in files.iter().enumerate() {
        let sf = db
            .register_source_file(
                &datei_store_build::files::LogicalPath::new(path).unwrap(),
                path,
                ViewFileKind::Tei,
            )
            .expect("register");
        db.load_source_file(sf, &tei(body), &ConflictMap::default()).expect("load");
        db.bind_view_file(view, sf, ViewFileKind::Tei, i as i32).expect("bind");
        db.with_lifecycle_tx(|tx| {
            configure(tx.conn(), view, sf.0);
            Ok(())
        })
        .expect("configure");
    }
    db.rebuild_route_map(view).expect("route map");
    (dir, db, view)
}

fn split_per_file(_: &Connection, _: ViewId, _: i64) {}

fn whole(conn: &Connection, view: ViewId, _sf: i64) {
    conn.execute(
        "UPDATE view_config SET value = 'none' WHERE view_id = ?1 AND key = 'view.chunking'",
        [view.0],
    )
    .expect("chunking none");
}

fn split_at_pb(conn: &Connection, view: ViewId, sf: i64) {
    for (key, value) in [("mode", "per_element"), ("split_element", "pb")] {
        conn.execute(
            "INSERT INTO view_config (view_id, key, value) VALUES (?1, ?2, ?3)",
            rusqlite::params![view.0, format!("split_config.{sf}.{key}"), value],
        )
        .expect("split config");
    }
}

fn build(db: &mut IrDb) -> BuildReport {
    search_index::build(db, |_| {}).expect("build")
}

fn sql(db: &mut IrDb, batch: &str) {
    db.with_lifecycle_tx(|tx| Ok(tx.conn().execute_batch(batch)?)).expect(batch);
}

fn query<T: rusqlite::types::FromSql>(db: &mut IrDb, q: &str) -> Vec<T> {
    db.with_lifecycle_tx(|tx| {
        Ok(tx
            .conn()
            .prepare(q)?
            .query_map([], |r| r.get(0))?
            .collect::<Result<Vec<T>, _>>()?)
    })
    .expect(q)
}

fn count(db: &mut IrDb, q: &str) -> i64 {
    query::<i64>(db, q)[0]
}

fn set_profile(db: &mut IrDb, profile: &SearchProfile) {
    db.with_lifecycle_tx(|tx| IrDb::set_search_profile_in_conn(tx.conn(), profile))
        .expect("profile");
}

/// The default profile without the rules `drop` selects, plus the rules,
/// characters and substitutions of the TOML `extra`; validated.
fn overridden(drop: impl Fn(&Rule) -> bool, extra: &str) -> SearchProfile {
    let mut p = SearchProfile::default_profile();
    p.rule.retain(|r| !drop(r));
    let extra: SearchProfile = toml::from_str(&format!("version = 1\n{extra}")).expect("toml");
    p.rule.extend(extra.rule);
    p.substitution.extend(extra.substitution);
    p.chars.extra_word_chars.extend(extra.chars.extra_word_chars);
    p.chars.standalone_chars.extend(extra.chars.standalone_chars);
    p.validate().expect("valid override");
    p
}

#[test]
fn a_build_writes_segments_rows_vocab_terms_and_meta() {
    let (_dir, mut db, _view) = project(
        &[
            ("a.xml", "<p>Wort eins</p><p>zwei Wort</p>"),
            ("b.xml", "<p>drei</p>"),
            ("c.xml", "<lg><l>der <app><lem>helt</lem><rdg>hêlt</rdg></app></l></lg>"),
        ],
        split_per_file,
    );
    let mut progress = Vec::new();
    let report = search_index::build(&mut db, |p| progress.push(p)).expect("build");

    assert_eq!(report.views, 1);
    assert_eq!(report.files, 3);
    assert_eq!(report.segment_count, 4);
    assert_eq!(report.row_count, 5);
    assert_eq!(report.term_count, 6);
    assert!(report.diagnostics.is_empty());
    assert_eq!(
        progress,
        [
            search_index::BuildProgress::ViewStarted { name: "view-1".into() },
            search_index::BuildProgress::FilesDone { view: "view-1".into(), done: 3, total: 3 },
        ]
    );

    assert_eq!(count(&mut db, "SELECT count(*) FROM search_segments"), 5);
    assert_eq!(count(&mut db, "SELECT count(*) FROM search_rows"), 5);
    assert_eq!(
        count(
            &mut db,
            "SELECT count(*) FROM search_rows r JOIN search_segments s USING (id) \
             WHERE r.segment_seq = s.segment_seq AND r.unit = s.unit \
             AND r.view_id = s.view_id AND r.file_id = s.file_id"
        ),
        5
    );
    assert_eq!(count(&mut db, "SELECT count(*) FROM search_vocab"), 7);
    assert_eq!(count(&mut db, "SELECT freq FROM search_vocab WHERE case_form = 'Wort'"), 2);
    assert_eq!(count(&mut db, "SELECT freq FROM search_vocab WHERE norm = 'der'"), 2);
    assert_eq!(
        query::<String>(&mut db, "SELECT norm FROM search_segments ORDER BY id"),
        ["wort eins", "zwei wort", "drei", "der helt", "der helt"]
    );
    assert_eq!(
        query::<String>(&mut db, "SELECT readings FROM search_segments WHERE id = 5"),
        ["rdg\treading\t"]
    );

    let bytes: Vec<Vec<u8>> = query(&mut db, "SELECT bytes FROM search_fst");
    let fst = fst::Set::new(bytes[0].clone()).expect("fst");
    let terms: Vec<String> = fst.stream().into_strs().expect("utf-8 terms");
    assert_eq!(terms, ["der", "drei", "eins", "helt", "wort", "zwei"]);

    let fingerprint = db
        .with_lifecycle_tx(|tx| search_index::fingerprint(tx.conn()))
        .expect("fingerprint")
        .overall;
    let meta: (String, i64, i64, i64, i64, i64) = db
        .with_lifecycle_tx(|tx| {
            Ok(tx.conn().query_row(
                "SELECT fingerprint, engine_version, segment_count, row_count, term_count, \
                 cap_count FROM search_index_meta",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
            )?)
        })
        .expect("meta");
    assert_eq!(meta, (fingerprint, i64::from(search_index::ENGINE_VERSION), 4, 5, 6, 0));
}

/// The (column, term) pairs of `search_fts`.
fn fts_terms(db: &mut IrDb) -> BTreeSet<(String, String)> {
    db.with_lifecycle_tx(|tx| {
        let c = tx.conn();
        c.execute_batch(
            "CREATE VIRTUAL TABLE IF NOT EXISTS temp.vocab \
             USING fts5vocab(main, search_fts, col);",
        )?;
        Ok(c.prepare("SELECT col, term FROM temp.vocab")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?)
    })
    .expect("fts terms")
}

/// The (column, token) pairs the engine produces for the view.
fn engine_terms(db: &mut IrDb, view: ViewId) -> BTreeSet<(String, String)> {
    db.with_lifecycle_tx(|tx| {
        let profile = IrDb::get_search_profile_in_conn(tx.conn())?;
        let mut out = BTreeSet::new();
        for_each_search_string(
            tx.conn(),
            view,
            &profile,
            &mut AncestorSets::default(),
            &mut WindowSets::default(),
            |s| {
                for t in s.tokens {
                    out.insert(("dipl".to_string(), t.diplomatic.clone()));
                    out.insert(("norm".to_string(), t.normalized.clone()));
                }
                Ok(())
            },
        )?;
        Ok(out)
    })
    .expect("engine terms")
}

#[test]
fn fts_terms_are_the_engine_tokens_for_cases_j_to_m() {
    let cases: [(&str, Option<SearchProfile>); 6] = [
        ("<p>l'homme et l'esprit</p>", None),
        (
            "<p>l'homme et l'esprit</p>",
            Some(overridden(|_| false, "[chars]\nextra_word_chars = [\"'\"]\n")),
        ),
        (
            "<lg><l>der &#xE5DC;ein</l></lg>",
            Some(overridden(|_| false, "[[substitution]]\nfrom = \"\u{E5DC}\"\nto = \"s\"\n")),
        ),
        ("<p>Petrus⁊Paulus</p>", None),
        (
            "<p>Petrus⁊Paulus</p>",
            Some(overridden(
                |_| false,
                "[chars]\nstandalone_chars = [\"⁊\"]\n[[substitution]]\nfrom = \"⁊\"\nto = \"et\"\n",
            )),
        ),
        ("<p>En prin\u{e7}ipio</p><p>En princ\u{327}ipio</p>", None),
    ];
    for (body, profile) in cases {
        let (_dir, mut db, view) = project(&[("case.xml", body)], whole);
        if let Some(p) = &profile {
            set_profile(&mut db, p);
        }
        build(&mut db);
        let fts = fts_terms(&mut db);
        assert!(!fts.is_empty(), "{body}");
        assert_eq!(fts, engine_terms(&mut db, view), "{body}");
    }
}

#[test]
fn the_case_index_holds_the_case_forms_with_ascii_capitals_as_tag_characters() {
    let (_dir, mut db, _view) = project(&[("a.xml", "<p>Wasser Ñandú</p><p>wasser WASSER</p>")], whole);
    build(&mut db);
    sql(
        &mut db,
        "CREATE VIRTUAL TABLE temp.case_vocab USING fts5vocab(main, search_case_fts, row);",
    );
    let terms: BTreeSet<String> = query(&mut db, "SELECT term FROM temp.case_vocab").into_iter().collect();
    let tag = |c: char| char::from_u32(0xE0000 + u32::from(c)).expect("tag");
    let expected: BTreeSet<String> = [
        format!("{}asser", tag('W')),
        "Ñandú".to_string(),
        "wasser".to_string(),
        "WASSER".chars().map(tag).collect(),
    ]
    .into_iter()
    .collect();
    assert_eq!(terms, expected);
    // Every row is found by each of its case forms.
    let mut rows = |term: &str| {
        count(
            &mut db,
            &format!("SELECT count(*) FROM search_case_fts WHERE search_case_fts MATCH '\"{term}\"'"),
        )
    };
    assert_eq!(rows(&format!("{}asser", tag('W'))), 1);
    assert_eq!(rows("Ñandú"), 1);
    assert_eq!(rows("wasser"), 1);
    assert_eq!(rows(&"WASSER".chars().map(tag).collect::<String>()), 1);
}

#[test]
fn the_diplomatic_column_keeps_long_s_final_sigma_and_sharp_s_distinct() {
    let (_dir, mut db, _view) = project(
        &[("a.xml", "<p>waſſer</p><p>wasser</p><p>ὁδός</p><p>ὁδόσ</p><p>ß</p><p>ss</p>")],
        whole,
    );
    build(&mut db);
    let dipl: BTreeSet<String> = fts_terms(&mut db)
        .into_iter()
        .filter(|(col, _)| col == "dipl")
        .map(|(_, t)| t)
        .collect();
    for term in ["waſſer", "wasser", "ὁδός", "ὁδόσ", "ß", "ss"] {
        assert!(dipl.contains(term), "{term} missing: {dipl:?}");
    }
    assert_eq!(
        query::<String>(
            &mut db,
            "SELECT s.dipl FROM search_fts JOIN search_segments s ON s.id = search_fts.rowid \
             WHERE search_fts MATCH 'dipl:waſſer'"
        ),
        ["waſſer"]
    );
    assert_eq!(
        count(&mut db, "SELECT count(*) FROM search_fts WHERE search_fts MATCH 'norm:wasser'"),
        2
    );
}

#[test]
fn a_whole_view_is_unit_0_and_a_chunked_view_stores_chunk_indexes() {
    let body = "<p>Wort<pb n=\"12\"/>bruch    ver<pb n=\"13\" break=\"no\"/>gessen    \
                Spal<cb break=\"no\"/>te</p><p>nach</p>";
    let (_dir, mut db, _view) = project(&[("a.xml", body)], whole);
    build(&mut db);
    assert_eq!(query::<i64>(&mut db, "SELECT DISTINCT unit FROM search_segments"), [0]);
    assert_eq!(query::<i64>(&mut db, "SELECT DISTINCT unit FROM search_rows"), [0]);

    let (_dir, mut db, _view) = project(&[("a.xml", body)], split_at_pb);
    build(&mut db);
    assert_eq!(query::<i64>(&mut db, "SELECT unit FROM search_segments ORDER BY id"), [0, 1, 1]);
    assert_eq!(query::<i64>(&mut db, "SELECT unit FROM search_rows ORDER BY id"), [0, 1, 1]);
    // `vergessen` starts in chunk 0 and ends in chunk 1.
    assert_eq!(
        query::<i64>(&mut db, "SELECT last_unit FROM search_rows ORDER BY id"),
        [1, 1, 1]
    );
}

/// The atoms of every span set of the row whose `dipl` is `dipl`; asserts
/// that each span carries its text node's `doc_order`.
fn span_atoms(db: &mut IrDb, dipl: &str) -> BTreeSet<String> {
    let blob: Vec<Vec<u8>> = db
        .with_lifecycle_tx(|tx| {
            Ok(tx
                .conn()
                .prepare("SELECT spans FROM search_segments WHERE dipl = ?1")?
                .query_map([dipl], |r| r.get(0))?
                .collect::<Result<_, _>>()?)
        })
        .expect("spans");
    let b = &blob[0];
    let u32_at = |at: usize| u32::from_le_bytes(b[at..at + 4].try_into().expect("u32"));
    let i64_at = |at: usize| i64::from_le_bytes(b[at..at + 8].try_into().expect("i64"));
    let mut set_ids = Vec::new();
    let mut doc_orders = Vec::new();
    let mut at = 4;
    for _ in 0..u32_at(0) {
        let spans = u32_at(at);
        at += 4;
        for _ in 0..spans {
            doc_orders.push((i64_at(at), i64_at(at + 8)));
            set_ids.push(u32_at(at + 24));
            at += 28;
        }
    }
    assert_eq!(at, b.len());
    for (node, doc_order) in doc_orders {
        assert_eq!(count(db, &format!("SELECT doc_order FROM nodes WHERE id = {node}")), doc_order);
    }
    let mut atoms = BTreeSet::new();
    for id in set_ids {
        atoms.extend(query::<String>(
            db,
            &format!(
                "SELECT a.atom FROM search_ancestor_sets s \
                 JOIN search_ancestor_atoms a ON a.id = s.atom_id WHERE s.set_id = {id}"
            ),
        ));
    }
    atoms
}

fn mask_has(db: &mut IrDb, dipl: &str, atom: &str) -> bool {
    let id = count(db, &format!("SELECT id FROM search_ancestor_atoms WHERE atom = '{atom}'"));
    let mask = count(
        db,
        &format!(
            "SELECT r.ancestor_mask FROM search_rows r JOIN search_segments s USING (id) \
             WHERE s.dipl = '{dipl}'"
        ),
    ) as u64;
    mask & (1u64 << id.min(63)) != 0
}

#[test]
fn ancestor_sets_and_masks_hold_del_and_a_qualifier_atom() {
    let (_dir, mut db, _view) = project(
        &[(
            "a.xml",
            "<p><w>a<del>l</del>s</w></p><p><w>11<hi rend=\"superscript\">ten</hi></w></p>",
        )],
        whole,
    );
    set_profile(
        &mut db,
        &overridden(|_| false, "[[rule]]\nelement = \"hi\"\nkind = \"join\"\nqualifier = \"rend\"\n"),
    );
    build(&mut db);

    assert!(span_atoms(&mut db, "als").contains("del"));
    assert!(mask_has(&mut db, "als", "del"));
    assert!(!span_atoms(&mut db, "as").contains("del"));
    assert!(!mask_has(&mut db, "as", "del"));

    assert!(span_atoms(&mut db, "11ten").contains("hi@rend=superscript"));
    assert!(mask_has(&mut db, "11ten", "hi@rend=superscript"));
    assert!(!mask_has(&mut db, "als", "hi@rend=superscript"));
}

#[test]
fn a_failed_build_keeps_the_previous_index() {
    let (_dir, mut db, _view) = project(&[("a.xml", "<p>Wort eins</p>")], whole);
    build(&mut db);
    let meta = "SELECT fingerprint || built_at FROM search_index_meta";
    let before: Vec<String> = query(&mut db, meta);
    sql(
        &mut db,
        "CREATE TRIGGER fail BEFORE INSERT ON search_segments \
         BEGIN SELECT RAISE(ABORT, 'injected'); END;",
    );

    let err = search_index::build(&mut db, |_| {}).expect_err("failed");
    assert!(
        matches!(&err, IrError::SearchIndexBuild { view, file, .. }
            if view == "view-1" && file == "a.xml"),
        "{err}"
    );
    assert!(err.to_string().contains("injected"), "{err}");

    assert_eq!(query::<String>(&mut db, meta), before);
    assert_eq!(count(&mut db, "SELECT count(*) FROM search_segments"), 1);
    assert_eq!(count(&mut db, "SELECT count(*) FROM search_rows"), 1);
    assert_eq!(count(&mut db, "SELECT count(*) FROM search_fst"), 1);
    assert_eq!(
        count(&mut db, "SELECT count(*) FROM search_fts WHERE search_fts MATCH 'norm:eins'"),
        1
    );
}

#[test]
fn another_writer_makes_the_build_busy() {
    let (dir, mut db, _view) = project(&[("a.xml", "<p>Wort</p>")], whole);
    let mut other = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    // `other` holds the write lock for the whole closure.
    other
        .with_lifecycle_tx(|_| {
            let err = search_index::build(&mut db, |_| {}).expect_err("busy");
            assert!(matches!(err, IrError::SearchIndexBusy), "{err}");
            assert_eq!(
                err.to_string(),
                "another write to this project is in progress, most likely a running \
                 search-index build"
            );
            Ok(())
        })
        .expect("other writer");
}

#[test]
fn a_project_without_a_searched_view_is_refused() {
    let (_dir, mut db, _view) = project(&[("a.xml", "<p>Wort</p>")], whole);
    sql(
        &mut db,
        "INSERT INTO view_config (view_id, key, value) VALUES (1, 'search.exclude', 'true')",
    );
    let err = search_index::build(&mut db, |_| {}).expect_err("refused");
    assert!(matches!(err, IrError::InvalidConfig(_)), "{err}");
}

#[test]
fn a_searched_file_driven_view_without_windows_is_refused_by_name() {
    let (_dir, mut db, view) = project(&[("a.xml", "<p>Wort</p>")], whole);
    sql(
        &mut db,
        &format!(
            "UPDATE view_config SET value = 'file_driven' \
             WHERE view_id = {} AND key = 'view.display_unit_kind'",
            view.0
        ),
    );
    let err = search_index::build(&mut db, |_| {}).expect_err("refused");
    assert!(
        matches!(&err, IrError::InvalidConfig(m)
            if m == "view 'view-1' has no windows; load its driving file before \
                     building the search index"),
        "{err}"
    );
}

#[test]
fn a_searched_chunked_view_without_bound_files_is_skipped() {
    let (_dir, mut db, _view) = project(&[("a.xml", "<p>Wort</p>")], whole);
    db.ensure_view("Empty").expect("view");
    let report = build(&mut db);
    assert_eq!(report.views, 1);
    assert_eq!(report.files, 1);
}

#[test]
fn a_bound_file_without_content_hash_fails_the_build_and_keeps_the_index() {
    let (_dir, mut db, _view) = project(&[("a.xml", "<p>Wort eins</p>")], whole);
    build(&mut db);
    let meta = "SELECT fingerprint || built_at FROM search_index_meta";
    let before: Vec<String> = query(&mut db, meta);
    sql(&mut db, "UPDATE source_files SET content_hash = NULL");

    let err = search_index::build(&mut db, |_| {}).expect_err("refused");
    assert!(
        matches!(&err, IrError::SearchSourceNotLoaded { path } if path == "a.xml"),
        "{err}"
    );
    assert_eq!(query::<String>(&mut db, meta), before);
    assert_eq!(count(&mut db, "SELECT count(*) FROM search_segments"), 1);
}

#[test]
fn a_failed_search_rows_insert_names_the_view_and_file() {
    let (_dir, mut db, _view) = project(&[("a.xml", "<p>Wort</p>")], whole);
    sql(
        &mut db,
        "CREATE TRIGGER fail BEFORE INSERT ON search_rows \
         BEGIN SELECT RAISE(ABORT, 'injected'); END;",
    );
    let err = search_index::build(&mut db, |_| {}).expect_err("failed");
    assert!(
        matches!(&err, IrError::SearchIndexBuild { view, file, .. }
            if view == "view-1" && file == "a.xml"),
        "{err}"
    );
}

#[test]
fn a_chunked_view_without_route_map_rows_is_refused_by_name() {
    let (_dir, mut db, _view) = project(&[("a.xml", "<p>Wort</p>")], split_per_file);
    sql(&mut db, "DELETE FROM route_map");
    let err = search_index::build(&mut db, |_| {}).expect_err("refused");
    assert!(
        matches!(&err, IrError::InvalidConfig(m)
            if m == "view 'view-1' has no chunks; rebuild its route map before \
                     building the search index"),
        "{err}"
    );
}

#[test]
fn a_capped_segment_is_diagnosed() {
    let line = [
        ("vnd", "und"),
        ("vf", "uf"),
        ("vil", "uil"),
        ("ivncfrouwe", "junkfrouwe"),
        ("gůt", "guot"),
    ]
    .iter()
    .map(|(o, r)| format!("<choice><orig>{o}</orig><reg>{r}</reg></choice>"))
    .collect::<Vec<_>>()
    .join(" ");
    let body = format!("<lg><l>{line}</l></lg><p>ohne</p>");
    let (_dir, mut db, _view) = project(&[("a.xml", &body)], whole);

    let report = build(&mut db);
    assert_eq!(
        report.diagnostics,
        [Diagnostic::Cap {
            view_id: ViewId(1),
            view: "view-1".into(),
            file_id: SourceFileId(1),
            file: "a.xml".into(),
            segment_seq: 0,
            combinations: 32,
        }]
    );
    assert_eq!(report.diagnostics[0].message(), "16 of 32 combinations indexed");
    assert_eq!(report.views, 1);
    assert_eq!(
        query::<String>(
            &mut db,
            "SELECT kind || '|' || view_id || '|' || ifnull(file_id, '-') || '|' \
             || ifnull(segment_seq, '-') || '|' || message FROM search_diagnostics ORDER BY rowid"
        ),
        ["cap|1|1|0|16 of 32 combinations indexed"]
    );
    assert_eq!(count(&mut db, "SELECT cap_count FROM search_index_meta"), 1);
}
