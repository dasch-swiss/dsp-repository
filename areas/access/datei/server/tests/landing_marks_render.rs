//! Search marks drawn into the reading render: a landing's occurrences as
//! `<mark>`s in the edition text, one id per occurrence per page, and the
//! render unchanged without them.

#![allow(clippy::disallowed_methods)]

use std::collections::HashMap;

use datei_store_build::ir::search_query::MarkRange;
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{page_setup, IrDb, ViewId};
use datei_store_build::odd::conflict::ConflictMap;
use datei_store_build::processing::dom_generator_ir::MarkMap;
use datei_web::presenter::search_page::{mark_map, LandingModel, MarkModel};
use datei_web::viewer::entity_links::EntityLinks;
use datei_web::viewer::{
    render_html_for_chunk_with_links, render_html_for_chunk_with_variants, HighlightSpec, RequestParams,
};
use rusqlite::Connection;
use tempfile::TempDir;

use crate::support;

const BODY: &str = "<p>a<del>l</del>s xxabcxx ojo nota &lt;b&gt;</p>";

/// A view of one file holding [`BODY`], its text slot in `cells` cells.
fn fixture(cells: usize) -> (TempDir, Connection, ViewId) {
    let dir = TempDir::new().expect("tempdir");
    let path = dir.path().join(".tei-ir.sqlite");
    let mut db = IrDb::open(&path).expect("open");
    let view = db.ensure_view("Text").expect("view");
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("a.xml").unwrap(),
            "a.xml",
            ViewFileKind::Tei,
        )
        .expect("register");
    let tei = format!(r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body>{BODY}</body></text></TEI>"#);
    db.load_source_file(sf, &tei, &ConflictMap::default()).expect("load");
    db.bind_view_file(view, sf, ViewFileKind::Tei, 0).expect("bind");
    db.rebuild_route_map(view).expect("route map");
    db.materialise_layer_b_identity(view).expect("layer b");
    db.with_lifecycle_tx(|tx| {
        support::seed_default_with_main_text_slot(tx.conn(), view)?;
        let slot = page_setup::list_slots(tx.conn(), view)?[0].id;
        for _ in 1..cells {
            page_setup::insert_item_in_row(tx.conn(), view, 0, page_setup::InsertPosition::Right)?;
        }
        for item in page_setup::list_grid_items(tx.conn(), view)? {
            page_setup::bind_item_to_slot(tx.conn(), item.id, Some(slot))?;
        }
        Ok(())
    })
    .expect("page setup");
    db.close().expect("close");
    let conn = Connection::open(&path).expect("open");
    (dir, conn, view)
}

/// The id of the text node whose text is `text`.
fn text_node(conn: &Connection, text: &str) -> i64 {
    conn.query_row("SELECT id FROM nodes WHERE kind = 'text' AND text_value = ?1", [text], |r| {
        r.get(0)
    })
    .expect("text node")
}

fn occurrence(id: &str, ranges: &[(i64, usize, usize)], approximate: bool) -> MarkModel {
    MarkModel {
        id: id.into(),
        ranges: ranges
            .iter()
            .map(|&(node, start, end)| MarkRange { node, start, end })
            .collect(),
        approximate,
    }
}

fn landing(marks: Vec<MarkModel>, requested: bool) -> LandingModel {
    LandingModel {
        back_to_results_href: "/proj/search?v=1&q=x".into(),
        marks,
        requested,
    }
}

fn render(conn: &Connection, view: ViewId, highlight: &HighlightSpec, marks: &MarkMap) -> String {
    render_html_for_chunk_with_links(
        &datei_web::ReadHandle::new(conn),
        view,
        0,
        &[],
        highlight,
        &RequestParams::default(),
        Some(marks),
        &EntityLinks::default(),
    )
    .expect("render")
}

fn plain(conn: &Connection, view: ViewId) -> String {
    render_html_for_chunk_with_variants(
        &datei_web::ReadHandle::new(conn),
        view,
        0,
        &[],
        &HighlightSpec::default(),
        &RequestParams::default(),
    )
    .expect("render")
}

#[test]
fn a_mark_changes_only_the_text_it_marks() {
    let (_dir, conn, view) = fixture(1);
    let s = text_node(&conn, "s xxabcxx ojo nota <b>");
    let marks = mark_map(&landing(vec![occurrence("hit-1-3-3", &[(s, 10, 13)], false)], false));
    let expected = plain(&conn, view).replacen(
        "xx ojo nota",
        r#"xx <mark class="datei-search-hit" id="hit-1-3-3">ojo</mark> nota"#,
        1,
    );
    assert_eq!(render(&conn, view, &HighlightSpec::default(), &marks), expected);
}

#[test]
fn ranges_of_one_occurrence_that_meet_are_one_mark_with_its_id() {
    let (_dir, conn, view) = fixture(1);
    let s = text_node(&conn, "s xxabcxx ojo nota <b>");
    // Two tokens of one occurrence with no separator between them.
    let marks = mark_map(&landing(vec![occurrence("hit-1-1-2", &[(s, 4, 5), (s, 5, 7)], false)], true));
    let html = render(&conn, view, &HighlightSpec::default(), &marks);
    assert!(
        html.contains(r#"s xx<mark class="datei-search-hit" id="hit-1-1-2" tabindex="-1" autofocus>abc</mark>xx"#),
        "{html}"
    );
}

#[test]
fn a_hit_across_markup_is_one_occurrence_with_one_id() {
    let (_dir, conn, view) = fixture(1);
    let (a, l, s) = (
        text_node(&conn, "a"),
        text_node(&conn, "l"),
        text_node(&conn, "s xxabcxx ojo nota <b>"),
    );
    let marks = mark_map(&landing(
        vec![occurrence("hit-7-0-0", &[(a, 0, 1), (l, 0, 1), (s, 0, 1)], false)],
        true,
    ));
    let html = render(&conn, view, &HighlightSpec::default(), &marks);
    assert!(
        html.contains(r#"<mark class="datei-search-hit" id="hit-7-0-0" tabindex="-1" autofocus>a</mark><tei-del "#),
        "{html}"
    );
    assert!(
        html.contains(
            r#"><mark class="datei-search-hit">l</mark></tei-del><mark class="datei-search-hit">s</mark> xxabcxx"#
        ),
        "{html}"
    );
}

#[test]
fn a_hit_inside_a_word_marks_exactly_its_characters() {
    let (_dir, conn, view) = fixture(1);
    let s = text_node(&conn, "s xxabcxx ojo nota <b>");
    let marks = mark_map(&landing(
        vec![
            occurrence("hit-1-2-2", &[(s, 4, 7)], true),
            occurrence("hit-1-5-5", &[(s, 19, 22)], false),
        ],
        false,
    ));
    let html = render(&conn, view, &HighlightSpec::default(), &marks);
    assert!(
        html.contains(
            r#"s xx<mark class="datei-search-hit datei-search-hit-approximate" id="hit-1-2-2">abc</mark>xx ojo nota <mark class="datei-search-hit" id="hit-1-5-5">&lt;b&gt;</mark>"#
        ),
        "{html}"
    );
}

#[test]
fn overlapping_occurrences_are_drawn_once_each_part() {
    let (_dir, conn, view) = fixture(1);
    let s = text_node(&conn, "s xxabcxx ojo nota <b>");
    // The phrase "ojo nota" requested, its word "ojo" listed after it: the
    // word lies within the phrase, so the phrase is drawn whole.
    let phrase_first = mark_map(&landing(
        vec![
            occurrence("hit-1-3-4", &[(s, 10, 18)], false),
            occurrence("hit-1-3-3", &[(s, 10, 13)], false),
        ],
        true,
    ));
    let html = render(&conn, view, &HighlightSpec::default(), &phrase_first);
    assert!(
        html.contains(
            r#"xx <mark class="datei-search-hit" id="hit-1-3-4" tabindex="-1" autofocus>ojo nota</mark> &lt;b&gt;"#
        ),
        "{html}"
    );
    // The word requested: it is drawn for itself, the rest of the phrase
    // for the phrase.
    let word_first = mark_map(&landing(
        vec![
            occurrence("hit-1-3-3", &[(s, 10, 13)], false),
            occurrence("hit-1-3-4", &[(s, 10, 18)], false),
        ],
        true,
    ));
    let html = render(&conn, view, &HighlightSpec::default(), &word_first);
    assert!(
        html.contains(
            r#"xx <mark class="datei-search-hit" id="hit-1-3-3" tabindex="-1" autofocus>ojo</mark><mark class="datei-search-hit" id="hit-1-3-4"> nota</mark> &lt;b&gt;"#
        ),
        "{html}"
    );
}

#[test]
fn a_node_in_two_cells_carries_its_mark_id_once() {
    let (_dir, conn, view) = fixture(2);
    let s = text_node(&conn, "s xxabcxx ojo nota <b>");
    let marks = mark_map(&landing(vec![occurrence("hit-1-3-3", &[(s, 10, 13)], false)], true));
    let html = render(&conn, view, &HighlightSpec::default(), &marks);
    assert_eq!(html.matches(r#"<mark class="datei-search-hit""#).count(), 2);
    assert_eq!(html.matches(r#"id="hit-1-3-3""#).count(), 1);
}

#[test]
fn element_highlighting_and_marks_together() {
    let (_dir, conn, view) = fixture(1);
    let l = text_node(&conn, "l");
    let marks = mark_map(&landing(vec![occurrence("hit-1-0-0", &[(l, 0, 1)], false)], true));
    let highlight = HighlightSpec::from_query_map(&HashMap::from([
        ("hi".to_string(), "true".to_string()),
        ("elem".to_string(), "del".to_string()),
    ]));
    let html = render(&conn, view, &highlight, &marks);
    let del = &html[html.find("<tei-del").expect("del")..];
    let del = &del[..del.find("</tei-del>").expect("del end")];
    assert!(del.contains(datei_web::viewer::HIGHLIGHT_CLASS), "{del}");
    assert!(
        del.ends_with(r#"><mark class="datei-search-hit" id="hit-1-0-0" tabindex="-1" autofocus>l</mark>"#),
        "{del}"
    );
}
