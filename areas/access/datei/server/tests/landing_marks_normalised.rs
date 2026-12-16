//! A reading page opened from a hit in the normalized form: in a view that
//! renders an element from an attribute the hit is marked over the rendered
//! value, in a view that renders the source it is marked on the source
//! characters.

#![allow(clippy::disallowed_methods)]

use std::time::Instant;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use datei_store_build::ir::search_profile::SearchProfile;
use datei_store_build::ir::search_query::{landing_marks, Case, Form, LandingQuery, Switches, Vocabulary, BUDGET};
use datei_store_build::ir::view_config::{self, ViewConfigKey};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{page_setup, search_index, IrDb, ViewId};
use datei_store_build::odd::conflict::ConflictMap;
use datei_web::presenter::search_page::{mark_map, LandingModel, MarkModel};
use datei_web::viewer::entity_links::EntityLinks;
use datei_web::viewer::{render_html_for_chunk_with_links, HighlightSpec, RequestParams};
use rusqlite::Connection;
use tempfile::TempDir;
use tower::ServiceExt;

use crate::support;

const NORM: Switches = Switches {
    form: Form::Normalized,
    case: Case::Insensitive,
    fuzzy: false,
};

const DIPL: Switches = Switches { form: Form::Diplomatic, ..NORM };

/// A word split by a line break and an anchor, the continuation normalised
/// to nothing.
const BODY: &str = "<p><w norm=\"Naturwissenschaften\">Naturwissen-</w><lb/><anchor/>\
                    <w norm=\"\">schaften</w> <w>sind</w></p>";

/// A view of one file holding `body`, indexed with the value place `w/@norm`; with `ruled` the view
/// renders `w` from `@norm`.
fn fixture(body: &str, ruled: bool) -> (TempDir, Connection, ViewId) {
    let dir = TempDir::new().expect("tempdir");
    let path = dir.path().join(".tei-ir.sqlite");
    let mut db = IrDb::open(&path).expect("open");
    let mut profile = SearchProfile::default_profile();
    profile.rule.retain(|r| r.element != "note");
    let mut declared = datei_store_build::processing::realisation::tei_default_declaration().to_vec();
    declared.push(
        serde_json::from_str(r#"{"name":"spelling","places":[{"element":"w","attribute":"norm"}]}"#)
            .expect("realisation"),
    );
    db.with_lifecycle_tx(|tx| {
        IrDb::set_search_profile_in_conn(tx.conn(), &profile)?;
        IrDb::set_realisations_in_conn(tx.conn(), &declared)
    })
    .expect("profile");
    let view = db.ensure_view("Text").expect("view");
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
    db.rebuild_route_map(view).expect("route map");
    db.materialise_layer_b_identity(view).expect("layer b");
    db.with_lifecycle_tx(|tx| {
        support::seed_default_with_main_text_slot(tx.conn(), view)?;
        let slot = page_setup::list_slots(tx.conn(), view)?[0].id;
        for item in page_setup::list_grid_items(tx.conn(), view)? {
            page_setup::bind_item_to_slot(tx.conn(), item.id, Some(slot))?;
        }
        if ruled {
            view_config::set::<String>(
                tx,
                view,
                &ViewConfigKey::ViewRealisation,
                &r#"{"spelling":{"level":"norm","substitute":true}}"#.to_string(),
            )?;
        }
        Ok(())
    })
    .expect("page setup");
    search_index::build(&mut db, |_| {}).expect("build");
    db.close().expect("close");
    let conn = Connection::open(&path).expect("open");
    (dir, conn, view)
}

/// The page of the only unit of `view` with the occurrences of `input` marked
/// as a landing does.
fn marked_page(conn: &Connection, view: ViewId, input: &str) -> String {
    let profile = IrDb::get_search_profile_in_conn(conn).expect("profile");
    let vocab = Vocabulary::load(conn).expect("load").expect("built");
    let found = landing_marks(
        conn,
        &vocab,
        &profile,
        &support::default_render(conn, view),
        &LandingQuery {
            input,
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
    let marks = mark_map(&LandingModel {
        back_to_results_href: "/proj/search?v=1&q=x".into(),
        marks: found
            .occurrences
            .iter()
            .map(|o| MarkModel {
                id: "hit".into(),
                ranges: o.ranges.clone(),
                approximate: o.approximate,
            })
            .collect(),
        requested: false,
    });
    render_html_for_chunk_with_links(
        &datei_web::ReadHandle::new(conn),
        view,
        0,
        &[],
        &HighlightSpec::default(),
        &RequestParams::default(),
        Some(&marks),
        &EntityLinks::default(),
    )
    .expect("render")
}

#[test]
fn a_hit_in_a_ruled_view_marks_the_rendered_value_inside_the_word() {
    let (_dir, conn, view) = fixture(BODY, true);
    let html = marked_page(&conn, view, "naturwissenschaften");
    assert!(
        html.contains(r#"<mark class="datei-search-hit" id="hit">Naturwissenschaften</mark></tei-w>"#),
        "{html}"
    );
}

#[test]
fn a_hit_in_an_unruled_view_marks_the_source_characters() {
    let (_dir, conn, view) = fixture(BODY, false);
    let html = marked_page(&conn, view, "naturwissenschaften");
    assert!(
        html.contains(r#"<mark class="datei-search-hit" id="hit">Naturwissen-</mark></tei-w>"#),
        "{html}"
    );
}

/// A word whose value is substituted for its content, a nested element
/// before its first text.
const NESTED: &str = "<p><w norm=\"vnd2\"><unclear>v</unclear>nd</w></p>";

#[test]
fn a_hit_on_a_value_with_a_nested_child_is_marked_on_the_first_text_node() {
    let (_dir, conn, view) = fixture(NESTED, true);
    let profile = IrDb::get_search_profile_in_conn(&conn).expect("profile");
    let vocab = Vocabulary::load(&conn).expect("load").expect("built");
    let found = landing_marks(
        &conn,
        &vocab,
        &profile,
        &support::default_render(&conn, view),
        &LandingQuery {
            input: "vnd2",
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
    let first: i64 = conn
        .query_row(
            "SELECT id FROM nodes WHERE kind = 'text' ORDER BY doc_order LIMIT 1 \
             OFFSET (SELECT COUNT(*) FROM nodes WHERE kind = 'text' AND doc_order < \
                     (SELECT doc_order FROM nodes WHERE element_name = 'unclear'))",
            [],
            |r| r.get(0),
        )
        .expect("first text node");
    let ranges: Vec<_> = found
        .occurrences
        .iter()
        .flat_map(|o| o.ranges.iter().map(|r| (r.node, r.start, r.end)))
        .collect();
    assert_eq!(ranges, [(first, 0, 4)]);
    let html = marked_page(&conn, view, "vnd2");
    assert!(
        html.contains(r#"data-datei-form-text="vnd"><mark class="datei-search-hit" id="hit">vnd2</mark></tei-w>"#),
        "{html}"
    );
}

/// A word whose value is substituted for its content, a note holding text of its own.
const NOTED: &str = "<p><w norm=\"Outer\">alpha<note>beta</note></w></p>";

#[test]
fn a_hit_inside_a_note_in_a_substituted_word_is_marked_on_the_note_text() {
    let (_dir, conn, view) = fixture(NOTED, true);
    let profile = IrDb::get_search_profile_in_conn(&conn).expect("profile");
    let vocab = Vocabulary::load(&conn).expect("load").expect("built");
    let found = landing_marks(
        &conn,
        &vocab,
        &profile,
        &support::default_render(&conn, view),
        &LandingQuery {
            input: "alphabeta",
            switches: DIPL,
            view,
            position: 0,
            hit: None,
            filter: None,
        },
        Instant::now() + BUDGET,
    )
    .expect("landing")
    .expect("marks");
    let note_text: i64 = conn
        .query_row(
            "SELECT t.id FROM nodes t JOIN nodes n ON n.id = t.parent_id \
             WHERE t.kind = 'text' AND n.element_name = 'note'",
            [],
            |r| r.get(0),
        )
        .expect("note text node");
    let ranges: Vec<_> = found
        .occurrences
        .iter()
        .flat_map(|o| o.ranges.iter().map(|r| (r.node, r.start, r.end)))
        .collect();
    assert!(ranges.contains(&(note_text, 0, 4)), "{ranges:?}");
    assert_eq!(ranges.len(), 2, "{ranges:?}");
}

#[tokio::test]
async fn a_diplomatic_hit_on_an_emptied_word_is_listed_and_its_page_opens() {
    let (dir, conn, _view) = fixture(BODY, true);
    drop(conn);
    let assets = support::publish_all(dir.path(), &support::shortcode("0001"));
    let config = std::collections::HashMap::from([(support::shortcode("0001"), "Edition".into())]);
    let state = std::sync::Arc::new(
        crate::support::state(assets.path(), config, Default::default())
            .await
            .expect("state"),
    );
    let get = |uri: &'static str| {
        let router = crate::support::mount(state.clone());
        async move {
            let resp = router
                .oneshot(Request::get(uri).body(Body::empty()).unwrap())
                .await
                .expect("oneshot");
            let status = resp.status();
            let body = axum::body::to_bytes(resp.into_body(), 4 * 1024 * 1024).await.unwrap();
            (status, String::from_utf8_lossy(&body).to_string())
        }
    };
    let (status, body) = get("/0001/search?q=schaften&form=dipl").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains(r#"<span class="entry-label">Chunk 1</span>"#), "{body}");
    assert!(
        body.contains(r#"<span class="snippet-text" dir="auto">Naturwissen- <mark>schaften</mark> sind</span>"#),
        "{body}"
    );
    let at = body.find(r#"<a class="entry" href=""#).expect("entry link");
    let rest = &body[at + r#"<a class="entry" href=""#.len()..];
    let href = rest[..rest.find('"').expect("end")].replace("&amp;", "&");
    let (status, page) = get(Box::leak(href.into_boxed_str())).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert!(
        page.contains(r#"data-datei-form-text="Naturwissen-">Naturwissenschaften</tei-w>"#),
        "{page}"
    );

    // A search without a form is diplomatic: its landing URL carries no
    // form, and the opened unit's way back to the results carries none.
    let first_entry = |body: &str| {
        let at = body.find(r#"<a class="entry" href=""#).expect("entry link");
        let rest = &body[at + r#"<a class="entry" href=""#.len()..];
        rest[..rest.find('"').expect("end")].replace("&amp;", "&")
    };
    let (_, body) = get("/0001/search?q=schaften").await;
    let href = first_entry(&body);
    assert!(!href.contains("form="), "{href}");
    let (status, page) = get(Box::leak(href.into_boxed_str())).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert!(page.contains(r#"href="/0001/search?v=1&amp;q=schaften""#), "{page}");

    // A normalized search keeps its form in the landing URL and marks the
    // rendered value.
    let (_, body) = get("/0001/search?q=naturwissenschaften&form=norm").await;
    let href = first_entry(&body);
    assert!(href.contains("form=norm"), "{href}");
    let (status, page) = get(Box::leak(href.into_boxed_str())).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert!(
        page.contains(r#"<mark class="datei-search-hit""#) && page.contains(">Naturwissenschaften</mark>"),
        "{page}"
    );
}
