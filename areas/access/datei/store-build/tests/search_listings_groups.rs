//! `search_query::results` listings and groups against built indexes: the
//! unit listing only in a view without a configured set, the unit label of
//! a configured entry, entries placed under the values their counted
//! occurrences lie in, group order, numbers and the overview cut.

use std::num::NonZeroU32;
use std::time::Instant;

use datei_store_build::ir::search_dimensions::{Dimension, DimensionId};
use datei_store_build::ir::search_query::{
    load_dimension_values, results, search, Case, Content, Entry, Filter, Form, Group, GroupKey, Groups, Listing,
    ListingResults, Mark, Page, Results, SearchOutcome, Selection, Switches, Target, UnknownTarget, Vocabulary, BUDGET,
    GROUPS_PER_PAGE, OVERVIEW_ENTRIES, PAGE_ENTRIES, UNITS,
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
const HAND: &str = r#"{"id":"hand","name":"Hand","element":"hi",
    "label":{"attribute":"n"},"filter":false}"#;

const SETS: &str = r#"[
    {"id":"verses","name":"Verses","element":"ab","attr":{"name":"type","equals":"verse"},
     "label":{"attribute":"xml:id"},"grouping":"wit"},
    {"id":"hands","name":"By hand","element":"ab","attr":{"name":"type","equals":"verse"},
     "label":{"attribute":"xml:id"},"grouping":"hand"}]"#;

struct Project {
    _dir: TempDir,
    db: IrDb,
    views: Vec<ViewId>,
    dimensions: Vec<Dimension>,
}

/// A view: its label, whether it is one unit over all its files, the
/// element its files are split at (empty for one unit per file), its
/// `search.result_sets` and `search.unit_listing` (empty for none) and its
/// files' bodies.
struct ViewDef<'a> {
    label: &'a str,
    whole: bool,
    split_at: &'a str,
    sets: &'a str,
    unit_listing: &'a str,
    bodies: Vec<String>,
}

fn view<'a>(label: &'a str, sets: &'a str, bodies: Vec<String>) -> ViewDef<'a> {
    ViewDef {
        label,
        whole: false,
        split_at: "",
        sets,
        unit_listing: "",
        bodies,
    }
}

fn config(db: &mut IrDb, view: ViewId, key: &str, value: &str) {
    db.with_lifecycle_tx(|tx| {
        tx.conn().execute(
            "INSERT OR REPLACE INTO view_config (view_id, key, value) VALUES (?1, ?2, ?3)",
            rusqlite::params![view.0, key, value],
        )?;
        Ok(())
    })
    .expect("config");
}

fn indexed(defs: &[ViewDef], dimensions: &[&str]) -> Project {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    let mut views = Vec::new();
    let mut count = 0;
    for def in defs {
        let view = db.ensure_view(def.label).expect("view");
        for (i, body) in def.bodies.iter().enumerate() {
            let path = format!("{count}.xml");
            count += 1;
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
            if !def.split_at.is_empty() {
                db.with_lifecycle_tx(|tx| {
                    for (key, value) in [("mode", "per_element"), ("split_element", def.split_at)] {
                        tx.conn().execute(
                            "INSERT INTO view_config (view_id, key, value) VALUES (?1, ?2, ?3)",
                            rusqlite::params![view.0, format!("split_config.{}.{key}", sf.0), value],
                        )?;
                    }
                    Ok(())
                })
                .expect("split");
            }
        }
        if def.whole {
            config(&mut db, view, "view.chunking", "none");
        }
        if !def.sets.is_empty() {
            config(&mut db, view, "search.result_sets", def.sets);
        }
        if !def.unit_listing.is_empty() {
            config(&mut db, view, "search.unit_listing", def.unit_listing);
        }
        db.rebuild_route_map(view).expect("route map");
        db.materialise_layer_b_identity(view).expect("layer b");
        views.push(view);
    }
    search_index::build(&mut db, |_| {}).expect("build");
    let dimensions: Vec<Dimension> = dimensions.iter().map(|j| serde_json::from_str(j).expect("dimension")).collect();
    db.with_lifecycle_tx(|tx| IrDb::set_search_dimensions_in_conn(tx.conn(), &dimensions))
        .expect("dimensions");
    Project { _dir: dir, db, views, dimensions }
}

/// `results` of `input` with the values of the stored dimensions;
/// `capped` makes the first word's term cap drop terms; `selected` filters.
fn listed(p: &mut Project, input: &str, selected: &[(&str, &str)], capped: bool, listing: Listing<'_>) -> Results {
    let views = p.views.clone();
    let dimensions = p.dimensions.clone();
    p.db.with_lifecycle_tx(|tx| {
        let conn = tx.conn();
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
        let filter = Filter::compile(&values, &selections);
        let profile = IrDb::get_search_profile_in_conn(conn).expect("profile");
        let vocab = Vocabulary::load(conn).expect("load").expect("built");
        let deadline = Instant::now() + BUDGET;
        let mut words =
            match search(conn, &vocab, &profile, input, NORM, None, filter.as_ref(), deadline).expect("search") {
                SearchOutcome::Matched { words, .. } => words,
                other => panic!("{input}: {other:?}"),
            };
        if capped {
            words[0].terms.matched = 1_200;
            words[0].terms.used = 1_000;
        }
        Ok(
            results(conn, NORM.form, &words, listing, Some(&values), &Default::default(), deadline)
                .expect("results")
                .expect("within the budget"),
        )
    })
    .expect("tx")
}

fn overview(p: &mut Project, input: &str) -> Results {
    listed(p, input, &[], false, Listing::Overview)
}

fn listing<'r>(r: &'r Results, view: &str, id: &str) -> &'r ListingResults {
    r.views
        .iter()
        .find(|v| v.label == view)
        .unwrap_or_else(|| panic!("view {view}"))
        .listings
        .iter()
        .find(|l| l.id == id)
        .unwrap_or_else(|| panic!("listing {id}"))
}

fn groups(l: &ListingResults) -> &[Group] {
    match &l.content {
        Content::Groups(g) => &g.items,
        Content::Entries(_) => panic!("a grouped listing"),
    }
}

/// Per group: its label (`None` without a value), its total and the texts
/// of its entries shown.
fn shape(l: &ListingResults) -> Vec<(Option<String>, usize, Vec<String>)> {
    groups(l)
        .iter()
        .map(|g| {
            (
                g.value.as_ref().map(|v| v.label.clone()),
                g.entries.total,
                g.entries.items.iter().map(|e| l.entry_text(e)).collect(),
            )
        })
        .collect()
}

fn verse(id: &str, text: &str) -> String {
    format!(r#"<ab type="verse" xml:id="{id}">{text}</ab>"#)
}

fn names(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

/// A Bibles-shaped project: an unwitnessed verse first in display order,
/// Ferrara with twelve verses, Amsterdam with three verses, a verse with
/// two hands and a loose paragraph; and a plain view of two units.
fn bibles() -> Project {
    let ferrara: String = (1..=12).map(|i| verse(&format!("F.{i}"), "ojo")).collect();
    let amsterdam = format!(
        r#"<div type="wit" n="Amsterdam">{}{}{}{}<p>ojo fuera</p></div>"#,
        verse("A.1", "ojo"),
        verse("A.2", "ojo"),
        verse("A.3", "ojo"),
        verse("A.4", r#"ojo <hi n="z">ojo</hi> y <hi n="a">ojo</hi>"#),
    );
    indexed(
        &[
            view(
                "Reading text",
                SETS,
                vec![
                    verse("X.1", "ojo suelto"),
                    format!(r#"<div type="wit" n="Ferrara">{ferrara}</div>"#),
                    amsterdam,
                ],
            ),
            view("Plain", "", vec!["<p>ojo uno</p>".into(), "<p>ojo dos</p>".into()]),
        ],
        &[WITNESS, HAND],
    )
}

#[test]
fn verses_group_by_witness_with_the_first_ten_per_group_and_every_group_total() {
    let mut p = bibles();
    let r = overview(&mut p, "ojo");
    let verses = listing(&r, "Reading text", "verses");
    assert_eq!((verses.total, verses.at_least), (18, false));
    let g = shape(verses);
    let ferrara: Vec<String> = (1..=OVERVIEW_ENTRIES).map(|i| format!("F.{i}")).collect();
    assert_eq!(g[0], (Some("Ferrara".into()), 12, ferrara));
    // A short group lists every entry; the loose paragraph follows the
    // entities.
    assert_eq!(
        g[1],
        (
            Some("Amsterdam".into()),
            5,
            names(&["A.1", "A.2", "A.3", "A.4", "other: Chunk 3"])
        )
    );
    // The entries in no witness come last, although they come first in the
    // display order.
    assert_eq!(g[2], (None, 1, names(&["X.1"])));
    assert_eq!(g.len(), 3);
    assert!(groups(verses).iter().all(|g| g.dimension.as_str() == "wit"));
    assert_eq!(groups(verses)[0].value.as_ref().map(|v| v.value.as_str()), Some("Ferrara"));
}

#[test]
fn an_entry_in_several_groups_appears_in_each_and_counts_once_in_the_listing() {
    let mut p = bibles();
    let r = overview(&mut p, "ojo");
    let hands = listing(&r, "Reading text", "hands");
    assert_eq!(hands.total, 18);
    let g = shape(hands);
    // Both hands first appear at A.4: the tie follows the values' order
    // (document order of first occurrence), not their labels.
    assert_eq!(g[0], (Some("z".into()), 1, names(&["A.4"])));
    assert_eq!(g[1], (Some("a".into()), 1, names(&["A.4"])));
    // A.4's first `ojo` lies in no hand: A.4 is in the group of no value
    // too, with the seventeen entries in no hand.
    assert_eq!(g[2].0, None);
    assert_eq!(g[2].1, 18);
    assert_eq!(g.len(), 3);
    let in_groups: usize = g.iter().map(|g| g.1).sum();
    assert_eq!(in_groups, hands.total + 2);
}

/// A group holds an entry only where every query word has an occurrence,
/// as the search found the entry: `y` and the first `ojo` of A.4 lie in no
/// hand, the other two `ojo` in `z` and in `a`, so for `ojo y` A.4 lies in
/// the group of no value alone.
#[test]
fn a_group_holds_an_entry_only_with_every_word_in_its_value() {
    let mut p = bibles();
    let r = overview(&mut p, "ojo y");
    let hands = listing(&r, "Reading text", "hands");
    assert_eq!(shape(hands), [(None, 1, names(&["A.4"]))]);
}

/// An entry whose words meet only across groups lies in none: found, and
/// counted in the listing, but no group pretends to hold every word.
#[test]
fn an_entry_whose_words_meet_only_across_groups_lies_in_no_group() {
    let mut p = indexed(
        &[view(
            "Reading text",
            SETS,
            vec![verse("A.1", r#"<hi n="z">ojo</hi> <hi n="a">luz</hi>"#)],
        )],
        &[WITNESS, HAND],
    );
    let r = overview(&mut p, "ojo luz");
    let hands = listing(&r, "Reading text", "hands");
    assert_eq!(hands.total, 1);
    assert!(shape(hands).is_empty(), "{:?}", shape(hands));
}

#[test]
fn a_view_with_a_configured_listing_lists_no_unit_listing_and_one_without_lists_its_units() {
    let mut p = bibles();
    let r = overview(&mut p, "ojo");
    let configured = &r.views[0];
    assert_eq!(configured.label, "Reading text");
    let ids: Vec<&str> = configured.listings.iter().map(|l| l.id.as_str()).collect();
    assert_eq!(ids, ["verses", "hands"]);
    assert!(configured.listings.iter().all(|l| !l.unit_listing));
    assert_eq!(configured.entries_total, None);
    let names: Vec<&str> = configured.listings.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names, ["Verses", "By hand"]);

    let plain = &r.views[1];
    assert_eq!(plain.listings.len(), 1);
    let units = &plain.listings[0];
    assert_eq!((units.id.as_str(), units.name.as_str()), (UNITS, "Plain"));
    assert!(units.unit_listing);
    assert_eq!(units.total, 2);
    assert_eq!(plain.entries_total, Some(2));
    let Content::Entries(entries) = &units.content else {
        panic!("a plain listing");
    };
    assert_eq!(entries.total, 2);
    assert_eq!(units.entry_text(&entries.items[0]), "Chunk 1");
}

#[test]
fn a_configured_entry_carries_its_units_label_and_a_unit_has_none() {
    let mut p = bibles();
    let r = overview(&mut p, "ojo");
    let verses = listing(&r, "Reading text", "verses");
    let label = |g: &Group, i: usize| g.entries.items[i].unit_label.clone();
    let g = groups(verses);
    assert_eq!(label(&g[0], 0).as_deref(), Some("Chunk 2"));
    assert_eq!(label(&g[1], 0).as_deref(), Some("Chunk 3"));
    assert_eq!(label(&g[2], 0).as_deref(), Some("Chunk 1"));
    for e in verses.shown() {
        assert_eq!(e.unit_label, e.route.as_ref().map(|route| route.label.clone()));
    }
    let units = listing(&r, "Plain", UNITS);
    assert!(units.shown().iter().all(|e| e.unit_label.is_none()));
}

#[test]
fn a_witness_filter_leaves_nothing_under_the_other_witnesses() {
    let mut p = bibles();
    let r = listed(&mut p, "ojo", &[("wit", "Amsterdam")], false, Listing::Overview);
    let verses = listing(&r, "Reading text", "verses");
    assert_eq!(verses.total, 5);
    let g = shape(verses);
    assert_eq!(g.len(), 1);
    assert_eq!(g[0].0.as_deref(), Some("Amsterdam"));
    assert_eq!(g[0].1, 5);
}

#[test]
fn a_term_cap_makes_every_number_of_a_listing_and_its_groups_lower_bounds() {
    let mut p = bibles();
    let r = listed(&mut p, "ojo", &[], true, Listing::Overview);
    assert!(r.incomplete());
    let lists: Vec<&ListingResults> = r.views.iter().flat_map(|v| &v.listings).collect();
    assert_eq!(lists.len(), 3);
    for l in &lists {
        assert!(l.at_least, "{}", l.id);
    }
    // The view's total is its one listing's, and a group's total is
    // counted like its listing's: all carry the listing's flag.
    let plain = &r.views[1];
    assert_eq!(plain.entries_total, Some(plain.listings[0].total));
    assert!(plain.listings[0].at_least);
    let verses = listing(&r, "Reading text", "verses");
    assert!(verses.at_least);
    assert!(groups(verses).iter().all(|g| g.entries.total > 0));

    let r = overview(&mut p, "ojo");
    assert!(!r.incomplete());
    assert!(r.views.iter().flat_map(|v| &v.listings).all(|l| !l.at_least));
}

#[test]
fn the_unit_listing_groups_by_its_grouping_and_places_an_entry_by_its_occurrences() {
    let whole = |label| ViewDef {
        whole: true,
        unit_listing: r#"{"grouping":"wit"}"#,
        ..view(
            label,
            "",
            vec![
                r#"<div type="wit" n="A"><p>ojo</p></div>"#.into(),
                r#"<div type="wit" n="B"><p>ojo</p></div>"#.into(),
            ],
        )
    };
    let mut p = indexed(
        &[
            whole("Edition"),
            ViewDef {
                unit_listing: r#"{"grouping":"hand"}"#,
                ..view(
                    "Hands",
                    "",
                    vec![r#"<p>ojo <hi n="a">uno</hi> ojo <hi n="b">dos ojo</hi></p>"#.into()],
                )
            },
        ],
        &[WITNESS, HAND],
    );
    let r = overview(&mut p, "ojo");
    // One unit over two witnesses: in both groups, once in the numbers of
    // the listing and the view.
    let edition = &r.views[0];
    let units = &edition.listings[0];
    assert_eq!((units.total, edition.entries_total), (1, Some(1)));
    assert_eq!(
        shape(units),
        [
            (Some("A".into()), 1, names(&["Edition"])),
            (Some("B".into()), 1, names(&["Edition"]))
        ]
    );
    // A row a value boundary splits is placed by its occurrences: an `ojo`
    // lies in `b` and two in no hand, so the unit lies in `b` and in the
    // group of no value, and in no group of `a`.
    let hands = listing(&r, "Hands", UNITS);
    assert_eq!(
        shape(hands),
        [
            (Some("b".into()), 1, names(&["Chunk 1"])),
            (None, 1, names(&["Chunk 1"]))
        ]
    );
}

#[test]
fn a_listing_without_the_values_of_its_grouping_is_plain() {
    let mut p = bibles();
    let views = p.views.clone();
    let r =
        p.db.with_lifecycle_tx(|tx| {
            let conn = tx.conn();
            let profile = IrDb::get_search_profile_in_conn(conn).expect("profile");
            let vocab = Vocabulary::load(conn).expect("load").expect("built");
            let deadline = Instant::now() + BUDGET;
            let SearchOutcome::Matched { words, .. } =
                search(conn, &vocab, &profile, "ojo", NORM, Some(&views), None, deadline).expect("search")
            else {
                panic!("ojo matches");
            };
            Ok(
                results(conn, NORM.form, &words, Listing::Overview, None, &Default::default(), deadline)
                    .expect("results")
                    .expect("within the budget"),
            )
        })
        .expect("tx");
    let verses = listing(&r, "Reading text", "verses");
    let Content::Entries(entries) = &verses.content else {
        panic!("a plain listing");
    };
    assert_eq!((entries.total, entries.items.len()), (18, OVERVIEW_ENTRIES));
}

/// A view of one file split at its `pb`s, its units grouped by hand.
fn split_view<'a>(label: &'a str, body: &str) -> ViewDef<'a> {
    ViewDef {
        split_at: "pb",
        unit_listing: r#"{"grouping":"hand"}"#,
        ..view(label, "", vec![body.to_string()])
    }
}

#[test]
fn a_crossing_row_places_its_last_unit_only_by_the_occurrences_ending_the_row() {
    // Both rows end in `gamma`, whose last characters lie in the next
    // unit. In "Inside" a hand holds the whole row; in "Boundary" a hand
    // starts inside it, so its occurrences are placed one by one.
    let inside = r#"<p>alpha<pb n="1"/><hi n="a">rot ga<pb n="2" break="no"/>mma</hi></p>"#;
    let boundary = r#"<p>alpha<pb n="1"/>rot <hi n="a">ga<pb n="2" break="no"/>mma</hi></p>"#;
    let mut p = indexed(
        &[split_view("Inside", inside), split_view("Boundary", boundary)],
        &[WITNESS, HAND],
    );
    // `rot` does not end the row: only its first unit lists it.
    let r = overview(&mut p, "rot");
    assert_eq!(
        shape(listing(&r, "Inside", UNITS)),
        [(Some("a".into()), 1, names(&["Chunk 1"]))]
    );
    assert_eq!(shape(listing(&r, "Boundary", UNITS)), [(None, 1, names(&["Chunk 1"]))]);
    // `gamma` ends the row: both units lie in its hand.
    let r = overview(&mut p, "gamma");
    for view in ["Inside", "Boundary"] {
        assert_eq!(
            shape(listing(&r, view, UNITS)),
            [(Some("a".into()), 2, names(&["Chunk 1", "Chunk 2"]))],
            "{view}"
        );
    }
}

/// The listing `id` of the first view shown on its own: one `group`
/// (`None` for the listing) at entry page `page`, or the listing's page of
/// groups `groups_page`.
fn targeted(
    p: &mut Project,
    input: &str,
    id: &str,
    group: Option<GroupKey<'_>>,
    page: Option<u32>,
    groups_page: Option<u32>,
) -> Results {
    let slug = overview(p, input).views[0].slug.clone();
    listed(
        p,
        input,
        &[],
        false,
        Listing::Target(Target {
            view: Some(&slug),
            listing: id,
            group,
            page: page.and_then(NonZeroU32::new),
            groups_page: groups_page.and_then(NonZeroU32::new),
        }),
    )
}

fn groups_of(l: &ListingResults) -> &Groups {
    match &l.content {
        Content::Groups(g) => g,
        Content::Entries(_) => panic!("a grouped listing"),
    }
}

/// (page number, page count, resolved from) of a page.
fn numbers(page: &Page) -> (usize, usize, Option<u32>) {
    (page.number, page.count, page.resolved_from)
}

#[test]
fn a_targeted_listing_pages_through_its_groups_by_ten_and_the_group_without_a_value_is_last() {
    let mut p = many_witnesses(25, true);
    let mut seen = Vec::new();
    for (asked, shown) in [(1, 10), (2, 10), (3, 6)] {
        let r = targeted(&mut p, "ojo", "verses", None, None, Some(asked));
        let g = groups_of(listing(&r, "Reading text", "verses"));
        assert_eq!(g.total, 26);
        let page = g.page.as_ref().expect("a page of groups");
        assert_eq!(numbers(page), (asked as usize, 3, None));
        assert_eq!(g.items.len(), shown);
        for group in &g.items {
            assert_eq!(group.entries.page, None);
            assert!(group.entries.items.len() <= OVERVIEW_ENTRIES);
            seen.push(group.value.as_ref().map(|v| v.label.clone()));
        }
    }
    let mut expected: Vec<_> = (1..=25).map(|w| Some(format!("W{w}"))).collect();
    expected.push(None);
    assert_eq!(seen, expected);

    // Past the last: the last page, reporting the one asked.
    let r = targeted(&mut p, "ojo", "verses", None, None, Some(9));
    let g = groups_of(listing(&r, "Reading text", "verses"));
    assert_eq!(numbers(g.page.as_ref().unwrap()), (3, 3, Some(9)));

    // The overview shows the first page of groups.
    let r = overview(&mut p, "ojo");
    let g = groups_of(listing(&r, "Reading text", "verses"));
    assert_eq!(numbers(g.page.as_ref().unwrap()), (1, 3, None));
}

/// One witness of `n` verses after an unwitnessed verse.
fn one_long_witness(n: usize) -> Project {
    let verses: String = (1..=n).map(|i| verse(&format!("W.{i}"), "ojo")).collect();
    indexed(
        &[view(
            "Reading text",
            SETS,
            vec![
                verse("X.1", "ojo suelto"),
                format!(r#"<div type="wit" n="W">{verses}</div>"#),
            ],
        )],
        &[WITNESS, HAND],
    )
}

#[test]
fn a_targeted_group_pages_its_entries_by_fifty_alone() {
    let mut p = one_long_witness(60);
    let key = Some(GroupKey::Value("W"));
    for (asked, number, first, shown, from) in [
        (None, 1, "W.1", PAGE_ENTRIES, None),
        (Some(2), 2, "W.51", 10, None),
        (Some(7), 2, "W.51", 10, Some(7)),
    ] {
        let r = targeted(&mut p, "ojo", "verses", key, asked, None);
        assert_eq!(r.unknown_target, None);
        let verses = listing(&r, "Reading text", "verses");
        let g = groups_of(verses);
        // One group on its own: no page of groups.
        assert_eq!((g.total, g.page.as_ref(), g.items.len()), (2, None, 1));
        let group = &g.items[0];
        assert_eq!(group.value.as_ref().map(|v| v.value.as_str()), Some("W"));
        assert_eq!(group.entries.total, 60);
        let page = group.entries.page.as_ref().expect("a page of entries");
        assert_eq!(numbers(page), (number, 2, from));
        assert_eq!(group.entries.items.len(), shown);
        assert_eq!(verses.entry_text(&group.entries.items[0]), first);
    }
    // A target shows its listing alone.
    let r = targeted(&mut p, "ojo", "verses", key, Some(2), None);
    assert_eq!(r.views.len(), 1);
    let ids: Vec<&str> = r.views[0].listings.iter().map(|l| l.id.as_str()).collect();
    assert_eq!(ids, ["verses"]);
    // The view's number stays that of a view of two listings.
    assert_eq!(r.views[0].entries_total, None);
}

#[test]
fn the_group_of_no_value_is_a_target_of_its_own() {
    let mut p = one_long_witness(3);
    let r = targeted(&mut p, "ojo", "verses", Some(GroupKey::NoValue), None, None);
    assert_eq!(r.unknown_target, None);
    let verses = listing(&r, "Reading text", "verses");
    let g = groups_of(verses);
    assert_eq!(g.items.len(), 1);
    assert_eq!(g.items[0].value, None);
    let texts: Vec<String> = g.items[0].entries.items.iter().map(|e| verses.entry_text(e)).collect();
    assert_eq!(texts, ["X.1"]);
    assert_eq!(numbers(g.items[0].entries.page.as_ref().unwrap()), (1, 1, None));
}

#[test]
fn an_unknown_listing_or_group_is_reported_and_the_target_falls_back() {
    let mut p = bibles();
    let overview_verses = listing(&overview(&mut p, "ojo"), "Reading text", "verses").clone();

    // An unknown listing: every listing as in the overview.
    let r = targeted(&mut p, "ojo", "nowhere", None, Some(2), None);
    assert_eq!(r.unknown_target, Some(UnknownTarget::Listing("nowhere".into())));
    assert_eq!(listing(&r, "Reading text", "verses"), &overview_verses);

    // A value the grouping does not have: the listing, its entry page
    // dropped.
    let r = targeted(&mut p, "ojo", "verses", Some(GroupKey::Value("Nowhere")), Some(2), None);
    assert_eq!(r.unknown_target, Some(UnknownTarget::Group("Nowhere".into())));
    assert_eq!(listing(&r, "Reading text", "verses"), &overview_verses);

    // A view with configured listings has no unit listing.
    let r = targeted(&mut p, "ojo", UNITS, Some(GroupKey::NoValue), None, None);
    assert_eq!(r.unknown_target, Some(UnknownTarget::Listing(UNITS.into())));
}

#[test]
fn a_group_without_entries_in_this_search_shows_its_listing_without_a_report() {
    let mut p = bibles();
    // `fuera` lies only in Amsterdam: Ferrara is a value without entries.
    let r = targeted(&mut p, "fuera", "verses", Some(GroupKey::Value("Ferrara")), Some(3), None);
    assert_eq!(r.unknown_target, None);
    let g = groups_of(listing(&r, "Reading text", "verses"));
    assert!(g.page.is_some());
    assert_eq!(
        g.items
            .iter()
            .map(|g| g.value.as_ref().map(|v| v.label.as_str()))
            .collect::<Vec<_>>(),
        [Some("Amsterdam")]
    );
}

#[test]
fn a_group_asked_of_a_plain_listing_is_reported_and_the_listing_paged() {
    let mut p = indexed(
        &[view(
            "Text",
            r#"[{"id":"verses","name":"Verses","element":"ab","attr":{"name":"type","equals":"verse"},
                "label":{"attribute":"xml:id"}}]"#,
            vec![verse("V.1", "ojo")],
        )],
        &[],
    );
    let r = targeted(&mut p, "ojo", "verses", Some(GroupKey::Value("x")), Some(4), None);
    assert_eq!(r.unknown_target, Some(UnknownTarget::Group("x".into())));
    let Content::Entries(e) = &listing(&r, "Text", "verses").content else {
        panic!("a plain listing");
    };
    // The group's page went with it.
    assert_eq!(numbers(e.page.as_ref().unwrap()), (1, 1, None));
}

#[test]
fn a_group_wins_over_a_page_of_groups_and_no_value_without_entries_shows_the_listing() {
    let mut p = many_witnesses(25, false);
    // With a group, the page of groups is not used.
    let r = targeted(&mut p, "ojo", "verses", Some(GroupKey::Value("W12")), None, Some(3));
    let g = groups_of(listing(&r, "Reading text", "verses"));
    assert_eq!((g.page.as_ref(), g.items.len()), (None, 1));
    assert_eq!(g.items[0].value.as_ref().unwrap().value, "W12");

    // No entry lies in no value: the listing at its page of groups.
    let r = targeted(&mut p, "ojo", "verses", Some(GroupKey::NoValue), Some(2), Some(2));
    assert_eq!(r.unknown_target, None);
    let g = groups_of(listing(&r, "Reading text", "verses"));
    assert_eq!(numbers(g.page.as_ref().unwrap()), (2, 3, None));
    assert!(g.items.iter().all(|g| g.entries.page.is_none()));
}

#[test]
fn a_target_in_a_view_without_entries_reports_only_an_unknown_listing() {
    let mut p = indexed(
        &[
            view("Text", "", vec![verse("V.1", "ojo")]),
            view("Empty", "", vec![verse("E.1", "nada")]),
        ],
        &[],
    );
    let slug =
        p.db.with_lifecycle_tx(|tx| Ok(support::slug(tx.conn(), p.views[1])))
            .expect("slug");
    let r = listed(&mut p, "ojo", &[], false, support::target(Some(&slug), "nowhere", None));
    assert_eq!(r.unknown_target, Some(UnknownTarget::Listing("nowhere".into())));
    let r = listed(&mut p, "ojo", &[], false, support::target(Some(&slug), UNITS, Some(2)));
    assert_eq!(r.unknown_target, None);
    assert_eq!(r.views.len(), 1);
}

#[test]
fn the_group_of_no_value_asked_of_a_plain_listing_is_reported_as_the_empty_value() {
    let mut p = indexed(&[view("Text", "", vec![verse("V.1", "ojo")])], &[]);
    let r = targeted(&mut p, "ojo", UNITS, Some(GroupKey::NoValue), None, None);
    assert_eq!(r.unknown_target, Some(UnknownTarget::Group(String::new())));
}

#[test]
fn a_grouped_unit_listing_pages_one_group() {
    let body: String = (1..=3)
        .map(|i| format!(r#"<pb n="{i}"/><div type="wit" n="A"><p>ojo</p></div>"#))
        .collect();
    let mut p = indexed(
        &[ViewDef {
            split_at: "pb",
            unit_listing: r#"{"grouping":"wit"}"#,
            ..view("Units", "", vec![body])
        }],
        &[WITNESS],
    );
    let r = targeted(&mut p, "ojo", UNITS, Some(GroupKey::Value("A")), None, None);
    assert_eq!(r.unknown_target, None);
    let units = listing(&r, "Units", UNITS);
    let g = groups_of(units);
    assert_eq!(g.items.len(), 1);
    assert_eq!(g.items[0].entries.total, 3);
    assert_eq!(numbers(g.items[0].entries.page.as_ref().unwrap()), (1, 1, None));
}

#[test]
fn a_group_of_fifty_entries_is_one_page_and_of_fifty_one_two() {
    for (n, count, last) in [(50, 1, 50), (51, 2, 1)] {
        let mut p = one_long_witness(n);
        let r = targeted(&mut p, "ojo", "verses", Some(GroupKey::Value("W")), Some(9), None);
        let g = groups_of(listing(&r, "Reading text", "verses"));
        let entries = &g.items[0].entries;
        assert_eq!(numbers(entries.page.as_ref().unwrap()), (count, count, Some(9)), "{n}");
        assert_eq!(entries.items.len(), last, "{n}");
    }
}

#[test]
fn an_unknown_group_is_reported_even_where_the_listing_has_no_entry() {
    let mut p = bibles();
    let slug =
        p.db.with_lifecycle_tx(|tx| Ok(support::slug(tx.conn(), p.views[0])))
            .expect("slug");
    let at = |group, page| {
        Listing::Target(Target {
            view: Some(&slug),
            listing: "hands",
            group,
            page,
            groups_page: None,
        })
    };
    // `uno` lies only in "Plain": "Reading text" has no entry.
    let r = listed(&mut p, "uno", &[], false, at(Some(GroupKey::Value("Nowhere")), None));
    assert_eq!(r.unknown_target, Some(UnknownTarget::Group("Nowhere".into())));
    // A known listing without an entry in this search: the overview, no
    // report.
    let r = listed(&mut p, "uno", &[], false, at(None, NonZeroU32::new(2)));
    assert_eq!(r.unknown_target, None);
    let labels: Vec<&str> = r.views.iter().map(|v| v.label.as_str()).collect();
    assert_eq!(labels, ["Plain"]);
}

#[test]
fn an_unknown_group_of_a_grouped_unit_listing_is_reported() {
    let body: String = (1..=3)
        .map(|i| format!(r#"<pb n="{i}"/><div type="wit" n="A"><p>ojo</p></div>"#))
        .collect();
    let mut p = indexed(
        &[ViewDef {
            split_at: "pb",
            unit_listing: r#"{"grouping":"wit"}"#,
            ..view("Units", "", vec![body])
        }],
        &[WITNESS],
    );
    let r = targeted(&mut p, "ojo", UNITS, Some(GroupKey::Value("Nowhere")), Some(2), None);
    assert_eq!(r.unknown_target, Some(UnknownTarget::Group("Nowhere".into())));
    let g = groups_of(listing(&r, "Units", UNITS));
    assert_eq!(numbers(g.page.as_ref().unwrap()), (1, 1, None));
}

#[test]
fn a_group_asked_without_the_values_of_its_grouping_is_reported() {
    let mut p = bibles();
    let views = p.views.clone();
    let r =
        p.db.with_lifecycle_tx(|tx| {
            let conn = tx.conn();
            let slug = support::slug(conn, views[0]);
            let profile = IrDb::get_search_profile_in_conn(conn).expect("profile");
            let vocab = Vocabulary::load(conn).expect("load").expect("built");
            let deadline = Instant::now() + BUDGET;
            let SearchOutcome::Matched { words, .. } =
                search(conn, &vocab, &profile, "ojo", NORM, None, None, deadline).expect("search")
            else {
                panic!("ojo matches");
            };
            let target = Listing::Target(Target {
                view: Some(&slug),
                listing: "verses",
                group: Some(GroupKey::Value("Ferrara")),
                page: None,
                groups_page: None,
            });
            Ok(results(conn, NORM.form, &words, target, None, &Default::default(), deadline)
                .expect("results")
                .expect("within the budget"))
        })
        .expect("tx");
    assert_eq!(r.unknown_target, Some(UnknownTarget::Group("Ferrara".into())));
}

#[test]
fn an_entry_on_its_group_s_page_shows_only_its_hits_in_the_value() {
    let mut p = bibles();
    let r = targeted(&mut p, "ojo", "hands", Some(GroupKey::Value("a")), None, None);
    let hands = listing(&r, "Reading text", "hands");
    let g = groups_of(hands);
    let entry = &g.items[0].entries.items[0];
    assert_eq!(hands.entry_text(entry), "A.4");
    assert_eq!(entry.snippet.as_ref().expect("a snippet").marks.len(), 1);
}

/// A.4 holds `ojo` outside every hand, in hand `z` and in hand `a`: under
/// each hand it shows that hand's `ojo` alone, and links to it.
#[test]
fn an_entry_in_two_groups_shows_under_each_its_hits_in_that_value() {
    let mut p = bibles();
    let r = overview(&mut p, "ojo");
    let hands = listing(&r, "Reading text", "hands");
    let g = groups(hands);
    let (z, a) = (&g[0].entries.items[0], &g[1].entries.items[0]);
    let marks = |e: &Entry| e.snippet.as_ref().expect("a snippet").marks.clone();
    let (z_marks, a_marks) = (marks(z), marks(a));
    assert_eq!((z_marks.len(), a_marks.len()), (1, 1));
    let text = &z.snippet.as_ref().expect("a snippet").text;
    let at = |m: &[Mark]| text.chars().take(m[0].start).count();
    assert!(at(&z_marks) < at(&a_marks), "{text}: z's ojo precedes a's");
    let occurrence = |e: &Entry| e.target.as_ref().expect("a target").occurrence;
    assert_ne!(occurrence(z), occurrence(a));
}

/// With snippets off a group's entry still links to its hit in the value,
/// and an element snippet marks only the hits in the value.
#[test]
fn a_group_s_link_and_element_marks_take_only_its_value() {
    let sets = r#"[
        {"id":"links","name":"Links","element":"ab","attr":{"name":"type","equals":"verse"},
         "label":{"attribute":"xml:id"},"grouping":"hand","snippets":{"mode":"off"}},
        {"id":"whole","name":"Whole","element":"ab","attr":{"name":"type","equals":"verse"},
         "label":{"attribute":"xml:id"},"grouping":"hand",
         "snippets":{"mode":"element","max_chars":300}}]"#;
    let mut p = indexed(
        &[view(
            "Reading text",
            sets,
            vec![verse("A.4", r#"ojo <hi n="z">ojo</hi> y <hi n="a">ojo</hi>"#)],
        )],
        &[HAND],
    );
    let r = overview(&mut p, "ojo");
    let links = groups(listing(&r, "Reading text", "links"));
    let occurrence = |e: &Entry| e.target.as_ref().expect("a target").occurrence;
    assert_ne!(occurrence(&links[0].entries.items[0]), occurrence(&links[1].entries.items[0]));
    for g in groups(listing(&r, "Reading text", "whole")) {
        let marks = &g.entries.items[0].snippet.as_ref().expect("a snippet").marks;
        assert_eq!(marks.len(), 1, "{:?}", g.value);
    }
}

#[test]
fn a_target_without_a_view_shows_the_first_view_whose_listing_has_an_entry() {
    let sets = r#"[{"id":"paras","name":"Paras","element":"p","label":{"attribute":"n"}}]"#;
    // Both words lie in "Split", but in different paragraphs.
    let mut p = indexed(
        &[
            view("Split", sets, vec![r#"<p n="1">rot</p><p n="2">gelb</p>"#.into()]),
            view("Both", sets, vec![r#"<p n="3">rot gelb</p>"#.into()]),
        ],
        &[],
    );
    let r = listed(
        &mut p,
        "rot gelb",
        &[],
        false,
        Listing::Target(Target {
            view: None,
            listing: "paras",
            group: None,
            page: None,
            groups_page: None,
        }),
    );
    assert_eq!(r.unknown_target, None);
    let labels: Vec<&str> = r.views.iter().map(|v| v.label.as_str()).collect();
    assert_eq!(labels, ["Both"]);
    let Content::Entries(e) = &r.views[0].listings[0].content else {
        panic!("a plain listing");
    };
    assert!(e.page.is_some());
}

/// A project of `witnesses` witnesses of twelve verses each, with an
/// unwitnessed verse first when `loose`.
fn many_witnesses(witnesses: usize, loose: bool) -> Project {
    let mut bodies = Vec::new();
    if loose {
        bodies.push(verse("X.1", "ojo suelto"));
    }
    for w in 1..=witnesses {
        let verses: String = (1..=12).map(|i| verse(&format!("W{w}.{i}"), "ojo")).collect();
        bodies.push(format!(r#"<div type="wit" n="W{w}">{verses}</div>"#));
    }
    indexed(&[view("Reading text", SETS, bodies)], &[WITNESS, HAND])
}

#[test]
fn a_listing_shows_its_first_ten_groups_and_reports_every_group() {
    let mut p = many_witnesses(25, false);
    let r = overview(&mut p, "ojo");
    let verses = listing(&r, "Reading text", "verses");
    let Content::Groups(g) = &verses.content else {
        panic!("a grouped listing");
    };
    assert_eq!((g.total, g.items.len()), (25, GROUPS_PER_PAGE));
    assert_eq!(verses.total, 25 * 12);
    let labels: Vec<_> = g.items.iter().map(|g| g.value.as_ref().map(|v| v.label.clone())).collect();
    let expected: Vec<_> = (1..=GROUPS_PER_PAGE).map(|w| Some(format!("W{w}"))).collect();
    assert_eq!(labels, expected);
    // Every shown group reports its whole total and shows its first ten.
    for group in &g.items {
        assert_eq!(group.entries.total, 12);
        assert_eq!(group.entries.items.len(), OVERVIEW_ENTRIES);
    }
    // Entries of the hidden groups are absent.
    assert_eq!(verses.shown().len(), GROUPS_PER_PAGE * OVERVIEW_ENTRIES);
    let texts: Vec<String> = g
        .items
        .iter()
        .flat_map(|g| g.entries.items.iter().map(|e| verses.entry_text(e)))
        .collect();
    assert!(!texts.iter().any(|t| t.starts_with("W11.")));
}

#[test]
fn the_group_without_a_value_shows_only_when_it_falls_on_the_first_page() {
    // Beyond the first page it is counted but not shown.
    let mut p = many_witnesses(10, true);
    let r = overview(&mut p, "ojo");
    let verses = listing(&r, "Reading text", "verses");
    let Content::Groups(g) = &verses.content else {
        panic!("a grouped listing");
    };
    assert_eq!((g.total, g.items.len()), (11, GROUPS_PER_PAGE));
    assert!(g.items.iter().all(|g| g.value.is_some()));

    // Within it, it is last.
    let mut p = many_witnesses(9, true);
    let r = overview(&mut p, "ojo");
    let verses = listing(&r, "Reading text", "verses");
    let Content::Groups(g) = &verses.content else {
        panic!("a grouped listing");
    };
    assert_eq!((g.total, g.items.len()), (10, 10));
    assert!(g.items[9].value.is_none());
    assert!(g.items[..9].iter().all(|g| g.value.is_some()));
}

#[test]
fn an_entry_cut_from_one_group_is_built_from_its_hits_in_the_group_that_shows_it() {
    // Twelve verses in hand `a`; the eleventh also in hand `b`. Group `a`
    // shows the first ten, so V.11 is built for group `b` alone.
    let verses: String = (1..=12)
        .map(|i| {
            let extra = if i == 11 { r#" <hi n="b">ojo</hi>"# } else { "" };
            verse(&format!("V.{i}"), &format!(r#"<hi n="a">ojo</hi>{extra}"#))
        })
        .collect();
    let mut p = indexed(&[view("Reading text", SETS, vec![verses])], &[WITNESS, HAND]);
    let r = overview(&mut p, "ojo");
    let hands = listing(&r, "Reading text", "hands");
    let g = shape(hands);
    let first_ten: Vec<String> = (1..=10).map(|i| format!("V.{i}")).collect();
    assert_eq!(g[0], (Some("a".into()), 12, first_ten));
    assert_eq!(g[1], (Some("b".into()), 1, names(&["V.11"])));
    let v11 = &groups(hands)[1].entries.items[0];
    let snippet = v11.snippet.as_ref().expect("a snippet");
    assert_eq!(snippet.marks.len(), 1, "{}", snippet.text);
    assert_eq!(v11.unit_label.as_deref(), Some("Chunk 1"));
    assert!(v11.target.is_some());
}

#[test]
fn child_labels_of_grouped_entities_follow_each_entity_and_number_the_unlabelled_per_file() {
    let sets = r#"[{"id":"letters","name":"Letters","element":"div",
        "attr":{"name":"type","equals":"letter"},"label":{"child":"head"},
        "grouping":"wit"}]"#;
    let letter = |head: &str| {
        let head = if head.is_empty() {
            String::new()
        } else {
            format!("<head>{head}</head>")
        };
        format!(r#"<div type="letter">{head}<p>ojo</p></div>"#)
    };
    let file = |wit: &str, heads: &[&str]| {
        let letters: String = heads.iter().map(|h| letter(h)).collect();
        format!(r#"<div type="wit" n="{wit}">{letters}</div>"#)
    };
    let mut p = indexed(
        &[view(
            "Letters",
            sets,
            vec![
                file("A", &["An Mutter", "", "An Vater"]),
                file("B", &["", "An Bruder", ""]),
            ],
        )],
        &[WITNESS],
    );
    let r = overview(&mut p, "ojo");
    assert_eq!(
        shape(listing(&r, "Letters", "letters")),
        [
            (Some("A".into()), 3, names(&["An Mutter", "div #2", "An Vater"])),
            (Some("B".into()), 3, names(&["div #1", "An Bruder", "div #3"]))
        ]
    );
}

#[test]
fn an_entity_inside_a_row_takes_only_the_occurrences_in_its_range() {
    // Each `seg` starts after its row starts: the rows before and between
    // reach into it, and only the occurrence inside it is the entity's.
    let sets = r#"[{"id":"segs","name":"Segments","element":"seg","label":{"attribute":"n"}}]"#;
    let mut p = indexed(
        &[view(
            "Text",
            sets,
            vec![r#"<p>ojo <seg n="s1">ojo</seg> medio <seg n="s2">ojo</seg> fin</p>"#.into()],
        )],
        &[],
    );
    let r = overview(&mut p, "ojo");
    let segs = listing(&r, "Text", "segs");
    let shown = segs.shown();
    let texts: Vec<String> = shown.iter().map(|e| segs.entry_text(e)).collect();
    assert_eq!(texts, ["s1", "s2", "other: Chunk 1"]);
    for e in &shown[..2] {
        let snippet = e.snippet.as_ref().expect("a snippet");
        assert_eq!(snippet.marks.len(), 1, "{}", snippet.text);
    }
}

#[test]
fn other_passages_gather_every_reading_row_of_their_segment() {
    // The loose paragraph's readings are rows of one segment: one entry,
    // its snippet drawing on both rows.
    let sets = r#"[{"id":"verses","name":"Verses","element":"ab",
        "attr":{"name":"type","equals":"verse"},"label":{"attribute":"xml:id"}}]"#;
    let mut p = indexed(
        &[view(
            "Text",
            sets,
            vec![format!(
                r#"{}<p>ojo <app><lem>ojo grande</lem><rdg wit="B">ojo</rdg></app></p>"#,
                verse("V.1", "ojo")
            )],
        )],
        &[],
    );
    let r = overview(&mut p, "ojo");
    let verses = listing(&r, "Text", "verses");
    let shown = verses.shown();
    let texts: Vec<String> = shown.iter().map(|e| verses.entry_text(e)).collect();
    assert_eq!(texts, ["V.1", "other: Chunk 1"]);
    // The third place is the shared `ojo` of the second reading's row.
    let snippet = shown[1].snippet.as_ref().expect("a snippet");
    assert_eq!(snippet.text, "ojo ojo grande … ojo ojo");
    assert_eq!(snippet.marks.len(), 3);
}

#[test]
fn a_view_of_several_configured_listings_has_no_number() {
    let sets = r#"[
        {"id":"verses","name":"Verses","element":"ab","attr":{"name":"type","equals":"verse"},
         "label":{"attribute":"xml:id"}},
        {"id":"segs","name":"Segments","element":"seg","label":{"attribute":"n"}}]"#;
    let mut p = indexed(
        &[view(
            "Text",
            sets,
            vec![format!(
                "{}{}",
                verse("V.1", "ojo"),
                verse("V.2", r#"<seg n="s">rojo</seg>"#)
            )],
        )],
        &[],
    );
    for input in ["ojo", "rojo"] {
        let r = overview(&mut p, input);
        assert_eq!(r.views[0].listings.len(), 2, "{input}");
        assert_eq!(r.views[0].entries_total, None, "{input}");
    }
}

/// A word split by a hand's addition, `<hi n="a">o</hi>jo`, is one
/// occurrence lying in `a`: its entry lies in `a` alone, not also in the
/// group of no value, and every group it shows in has its snippet and link,
/// with snippets on, off or as the element.
#[test]
fn a_word_split_by_a_value_lies_in_that_value_alone() {
    let sets = r#"[
        {"id":"context","name":"Context","element":"ab","attr":{"name":"type","equals":"verse"},
         "label":{"attribute":"xml:id"},"grouping":"hand"},
        {"id":"links","name":"Links","element":"ab","attr":{"name":"type","equals":"verse"},
         "label":{"attribute":"xml:id"},"grouping":"hand","snippets":{"mode":"off"}},
        {"id":"whole","name":"Whole","element":"ab","attr":{"name":"type","equals":"verse"},
         "label":{"attribute":"xml:id"},"grouping":"hand",
         "snippets":{"mode":"element","max_chars":300}}]"#;
    let mut p = indexed(
        &[view("Reading text", sets, vec![verse("A.1", r#"<hi n="a">o</hi>jo"#)])],
        &[HAND],
    );
    let r = overview(&mut p, "ojo");
    for id in ["context", "links", "whole"] {
        let l = listing(&r, "Reading text", id);
        assert_eq!(shape(l), [(Some("a".into()), 1, names(&["A.1"]))], "{id}");
        let entry = &groups(l)[0].entries.items[0];
        assert!(entry.target.is_some(), "{id}");
        assert_eq!(entry.snippet.is_some(), id != "links", "{id}");
    }
}
