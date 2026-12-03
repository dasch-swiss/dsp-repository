//! `search_query::load_dimension_values`: the values of the project's
//! dimensions in the searched views, their order, display labels and
//! regions, on Bibles- and Parzival-shaped fixtures.

use std::time::Instant;

use datei_store_build::ir::search_dimensions::{normalise_value, Dimension};
use datei_store_build::ir::search_profile::{Rule, RuleKind, SearchProfile};
use datei_store_build::ir::search_query::{
    load_dimension_values, results, search, Case, DimensionValues, Form, Listing, ProjectValues, Region, SearchOutcome,
    Switches, UnusedLabel, Vocabulary, BUDGET,
};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{IrDb, ViewId};
use datei_store_build::odd::conflict::ConflictMap;
use datei_store_build_testing::support;
use support::Shown;
use tempfile::TempDir;

/// A project of views over TEI documents; each document is bound to its
/// view at the `sort_index` given.
struct Project {
    _dir: TempDir,
    db: IrDb,
    /// The source file id of each document, in the order given.
    files: Vec<i64>,
}

/// Documents as (view, `sort_index`, TEI text); the views, in creation order.
fn project(views: &[&str], documents: &[(usize, i32, String)]) -> (Project, Vec<ViewId>) {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    let ids: Vec<ViewId> = views.iter().map(|label| db.ensure_view(label).expect("view")).collect();
    let mut files = Vec::new();
    for (i, (view, sort_index, tei)) in documents.iter().enumerate() {
        let path = format!("{i}.xml");
        let sf = db
            .register_source_file(
                &datei_store_build::files::LogicalPath::new(&path).unwrap(),
                &path,
                ViewFileKind::Tei,
            )
            .expect("register");
        db.load_source_file(sf, tei, &ConflictMap::default()).expect("load");
        db.bind_view_file(ids[*view], sf, ViewFileKind::Tei, *sort_index).expect("bind");
        files.push(sf.0);
    }
    (Project { _dir: dir, db, files }, ids)
}

fn tei(root_attrs: &str, body: &str) -> String {
    format!(
        r#"<TEI xmlns="http://www.tei-c.org/ns/1.0" {root_attrs}><teiHeader/><text><body>{body}</body></text></TEI>"#
    )
}

fn dimensions(json: &[&str]) -> Vec<Dimension> {
    json.iter().map(|j| serde_json::from_str(j).expect("dimension")).collect()
}

fn load(p: &mut Project, views: &[ViewId], dims: &[Dimension], deadline: Option<Instant>) -> Option<ProjectValues> {
    p.db.with_lifecycle_tx(|tx| Ok(load_dimension_values(tx.conn(), views, dims, deadline).expect("load")))
        .expect("tx")
}

/// The `doc_order` range of the first element `name` of `file` whose
/// attribute `attr` is `value`.
fn span(p: &mut Project, file: i64, name: &str, attr: &str, value: &str) -> (i64, i64) {
    p.db.with_lifecycle_tx(|tx| {
        Ok(tx.conn().query_row(
            "SELECT n.doc_order, n.subtree_end FROM nodes n \
             JOIN attributes a ON a.node_id = n.id \
             WHERE n.source_file_id = ?1 AND n.element_name = ?2 AND a.name = ?3 \
               AND a.value = ?4 ORDER BY n.doc_order LIMIT 1",
            rusqlite::params![file, name, attr, value],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    })
    .expect("span")
}

/// The positions in `d.values` of the values a point of `file` lies in.
fn values_at(d: &DimensionValues, file: i64, at: i64) -> Vec<usize> {
    let mut out = Vec::new();
    d.values_at(file, at, &mut out);
    out
}

fn values(d: &DimensionValues) -> Vec<&str> {
    d.values.iter().map(|v| v.value.as_str()).collect()
}

fn labels(d: &DimensionValues) -> Vec<&str> {
    d.values.iter().map(|v| v.label.as_str()).collect()
}

const WITNESS: &str = r#"{"id":"witness","name":"Witness","element":"TEI",
    "label":{"attribute":"xml:id"},"filter":true,
    "display_labels":[{"value":"mssl_0001","label":"Biblia 1545"},
                      {"value":"mssl_0002","label":"Biblia 1534"},
                      {"value":"mssl_0003","label":"Zürcher 1531"}]}"#;
const BOOK: &str = r#"{"id":"book","name":"Book","element":"div",
    "attr":{"name":"type","equals":"book"},"label":{"attribute":"ana"},"filter":true}"#;
const CHAPTER: &str = r#"{"id":"chapter","name":"Chapter","element":"div",
    "attr":{"name":"type","equals":"chapter"},"label":{"attribute":"xml:id"},"filter":false}"#;

/// Six witnesses `mssl_0001`–`0006` in files 0–5, shown in the order
/// 3, 1, 5, 0, 2, 4. Each holds the books Matt, Mark, Luke, John in that
/// order (the last file without John); Matt and Mark each hold a chapter
/// `c1`, so the id repeats across files and within one.
fn bibles() -> (Project, ViewId) {
    let shown = [3, 1, 5, 0, 2, 4];
    let documents: Vec<(usize, i32, String)> = (0..6)
        .map(|i| {
            let john = if i == 5 {
                String::new()
            } else {
                r#"<div type="book" ana="John"><p>j</p></div>"#.to_string()
            };
            let body = format!(
                r#"<div type="book" ana="Matt"><div type="chapter" xml:id="c1"><p>m</p></div></div>
                   <div type="book" ana="Mark"><div type="chapter" xml:id="c1"><p>k</p></div></div>
                   <div type="book" ana="Luke"><p>l</p></div>{john}"#
            );
            let position = shown.iter().position(|&s| s == i).expect("shown") as i32;
            (0, position, tei(&format!(r#"xml:id="mssl_000{}""#, i + 1), &body))
        })
        .collect();
    let (p, views) = project(&["Bibles"], &documents);
    (p, views[0])
}

#[test]
fn bibles_values_follow_view_order_and_carry_display_labels() {
    let (mut p, view) = bibles();
    let dims = dimensions(&[WITNESS, BOOK, CHAPTER]);
    let loaded = load(&mut p, &[view], &dims, None).expect("within the budget");

    assert_eq!(loaded.views.len(), 1);
    assert_eq!(loaded.views[0].view, view);
    assert_eq!(loaded.views[0].label, "Bibles");

    let witness = &loaded.dimensions[0];
    assert_eq!(witness.id.as_str(), "witness");
    assert_eq!(
        values(witness),
        [
            "mssl_0004",
            "mssl_0002",
            "mssl_0006",
            "mssl_0001",
            "mssl_0003",
            "mssl_0005"
        ]
    );
    assert_eq!(
        labels(witness),
        [
            "mssl_0004",
            "Biblia 1534",
            "mssl_0006",
            "Biblia 1545",
            "Zürcher 1531",
            "mssl_0005"
        ]
    );

    let book = &loaded.dimensions[1];
    assert_eq!(values(book), ["Matt", "Mark", "Luke", "John"]);
    assert_eq!(labels(book), values(book));

    // The id `c1` is one value, on two chapters of every file.
    let chapter = &loaded.dimensions[2];
    assert_eq!(values(chapter), ["c1"]);
}

#[test]
fn bibles_regions_are_the_entities_per_file() {
    let (mut p, view) = bibles();
    let dims = dimensions(&[WITNESS, BOOK, CHAPTER]);
    let loaded = load(&mut p, &[view], &dims, None).expect("within the budget");
    let (file0, file5) = (p.files[0], p.files[5]);

    // A witness is its whole document; only its own file has a region.
    let witness = &loaded.dimensions[0];
    let first = witness.values.iter().find(|v| v.value == "mssl_0001").expect("value");
    assert_eq!(first.regions.keys().copied().collect::<Vec<_>>(), [file0]);
    assert_eq!(first.regions[&file0].intervals().len(), 1);

    let book = &loaded.dimensions[1];
    let john = book.values.iter().find(|v| v.value == "John").expect("value");
    assert!(!john.regions.contains_key(&file5), "no John in the last file");
    assert_eq!(john.regions.len(), 5);
    let (start, end) = span(&mut p, file0, "div", "ana", "John");
    assert_eq!(john.regions[&file0].intervals(), [(start, end)]);

    // `c1` twice in one file: two disjoint intervals.
    let chapter = &loaded.dimensions[2].values[0];
    let (matt, _) = span(&mut p, file0, "div", "ana", "Matt");
    let (_, mark_end) = span(&mut p, file0, "div", "ana", "Mark");
    let intervals = chapter.regions[&file0].intervals();
    assert_eq!(intervals.len(), 2);
    assert!(
        intervals[0].0 > matt && intervals[1].1 <= mark_end,
        "{intervals:?} {matt} {mark_end}"
    );

    // A point in each book lies in that book's value.
    for name in ["Matt", "Mark", "Luke", "John"] {
        let (start, _) = span(&mut p, file0, "div", "ana", name);
        let at: Vec<&str> = values_at(book, file0, start + 1)
            .into_iter()
            .map(|v| book.values[v].value.as_str())
            .collect();
        assert_eq!(at, [name]);
    }
}

#[test]
fn parzival_strophes_span_the_witnesses() {
    // Witnesses D, G, m, T in document order (not byte order: T before m);
    // strophe 1 in each, G without 2, D with 10 after 2.
    let body = r#"
        <div type="Dreissiger" subtype="D">
          <div type="Textteil" subtype="1"><l>d1</l></div>
          <div type="Textteil" subtype="2"><l>d2</l></div>
          <div type="Textteil" subtype="10"><l>d10</l></div>
        </div>
        <div type="Dreissiger" subtype="G">
          <div type="Textteil" subtype="1"><l>g1</l></div>
          <div type="Textteil" subtype="10"><l>g10</l></div>
        </div>
        <div type="Dreissiger" subtype="m">
          <div type="Textteil" subtype="1"><l>m1</l></div>
          <div type="Textteil" subtype="2"><l>m2</l></div>
        </div>
        <div type="Dreissiger" subtype="T">
          <div type="Textteil" subtype="1"><l>t1</l></div>
        </div>"#;
    let (mut p, views) = project(&["Parzival"], &[(0, 0, tei("", body))]);
    let dims = dimensions(&[
        r#"{"id":"witness","name":"Witness","element":"div",
            "attr":{"name":"type","equals":"Dreissiger"},"label":{"attribute":"subtype"},
            "filter":true}"#,
        r#"{"id":"strophe","name":"Strophe","element":"div",
            "attr":{"name":"type","equals":"Textteil"},"ancestor":"body",
            "label":{"attribute":"subtype"},"filter":true}"#,
    ]);
    let loaded = load(&mut p, &views, &dims, None).expect("within the budget");
    let file = p.files[0];

    assert_eq!(values(&loaded.dimensions[0]), ["D", "G", "m", "T"]);
    let strophe = &loaded.dimensions[1];
    assert_eq!(values(strophe), ["1", "2", "10"]);

    let one = &strophe.values[0].regions[&file];
    assert_eq!(one.intervals().len(), 4, "strophe 1 lies in four witnesses");
    let ten = &strophe.values[2].regions[&file];
    assert_eq!(ten.intervals().len(), 2);

    // A strophe region meets exactly its own witness's region.
    for (i, witness) in loaded.dimensions[0].values.iter().enumerate() {
        let region = &witness.regions[&file];
        assert_eq!(region.intersection(one).intervals().len(), 1, "witness {i}");
    }
    let (d, g) = (
        &loaded.dimensions[0].values[0].regions[&file],
        &loaded.dimensions[0].values[1].regions[&file],
    );
    assert_eq!(d.intersection(ten).intervals().len(), 1);
    assert_eq!(g.intersection(ten).intervals().len(), 1);
    assert_eq!(
        d.union(g).intersection(ten).intervals().len(),
        2,
        "union within a dimension, then intersection across"
    );
}

#[test]
fn a_region_holds_points_and_splits_a_range_it_cuts() {
    let body = r#"<div type="Dreissiger" subtype="D"><p>vor</p>
        <div type="Textteil" subtype="1"><l>eins</l></div><p>nach</p></div>"#;
    let (mut p, views) = project(&["Parzival"], &[(0, 0, tei("", body))]);
    let dims = dimensions(&[r#"{"id":"strophe","name":"Strophe","element":"div",
        "attr":{"name":"type","equals":"Textteil"},"label":{"attribute":"subtype"},
        "filter":true}"#]);
    let loaded = load(&mut p, &views, &dims, None).expect("within the budget");
    let file = p.files[0];
    let (start, end) = span(&mut p, file, "div", "subtype", "1");
    let region: &Region = &loaded.dimensions[0].values[0].regions[&file];
    assert!(!region.contains(start - 1));
    assert!(region.contains(start) && region.contains(end));
    assert!(!region.contains(end + 1));
    // A token range reaching out of the entity is split by it; one inside
    // or outside is not.
    assert!(region.splits(start - 1, start));
    assert!(region.splits(end, end + 1));
    assert!(!region.splits(start, end));
    assert!(!region.splits(start - 2, start - 1));
}

#[test]
fn empty_labels_are_no_value_and_whitespace_is_collapsed_with_case_kept() {
    let body = r#"
        <p><persName ref="  Hans   Rot ">a</persName>
           <persName ref="hans rot">b</persName>
           <persName ref="">c</persName>
           <persName ref="   ">d</persName>
           <persName>e</persName>
           <persName ref="Hans Rot">f</persName></p>
        <div type="letter"><head> Brief
              an   Hans </head><p>x</p></div>
        <div type="letter"><head/><p>y</p></div>
        <div type="letter"><p>z</p></div>"#;
    let (mut p, views) = project(&["Letters"], &[(0, 0, tei("", body))]);
    let dims = dimensions(&[
        r#"{"id":"persons","name":"Persons","element":"persName",
            "label":{"attribute":"ref"},"filter":true}"#,
        r#"{"id":"letters","name":"Letters","element":"div",
            "attr":{"name":"type","equals":"letter"},"label":{"child":"head"},
            "filter":true}"#,
    ]);
    let loaded = load(&mut p, &views, &dims, None).expect("within the budget");
    let file = p.files[0];

    let persons = &loaded.dimensions[0];
    assert_eq!(values(persons), ["Hans Rot", "hans rot"]);
    assert_eq!(persons.values[0].regions[&file].intervals().len(), 2);
    for (ref_value, lies_in) in [("  Hans   Rot ", 1), ("hans rot", 1), ("", 0), ("   ", 0)] {
        let (start, _) = span(&mut p, file, "persName", "ref", ref_value);
        assert_eq!(values_at(persons, file, start).len(), lies_in, "{ref_value:?}");
    }

    let letters = &loaded.dimensions[1];
    assert_eq!(values(letters), ["Brief an Hans"]);
    assert_eq!(normalise_value("  a \t b\n"), "a b");
    assert_eq!(normalise_value(" \n "), "");
}

#[test]
fn views_are_values_in_the_given_order_and_order_the_others() {
    let doc = |id: &str| tei(&format!(r#"xml:id="{id}""#), "<p>t</p>");
    let (mut p, views) = project(
        &["Edition", "Apparatus"],
        &[(0, 0, doc("b")), (1, 0, doc("a")), (0, 1, doc("c"))],
    );
    let dims = dimensions(&[WITNESS.replace("mssl_0001", "a").as_str()]);
    let (edition, apparatus) = (views[0], views[1]);

    let loaded = load(&mut p, &[apparatus, edition], &dims, None).expect("within the budget");
    let shown: Vec<(&str, ViewId)> = loaded.views.iter().map(|v| (v.label.as_str(), v.view)).collect();
    assert_eq!(shown, [("Apparatus", apparatus), ("Edition", edition)]);
    assert_eq!(values(&loaded.dimensions[0]), ["a", "b", "c"]);
    assert_eq!(labels(&loaded.dimensions[0]), ["Biblia 1545", "b", "c"]);

    let loaded = load(&mut p, &[edition, apparatus], &dims, None).expect("within the budget");
    assert_eq!(values(&loaded.dimensions[0]), ["b", "c", "a"]);
}

#[test]
fn a_passed_deadline_stops_loading() {
    let (mut p, view) = bibles();
    let dims = dimensions(&[WITNESS, BOOK]);
    assert!(load(&mut p, &[view], &dims, Some(Instant::now())).is_none());
    let later = Instant::now() + std::time::Duration::from_secs(60);
    assert!(load(&mut p, &[view], &dims, Some(later)).is_some());
}

#[test]
fn a_point_lies_in_every_value_whose_entity_covers_it() {
    let body = r#"<div ana="outer"><p n="outer-only">a</p>
          <div ana="inner"><p n="inner">b</p>
            <div ana=""><p n="unvalued">c</p></div>
            <div ana="outer"><p n="same">d</p></div>
          </div></div>"#;
    let (mut p, views) = project(&["V"], &[(0, 0, tei("", body))]);
    let dims = dimensions(&[r#"{"id":"d","name":"D","element":"div",
        "label":{"attribute":"ana"},"filter":true}"#]);
    let loaded = load(&mut p, &views, &dims, None).expect("within the budget");
    let file = p.files[0];
    let d = &loaded.dimensions[0];
    assert_eq!(values(d), ["outer", "inner"]);
    let at = |p: &mut Project, n: &str| -> Vec<&str> {
        let (start, _) = span(p, file, "p", "n", n);
        values_at(d, file, start)
            .into_iter()
            .map(|v| d.values[v].value.as_str())
            .collect()
    };
    assert_eq!(at(&mut p, "outer-only"), ["outer"]);
    assert_eq!(at(&mut p, "inner"), ["inner", "outer"]);
    assert_eq!(
        at(&mut p, "unvalued"),
        ["inner", "outer"],
        "a point in an entity without a value lies in the entities around it"
    );
    assert_eq!(
        at(&mut p, "same"),
        ["outer", "inner"],
        "a value is listed once, at its innermost entity"
    );
    assert!(values_at(d, file, i64::MAX).is_empty());
    assert!(values_at(d, file + 100, 5).is_empty());
}

#[test]
fn child_labels_are_not_truncated() {
    let shared = "w".repeat(250);
    let body = format!(
        r#"<div type="letter"><head>{shared} one</head><p>x</p></div>
           <div type="letter"><head>{shared} two</head><p>y</p></div>"#
    );
    let (mut p, views) = project(&["V"], &[(0, 0, tei("", &body))]);
    let dims = dimensions(&[r#"{"id":"letters","name":"Letters","element":"div",
        "label":{"child":"head"},"filter":true}"#]);
    let loaded = load(&mut p, &views, &dims, None).expect("within the budget");
    assert_eq!(
        values(&loaded.dimensions[0]),
        [format!("{shared} one"), format!("{shared} two")]
    );
}

#[test]
fn a_child_label_honours_the_ancestor_condition() {
    let body = r#"<div type="letter"><head>in body</head></div>"#;
    let doc = format!(
        r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><front>
            <div type="letter"><head>in front</head></div></front><body>{body}</body></text></TEI>"#
    );
    let (mut p, views) = project(&["V"], &[(0, 0, doc)]);
    let dims = dimensions(&[r#"{"id":"letters","name":"Letters","element":"div",
        "ancestor":"body","label":{"child":"head"},"filter":true}"#]);
    let loaded = load(&mut p, &views, &dims, None).expect("within the budget");
    assert_eq!(values(&loaded.dimensions[0]), ["in body"]);
}

#[test]
fn an_xml_id_label_is_the_source_id_and_a_namespaced_attribute_reads_by_name() {
    let body = r#"<p xml:id="x" xml:lang="de">a</p><p xml:id="y">c</p>
        <p xml:id="x" xml:lang="fr">b</p>"#;
    let (mut p, views) = project(&["V"], &[(0, 0, tei("", body))]);
    let dims = dimensions(&[
        r#"{"id":"ids","name":"Ids","element":"p","label":{"attribute":"xml:id"},"filter":true}"#,
        r#"{"id":"lang","name":"Lang","element":"p","label":{"attribute":"xml:lang"},"filter":true}"#,
    ]);
    let loaded = load(&mut p, &views, &dims, None).expect("within the budget");
    let file = p.files[0];
    assert_eq!(values(&loaded.dimensions[0]), ["x", "y"]);
    assert_eq!(
        loaded.dimensions[0].values[0].regions[&file].intervals().len(),
        2,
        "the collided id is the same value"
    );
    assert_eq!(values(&loaded.dimensions[1]), ["de", "fr"]);
}

#[test]
fn a_non_breaking_space_collapses_like_other_whitespace() {
    let body = "<p n=\"a\u{a0}\u{a0}b\">x</p><p n=\"a b\">y</p>";
    let (mut p, views) = project(&["V"], &[(0, 0, tei("", body))]);
    let dims = dimensions(&[r#"{"id":"n","name":"N","element":"p","label":{"attribute":"n"},"filter":true}"#]);
    let loaded = load(&mut p, &views, &dims, None).expect("within the budget");
    assert_eq!(values(&loaded.dimensions[0]), ["a b"]);
}

#[test]
fn a_file_in_several_views_counts_in_the_first() {
    let doc = |id: &str| tei(&format!(r#"xml:id="{id}""#), "<p>t</p>");
    let (mut p, views) = project(&["Edition", "Apparatus"], &[(0, 0, doc("x")), (1, 0, doc("y"))]);
    let (edition, apparatus) = (views[0], views[1]);
    // `x` is also in the Apparatus, after `y`.
    let x = datei_store_build::ir::SourceFileId(p.files[0]);
    p.db.bind_view_file(apparatus, x, ViewFileKind::Tei, 1).expect("bind");
    let dims = dimensions(&[WITNESS.replace("mssl_0001", "x").as_str()]);

    let loaded = load(&mut p, &[edition, apparatus], &dims, None).expect("within the budget");
    assert_eq!(values(&loaded.dimensions[0]), ["x", "y"]);
    assert_eq!(loaded.dimensions[0].values[0].regions.len(), 1);
    let (x, y) = (p.files[0], p.files[1]);
    assert_eq!(loaded.views[0].files, [x], "the Edition holds x");
    assert_eq!(loaded.views[1].files, [y, x], "the Apparatus holds y, then x");
    let loaded = load(&mut p, &[apparatus, edition], &dims, None).expect("within the budget");
    assert_eq!(values(&loaded.dimensions[0]), ["y", "x"]);
}

#[test]
fn an_unknown_view_id_is_an_error_naming_it() {
    let (mut p, _) = project(&["V"], &[(0, 0, tei("", "<p>t</p>"))]);
    let err =
        p.db.with_lifecycle_tx(|tx| Ok(load_dimension_values(tx.conn(), &[ViewId(4242)], &[], None).unwrap_err()))
            .expect("tx");
    assert!(err.to_string().contains("4242"), "{err}");
}

#[test]
fn files_of_equal_sort_index_are_ordered_by_file_id() {
    let doc = |id: &str| tei(&format!(r#"xml:id="{id}""#), "<p>t</p>");
    // File ids rise with the list; sort indexes 1, 0, 0: the two at 0 tie.
    let (mut p, views) = project(&["V"], &[(0, 1, doc("late")), (0, 0, doc("tie-b")), (0, 0, doc("tie-a"))]);
    let dims = dimensions(&[r#"{"id":"w","name":"W","element":"TEI","label":{"attribute":"xml:id"},"filter":true}"#]);
    let loaded = load(&mut p, &views, &dims, None).expect("within the budget");
    assert_eq!(loaded.views[0].files, [p.files[1], p.files[2], p.files[0]]);
    assert_eq!(values(&loaded.dimensions[0]), ["tie-b", "tie-a", "late"]);
}

#[test]
fn a_display_label_matches_the_normalised_value() {
    let body = r#"<p><persName ref="Hans Rot">a</persName>
        <persName ref="Anna  Blau">b</persName></p>"#;
    let (mut p, views) = project(&["V"], &[(0, 0, tei("", body))]);
    let dims = dimensions(&[r#"{"id":"persons","name":"Persons","element":"persName",
        "label":{"attribute":"ref"},"filter":true,
        "display_labels":[{"value":" Hans \u00a0 Rot ","label":"Rot, Hans"},
                          {"value":"Anna Blau","label":"Blau, Anna"}]}"#]);
    let loaded = load(&mut p, &views, &dims, None).expect("within the budget");
    assert_eq!(values(&loaded.dimensions[0]), ["Hans Rot", "Anna Blau"]);
    assert_eq!(labels(&loaded.dimensions[0]), ["Rot, Hans", "Blau, Anna"]);
    assert!(loaded.unused_labels.is_empty());
}

#[test]
fn display_labels_no_entity_has_are_reported_unused() {
    let body = r#"<p><persName ref="Hans Rot">a</persName></p>"#;
    let (mut p, views) = project(&["V"], &[(0, 0, tei("", body))]);
    let dims = dimensions(&[
        r#"{"id":"persons","name":"Persons","element":"persName",
            "label":{"attribute":"ref"},"filter":true,
            "display_labels":[{"value":"Gone  Away","label":"G"},{"value":"Hans Rot","label":"H"}]}"#,
        r#"{"id":"none","name":"None","element":"absent","label":{"attribute":"n"},
            "filter":true,"display_labels":[{"value":"x","label":"X"}]}"#,
    ]);
    let loaded = load(&mut p, &views, &dims, None).expect("within the budget");
    let unused: Vec<(&str, &str)> = loaded
        .unused_labels
        .iter()
        .map(|u: &UnusedLabel| (u.dimension.as_str(), u.value.as_str()))
        .collect();
    assert_eq!(unused, [("persons", "Gone Away"), ("none", "x")]);
}

#[test]
fn a_value_over_the_cap_is_used_cut_and_reported() {
    let long = "w".repeat(4000);
    let body = format!(
        r#"<div type="letter"><head>{long}1</head><p>x</p></div>
           <div type="letter"><head>{long}2</head><p>y</p></div>
           <div type="letter"><head>{long}</head><p>z</p></div>
           <div type="letter"><head>short</head><p>z</p></div>
           <p n="{long}extra">q</p>"#
    );
    let (mut p, views) = project(&["V"], &[(0, 0, tei("", &body))]);
    let dims = dimensions(&[
        r#"{"id":"letters","name":"Letters","element":"div",
            "attr":{"name":"type","equals":"letter"},"label":{"child":"head"},"filter":true}"#,
        r#"{"id":"ns","name":"Ns","element":"p","label":{"attribute":"n"},"filter":true}"#,
    ]);
    let loaded = load(&mut p, &views, &dims, None).expect("within the budget");
    // The two heads cut to the same 4000 characters are one value, with the
    // head of exactly 4000 characters; reported once.
    assert_eq!(values(&loaded.dimensions[0]), [long.as_str(), "short"]);
    assert_eq!(values(&loaded.dimensions[1]), [long.as_str()]);
    let capped: Vec<(&str, usize)> = loaded
        .capped
        .iter()
        .map(|c| (c.dimension.as_str(), c.prefix.chars().count()))
        .collect();
    assert_eq!(capped, [("letters", 100), ("ns", 100)]);
    assert!(loaded.capped[0].prefix.chars().all(|c| c == 'w'));
}

#[test]
fn a_value_at_the_cap_is_not_reported() {
    let long = "w".repeat(4000);
    let body = format!(r#"<div type="letter"><head>{long}</head><p>x</p></div>"#);
    let (mut p, views) = project(&["V"], &[(0, 0, tei("", &body))]);
    let dims = dimensions(&[r#"{"id":"letters","name":"Letters","element":"div",
        "label":{"child":"head"},"filter":true}"#]);
    let loaded = load(&mut p, &views, &dims, None).expect("within the budget");
    assert_eq!(values(&loaded.dimensions[0]), [long.as_str()]);
    assert!(loaded.capped.is_empty());
}

#[test]
fn a_view_id_given_twice_is_refused() {
    let (mut p, views) = project(&["V", "W"], &[(0, 0, tei("", "<p>t</p>"))]);
    let twice = [views[0], views[1], views[0]];
    let err =
        p.db.with_lifecycle_tx(|tx| Ok(load_dimension_values(tx.conn(), &twice, &[], None).unwrap_err()))
            .expect("tx");
    assert!(
        err.to_string().contains(&format!("view id {} is given twice", views[0].0)),
        "{err}"
    );
}

#[test]
fn a_point_lies_only_in_the_values_of_its_own_file() {
    // The same document twice: equal `doc_order`s, different values.
    let doc = |id: &str| tei("", &format!(r#"<div ana="{id}"><p n="p">t</p></div>"#));
    let (mut p, views) = project(&["V"], &[(0, 0, doc("one")), (0, 1, doc("two"))]);
    let dims = dimensions(&[r#"{"id":"d","name":"D","element":"div",
        "label":{"attribute":"ana"},"filter":true}"#]);
    let loaded = load(&mut p, &views, &dims, None).expect("within the budget");
    let d = &loaded.dimensions[0];
    let (first, second) = (p.files[0], p.files[1]);
    let (at, _) = span(&mut p, first, "p", "n", "p");
    assert_eq!(span(&mut p, second, "p", "n", "p").0, at);
    let name = |file| -> Vec<&str> { values_at(d, file, at).into_iter().map(|v| d.values[v].value.as_str()).collect() };
    assert_eq!(name(first), ["one"]);
    assert_eq!(name(second), ["two"]);
}

#[test]
fn nested_entities_of_one_value_are_one_interval() {
    let body = r#"<div ana="a"><p>x</p><div ana="a"><p>y</p></div><p>z</p></div>"#;
    let (mut p, views) = project(&["V"], &[(0, 0, tei("", body))]);
    let dims = dimensions(&[r#"{"id":"d","name":"D","element":"div",
        "label":{"attribute":"ana"},"filter":true}"#]);
    let loaded = load(&mut p, &views, &dims, None).expect("within the budget");
    let file = p.files[0];
    let (start, end) = span(&mut p, file, "div", "ana", "a");
    assert_eq!(loaded.dimensions[0].values[0].regions[&file].intervals(), [(start, end)]);
}

#[test]
fn an_attribute_condition_with_an_xml_id_equals_reads_the_source_id() {
    let body = r#"<p xml:id="x">a</p><p xml:id="y">b</p><p xml:id="x">c</p>
        <p xml:id="z__dup2">d</p><p xml:id="z__dup2">e</p>"#;
    let (mut p, views) = project(&["V"], &[(0, 0, tei("", body))]);
    let dims = dimensions(&[
        r#"{"id":"x","name":"X","element":"p","attr":{"name":"xml:id","equals":"x"},
            "label":{"attribute":"xml:id"},"filter":true}"#,
        r#"{"id":"z","name":"Z","element":"p","attr":{"name":"xml:id","equals":"z__dup2"},
            "label":{"attribute":"xml:id"},"filter":true}"#,
        r#"{"id":"dup","name":"Dup","element":"p","attr":{"name":"xml:id","equals":"z__dup2__dup2"},
            "label":{"attribute":"xml:id"},"filter":true}"#,
        r#"{"id":"any","name":"Any","element":"p","attr":{"name":"xml:id"},
            "label":{"attribute":"xml:id"},"filter":true}"#,
    ]);
    let loaded = load(&mut p, &views, &dims, None).expect("within the budget");
    let file = p.files[0];
    assert_eq!(values(&loaded.dimensions[0]), ["x"]);
    assert_eq!(loaded.dimensions[0].values[0].regions[&file].intervals().len(), 2);
    assert_eq!(values(&loaded.dimensions[1]), ["z__dup2"]);
    assert!(values(&loaded.dimensions[2]).is_empty());
    assert_eq!(values(&loaded.dimensions[3]), ["x", "y", "z__dup2"]);
}

#[test]
fn a_load_interrupted_mid_way_is_no_result_not_an_error() {
    let persons: String = (0..400)
        .map(|i| format!(r#"<persName ref="person {}">p</persName>"#, i % 150))
        .collect();
    let (mut p, views) = project(&["V"], &[(0, 0, tei("", &format!("<p>{persons}</p>")))]);
    let dims = dimensions(&[r#"{"id":"persons","name":"Persons","element":"persName",
        "label":{"attribute":"ref"},"filter":true}"#]);
    p.db.with_lifecycle_tx(|tx| {
        let conn = tx.conn();
        // SQLite interrupts a statement from its progress handler, as the
        // deadline's guard does; the handler fires after a few statements.
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let calls = std::sync::Arc::new(calls);
        let seen = calls.clone();
        conn.progress_handler(50, Some(move || seen.fetch_add(1, std::sync::atomic::Ordering::Relaxed) >= 3))
            .expect("install the handler");
        let interrupted = load_dimension_values(conn, &views, &dims, None);
        conn.progress_handler(0, None::<fn() -> bool>).expect("remove the handler");
        assert!(matches!(interrupted, Ok(None)), "{interrupted:?}");
        assert!(calls.load(std::sync::atomic::Ordering::Relaxed) > 3);
        assert!(load_dimension_values(conn, &views, &dims, None).expect("load").is_some());
        Ok(())
    })
    .expect("tx");
}

/// A dimension's child label reads like a result set's entity label when a
/// profile rule depends on an ancestor: `foreign` is omitted only inside
/// `front`, so the heads of siblings under `front` lose their foreign, and a
/// letter under another parent keeps it.
#[test]
fn a_child_label_under_an_ancestor_rule_matches_the_result_set_label() {
    let doc = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text>
        <front>
          <div type="letter"><head>Alpha <foreign>n1</foreign></head><p>gold</p></div>
          <div type="letter"><head>Beta <foreign>n2</foreign></head><p>gold</p></div>
          <div type="letter"><head>Gamma <foreign>n3</foreign></head><p>gold</p></div>
        </front>
        <body><div type="letter"><head>Delta <foreign>n4</foreign></head><p>gold</p></div></body>
        </text></TEI>"#;
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    let view = db.ensure_view("Edition").expect("view");
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("0.xml").unwrap(),
            "0.xml",
            ViewFileKind::Tei,
        )
        .expect("register");
    db.load_source_file(sf, doc, &ConflictMap::default()).expect("load");
    db.bind_view_file(view, sf, ViewFileKind::Tei, 0).expect("bind");
    let mut profile = SearchProfile::default_profile();
    profile.rule.push(Rule {
        element: "foreign".into(),
        attr: None,
        ancestor: Some("front".into()),
        kind: RuleKind::Omit,
        trim: None,
        inner_whitespace: None,
        qualifier: None,
        normalized_from: None,
        children: Vec::new(),
    });
    db.with_lifecycle_tx(|tx| IrDb::set_search_profile_in_conn(tx.conn(), &profile))
        .expect("profile");
    db.rebuild_route_map(view).expect("route map");
    db.materialise_layer_b_identity(view).expect("layer b");
    datei_store_build::ir::search_index::build(&mut db, |_| {}).expect("build");
    let sets = r#"[{"id":"letters","name":"Letters","element":"div",
        "attr":{"name":"type","equals":"letter"},"label":{"child":"head"}}]"#;
    db.with_lifecycle_tx(|tx| {
        tx.conn().execute(
            "INSERT INTO view_config (view_id, key, value) VALUES (?1, 'search.result_sets', ?2)",
            rusqlite::params![view.0, sets],
        )?;
        Ok(())
    })
    .expect("sets");

    let norm = Switches {
        form: Form::Normalized,
        case: Case::Insensitive,
        fuzzy: false,
    };
    let set_labels: Vec<String> = db
        .with_lifecycle_tx(|tx| {
            let conn = tx.conn();
            let vocab = Vocabulary::load(conn).expect("load").expect("built");
            let deadline = Instant::now() + BUDGET;
            let words = match search(conn, &vocab, &profile, "gold", norm, None, None, deadline).expect("search") {
                SearchOutcome::Matched { words, .. } => words,
                other => panic!("{other:?}"),
            };
            let r = results(conn, norm.form, &words, Listing::Overview, None, deadline)
                .expect("results")
                .expect("within the budget");
            Ok(r.views
                .iter()
                .flat_map(|v| &v.listings)
                .filter(|s| s.id == "letters")
                .flat_map(|s| s.shown().into_iter().filter_map(|e| e.entity_label.clone()))
                .collect())
        })
        .expect("tx");

    let dims = dimensions(&[r#"{"id":"letters","name":"Letters","element":"div",
        "attr":{"name":"type","equals":"letter"},"label":{"child":"head"},"filter":true}"#]);
    let mut p = Project { _dir: dir, db, files: vec![sf.0] };
    let loaded = load(&mut p, &[view], &dims, None).expect("within the budget");
    assert_eq!(values(&loaded.dimensions[0]), ["Alpha", "Beta", "Gamma", "Delta n4"]);
    assert_eq!(set_labels, values(&loaded.dimensions[0]));
}
