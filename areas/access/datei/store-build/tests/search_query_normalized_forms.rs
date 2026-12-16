//! Queries read the token sequence of the form they search: normalized
//! (case-insensitive, fuzzy, case-sensitive) against the sequence a value
//! place's attribute gives, diplomatic against the source
//! sequence; phrases are adjacent in the searched sequence; a hit is placed
//! and marked by the spans of that sequence.

use std::time::Instant;

use datei_store_build::ir::search_query::{
    expand_word, landing_marks, match_words, occurrences, parse, Case, Form, LandingQuery, MatchOutcome, MatchedRow,
    ParseOutcome, Switches, Vocabulary, BUDGET,
};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{search_index, IrDb, ViewId};
use datei_store_build::odd::conflict::ConflictMap;
use datei_store_build_testing::support;
use tempfile::TempDir;

const NORM: Switches = Switches {
    form: Form::Normalized,
    case: Case::Insensitive,
    fuzzy: false,
};
const FUZZY: Switches = Switches { fuzzy: true, ..NORM };
const NORM_CASE: Switches = Switches { case: Case::Sensitive, ..NORM };
const DIPL: Switches = Switches { form: Form::Diplomatic, ..NORM };

/// The TEI default declaration with a value place `w/@norm`, which gives the
/// normalized form by `@norm`.
fn declaration() -> Vec<datei_store_build::config::realisation::Realisation> {
    let mut list = datei_store_build::processing::realisation::tei_default_declaration().to_vec();
    list.push(
        serde_json::from_str(r#"{"name":"spelling","places":[{"element":"w","attribute":"norm"}]}"#)
            .expect("realisation"),
    );
    list
}

/// One view of one file with `body`, indexed under [`declaration`]; chunked at
/// `pb` when `split_at_pb`.
fn indexed(body: &str, split_at_pb: bool) -> (TempDir, IrDb, ViewId) {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    db.with_lifecycle_tx(|tx| IrDb::set_realisations_in_conn(tx.conn(), &declaration()))
        .expect("realisations");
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
    if split_at_pb {
        db.with_lifecycle_tx(|tx| {
            for (key, value) in [("mode", "per_element"), ("split_element", "pb")] {
                tx.conn().execute(
                    "INSERT INTO view_config (view_id, key, value) VALUES (?1, ?2, ?3)",
                    rusqlite::params![view.0, format!("split_config.{}.{key}", sf.0), value],
                )?;
            }
            Ok(())
        })
        .expect("split");
    }
    db.rebuild_route_map(view).expect("route map");
    db.materialise_layer_b_identity(view).expect("layer b");
    search_index::build(&mut db, |_| {}).expect("build");
    (dir, db, view)
}

/// The matched rows and the (first, last) token positions of the
/// occurrences of the single word of `input`.
fn found(db: &mut IrDb, input: &str, sw: Switches) -> (Vec<MatchedRow>, Vec<(usize, usize)>) {
    db.with_lifecycle_tx(|tx| {
        let conn = tx.conn();
        let profile = IrDb::get_search_profile_in_conn(conn).expect("profile");
        let query = match parse(input, sw, &profile) {
            ParseOutcome::Query(q) => q,
            ParseOutcome::Blocked(n) => panic!("blocked: {n:?}"),
        };
        let vocab = Vocabulary::load(conn).expect("load").expect("built");
        let words: Vec<_> = query
            .words
            .iter()
            .map(|w| expand_word(conn, &vocab, w, sw, None).expect("expand").expect("no deadline"))
            .collect();
        let outcome = match_words(conn, sw.form, words, None, None, Instant::now() + BUDGET).expect("match");
        let MatchOutcome::Matched(mut words) = outcome else {
            panic!("too broad: {input}");
        };
        assert_eq!(words.len(), 1);
        let word = words.remove(0);
        let ids: Vec<i64> = word.rows.iter().map(|r| r.row_id).collect();
        let at = occurrences(conn, sw.form, &word.terms, &ids)
            .expect("occurrences")
            .iter()
            .map(|o| (o.first, o.last))
            .collect();
        Ok((word.rows, at))
    })
    .expect("tx")
}

fn at(db: &mut IrDb, input: &str, sw: Switches) -> Vec<(usize, usize)> {
    found(db, input, sw).1
}

/// Source tokens: naturwissen schaften sind vnd vnd und.
/// Normalized tokens: Naturwissenschaften sind und Und und.
const BODY: &str = "<p><w norm=\"Naturwissenschaften\">Naturwissen-</w><lb/><anchor/>\
                    <w norm=\"\">schaften</w> <w>sind</w> <w norm=\"und\">vnd</w> \
                    <w norm=\"Und\">vnd</w> <w>und</w></p>";

#[test]
fn normalized_finds_the_value_and_the_unsubstituted_word() {
    let (_dir, mut db, _) = indexed(BODY, false);
    assert_eq!(at(&mut db, "naturwissenschaften", NORM), [(0, 0)]);
    assert_eq!(at(&mut db, "und", NORM), [(2, 2), (3, 3), (4, 4)]);
    assert_eq!(at(&mut db, "sind", NORM), [(1, 1)]);
}

#[test]
fn normalized_fuzzy_finds_a_value_one_edit_away() {
    let (_dir, mut db, _) = indexed(BODY, false);
    assert_eq!(at(&mut db, "naturwissenschaftn", FUZZY), [(0, 0)]);
}

#[test]
fn normalized_case_sensitive_matches_the_case_of_the_value() {
    let (_dir, mut db, _) = indexed(BODY, false);
    assert_eq!(at(&mut db, "Und", NORM_CASE), [(3, 3)]);
    assert_eq!(at(&mut db, "und", NORM_CASE), [(2, 2), (4, 4)]);
    assert_eq!(at(&mut db, "Naturwissenschaften", NORM_CASE), [(0, 0)]);
}

#[test]
fn diplomatic_finds_the_source_words() {
    let (_dir, mut db, _) = indexed(BODY, false);
    assert_eq!(at(&mut db, "vnd", DIPL), [(3, 3), (4, 4)]);
    assert_eq!(at(&mut db, "und", DIPL), [(5, 5)]);
    assert_eq!(at(&mut db, "naturwissen", DIPL), [(0, 0)]);
    assert_eq!(at(&mut db, "schaften", DIPL), [(1, 1)]);
}

#[test]
fn a_phrase_is_adjacent_in_the_sequence_searched() {
    let (_dir, mut db, _) = indexed(BODY, false);
    assert_eq!(at(&mut db, "\"naturwissenschaften sind\"", NORM), [(0, 1)]);
    assert_eq!(at(&mut db, "\"naturwissen schaften\"", DIPL), [(0, 1)]);
    assert_eq!(at(&mut db, "\"sind und\"", NORM), [(1, 2)]);
    assert_eq!(at(&mut db, "\"sind vnd\"", DIPL), [(2, 3)]);
}

#[test]
fn a_word_split_across_a_pb_is_placed_in_the_first_halfs_unit() {
    let body = "<p><w norm=\"Ganz\">Ga-</w><pb n=\"2\" break=\"no\"/><w norm=\"\">nz</w> \
                <w>ende</w></p>";
    let (_dir, mut db, _) = indexed(body, true);
    let (rows, at) = found(&mut db, "ganz", NORM);
    assert_eq!(at, [(0, 0)]);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].unit, 0);
}

#[test]
fn a_normalized_hit_is_marked_on_the_source_text_it_covers() {
    let (_dir, mut db, view) = indexed(BODY, false);
    let marked = db
        .with_lifecycle_tx(|tx| {
            let conn = tx.conn();
            let profile = IrDb::get_search_profile_in_conn(conn).expect("profile");
            let vocab = Vocabulary::load(conn).expect("load").expect("built");
            let found = landing_marks(
                conn,
                &vocab,
                &profile,
                &support::default_render(conn, view),
                &LandingQuery {
                    input: "naturwissenschaften",
                    switches: NORM,
                    view,
                    position: 0,
                    hit: None,
                    filter: None,
                },
                Instant::now() + BUDGET,
            )
            .expect("landing")
            .expect("marks");
            let mut texts = Vec::new();
            for o in &found.occurrences {
                for r in &o.ranges {
                    let text: String =
                        conn.query_row("SELECT text_value FROM nodes WHERE id = ?1", [r.node], |row| row.get(0))?;
                    texts.push(text.chars().skip(r.start).take(r.end - r.start).collect::<String>());
                }
            }
            Ok(texts)
        })
        .expect("tx");
    assert_eq!(marked, ["Naturwissen-"]);
}

/// The ranges `landing_marks` gives for `input` in `view`, each as the node's
/// text and the characters marked.
fn landing_ranges(db: &mut IrDb, view: ViewId, input: &str, sw: Switches) -> Vec<(String, usize, usize)> {
    db.with_lifecycle_tx(|tx| {
        let conn = tx.conn();
        let profile = IrDb::get_search_profile_in_conn(conn).expect("profile");
        let vocab = Vocabulary::load(conn).expect("load").expect("built");
        let found = landing_marks(
            conn,
            &vocab,
            &profile,
            &support::default_render(conn, view),
            &LandingQuery {
                input,
                switches: sw,
                view,
                position: 0,
                hit: None,
                filter: None,
            },
            Instant::now() + BUDGET,
        )
        .expect("landing")
        .expect("marks");
        let mut out = Vec::new();
        for o in &found.occurrences {
            for r in &o.ranges {
                let text: String =
                    conn.query_row("SELECT text_value FROM nodes WHERE id = ?1", [r.node], |row| row.get(0))?;
                out.push((text, r.start, r.end));
            }
        }
        Ok(out)
    })
    .expect("tx")
}

fn rule_the_view(db: &mut IrDb, view: ViewId) {
    db.with_lifecycle_tx(|tx| {
        IrDb::set_realisations_in_conn(
            tx.conn(),
            &serde_json::from_str::<Vec<datei_store_build::config::realisation::Realisation>>(
                r#"[{"name":"spelling","places":[{"element":"w","attribute":"norm"}]}]"#,
            )
            .expect("realisations"),
        )?;
        datei_store_build::ir::view_config::set::<String>(
            tx,
            view,
            &datei_store_build::ir::view_config::ViewConfigKey::ViewRealisation,
            &r#"{"spelling":{"level":"norm","substitute":true}}"#.to_string(),
        )
    })
    .expect("rule");
}

#[test]
fn a_hit_in_a_ruled_view_is_marked_over_the_substituted_value() {
    let (_dir, mut db, view) = indexed(BODY, false);
    rule_the_view(&mut db, view);
    assert_eq!(
        landing_ranges(&mut db, view, "naturwissenschaften", NORM),
        [("Naturwissen-".to_string(), 0, "Naturwissenschaften".chars().count())]
    );
    assert_eq!(
        landing_ranges(&mut db, view, "und", NORM),
        [
            ("vnd".to_string(), 0, 3),
            ("vnd".to_string(), 0, 3),
            ("und".to_string(), 0, 3)
        ]
    );
}

#[test]
fn a_diplomatic_hit_on_a_word_the_view_renders_from_an_attribute_marks_the_value() {
    let (_dir, mut db, view) = indexed(BODY, false);
    rule_the_view(&mut db, view);
    assert_eq!(
        landing_ranges(&mut db, view, "vnd", DIPL),
        [("vnd".to_string(), 0, 3), ("vnd".to_string(), 0, 3)]
    );
}

#[test]
fn test_value_normalized_search_finds_the_value_and_the_source_word_diplomatic_only_the_source() {
    let (_d, mut db, _v) = indexed("<p><w norm=\"Zeit\">Zeyt</w></p>", false);
    // The normalized sequence is position 0, the source sequence follows it.
    assert_eq!(at(&mut db, "Zeit", NORM), [(0, 0)]);
    assert_eq!(at(&mut db, "Zeyt", NORM), [(1, 1)]);
    assert_eq!(at(&mut db, "Zeit", NORM_CASE), [(0, 0)]);
    assert_eq!(at(&mut db, "Zeyt", NORM_CASE), [(1, 1)]);
    assert!(at(&mut db, "zeyt", NORM_CASE).is_empty(), "case sensitive");
    assert_eq!(at(&mut db, "Zeyt", DIPL), [(0, 0)]);
    assert!(at(&mut db, "Zeit", DIPL).is_empty());
}

#[test]
fn test_choice_sic_corr_normalized_search_finds_both_diplomatic_only_the_sic() {
    let (_d, mut db, _v) = indexed("<p>a <choice><sic>Zeyt</sic><corr>Zeit</corr></choice> b</p>", false);
    assert_eq!(at(&mut db, "Zeit", NORM), [(1, 1)]);
    assert_eq!(at(&mut db, "Zeyt", NORM), [(4, 4)]);
    assert_eq!(at(&mut db, "Zeyt", DIPL), [(1, 1)]);
    assert!(at(&mut db, "Zeit", DIPL).is_empty());
}

#[test]
fn test_word_in_both_sequences_is_one_occurrence() {
    let (_d, mut db, _v) = indexed("<p><w norm=\"Zeit\">Zeyt</w> und</p>", false);
    let (rows, found) = found(&mut db, "und", NORM);
    assert_eq!(rows.len(), 1);
    assert_eq!(found, [(1, 1)], "the normalized sequence's, not also the source's");
}

#[test]
fn test_phrase_in_both_sequences_is_one_occurrence() {
    let (_d, mut db, _v) = indexed("<p>a <w norm=\"Zeit\">Zeyt</w> b c</p>", false);
    assert_eq!(at(&mut db, "\"b c\"", NORM), [(2, 3)]);
    // A phrase only the source sequence has.
    assert_eq!(at(&mut db, "\"a zeyt\"", NORM), [(4, 5)]);
    assert_eq!(at(&mut db, "\"a zeit\"", NORM), [(0, 1)]);
}

/// The first row's last token crosses the second `pb` into the next unit. Its
/// normalized sequence is `ein ding ganz`; its source sequence, `a ganz`,
/// follows it at positions 3 and 4.
const SPLIT_VALUE: &str = "<pb n=\"1\"/><p><w norm=\"Ein Ding\">a</w> Ga-<pb n=\"2\" break=\"no\"/>nz</p>";

#[test]
fn test_crossing_row_a_normalized_value_hit_before_the_last_token_does_not_end_the_row() {
    let (_d, mut db, _v) = indexed(SPLIT_VALUE, true);
    let (rows, hit) = found(&mut db, "ding", NORM);
    assert_eq!(hit, [(1, 1)]);
    assert_eq!(rows.len(), 1);
    assert_ne!(rows[0].unit, rows[0].last_unit);
    assert!(!rows[0].match_ends_row && !rows[0].crosses());
}

#[test]
fn test_crossing_row_a_normalized_hit_on_the_last_token_ends_the_row() {
    let (_d, mut db, _v) = indexed(SPLIT_VALUE, true);
    let (rows, hit) = found(&mut db, "ganz", NORM);
    assert_eq!(hit, [(2, 2)], "the source sequence's `ganz` covers the same text");
    assert!(rows[0].match_ends_row && rows[0].crosses());
}

#[test]
fn test_crossing_row_a_source_only_hit_in_normalized_search_ends_the_row_by_the_source_sequence() {
    let (_d, mut db, _v) = indexed(SPLIT_VALUE, true);
    let (rows, hit) = found(&mut db, "a", NORM);
    assert_eq!(hit, [(3, 3)], "`a` is in the source sequence only");
    assert!(
        !rows[0].match_ends_row && !rows[0].crosses(),
        "it is not the source sequence's last token"
    );
    let (rows, hit) = found(&mut db, "a", DIPL);
    assert_eq!(hit, [(0, 0)]);
    assert!(!rows[0].match_ends_row);
    let (rows, hit) = found(&mut db, "ganz", DIPL);
    assert_eq!(hit, [(1, 1)]);
    assert!(rows[0].match_ends_row && rows[0].crosses());
}

#[test]
fn test_crossing_row_hits_are_marked_on_the_text_of_their_sequence() {
    let (_d, mut db, view) = indexed(SPLIT_VALUE, true);
    assert_eq!(
        landing_ranges(&mut db, view, "ding", NORM),
        [("a".to_string(), 0, 1)],
        "the value stands for the text it replaces"
    );
    assert_eq!(landing_ranges(&mut db, view, "a", NORM), [("a".to_string(), 0, 1)]);
}

#[test]
fn a_phrase_found_in_both_sequences_over_one_text_counts_once() {
    let (_dir, mut db, view) = indexed("<p><w norm=\"so wol\">so wol</w></p>", false);
    assert_eq!(at(&mut db, "\"so wol\"", NORM), [(0, 1)]);
    assert_eq!(
        landing_ranges(&mut db, view, "\"so wol\"", NORM),
        [("so wol".to_string(), 0, 6)]
    );
}
