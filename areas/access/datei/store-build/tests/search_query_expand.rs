//! `search_query::expand_word` against built indexes: exact and prefix in
//! both forms, typo tolerance and where it is off, case-sensitive
//! verification, and the term cap.

use datei_store_build::ir::search_query::{
    expand_word, parse, Case, Form, MatchKind, ParseOutcome, SearchError, Switches, Vocabulary, WordTerms, MAX_TERMS,
};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{search_index, IrDb};
use datei_store_build::odd::conflict::ConflictMap;
use tempfile::TempDir;

const TEXT: &str = "<p>Wort wort WORT Worte wortreich ſein sein Sein für fürst fu fv \
     haus Haus kloster konvente bat Bärn Äpfel</p>";

/// One view binding one loaded file with `body`, its index built.
fn indexed(body: &str) -> (TempDir, IrDb) {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    let view = db.ensure_view("view-1").expect("view");
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("a.xml").unwrap(),
            "a.xml",
            ViewFileKind::Tei,
        )
        .expect("register");
    let tei = format!(r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body>{body}</body></text></TEI>"#);
    db.load_source_file(sf, &tei, &ConflictMap::default()).expect("load");
    db.bind_view_file(view, sf, ViewFileKind::Tei, 0).expect("bind");
    db.rebuild_route_map(view).expect("route map");
    search_index::build(&mut db, |_| {}).expect("build");
    (dir, db)
}

fn switches(form: Form, case: Case, fuzzy: bool) -> Switches {
    Switches { form, case, fuzzy }
}

const NORM: Switches = Switches {
    form: Form::Normalized,
    case: Case::Insensitive,
    fuzzy: false,
};
const FUZZY: Switches = Switches { fuzzy: true, ..NORM };
const DIPL: Switches = Switches { form: Form::Diplomatic, ..NORM };

/// The terms of each word of `input`.
fn expand(db: &mut IrDb, input: &str, sw: Switches) -> Vec<WordTerms> {
    db.with_lifecycle_tx(|tx| {
        let conn = tx.conn();
        let profile = IrDb::get_search_profile_in_conn(conn)?;
        let query = match parse(input, sw, &profile) {
            ParseOutcome::Query(q) => q,
            ParseOutcome::Blocked(n) => panic!("blocked: {n:?}"),
        };
        let vocab = Vocabulary::load(conn).expect("load").expect("built");
        Ok(query
            .words
            .iter()
            .map(|w| expand_word(conn, &vocab, w, sw, None).expect("expand").expect("no deadline"))
            .collect())
    })
    .expect("tx")
}

/// The single word's single token's terms as (term, kind, freq), sorted
/// by term.
fn terms(db: &mut IrDb, input: &str, sw: Switches) -> Vec<(String, MatchKind, i64)> {
    let words = expand(db, input, sw);
    assert_eq!(words.len(), 1, "{input}");
    assert_eq!(words[0].tokens.len(), 1, "{input}");
    let mut out: Vec<_> = words[0].tokens[0].iter().map(|t| (t.term.clone(), t.kind, t.freq)).collect();
    out.sort();
    out
}

fn names(db: &mut IrDb, input: &str, sw: Switches) -> Vec<String> {
    terms(db, input, sw).into_iter().map(|t| t.0).collect()
}

use MatchKind::{Approximate, Exact, Prefix};

fn t(term: &str, kind: MatchKind, freq: i64) -> (String, MatchKind, i64) {
    (term.to_string(), kind, freq)
}

#[test]
fn exact_in_both_forms() {
    let (_dir, mut db) = indexed(TEXT);
    assert_eq!(terms(&mut db, "WORT", NORM), [t("wort", Exact, 3)]);
    assert_eq!(terms(&mut db, "ſein", NORM), [t("sein", Exact, 3)]);
    assert_eq!(terms(&mut db, "ſein", DIPL), [t("ſein", Exact, 1)]);
    assert_eq!(terms(&mut db, "SEIN", DIPL), [t("sein", Exact, 2)]);
    assert_eq!(terms(&mut db, "apfel", NORM), [t("apfel", Exact, 1)]);
    assert!(terms(&mut db, "apfel", DIPL).is_empty());
    assert!(terms(&mut db, "fehlt", NORM).is_empty());
}

#[test]
fn prefix_in_both_forms() {
    let (_dir, mut db) = indexed(TEXT);
    assert_eq!(
        terms(&mut db, "wort*", NORM),
        [t("wort", Exact, 3), t("worte", Prefix, 1), t("wortreich", Prefix, 1)]
    );
    assert_eq!(names(&mut db, "se*", NORM), ["sein"]);
    assert_eq!(names(&mut db, "ſe*", NORM), ["sein"]);
    // Diplomatic keeps ſ and s apart.
    assert_eq!(terms(&mut db, "se*", DIPL), [t("sein", Prefix, 2)]);
    assert_eq!(terms(&mut db, "ſe*", DIPL), [t("ſein", Prefix, 1)]);
}

#[test]
fn a_non_ascii_prefix_stops_at_its_range() {
    let (_dir, mut db) = indexed(TEXT);
    assert_eq!(names(&mut db, "fü*", DIPL), ["für", "fürst"]);
    // Normalized: ü is u, so `fu` and `für` share the prefix; `fv` does not.
    assert_eq!(names(&mut db, "fu*", NORM), ["fu", "fur", "furst"]);
}

#[test]
fn typo_tolerance_by_length() {
    let (_dir, mut db) = indexed(TEXT);
    // 4 characters: distance 1.
    assert_eq!(terms(&mut db, "hous", FUZZY), [t("haus", Approximate, 2)]);
    assert!(names(&mut db, "hxux", FUZZY).is_empty());
    // 3 characters: none.
    assert!(names(&mut db, "bax", FUZZY).is_empty());
    // 7 characters: distance 1, not 2.
    assert_eq!(names(&mut db, "klostar", FUZZY), ["kloster"]);
    assert!(names(&mut db, "klastar", FUZZY).is_empty());
    // 8 characters: distance 2.
    assert_eq!(names(&mut db, "kanventa", FUZZY), ["konvente"]);
    assert!(names(&mut db, "kanvxnta", FUZZY).is_empty());
    // The exact term is included and stays exact.
    assert_eq!(terms(&mut db, "haus", FUZZY), [t("haus", Exact, 2)]);
}

#[test]
fn a_letter_with_diacritics_is_one_character() {
    let (_dir, mut db) = indexed(TEXT);
    // `Ba\u{308}re` is 5 code points typed, 4 characters: tolerant.
    assert_eq!(names(&mut db, "Ba\u{308}re", FUZZY), ["barn"]);
    // `Ba\u{308}x` is 3 characters: not tolerant, though 4 code points.
    assert!(names(&mut db, "Ba\u{308}x", FUZZY).is_empty());
}

#[test]
fn a_transposition_is_one_edit() {
    let (_dir, mut db) = indexed(TEXT);
    assert_eq!(names(&mut db, "hasu", FUZZY), ["haus"]);
}

#[test]
fn typo_tolerance_off_where_ineffective_and_in_phrases() {
    let (_dir, mut db) = indexed(TEXT);
    let sensitive = switches(Form::Normalized, Case::Sensitive, true);
    assert!(names(&mut db, "hous", sensitive).is_empty());
    let diplomatic = switches(Form::Diplomatic, Case::Insensitive, true);
    assert!(names(&mut db, "hous", diplomatic).is_empty());

    let phrase = expand(&mut db, r#""hous wort""#, FUZZY);
    assert!(phrase[0].tokens[0].is_empty());
    assert_eq!(phrase[0].tokens[1][0].term, "wort");
}

#[test]
fn case_sensitive_exact_in_both_forms() {
    let (_dir, mut db) = indexed(TEXT);
    let norm = switches(Form::Normalized, Case::Sensitive, false);
    let dipl = switches(Form::Diplomatic, Case::Sensitive, false);
    assert_eq!(terms(&mut db, "WORT", norm), [t("wort", Exact, 3)]);
    assert!(names(&mut db, "WoRt", norm).is_empty());
    // Normalized keeps case but removes marks.
    assert_eq!(names(&mut db, "Apfel", norm), ["apfel"]);
    assert!(names(&mut db, "apfel", norm).is_empty());
    assert_eq!(names(&mut db, "Sein", dipl), ["sein"]);
    assert!(names(&mut db, "SEIN", dipl).is_empty());
    assert!(names(&mut db, "Apfel", dipl).is_empty());
}

#[test]
fn case_sensitive_prefix_in_both_forms() {
    let (_dir, mut db) = indexed(TEXT);
    let norm = switches(Form::Normalized, Case::Sensitive, false);
    let dipl = switches(Form::Diplomatic, Case::Sensitive, false);
    // `wortreich` occurs only lowercase.
    assert_eq!(names(&mut db, "Wor*", norm), ["wort", "worte"]);
    assert_eq!(names(&mut db, "Wor*", dipl), ["wort", "worte"]);
    assert_eq!(names(&mut db, "wor*", norm), ["wort", "wortreich"]);
    assert_eq!(names(&mut db, "Ap*", norm), ["apfel"]);
    assert!(names(&mut db, "Ap*", dipl).is_empty());
    assert_eq!(names(&mut db, "Äp*", dipl), ["äpfel"]);
    assert_eq!(names(&mut db, "Se*", dipl), ["sein"]);
    assert!(names(&mut db, "ſE*", dipl).is_empty());
}

#[test]
fn a_phrase_expands_exactly_with_a_prefix_last_token() {
    let (_dir, mut db) = indexed(TEXT);
    // A word that splits into tokens, with a trailing `*`.
    let words = expand(&mut db, "fu-wor*", NORM);
    assert_eq!(words.len(), 1);
    let tokens: Vec<Vec<&str>> = words[0]
        .tokens
        .iter()
        .map(|ts| ts.iter().map(|t| t.term.as_str()).collect())
        .collect();
    assert_eq!(tokens, [vec!["fu"], vec!["wort", "worte", "wortreich"]]);
}

/// `qa` followed by `i` in three base-26 letters.
fn word(i: usize) -> String {
    let l = |n: usize| (b'a' + (n % 26) as u8) as char;
    format!("qa{}{}{}", l(i / 676), l(i / 26), l(i))
}

#[test]
fn the_cap_keeps_the_most_frequent_then_alphabetical_terms() {
    let n = MAX_TERMS + 2;
    let mut text: Vec<String> = (0..n).map(word).collect();
    // The two alphabetically last terms occur twice.
    text.push(word(n - 1));
    text.push(word(n - 2));
    let (_dir, mut db) = indexed(&format!("<p>{}</p>", text.join(" ")));

    let words = expand(&mut db, "qa*", NORM);
    let w = &words[0];
    assert_eq!((w.matched, w.used), (n, MAX_TERMS));
    assert!(w.incomplete());
    let kept: Vec<&str> = w.tokens[0].iter().map(|t| t.term.as_str()).collect();
    assert_eq!(kept.len(), MAX_TERMS);
    assert_eq!(kept[..3], [word(n - 2), word(n - 1), word(0)]);
    assert_eq!(kept[MAX_TERMS - 1], word(MAX_TERMS - 3));
    assert!(!kept.contains(&word(MAX_TERMS - 2).as_str()));
    assert!(!kept.contains(&word(MAX_TERMS - 1).as_str()));

    let words = expand(&mut db, "qaa*", NORM);
    assert_eq!((words[0].matched, words[0].used), (676, 676));
    assert!(!words[0].incomplete());

    // A phrase reports the token the cap applies to, not a sum.
    let words = expand(&mut db, &format!("\"{} qa*\"", word(0)), NORM);
    assert_eq!((words[0].matched, words[0].used), (n, MAX_TERMS));
}

#[test]
fn no_index_is_no_vocabulary_and_a_corrupt_term_set_is_an_error() {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    db.with_lifecycle_tx(|tx| {
        assert!(Vocabulary::load(tx.conn()).expect("load").is_none());
        tx.conn()
            .execute("INSERT INTO search_fst (id, bytes) VALUES (1, x'00010203')", [])?;
        let err = Vocabulary::load(tx.conn()).expect_err("corrupt");
        assert!(matches!(err, SearchError::CorruptTermSet(_)), "{err:?}");
        Ok(())
    })
    .expect("tx");
}
