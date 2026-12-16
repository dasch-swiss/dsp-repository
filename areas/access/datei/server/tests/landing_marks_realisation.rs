//! A landing's marks follow what the page shows at the request's selected levels: a hit in a form
//! the page does not display as text marks the place element, and a toggle's levels reach both
//! the page and its marks.

#![allow(clippy::disallowed_methods)]

use std::collections::HashMap;
use std::time::Instant;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use datei_store_build::ir::search_query::{landing_marks, Case, Form, MarkRange, Switches, Vocabulary, BUDGET};
use datei_store_build::ir::view_config::{self, ViewConfigKey};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{page_setup, search_index, IrDb, ViewId};
use datei_store_build::odd::conflict::ConflictMap;
use datei_web::presenter::search_page::{mark_map, LandingModel, MarkModel};
use datei_web::viewer::carried_query::CarriedQuery;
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

/// A toggle whose `norm` option shows the normalised spelling and whose `sic` option shows the
/// uncorrected text.
const TOGGLES: &str = r#"[{"name":"mode","label":"Mode","default":"base","options":[
    {"name":"base","label":"base"},
    {"name":"norm","label":"norm","levels":{"spelling":"norm"}},
    {"name":"sic","label":"sic","levels":{"corrections":"sic"}}]}]"#;

/// The value place `w/@norm`, as search indexes it by default.
const SPELLING: &str = r#"{"name":"spelling","places":[{"element":"w","attribute":"norm"}]}"#;

/// The value place `w/@norm` with `search.diplomatic` routing the `norm` level into the source
/// sequence.
const ROUTED_SPELLING: &str =
    r#"{"name":"spelling","places":[{"element":"w","attribute":"norm"}],"search":{"diplomatic":["norm"]}}"#;

/// A view of one file holding `body`, indexed with the TEI default realisations and the value
/// place `w/@norm`, `setting` as its `view.realisation` and [`TOGGLES`] as its toggles.
fn fixture(body: &str, setting: &str) -> (TempDir, Connection, ViewId) {
    fixture_declaring(body, setting, SPELLING)
}

/// [`fixture`] with the realisation `spelling` as given (JSON).
fn fixture_declaring(body: &str, setting: &str, spelling: &str) -> (TempDir, Connection, ViewId) {
    let dir = TempDir::new().expect("tempdir");
    let path = dir.path().join(".tei-ir.sqlite");
    let mut db = IrDb::open(&path).expect("open");
    let mut declared = datei_store_build::processing::realisation::tei_default_declaration();
    declared.push(serde_json::from_str(spelling).expect("realisation"));
    db.with_lifecycle_tx(|tx| IrDb::set_realisations_in_conn(tx.conn(), &declared))
        .expect("declare");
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
        view_config::set::<String>(tx, view, &ViewConfigKey::ViewRealisation, &setting.to_string())?;
        view_config::set::<String>(tx, view, &ViewConfigKey::SearchScopedLabel, &"Search the text".to_string())?;
        view_config::set::<String>(tx, view, &ViewConfigKey::ViewToggles, &TOGGLES.to_string())
    })
    .expect("configure");
    search_index::build(&mut db, |_| {}).expect("build");
    db.close().expect("close");
    let conn = Connection::open(&path).expect("open");
    (dir, conn, view)
}

/// What a request holding `params` shows of the only unit of `view`: the occurrences of `input`
/// as the landing marks them at the levels the toggles select, as `(text, start, end)` of each
/// range's text node, and the page rendered with those marks.
fn landed(
    conn: &Connection,
    view: ViewId,
    input: &str,
    switches: Switches,
    params: &[(&str, &str)],
) -> (Vec<(String, usize, usize)>, String) {
    let query: HashMap<String, String> = params.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    let carried = CarriedQuery::for_view(&datei_web::ReadHandle::new(conn), view, &query).expect("carried");
    let profile = IrDb::get_search_profile_in_conn(conn).expect("profile");
    let vocab = Vocabulary::load(conn).expect("load").expect("built");
    let found = landing_marks(
        conn,
        &vocab,
        &profile,
        input,
        switches,
        view,
        carried.realisation(),
        0,
        None,
        None,
        Instant::now() + BUDGET,
    )
    .expect("landing")
    .expect("marks");
    let ranges = found
        .occurrences
        .iter()
        .flat_map(|o| &o.ranges)
        .map(|r| {
            let text: String = conn
                .query_row("SELECT text_value FROM nodes WHERE id = ?1", [r.node], |row| row.get(0))
                .expect("text node");
            (text, r.start, r.end)
        })
        .collect();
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
    let html = render_html_for_chunk_with_links(
        &datei_web::ReadHandle::new(conn),
        view,
        0,
        &[],
        &HighlightSpec::default(),
        &carried.overlay(&RequestParams(query.into())),
        Some(&marks),
        &EntityLinks::default(),
    )
    .expect("render");
    (ranges, html)
}

fn range(text: &str, start: usize, end: usize) -> (String, usize, usize) {
    (text.to_string(), start, end)
}

const SUBSTITUTING: &str = r#"{"spelling":{"level":"text","substitute":true}}"#;

#[test]
fn test_landing_hit_in_replaced_text_marks_whole_element() {
    let (_dir, conn, view) = fixture(r#"<p><w norm="Outermost">al<hi>p</hi>ha</w></p>"#, SUBSTITUTING);
    let (ranges, html) = landed(&conn, view, "outermost", NORM, &[("datei-mode", "norm")]);
    assert_eq!(ranges, [range("al", 0, 9)], "{html}");
    assert!(
        html.contains(
            r#"data-datei-form-text="alpha"><mark class="datei-search-hit" id="hit">Outermost</mark></tei-w>"#
        ),
        "{html}"
    );
}

#[test]
fn test_landing_hit_in_attribute_form_at_text_level_marks_whole_element() {
    let (_dir, conn, view) = fixture(r#"<p><w norm="Outermost">al<note>no</note>ha</w></p>"#, SUBSTITUTING);
    let (ranges, html) = landed(&conn, view, "outermost", NORM, &[]);
    assert_eq!(ranges, [range("al", 0, 2), range("ha", 0, 2)], "{html}");
}

#[test]
fn test_landing_hit_on_an_attribute_routed_into_the_source_sequence_marks_whole_element() {
    let (_dir, conn, view) = fixture_declaring(
        r#"<p><w norm="Outermost">al<note>no</note>ha</w></p>"#,
        SUBSTITUTING,
        ROUTED_SPELLING,
    );
    let (ranges, html) = landed(&conn, view, "outermost", DIPL, &[]);
    assert_eq!(ranges, [range("al", 0, 2), range("ha", 0, 2)], "{html}");
}

/// A choice of a mistake and its correction, with a view that shows `level` of `corrections`.
fn corrected(level: &str) -> (TempDir, Connection, ViewId) {
    fixture(
        r#"<p>x <choice><sic>teh</sic><corr>the</corr></choice> y</p>"#,
        &format!(r#"{{"corrections":{{"level":"{level}"}}}}"#),
    )
}

#[test]
fn test_landing_hit_in_form_the_level_does_not_show_marks_place_element() {
    // (level shown, search, form searched, text nodes marked in full)
    let cases: [(&str, &str, Switches, &[&str]); 4] = [
        ("corr", "teh", DIPL, &["teh", "the"]),
        ("sic", "the", NORM, &["teh", "the"]),
        ("sic", "teh", DIPL, &["teh"]),
        ("corr", "the", NORM, &["the"]),
    ];
    for (level, input, switches, marked) in cases {
        let (_dir, conn, view) = corrected(level);
        let (ranges, html) = landed(&conn, view, input, switches, &[]);
        let expected: Vec<_> = marked.iter().map(|t| range(t, 0, 3)).collect();
        assert_eq!(ranges, expected, "level {level}, search {input}: {html}");
    }
}

#[tokio::test]
async fn test_landing_toggle_levels_reach_the_page_and_its_marks() {
    let (dir, conn, _view) = fixture(r#"<p>a <w norm="Outermost">alpha</w></p>"#, SUBSTITUTING);
    drop(conn);
    let assets = support::publish_all(dir.path(), &support::shortcode("0001"));
    let config = HashMap::from([(support::shortcode("0001"), "Edition".into())]);
    let state = std::sync::Arc::new(support::state(assets.path(), config, Default::default()).await.expect("state"));
    let get = |uri: String| {
        let router = support::mount(state.clone());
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
    let (_, results) = get("/0001/search?q=outermost&form=norm".into()).await;
    let at = results.find(r#"<a class="entry" href=""#).expect("entry link");
    let rest = &results[at + r#"<a class="entry" href=""#.len()..];
    let href = rest[..rest.find('"').expect("end")].replace("&amp;", "&");

    // The landing's link ends in the hit's fragment; the toggle goes before it.
    let with_toggle = |href: &str| match href.split_once('#') {
        Some((url, fragment)) => format!("{url}&datei-mode=norm#{fragment}"),
        None => format!("{href}&datei-mode=norm"),
    };
    let (status, text) = get(href.clone()).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert!(
        text.contains(r#"<mark class="datei-search-hit""#) && text.contains(">alpha</mark>"),
        "{text}"
    );

    let (status, norm) = get(with_toggle(&href)).await;
    assert_eq!(status, StatusCode::OK, "{norm}");
    assert!(
        norm.contains(r#"data-datei-form-text="alpha"><mark class="datei-search-hit""#)
            && norm.contains(">Outermost</mark>"),
        "{norm}"
    );
}

#[test]
fn test_landing_mark_keyed_to_an_element_marks_the_value_written_into_it() {
    let (_dir, conn, view) = fixture(r#"<p><w norm="Outer"/> <w>b</w></p>"#, SUBSTITUTING);
    let element: i64 = conn
        .query_row(
            "SELECT n.id FROM nodes n JOIN attributes a ON a.node_id = n.id \
             WHERE n.element_name = 'w' AND a.name = 'norm'",
            [],
            |r| r.get(0),
        )
        .expect("w element");
    let query = HashMap::from([("datei-mode".to_string(), "norm".to_string())]);
    let carried = CarriedQuery::for_view(&datei_web::ReadHandle::new(&conn), view, &query).expect("carried");
    let marks = mark_map(&LandingModel {
        back_to_results_href: "/proj/search?v=1&q=x".into(),
        marks: vec![MarkModel {
            id: "hit".into(),
            ranges: vec![MarkRange { node: element, start: 0, end: 5 }],
            approximate: false,
        }],
        requested: false,
    });
    let html = render_html_for_chunk_with_links(
        &datei_web::ReadHandle::new(&conn),
        view,
        0,
        &[],
        &HighlightSpec::default(),
        &carried.overlay(&RequestParams(query.into())),
        Some(&marks),
        &EntityLinks::default(),
    )
    .expect("render");
    assert!(
        html.contains(r#"<mark class="datei-search-hit" id="hit">Outer</mark></tei-w>"#),
        "{html}"
    );
}

/// The first `snippet-text` of a results page, with its marks as `<mark>`.
fn snippet_of(results: &str) -> String {
    let at = results.find(r#"<span class="snippet-text" dir="auto">"#).expect("a snippet");
    let rest = &results[at + r#"<span class="snippet-text" dir="auto">"#.len()..];
    rest[..rest.find("</span>").expect("snippet end")].to_string()
}

#[tokio::test]
async fn test_toggle_levels_reach_the_page_its_landing_marks_and_the_snippet_alike() {
    let (dir, conn, _view) = fixture(
        r#"<p><w norm="Outermost">alpha</w> <w norm="Second">beta</w></p>"#,
        SUBSTITUTING,
    );
    drop(conn);
    let assets = support::publish_all(dir.path(), &support::shortcode("0001"));
    let config = HashMap::from([(support::shortcode("0001"), "Edition".into())]);
    let state = std::sync::Arc::new(support::state(assets.path(), config, Default::default()).await.expect("state"));
    let get = |uri: String| {
        let router = support::mount(state.clone());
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
    // (the toggle in the URL, the snippet, the page's substituted text, the page's marked text)
    let cases: [(&str, &str, &str, &str); 2] = [
        (
            "&datei-mode=norm",
            "Outermost <mark>Second</mark>",
            r#"data-datei-form-text="alpha">Outermost</tei-w>"#,
            r#"data-datei-form-text="beta"><mark class="datei-search-hit" id="hit-1-1-1" tabindex="-1" autofocus>Second</mark></tei-w>"#,
        ),
        (
            "",
            "alpha <mark>Second</mark>",
            r#"data-norm="Outermost">alpha</tei-w>"#,
            r#"<mark class="datei-search-hit" id="hit-1-1-1" tabindex="-1" autofocus>beta</mark></tei-w>"#,
        ),
    ];
    for (toggle, snippet, text, marked) in cases {
        let (status, results) = get(format!("/0001/search?q=second&form=norm&scope=view-1{toggle}")).await;
        assert_eq!(status, StatusCode::OK, "search{toggle}: {results}");
        assert_eq!(snippet_of(&results), snippet, "snippet{toggle}: {results}");
        let at = results.find(r#"<a class="entry" href=""#).expect("entry link");
        let rest = &results[at + r#"<a class="entry" href=""#.len()..];
        let href = rest[..rest.find('"').expect("end")].replace("&amp;", "&");
        let (status, page) = get(href.clone()).await;
        assert_eq!(status, StatusCode::OK, "{href}: {page}");
        assert!(page.contains(text), "page{toggle}: {page}");
        assert!(page.contains(marked), "marks{toggle}: {page}");
    }
}
