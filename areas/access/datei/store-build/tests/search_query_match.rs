//! `search_query::match_words` and `occurrences` against built indexes:
//! rows and their occurrences by match kind, case-sensitive rows from the
//! case index, phrases within one reading, independent words,
//! reader text that looks like FTS syntax, a 1,000-term `MATCH`, the
//! narrowing, `Whole` views, excluded and deleted views, the deadline, and
//! a matcher plugged in beside `expand_word`.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use datei_store_build::ir::search_profile::SearchProfile;
use datei_store_build::ir::search_query::{
    expand_word, match_words, occurrences, parse, search, Case, Form, MatchKind, MatchOutcome, MatchedRow,
    ParseOutcome, SearchOutcome, Switches, Term, Vocabulary, WordMatch, WordTerms, BUDGET,
};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{search_index, IrDb, ViewId};
use datei_store_build::odd::conflict::ConflictMap;
use datei_store_build_testing::support;
use rusqlite::Connection;
use tempfile::TempDir;
use MatchKind::{Approximate, Exact, Infix, Prefix, Suffix};

const NORM: Switches = Switches {
    form: Form::Normalized,
    case: Case::Insensitive,
    fuzzy: false,
};
const FUZZY: Switches = Switches { fuzzy: true, ..NORM };
const CASE: Switches = Switches { case: Case::Sensitive, ..NORM };
const DIPL_CASE: Switches = Switches { form: Form::Diplomatic, ..CASE };
const DIPL: Switches = Switches { form: Form::Diplomatic, ..NORM };

/// A view: its name, whether it is `Whole`, and its files as
/// `(path, body)`.
type ViewDef<'a> = (&'a str, bool, &'a [(&'a str, &'a str)]);

/// The views of `defs`, loaded and indexed under `profile`.
fn indexed_with(defs: &[ViewDef], profile: Option<&SearchProfile>) -> (TempDir, IrDb, Vec<ViewId>) {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    db.with_lifecycle_tx(|tx| support::choices_as_readings(tx.conn()))
        .expect("choice readings");
    if let Some(profile) = profile {
        db.with_lifecycle_tx(|tx| IrDb::set_search_profile_in_conn(tx.conn(), profile))
            .expect("profile");
    }
    let mut views = Vec::new();
    for (name, whole, files) in defs {
        let view = db.ensure_view(name).expect("view");
        for (i, (path, body)) in files.iter().enumerate() {
            let sf = db
                .register_source_file(
                    &datei_store_build::files::LogicalPath::new(path).unwrap(),
                    path,
                    ViewFileKind::Tei,
                )
                .expect("register");
            let tei = format!(
                r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body>{body}</body></text></TEI>"#
            );
            db.load_source_file(sf, &tei, &ConflictMap::default()).expect("load");
            db.bind_view_file(view, sf, ViewFileKind::Tei, i as i32).expect("bind");
        }
        if *whole {
            sql(
                &mut db,
                &format!(
                    "UPDATE view_config SET value = 'none' \
                     WHERE view_id = {} AND key = 'view.chunking'",
                    view.0
                ),
            );
        }
        db.rebuild_route_map(view).expect("route map");
        views.push(view);
    }
    search_index::build(&mut db, |_| {}).expect("build");
    (dir, db, views)
}

fn indexed(defs: &[ViewDef]) -> (TempDir, IrDb, Vec<ViewId>) {
    indexed_with(defs, None)
}

/// One chunked view of one file with `body`.
fn single(body: &str) -> (TempDir, IrDb) {
    let (dir, db, _) = indexed(&[("view-1", false, &[("a.xml", body)])]);
    (dir, db)
}

fn sql(db: &mut IrDb, batch: &str) {
    db.with_lifecycle_tx(|tx| Ok(tx.conn().execute_batch(batch)?)).expect(batch);
}

/// The terms of each word of `input`.
fn expand(conn: &Connection, input: &str, sw: Switches) -> Vec<WordTerms> {
    let profile = IrDb::get_search_profile_in_conn(conn).expect("profile");
    let query = match parse(input, sw, &profile) {
        ParseOutcome::Query(q) => q,
        ParseOutcome::Blocked(n) => panic!("blocked: {n:?}"),
    };
    let vocab = Vocabulary::load(conn).expect("load").expect("built");
    query
        .words
        .iter()
        .map(|w| expand_word(conn, &vocab, w, sw, None).expect("expand").expect("no deadline"))
        .collect()
}

fn outcome(db: &mut IrDb, input: &str, sw: Switches, deadline: Instant) -> MatchOutcome {
    db.with_lifecycle_tx(|tx| {
        let words = expand(tx.conn(), input, sw);
        Ok(match_words(tx.conn(), sw.form, words, None, None, deadline).expect("match"))
    })
    .expect("tx")
}

fn matched(db: &mut IrDb, input: &str, sw: Switches) -> Vec<WordMatch> {
    match outcome(db, input, sw, Instant::now() + BUDGET) {
        MatchOutcome::Matched(words) => words,
        MatchOutcome::TooBroad => panic!("too broad: {input}"),
    }
}

/// Each word's rows.
fn rows(db: &mut IrDb, input: &str, sw: Switches) -> Vec<Vec<MatchedRow>> {
    matched(db, input, sw).into_iter().map(|w| w.rows).collect()
}

/// The `segment_seq` of each row of the single word of `input`.
fn seqs(db: &mut IrDb, input: &str, sw: Switches) -> Vec<i64> {
    let words = rows(db, input, sw);
    assert_eq!(words.len(), 1, "{input}");
    words[0].iter().map(|r| r.segment_seq).collect()
}

/// (segment_seq, reading_index, first, last, kind) of each occurrence of
/// `word` in the rows `row_ids`.
fn occurrences_in(
    db: &mut IrDb,
    form: Form,
    word: &WordTerms,
    row_ids: &[i64],
) -> Vec<(i64, i64, usize, usize, MatchKind)> {
    db.with_lifecycle_tx(|tx| Ok(occurrences(tx.conn(), form, word, row_ids).expect("occurrences")))
        .expect("tx")
        .iter()
        .map(|o| (o.segment_seq, o.reading_index, o.first, o.last, o.kind))
        .collect()
}

/// The occurrences of the single word of `input` in all its rows.
fn found(db: &mut IrDb, input: &str, sw: Switches) -> Vec<(i64, i64, usize, usize, MatchKind)> {
    let words = matched(db, input, sw);
    assert_eq!(words.len(), 1, "{input}");
    let ids: Vec<i64> = words[0].rows.iter().map(|r| r.row_id).collect();
    occurrences_in(db, sw.form, &words[0].terms, &ids)
}

/// The `norm` of a row.
fn norm(db: &mut IrDb, row: i64) -> String {
    db.with_lifecycle_tx(|tx| {
        Ok(tx
            .conn()
            .query_row("SELECT norm FROM search_segments WHERE id = ?1", [row], |r| r.get(0))?)
    })
    .expect("norm")
}

#[test]
fn exact_prefix_and_approximate_occurrences() {
    let (_dir, mut db) = single("<p>der Haus und hausen Haus</p><p>hous</p>");
    assert_eq!(found(&mut db, "haus", NORM), [(0, 0, 1, 1, Exact), (0, 0, 4, 4, Exact)]);
    assert_eq!(
        found(&mut db, "haus*", NORM),
        [(0, 0, 1, 1, Exact), (0, 0, 3, 3, Prefix), (0, 0, 4, 4, Exact)]
    );
    assert_eq!(
        found(&mut db, "hous", FUZZY),
        [
            (0, 0, 1, 1, Approximate),
            (0, 0, 4, 4, Approximate),
            (1, 0, 0, 0, Exact)
        ]
    );
    assert!(found(&mut db, "fehlt", NORM).is_empty());

    // Occurrences only for the rows asked for.
    let words = matched(&mut db, "hous", FUZZY);
    let second: Vec<i64> = words[0].rows.iter().filter(|r| r.segment_seq == 1).map(|r| r.row_id).collect();
    assert_eq!(
        occurrences_in(&mut db, Form::Normalized, &words[0].terms, &second),
        [(1, 0, 0, 0, Exact)]
    );
}

#[test]
fn a_row_with_only_another_case_variant_is_not_a_case_sensitive_match() {
    let (_dir, mut db) = single("<p>Haus</p><p>haus hausen</p><p>HAUS Haus Hausen</p>");
    assert_eq!(seqs(&mut db, "haus", NORM), [0, 1, 2]);
    assert_eq!(seqs(&mut db, "Haus", CASE), [0, 2]);
    assert_eq!(seqs(&mut db, "Haus", DIPL_CASE), [0, 2]);
    assert_eq!(found(&mut db, "Haus", CASE), [(0, 0, 0, 0, Exact), (2, 0, 1, 1, Exact)]);
    assert_eq!(
        found(&mut db, "Haus*", CASE),
        [(0, 0, 0, 0, Exact), (2, 0, 1, 1, Exact), (2, 0, 2, 2, Prefix)]
    );
    assert_eq!(seqs(&mut db, "hausen", CASE), [1]);
}

/// Overwrites every row's `case_forms` text. FTS indexes the case forms
/// in `search_case_fts`, which keeps them: rows are still found there, and
/// only a check that reads the text sees the overwritten one.
fn blank_case_forms(db: &mut IrDb) {
    sql(db, "UPDATE search_segments SET case_forms = 'x'");
}

#[test]
fn case_sensitive_rows_come_from_the_case_index() {
    let (_dir, mut db) = single(
        "<p>Rot</p><p>rot</p><p>ROT Rotwein</p><p>alter Mann</p><p>alter mann</p>\
         <p>Y luz</p><p>y luz</p>",
    );
    blank_case_forms(&mut db);
    assert_eq!(seqs(&mut db, "Rot", CASE), [0]);
    assert_eq!(seqs(&mut db, "ROT", DIPL_CASE), [2]);
    assert_eq!(seqs(&mut db, "Rot*", CASE), [0, 2]);
    assert_eq!(seqs(&mut db, r#""alter Mann""#, CASE), [3]);
    assert_eq!(seqs(&mut db, "Y", CASE), [5]);
}

#[test]
fn non_ascii_capitals_are_case_sensitive_in_both_forms() {
    let (_dir, mut db) = single("<p>Ñandú</p><p>ñandú</p><p>Éte</p><p>éte</p>");
    assert_eq!(seqs(&mut db, "Ñandú", CASE), [0]);
    assert_eq!(seqs(&mut db, "ñandú", CASE), [1]);
    assert_eq!(seqs(&mut db, "Ñandú", DIPL_CASE), [0]);
    assert_eq!(seqs(&mut db, "Éte", CASE), [2]);
    assert_eq!(seqs(&mut db, "éte", DIPL_CASE), [3]);
}

#[test]
fn diplomatic_case_sensitive_keeps_long_s_apart() {
    let (_dir, mut db) = single("<p>Waſſer</p><p>Wasser</p><p>waſſer</p>");
    assert_eq!(seqs(&mut db, "Waſſer", DIPL_CASE), [0]);
    assert_eq!(seqs(&mut db, "Wasser", DIPL_CASE), [1]);
}

#[test]
fn a_term_with_two_kept_case_forms_matches_through_both() {
    // Normalized case kept drops the accent: `Éte` and `Ete` are both `Ete`.
    let (_dir, mut db) = single("<p>alter Éte</p><p>alter Ete</p><p>alter ete</p><p>Ete alter</p>");
    assert_eq!(seqs(&mut db, "Ete", CASE), [0, 1, 3]);
    // Two values at one position: the phrase is checked for adjacency.
    assert_eq!(seqs(&mut db, r#""alter Ete""#, CASE), [0, 1]);
}

#[test]
fn a_case_sensitive_phrase_with_a_prefix_is_checked_for_adjacency() {
    let (_dir, mut db) = single("<p>x End</p><p>x end</p><p>En x</p><p>a x Ende</p>");
    assert_eq!(seqs(&mut db, "x-En*", CASE), [0, 3]);
    assert_eq!(found(&mut db, "x-En*", CASE), [(0, 0, 0, 1, Prefix), (3, 0, 1, 2, Prefix)]);
}

#[test]
fn a_case_sensitive_phrase_matches_through_the_case_index() {
    let (_dir, mut db) = single("<p>alter Mann</p><p>alter mann</p><p>Alter Mann</p>");
    assert_eq!(seqs(&mut db, r#""alter mann""#, NORM), [0, 1, 2]);
    assert_eq!(seqs(&mut db, r#""alter Mann""#, CASE), [0]);
    assert_eq!(found(&mut db, r#""alter Mann""#, CASE), [(0, 0, 0, 1, Exact)]);
}

#[test]
fn a_phrase_with_alternative_terms_is_verified_for_adjacency() {
    let (_dir, mut db) = single("<p>x end</p><p>en x</p><p>x y ende</p><p>a x ende</p>");
    // FTS finds every row holding `x` and a term starting with `en`.
    assert_eq!(seqs(&mut db, "x-en*", NORM), [0, 3]);
    assert_eq!(found(&mut db, "x-en*", NORM), [(0, 0, 0, 1, Prefix), (3, 0, 1, 2, Prefix)]);
}

#[test]
fn a_phrase_matches_only_adjacent_tokens_within_one_reading() {
    let (_dir, mut db) = single(
        "<p>alpha <choice><orig>beta</orig><reg>gamma</reg></choice> delta</p>\
         <p>x end</p><p>start y</p>",
    );
    assert_eq!(norm(&mut db, 1), "alpha beta delta");
    assert_eq!(norm(&mut db, 2), "alpha gamma delta");
    assert_eq!(found(&mut db, r#""beta delta""#, NORM), [(0, 0, 1, 2, Exact)]);
    assert_eq!(found(&mut db, r#""alpha gamma""#, NORM), [(0, 1, 0, 1, Exact)]);
    // In different readings of one segment.
    assert!(found(&mut db, r#""beta gamma""#, NORM).is_empty());
    // Not adjacent.
    assert!(found(&mut db, r#""alpha delta""#, NORM).is_empty());
    // In different segments.
    assert!(found(&mut db, r#""end start""#, NORM).is_empty());
    // A prefix last token, through the alternatives of a phrase.
    assert_eq!(found(&mut db, "x-en*", NORM), [(1, 0, 0, 1, Prefix)]);
}

#[test]
fn the_words_of_a_query_are_collected_independently() {
    let (_dir, mut db) = single("<p>eins</p><p>zwei drei</p><p>eins</p>");
    let words = rows(&mut db, "zwei eins", NORM);
    let seqs: Vec<Vec<i64>> = words.iter().map(|w| w.iter().map(|r| r.segment_seq).collect()).collect();
    assert_eq!(seqs, [vec![1], vec![0, 2]]);
}

#[test]
fn reader_text_that_looks_like_fts_syntax_is_searched_as_text() {
    let mut profile = SearchProfile::default_profile();
    profile.chars.extra_word_chars = ["-", "^", "\"", "*", "(", ")", ":", "+"].map(String::from).to_vec();
    profile.validate().expect("valid");
    let body = r#"<p>near or and not -x ^y q"r a*b col:(z) p+q</p>"#;
    let (_dir, mut db, _) = indexed_with(&[("view-1", false, &[("a.xml", body)])], Some(&profile));

    for (input, position) in [
        ("NEAR", 0),
        ("OR", 1),
        ("AND", 2),
        ("NOT", 3),
        ("-x", 4),
        ("^y", 5),
        (r#"q\"r"#, 6),
        (r"a\*b", 7),
        ("col:(z)", 8),
        ("p+q", 9),
    ] {
        assert_eq!(found(&mut db, input, NORM), [(0, 0, position, position, Exact)], "{input}");
    }
    assert_eq!(found(&mut db, r#""not -x ^y""#, NORM), [(0, 0, 3, 5, Exact)]);
    assert!(found(&mut db, "NEAR(x", NORM).is_empty());
}

/// `qa` followed by `i` in three base-26 letters.
fn qa(i: usize) -> String {
    let l = |n: usize| (b'a' + (n % 26) as u8) as char;
    format!("qa{}{}{}", l(i / 676), l(i / 26), l(i))
}

/// 1,002 distinct terms starting with `qa`, the last two twice.
fn many_terms() -> String {
    let n = 1_002;
    let mut text: Vec<String> = (0..n).map(qa).collect();
    text.push(qa(n - 1));
    text.push(qa(n - 2));
    format!("<p>{}</p>", text.join(" "))
}

#[test]
fn a_thousand_term_match_runs() {
    let (_dir, mut db) = single(&many_terms());
    let words = matched(&mut db, "qa*", NORM);
    assert_eq!(words[0].terms.used, 1_000);
    assert_eq!(words[0].rows.len(), 1);
    // 998 terms once and the two most frequent twice.
    assert_eq!(found(&mut db, "qa*", NORM).len(), 1_002);
}

#[test]
fn a_case_sensitive_thousand_term_match_with_two_case_forms_each_runs() {
    // Each term twice, its third letter once lowercase and once capital.
    let text: Vec<String> = (0..1_002)
        .flat_map(|i| {
            let t = qa(i);
            let upper = format!("{}{}", &t[..2], t[2..].to_uppercase());
            [t, upper]
        })
        .collect();
    let (_dir, mut db) = single(&format!("<p>{}</p>", text.join(" ")));
    let words = matched(&mut db, "qa*", CASE);
    assert_eq!(words[0].terms.used, 1_000);
    assert!(words[0].terms.tokens[0].iter().all(|t| t.case_forms.len() == 2));
    assert_eq!(words[0].rows.len(), 1);
}

/// A chunked view and a `Whole` view, each over files holding either word
/// of `rot blau`, both or neither.
fn two_views() -> (TempDir, IrDb, Vec<ViewId>) {
    indexed(&[
        (
            "chunked",
            false,
            &[
                ("a.xml", "<p>rot blau</p><p>rot</p>"),
                ("b.xml", "<p>rot rot</p>"),
                ("c.xml", "<p>blau gelb</p>"),
            ],
        ),
        ("whole", true, &[("d.xml", "<p>rot</p>"), ("e.xml", "<p>gelb blau</p>")]),
    ])
}

#[test]
fn narrowing_never_changes_the_rows() {
    let (_dir, mut db, views) = two_views();
    let whole = views[1];
    for input in ["rot blau", "blau rot", "gelb rot blau"] {
        let narrowed = rows(&mut db, input, NORM);
        // Each word alone, kept where every word has a row.
        let alone: Vec<Vec<MatchedRow>> = input.split(' ').map(|w| rows(&mut db, w, NORM).remove(0)).collect();
        let scope = |r: &MatchedRow| {
            let file = if r.view_id == whole { 0 } else { r.file_id.0 };
            (r.view_id.0, file)
        };
        let common = alone
            .iter()
            .map(|w| w.iter().map(scope).collect::<BTreeSet<_>>())
            .reduce(|a, b| a.intersection(&b).copied().collect())
            .expect("words");
        let unnarrowed: Vec<Vec<MatchedRow>> = alone
            .into_iter()
            .map(|w| w.into_iter().filter(|r| common.contains(&scope(r))).collect())
            .collect();
        assert_eq!(narrowed, unnarrowed, "{input}");
        assert!(narrowed.iter().all(|w| !w.is_empty()), "{input}");
    }
}

#[test]
fn a_whole_view_keeps_rows_across_files_a_chunked_view_per_file() {
    let (_dir, mut db, views) = two_views();
    let words = rows(&mut db, "rot blau", NORM);
    let rot: Vec<(ViewId, i64)> = words[0].iter().map(|r| (r.view_id, r.segment_seq)).collect();
    let blau: Vec<(ViewId, i64)> = words[1].iter().map(|r| (r.view_id, r.segment_seq)).collect();
    // Chunked: only a.xml has both words (both of its `rot` rows count);
    // Whole: `rot` in d.xml and `blau` in e.xml.
    assert_eq!(rot, [(views[0], 0), (views[0], 1), (views[1], 0)]);
    assert_eq!(blau, [(views[0], 0), (views[1], 0)]);

    // A word in no common scope ends the search.
    let words = rows(&mut db, "rot gelb", NORM);
    assert_eq!(words[0].len(), 1);
    assert!(words[0].iter().all(|r| r.view_id == views[1]));
    let words = rows(&mut db, "fehlt rot", NORM);
    assert!(words.iter().all(Vec::is_empty));
}

#[test]
fn excluded_views_and_deleted_views_yield_nothing() {
    let (_dir, mut db, views) = indexed(&[
        ("one", false, &[("a.xml", "<p>rot</p>")]),
        ("two", false, &[("b.xml", "<p>rot</p>")]),
        ("three", false, &[("c.xml", "<p>rot</p>")]),
    ]);
    assert_eq!(rows(&mut db, "rot", NORM)[0].len(), 3);
    sql(
        &mut db,
        &format!(
            "INSERT INTO view_config (view_id, key, value) VALUES ({}, 'search.exclude', 'true'); \
             DELETE FROM views WHERE id = {};",
            views[0].0, views[1].0
        ),
    );
    let words = rows(&mut db, "rot", NORM);
    let left: Vec<ViewId> = words[0].iter().map(|r| r.view_id).collect();
    assert_eq!(left, [views[2]]);
}

#[test]
fn a_passed_deadline_is_too_broad_and_the_connection_runs_on() {
    let (_dir, mut db) = single(&many_terms());
    db.with_lifecycle_tx(|tx| {
        let conn = tx.conn();
        let words = expand(conn, "qa*", NORM);
        let past = Instant::now() - Duration::from_millis(1);
        assert_eq!(
            match_words(conn, Form::Normalized, words.clone(), None, None, past).expect("match"),
            MatchOutcome::TooBroad
        );
        assert_eq!(
            match_words(conn, Form::Normalized, words.clone(), None, None, Instant::now()).expect("match"),
            MatchOutcome::TooBroad
        );
        // The handler is gone: a long statement runs to its end.
        let n: i64 = conn.query_row(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n \
             WHERE i < 100000) SELECT count(*) FROM n",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(n, 100_000);
        match match_words(conn, Form::Normalized, words, None, None, Instant::now() + BUDGET).expect("match") {
            MatchOutcome::Matched(w) => assert_eq!(w[0].rows.len(), 1),
            MatchOutcome::TooBroad => panic!("too broad"),
        }
        Ok(())
    })
    .expect("tx");
}

/// A matcher beside `expand_word`: the normalized terms ending with the
/// token, from the vocabulary.
fn suffix_terms(conn: &Connection, token: &str) -> WordTerms {
    let mut stmt = conn
        .prepare("SELECT norm, SUM(freq) FROM search_vocab GROUP BY norm ORDER BY norm")
        .expect("prepare");
    let terms: Vec<Term> = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
        .expect("query")
        .map(|r| r.expect("row"))
        .filter(|(term, _)| term.ends_with(token))
        .map(|(term, freq)| Term {
            kind: if term == token { Exact } else { Approximate },
            term,
            freq,
            case_forms: Vec::new(),
        })
        .collect();
    WordTerms {
        matched: terms.len(),
        used: terms.len(),
        tokens: vec![terms],
        case_sensitive: false,
    }
}

#[test]
fn a_suffix_matcher_runs_through_the_same_path() {
    let (_dir, mut db) = single("<p>wortreich reich arm</p><p>Königreich</p>");
    let words = db
        .with_lifecycle_tx(|tx| {
            let words = vec![suffix_terms(tx.conn(), "reich")];
            Ok(match_words(tx.conn(), Form::Normalized, words, None, None, Instant::now() + BUDGET).expect("match"))
        })
        .expect("tx");
    let MatchOutcome::Matched(words) = words else {
        panic!("too broad");
    };
    let ids: Vec<i64> = words[0].rows.iter().map(|r| r.row_id).collect();
    assert_eq!(ids.len(), 2);
    assert_eq!(
        occurrences_in(&mut db, Form::Normalized, &words[0].terms, &ids),
        [
            (0, 0, 0, 0, Approximate),
            (0, 0, 1, 1, Exact),
            (1, 0, 0, 0, Approximate)
        ]
    );
}

fn run_search(db: &mut IrDb, input: &str, deadline: Instant) -> SearchOutcome {
    run_search_with(db, input, NORM, deadline)
}

fn run_search_with(db: &mut IrDb, input: &str, sw: Switches, deadline: Instant) -> SearchOutcome {
    db.with_lifecycle_tx(|tx| {
        let conn = tx.conn();
        let profile = IrDb::get_search_profile_in_conn(conn).expect("profile");
        let vocab = Vocabulary::load(conn).expect("load").expect("built");
        Ok(search(conn, &vocab, &profile, input, sw, None, None, deadline).expect("search"))
    })
    .expect("tx")
}

#[test]
fn search_blocks_on_a_parse_notice_and_otherwise_matches() {
    let (_dir, mut db) = single("<p>alpha beta</p>");
    assert_eq!(
        run_search(&mut db, "a*", Instant::now() + BUDGET),
        SearchOutcome::Blocked(datei_store_build::ir::search_query::Notice::WildcardTooShort {
            kind: datei_store_build::ir::search_query::Wildcard::Prefix,
            min: 2,
        })
    );
    match run_search(&mut db, "alpha beta", Instant::now() + BUDGET) {
        SearchOutcome::Matched { words, .. } => {
            assert_eq!(words.len(), 2);
            assert_eq!(words[0].rows.len(), 1);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_passed_deadline_makes_the_whole_search_too_broad_and_the_connection_runs_on() {
    let (_dir, mut db) = single(&many_terms());
    let past = Instant::now() - Duration::from_millis(1);
    assert_eq!(run_search(&mut db, "qa*", past), SearchOutcome::TooBroad);
    assert_eq!(run_search(&mut db, "qa*", Instant::now()), SearchOutcome::TooBroad);
    db.with_lifecycle_tx(|tx| {
        let n: i64 = tx.conn().query_row(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n \
             WHERE i < 100000) SELECT count(*) FROM n",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(n, 100_000);
        Ok(())
    })
    .expect("tx");
    match run_search(&mut db, "qa*", Instant::now() + BUDGET) {
        SearchOutcome::Matched { words, .. } => assert_eq!(words[0].rows.len(), 1),
        other => panic!("{other:?}"),
    }
}

#[test]
fn an_index_of_another_engine_version_is_an_error_not_a_search() {
    let (_dir, mut db) = single("<p>alpha beta</p>");
    sql(&mut db, "UPDATE search_index_meta SET engine_version = engine_version + 1");
    let err = db
        .with_lifecycle_tx(|tx| {
            let conn = tx.conn();
            let profile = IrDb::get_search_profile_in_conn(conn).expect("profile");
            let vocab = Vocabulary::load(conn).expect("load").expect("built");
            Ok(search(
                conn,
                &vocab,
                &profile,
                "alpha",
                NORM,
                None,
                None,
                Instant::now() + BUDGET,
            ))
        })
        .expect("tx")
        .expect_err("version mismatch");
    assert!(matches!(
        err,
        datei_store_build::ir::search_query::SearchError::EngineVersionMismatch
    ));
}

/// The words of the single query word's terms, term ascending.
fn term_set(db: &mut IrDb, input: &str, sw: Switches) -> Vec<(String, MatchKind)> {
    let words = matched(db, input, sw);
    assert_eq!(words.len(), 1, "{input}");
    let mut t: Vec<_> = words[0].terms.tokens[0].iter().map(|t| (t.term.clone(), t.kind)).collect();
    t.sort();
    t
}

fn tk(term: &str, kind: MatchKind) -> (String, MatchKind) {
    (term.to_owned(), kind)
}

#[test]
fn suffix_and_infix_find_their_words_in_both_forms() {
    let (_dir, mut db) = single("<p>keller Keller Kellerei Hauskeller ab</p>");
    let p = NORM;
    assert_eq!(term_set(&mut db, "*keller", p), [tk("hauskeller", Suffix), tk("keller", Exact)]);
    assert_eq!(
        term_set(&mut db, "*keller*", p),
        [tk("hauskeller", Infix), tk("keller", Exact), tk("kellerei", Infix)]
    );
    // The diplomatic vocabulary folds case; case lives in the case forms.
    let d = DIPL;
    assert_eq!(term_set(&mut db, "*keller", d), [tk("hauskeller", Suffix), tk("keller", Exact)]);
    assert_eq!(
        term_set(&mut db, "*eller*", d),
        [tk("hauskeller", Infix), tk("keller", Infix), tk("kellerei", Infix)]
    );
    assert_eq!(seqs(&mut db, "*keller", p), [0]);
    assert_eq!(found(&mut db, "*keller", p).len(), 3);
}

#[test]
fn case_sensitive_suffix_and_infix_keep_only_matching_case_forms() {
    let (_dir, mut db) = single("<p>keller Keller Hauskeller HausKeller</p>");
    let words = matched(&mut db, "*Keller", DIPL_CASE);
    let mut forms: Vec<(String, Vec<String>)> = words[0].terms.tokens[0]
        .iter()
        .map(|t| (t.term.clone(), t.case_forms.clone()))
        .collect();
    forms.sort();
    assert_eq!(
        forms,
        [
            ("hauskeller".to_owned(), vec!["HausKeller".to_owned()]),
            ("keller".to_owned(), vec!["Keller".to_owned()]),
        ]
    );
    let hits: BTreeSet<usize> = found(&mut db, "*Keller", DIPL_CASE).iter().map(|o| o.2).collect();
    assert_eq!(hits, BTreeSet::from([1, 3]));
    let hits: BTreeSet<usize> = found(&mut db, "*eller*", CASE).iter().map(|o| o.2).collect();
    assert_eq!(hits, BTreeSet::from([0, 1, 2, 3]));
    let hits: BTreeSet<usize> = found(&mut db, "*Eller*", DIPL_CASE).iter().map(|o| o.2).collect();
    assert_eq!(hits, BTreeSet::new());
}

#[test]
fn a_phrase_with_a_suffix_first_and_a_prefix_last_token_matches_adjacent_words() {
    let (_dir, mut db) = single(
        "<p>der Hauskeller brief</p><p>der Keller x brief</p><p>Kellerbriefe</p>\
         <p>kellerbrief</p>",
    );
    let p = NORM;
    assert_eq!(seqs(&mut db, "\"*eller brief*\"", p), [0]);
    assert_eq!(found(&mut db, "\"*eller brief*\"", p), [(0, 0, 1, 2, Suffix)]);
}

#[test]
fn a_wildcard_word_under_fuzzy_switches_matches_by_wildcard_only() {
    let (_dir, mut db) = single("<p>keller keler kellar hauskeller</p>");
    let f = FUZZY;
    assert_eq!(term_set(&mut db, "*keller", f), [tk("hauskeller", Suffix), tk("keller", Exact)]);
    assert_eq!(term_set(&mut db, "*kelle*", f), [tk("hauskeller", Infix), tk("keller", Infix)]);
    assert_eq!(term_set(&mut db, "kell*", f), [tk("kellar", Prefix), tk("keller", Prefix)]);
}

#[test]
fn a_wildcard_past_the_term_cap_is_matched_with_an_incomplete_word() {
    let text: Vec<String> = (0..1_002).map(|i| format!("{}zqx", qa(i))).collect();
    let (_dir, mut db) = single(&format!("<p>{}</p>", text.join(" ")));
    for input in ["*zqx*", "*zqx", "qa*"] {
        match run_search_with(&mut db, input, NORM, Instant::now() + BUDGET) {
            SearchOutcome::Matched { words, .. } => {
                assert!(words[0].terms.incomplete(), "{input}");
                assert_eq!(words[0].terms.used, 1_000, "{input}");
            }
            other => panic!("{input}: {other:?}"),
        }
    }
}

#[test]
fn a_typo_tolerant_word_past_the_term_cap_stays_matched() {
    let l = |n: usize| (b'a' + (n % 26) as u8) as char;
    // Within two edits of `abcdefgh`: two substituted letters at the start
    // or at the third and fourth place.
    let mut text: Vec<String> = (0..676)
        .flat_map(|i| {
            [
                format!("{}{}cdefgh", l(i / 26), l(i)),
                format!("ab{}{}efgh", l(i / 26), l(i)),
            ]
        })
        .collect();
    text.push("abcdefgh".to_owned());
    let (_dir, mut db) = single(&format!("<p>{}</p>", text.join(" ")));
    match run_search_with(&mut db, "abcdefgh", FUZZY, Instant::now() + BUDGET) {
        SearchOutcome::Matched { words, .. } => {
            assert!(words[0].terms.incomplete());
            assert_eq!(words[0].rows.len(), 1);
        }
        other => panic!("{other:?}"),
    }
}
