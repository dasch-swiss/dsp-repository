//! `search_query::results` against built indexes: the unit listing per
//! view in view order, AND per unit, a token across a chunk boundary,
//! `Whole` views, unroutable units, excluded and deleted views, styles
//! that have no say, paging and the term-cap flag.

use std::time::Instant;

use datei_store_build::ir::search_query::{
    results, search, Case, Content, Entry, Form, Listing, ListingResults, Page, Results, SearchOutcome, Switches,
    UnitRoute, UnknownTarget, Vocabulary, WordMatch, BUDGET, OVERVIEW_ENTRIES, PAGE_ENTRIES, UNITS,
};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{search_index, view_edited_styles, IrDb, ViewId};
use datei_store_build::odd::conflict::ConflictMap;
use datei_store_build_testing::support;
use rusqlite::Connection;
use support::Shown;
use tempfile::TempDir;

const NORM: Switches = Switches {
    form: Form::Normalized,
    case: Case::Insensitive,
    fuzzy: false,
};

/// How a view's units come from its files.
#[derive(Clone, Copy)]
enum Units {
    /// One chunk per file.
    PerFile,
    /// Each file split at this element.
    SplitAt(&'static str),
    /// One unit over every file.
    Whole,
}

/// A view: its label, its units and its files as `(path, body)`.
type ViewDef<'a> = (&'a str, Units, &'a [(&'a str, &'a str)]);

/// The views of `defs`, loaded and indexed.
fn indexed(defs: &[ViewDef]) -> (TempDir, IrDb, Vec<ViewId>) {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    let mut views = Vec::new();
    let mut registered = 0;
    for (label, units, files) in defs {
        let view = db.ensure_view(label).expect("view");
        for (i, (path, body)) in files.iter().enumerate() {
            registered += 1;
            let unique = format!("{registered}-{path}");
            let sf = db
                .register_source_file(
                    &datei_store_build::files::LogicalPath::new(&unique).unwrap(),
                    &unique,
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
                    sql(
                        &mut db,
                        &format!(
                            "INSERT INTO view_config (view_id, key, value) \
                             VALUES ({}, 'split_config.{}.{key}', '{value}')",
                            view.0, sf.0
                        ),
                    );
                }
            }
        }
        if let Units::Whole = units {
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
        db.materialise_layer_b_identity(view).expect("layer b");
        views.push(view);
    }
    search_index::build(&mut db, |_| {}).expect("build");
    (dir, db, views)
}

fn sql(db: &mut IrDb, batch: &str) {
    db.with_lifecycle_tx(|tx| Ok(tx.conn().execute_batch(batch)?)).expect(batch);
}

/// The matched words of `input`.
fn words(conn: &Connection, input: &str) -> Vec<WordMatch> {
    let profile = IrDb::get_search_profile_in_conn(conn).expect("profile");
    let vocab = Vocabulary::load(conn).expect("load").expect("built");
    match search(conn, &vocab, &profile, input, NORM, None, None, Instant::now() + BUDGET).expect("search") {
        SearchOutcome::Matched { words, .. } => words,
        other => panic!("{input}: {other:?}"),
    }
}

fn listed(db: &mut IrDb, input: &str, listing: Listing<'_>) -> Results {
    db.with_lifecycle_tx(|tx| {
        let words = words(tx.conn(), input);
        Ok(results(
            tx.conn(),
            NORM.form,
            &words,
            listing,
            None,
            &Default::default(),
            Instant::now() + BUDGET,
        )
        .expect("results")
        .expect("within the budget"))
    })
    .expect("tx")
}

/// The page a plain listing shows.
fn page_of(listing: &ListingResults) -> Option<Page> {
    match &listing.content {
        Content::Entries(e) => e.page.clone(),
        Content::Groups(_) => panic!("a plain listing"),
    }
}

fn overview(db: &mut IrDb, input: &str) -> Results {
    listed(db, input, Listing::Overview)
}

/// Per listed view: its id and the positions of its unit listing entries
/// (`None` for an unroutable one).
fn positions(r: &Results) -> Vec<(ViewId, Vec<Option<usize>>)> {
    r.views
        .iter()
        .map(|v| {
            assert_eq!(v.listings.len(), 1);
            assert_eq!(v.listings[0].id, UNITS);
            let at = v.listings[0]
                .shown()
                .into_iter()
                .map(|e| e.route.as_ref().map(|r| r.position))
                .collect();
            (v.view_id, at)
        })
        .collect()
}

#[test]
fn views_are_grouped_in_view_order_and_views_without_entries_are_omitted() {
    let (_dir, mut db, views) = indexed(&[
        ("First", Units::PerFile, &[("a.xml", "<p>rot blau</p>")]),
        ("Second", Units::Whole, &[("b.xml", "<p>rot</p>")]),
        ("Third", Units::PerFile, &[("c.xml", "<p>blau</p>")]),
        ("Fourth", Units::Whole, &[("d.xml", "<p>blau rot</p>")]),
    ]);
    let r = overview(&mut db, "rot blau");
    assert_eq!(positions(&r), [(views[0], vec![Some(0)]), (views[3], vec![Some(0)])]);
    assert_eq!(r.views[0].label, "First");
    assert_eq!(r.views[1].label, "Fourth");
    assert!(!r.incomplete());

    let r = overview(&mut db, "rot");
    let ids: Vec<ViewId> = r.views.iter().map(|v| v.view_id).collect();
    assert_eq!(ids, [views[0], views[1], views[3]]);
}

#[test]
fn an_excluded_view_returns_nothing() {
    let (_dir, mut db, views) = indexed(&[
        ("Searched", Units::PerFile, &[("a.xml", "<p>rot</p>")]),
        ("Kept out", Units::PerFile, &[("b.xml", "<p>rot</p>")]),
    ]);
    sql(
        &mut db,
        &format!(
            "INSERT INTO view_config (view_id, key, value) VALUES ({}, 'search.exclude', 'true')",
            views[1].0
        ),
    );
    assert_eq!(positions(&overview(&mut db, "rot")), [(views[0], vec![Some(0)])]);
}

#[test]
fn a_deleted_views_orphan_rows_are_not_listed() {
    let (_dir, mut db, views) = indexed(&[
        ("Kept", Units::PerFile, &[("a.xml", "<p>rot</p>")]),
        ("Deleted", Units::Whole, &[("b.xml", "<p>rot</p>")]),
    ]);
    sql(&mut db, &format!("DELETE FROM views WHERE id = {}", views[1].0));
    assert_eq!(positions(&overview(&mut db, "rot")), [(views[0], vec![Some(0)])]);
}

#[test]
fn words_in_different_segments_of_one_unit_list_it_and_in_different_units_neither() {
    let body = "<pb n=\"1\"/><p>rot</p><p>blau</p><pb n=\"2\"/><p>gelb</p>\
                <pb n=\"3\"/><p>rot gelb</p>";
    let (_dir, mut db, views) = indexed(&[("Split", Units::SplitAt("pb"), &[("a.xml", body)])]);
    assert_eq!(positions(&overview(&mut db, "rot blau")), [(views[0], vec![Some(0)])]);
    assert_eq!(positions(&overview(&mut db, "rot gelb")), [(views[0], vec![Some(2)])]);
    assert!(overview(&mut db, "blau gelb").views.is_empty());
}

#[test]
fn a_view_chunked_per_file_lists_each_file_with_and_per_file() {
    let (_dir, mut db, views) = indexed(&[(
        "Per file",
        Units::PerFile,
        &[
            ("a.xml", "<p>rot</p>"),
            ("b.xml", "<p>rot</p><p>blau</p>"),
            ("c.xml", "<p>blau</p>"),
            ("d.xml", "<p>blau rot</p>"),
        ],
    )]);
    assert_eq!(positions(&overview(&mut db, "rot blau")), [(views[0], vec![Some(1), Some(3)])]);
    assert_eq!(
        positions(&overview(&mut db, "rot")),
        [(views[0], vec![Some(0), Some(1), Some(3)])]
    );
}

#[test]
fn a_token_across_a_chunk_boundary_lists_both_units() {
    // The first chunk runs to pb 2, inside `gamma`; `gamma` starts there
    // and ends in the second chunk, which holds `delta`.
    let body = "<p>alpha<pb n=\"1\"/>beta</p><p>ga<pb n=\"2\" break=\"no\"/>mma delta</p>";
    let (_dir, mut db, views) = indexed(&[("Split", Units::SplitAt("pb"), &[("a.xml", body)])]);
    assert_eq!(positions(&overview(&mut db, "gamma")), [(views[0], vec![Some(0), Some(1)])]);
    assert_eq!(positions(&overview(&mut db, "gamma delta")), [(views[0], vec![Some(1)])]);
    assert_eq!(positions(&overview(&mut db, "alpha gamma")), [(views[0], vec![Some(0)])]);
    assert!(overview(&mut db, "alpha delta").views.is_empty());
}

#[test]
fn a_token_across_a_chunk_boundary_shows_its_snippet_in_both_units() {
    let body = "<p>alpha<pb n=\"1\"/>beta</p><p>ga<pb n=\"2\" break=\"no\"/>mma delta</p>";
    let (_dir, mut db, _) = indexed(&[("Split", Units::SplitAt("pb"), &[("a.xml", body)])]);
    let r = overview(&mut db, "gamma");
    let shown: Vec<(i64, Vec<String>)> = r.views[0].listings[0]
        .shown()
        .into_iter()
        .map(|e| {
            let s = e.snippet.as_ref().expect("a snippet");
            let mark = s.marks[0];
            let chars: Vec<char> = s.text.chars().collect();
            let texts = vec![chars[mark.start..mark.end].iter().collect()];
            (e.unit, texts)
        })
        .collect();
    assert_eq!(shown, [(0, vec!["gamma".to_string()]), (1, vec!["gamma".to_string()])]);
}

#[test]
fn a_passed_deadline_makes_results_too_broad_and_the_connection_still_works() {
    let (_dir, mut db, _) = indexed(&[("V", Units::PerFile, &[("a.xml", "<p>rot</p>")])]);
    db.with_lifecycle_tx(|tx| {
        let words = words(tx.conn(), "rot");
        assert!(results(
            tx.conn(),
            NORM.form,
            &words,
            Listing::Overview,
            None,
            &Default::default(),
            Instant::now()
        )
        .expect("results")
        .is_none());
        let again = results(
            tx.conn(),
            NORM.form,
            &words,
            Listing::Overview,
            None,
            &Default::default(),
            Instant::now() + BUDGET,
        )
        .expect("results")
        .expect("within the budget");
        assert_eq!(again.views.len(), 1);
        Ok(())
    })
    .expect("tx");
}

#[test]
fn a_whole_view_is_one_unit_with_and_across_files() {
    let (_dir, mut db, views) =
        indexed(&[("Everything", Units::Whole, &[("a.xml", "<p>rot</p>"), ("b.xml", "<p>blau</p>")])]);
    let r = overview(&mut db, "blau rot");
    assert_eq!(positions(&r), [(views[0], vec![Some(0)])]);
    let entry = &r.views[0].listings[0].shown()[0];
    assert_eq!(
        entry.route,
        Some(UnitRoute { position: 0, label: "Everything".into(), window_id: None })
    );
}

#[test]
fn chunk_labels_are_stored_labels_else_chunk_n_and_a_unit_without_order_is_unroutable() {
    let (_dir, mut db, views) = indexed(&[(
        "Per file",
        Units::PerFile,
        &[
            ("a.xml", "<p>rot</p>"),
            ("b.xml", "<p>rot</p>"),
            ("c.xml", "<p>rot</p>"),
        ],
    )]);
    let v = views[0].0;
    // Swap the order of the first two chunks, label the first by its
    // stored label, drop the third chunk's label and its order.
    sql(
        &mut db,
        &format!(
            "UPDATE chunk_orders SET order_index = 1 - order_index \
               WHERE view_id = {v} AND order_index < 2; \
             UPDATE chunk_labels SET label = 'Erster' WHERE view_id = {v} AND root_node_id = \
               (SELECT root_node_id FROM route_map WHERE view_id = {v} AND chunk_idx = 0); \
             DELETE FROM chunk_labels WHERE view_id = {v} AND root_node_id = \
               (SELECT root_node_id FROM route_map WHERE view_id = {v} AND chunk_idx = 1); \
             DELETE FROM chunk_orders WHERE view_id = {v} AND root_node_id = \
               (SELECT root_node_id FROM route_map WHERE view_id = {v} AND chunk_idx = 2);"
        ),
    );
    let r = overview(&mut db, "rot");
    let entries: Vec<(i64, Option<UnitRoute>)> = r.views[0].listings[0]
        .shown()
        .into_iter()
        .map(|e: &Entry| (e.unit, e.route.clone()))
        .collect();
    let route = |position, label: &str| Some(UnitRoute { position, label: label.into(), window_id: None });
    assert_eq!(entries, [(1, route(0, "Chunk 1")), (0, route(1, "Erster")), (2, None)]);
    // An entry links to its unit; an unroutable unit gives no link.
    let targets: Vec<Option<usize>> = r.views[0].listings[0]
        .shown()
        .into_iter()
        .map(|e| e.target.as_ref().map(|t| t.route.position))
        .collect();
    assert_eq!(targets, [Some(0), Some(1), None]);
}

#[test]
fn a_hit_in_an_element_styled_away_is_listed() {
    let (_dir, mut db, views) = indexed(&[("Styled", Units::PerFile, &[("a.xml", "<p>rot <hi>blau</hi></p>")])]);
    db.with_lifecycle_tx(|tx| {
        view_edited_styles::insert(tx.conn(), views[0], "hi", "tei-hi", 0, "display: none;", None)?;
        assert!(view_edited_styles::element_is_hidden(tx.conn(), views[0], "hi")?);
        Ok(())
    })
    .expect("style");
    assert_eq!(positions(&overview(&mut db, "rot blau")), [(views[0], vec![Some(0)])]);
}

/// A view of `n` chunks, each holding `rot`.
fn many_units(n: usize) -> (TempDir, IrDb) {
    let body: String = (1..=n).map(|i| format!("<pb n=\"{i}\"/><p>rot</p>")).collect();
    let (dir, db, _) = indexed(&[("Many", Units::SplitAt("pb"), &[("a.xml", &body)])]);
    (dir, db)
}

/// (page number, page count, resolved from, first position, entries) of
/// the unit listing at `page`.
fn page(db: &mut IrDb, page: Option<u32>) -> (usize, usize, Option<u32>, usize, usize) {
    let r = listed(db, "rot", support::target(None, UNITS, page));
    let set = &r.views[0].listings[0];
    let p = page_of(set).expect("paged");
    let first = set.shown()[0].route.as_ref().expect("routed").position;
    (p.number, p.count, p.resolved_from, first, set.shown().len())
}

#[test]
fn the_overview_shows_ten_entries_and_a_set_pages_by_fifty() {
    let (_dir, mut db) = many_units(120);
    let r = overview(&mut db, "rot");
    let set = &r.views[0].listings[0];
    assert_eq!(set.total, 120);
    assert_eq!(page_of(set), None);
    assert_eq!(set.shown().len(), OVERVIEW_ENTRIES);

    assert_eq!(page(&mut db, None), (1, 3, None, 0, PAGE_ENTRIES));
    assert_eq!(page(&mut db, Some(2)), (2, 3, None, 50, PAGE_ENTRIES));
    assert_eq!(page(&mut db, Some(3)), (3, 3, None, 100, 20));
}

#[test]
fn a_page_past_the_last_resolves_to_the_last_and_says_so() {
    let (_dir, mut db) = many_units(120);
    assert_eq!(page(&mut db, Some(9)), (3, 3, Some(9), 100, 20));

    // Another listing's target leaves the unit listing in the overview.
    let r = listed(&mut db, "rot", support::target(None, "verses", Some(2)));
    assert_eq!(r.unknown_target, Some(UnknownTarget::Listing("verses".into())));
    assert_eq!(page_of(&r.views[0].listings[0]), None);
    assert_eq!(r.views[0].listings[0].shown().len(), OVERVIEW_ENTRIES);
}

#[test]
fn a_capped_word_makes_the_totals_lower_bounds() {
    let (_dir, mut db, _) = indexed(&[("View", Units::PerFile, &[("a.xml", "<p>rot</p>")])]);
    let r = db
        .with_lifecycle_tx(|tx| {
            let mut words = words(tx.conn(), "rot");
            words[0].terms.matched = 1_200;
            words[0].terms.used = 1_000;
            Ok(results(
                tx.conn(),
                NORM.form,
                &words,
                Listing::Overview,
                None,
                &Default::default(),
                Instant::now() + BUDGET,
            )
            .expect("results")
            .expect("within the budget"))
        })
        .expect("tx");
    assert!(r.incomplete());
    assert_eq!((r.capped[0].word, r.capped[0].matched, r.capped[0].used), (0, 1_200, 1_000));
    let units = &r.views[0].listings[0];
    assert_eq!((units.total, units.at_least), (1, true));
}
