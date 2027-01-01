//! Snippets of the entries `search_query::results` shows: source characters
//! and their marks whatever the query form (`ſ`, NFD), gaps (a joining and a
//! non-joining line break), cuts, several places in one snippet (merged,
//! joined, capped, in display order), element snippets and their fallback to
//! context, readings, omitted text, right-to-left script, language,
//! the unit listing and "Other passages", the entry's link target, and snippets off.

use std::time::Instant;

use datei_store_build::ir::search_query::{
    results, search, Case, Entry, Form, Listing, Mark, SearchOutcome, Snippet, Switches, Vocabulary, BUDGET,
    OVERVIEW_ENTRIES, UNITS,
};
use datei_store_build::ir::search_strings::{ReadingLabel, ReadingRole};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{search_index, IrDb, ViewId};
use datei_store_build::odd::conflict::ConflictMap;
use datei_store_build_testing::support;
use support::Shown;
use tempfile::TempDir;

const NORM: Switches = Switches {
    form: Form::Normalized,
    case: Case::Insensitive,
    fuzzy: false,
};

/// One view, chunked per file, over `files` (TEI bodies), indexed, with
/// `sets` as its `search.result_sets`.
fn indexed(files: &[&str], sets: &str) -> (TempDir, IrDb) {
    let files: Vec<(&str, i32)> = files.iter().zip(0..).map(|(&f, i)| (f, i)).collect();
    let (dir, mut db, view) = bound(&files);
    finish(&mut db, view, sets);
    (dir, db)
}

/// One view of one unit over all `files` (TEI bodies, each with its
/// `sort_index` in the view), indexed.
fn whole_view(files: &[(&str, i32)]) -> (TempDir, IrDb) {
    let (dir, mut db, view) = bound(files);
    db.with_lifecycle_tx(|tx| {
        tx.conn().execute(
            "UPDATE view_config SET value = 'none' \
             WHERE view_id = ?1 AND key = 'view.chunking'",
            [view.0],
        )?;
        Ok(())
    })
    .expect("whole");
    finish(&mut db, view, NO_SETS);
    (dir, db)
}

fn indexed_by_default(files: &[&str]) -> (TempDir, IrDb) {
    let files: Vec<(&str, i32)> = files.iter().zip(0..).map(|(&f, i)| (f, i)).collect();
    let (dir, mut db) = opened();
    let view = bind(&mut db, &files);
    finish(&mut db, view, NO_SETS);
    (dir, db)
}

fn opened() -> (TempDir, IrDb) {
    let dir = TempDir::new().expect("tempdir");
    let db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    (dir, db)
}

/// A view with `files` (TEI bodies, each with its `sort_index`) loaded
/// and bound, the forms of a `choice` declared as readings.
fn bound(files: &[(&str, i32)]) -> (TempDir, IrDb, ViewId) {
    let (dir, mut db) = opened();
    db.with_lifecycle_tx(|tx| support::choices_as_readings(tx.conn()))
        .expect("choice readings");
    let view = bind(&mut db, files);
    (dir, db, view)
}

fn bind(db: &mut IrDb, files: &[(&str, i32)]) -> ViewId {
    let view = db.ensure_view("Edition").expect("view");
    for (i, (body, sort_index)) in files.iter().enumerate() {
        let path = format!("{i}.xml");
        let sf = db
            .register_source_file(
                &datei_store_build::files::LogicalPath::new(&path).unwrap(),
                &path,
                ViewFileKind::Tei,
            )
            .expect("register");
        let tei =
            format!(r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body>{body}</body></text></TEI>"#);
        db.load_source_file(sf, &tei, &ConflictMap::default()).expect("load");
        db.bind_view_file(view, sf, ViewFileKind::Tei, *sort_index).expect("bind");
    }
    view
}

/// Builds the route map and the search index of `view`, with `sets` as its
/// `search.result_sets`.
fn finish(db: &mut IrDb, view: ViewId, sets: &str) {
    db.rebuild_route_map(view).expect("route map");
    db.materialise_layer_b_identity(view).expect("layer b");
    search_index::build(db, |_| {}).expect("build");
    db.with_lifecycle_tx(|tx| {
        tx.conn().execute(
            "INSERT INTO view_config (view_id, key, value) VALUES (?1, 'search.result_sets', ?2)",
            rusqlite::params![view.0, sets],
        )?;
        Ok(())
    })
    .expect("sets");
}

/// The entries of set `id` in the overview; empty when the set is not
/// listed.
fn entries_with(db: &mut IrDb, input: &str, switches: Switches, id: &str) -> Vec<Entry> {
    db.with_lifecycle_tx(|tx| {
        let conn = tx.conn();
        let profile = IrDb::get_search_profile_in_conn(conn).expect("profile");
        let vocab = Vocabulary::load(conn).expect("load").expect("built");
        let deadline = Instant::now() + BUDGET;
        let words = match search(conn, &vocab, &profile, input, switches, None, None, deadline).expect("search") {
            SearchOutcome::Matched { words, .. } => words,
            other => panic!("{input}: {other:?}"),
        };
        let r = results(conn, switches.form, &words, Listing::Overview, None, deadline)
            .expect("results")
            .expect("within the budget");
        Ok(r.views
            .iter()
            .flat_map(|v| &v.listings)
            .find(|s| s.id == id)
            .map(|s| s.shown().into_iter().cloned().collect::<Vec<_>>())
            .unwrap_or_default())
    })
    .expect("tx")
}

fn entries(db: &mut IrDb, input: &str, id: &str) -> Vec<Entry> {
    entries_with(db, input, NORM, id)
}

/// A snippet's text with each mark in `«…»`.
fn marked(s: &Snippet) -> String {
    let mut out = String::new();
    for (i, c) in s.text.chars().enumerate() {
        if s.marks.iter().any(|m| m.start == i) {
            out.push('«');
        }
        out.push(c);
        if s.marks.iter().any(|m| m.end == i + 1) {
            out.push('»');
        }
    }
    out
}

/// Per entry, its snippet as [`marked`] text.
fn texts(entries: &[Entry]) -> Vec<String> {
    entries.iter().map(|e| marked(e.snippet.as_ref().expect("a snippet"))).collect()
}

/// The snippet of the only entry of set `id`.
fn only(db: &mut IrDb, input: &str, id: &str) -> Snippet {
    let mut found = entries(db, input, id);
    assert_eq!(found.len(), 1, "{input}");
    found.remove(0).snippet.expect("a snippet")
}

const NO_SETS: &str = "[]";

#[test]
fn a_hit_in_normalized_form_marks_the_source_characters() {
    let (_dir, mut db) = indexed(&["<p>Der Haſe lief</p>", "<p>Das Ma\u{0308}dchen lacht</p>"], NO_SETS);
    assert_eq!(texts(&entries(&mut db, "hase", "units")), ["Der «Haſe» lief"]);
    let nfd = only(&mut db, "madchen", "units");
    assert_eq!(nfd.text, "Das Ma\u{0308}dchen lacht");
    assert_eq!(
        nfd.marks,
        [Mark { start: 4, end: 12, approximate: false }],
        "the combining mark is marked too"
    );
    let dipl = Switches { form: Form::Diplomatic, ..NORM };
    assert_eq!(texts(&entries_with(&mut db, "haſe", dipl, "units")), ["Der «Haſe» lief"]);
}

const VERSES: &str = r#"[{"id":"verses","name":"Verses","element":"ab","line_break":" / "}]"#;

#[test]
fn a_joining_line_break_joins_and_a_non_joining_one_shows_the_separator() {
    let (_dir, mut db) = indexed(
        &[r#"<ab>a la tier-<lb break="no"/>ra
             <lb/>y el çielo</ab>"#],
        VERSES,
    );
    assert_eq!(texts(&entries(&mut db, "tierra", "verses")), ["a la «tierra» / y el çielo"]);
    // The unit listing shows a space.
    let (_dir, mut db) = indexed(
        &[r#"<ab>a la tier-<lb break="no"/>ra
             <lb/>y el çielo</ab>"#],
        NO_SETS,
    );
    assert_eq!(texts(&entries(&mut db, "tierra", "units")), ["a la «tierra» y el çielo"]);
}

#[test]
fn a_line_break_shows_only_in_the_reading_that_holds_it() {
    let (_dir, mut db) = indexed(
        &[r#"<ab>alpha <choice><sic>beta<lb/>gamma</sic><corr>delta</corr></choice> omega</ab>"#],
        VERSES,
    );
    // Each place shows its own reading, the places joined by `…`.
    assert_eq!(
        texts(&entries(&mut db, "omega", "verses")),
        ["alpha beta / gamma «omega» … alpha delta «omega»"]
    );
}

#[test]
fn a_cut_context_shows_an_ellipsis_at_both_ends() {
    let sets = r#"[{"id":"paras","name":"Paras","element":"p",
        "snippets":{"mode":"context","tokens":2}}]"#;
    let (_dir, mut db) = indexed(&["<p>a b c d e f g</p>"], sets);
    assert_eq!(texts(&entries(&mut db, "d", "paras")), ["… b c «d» e f …"]);
    assert_eq!(texts(&entries(&mut db, "a", "paras")), ["«a» b c …"]);
    assert_eq!(texts(&entries(&mut db, "g", "paras")), ["… e f «g»"]);
}

#[test]
fn an_element_snippet_shows_the_entity_within_its_maximum() {
    let sets = r#"[{"id":"persons","name":"Persons","element":"persName",
        "snippets":{"mode":"element","max_chars":20}}]"#;
    let (_dir, mut db) = indexed(
        &[r#"<p>one two three four five six seven eight nine ten
             <persName>Gottfried Keller</persName> eleven</p>"#],
        sets,
    );
    assert_eq!(texts(&entries(&mut db, "keller", "persons")), ["Gottfried «Keller»"]);
}

#[test]
fn an_element_snippet_too_long_falls_back_to_context() {
    let sets = r#"[{"id":"persons","name":"Persons","element":"persName",
        "snippets":{"mode":"element","max_chars":10}}]"#;
    let (_dir, mut db) = indexed(
        &[r#"<p>one two three four five six seven eight nine ten
             <persName>Gottfried Keller</persName> eleven</p>"#],
        sets,
    );
    assert_eq!(
        texts(&entries(&mut db, "keller", "persons")),
        ["… four five six seven eight nine ten Gottfried «Keller» eleven"]
    );
}

#[test]
fn an_element_snippet_needs_the_occurrence_entirely_inside_the_entity() {
    let sets = r#"[{"id":"initials","name":"Initials","element":"seg",
        "snippets":{"mode":"element","max_chars":300}}]"#;
    let (_dir, mut db) = indexed(
        &[r#"<l>a1 a2 a3 a4 a5 a6 a7 a8 a9 <seg>I</seg>st zwiuel b1 b2 b3 b4 b5 b6 b7 b8 b9</l>"#],
        sets,
    );
    // Context with 8 tokens, not the initial alone.
    assert_eq!(
        texts(&entries(&mut db, "ist", "initials")),
        ["… a2 a3 a4 a5 a6 a7 a8 a9 «Ist» zwiuel b1 b2 b3 b4 b5 b6 b7 …"]
    );
}

const LETTERS: &str = r#"[{"id":"letters","name":"Letters","element":"div",
    "snippets":{"mode":"element","max_chars":300}}]"#;

#[test]
fn an_element_snippet_needs_the_entity_in_one_string() {
    // Two strings: context with 8 tokens, not the first string's text in
    // the entity.
    let (_dir, mut db) = indexed(&[r#"<div><p>rot c1 c2 c3 c4 c5 c6 c7 c8 c9</p><p>blau</p></div>"#], LETTERS);
    assert_eq!(texts(&entries(&mut db, "rot", "letters")), ["«rot» c1 c2 c3 c4 c5 c6 c7 c8 …"]);
    // One string: the element snippet.
    let (_dir, mut db) = indexed(
        &[r#"<p>vor</p><div><p>rot c1 c2 c3 c4 c5 c6 c7 c8 c9</p></div><p>nach</p>"#],
        LETTERS,
    );
    assert_eq!(texts(&entries(&mut db, "rot", "letters")), ["«rot» c1 c2 c3 c4 c5 c6 c7 c8 c9"]);
}

#[test]
fn a_hit_in_reading_two_shows_reading_two() {
    let (_dir, mut db) = indexed(
        &[r##"<p>Er <choice><sic>gieng</sic><corr wit="#B">ging</corr></choice> heim</p>"##],
        NO_SETS,
    );
    let found = entries(&mut db, "ging", "units");
    assert_eq!(texts(&found), ["Er «ging» heim"]);
    assert_eq!(
        found[0].readings,
        [ReadingLabel {
            element: "corr".into(),
            role: ReadingRole::Reading,
            wit: Some("#B".into()),
        }]
    );
    let first = entries(&mut db, "gieng", "units");
    assert_eq!(texts(&first), ["Er «gieng» heim"]);
    assert_eq!(first[0].readings[0].element, "sic");
}

#[test]
fn an_omitted_note_never_appears() {
    let (_dir, mut db) = indexed(&[r#"<p>Wort<note>Anmerkung hier</note> danach</p>"#], NO_SETS);
    assert_eq!(texts(&entries(&mut db, "danach", "units")), ["Wort «danach»"]);
}

const FUZZY: Switches = Switches { fuzzy: true, ..NORM };

#[test]
fn exact_places_are_chosen_before_approximate_ones() {
    // Four places: the three exact ones are shown, the approximate one,
    // first in the document, is not.
    let (_dir, mut db) = indexed(&["<p>Hause</p><p>Haus</p><p>Haus</p><p>Haus</p>"], NO_SETS);
    assert_eq!(
        texts(&entries_with(&mut db, "haus", FUZZY, "units")),
        ["«Haus» … «Haus» … «Haus»"]
    );
}

#[test]
fn several_words_are_each_shown_before_one_repeats() {
    let (_dir, mut db) = indexed(&["<p>rot</p><p>rot</p><p>rot</p><p>rot</p><p>blau</p>"], NO_SETS);
    assert_eq!(texts(&entries(&mut db, "rot blau", "units")), ["«rot» … «rot» … «blau»"]);
}

#[test]
fn a_hebrew_snippet_keeps_logical_order() {
    let (_dir, mut db) = indexed(&[r#"<p xml:lang="he">בראשית ברא אלהים</p>"#], NO_SETS);
    let found = only(&mut db, "ברא", "units");
    assert_eq!(found.text, "בראשית ברא אלהים");
    assert_eq!(found.marks, [Mark { start: 7, end: 10, approximate: false }]);
    assert_eq!(found.lang.as_deref(), Some("he"));
}

#[test]
fn the_language_is_the_nearest_xml_lang() {
    let (_dir, mut db) = indexed(
        &[r#"<p xml:lang="la">verbum <foreign xml:lang="grc">λόγος</foreign></p><p>ohne</p>"#],
        NO_SETS,
    );
    let lang = |db: &mut IrDb, q: &str| only(db, q, "units").lang;
    assert_eq!(lang(&mut db, "verbum").as_deref(), Some("la"));
    assert_eq!(lang(&mut db, "λογος").as_deref(), Some("grc"));
    assert_eq!(lang(&mut db, "ohne"), None);
    let (_dir, mut db) = indexed(
        &[r#"<p xml:lang="la">verbum <foreign xml:lang="">nescio</foreign></p>"#],
        NO_SETS,
    );
    assert_eq!(lang(&mut db, "nescio"), None, "an empty xml:lang names none");
}

#[test]
fn units_and_other_passages_show_context() {
    let sets = r#"[{"id":"persons","name":"Persons","element":"persName",
        "snippets":{"mode":"element","max_chars":300}}]"#;
    let (_dir, mut db) = indexed(
        &[r#"<p>a1 a2 a3 a4 a5 a6 a7 a8 a9 rot b1 b2 b3 b4 b5 b6 b7 b8 b9
             <persName>Hans</persName></p>"#],
        sets,
    );
    let context = "… a2 a3 a4 a5 a6 a7 a8 a9 «rot» b1 b2 b3 b4 b5 b6 b7 b8 …";
    assert_eq!(texts(&entries(&mut db, "rot", "persons")), [context]);
    assert_eq!(texts(&entries(&mut db, "hans", "persons")), ["«Hans»"]);
    let (_dir, mut db) = indexed(
        &[r#"<p>a1 a2 a3 a4 a5 a6 a7 a8 a9 rot b1 b2 b3 b4 b5 b6 b7 b8 b9
             <persName>Hans</persName></p>"#],
        NO_SETS,
    );
    assert_eq!(texts(&entries(&mut db, "rot", "units")), [context]);
}

#[test]
fn snippets_off_shows_none() {
    let sets = r#"[{"id":"persons","name":"Persons","element":"persName",
        "snippets":{"mode":"off"}}]"#;
    let (_dir, mut db) = indexed(&[r#"<p>rot <persName>Hans</persName> rot</p>"#], sets);
    for query in ["hans", "rot"] {
        let found = entries(&mut db, query, "persons");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].snippet, None);
        assert!(found[0].readings.is_empty());
    }
    let (_dir, mut db) = indexed(&[r#"<p>rot <persName>Hans</persName> rot</p>"#], NO_SETS);
    assert_eq!(texts(&entries(&mut db, "hans", "units")), ["rot «Hans» rot"]);
}

#[test]
fn a_gap_keeps_the_punctuation_of_the_source() {
    let (_dir, mut db) = indexed(
        &[
            "<p>Das Haus,   und der\n Hof</p>",
            "<p>Eine Skizze: ein Plan (siehe Skizze:</p>",
            "<p>Es war das Ende.</p>",
        ],
        NO_SETS,
    );
    assert_eq!(texts(&entries(&mut db, "haus", "units")), ["Das «Haus», und der Hof"]);
    assert_eq!(
        texts(&entries(&mut db, "skizze", "units")),
        ["Eine «Skizze»: ein Plan (siehe «Skizze»:"]
    );
    assert_eq!(texts(&entries(&mut db, "ende", "units")), ["Es war das «Ende»."]);
}

#[test]
fn punctuation_between_elements_and_at_a_cut_end() {
    let (_dir, mut db) = indexed(
        &[
            r#"<ab>a la tierra<lb/>, y el çielo</ab>"#,
            r#"<ab>(uno) <hi>dos</hi>, tres. cuatro</ab>"#,
        ],
        VERSES,
    );
    assert_eq!(texts(&entries(&mut db, "tierra", "verses")), ["a la «tierra» / , y el çielo"]);
    assert_eq!(texts(&entries(&mut db, "dos", "verses")), ["(uno) «dos», tres. cuatro"]);
    let sets = r#"[{"id":"paras","name":"Paras","element":"p",
        "snippets":{"mode":"context","tokens":1}}]"#;
    let (_dir, mut db) = indexed(&["<p>a, b, c, d.</p>"], sets);
    assert_eq!(texts(&entries(&mut db, "b", "paras")), ["a, «b», c …"]);
    assert_eq!(texts(&entries(&mut db, "d", "paras")), ["… c, «d»."]);
}

#[test]
fn punctuation_in_the_string_s_reading_or_present_optional_is_shown() {
    let (_dir, mut db) = indexed(
        &[
            "<p>alpha<supplied>,</supplied> omega</p>",
            "<p>beta<choice><sic>,</sic><corr>;</corr></choice> omega</p>",
            "<p>gamma<app><lem>beta<hi>,</hi></lem><rdg>delta<hi>;</hi></rdg></app> omega</p>",
        ],
        NO_SETS,
    );
    assert_eq!(
        texts(&entries(&mut db, "omega", "units")),
        [
            "alpha, «omega»",
            "beta, «omega» … beta; «omega»",
            "gammabeta, «omega» … gammadelta; «omega»",
        ]
    );
}

#[test]
fn a_supplied_word_gives_the_passage_once() {
    let (_dir, mut db) =
        indexed_by_default(&["<p>Ille autem <supplied>quasi</supplied> semen<supplied>,</supplied> cadens.</p>"]);
    assert_eq!(
        texts(&entries(&mut db, "semen", "units")),
        ["Ille autem quasi «semen», cadens."]
    );
    assert_eq!(
        texts(&entries(&mut db, "quasi", "units")),
        ["Ille autem «quasi» semen, cadens."]
    );
    let dipl = Switches { form: Form::Diplomatic, ..NORM };
    assert_eq!(
        texts(&entries_with(&mut db, "semen", dipl, "units")),
        ["Ille autem «semen» cadens."]
    );
}

#[test]
fn a_passage_supplied_whole_is_found_in_the_normalized_sequence() {
    let dipl = Switches { form: Form::Diplomatic, ..NORM };
    for body in [
        "<p><supplied>quasi semen</supplied></p>",
        "<p>ante <supplied><l>quasi semen</l></supplied> post</p>",
        "<lg><l>ante</l><supplied><l>quasi semen</l></supplied></lg>",
    ] {
        let (_dir, mut db) = indexed_by_default(&[body]);
        let found = texts(&entries(&mut db, "semen", "units"));
        assert_eq!(found.len(), 1, "{body}");
        assert!(found[0].contains("quasi «semen»"), "{body}: {found:?}");
        assert!(entries_with(&mut db, "semen", dipl, "units").is_empty(), "{body}");
    }
}

#[test]
fn a_snippet_shows_no_space_for_the_gap_between_the_forms_of_a_choice() {
    let dipl = Switches { form: Form::Diplomatic, ..NORM };
    let cases = [
        (
            r#"<p><w>orðum</w><pc>:</pc> <pc pre="true">„</pc><w><choice><orig>Av</orig><reg>Alfa</reg></choice></w></p>"#,
            "orðum",
            "«orðum»: „Alfa",
            "«orðum»: „Av",
        ),
        (
            "<p>ok „<choice><orig>kapa</orig><reg>Kappa</reg></choice>“ heim</p>",
            "ok",
            "«ok» „Kappa“ heim",
            "«ok» „kapa“ heim",
        ),
        (
            "<p>ok „<choice>\n  <orig>kapa</orig>\n  <reg>Kappa</reg>\n</choice>“ heim</p>",
            "ok",
            "«ok» „Kappa“ heim",
            "«ok» „kapa“ heim",
        ),
        (
            "<p>ok „<choice><reg>Kappa</reg><orig>kapa</orig></choice>“ heim</p>",
            "ok",
            "«ok» „Kappa“ heim",
            "«ok» „kapa“ heim",
        ),
        (
            "<p><w>ok</w> <w><choice><orig>zæta</orig><reg>Zeta</reg></choice></w><pc><choice><orig>.</orig><reg>,</reg></choice></pc> <w>heim</w></p>",
            "ok",
            "«ok» Zeta, heim",
            "«ok» zæta. heim",
        ),
        (
            "<p><w>ok</w> <w><choice><sic>Epsioln</sic><corr>Epsilon</corr></choice></w><pc>,</pc> <w>heim</w></p>",
            "ok",
            "«ok» Epsilon, heim",
            "«ok» Epsioln, heim",
        ),
        (
            "<p>ok <choice><orig>iota</orig><reg>Iota</reg></choice>, heim</p>",
            "ok",
            "«ok» Iota, heim",
            "«ok» iota, heim",
        ),
        (
            "<p>ok „<app>\n  <lem>kapa</lem>\n  <rdg>gamma</rdg>\n</app>“ heim</p>",
            "kapa",
            "ok „«kapa»“ heim",
            "ok „«kapa»“ heim",
        ),
        (
            r#"<p><w>orðum</w><pc>:</pc> <pc pre="true">„</pc><w>Beta</w></p>"#,
            "orðum",
            "«orðum»: „Beta",
            "«orðum»: „Beta",
        ),
    ];
    for (body, query, normalized, diplomatic) in cases {
        let (_dir, mut db) = indexed_by_default(&[body]);
        assert_eq!(texts(&entries(&mut db, query, "units")), [normalized], "{body}");
        assert_eq!(texts(&entries_with(&mut db, query, dipl, "units")), [diplomatic], "{body}");
    }
}

#[test]
fn a_snippet_keeps_the_gaps_inside_the_form_it_shows() {
    let (_dir, mut db) = indexed_by_default(&[
        "<p>ok <choice><orig>(<hi>a</hi>) <hi>b</hi></orig><reg>(<hi>s</hi>) <hi>t</hi></reg></choice> heim</p>",
    ]);
    let dipl = Switches { form: Form::Diplomatic, ..NORM };
    assert_eq!(texts(&entries(&mut db, "ok", "units")), ["«ok» (s) t heim"]);
    assert_eq!(texts(&entries_with(&mut db, "ok", dipl, "units")), ["«ok» (a) b heim"]);
}

#[test]
fn a_profile_that_keeps_the_gaps_of_a_choice_shows_only_those_of_the_form_it_reads() {
    let (_dir, mut db) = opened();
    let view = bind(
        &mut db,
        &[("<p>ok „<choice><orig>Av</orig><reg>Alfa</reg></choice>“ heim</p>", 0)],
    );
    db.with_lifecycle_tx(|tx| {
        let mut profile = IrDb::get_search_profile_in_conn(tx.conn())?;
        profile.rule.retain(|r| r.element != "choice");
        IrDb::set_search_profile_in_conn(tx.conn(), &profile)
    })
    .expect("profile");
    finish(&mut db, view, NO_SETS);
    let dipl = Switches { form: Form::Diplomatic, ..NORM };
    assert_eq!(texts(&entries_with(&mut db, "ok", dipl, "units")), ["«ok» „Av“ heim"]);
    assert_eq!(texts(&entries(&mut db, "ok", "units")), ["«ok» „ Alfa“ heim"]);
}

#[test]
fn a_supplied_passage_beside_source_text_is_listed_under_its_element() {
    let sets = r#"[{"id":"supplied","name":"Supplied","element":"supplied",
        "snippets":{"mode":"element","max_chars":300}}]"#;
    let (_dir, mut db) = opened();
    let view = bind(&mut db, &[("<p>semen <supplied>cadens</supplied></p>", 0)]);
    finish(&mut db, view, sets);
    assert_eq!(texts(&entries(&mut db, "cadens", "supplied")), ["«cadens»"]);
}

#[test]
fn a_word_broken_with_break_no_is_shown_whole() {
    let (_dir, mut db) = indexed_by_default(&["<p>Die Glocken\n<lb break=\"no\"/>\nseil, hier</p>"]);
    assert_eq!(texts(&entries(&mut db, "glockenseil", "units")), ["Die «Glockenseil», hier"]);
}

#[test]
fn text_after_a_line_break_follows_the_separator() {
    let (_dir, mut db) = indexed(
        &[
            r#"<ab>foo<lb/>"bar"</ab>"#,
            r#"<ab>foo<lb/>"<hi>bar</hi></ab>"#,
            r#"<ab>foo<hi>,</hi><lb/><hi>bar</hi></ab>"#,
        ],
        VERSES,
    );
    assert_eq!(
        texts(&entries(&mut db, "foo", "verses")),
        [r#"«foo» / "bar""#, r#"«foo» / "bar"#, "«foo», / bar"]
    );
}

#[test]
fn snippets_are_built_for_the_entries_shown() {
    let files: Vec<String> = (1..=12).map(|i| format!("<p>rot w{i}</p>")).collect();
    let files: Vec<&str> = files.iter().map(String::as_str).collect();
    let (_dir, mut db) = indexed(&files, NO_SETS);
    let units = |db: &mut IrDb, listing: Listing<'_>| -> Vec<String> {
        db.with_lifecycle_tx(|tx| {
            let conn = tx.conn();
            let profile = IrDb::get_search_profile_in_conn(conn).expect("profile");
            let vocab = Vocabulary::load(conn).expect("load").expect("built");
            let deadline = Instant::now() + BUDGET;
            let SearchOutcome::Matched { words, .. } =
                search(conn, &vocab, &profile, "rot", NORM, None, None, deadline).expect("search")
            else {
                panic!("rot matches");
            };
            let r = results(conn, NORM.form, &words, listing, None, deadline)
                .expect("results")
                .expect("within the budget");
            let shown: Vec<Entry> = r.views[0].listings[0].shown().into_iter().cloned().collect();
            Ok(texts(&shown))
        })
        .expect("tx")
    };
    let overview = units(&mut db, Listing::Overview);
    assert_eq!(overview.len(), OVERVIEW_ENTRIES);
    assert_eq!(overview[9], "«rot» w10");
    let page = units(&mut db, support::target(None, UNITS, None));
    assert_eq!(page.len(), 12);
    assert_eq!(page[10], "«rot» w11");
    assert_eq!(page[11], "«rot» w12");
}

const DIVS: &str = r#"[{"id":"divs","name":"Divs","element":"div",
    "snippets":{"mode":"context","tokens":1}}]"#;

const MERGING: &str = r#"[{"id":"paras","name":"Paras","element":"p",
    "snippets":{"mode":"context","tokens":1}}]"#;

#[test]
fn places_far_apart_in_one_letter_are_one_snippet_joined_by_an_ellipsis() {
    let gap = "x1 x2 x3 x4 x5 x6 x7 x8";
    let (_dir, mut db) = indexed(&[&format!("<p>Mutter {gap} Mutter {}</p>", gap.replace('x', "y"))], MERGING);
    let found = entries(&mut db, "mutter", "paras");
    assert_eq!(found.len(), 1);
    assert_eq!(
        texts(&found),
        ["«Mutter» x1 … x8 «Mutter» y1 …"],
        "one snippet, the places in document order, every hit marked"
    );
    assert_eq!(found[0].snippet.as_ref().expect("a snippet").marks.len(), 2);
}

#[test]
fn three_places_are_shown_in_the_files_display_order_each_marked() {
    // The files are shown by `sort_index`, not as registered; the fourth
    // place is not shown.
    let (_dir, mut db) = whole_view(&[
        ("<p>Mutter a1 a2 a3 a4 a5 a6 a7 a8</p>", 3),
        ("<p>Mutter b1</p>", 2),
        ("<p>Mutter c1</p>", 1),
        ("<p>Mutter d1</p>", 0),
    ]);
    assert_eq!(
        texts(&entries(&mut db, "mutter", "units")),
        ["«Mutter» d1 … «Mutter» c1 … «Mutter» b1"]
    );
}

#[test]
fn places_up_to_three_tokens_apart_share_a_window() {
    // Context 1: windows touch or overlap, and the gap between them is 3
    // tokens (shared) or 4 (cut).
    let (_dir, mut db) = indexed(
        &[
            "<p>p1 p2 rot b c d e f rot g q1 q2</p>",
            "<p>p1 p2 rot b c d e f g rot h q1 q2</p>",
            "<p>p1 rot x rot y q1</p>",
        ],
        MERGING,
    );
    assert_eq!(
        texts(&entries(&mut db, "rot", "paras")),
        [
            "… p2 «rot» b c d e f «rot» g …",
            "… p2 «rot» b … g «rot» h …",
            "p1 «rot» x «rot» y …",
        ]
    );
}

#[test]
fn places_in_different_rows_are_joined_by_one_ellipsis_at_every_cut() {
    let (_dir, mut db) = indexed(&["<div><p>p1 p2 rot q1 q2</p><p>r1 r2 rot s1</p><p>rot t1 t2</p></div>"], DIVS);
    assert_eq!(
        texts(&entries(&mut db, "rot", "divs")),
        ["… p2 «rot» q1 … r2 «rot» s1 … «rot» t1 …"]
    );
}

#[test]
fn a_long_snippet_drops_its_lowest_ranked_place_never_a_words_only_place() {
    let sets = r#"[{"id":"divs","name":"Divs","element":"div",
        "snippets":{"mode":"context","tokens":100}}]"#;
    let filler = "abcd ".repeat(25);
    let (_dir, mut db) = indexed(
        &[&format!(
            "<div><p>rot one {filler}</p><p>blau two {filler}</p><p>rot three {filler}</p></div>"
        )],
        sets,
    );
    // The second "rot" ranks last: it goes, "blau" stays.
    let snippet = only(&mut db, "rot blau", "divs");
    assert!(snippet.text.contains("one") && snippet.text.contains("two"));
    assert!(!snippet.text.contains("three"));
    assert_eq!(snippet.marks.len(), 2);
    assert!(snippet.text.chars().count() <= 300);
}

#[test]
fn a_single_long_place_stays_whole() {
    let sets = r#"[{"id":"paras","name":"Paras","element":"p",
        "snippets":{"mode":"context","tokens":100}}]"#;
    let (_dir, mut db) = indexed(&[&format!("<p>rot {}</p>", "abcd ".repeat(100))], sets);
    let snippet = only(&mut db, "rot", "paras");
    assert!(snippet.text.chars().count() > 300);
    assert_eq!(snippet.marks.len(), 1);
}

#[test]
fn the_cap_counts_the_ellipses() {
    // Two places of 72-character tokens show 304 characters: 299 of text
    // and 5 of the two `…` with their spaces.
    let w = "x".repeat(72);
    let (_dir, mut db) = indexed(
        &[&format!("<div><p>{w} rot {w} {w}</p><p>{w} {w} blau {w} {w}</p></div>")],
        DIVS,
    );
    let snippet = only(&mut db, "rot blau", "divs");
    assert_eq!(snippet.marks.len(), 1);
    assert!(snippet.text.contains("rot") && !snippet.text.contains("blau"));
}

#[test]
fn approximate_and_exact_hits_in_one_snippet_carry_their_own_flags() {
    let flags = |body: &str| {
        let (_dir, mut db) = indexed(&[body], NO_SETS);
        let found = entries_with(&mut db, "haus", FUZZY, "units");
        let snippet = found[0].snippet.clone().expect("a snippet");
        (
            marked(&snippet),
            snippet.marks.iter().map(|m| m.approximate).collect::<Vec<_>>(),
        )
    };
    // Shown in document order whatever the kinds.
    assert_eq!(
        flags("<p>Haus Hause</p>"),
        ("«Haus» «Hause»".to_string(), [false, true].to_vec())
    );
    assert_eq!(
        flags("<p>Hause</p><p>Haus</p>"),
        ("«Hause» … «Haus»".to_string(), [true, false].to_vec())
    );
}

const PERSONS: &str = r#"[{"id":"persons","name":"Persons","element":"persName",
    "snippets":{"mode":"element","max_chars":300}}]"#;

#[test]
fn an_element_snippet_marks_every_hit_inside_and_leaves_out_places_outside() {
    let (_dir, mut db) = indexed(&["<p><persName>Keller Keller Keller Keller</persName> sagt</p>"], PERSONS);
    assert_eq!(
        texts(&entries(&mut db, "keller", "persons")),
        ["«Keller» «Keller» «Keller» «Keller»"]
    );
    // "Keller sagt" reaches out of the element and is not shown.
    let (_dir, mut db) = indexed(&["<p>Herr <persName>Gottfried Keller</persName> sagt</p>"], PERSONS);
    assert_eq!(
        texts(&entries(&mut db, "keller \"keller sagt\"", "persons")),
        ["Gottfried «Keller»"]
    );
}

#[test]
fn an_element_snippet_whose_first_place_straddles_the_element_is_context() {
    let (_dir, mut db) = indexed(&["<p>Herr <persName>Gottfried Keller</persName> sagt zu</p>"], PERSONS);
    assert_eq!(
        texts(&entries(&mut db, "\"keller sagt\"", "persons")),
        ["Herr Gottfried «Keller» «sagt» zu"]
    );
}

#[test]
fn an_element_snippet_links_and_names_its_language_from_the_ranked_first_place() {
    // The approximate "Hause" is the earliest hit inside the element but is
    // not among the three ranked places; it is marked all the same.
    let (_dir, mut db) = indexed(
        &[r#"<p xml:lang="de"><persName><foreign xml:lang="la">Hause</foreign> Haus Haus Haus</persName></p>"#],
        PERSONS,
    );
    let found = entries_with(&mut db, "haus", FUZZY, "persons");
    assert_eq!(texts(&found), ["«Hause» «Haus» «Haus» «Haus»"]);
    let snippet = found[0].snippet.as_ref().expect("a snippet");
    assert_eq!(snippet.lang.as_deref(), Some("de"));
    assert_eq!(found[0].target.as_ref().expect("a link").occurrence.first, 1);
}

#[test]
fn places_in_two_readings_are_each_shown_in_their_reading() {
    let (_dir, mut db) = indexed(
        &[r#"<p>Er <choice><sic xml:lang="de">gieng</sic><corr xml:lang="fr">ging</corr></choice> heim</p>"#],
        NO_SETS,
    );
    let found = entries(&mut db, "gieng ging", "units");
    let snippet = found[0].snippet.as_ref().expect("a snippet");
    assert_eq!(snippet.text, "Er gieng heim … Er ging heim");
    assert_eq!(
        snippet.marks.iter().map(|m| (m.start, m.end)).collect::<Vec<_>>(),
        [(3, 8), (19, 23)]
    );
    assert_eq!(snippet.lang.as_deref(), Some("de"));
    let elements: Vec<&str> = found[0].readings.iter().map(|r| r.element.as_str()).collect();
    assert_eq!(elements, ["sic", "corr"]);
}

fn target_row(entry: &Entry) -> i64 {
    entry.target.as_ref().expect("a link target").occurrence.row_id
}

/// The `search_segments` row of the file registered as `path`.
fn row_of(db: &mut IrDb, path: &str) -> i64 {
    db.with_lifecycle_tx(|tx| {
        Ok(tx.conn().query_row(
            "SELECT s.id FROM search_segments s \
             JOIN source_files f ON f.id = s.file_id WHERE f.original_path = ?1",
            [path],
            |r| r.get(0),
        )?)
    })
    .expect("row")
}

#[test]
fn the_link_target_is_the_display_first_place_in_the_views_file_order() {
    // One unit over two files; file "1.xml" is displayed before "0.xml".
    let (_dir, mut db) = whole_view(&[("<p>rot a</p>", 1), ("<p>rot b</p>", 0)]);
    let found = entries(&mut db, "rot", "units");
    assert_eq!(texts(&found), ["«rot» b … «rot» a"]);
    assert_eq!(target_row(&found[0]), row_of(&mut db, "1.xml"));
}

#[test]
fn without_a_snippet_the_link_target_is_the_first_hit() {
    let sets = r#"[{"id":"paras","name":"Paras","element":"p","snippets":{"mode":"off"}}]"#;
    let (_dir, mut db) = indexed(&["<p>blau rot</p><p>rot</p>"], sets);
    let found = entries(&mut db, "rot", "paras");
    assert_eq!(found.len(), 2);
    let first = found[0].target.as_ref().expect("a link target");
    assert_eq!(first.occurrence.first, 1);
    assert_eq!(first.route.position, 0);
    assert!(found.iter().all(|e| e.snippet.is_none()));
    // The second entry's hit is in a later row.
    assert!(target_row(&found[1]) > target_row(&found[0]));
}

#[test]
fn an_entry_whose_hit_lies_in_no_unit_has_no_link_target() {
    let sets = r#"[{"id":"paras","name":"Paras","element":"p","snippets":{"mode":"off"}}]"#;
    for (id, sets) in [("paras", sets), ("units", NO_SETS)] {
        let (_dir, mut db) = indexed(&["<p>rot</p>"], sets);
        db.with_lifecycle_tx(|tx| {
            tx.conn().execute("DELETE FROM chunk_orders", [])?;
            Ok(())
        })
        .expect("unroutable");
        let found = entries(&mut db, "rot", id);
        assert_eq!(found.len(), 1, "{id}");
        assert_eq!(found[0].target, None, "{id}");
        assert_eq!(found[0].unit_label, None, "{id}");
        assert_eq!(found[0].snippet.is_some(), id == "units", "{id}");
    }
}

#[test]
fn without_a_snippet_the_link_target_follows_the_files_display_order() {
    // File "0.xml" is displayed after "1.xml"; each entry's first hit lies
    // in its own file.
    let sets = r#"[{"id":"paras","name":"Paras","element":"p","snippets":{"mode":"off"}}]"#;
    let files = [("<p>rot a</p>", 1), ("<p>rot b</p>", 0)];
    let (_dir, mut db, view) = bound(&files);
    finish(&mut db, view, sets);
    let found = entries(&mut db, "rot", "paras");
    assert_eq!(
        found.iter().map(target_row).collect::<Vec<_>>(),
        [row_of(&mut db, "1.xml"), row_of(&mut db, "0.xml")]
    );
}

/// Source tokens: naturwissen schaften sind vnd vnd und.
/// Normalized tokens: Naturwissenschaften sind und Und und.
const NORMALISED_BODY: &str = "<p><w norm=\"Naturwissenschaften\">Naturwissen-</w><lb/><anchor/>\
                    <w norm=\"\">schaften</w> <w>sind</w> <w norm=\"und\">vnd</w> \
                    <w norm=\"Und\">vnd</w> <w>und</w></p>";

const DIPL: Switches = Switches { form: Form::Diplomatic, ..NORM };
const DIPL_CASE: Switches = Switches { case: Case::Sensitive, ..DIPL };

/// The TEI default declaration with the value place `w/@norm`.
fn spelling_declaration() -> Vec<datei_store_build::config::realisation::Realisation> {
    let mut list = datei_store_build::processing::realisation::tei_default_declaration().to_vec();
    list.push(
        serde_json::from_str(r#"{"name":"spelling","places":[{"element":"w","attribute":"norm"}]}"#)
            .expect("realisation"),
    );
    list
}

/// [`spelling_declaration`] with `search.diplomatic` routing the `norm` level into the source
/// sequence.
fn routed_declaration() -> Vec<datei_store_build::config::realisation::Realisation> {
    let mut list = datei_store_build::processing::realisation::tei_default_declaration().to_vec();
    list.push(
        serde_json::from_str(
            r#"{"name":"spelling","places":[{"element":"w","attribute":"norm"}],"search":{"diplomatic":["norm"]}}"#,
        )
        .expect("realisation"),
    );
    list
}

/// What a view settles for each realisation: `(level, substitute)` as the view's
/// `view.realisation` JSON.
fn setting(realisation: &str, level: &str, substitute: bool) -> String {
    format!(r#"{{"{realisation}":{{"level":"{level}","substitute":{substitute}}}}}"#)
}

/// One view over `body`, indexed with the value place `w/@norm`; with `ruled`
/// the view renders `w` from `@norm`.
fn normalised(body: &str, ruled: bool, sets: &str) -> (TempDir, IrDb) {
    let realisation = ruled.then(|| setting("spelling", "norm", true));
    viewed(body, spelling_declaration(), realisation.as_deref(), sets)
}

/// One view over `body`, indexed under `declared`, with `realisation` as its `view.realisation`.
fn viewed(
    body: &str,
    declared: Vec<datei_store_build::config::realisation::Realisation>,
    realisation: Option<&str>,
    sets: &str,
) -> (TempDir, IrDb) {
    let (dir, mut db, view) = bound(&[(body, 0)]);
    let mut profile = datei_store_build::ir::search_profile::SearchProfile::default_profile();
    profile.rule.retain(|r| r.element != "note");
    db.with_lifecycle_tx(|tx| {
        IrDb::set_search_profile_in_conn(tx.conn(), &profile)?;
        IrDb::set_realisations_in_conn(tx.conn(), &declared)?;
        if let Some(realisation) = realisation {
            datei_store_build::ir::view_config::set::<String>(
                tx,
                view,
                &datei_store_build::ir::view_config::ViewConfigKey::ViewRealisation,
                &realisation.to_string(),
            )?;
        }
        Ok(())
    })
    .expect("profile");
    finish(&mut db, view, sets);
    (dir, db)
}

#[test]
fn a_ruled_view_shows_and_marks_the_value_of_a_substituted_word() {
    let (_dir, mut db) = normalised(NORMALISED_BODY, true, NO_SETS);
    let und = only(&mut db, "und", "units");
    assert_eq!(marked(&und), "Naturwissenschaften sind «und» «Und» «und»", "{und:?}");
    let natur = only(&mut db, "naturwissenschaften", "units");
    assert!(marked(&natur).starts_with("«Naturwissenschaften» sind"), "{natur:?}");
}

#[test]
fn a_diplomatic_hit_over_a_note_inside_a_substituted_word_shows_and_marks_the_source_characters() {
    let body = "<p><w norm=\"Outer\">alpha<note>beta</note></w> end</p>";
    let (_dir, mut db) = normalised(body, true, NO_SETS);
    assert_eq!(texts(&entries_with(&mut db, "alphabeta", DIPL, "units")), ["«alphabeta» end"]);
}

#[test]
fn test_snippet_normalised_hit_shows_the_normalised_sequence_whole() {
    let (_dir, mut db) = normalised(NORMALISED_BODY, false, NO_SETS);
    let und = only(&mut db, "und", "units");
    assert_eq!(marked(&und), "Naturwissenschaften sind «und» «Und» «und»", "{und:?}");
    let natur = only(&mut db, "naturwissenschaften", "units");
    assert_eq!(marked(&natur), "«Naturwissenschaften» sind und Und und", "{natur:?}");
}

#[test]
fn test_snippet_diplomatic_hit_in_a_ruled_view_shows_the_source_sequence_whole() {
    let (_dir, mut db) = normalised(NORMALISED_BODY, true, NO_SETS);
    let vnd = entries_with(&mut db, "vnd", DIPL, "units");
    assert_eq!(texts(&vnd), ["Naturwissen- schaften sind «vnd» «vnd» und"], "{vnd:?}");
    let schaften = entries_with(&mut db, "schaften", DIPL, "units");
    assert_eq!(texts(&schaften), ["Naturwissen- «schaften» sind vnd vnd und"], "{schaften:?}");
}

#[test]
fn a_case_sensitive_diplomatic_search_finds_the_source_occurrences() {
    let (_dir, mut db) = normalised(NORMALISED_BODY, false, NO_SETS);
    assert_eq!(
        texts(&entries_with(&mut db, "vnd", DIPL_CASE, "units")),
        ["Naturwissen- schaften sind «vnd» «vnd» und"]
    );
    assert!(entries_with(&mut db, "Vnd", DIPL_CASE, "units").is_empty());
}

#[test]
fn a_set_entity_touched_only_by_the_continuation_is_touched_by_the_source_word_alone() {
    let persons = r#"[{"id":"persons","name":"Persons","element":"persName"}]"#;
    let body = "<p><w norm=\"Naturwissenschaften\">Naturwissen-</w><lb/>\
                <persName><w norm=\"\">schaften</w></persName> <w>sind</w></p>";
    let (_dir, mut db) = normalised(body, false, persons);
    // Per entry of the set: its label and the characters its snippet marks.
    let listed = |db: &mut IrDb, input: &str, sw: Switches| -> Vec<(String, Vec<String>)> {
        entries_with(db, input, sw, "persons")
            .iter()
            .map(|e| {
                let snippet = e.snippet.as_ref().expect("snippet");
                let chars: Vec<char> = snippet.text.chars().collect();
                let shown = snippet.marks.iter().map(|m| chars[m.start..m.end].iter().collect()).collect();
                (e.entity_label.clone().unwrap_or("other".into()), shown)
            })
            .collect()
    };
    assert_eq!(
        listed(&mut db, "naturwissenschaften", NORM),
        [("other".to_string(), vec!["Naturwissenschaften".to_string()])]
    );
    assert_eq!(
        listed(&mut db, "schaften", DIPL),
        [("persName #1".to_string(), vec!["schaften".to_string()])]
    );
}

/// A mistake and its correction between two words.
const CORRECTED: &str = "<p>a <choice><sic>teh</sic><corr>the</corr></choice> b</p>";

#[test]
fn test_snippet_hit_in_a_form_shows_that_form_whatever_level_the_view_selects() {
    // (level the view selects, the form searched, the query, the snippet)
    let cases: [(&str, Switches, &str, &str); 6] = [
        ("sic", DIPL, "teh", "a «teh» b"),
        ("corr", DIPL, "teh", "a «teh» b"),
        ("all", DIPL, "teh", "a «teh» b"),
        ("sic", NORM, "the", "a «the» b"),
        ("corr", NORM, "the", "a «the» b"),
        ("all", NORM, "the", "a «the» b"),
    ];
    for (level, switches, input, expected) in cases {
        let level = setting("corrections", level, false);
        let (_dir, mut db) = viewed(CORRECTED, spelling_declaration(), Some(&level), NO_SETS);
        assert_eq!(
            texts(&entries_with(&mut db, input, switches, "units")),
            [expected],
            "{level}, {input}"
        );
    }
}

/// A word with a normalised spelling between two words.
const SPELLED: &str = "<p>Es ist <w norm=\"Zeit\">Zeyt</w> hier</p>";

#[test]
fn test_snippet_hit_on_a_norm_attribute_shows_the_normalised_form_and_a_source_hit_the_source() {
    let views = [
        ("no setting", None),
        ("substituting norm", Some(setting("spelling", "norm", true))),
        ("substituting text", Some(setting("spelling", "text", true))),
        ("norm without substitution", Some(setting("spelling", "norm", false))),
    ];
    // (the form searched, the query, the snippet)
    let cases: [(Switches, &str, &str); 2] = [
        (NORM, "zeit", "Es ist «Zeit» hier"),
        (DIPL, "zeyt", "Es ist «Zeyt» hier"),
    ];
    for (view, realisation) in &views {
        for (switches, input, expected) in cases {
            let (_dir, mut db) = viewed(SPELLED, spelling_declaration(), realisation.as_deref(), NO_SETS);
            assert_eq!(
                texts(&entries_with(&mut db, input, switches, "units")),
                [expected],
                "{view}, {input}"
            );
        }
    }
}

#[test]
fn test_snippet_diplomatic_hit_on_an_attribute_routed_into_the_source_sequence_shows_the_attribute() {
    let (_dir, mut db) = viewed(SPELLED, routed_declaration(), None, NO_SETS);
    assert_eq!(texts(&entries_with(&mut db, "zeit", DIPL, "units")), ["Es ist «Zeit» hier"]);
}

/// The levels a view can select, none of which a snippet reads.
fn selected_levels() -> [(&'static str, Option<String>); 4] {
    [
        ("no setting", None),
        ("spelling norm, substituted", Some(setting("spelling", "norm", true))),
        ("corrections sic", Some(setting("corrections", "sic", false))),
        ("corrections corr", Some(setting("corrections", "corr", false))),
    ]
}

/// A word of a choice between two words.
const CHOICE_CONTEXT: &str = "<p>a <choice><sic>teh</sic><corr>the</corr></choice> b c</p>";

#[test]
fn test_snippet_context_of_a_hit_shows_the_form_its_sequence_holds_whatever_level_the_view_selects() {
    // (the form searched, the query, the snippet)
    let cases: [(Switches, &str, &str); 2] = [(DIPL, "b", "a teh «b» c"), (NORM, "b", "a the «b» c")];
    for (view, realisation) in &selected_levels() {
        for (switches, input, expected) in cases {
            let (_dir, mut db) = viewed(CHOICE_CONTEXT, spelling_declaration(), realisation.as_deref(), NO_SETS);
            assert_eq!(
                texts(&entries_with(&mut db, input, switches, "units")),
                [expected],
                "{view}, {input}"
            );
        }
    }
}

/// Words with a normalised spelling around a word without.
const SPELLED_CONTEXT: &str = "<p><w norm=\"Zeit\">Zeyt</w> und <w norm=\"Jahr\">Jar</w></p>";

#[test]
fn test_snippet_context_of_a_hit_on_a_plain_word_shows_the_normalised_values_of_the_other_words() {
    for (view, realisation) in &selected_levels() {
        let (_dir, mut db) = viewed(SPELLED_CONTEXT, spelling_declaration(), realisation.as_deref(), NO_SETS);
        assert_eq!(
            texts(&entries_with(&mut db, "und", NORM, "units")),
            ["Zeit «und» Jahr"],
            "{view}"
        );
        assert_eq!(
            texts(&entries_with(&mut db, "und", DIPL, "units")),
            ["Zeyt «und» Jar"],
            "{view}"
        );
    }
}

#[test]
fn test_snippet_normalised_hit_on_a_norm_attribute_marks_the_value_in_the_normalised_sequence() {
    let (_dir, mut db) = viewed(SPELLED_CONTEXT, spelling_declaration(), None, NO_SETS);
    let found = entries_with(&mut db, "jahr", NORM, "units");
    let snippet = found[0].snippet.as_ref().expect("a snippet");
    assert_eq!(snippet.text, "Zeit und Jahr");
    assert_eq!(snippet.marks, [Mark { start: 9, end: 13, approximate: false }]);
}

/// Two words whose norm is the source text, so that both sequences hold them.
const PHRASE_IN_BOTH: &str = "<p>Es <w norm=\"so\">so</w> <w norm=\"wol\">wol</w> hier</p>";

#[test]
fn test_snippet_match_found_in_both_sequences_is_one_snippet_with_one_mark_per_token() {
    let (_dir, mut db) = viewed(PHRASE_IN_BOTH, spelling_declaration(), None, NO_SETS);
    for switches in [NORM, DIPL] {
        assert_eq!(
            texts(&entries_with(&mut db, "wol", switches, "units")),
            ["Es so «wol» hier"],
            "{switches:?}"
        );
        assert_eq!(
            texts(&entries_with(&mut db, "\"so wol\"", switches, "units")),
            ["Es «so» «wol» hier"],
            "{switches:?}"
        );
    }
}

#[test]
fn test_snippet_two_hits_in_one_window_are_both_marked() {
    let (_dir, mut db) = viewed(SPELLED_TWICE, spelling_declaration(), None, NO_SETS);
    assert_eq!(texts(&entries_with(&mut db, "zeit", NORM, "units")), ["«Zeit» und «Zeit»"]);
    assert_eq!(texts(&entries_with(&mut db, "zeyt", DIPL, "units")), ["«Zeyt» und «Zeyt»"]);
}

/// The same word with its normalised spelling twice in one window.
const SPELLED_TWICE: &str = "<p><w norm=\"Zeit\">Zeyt</w> und <w norm=\"Zeit\">Zeyt</w></p>";

/// A long s, an accented norm and an astral letter (4 bytes in UTF-8, one scalar value).
const NON_ASCII: &str = "<p>ſo <w norm=\"Zeít\">Zeyt</w> \u{1D504}x</p>";

#[test]
fn test_snippet_hits_on_non_ascii_text_mark_exactly_their_scalar_values() {
    let (_dir, mut db) = viewed(NON_ASCII, spelling_declaration(), None, NO_SETS);
    // (the form searched, the query, the snippet text, the marked range)
    let cases: [(Switches, &str, &str, (usize, usize)); 3] = [
        (DIPL, "ſo", "ſo Zeyt \u{1D504}x", (0, 2)),
        (NORM, "zeít", "ſo Zeít \u{1D504}x", (3, 7)),
        (DIPL, "\u{1D504}x", "ſo Zeyt \u{1D504}x", (8, 10)),
    ];
    for (switches, input, text, (start, end)) in cases {
        let found = entries_with(&mut db, input, switches, "units");
        assert_eq!(found.len(), 1, "{input}");
        let snippet = found[0].snippet.as_ref().expect("a snippet");
        assert_eq!(snippet.text, text, "{input}");
        assert_eq!(snippet.marks, [Mark { start, end, approximate: false }], "{input}");
    }
}

#[test]
fn test_snippet_attribute_and_text_both_in_the_source_sequence_show_the_text_once() {
    let mut declared = datei_store_build::processing::realisation::tei_default_declaration().to_vec();
    declared.push(
        serde_json::from_str(
            r#"{"name":"spelling","places":[{"element":"w","attribute":"norm"}],"search":{"diplomatic":["text","norm"]}}"#,
        )
        .expect("realisation"),
    );
    let body = "<p>Es <w norm=\"Zeit hier\">Zeyt hier</w> da</p>";
    let (_dir, mut db) = viewed(body, declared, None, NO_SETS);
    assert_eq!(texts(&entries_with(&mut db, "zeit", DIPL, "units")), ["Es «Zeyt hier» da"]);
    assert_eq!(texts(&entries_with(&mut db, "hier", DIPL, "units")), ["Es Zeyt «hier» da"]);
    assert_eq!(texts(&entries_with(&mut db, "zeit", NORM, "units")), ["Es «Zeit» hier da"]);
}

#[test]
fn test_snippet_phrase_found_in_both_sequences_over_one_text_is_one_snippet_with_one_mark_per_token() {
    let (_dir, mut db) = normalised("<p><w norm=\"so wol\">so wol</w></p>", false, NO_SETS);
    assert_eq!(texts(&entries_with(&mut db, "\"so wol\"", NORM, "units")), ["«so» «wol»"]);
}

#[test]
fn test_snippet_marks_the_word_of_a_multi_word_value_the_hit_lies_in() {
    let (_dir, mut db) = normalised("<p><w norm=\"so wol\">sowol</w></p>", false, NO_SETS);
    assert_eq!(texts(&entries_with(&mut db, "wol", NORM, "units")), ["so «wol»"]);
    assert_eq!(texts(&entries_with(&mut db, "so", NORM, "units")), ["«so» wol"]);
}
