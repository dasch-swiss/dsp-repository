//! `search_query::results` over a `file_driven` view: its units are its
//! windows in declared order, a hit in n windows is n entries, and a
//! configured set lists an entity once per window holding one of its hits;
//! and `landing_marks` on a window: every column's hits, a row of several
//! windows in each, a token across a window boundary in both.

use std::time::Instant;

use datei_store_build::ir::search_dimensions::{Dimension, DimensionId};
use datei_store_build::ir::search_query::{
    landing_marks, load_dimension_values, results, search, Case, Content, Entry, Filter, Form, Listing, ListingResults,
    Results, SearchOutcome, Selection, Switches, Vocabulary, BUDGET, OVERVIEW_ENTRIES,
};
use datei_store_build::ir::view_config::{self, DisplayUnitKind, ViewConfigKey};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{driving_file, search_index, IrDb};
use datei_store_build::odd::conflict::ConflictMap;
use datei_store_build_testing::support;
use support::Shown;
use tempfile::TempDir;

const NORM: Switches = Switches {
    form: Form::Normalized,
    case: Case::Insensitive,
    fuzzy: false,
};

/// A driving file over `a.xml` and `b.xml`, one `<linkGrp>` per
/// `(id, label, children)`.
fn driving(windows: &[(&str, &str, &str)]) -> String {
    let groups: String = windows
        .iter()
        .map(|(id, n, children)| {
            format!(r##"<linkGrp type="alignment" xml:id="{id}" n="{n}" domains="#wA #wB">{children}</linkGrp>"##)
        })
        .collect();
    format!(
        r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader><fileDesc>
  <titleStmt><title>D</title></titleStmt>
  <sourceDesc><listWit><witness xml:id="wA"/><witness xml:id="wB"/></listWit></sourceDesc>
</fileDesc></teiHeader><standOff>{groups}</standOff></TEI>"##
    )
}

/// A searched `file_driven` view over `a.xml` and `b.xml` with the driving
/// file `windows` and the result sets `sets` (empty for none), indexed.
fn indexed(a: &str, b: &str, windows: &[(&str, &str, &str)], sets: &str) -> (TempDir, IrDb) {
    let config: &[(&str, &str)] = if sets.is_empty() {
        &[]
    } else {
        &[("search.result_sets", sets)]
    };
    indexed_with(a, b, windows, config, &[])
}

/// [`indexed`] with the view's `config` rows and the project's
/// `dimensions` (JSON).
fn indexed_with(
    a: &str,
    b: &str,
    windows: &[(&str, &str, &str)],
    config: &[(&str, &str)],
    dimensions: &[&str],
) -> (TempDir, IrDb) {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    let view = db.ensure_view("Driven").expect("view");
    db.with_lifecycle_tx(|tx| {
        view_config::set::<String>(
            tx,
            view,
            &ViewConfigKey::ViewDisplayUnitKind,
            &DisplayUnitKind::FileDriven.as_sql().to_string(),
        )
    })
    .expect("kind");
    for (i, (path, body)) in [("a.xml", a), ("b.xml", b)].into_iter().enumerate() {
        let sf = db
            .register_source_file(
                &datei_store_build::files::LogicalPath::new(path).unwrap(),
                path,
                ViewFileKind::Tei,
            )
            .expect("register");
        let tei =
            format!(r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body>{body}</body></text></TEI>"#);
        db.load_source_file(sf, &tei, &ConflictMap::default()).expect("load");
        db.bind_view_file(view, sf, ViewFileKind::Tei, i as i32).expect("bind");
    }
    db.with_lifecycle_tx(|tx| driving_file::load(tx.conn(), view, "d.xml", &driving(windows)))
        .expect("load driving file");
    for (key, value) in config {
        db.with_lifecycle_tx(|tx| {
            tx.conn().execute(
                "INSERT OR REPLACE INTO view_config (view_id, key, value) VALUES (?1, ?2, ?3)",
                rusqlite::params![view.0, key, value],
            )?;
            Ok(())
        })
        .expect("config");
    }
    search_index::build(&mut db, |_| {}).expect("build");
    let dimensions: Vec<Dimension> = dimensions.iter().map(|j| serde_json::from_str(j).expect("dimension")).collect();
    db.with_lifecycle_tx(|tx| IrDb::set_search_dimensions_in_conn(tx.conn(), &dimensions))
        .expect("dimensions");
    (dir, db)
}

/// `results` of `input` in the overview, with the values of the stored
/// dimensions, filtered by `selected` (dimension id, value).
fn filtered(db: &mut IrDb, input: &str, selected: &[(&str, &str)]) -> Results {
    db.with_lifecycle_tx(|tx| {
        let conn = tx.conn();
        let dimensions = IrDb::get_search_dimensions_in_conn(conn).expect("dimensions");
        let views: Vec<_> = datei_store_build::ir::db::list_views_with_slug_and_label_in_conn(conn)
            .expect("views")
            .into_iter()
            .map(|(id, ..)| id)
            .collect();
        let values = load_dimension_values(conn, &views, &dimensions, None)
            .expect("load")
            .expect("within the budget");
        let selections: Vec<Selection> = selected
            .iter()
            .map(|(id, value)| Selection {
                dimension: DimensionId::try_from((*id).to_string()).expect("id"),
                values: vec![(*value).to_string()],
            })
            .collect();
        let filter: Option<Filter> = Filter::compile(&values, &selections);
        let profile = IrDb::get_search_profile_in_conn(conn).expect("profile");
        let vocab = Vocabulary::load(conn).expect("load").expect("built");
        let deadline = Instant::now() + BUDGET;
        let words = match search(conn, &vocab, &profile, input, NORM, None, filter.as_ref(), deadline).expect("search")
        {
            SearchOutcome::Matched { words, .. } => words,
            other => panic!("{input}: {other:?}"),
        };
        Ok(results(
            conn,
            NORM.form,
            &words,
            Listing::Overview,
            Some(&values),
            &Default::default(),
            deadline,
        )
        .expect("results")
        .expect("within the budget"))
    })
    .expect("tx")
}

/// Per group of a grouped listing: its label and its entries as
/// `<text> @<window label>`.
fn grouped(listing: &ListingResults) -> Vec<(String, Vec<String>)> {
    match &listing.content {
        Content::Groups(g) => g
            .items
            .iter()
            .map(|g| {
                (
                    g.value.as_ref().map_or(String::new(), |v| v.label.clone()),
                    g.entries
                        .items
                        .iter()
                        .map(|e| {
                            let window = e.route.as_ref().map_or("", |r| r.label.as_str());
                            format!("{} @{window}", listing.entry_text(e))
                        })
                        .collect(),
                )
            })
            .collect(),
        Content::Entries(_) => panic!("a grouped listing"),
    }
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

/// The one listing of the one view.
fn listing(r: &Results) -> &ListingResults {
    assert_eq!(r.views.len(), 1);
    assert_eq!(r.views[0].listings.len(), 1);
    &r.views[0].listings[0]
}

/// Per entry: its text and the window its link opens.
fn linked(listing: &ListingResults) -> Vec<(String, String)> {
    listing
        .shown()
        .into_iter()
        .map(|e: &Entry| {
            let window = e
                .target
                .as_ref()
                .and_then(|t| t.route.window_id.clone())
                .expect("a window link");
            (listing.entry_text(e), window)
        })
        .collect()
}

fn pairs(expected: &[(&str, &str)]) -> Vec<(String, String)> {
    expected.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
}

const LINK: &str = r##"<link xml:id="L" target="a.xml#v1 b.xml#v1"/>"##;

#[test]
fn a_word_in_two_windows_lists_both_windows_in_window_order() {
    let (_dir, mut db) = indexed(
        r#"<ab xml:id="v1">luz</ab><ab xml:id="v2">luz y agua</ab>"#,
        r#"<ab xml:id="v1">agua</ab>"#,
        &[
            ("GEN.1", "Genesis 1", LINK),
            ("GEN.2", "Genesis 2", r##"<ptr xml:id="P" target="a.xml#v2"/>"##),
        ],
        "",
    );
    let r = overview(&mut db, "luz");
    assert_eq!(linked(listing(&r)), pairs(&[("Genesis 1", "GEN.1"), ("Genesis 2", "GEN.2")]));
    let positions: Vec<usize> = listing(&r)
        .shown()
        .iter()
        .map(|e| e.route.as_ref().expect("routable").position)
        .collect();
    assert_eq!(positions, [0, 1]);
    // A window holds every word across its witness files.
    assert_eq!(
        linked(listing(&overview(&mut db, "luz agua"))),
        pairs(&[("Genesis 1", "GEN.1"), ("Genesis 2", "GEN.2")])
    );
}

#[test]
fn windows_declared_in_the_reverse_of_file_order_list_in_window_order() {
    let (_dir, mut db) = indexed(
        r#"<ab xml:id="v1">luz</ab><ab xml:id="v2">luz</ab>"#,
        r#"<ab xml:id="v1">agua</ab>"#,
        &[
            ("later", "Second verse", r##"<ptr xml:id="P" target="a.xml#v2"/>"##),
            ("earlier", "First verse", LINK),
        ],
        "",
    );
    assert_eq!(
        linked(listing(&overview(&mut db, "luz"))),
        pairs(&[("Second verse", "later"), ("First verse", "earlier")])
    );
}

const VERSES: &str = r#"[{"id":"verses","name":"Verses","element":"ab",
    "label":{"attribute":"xml:id"}}]"#;

const DIVS: &str = r#"[{"id":"divs","name":"Divisions","element":"div",
    "label":{"attribute":"xml:id"}}]"#;

#[test]
fn a_verse_shown_in_two_windows_is_two_entries() {
    let (_dir, mut db) = indexed(
        r#"<ab xml:id="v1">luz</ab>"#,
        r#"<ab xml:id="v1">agua</ab>"#,
        &[
            ("w1", "One", LINK),
            ("w2", "Two", r##"<ptr xml:id="P" target="a.xml#v1"/>"##),
        ],
        VERSES,
    );
    assert_eq!(linked(listing(&overview(&mut db, "luz"))), pairs(&[("v1", "w1"), ("v1", "w2")]));
}

#[test]
fn nested_entities_in_two_windows_list_once_per_entity_per_window() {
    let (_dir, mut db) = indexed(
        r#"<div xml:id="outer"><div xml:id="inner"><ab xml:id="v1">luz</ab></div></div>"#,
        r#"<ab xml:id="v1">agua</ab>"#,
        &[
            ("w1", "One", LINK),
            ("w2", "Two", r##"<ptr xml:id="P" target="a.xml#v1"/>"##),
        ],
        DIVS,
    );
    assert_eq!(
        linked(listing(&overview(&mut db, "luz"))),
        pairs(&[("outer", "w1"), ("outer", "w2"), ("inner", "w1"), ("inner", "w2"),])
    );
}

/// An entity holds the words across its whole range, and is listed once
/// per window holding one of its hits, each entry showing that window's.
#[test]
fn an_entity_whose_words_lie_in_two_windows_is_listed_in_each() {
    let (_dir, mut db) = indexed(
        r#"<div xml:id="c1"><ab xml:id="v1">luz</ab><ab xml:id="v2">tinieblas</ab></div>"#,
        r#"<ab xml:id="v1">agua</ab>"#,
        &[
            ("w1", "One", LINK),
            ("w2", "Two", r##"<ptr xml:id="P" target="a.xml#v2"/>"##),
        ],
        DIVS,
    );
    let r = overview(&mut db, "luz tinieblas");
    let divs = listing(&r);
    assert_eq!(linked(divs), pairs(&[("c1", "w1"), ("c1", "w2")]));
    let snippets: Vec<String> = divs
        .shown()
        .iter()
        .map(|e| e.snippet.as_ref().expect("a snippet").text.clone())
        .collect();
    assert_eq!(snippets, ["luz", "tinieblas"]);
}

/// A string crossing from one window into the next: a match at its start
/// lists its entity in the first window, one ending it in both.
#[test]
fn a_crossing_string_lists_an_entity_where_its_match_lies() {
    let (_dir, mut db) = indexed(
        r#"<div xml:id="c"><ab><seg xml:id="s1">eins zw</seg><seg xml:id="s2">ei drei</seg></ab></div>"#,
        r#"<ab xml:id="v1">agua</ab>"#,
        &[
            ("w1", "One", r##"<ptr xml:id="P1" target="a.xml#s1"/>"##),
            ("w2", "Two", r##"<ptr xml:id="P2" target="a.xml#s2"/>"##),
        ],
        DIVS,
    );
    assert_eq!(linked(listing(&overview(&mut db, "eins"))), pairs(&[("c", "w1")]));
    assert_eq!(linked(listing(&overview(&mut db, "zwei"))), pairs(&[("c", "w1"), ("c", "w2")]));
}

/// A string crossing from one window into the next lists the next window
/// only when a match ends it.
#[test]
fn a_crossing_string_lists_the_next_window_only_for_a_match_ending_it() {
    let (_dir, mut db) = indexed(
        r#"<ab><seg xml:id="s1">eins zw</seg><seg xml:id="s2">ei drei</seg></ab>"#,
        r#"<ab xml:id="v1">agua</ab>"#,
        &[
            ("w1", "One", r##"<ptr xml:id="P1" target="a.xml#s1"/>"##),
            (
                "w2",
                "Two",
                r##"<ptr xml:id="P2" target="a.xml#s2"/><link xml:id="L" target="#nil b.xml#v1"/>"##,
            ),
        ],
        "",
    );
    assert_eq!(linked(listing(&overview(&mut db, "eins"))), pairs(&[("One", "w1")]));
    assert_eq!(
        linked(listing(&overview(&mut db, "zwei"))),
        pairs(&[("One", "w1"), ("Two", "w2")])
    );
    assert_eq!(linked(listing(&overview(&mut db, "zwei agua"))), pairs(&[("Two", "w2")]));
}

const WITNESS: &str = r#"{"id":"wit","name":"Witness","element":"div",
    "attr":{"name":"type","equals":"wit"},"label":{"attribute":"n"},"filter":true}"#;
const HAND: &str = r#"{"id":"hand","name":"Hand","element":"hi",
    "label":{"attribute":"n"},"filter":false}"#;

/// Two witnesses: A with v1, B with v1 and v2; w1 aligns the v1s, w2 shows
/// B's v2.
fn witnesses(config: &[(&str, &str)]) -> (TempDir, IrDb) {
    indexed_with(
        r#"<div type="wit" n="A"><ab xml:id="v1">luz</ab></div>"#,
        r#"<div type="wit" n="B"><ab xml:id="v1">luz</ab><ab xml:id="v2">luz</ab></div>"#,
        &[
            ("w1", "One", LINK),
            ("w2", "Two", r##"<ptr xml:id="P" target="b.xml#v2"/>"##),
        ],
        config,
        &[WITNESS],
    )
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

#[test]
fn the_unit_listing_groups_each_window_by_the_values_of_its_matches() {
    let (_dir, mut db) = witnesses(&[("search.unit_listing", r#"{"grouping":"wit"}"#)]);
    let r = filtered(&mut db, "luz", &[]);
    assert_eq!(
        grouped(listing(&r)),
        [
            ("A".to_string(), strings(&["One @One"])),
            ("B".to_string(), strings(&["One @One", "Two @Two"])),
        ]
    );
}

#[test]
fn a_filter_keeps_the_windows_its_matches_lie_in() {
    let (_dir, mut db) = witnesses(&[]);
    let windows = |r: &Results| -> Vec<String> {
        listing(r)
            .shown()
            .iter()
            .map(|e| e.route.as_ref().expect("routable").label.clone())
            .collect()
    };
    assert_eq!(windows(&filtered(&mut db, "luz", &[("wit", "A")])), ["One"]);
    assert_eq!(windows(&filtered(&mut db, "luz", &[("wit", "B")])), ["One", "Two"]);
}

/// An entity listed in two windows lies in a group of a window only where
/// that window's matches hold every word in one value. `c1` holds `luz` in window One, in hand X,
/// and `tinieblas` in window Two, in hand Y: listed for both windows, but neither window's matches
/// hold both words in one hand, so neither entry lies in a group.
#[test]
fn a_window_entry_lies_in_a_group_only_with_every_word_in_its_window_and_value() {
    let sets = r#"[{"id":"divs","name":"Divisions","element":"div",
        "label":{"attribute":"xml:id"},"grouping":"hand"}]"#;
    let (_dir, mut db) = indexed_with(
        r#"<div xml:id="c1"><ab xml:id="v1"><hi n="X">luz</hi></ab><ab xml:id="v2"><hi n="Y">tinieblas</hi></ab></div>"#,
        r#"<ab xml:id="v1">agua</ab>"#,
        &[
            ("w1", "One", LINK),
            ("w2", "Two", r##"<ptr xml:id="P" target="a.xml#v2"/>"##),
        ],
        &[("search.result_sets", sets)],
        &[HAND],
    );
    let r = filtered(&mut db, "luz tinieblas", &[]);
    assert_eq!(listing(&r).total, 2);
    assert!(grouped(listing(&r)).is_empty());
}

#[test]
fn a_listing_counts_its_window_entries() {
    let count = OVERVIEW_ENTRIES + 2;
    let body: String = (0..count).map(|i| format!(r#"<ab xml:id="v{i}">luz</ab>"#)).collect();
    let owned: Vec<(String, String, String)> = (0..count)
        .map(|i| {
            (
                format!("w{i}"),
                format!("W{i}"),
                format!(r##"<ptr xml:id="P{i}" target="a.xml#v{i}"/>"##),
            )
        })
        .collect();
    let windows: Vec<(&str, &str, &str)> = owned.iter().map(|(a, b, c)| (a.as_str(), b.as_str(), c.as_str())).collect();
    let a = format!(r#"<div xml:id="all">{body}</div>"#);
    for sets in ["", DIVS] {
        let (_dir, mut db) = indexed(&a, r#"<ab xml:id="v1">agua</ab>"#, &windows, sets);
        let r = overview(&mut db, "luz");
        assert_eq!(listing(&r).total, count, "{sets}");
        assert_eq!(listing(&r).shown().len(), OVERVIEW_ENTRIES, "{sets}");
    }
}

#[test]
fn an_entry_without_snippets_links_its_window_and_carries_its_label() {
    let sets = r#"[{"id":"divs","name":"Divisions","element":"div",
        "label":{"attribute":"xml:id"},"snippets":{"mode":"off"}}]"#;
    let (_dir, mut db) = indexed(
        r#"<div xml:id="c1"><ab xml:id="v1">luz</ab><ab xml:id="v2">luz</ab></div>"#,
        r#"<ab xml:id="v1">agua</ab>"#,
        &[
            ("w1", "One", LINK),
            ("w2", "Two", r##"<ptr xml:id="P" target="a.xml#v2"/>"##),
        ],
        sets,
    );
    let r = overview(&mut db, "luz");
    let divs = listing(&r);
    assert_eq!(linked(divs), pairs(&[("c1", "w1"), ("c1", "w2")]));
    let labels: Vec<Option<String>> = divs.shown().iter().map(|e| e.unit_label.clone()).collect();
    assert_eq!(labels, [Some("One".into()), Some("Two".into())]);
}

#[test]
fn other_passages_are_listed_per_window() {
    let (_dir, mut db) = indexed(
        r#"<p xml:id="p1">luz</p><p xml:id="p2">luz</p>"#,
        r#"<ab xml:id="v1">agua</ab>"#,
        &[
            ("w1", "One", r##"<ptr xml:id="P1" target="a.xml#p1"/>"##),
            ("w2", "Two", r##"<ptr xml:id="P2" target="a.xml#p2"/>"##),
        ],
        DIVS,
    );
    assert_eq!(
        linked(listing(&overview(&mut db, "luz"))),
        pairs(&[("other: One", "w1"), ("other: Two", "w2")])
    );
}

/// The text each occurrence a landing on the window at `position` marks,
/// its ranges' slices joined; `None` when the landing marks nothing.
fn landed(db: &mut IrDb, input: &str, position: usize) -> Option<Vec<String>> {
    db.with_lifecycle_tx(|tx| {
        let conn = tx.conn();
        let profile = IrDb::get_search_profile_in_conn(conn).expect("profile");
        let vocab = Vocabulary::load(conn).expect("load").expect("built");
        let deadline = Instant::now() + BUDGET;
        let view = datei_store_build::ir::db::list_views_with_slug_and_label_in_conn(conn).expect("views")[0].0;
        let found = landing_marks(
            conn,
            &vocab,
            &profile,
            input,
            NORM,
            view,
            &datei_store_build::ir::view_config::resolve_realisation_render(conn, view, &[]).expect("render"),
            position,
            None,
            None,
            deadline,
        )
        .expect("landing");
        Ok(found.map(|m| {
            m.occurrences
                .iter()
                .map(|o| {
                    o.ranges
                        .iter()
                        .map(|r| {
                            let text: String = conn
                                .query_row("SELECT text_value FROM nodes WHERE id = ?1", [r.node], |row| row.get(0))
                                .expect("text");
                            text.chars().skip(r.start).take(r.end - r.start).collect::<String>()
                        })
                        .collect::<String>()
                })
                .collect()
        }))
    })
    .expect("tx")
}

#[test]
fn a_landing_on_a_window_marks_its_hits_in_every_column() {
    let (_dir, mut db) = indexed(
        r#"<ab xml:id="v1">luz y luz</ab><ab xml:id="v2">luz</ab>"#,
        r#"<ab xml:id="v1">Luz</ab>"#,
        &[
            ("w1", "One", LINK),
            ("w2", "Two", r##"<ptr xml:id="P" target="a.xml#v2"/>"##),
        ],
        "",
    );
    assert_eq!(landed(&mut db, "luz", 0), Some(strings(&["luz", "luz", "Luz"])));
    assert_eq!(landed(&mut db, "luz", 1), Some(strings(&["luz"])));
}

/// A token crossing from one window into the next is marked in both.
#[test]
fn a_token_crossing_into_the_next_window_is_marked_in_both() {
    let (_dir, mut db) = indexed(
        r#"<ab><seg xml:id="s1">eins zw</seg><seg xml:id="s2">ei drei</seg></ab>"#,
        r#"<ab xml:id="v1">agua</ab>"#,
        &[
            ("w1", "One", r##"<ptr xml:id="P1" target="a.xml#s1"/>"##),
            ("w2", "Two", r##"<ptr xml:id="P2" target="a.xml#s2"/>"##),
        ],
        "",
    );
    assert_eq!(landed(&mut db, "zwei", 0), Some(strings(&["zwei"])));
    assert_eq!(landed(&mut db, "zwei", 1), Some(strings(&["zwei"])));
}

/// A verse two windows show is marked in each.
#[test]
fn a_landing_marks_a_verse_in_every_window_showing_it() {
    let (_dir, mut db) = indexed(
        r#"<ab xml:id="v1">luz</ab>"#,
        r#"<ab xml:id="v1">agua</ab>"#,
        &[
            ("w1", "One", LINK),
            ("w2", "Two", r##"<ptr xml:id="P" target="a.xml#v1"/>"##),
        ],
        "",
    );
    assert_eq!(landed(&mut db, "luz", 0), Some(strings(&["luz"])));
    assert_eq!(landed(&mut db, "luz", 1), Some(strings(&["luz"])));
}
