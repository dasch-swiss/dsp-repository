//! `search_query::Filter` against built indexes: the truth table over
//! dimensions, a word kept only where one of its occurrences is, split rows
//! in entries, snippets and landing marks, partial coverage, the unit tally
//! of a row crossing into the next unit, and a passed deadline.

use std::time::Instant;

use datei_store_build::ir::search_dimensions::{Dimension, DimensionId};
use datei_store_build::ir::search_query::{
    landing_marks, load_dimension_values, results, search, Case, Filter, Form, LandingMarks, Listing, Results,
    SearchOutcome, Selection, Switches, Vocabulary, WordMatch, BUDGET, UNITS,
};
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

const WITNESS: &str = r#"{"id":"wit","name":"Witness","element":"div",
    "attr":{"name":"type","equals":"wit"},"label":{"attribute":"n"},"filter":true}"#;
const BOOK: &str = r#"{"id":"book","name":"Book","element":"div",
    "attr":{"name":"type","equals":"book"},"label":{"attribute":"n"},"filter":true}"#;
const PERSON: &str = r#"{"id":"person","name":"Person","element":"persName",
    "label":{"attribute":"ref"},"filter":true}"#;
const HI: &str = r#"{"id":"hi","name":"Hi","element":"hi",
    "label":{"attribute":"n"},"filter":true}"#;

#[derive(Clone, Copy)]
enum Units {
    PerFile,
    SplitAt(&'static str),
}

/// A view: its label, its units, its `search.result_sets` (empty for none)
/// and its files' bodies.
type ViewDef<'a> = (&'a str, Units, &'a str, &'a [&'a str]);

struct Project {
    _dir: TempDir,
    db: IrDb,
    views: Vec<ViewId>,
    /// The source file id of each file, in the order of the definitions.
    files: Vec<i64>,
}

fn indexed(defs: &[ViewDef]) -> Project {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    let mut views = Vec::new();
    let mut files = Vec::new();
    for (label, units, sets, bodies) in defs {
        let view = db.ensure_view(label).expect("view");
        for (i, body) in bodies.iter().enumerate() {
            let path = format!("{}.xml", files.len());
            let sf = db
                .register_source_file(
                    &datei_store_build::files::LogicalPath::new(&path).unwrap(),
                    &path,
                    ViewFileKind::Tei,
                )
                .expect("register");
            let tei = format!(
                r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body>{body}</body></text></TEI>"#
            );
            db.load_source_file(sf, &tei, &ConflictMap::default()).expect("load");
            db.bind_view_file(view, sf, ViewFileKind::Tei, i as i32).expect("bind");
            files.push(sf.0);
            if let Units::SplitAt(element) = units {
                for (key, value) in [("mode", "per_element"), ("split_element", element)] {
                    let sql = format!(
                        "INSERT INTO view_config (view_id, key, value) \
                         VALUES ({}, 'split_config.{}.{key}', '{value}')",
                        view.0, sf.0
                    );
                    db.with_lifecycle_tx(|tx| Ok(tx.conn().execute_batch(&sql)?)).expect("split");
                }
            }
        }
        if !sets.is_empty() {
            db.with_lifecycle_tx(|tx| {
                tx.conn().execute(
                    "INSERT INTO view_config (view_id, key, value) \
                     VALUES (?1, 'search.result_sets', ?2)",
                    rusqlite::params![view.0, sets],
                )?;
                Ok(())
            })
            .expect("sets");
        }
        db.rebuild_route_map(view).expect("route map");
        db.materialise_layer_b_identity(view).expect("layer b");
        views.push(view);
    }
    search_index::build(&mut db, |_| {}).expect("build");
    Project { _dir: dir, db, views, files }
}

/// The filter of `selected` (dimension id, values) over `dims`, with the
/// values loaded for every view of the project.
fn filter(p: &mut Project, dims: &[&str], selected: &[(&str, &[&str])]) -> Option<Filter> {
    let dims: Vec<Dimension> = dims.iter().map(|j| serde_json::from_str(j).expect("dimension")).collect();
    let selections: Vec<Selection> = selected
        .iter()
        .map(|(id, values)| Selection {
            dimension: DimensionId::try_from((*id).to_string()).expect("id"),
            values: values.iter().map(|v| (*v).to_string()).collect(),
        })
        .collect();
    let views = p.views.clone();
    p.db.with_lifecycle_tx(|tx| {
        let loaded = load_dimension_values(tx.conn(), &views, &dims, None)
            .expect("load")
            .expect("within the budget");
        Ok(Filter::compile(&loaded, &selections))
    })
    .expect("tx")
}

fn matched(p: &mut Project, input: &str, views: Option<&[ViewId]>, filter: Option<&Filter>) -> Vec<WordMatch> {
    p.db.with_lifecycle_tx(|tx| {
        let conn = tx.conn();
        let profile = IrDb::get_search_profile_in_conn(conn).expect("profile");
        let vocab = Vocabulary::load(conn).expect("load").expect("built");
        let deadline = Instant::now() + BUDGET;
        match search(conn, &vocab, &profile, input, NORM, views, filter, deadline).expect("search") {
            SearchOutcome::Matched { words, .. } => Ok(words),
            other => panic!("{input}: {other:?}"),
        }
    })
    .expect("tx")
}

/// The index in `p.files` of the file of each row of the first word.
fn row_files(p: &mut Project, input: &str, filter: Option<&Filter>) -> Vec<usize> {
    let words = matched(p, input, None, filter);
    words[0]
        .rows
        .iter()
        .map(|r| p.files.iter().position(|&f| f == r.file_id.0).expect("file"))
        .collect()
}

fn overview(p: &mut Project, input: &str, filter: Option<&Filter>) -> Results {
    p.db.with_lifecycle_tx(|tx| {
        let conn = tx.conn();
        let profile = IrDb::get_search_profile_in_conn(conn).expect("profile");
        let vocab = Vocabulary::load(conn).expect("load").expect("built");
        let deadline = Instant::now() + BUDGET;
        let words = match search(conn, &vocab, &profile, input, NORM, None, filter, deadline).expect("search") {
            SearchOutcome::Matched { words, .. } => words,
            other => panic!("{input}: {other:?}"),
        };
        Ok(
            results(conn, NORM.form, &words, Listing::Overview, None, &Default::default(), deadline)
                .expect("results")
                .expect("within the budget"),
        )
    })
    .expect("tx")
}

/// The entries of set `id` of the first view that lists it, as text.
fn entries(r: &Results, id: &str) -> Vec<String> {
    let Some(set) = r.views.iter().flat_map(|v| &v.listings).find(|s| s.id == id) else {
        return Vec::new();
    };
    set.shown().into_iter().map(|e| set.entry_text(e)).collect()
}

fn marks(p: &mut Project, input: &str, position: usize, filter: Option<&Filter>) -> Option<LandingMarks> {
    let view = p.views[0];
    p.db.with_lifecycle_tx(|tx| {
        let conn = tx.conn();
        let profile = IrDb::get_search_profile_in_conn(conn).expect("profile");
        let vocab = Vocabulary::load(conn).expect("load").expect("built");
        Ok(landing_marks(
            conn,
            &vocab,
            &profile,
            input,
            NORM,
            view,
            &datei_store_build::ir::view_config::resolve_realisation_render(conn, view, &[]).expect("render"),
            position,
            None,
            filter,
            Instant::now() + BUDGET,
        )
        .expect("landing"))
    })
    .expect("tx")
}

const PERSONS: &str = r#"[{"id":"persons","name":"Persons","element":"persName",
    "label":{"attribute":"ref"}}]"#;

#[test]
fn rows_follow_the_truth_table_over_dimensions_and_views() {
    let mut p = indexed(&[
        (
            "A",
            Units::PerFile,
            "",
            &[
                r#"<div type="book" n="B1"><div type="wit" n="D"><p>x</p></div>
                   <div type="wit" n="E"><p>x</p></div></div>"#,
                r#"<div type="book" n="B2"><div type="wit" n="D"><p>x</p></div></div>"#,
                "<p>x</p>",
            ],
        ),
        (
            "B",
            Units::PerFile,
            "",
            &[r#"<div type="wit" n="F"><p>x</p></div>"#, "<p>x</p>"],
        ),
    ]);
    let dims = [WITNESS, BOOK];
    let mut rows = |selected: &[(&str, &[&str])]| {
        let f = filter(&mut p, &dims, selected);
        row_files(&mut p, "x", f.as_ref())
    };
    assert_eq!(rows(&[]), [0, 0, 1, 2, 3, 4]);
    assert_eq!(rows(&[("wit", &[])]), [0, 0, 1, 2, 3, 4]);
    // One value; a file in no value of the dimension keeps nothing, in
    // either view.
    assert_eq!(rows(&[("wit", &["D"])]), [0, 1]);
    // Values of one dimension are alternatives.
    assert_eq!(rows(&[("wit", &["D", "E"])]), [0, 0, 1]);
    assert_eq!(rows(&[("wit", &["D", "F"])]), [0, 1, 3]);
    // So are the values of several selections of the dimension.
    assert_eq!(rows(&[("wit", &["D"]), ("wit", &["E"])]), [0, 0, 1]);
    assert_eq!(rows(&[("wit", &["D"]), ("wit", &["F"]), ("book", &["B1"])]), [0]);
    // Dimensions combine.
    assert_eq!(rows(&[("wit", &["D"]), ("book", &["B1"])]), [0]);
    assert_eq!(rows(&[("wit", &["E"]), ("book", &["B2"])]), Vec::<usize>::new());
    assert_eq!(rows(&[("book", &["B1", "B2"])]), [0, 0, 1]);
    // A value no entity has keeps nothing.
    assert_eq!(rows(&[("wit", &["Z"])]), Vec::<usize>::new());
    assert_eq!(rows(&[("nope", &["D"])]), Vec::<usize>::new());

    let f = filter(&mut p, &dims, &[("wit", &["D"])]);
    let second = [p.views[1]];
    let words = matched(&mut p, "x", Some(&second), f.as_ref());
    assert!(words[0].rows.is_empty());
}

#[test]
fn rows_of_files_the_filter_keeps_nothing_in_are_not_matched() {
    let mut p = indexed(&[(
        "A",
        Units::PerFile,
        "",
        &[
            r#"<div type="wit" n="D"><p>x b</p></div>"#,
            r#"<div type="wit" n="E"><p>x a</p></div>"#,
        ],
    )]);
    let d = filter(&mut p, &[WITNESS], &[("wit", &["D"])]);
    assert_eq!(row_files(&mut p, "x", d.as_ref()), [0]);
    // `a` occurs only in the excluded file: no word has a row.
    let words = matched(&mut p, "x a", None, d.as_ref());
    assert!(words.iter().all(|w| w.rows.is_empty()));
    let words = matched(&mut p, "x b", None, d.as_ref());
    assert!(words.iter().all(|w| w.rows.len() == 1));
}

#[test]
fn an_and_query_needs_every_word_inside_the_filter() {
    let mut p = indexed(&[(
        "A",
        Units::PerFile,
        "",
        &[r#"<div type="wit" n="C"><p>a</p></div><div type="wit" n="D"><p>b</p></div>"#],
    )]);
    let units = |r: &Results| entries(r, UNITS);
    assert_eq!(units(&overview(&mut p, "a b", None)).len(), 1);
    let d = filter(&mut p, &[WITNESS], &[("wit", &["D"])]);
    assert!(overview(&mut p, "a b", d.as_ref()).views.is_empty());
    assert_eq!(units(&overview(&mut p, "b", d.as_ref())).len(), 1);
    let both = filter(&mut p, &[WITNESS], &[("wit", &["C", "D"])]);
    assert_eq!(units(&overview(&mut p, "a b", both.as_ref())).len(), 1);
}

#[test]
fn a_split_row_keeps_only_its_kept_occurrences_in_entries_snippets_and_marks() {
    let mut p = indexed(&[(
        "A",
        Units::PerFile,
        PERSONS,
        &[r#"<p><persName ref="p1">Hans</persName> und <persName ref="p2">Hans</persName> blau</p>"#],
    )]);
    let all = overview(&mut p, "hans", None);
    assert_eq!(entries(&all, "persons"), ["p1", "p2"]);
    assert_eq!(marks(&mut p, "hans", 0, None).expect("marks").occurrences.len(), 2);

    let f = filter(&mut p, &[PERSON], &[("person", &["p2"])]);
    let words = matched(&mut p, "hans", None, f.as_ref());
    assert_eq!(words[0].rows.len(), 1);
    assert_eq!(
        words[0].rows[0].kept.as_ref().map(|k| &k.at[..]),
        Some(&[(2, 2)][..]),
        "the second Hans only"
    );

    let kept = overview(&mut p, "hans", f.as_ref());
    assert_eq!(entries(&kept, "persons"), ["p2"]);
    for set in kept.views.iter().flat_map(|v| &v.listings) {
        for entry in set.shown() {
            let snippet = entry.snippet.as_ref().expect("a snippet");
            assert_eq!(snippet.marks.len(), 1, "{}", set.id);
            assert_eq!(snippet.marks[0].start, 9, "{}", set.id);
            assert_eq!(entry.target.as_ref().expect("a link").occurrence.first, 2, "{}", set.id);
        }
    }
    let found = marks(&mut p, "hans", 0, f.as_ref()).expect("marks");
    assert_eq!(found.occurrences.len(), 1);
    assert_eq!(found.occurrences[0].occurrence.first, 2);

    let p1 = filter(&mut p, &[PERSON], &[("person", &["p1"])]);
    let found = marks(&mut p, "hans", 0, p1.as_ref()).expect("marks");
    assert_eq!(found.occurrences[0].occurrence.first, 0);
}

#[test]
fn a_word_counts_for_a_value_that_holds_any_of_its_characters() {
    let mut p = indexed(&[(
        "A",
        Units::PerFile,
        "",
        &[r#"<p><hi n="V">w</hi>ort und</p><p>wor<hi n="V">t</hi> und</p>
             <p>wort <hi n="V">und</hi></p><p><hi n="W">blau</hi></p>"#],
    )]);
    let mut count = |input: &str, value: &str| {
        let f = filter(&mut p, &[HI], &[("hi", &[value])]);
        matched(&mut p, input, None, f.as_ref())[0].rows.len()
    };
    // The initial lies in V in the first row, the last letter in the
    // second; the third row's word lies outside V.
    assert_eq!(count("wort", "V"), 2);
    assert_eq!(count("wort", "W"), 0);
    assert_eq!(count("und", "V"), 1);
    assert_eq!(count("blau", "W"), 1);
}

#[test]
fn a_row_crossing_into_the_next_unit_counts_there_only_for_a_kept_crossing_occurrence() {
    let mut p = indexed(&[(
        "A",
        Units::SplitAt("pb"),
        "",
        &[r#"<p>alpha<pb n="1"/><hi n="R">rot</hi> <hi n="G">ga<pb n="2" break="no"/>mma</hi></p>"#],
    )]);
    let units = |p: &mut Project, input: &str, f: Option<&Filter>| entries(&overview(p, input, f), UNITS).len();
    // Only a match ending the row counts where its last token crosses.
    assert_eq!(units(&mut p, "rot", None), 1);
    assert_eq!(units(&mut p, "gamma", None), 2);

    let r = filter(&mut p, &[HI], &[("hi", &["R"])]);
    // Kept, but not at the row's last token: the row counts in its first
    // unit only.
    assert_eq!(units(&mut p, "rot", r.as_ref()), 1);
    assert_eq!(units(&mut p, "gamma", r.as_ref()), 0);

    let g = filter(&mut p, &[HI], &[("hi", &["G"])]);
    assert_eq!(units(&mut p, "gamma", g.as_ref()), 2);
    assert_eq!(units(&mut p, "rot", g.as_ref()), 0);
}

#[test]
fn a_filter_that_keeps_everything_changes_nothing() {
    let wrapped = r#"<div type="wit" n="D"><p><persName ref="p1">Hans</persName> und
        <persName ref="p2">Hans</persName> blau</p></div>"#;
    let mut p = indexed(&[("A", Units::PerFile, PERSONS, &[wrapped, wrapped])]);
    let all = filter(&mut p, &[WITNESS], &[("wit", &["D"])]);
    assert!(all.is_some());
    for input in ["hans", "hans blau", "\"hans und\""] {
        assert_eq!(
            matched(&mut p, input, None, all.as_ref()),
            matched(&mut p, input, None, None),
            "{input}"
        );
        assert_eq!(overview(&mut p, input, all.as_ref()), overview(&mut p, input, None), "{input}");
    }
}

#[test]
fn a_passed_deadline_with_a_filter_is_too_broad() {
    let mut p = indexed(&[("A", Units::PerFile, "", &["<p><hi n=\"V\">x</hi> y</p>"])]);
    let f = filter(&mut p, &[HI], &[("hi", &["V"])]);
    let outcome =
        p.db.with_lifecycle_tx(|tx| {
            let conn = tx.conn();
            let profile = IrDb::get_search_profile_in_conn(conn).expect("profile");
            let vocab = Vocabulary::load(conn).expect("load").expect("built");
            Ok(search(conn, &vocab, &profile, "x", NORM, None, f.as_ref(), Instant::now()).expect("search"))
        })
        .expect("tx");
    assert_eq!(outcome, SearchOutcome::TooBroad);
}
