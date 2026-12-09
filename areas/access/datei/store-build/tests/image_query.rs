//! The reads of the bound images: the ranges a unit covers, the images
//! overlapping a range, the images containing each of a set of nodes.

use std::time::{Duration, Instant};

use datei_core_testing::ProjectBuilder;
use datei_store_build::files::{FileRole, LogicalPath, ProjectFiles};
use datei_store_build::ir::config_doc::ConfigDoc;
use datei_store_build::ir::image_query::{images_for_nodes, images_in_range, unit_ranges, BoundImage, FileRange};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{image_map, IrDb, NodeId, SourceFileId, ViewId};
use datei_store_build::odd::conflict::ConflictMap;
use datei_store_build::rebuild::rebuild;
use datei_store_build_testing::{config_toml, project_files_where};
use rusqlite::Connection;

fn path(p: &str) -> LogicalPath {
    LogicalPath::new(p).expect("a logical path")
}

fn tei(body: &str) -> String {
    format!(r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body>{body}</body></text></TEI>"#)
}

/// One view binding one loaded file per `(path, body)`, in order;
/// `configure` runs per file before derived state is rebuilt.
fn project(files: &[(&str, &str)], configure: fn(&Connection, ViewId, i64)) -> (IrDb, ViewId, Vec<SourceFileId>) {
    let mut db = IrDb::open_in_memory().expect("open");
    let view = db.ensure_view("view-1").expect("view");
    let mut ids = Vec::new();
    for (i, (name, body)) in files.iter().enumerate() {
        let sf = db.register_source_file(&path(name), name, ViewFileKind::Tei).expect("register");
        db.load_source_file(sf, &tei(body), &ConflictMap::default()).expect("load");
        db.bind_view_file(view, sf, ViewFileKind::Tei, i as i32).expect("bind");
        db.with_lifecycle_tx(|tx| {
            configure(tx.conn(), view, sf.0);
            Ok(())
        })
        .expect("configure");
        ids.push(sf);
    }
    db.with_lifecycle_tx(datei_store_build::pipeline::rebuild_project_derived)
        .expect("derived state");
    (db, view, ids)
}

fn split_per_file(_: &Connection, _: ViewId, _: i64) {}

fn whole(conn: &Connection, view: ViewId, _: i64) {
    conn.execute(
        "UPDATE view_config SET value = 'none' WHERE view_id = ?1 AND key = 'view.chunking'",
        [view.0],
    )
    .expect("chunking none");
}

fn split_at_pb(conn: &Connection, view: ViewId, sf: i64) {
    for (key, value) in [("mode", "per_element"), ("split_element", "pb")] {
        conn.execute(
            "INSERT INTO view_config (view_id, key, value) VALUES (?1, ?2, ?3)",
            rusqlite::params![view.0, format!("split_config.{sf}.{key}"), value],
        )
        .expect("split config");
    }
}

fn load_map(db: &mut IrDb, map: &str, tables: &[(&str, &str)]) {
    let mut project = ProjectBuilder::new();
    project
        .insert(path("map.toml"), FileRole::ImageMap, map.as_bytes().to_vec())
        .expect("insert");
    for (p, text) in tables {
        project
            .insert(path(p), FileRole::ImageTable, text.as_bytes().to_vec())
            .expect("insert");
    }
    let files = ProjectFiles::open(project.into_source()).expect("the project opens");
    db.with_lifecycle_tx(|tx| image_map::load(tx.conn(), &files, "images", &path("map.toml")))
        .expect("the map loads");
}

/// `<pb>`s by `xml:id`, `<figure>`s by `@facs`, both on one host.
const MAP: &str = r#"[[source]]
name = "s"
kind = "iiif_image"
iiif_version = 3
template = "https://iiif.invalid/{key}"

[[rule]]
name = "pages"
selector = "tei-pb"
key = [{ xml_id = true }]
source = "s"
role = "facsimile"

[[rule]]
name = "photos"
selector = "tei-figure"
key = [{ attribute = "facs" }]
source = "s"
role = "photo"
"#;

/// Two manuscript pages, a note with a page of its own, a figure on the
/// second page.
const PAGES: &str = r#"<pb n="1" xml:id="p1"/><l n="l1">a</l><l n="l2">b</l><pb n="2" xml:id="p2"/><l n="l3">c</l><note n="note"><pb n="n1" xml:id="n1"/><l n="l4">in the note</l></note><l n="l5">d</l><figure n="fig" facs="ph1"><l n="l6">e</l></figure>"#;

fn pages() -> (IrDb, ViewId, SourceFileId) {
    let (mut db, view, ids) = project(&[("g.xml", PAGES)], split_per_file);
    load_map(&mut db, MAP, &[]);
    (db, view, ids[0])
}

/// `(doc_order, subtree_end)` of the element whose `@n` is `n`.
fn span(db: &IrDb, n: &str) -> (i64, i64) {
    db.conn()
        .query_row(
            "SELECT doc_order, subtree_end FROM nodes \
             WHERE id = (SELECT node_id FROM attributes WHERE name = 'n' AND value = ?1)",
            [n],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .expect("the element")
}

fn node(db: &IrDb, n: &str) -> NodeId {
    db.conn()
        .query_row("SELECT node_id FROM attributes WHERE name = 'n' AND value = ?1", [n], |r| {
            Ok(NodeId(r.get(0)?))
        })
        .expect("the element")
}

/// The last path segment of each image's service URL: its key.
fn keys(images: &[BoundImage]) -> Vec<&str> {
    images
        .iter()
        .map(|i| i.service_url.rsplit('/').next().expect("a segment"))
        .collect()
}

fn in_range(db: &IrDb, sf: SourceFileId, from: i64, to: i64) -> Vec<BoundImage> {
    images_in_range(db.conn(), &[FileRange { source_file_id: sf, from, to }]).expect("images")
}

/// The images governing the element whose `@n` is `n`.
fn for_node(db: &IrDb, n: &str) -> Vec<BoundImage> {
    let node = node(db, n);
    images_for_nodes(db.conn(), &[node])
        .expect("images")
        .get(&node)
        .map(|images| images.to_vec())
        .unwrap_or_default()
}

#[test]
fn test_unit_between_two_pages_gets_the_earlier_pages_images() {
    let (db, _, sf) = pages();
    let (from, to) = span(&db, "l2");
    assert_eq!(keys(&in_range(&db, sf, from, to)), ["p1"]);
}

#[test]
fn test_unit_crossing_a_page_gets_both_pages_images() {
    let (db, _, sf) = pages();
    let images = in_range(&db, sf, span(&db, "l2").0, span(&db, "l3").1);
    assert_eq!(keys(&images), ["p1", "p2"]);
}

#[test]
fn test_range_ending_just_before_a_page_does_not_overlap_it() {
    let (db, _, sf) = pages();
    let p2 = span(&db, "2").0;
    assert!(!keys(&in_range(&db, sf, 0, p2 - 1)).contains(&"p2"));
}

#[test]
fn test_range_starting_just_after_a_page_range_does_not_overlap_it() {
    let (db, _, sf) = pages();
    let p2 = span(&db, "2").0;
    assert_eq!(keys(&in_range(&db, sf, p2, p2)), ["p2"]);
}

#[test]
fn test_last_page_governs_to_the_end_of_the_file() {
    let (db, _, sf) = pages();
    let (_, end) = span(&db, "l6");
    assert!(keys(&in_range(&db, sf, end, end)).contains(&"p2"));
}

#[test]
fn test_note_page_does_not_join_a_units_images() {
    let (db, _, sf) = pages();
    let (from, to) = span(&db, "note");
    assert_eq!(keys(&in_range(&db, sf, from, to)), ["p2"]);
}

#[test]
fn test_note_page_governs_the_notes_own_nodes() {
    let (db, _, _) = pages();
    assert_eq!(keys(&for_node(&db, "l4")), ["p2", "n1"]);
}

#[test]
fn test_nested_figure_gives_the_outer_page_first() {
    let (db, _, _) = pages();
    let images = for_node(&db, "l6");
    let roles: Vec<(&str, &str)> = keys(&images).into_iter().zip(images.iter().map(|i| i.role.as_str())).collect();
    assert_eq!(roles, [("p2", "facsimile"), ("ph1", "photo")]);
}

#[test]
fn test_many_nodes_read_together_get_each_their_own_images() {
    let (db, _, _) = pages();
    // Out of document order, one node twice.
    let names = ["l6", "l1", "l2", "2", "l3", "l4", "l5", "fig", "note", "l1"];
    let nodes: Vec<NodeId> = names.iter().map(|n| node(&db, n)).collect();
    let bound = images_for_nodes(db.conn(), &nodes).expect("images");
    let of = |n: &str| keys(&bound[&node(&db, n)]).join(" ");
    assert_eq!(
        ["l1", "l3", "l4", "fig", "l6"].map(of),
        ["p1", "p2", "p2 n1", "p2 ph1", "p2 ph1"]
    );
    // Two nodes under the same anchors share one list.
    let (l1, l2) = (node(&db, "l1"), node(&db, "l2"));
    assert!(std::sync::Arc::ptr_eq(&bound[&l1], &bound[&l2]));
}

#[test]
fn test_an_image_is_numbered_by_its_place_among_its_files_images_of_its_role() {
    let (db, _, sf) = pages();
    let numbers = |images: Vec<BoundImage>| -> Vec<(String, i64)> {
        images
            .into_iter()
            .map(|i| (keys(std::slice::from_ref(&i))[0].to_string(), i.number))
            .collect()
    };
    // The note's page counts among the file's pages; the photo is its role's first.
    assert_eq!(numbers(for_node(&db, "l4")), [("p2".to_string(), 2), ("n1".to_string(), 3)]);
    assert_eq!(numbers(for_node(&db, "l6"))[1], ("ph1".to_string(), 1));
    // A unit's read gives the same numbers.
    let (from, to) = span(&db, "l3");
    assert_eq!(numbers(in_range(&db, sf, from, to)), [("p2".to_string(), 2)]);
}

#[test]
fn test_an_image_overlapping_two_ranges_comes_once() {
    let (db, _, sf) = pages();
    let ranges = [span(&db, "l1"), span(&db, "l2")].map(|(from, to)| FileRange { source_file_id: sf, from, to });
    assert_eq!(keys(&images_in_range(db.conn(), &ranges).expect("images")), ["p1"]);
}

#[test]
fn test_row_label_takes_precedence_over_the_rule_label() {
    let (mut db, _, ids) = project(&[("g.xml", PAGES)], split_per_file);
    load_map(
        &mut db,
        &MAP.replace(
            "template = \"https://iiif.invalid/{key}\"",
            "template = \"https://iiif.invalid/{value}\"\ntable = \"t.csv\"",
        )
        .replace("role = \"facsimile\"", "role = \"facsimile\"\nlabel = \"Page\""),
        &[("t.csv", "key,value,label\np1,u1,Recto\np2,u2,\n")],
    );
    let labels: Vec<Option<String>> = in_range(&db, ids[0], 0, span(&db, "l3").1)
        .into_iter()
        .map(|i| i.label)
        .collect();
    assert_eq!(labels, [Some("Recto".to_string()), Some("Page".to_string())]);
}

#[test]
fn test_chunk_range_includes_the_preamble_the_first_chunk_absorbs() {
    let (db, view, ids) = project(&[("g.xml", &format!(r#"<p n="pre">before</p>{PAGES}"#))], split_at_pb);
    let root: i64 = db
        .conn()
        .query_row(
            "SELECT doc_order FROM nodes WHERE source_file_id = ?1 AND parent_id IS NULL",
            [ids[0].0],
            |r| r.get(0),
        )
        .expect("the root");
    let ranges = unit_ranges(db.conn(), view, 0).expect("ranges");
    assert_eq!(
        ranges,
        [FileRange { source_file_id: ids[0], from: root, to: span(&db, "2").0 - 1 }]
    );
}

#[test]
fn test_a_chunk_is_the_one_at_its_display_position_whatever_its_order_index() {
    let (db, view, _) = project(&[("g.xml", PAGES)], split_at_pb);
    // `order_index` with gaps, in reverse document order.
    db.conn()
        .execute(
            "UPDATE chunk_orders SET order_index = 100 - 10 * order_index WHERE view_id = ?1",
            [view.0],
        )
        .expect("reorder");
    let chunks = datei_store_build::ir::route::list_route_map_ordered(db.conn(), view).expect("chunks");
    assert!(chunks.len() > 1, "{chunks:?}");
    for (position, chunk) in chunks.iter().enumerate() {
        let ranges = unit_ranges(db.conn(), view, position).expect("ranges");
        assert_eq!(ranges[0].to, chunk.doc_order_end, "unit {position}");
    }
}

#[test]
fn test_unit_with_no_page_gets_the_images_of_the_range_it_lies_in() {
    let body = r#"<pb n="1" xml:id="p1"/><l>a</l><l>b</l><l>c</l><pb n="2" xml:id="p2"/><l>d</l>"#;
    let (mut db, view, ids) = project(&[("g.xml", body)], |conn, view, sf| {
        for (key, value) in [("mode", "per_element"), ("split_element", "l")] {
            conn.execute(
                "INSERT INTO view_config (view_id, key, value) VALUES (?1, ?2, ?3)",
                rusqlite::params![view.0, format!("split_config.{sf}.{key}"), value],
            )
            .expect("split config");
        }
    });
    load_map(&mut db, MAP, &[]);
    // Unit 1 is the second `<l>`, which holds no `<pb>`.
    let ranges = unit_ranges(db.conn(), view, 1).expect("ranges");
    assert_eq!(ranges[0].source_file_id, ids[0]);
    assert_eq!(keys(&images_in_range(db.conn(), &ranges).expect("images")), ["p1"]);
}

#[test]
fn test_whole_view_ranges_follow_the_sort_index() {
    let (mut db, view, ids) = project(&[("a.xml", PAGES), ("b.xml", r#"<pb n="b1" xml:id="b1"/><l>z</l>"#)], whole);
    db.with_lifecycle_tx(|tx| {
        tx.conn()
            .execute("UPDATE view_files SET sort_index = 1 - sort_index WHERE view_id = ?1", [view.0])?;
        Ok(())
    })
    .expect("reorder");
    load_map(&mut db, MAP, &[]);
    let ranges = unit_ranges(db.conn(), view, 0).expect("ranges");
    let files: Vec<SourceFileId> = ranges.iter().map(|r| r.source_file_id).collect();
    assert_eq!(files, [ids[1], ids[0]]);
    assert_eq!(ranges[0].from, 0);
    assert_eq!(keys(&images_in_range(db.conn(), &ranges).expect("images"))[0], "b1");
}

#[test]
fn test_driven_window_range_is_its_cell_nodes() {
    let doc = ConfigDoc::parse(&config_toml()).expect("the fixture configuration");
    let mut db = IrDb::open_in_memory().expect("open");
    rebuild(&mut db, &project_files_where(|_| true), &doc, |_| {}).expect("rebuild");
    let view: ViewId = db
        .conn()
        .query_row("SELECT id FROM views WHERE name = 'driven'", [], |r| Ok(ViewId(r.get(0)?)))
        .expect("the driven view");
    let (sf, from, to): (i64, i64, i64) = db
        .conn()
        .query_row(
            "SELECT n.source_file_id, n.doc_order, n.subtree_end FROM nodes n \
             JOIN source_files f ON f.id = n.source_file_id \
             WHERE f.original_path = 'b/two.xml' AND n.xml_id = 'x'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .expect("the cell node");
    let ranges = unit_ranges(db.conn(), view, 0).expect("ranges");
    assert_eq!(ranges, [FileRange { source_file_id: SourceFileId(sf), from, to }]);
    assert_eq!(keys(&images_in_range(db.conn(), &ranges).expect("images")), ["img-x"]);
}

/// Resolving a large edition stays within a budget: a file of 4000
/// manuscript pages of 25 lines each, every page bound.
#[test]
fn test_resolve_of_a_large_file_stays_within_its_budget() {
    let body: String = (0..4000)
        .map(|p| {
            let lines: String = (0..25).map(|l| format!("<l>{p} {l}</l>")).collect();
            format!(r#"<pb xml:id="f{p}"/>{lines}"#)
        })
        .collect();
    let (mut db, _, ids) = project(&[("big.xml", &body)], split_per_file);
    let started = Instant::now();
    load_map(&mut db, MAP, &[]);
    let took = started.elapsed();
    assert!(took < Duration::from_secs(2), "resolving took {took:?}");
    let all = in_range(&db, ids[0], 0, i64::MAX);
    assert_eq!(all.len(), 4000);
}
