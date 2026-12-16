//! `search_query::landing_marks` against built indexes: every occurrence of
//! the query in a unit as ranges of its text nodes, the hit as a selector,
//! an entry's link target, a token across a chunk boundary, `Whole` views,
//! typo tolerance, the cap and an untrusted hit.

use std::time::Instant;

use datei_store_build::ir::search_query::{
    landing_marks, results, search, Case, Form, LandingMarks, Listing, OccurrenceId, Results, SearchOutcome, Switches,
    Vocabulary, BUDGET, MAX_MARKED_OCCURRENCES, UNITS,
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

const FUZZY: Switches = Switches { fuzzy: true, ..NORM };

const PARTS: &str = r#"[{"id":"parts","name":"Parts","element":"div"}]"#;

/// How a view's units come from its files.
#[derive(Clone, Copy)]
enum Units {
    PerFile,
    SplitAt(&'static str),
    Whole,
}

/// A view: its label, its units, its `search.result_sets` (empty for none)
/// and its files' bodies.
type ViewDef<'a> = (&'a str, Units, &'a str, &'a [&'a str]);

/// Builds the indexed views as `indexed` of `tests/search_query_units.rs`
/// does, with the sets of the view's `search.result_sets` as given.
fn indexed(defs: &[ViewDef]) -> (TempDir, IrDb, Vec<ViewId>) {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    db.with_lifecycle_tx(|tx| support::choices_as_readings(tx.conn()))
        .expect("choice readings");
    let mut views = Vec::new();
    let mut registered = 0;
    for (label, units, sets, files) in defs {
        let view = db.ensure_view(label).expect("view");
        for (i, body) in files.iter().enumerate() {
            registered += 1;
            let path = format!("{registered}.xml");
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
        if let Units::Whole = units {
            db.with_lifecycle_tx(|tx| {
                tx.conn().execute(
                    "UPDATE view_config SET value = 'none' \
                     WHERE view_id = ?1 AND key = 'view.chunking'",
                    [view.0],
                )?;
                Ok(())
            })
            .expect("whole");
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
    (dir, db, views)
}

fn marks(db: &mut IrDb, input: &str, view: ViewId, position: usize, hit: Option<OccurrenceId>) -> Option<LandingMarks> {
    marks_by(db, input, NORM, view, position, hit, Instant::now() + BUDGET)
}

fn marks_by(
    db: &mut IrDb,
    input: &str,
    switches: Switches,
    view: ViewId,
    position: usize,
    hit: Option<OccurrenceId>,
    deadline: Instant,
) -> Option<LandingMarks> {
    db.with_lifecycle_tx(|tx| {
        let conn = tx.conn();
        let profile = IrDb::get_search_profile_in_conn(conn).expect("profile");
        let vocab = Vocabulary::load(conn).expect("load").expect("built");
        Ok(landing_marks(
            conn,
            &vocab,
            &profile,
            input,
            switches,
            view,
            &datei_store_build::ir::view_config::resolve_realisation_render(conn, view, &[]).expect("render"),
            position,
            hit,
            None,
            deadline,
        )
        .expect("landing"))
    })
    .expect("tx")
}

fn overview(db: &mut IrDb, input: &str) -> Results {
    db.with_lifecycle_tx(|tx| {
        let conn = tx.conn();
        let profile = IrDb::get_search_profile_in_conn(conn).expect("profile");
        let vocab = Vocabulary::load(conn).expect("load").expect("built");
        let deadline = Instant::now() + BUDGET;
        let words = match search(conn, &vocab, &profile, input, NORM, None, None, deadline).expect("search") {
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

/// The text each occurrence's ranges mark, the ranges' slices joined.
fn marked(db: &mut IrDb, found: &LandingMarks) -> Vec<String> {
    db.with_lifecycle_tx(|tx| {
        Ok(found
            .occurrences
            .iter()
            .map(|o| {
                o.ranges
                    .iter()
                    .map(|r| {
                        let text: String = tx
                            .conn()
                            .query_row("SELECT text_value FROM nodes WHERE id = ?1", [r.node], |row| row.get(0))
                            .expect("node");
                        text.chars().skip(r.start).take(r.end - r.start).collect::<String>()
                    })
                    .collect::<String>()
            })
            .collect())
    })
    .expect("tx")
}

fn keys(found: &LandingMarks) -> Vec<OccurrenceId> {
    found.occurrences.iter().map(|o| o.occurrence).collect()
}

fn id(row_id: i64, first: usize, last: usize) -> OccurrenceId {
    OccurrenceId { row_id, first, last }
}

#[test]
fn every_occurrence_in_the_unit_is_marked_on_exactly_its_characters() {
    let (_dir, mut db, views) = indexed(&[(
        "V",
        Units::PerFile,
        "",
        &[
            "<p>rot und blau</p><p>Rot</p><p>ro<pb n=\"2\" break=\"no\"/>t</p>",
            "<p>rot</p>",
        ],
    )]);
    let found = marks(&mut db, "rot", views[0], 0, None).expect("marks");
    assert!(!found.requested);
    assert!(!found.capped);
    assert_eq!(found.occurrences.len(), 3);
    assert_eq!(marked(&mut db, &found), ["rot", "Rot", "rot"]);
    // The word split by markup: two ranges of one occurrence.
    let split: Vec<usize> = found.occurrences.iter().map(|o| o.ranges.len()).collect();
    assert_eq!(split, [1, 1, 2]);
    assert!(found.occurrences.iter().all(|o| !o.approximate));

    let other = marks(&mut db, "rot", views[0], 1, None).expect("marks");
    assert_eq!(other.occurrences.len(), 1);
}

#[test]
fn an_entry_link_opens_the_unit_with_its_first_hit_first() {
    let (_dir, mut db, views) = indexed(&[(
        "V",
        Units::PerFile,
        "",
        &["<p>blau</p>", "<p>rot eins</p><p>blau</p><p>rot zwei</p>"],
    )]);
    let r = overview(&mut db, "rot");
    let units = r.views[0].listings.iter().find(|s| s.id == UNITS).expect("units");
    assert_eq!(units.shown().len(), 1);
    let entry = &units.shown()[0];
    let target = entry.target.as_ref().expect("a link target");
    assert_eq!(target.route.position, 1);
    assert_eq!(entry.route.as_ref(), Some(&target.route));
    let found = marks(&mut db, "rot", views[0], target.route.position, None).expect("marks");
    assert!(!found.requested);
    assert_eq!(found.occurrences.len(), 2);
    assert_eq!(keys(&found)[0], target.occurrence);
    assert!(keys(&found).windows(2).all(|w| w[0] < w[1]));
}

#[test]
fn a_requested_hit_comes_first_and_an_entry_link_names_it() {
    let (_dir, mut db, views) =
        indexed(&[("V", Units::PerFile, "", &["<p>rot</p><p>blau</p><p>rot</p>", "<p>rot</p>"])]);
    let none = marks(&mut db, "rot", views[0], 0, None).expect("marks");
    assert_eq!(none.occurrences.len(), 2);

    let r = overview(&mut db, "rot");
    let entry = &r.views[0].listings[0].shown()[1];
    let target = entry.target.as_ref().expect("a link target");
    assert_eq!(Some(&target.route), entry.route.as_ref());
    let hit = target.occurrence;
    let found = marks(&mut db, "rot", views[0], target.route.position, Some(hit)).expect("marks");
    assert!(found.requested);
    assert_eq!(keys(&found)[0], hit);

    // The second occurrence of the first unit, requested, leads it.
    let second = keys(&none)[1];
    let found = marks(&mut db, "rot", views[0], 0, Some(second)).expect("marks");
    assert!(found.requested);
    assert_eq!(keys(&found), [second, keys(&none)[0]]);
}

#[test]
fn an_entity_spanning_chunks_links_to_its_display_first_place() {
    let body = "<div><p>rot eins</p><pb n=\"1\"/><pb n=\"2\"/><p>zwei rot</p></div>";
    let (_dir, mut db, views) = indexed(&[("Split", Units::SplitAt("pb"), PARTS, &[body])]);
    let r = overview(&mut db, "rot");
    let parts = r.views[0].listings.iter().find(|s| s.id == "parts").expect("set");
    assert_eq!(parts.shown().len(), 1);
    let entry = &parts.shown()[0];
    let snippet = entry.snippet.as_ref().expect("a snippet");
    assert_eq!(snippet.marks.len(), 2, "both places are shown");
    // The entry routes to the first unit in display order, and so does
    // its link.
    assert_eq!(entry.route.as_ref().expect("route").position, 0);
    let target = entry.target.as_ref().expect("a link target");
    assert_eq!(target.route.position, 0);

    let found = marks(&mut db, "rot", views[0], 0, Some(target.occurrence)).expect("marks");
    assert!(found.requested);
    assert_eq!(marked(&mut db, &found)[0], "rot");
    // The hit of the other unit is no hit of this one.
    let other = keys(&marks(&mut db, "rot", views[0], 1, None).expect("marks"))[0];
    let wrong = marks(&mut db, "rot", views[0], 0, Some(other)).expect("marks");
    assert!(!wrong.requested);
}

#[test]
fn a_token_across_a_chunk_boundary_is_marked_in_both_units() {
    let body = "<p>alpha<pb n=\"1\"/>beta</p><p>ga<pb n=\"2\" break=\"no\"/>mma delta</p>";
    let (_dir, mut db, views) = indexed(&[("Split", Units::SplitAt("pb"), "", &[body])]);
    let first = marks(&mut db, "gamma", views[0], 0, None).expect("first unit");
    let second = marks(&mut db, "gamma", views[0], 1, None).expect("second unit");
    assert_eq!(keys(&first), keys(&second));
    assert_eq!(marked(&mut db, &first), ["gamma"]);
    assert_eq!(first.occurrences[0].ranges.len(), 2);
    assert_eq!(first.occurrences[0].ranges, second.occurrences[0].ranges);
    assert!(marks(&mut db, "alpha", views[0], 1, None).is_none());
}

#[test]
fn a_row_from_the_previous_unit_contributes_only_its_crossing_last_token() {
    let body = "<p>alpha<pb n=\"1\"/>rot ga<pb n=\"2\" break=\"no\"/>mma</p>";
    let (_dir, mut db, views) = indexed(&[("Split", Units::SplitAt("pb"), "", &[body])]);
    let earlier = marks(&mut db, "rot", views[0], 0, None).expect("starting unit");
    assert_eq!(earlier.occurrences.len(), 1);
    assert!(marks(&mut db, "rot", views[0], 1, None).is_none());

    let crossing = marks(&mut db, "gamma", views[0], 0, None).expect("starting unit");
    let hit = keys(&crossing)[0];
    let next = marks(&mut db, "gamma", views[0], 1, Some(hit)).expect("next unit");
    assert!(next.requested);
    assert_eq!(keys(&next), [hit]);

    // Both words: the next unit holds only the crossing one.
    let both = marks(&mut db, "rot gamma", views[0], 1, None).expect("next unit");
    assert_eq!(keys(&both), [hit]);
}

#[test]
fn a_units_link_stays_in_its_unit_when_its_hit_crosses_in_from_the_previous_one() {
    let body = "<p>alpha<pb n=\"1\"/>rot ga<pb n=\"2\" break=\"no\"/>mma</p>";
    let (_dir, mut db, views) = indexed(&[("Split", Units::SplitAt("pb"), "", &[body])]);
    let r = overview(&mut db, "gamma");
    let units = r.views[0].listings.iter().find(|s| s.id == UNITS).expect("units");
    assert_eq!(units.shown().len(), 2);
    let earlier = keys(&marks(&mut db, "gamma", views[0], 0, None).expect("starting unit"))[0];
    let next = &units.shown()[1];
    let target = next.target.as_ref().expect("a link target");
    // The hit is the row's, which starts in the previous unit.
    assert_eq!(target.occurrence, earlier);
    assert_eq!(next.route.as_ref(), Some(&target.route));
    assert_eq!(target.route.position, 1);
    let found = marks(&mut db, "gamma", views[0], 1, Some(target.occurrence)).expect("marks");
    assert!(found.requested);
}

#[test]
fn a_whole_view_is_one_unit_at_position_zero() {
    let (_dir, mut db, views) = indexed(&[("W", Units::Whole, "", &["<p>rot</p>", "<p>blau rot</p>"])]);
    let found = marks(&mut db, "rot", views[0], 0, None).expect("marks");
    assert_eq!(found.occurrences.len(), 2);
    assert!(marks(&mut db, "rot", views[0], 1, None).is_none());
}

#[test]
fn typo_tolerance_marks_an_occurrence_approximate_only_when_every_word_found_it_so() {
    let (_dir, mut db, views) = indexed(&[("V", Units::PerFile, "", &["<p>blau</p>"])]);
    let by =
        |db: &mut IrDb, q: &str| marks_by(db, q, FUZZY, views[0], 0, None, Instant::now() + BUDGET).expect("marks");
    assert!(by(&mut db, "blaue").occurrences[0].approximate);
    assert!(!by(&mut db, "blau").occurrences[0].approximate);
    let both = by(&mut db, "blau blaue");
    assert_eq!(both.occurrences.len(), 1);
    assert!(!both.occurrences[0].approximate);
}

#[test]
fn overlapping_occurrences_are_all_marked() {
    let (_dir, mut db, views) = indexed(&[("V", Units::PerFile, "", &["<p>rot blau</p>"])]);
    let found = marks(&mut db, "rot \"rot blau\"", views[0], 0, None).expect("marks");
    assert_eq!(marked(&mut db, &found), ["rot", "rotblau"]);
}

#[test]
fn the_marks_are_capped_and_the_requested_occurrence_is_kept() {
    let body = format!("<p>{}</p>", "rot ".repeat(MAX_MARKED_OCCURRENCES + 100));
    let (_dir, mut db, views) = indexed(&[("V", Units::Whole, "", &[&body])]);
    let plain = marks(&mut db, "rot", views[0], 0, None).expect("marks");
    assert_eq!(plain.occurrences.len(), MAX_MARKED_OCCURRENCES);
    assert!(plain.capped);
    assert!(keys(&plain).windows(2).all(|w| w[0] < w[1]));

    let beyond = id(
        plain.occurrences[0].occurrence.row_id,
        MAX_MARKED_OCCURRENCES + 50,
        MAX_MARKED_OCCURRENCES + 50,
    );
    let found = marks(&mut db, "rot", views[0], 0, Some(beyond)).expect("marks");
    assert!(found.requested);
    assert!(found.capped);
    assert_eq!(found.occurrences.len(), MAX_MARKED_OCCURRENCES);
    assert_eq!(keys(&found)[0], beyond);
}

#[test]
fn an_untrusted_hit_changes_nothing_unless_it_is_an_occurrence_of_the_unit() {
    let (_dir, mut db, views) = indexed(&[
        ("V", Units::PerFile, "", &["<p>rot rot</p>", "<p>rot</p>"]),
        ("W", Units::PerFile, "", &["<p>rot</p>"]),
    ]);
    let plain = marks(&mut db, "rot", views[0], 0, None).expect("marks");
    let row = plain.occurrences[0].occurrence.row_id;
    let elsewhere = marks(&mut db, "rot", views[0], 1, None).expect("marks");
    let foreign = marks(&mut db, "rot", views[1], 0, None).expect("marks");
    for hit in [
        id(row + 1_000, 0, 0),
        id(elsewhere.occurrences[0].occurrence.row_id, 0, 0),
        id(foreign.occurrences[0].occurrence.row_id, 0, 0),
        id(row, 5, 6),
        id(row, 0, 1),
        id(row, 1, 0),
        id(row, usize::MAX, usize::MAX),
        id(-1, 0, 0),
    ] {
        let found = marks(&mut db, "rot", views[0], 0, Some(hit)).expect("marks");
        assert_eq!(found, plain, "{hit:?}");
    }
}

#[test]
fn no_marks_for_a_blocked_query_a_missing_word_or_a_position_outside_the_view() {
    let (_dir, mut db, views) = indexed(&[("V", Units::PerFile, "", &["<p>rot</p>"])]);
    assert!(marks(&mut db, "a*", views[0], 0, None).is_none());
    assert!(marks(&mut db, "blau", views[0], 0, None).is_none());
    assert!(marks(&mut db, "rot", views[0], 1, None).is_none());
    assert!(marks(&mut db, "rot", views[0], 0, None).is_some());
}

#[test]
fn a_passed_deadline_gives_no_marks() {
    let (_dir, mut db, views) = indexed(&[("V", Units::PerFile, "", &["<p>rot</p>"])]);
    assert!(marks_by(&mut db, "rot", NORM, views[0], 0, None, Instant::now()).is_none());
}

/// A split at `pb` whose second poem's head holds the cut: the `head`'s
/// start tag is in unit 0, its text "Poem B" in unit 1.
const POEMS: &str =
    r#"<pb n="1"/><div><head>Poem A</head><p>a1</p></div><div><head><pb n="2"/>Poem B</head><p>b1</p></div>"#;

const HEADS: &str = r#"[{"id":"heads","name":"Heads","element":"head"}]"#;

#[test]
fn an_element_straddling_a_cut_is_listed_under_the_unit_of_its_first_leaf() {
    let (_dir, mut db, views) = indexed(&[("Split", Units::SplitAt("pb"), HEADS, &[POEMS])]);
    let r = overview(&mut db, "poem");
    let heads = r.views[0].listings.iter().find(|s| s.id == "heads").expect("set");
    let shown = heads.shown();
    assert_eq!(shown.len(), 2);
    let by_unit: Vec<(String, usize)> = shown
        .iter()
        .map(|e| (heads.entry_text(e), e.route.as_ref().expect("route").position))
        .collect();
    assert_eq!(by_unit, [("head #1".to_string(), 0), ("head #2".to_string(), 1)]);

    // The hit "Poem B" lands on that unit, and the other unit has none.
    let target = shown[1].target.as_ref().expect("a link target");
    assert_eq!(target.route.position, 1);
    let found = marks(&mut db, "poem", views[0], 1, Some(target.occurrence)).expect("marks");
    assert!(found.requested);
    assert_eq!(marked(&mut db, &found), ["Poem"]);
    let other = marks(&mut db, "poem", views[0], 0, Some(target.occurrence)).expect("marks");
    assert!(!other.requested);
}

#[test]
fn a_variant_point_straddling_a_cut_belongs_to_the_unit_of_its_first_leaf() {
    let body = r#"<pb n="0"/><p>alpha</p><p><choice><orig><pb n="1"/>rot</orig><reg>rot</reg></choice></p>"#;
    let (_dir, mut db, views) = indexed(&[("Split", Units::SplitAt("pb"), "", &[body])]);
    // The choice starts in unit 0; its first leaf, the pb, opens unit 1.
    assert!(marks(&mut db, "rot", views[0], 0, None).is_none());
    let found = marks(&mut db, "rot", views[0], 1, None).expect("unit 1");
    assert_eq!(found.occurrences.len(), 2);
    assert!(marks(&mut db, "alpha", views[0], 0, None).is_some());
    assert!(marks(&mut db, "alpha", views[0], 1, None).is_none());
}
