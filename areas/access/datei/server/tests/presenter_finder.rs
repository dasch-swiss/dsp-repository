//! The presenter's finder panel: on a reading page of a view with a finder,
//! the view's units are listed beside the text by label with their shown
//! fields; selected values, ranges and an order narrow and sort
//! them; every state is the reading page's address, carried by its chrome.

#![allow(clippy::disallowed_methods)]

use std::collections::HashMap;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use datei_server::serve::ServeState;
use datei_store_build::ir::view_config::{self, ViewConfigKey};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{fields_index, search_index, IrDb};
use datei_store_build::odd::conflict::ConflictMap;
use tempfile::TempDir;
use tower::ServiceExt;

use crate::support;

const FIELDS: &str = r#"[
  {"id":"person","name":"Person","type":"text","element":"persName","value":"text",
   "collation":"de","filterable":true,"sortable":true,"shown":true},
  {"id":"ort","name":"Ort","type":"text","element":"placeName","value":"text",
   "collation":"de","filterable":true,"sortable":false,"shown":true},
  {"id":"datum","name":"Datum","type":"date","element":"date","value":{"attribute":"when"},
   "filterable":true,"sortable":true,"shown":false},
  {"id":"zahl","name":"Zahl","type":"number","element":"num","value":{"attribute":"value"},
   "filterable":true,"sortable":true,"shown":false},
  {"id":"nichts","name":"Nichts","type":"text","element":"nothing","value":"text",
   "collation":"de","filterable":true,"sortable":false,"shown":false}
]"#;

/// Fields that are only shown: nothing to sort, narrow or range.
const SHOWN_ONLY: &str = r#"[
  {"id":"person","name":"Person","type":"text","element":"persName","value":"text",
   "filterable":false,"sortable":false,"shown":true}
]"#;

/// Eight letters: person, place, date (none for Hans) and a number.
const LETTERS: [(&str, &str, Option<&str>, u32); 8] = [
    ("Anna", "Basel", Some("1849-03-14"), 5),
    ("Berta", "Bern", Some("1850"), 3),
    ("Clara", "Basel", Some("1855-06"), 10),
    ("Dora", "Zürich", Some("1856"), 7),
    ("Emil", "Bern", Some("1849-12-31"), 1),
    ("Fritz", "Basel", Some("1860"), 5),
    ("Gerda", "Zürich", Some("1855-12-31"), 9),
    ("Hans", "Bern", None, 2),
];

fn letter(person: &str, place: &str, date: Option<&str>, num: u32) -> String {
    let date = date.map_or(String::new(), |d| format!(r#"<date when="{d}"/>"#));
    format!(
        r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body><p><persName>{person}</persName> <placeName>{place}</placeName>{date}<num value="{num}"/></p></body></text></TEI>"#
    )
}

/// A panel TOC naming three views: a view with a finder offers it beside
/// the finder, and the view without one always shows it.
const TOC: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><standOff>
  <list type="toc">
    <item corresp="Briefe"/>
    <item corresp="Einzel"/>
    <item corresp="Plain"/>
  </list>
</standOff></TEI>"##;

/// The edition `keller`. `Briefe` holds the eight letters, three units a
/// page, with the fields; `Einzel` one letter with a finder label and no
/// fields; `Plain` one letter without a finder; `Verborgen` has a finder
/// but is not published.
/// With `built` false the fields were never built.
async fn fixture(built: bool) -> (TempDir, Arc<ServeState>) {
    fixture_with(built, "disable").await
}

/// The edition with a panel TOC beside the finder, which the reader then
/// sees first.
async fn fixture_with_toc(built: bool) -> (TempDir, Arc<ServeState>) {
    fixture_opts(built, "disable", false, true, true).await
}

/// The same edition with `finder.unavailable` of `Briefe` set to `unavailable`.
async fn fixture_with(built: bool, unavailable: &str) -> (TempDir, Arc<ServeState>) {
    fixture_opts(built, unavailable, false, true, false).await
}

/// The edition with `Briefe` offering free-text chips and its search index
/// built or left out.
async fn fixture_chips(indexed: bool) -> (TempDir, Arc<ServeState>) {
    fixture_opts(true, "disable", true, indexed, false).await
}

async fn fixture_opts(
    built: bool,
    unavailable: &str,
    free_text: bool,
    indexed: bool,
    toc: bool,
) -> (TempDir, Arc<ServeState>) {
    let work = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&work.path().join(".tei-ir.sqlite")).expect("open");
    let mut files = Vec::new();
    for (i, (person, place, date, num)) in LETTERS.iter().enumerate() {
        let path = format!("letters/{}.xml", i + 1);
        let sf = db
            .register_source_file(
                &datei_store_build::files::LogicalPath::new(&path).unwrap(),
                &path,
                ViewFileKind::Tei,
            )
            .expect("register");
        db.load_source_file(sf, &letter(person, place, *date, *num), &ConflictMap::default())
            .expect("load");
        files.push(sf);
    }
    let finders: [(&str, &[usize], Option<&str>); 4] = [
        ("Briefe", &[0, 1, 2, 3, 4, 5, 6, 7], Some("Briefe finden")),
        ("Einzel", &[0], Some("Einzelbrief")),
        ("Plain", &[0], None),
        ("Verborgen", &[0], Some("Verborgen")),
    ];
    for (name, units, label) in finders {
        let view = db
            .with_lifecycle_tx(|tx| datei_store_build::ir::db::ensure_view_with_name_in_conn(tx.conn(), name, name))
            .expect("view");
        for (i, &file) in units.iter().enumerate() {
            db.bind_view_file(view, files[file], ViewFileKind::Tei, i as i32).expect("bind");
        }
        db.rebuild_route_map(view).expect("route map");
        db.materialise_layer_b_identity(view).expect("layer b");
        db.with_lifecycle_tx(|tx| {
            support::seed_default_with_main_text_slot(tx.conn(), view)?;
            if let Some(label) = label {
                let size = if name == "Briefe" { "3" } else { "5" };
                view_config::set::<String>(tx, view, &ViewConfigKey::FinderLabel, &label.into())?;
                view_config::set::<String>(tx, view, &ViewConfigKey::FinderPageSize, &size.into())?;
            }
            if name == "Briefe" {
                view_config::set::<String>(tx, view, &ViewConfigKey::ViewUnitSelectLabel, &"Brief".into())?;
                view_config::set::<String>(tx, view, &ViewConfigKey::FinderFields, &FIELDS.into())?;
                view_config::set::<String>(tx, view, &ViewConfigKey::FinderUnavailable, &unavailable.into())?;
                if free_text {
                    view_config::set::<String>(tx, view, &ViewConfigKey::FinderFreeText, &"Text".into())?;
                }
            }
            if name == "Einzel" {
                view_config::set::<String>(tx, view, &ViewConfigKey::FinderFields, &SHOWN_ONLY.into())?;
                view_config::set::<String>(tx, view, &ViewConfigKey::FinderLayout, &"stacked".into())?;
                view_config::set::<String>(tx, view, &ViewConfigKey::FinderCountLabel, &"Brief".into())?;
            }
            Ok(())
        })
        .expect("config");
    }
    if toc {
        db.with_lifecycle_tx(|tx| {
            datei_store_build::ir::toc::load(
                tx.conn(),
                "Verzeichnis",
                datei_store_build::ir::toc::TocRole::Panel,
                "toc.xml",
                TOC,
            )
        })
        .expect("toc");
    }
    if built {
        fields_index::build(&mut db, |_| {}).expect("fields");
    }
    if indexed {
        search_index::build(&mut db, |_| {}).expect("search index");
    }
    db.close().expect("close");
    let assets = support::publish(work.path(), &support::shortcode("0002"), &["Briefe", "Einzel", "Plain"]);
    let config = HashMap::from([(support::shortcode("0002"), "Keller".into())]);
    let state = Arc::new(
        crate::support::state(assets.path(), config, Default::default())
            .await
            .expect("state"),
    );
    (assets, state)
}

async fn get(state: &Arc<ServeState>, uri: &str) -> (StatusCode, String) {
    let resp = crate::support::mount(state.clone())
        .oneshot(Request::get(uri).body(Body::empty()).unwrap())
        .await
        .expect("oneshot");
    let status = resp.status();
    let body = axum::body::to_bytes(resp.into_body(), 4 * 1024 * 1024).await.unwrap();
    (status, String::from_utf8_lossy(&body).to_string())
}

async fn page(state: &Arc<ServeState>, uri: &str) -> String {
    let (status, body) = get(state, uri).await;
    assert_eq!(status, StatusCode::OK, "{uri}: {body}");
    body
}

const READING: &str = "/0002/Briefe/chunk/1";

/// The panel of a reading page: from its element to the end of its body.
fn panel(html: &str) -> &str {
    let from = html.find(r#"id="finder-panel-root""#).expect("panel");
    let panel = &html[from..];
    &panel[..panel.find("</aside>").expect("panel end")]
}

/// The unit list of the panel.
fn units(html: &str) -> &str {
    let panel = panel(html);
    let from = panel.find(r#"<ol class="units">"#).expect("list");
    &panel[from..from + panel[from..].find("</ol>").unwrap()]
}

/// The first shown value of each listed unit, in order.
fn names(html: &str) -> Vec<String> {
    panel(html)
        .split(r#"<li><a class="entity-label""#)
        .skip(1)
        .map(|li| {
            let li = &li[..li.find("</li>").unwrap()];
            let at = li.find(r#"<span class="unit-value">"#).unwrap() + 25;
            li[at..at + li[at..].find('<').unwrap()].to_string()
        })
        .collect()
}

/// The values of the links of the filter `id`, in order.
fn options(html: &str, id: &str) -> Vec<String> {
    let html = panel(html);
    let from = html.find(&format!(r#"id="finder-panel-filter-{id}""#)).expect("filter");
    let filter = &html[from..from + html[from..].find("</details>").unwrap()];
    filter
        .split("<a class=\"opt")
        .skip(1)
        .map(|link| {
            let at = link.find(&format!(r#"id="finder-panel-opt-{id}-"#)).unwrap();
            let v = &link[at + format!(r#"id="finder-panel-opt-{id}-"#).len()..];
            urlencoding::decode(&v[..v.find('"').unwrap()]).unwrap().into_owned()
        })
        .collect()
}

/// The `href` of the link of the filter `id` whose value is `value`.
fn option_href(html: &str, id: &str, value: &str) -> String {
    let html = panel(html);
    let from = html.find(&format!(r#"id="finder-panel-filter-{id}""#)).expect("filter");
    let filter = &html[from..from + html[from..].find("</details>").unwrap()];
    let at = filter
        .find(&format!(r#"id="finder-panel-opt-{id}-{}""#, urlencoding::encode(value)))
        .expect("option");
    let tag = &filter[at..at + filter[at..].find('>').unwrap()];
    let href = tag.find(r#"href=""#).unwrap() + 6;
    tag[href..href + tag[href..].find('"').unwrap()].replace("&amp;", "&")
}

fn status(html: &str) -> String {
    const OPEN: &str = r#"<div class="results-status" role="status"><p>"#;
    let html = panel(html);
    let at = html.find(OPEN).expect("status") + OPEN.len();
    html[at..at + html[at..].find('<').unwrap()].to_string()
}

fn notices(html: &str) -> Vec<String> {
    panel(html)
        .split(r#"<p class="notice""#)
        .skip(1)
        .map(|n| {
            let n = &n[n.find('>').unwrap() + 1..];
            n[..n.find("</p>").unwrap()].to_string()
        })
        .collect()
}

/// The panel's form, from its tag to its end.
fn form(html: &str) -> &str {
    let html = panel(html);
    let from = html.find(r#"id="finder-panel-form""#).expect("form");
    &html[from..from + html[from..].find("</form>").unwrap()]
}

#[tokio::test]
async fn the_panel_shows_beside_the_text_of_a_reading_page_a_landing_and_a_landing_from_search() {
    let (_assets, state) = fixture(true).await;
    for uri in [
        READING,
        "/0002/Briefe",
        "/0002/Briefe/chunk/1?q=anna&build=000000000000",
    ] {
        let html = page(&state, uri).await;
        assert!(html.contains(r#"<details class="finder-panel" id="finder-panel-root">"#));
        assert!(html.contains("<summary>Briefe finden</summary>"));
        assert!(html.contains(r#"<h2 id="finder-panel-heading">Briefe finden</h2>"#));
        assert_eq!(names(&html), ["Anna", "Berta", "Clara"], "{uri}");
        assert_eq!(status(&html), "8");
        // The panel stands left of the text.
        assert!(html.find("finder-panel-root").unwrap() < html.find(r#"<div class="edition" data-ignore>"#).unwrap());
    }
    let landed = page(&state, "/0002/Briefe/chunk/1?q=anna&build=000000000000").await;
    assert!(landed.contains("← Back to results"));
}

#[tokio::test]
async fn a_view_without_a_finder_has_no_panel() {
    let (_assets, state) = fixture_with_toc(true).await;
    let html = page(&state, "/0002/Plain").await;
    assert!(!html.contains("finder-panel"));
    assert!(html.contains(r#"<nav class="toc" data-datei-part="panel-toc">"#));
}

#[tokio::test]
async fn the_panel_lists_its_units_with_their_shown_fields_in_pages() {
    let (_assets, state) = fixture(true).await;
    let html = page(&state, READING).await;
    assert!(html.contains(r#"href="/0002/Briefe/chunk/0""#));
    assert!(panel(&html).contains(r#"</a><div class="unit-fields"><span class="unit-field">"#));
    assert!(panel(&html)
        .contains(r#"<span class="unit-field"><span class="unit-value">Anna</span></span><span class="unit-field"><span class="unit-value">Basel</span></span>"#));
    assert!(panel(&html).contains(r#"href="/0002/Briefe/chunk/1?find.page=2&amp;focus=finder-panel-page-next""#));
    let two = page(&state, &format!("{READING}?find.page=3")).await;
    assert_eq!(names(&two), ["Gerda", "Hans"]);
    assert!(panel(&two).contains(r#"href="/0002/Briefe/chunk/7?find.page=3""#));
}

#[tokio::test]
async fn a_finder_state_never_makes_the_page_a_search_landing() {
    let (_assets, state) = fixture(true).await;
    let html = page(&state, &format!("{READING}?find.f.ort=Basel")).await;
    assert!(!html.contains("← Back to results"));
    let landed = page(&state, &format!("{READING}?q=anna&build=000000000000")).await;
    assert!(landed.contains("← Back to results"));
}

#[tokio::test]
async fn a_value_applies_on_click_and_its_link_deselects_it() {
    let (_assets, state) = fixture(true).await;
    let html = page(&state, READING).await;
    assert_eq!(options(&html, "ort"), ["Basel", "Bern", "Zürich"]);
    let select = option_href(&html, "ort", "Basel");
    assert_eq!(select, "/0002/Briefe/chunk/1?find.f.ort=Basel&focus=finder-panel-opt-ort-Basel");
    let chosen = page(&state, &select).await;
    assert_eq!(names(&chosen), ["Anna", "Clara", "Fritz"]);
    assert_eq!(status(&chosen), "3");
    assert!(chosen.contains("(selected)"));
    assert_eq!(
        option_href(&chosen, "ort", "Basel"),
        "/0002/Briefe/chunk/1?focus=finder-panel-opt-ort-Basel"
    );
    // Values of one field are alternatives; fields combine.
    let either = page(&state, &format!("{READING}?find.f.ort=Basel&find.f.ort=Bern")).await;
    assert_eq!(status(&either), "6");
    let both = page(&state, &format!("{READING}?find.f.ort=Basel&find.f.person=Clara")).await;
    assert_eq!(names(&both), ["Clara"]);
    // Zürich cannot combine with the selected Anna.
    let joint = page(&state, &format!("{READING}?find.f.person=Anna")).await;
    assert!(joint.contains("(not available)"));
    assert_eq!(options(&joint, "ort"), ["Basel"]);
}

#[tokio::test]
async fn a_value_link_keeps_the_unit_the_flags_and_the_rest_of_the_state() {
    let (_assets, state) = fixture(true).await;
    let html = page(
        &state,
        &format!("{READING}?elem=persName&hi=true&panel=finder&find.f.ort=Basel"),
    )
    .await;
    assert_eq!(
        option_href(&html, "person", "Anna"),
        "/0002/Briefe/chunk/1?elem=persName&hi=true&panel=finder&find.f.ort=Basel&find.f.person=Anna&focus=finder-panel-opt-person-Anna"
    );
}

#[tokio::test]
async fn a_unit_link_keeps_the_state_and_the_flags() {
    let (_assets, state) = fixture(true).await;
    let html = page(
        &state,
        &format!("{READING}?elem=persName&hi=true&panel=finder&find.page=1&find.f.ort=Basel"),
    )
    .await;
    assert!(units(&html).contains(
        r#"href="/0002/Briefe/chunk/0?elem=persName&amp;hi=true&amp;panel=finder&amp;find.page=1&amp;find.f.ort=Basel""#
    ));
}

#[tokio::test]
async fn prev_next_the_unit_select_and_the_toc_links_keep_the_finder_state() {
    let (_assets, state) = fixture_with_toc(true).await;
    let html = page(&state, &format!("{READING}?panel=toc&find.f.ort=Basel")).await;
    assert!(html.contains(r#"href="/0002/Briefe/chunk/0?panel=toc&amp;find.f.ort=Basel""#));
    assert!(html.contains(r#"href="/0002/Briefe/chunk/2?panel=toc&amp;find.f.ort=Basel""#));
    assert!(html.contains(r#"href="/0002/Briefe?panel=toc&amp;find.f.ort=Basel""#));
    let select = &html[html.find(r#"<form class="unit-select""#).expect("select")..];
    let select = &select[..select.find("</form>").unwrap()];
    assert!(select.contains(r#"<input type="hidden" name="find.f.ort" value="Basel">"#));
    // The tab back to the finder keeps the list as it was left.
    assert!(html.contains(r#"<a href="/0002/Briefe/chunk/1?panel=finder&amp;find.f.ort=Basel">Briefe finden</a>"#));
    let back = page(&state, &format!("{READING}?panel=finder&find.f.ort=Basel")).await;
    assert_eq!(status(&back), "3");
}

#[tokio::test]
async fn apply_keeps_the_position_and_the_flags_and_restarts_the_list() {
    let (_assets, state) = fixture(true).await;
    let html = page(
        &state,
        &format!("{READING}?elem=persName&hi=true&find.page=2&find.p.person=2&find.f.ort=Basel"),
    )
    .await;
    let form = form(&html);
    assert!(html.contains(
        r#"<form class="finder-form" id="finder-panel-form" role="search" aria-label="Briefe finden" method="get" action="/0002/Briefe/chunk/1">"#
    ));
    assert!(form.contains(r#"<input type="hidden" name="elem" value="persName">"#));
    assert!(form.contains(r#"<input type="hidden" name="hi" value="true">"#));
    assert!(form.contains(r#"<input type="hidden" name="find.f.ort" value="Basel">"#));
    assert!(!form.contains("find.page"));
    assert!(!form.contains("find.p."));
    assert!(form.contains(
        r#"<button type="submit" id="finder-panel-apply" name="focus" value="finder-panel-apply" hidden>Apply</button>"#
    ));
    // What the form submits: the list starts again at the unit's page.
    let applied = page(
        &state,
        &format!("{READING}?elem=persName&hi=true&find.f.ort=Basel&find.sort=&find.dir=asc"),
    )
    .await;
    assert_eq!(names(&applied), ["Anna", "Clara", "Fritz"]);
    assert!(!applied.contains("does not exist"));
}

#[tokio::test]
async fn a_form_submit_leaves_a_search_landing_behind() {
    let (_assets, state) = fixture(true).await;
    let html = page(&state, &format!("{READING}?q=anna&build=000000000000&elem=persName")).await;
    assert!(html.contains("← Back to results"));
    let form = form(&html);
    assert!(form.contains(r#"name="elem""#));
    assert!(!form.contains(r#"name="build""#));
    assert!(!form.contains(r#"name="q""#));
}

#[tokio::test]
async fn a_narrowing_term_keeps_the_rest_of_the_state() {
    let (_assets, state) = fixture(true).await;
    let html = page(&state, &format!("{READING}?find.f.ort=Basel&find.q.person=an")).await;
    assert_eq!(options(&html, "person"), ["Anna"]);
    assert!(html.contains(r#"name="find.q.person" type="search" form="finder-panel-form" value="an""#));
    assert_eq!(
        option_href(&html, "person", "Anna"),
        "/0002/Briefe/chunk/1?find.q.person=an&find.f.ort=Basel&find.f.person=Anna&focus=finder-panel-opt-person-Anna"
    );
    assert!(form(&html).contains(r#"<input type="hidden" name="find.f.ort" value="Basel">"#));
}

#[tokio::test]
async fn two_filters_narrowed_at_once_in_one_apply() {
    let (_assets, state) = fixture(true).await;
    // The form's serialisation, empty inputs included.
    let apply = format!(
        "{READING}?find.sort=&find.dir=asc&find.f.ort=Basel&find.q.person=an&find.q.ort=ba\
         &find.from.datum=&find.to.datum=&find.from.zahl=&find.to.zahl="
    );
    let html = page(&state, &apply).await;
    assert!(notices(&html).is_empty());
    assert_eq!(options(&html, "person"), ["Anna"]);
    assert_eq!(options(&html, "ort"), ["Basel"]);
    assert_eq!(names(&html), ["Anna", "Clara", "Fritz"]);
    assert!(html.contains(r#"name="find.q.ort" type="search" form="finder-panel-form" value="ba""#));
}

#[tokio::test]
async fn selected_values_come_first_on_every_value_page() {
    let (_assets, state) = fixture(true).await;
    let first = page(&state, &format!("{READING}?find.f.person=Hans")).await;
    assert_eq!(options(&first, "person"), ["Hans", "Anna", "Berta", "Clara"]);
    let second = page(&state, &format!("{READING}?find.f.person=Hans&find.p.person=2")).await;
    assert_eq!(options(&second, "person"), ["Hans", "Dora", "Emil", "Fritz"]);
    assert!(second.contains(r#"aria-label="Previous page of Person""#));
    // A link of the list keeps its page.
    assert!(option_href(&second, "person", "Dora").contains("find.p.person=2"));
}

/// The start tag of the element with the id `id`.
fn tag_of_id<'a>(html: &'a str, id: &str) -> &'a str {
    let at = html.find(&format!(r#"id="{id}""#)).unwrap_or_else(|| panic!("no {id}"));
    let tag = &html[html[..at].rfind('<').unwrap()..];
    &tag[..tag.find('>').unwrap()]
}

/// The `href` of the link with the id `id`, unescaped.
fn href_of_id(html: &str, id: &str) -> String {
    tag_of_id(html, id)
        .split(r#"href=""#)
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap()
        .replace("&amp;", "&")
}

#[tokio::test]
async fn paging_a_filters_values_keeps_the_filter_open_and_focuses_the_link() {
    let (_assets, state) = fixture(true).await;
    let first = page(&state, READING).await;
    assert!(first.contains(r#"<details class="filter" id="finder-panel-filter-person">"#));
    let next = href_of_id(&first, "finder-panel-filter-person-page-next");
    assert!(next.contains("find.p.person=2") && next.contains("focus=finder-panel-filter-person-page-next"));

    let second = page(&state, &next).await;
    assert!(second.contains(r#"<details class="filter" id="finder-panel-filter-person" open>"#));
    assert!(second.contains(r#"<details class="finder-panel" id="finder-panel-root" open>"#));
    assert!(tag_of_id(&second, "finder-panel-filter-person-page-next").contains("autofocus"));
    // "Previous" leads to the first page, which has no "Previous": it lands
    // on "Next" there, and the filter, with no page param left, stays open.
    let prev = href_of_id(&second, "finder-panel-filter-person-page-prev");
    assert!(prev.contains("focus=finder-panel-filter-person-page-next"));
    let back = page(&state, &prev).await;
    assert!(back.contains(r#"<details class="filter" id="finder-panel-filter-person" open>"#));
    assert!(tag_of_id(&back, "finder-panel-filter-person-page-next").contains("autofocus"));
}

#[tokio::test]
async fn paging_the_results_keeps_the_panel_open() {
    let (_assets, state) = fixture(true).await;
    let first = page(&state, READING).await;
    let next = href_of_id(&first, "finder-panel-page-next");
    assert!(next.contains("find.page=2") && next.contains("focus=finder-panel-page-next"));
    let second = page(&state, &next).await;
    assert!(second.contains(r#"<details class="finder-panel" id="finder-panel-root" open>"#));
}

#[tokio::test]
async fn hide_lists_the_available_and_the_selected_values() {
    let (_assets, state) = fixture_with(true, "hide").await;
    let zurich = page(&state, &format!("{READING}?find.f.ort=Zürich")).await;
    assert_eq!(options(&zurich, "person"), ["Dora", "Gerda"]);
    assert_eq!(options(&zurich, "ort"), ["Zürich", "Basel", "Bern"]);
    // A selected value that cannot combine stays listed, first.
    let joint = page(&state, &format!("{READING}?find.f.person=Anna&find.f.ort=Zürich")).await;
    assert_eq!(options(&joint, "person"), ["Anna", "Dora", "Gerda"]);
    assert_eq!(options(&joint, "ort"), ["Zürich", "Basel"]);
    // The ranges count: only Fritz is dated 1860.
    let dated = page(&state, &format!("{READING}?find.from.datum=1860")).await;
    assert_eq!(options(&dated, "person"), ["Fritz"]);
    assert_eq!(options(&dated, "ort"), ["Basel"]);
}

#[tokio::test]
async fn hide_pages_only_the_shown_values() {
    let (_assets, state) = fixture_with(true, "hide").await;
    let uri = format!("{READING}?find.f.ort=Basel&find.f.ort=Bern");
    let first = page(&state, &uri).await;
    assert_eq!(options(&first, "person"), ["Anna", "Berta", "Clara"]);
    assert!(first.contains("Page 1 of 2"));
    let second = page(&state, &format!("{uri}&find.p.person=2")).await;
    assert_eq!(options(&second, "person"), ["Emil", "Fritz", "Hans"]);
    assert!(second.contains("Page 2 of 2"));
}

#[tokio::test]
async fn a_filter_left_with_nothing_says_no_values_and_keeps_its_input() {
    let (_assets, state) = fixture_with(true, "hide").await;
    let html = page(&state, &format!("{READING}?find.from.datum=1861")).await;
    assert_eq!(notices(&html), ["no values", "no values"]);
    assert!(html.contains(r#"name="find.q.person" type="search" form="finder-panel-form""#));
    assert!(html.contains(r#"aria-describedby="finder-panel-narrow-person-notice""#));
    assert!(html.contains(r#"<p class="notice" id="finder-panel-narrow-person-notice">"#));
}

#[tokio::test]
async fn a_narrowing_that_matches_no_shown_value_says_no_match() {
    let (_assets, state) = fixture_with(true, "hide").await;
    // Berta is in Bern, which the selected Basel leaves out.
    let html = page(&state, &format!("{READING}?find.f.ort=Basel&find.q.person=berta")).await;
    assert_eq!(notices(&html), ["no match"]);
    assert!(html.contains(r#"name="find.q.person" type="search" form="finder-panel-form" value="berta""#));
    // With disable the same narrowing finds the value, shown as not available.
    let (_assets, plain) = fixture(true).await;
    let shown = page(&plain, &format!("{READING}?find.f.ort=Basel&find.q.person=berta")).await;
    assert!(shown.contains("(not available)"));
}

#[tokio::test]
async fn hide_lists_a_selected_value_a_narrowing_does_not_match() {
    let (_assets, state) = fixture_with(true, "hide").await;
    let html = page(
        &state,
        &format!("{READING}?find.f.ort=Basel&find.f.person=Anna&find.q.person=zzz"),
    )
    .await;
    assert_eq!(options(&html, "person"), ["Anna"]);
}

#[tokio::test]
async fn clear_drops_a_fields_selection_and_the_page() {
    let (_assets, state) = fixture(true).await;
    let html = page(&state, &format!("{READING}?find.f.ort=Basel&find.f.person=Anna&find.page=1")).await;
    assert!(html.contains(
        r#"<a class="clear" href="/0002/Briefe/chunk/1?find.f.person=Anna&amp;focus=finder-panel-filter-ort-summary">Clear Ort</a>"#
    ));
}

#[tokio::test]
async fn a_field_without_values_shows_nothing() {
    let (_assets, state) = fixture(true).await;
    let html = page(&state, READING).await;
    assert!(!html.contains("finder-panel-filter-nichts"));
    assert!(!html.contains("Nichts"));
}

#[tokio::test]
async fn ranges_narrow_dates_and_numbers_by_overlap() {
    let (_assets, state) = fixture(true).await;
    let year = page(&state, &format!("{READING}?find.from.datum=1855&find.to.datum=1855")).await;
    assert_eq!(names(&year), ["Clara", "Gerda"]);
    let until = page(&state, &format!("{READING}?find.to.datum=1855")).await;
    assert_eq!(status(&until), "5");
    assert_eq!(range_chip(&until, "datum"), "Datum: up to 1855");
    // Bounds the wrong way round are swapped; undated Hans is out.
    let swapped = page(&state, &format!("{READING}?find.from.datum=1856&find.to.datum=1850")).await;
    assert!(notices(&swapped).is_empty());
    assert_eq!(status(&swapped), "4");
    let numbers = page(&state, &format!("{READING}?find.from.zahl=4&find.to.zahl=9&find.page=1")).await;
    assert_eq!(names(&numbers), ["Anna", "Dora", "Fritz"]);
    assert_eq!(status(&numbers), "4");
}

#[tokio::test]
async fn an_order_sorts_ascending_or_descending() {
    let (_assets, state) = fixture(true).await;
    let desc = page(&state, &format!("{READING}?find.sort=person&find.dir=desc&find.page=1")).await;
    assert_eq!(names(&desc), ["Hans", "Gerda", "Fritz"]);
    assert!(desc.contains(r#"<option value="person" selected>Person</option>"#));
    assert!(desc.contains(r#"<option value="desc" selected>descending</option>"#));
    let dated = page(&state, &format!("{READING}?find.sort=datum&find.dir=desc&find.page=1")).await;
    assert_eq!(names(&dated), ["Fritz", "Dora", "Gerda"]);
    // Undated Hans comes last in both directions.
    let last = page(&state, &format!("{READING}?find.sort=datum&find.page=3")).await;
    assert_eq!(names(&last), ["Fritz", "Hans"]);
    let by_number = page(&state, &format!("{READING}?find.sort=zahl&find.page=1")).await;
    assert_eq!(names(&by_number), ["Emil", "Hans", "Berta"]);
}

#[tokio::test]
async fn the_list_opens_on_the_page_holding_the_displayed_unit() {
    let (_assets, state) = fixture(true).await;
    let html = page(&state, "/0002/Briefe/chunk/4").await;
    assert_eq!(names(&html), ["Dora", "Emil", "Fritz"]);
    assert!(units(&html).contains(r#"<a class="entity-label" href="/0002/Briefe/chunk/4" aria-current="page">"#));
    assert_eq!(units(&html).matches("aria-current").count(), 1);
    // In the order asked for.
    let sorted = page(&state, "/0002/Briefe/chunk/0?find.sort=person&find.dir=desc").await;
    assert_eq!(names(&sorted), ["Berta", "Anna"]);
    assert!(units(&sorted)
        .contains(r#"href="/0002/Briefe/chunk/0?find.sort=person&amp;find.dir=desc" aria-current="page""#));
    // A page asked for stays.
    let asked = page(&state, "/0002/Briefe/chunk/7?find.page=1").await;
    assert_eq!(names(&asked), ["Anna", "Berta", "Clara"]);
    // A unit outside the result: the first page, none current.
    let outside = page(&state, "/0002/Briefe/chunk/7?find.f.ort=Basel").await;
    assert_eq!(names(&outside), ["Anna", "Clara", "Fritz"]);
    assert!(!units(&outside).contains("aria-current"));
}

#[tokio::test]
async fn a_page_past_the_last_shows_the_last_with_its_notice() {
    let (_assets, state) = fixture(true).await;
    let html = page(&state, &format!("{READING}?find.page=9")).await;
    assert_eq!(names(&html), ["Gerda", "Hans"]);
    assert_eq!(notices(&html), ["Page 9 does not exist; showing page 3."]);
    assert!(html.contains(r#"<span aria-current="page">Page 3 of 3</span>"#));
}

#[tokio::test]
async fn what_cannot_be_read_is_ignored_with_a_notice() {
    let (_assets, state) = fixture(true).await;
    let unknown = page(&state, &format!("{READING}?find.f.nope=x")).await;
    assert_eq!(notices(&unknown), ["There is no filter “nope”; it was ignored."]);
    let value = page(&state, &format!("{READING}?find.f.ort=Atlantis")).await;
    assert_eq!(notices(&value), ["Ort has no value “Atlantis”; it was ignored."]);
    assert_eq!(status(&value), "8");
    let unread = "Part of the address could not be read and was ignored.";
    for query in [
        "find.sort=nothing",
        "find.dir=sideways",
        "find.from.datum=soon",
        "find.page=zero",
        "find.p.person=zero",
    ] {
        let html = page(&state, &format!("{READING}?{query}")).await;
        assert_eq!(notices(&html), [unread], "{query}");
    }
    let long = (0..600).map(|i| format!("x{i}=1")).collect::<Vec<_>>().join("&");
    let truncated = page(&state, &format!("{READING}?{long}")).await;
    assert_eq!(notices(&truncated), [unread]);
}

#[tokio::test]
async fn names_outside_the_finders_are_not_its_notices() {
    let (_assets, state) = fixture(true).await;
    let html = page(
        &state,
        &format!("{READING}?sort=nothing&dir=sideways&page=zero&f.nope=x&from.datum=soon&unknown=1"),
    )
    .await;
    assert!(notices(&html).is_empty());
    assert_eq!(status(&html), "8");
}

#[tokio::test]
async fn empty_parameters_raise_no_notice() {
    let (_assets, state) = fixture(true).await;
    let html = page(
        &state,
        &format!(
            "{READING}?find.sort=&find.dir=&find.page=&find.f.ort=&find.from.datum=&find.to.datum=&find.q.person=&find.p.person="
        ),
    )
    .await;
    assert!(notices(&html).is_empty());
    assert_eq!(status(&html), "8");
}

#[tokio::test]
async fn without_built_fields_the_panel_has_labels_only() {
    let (_assets, state) = fixture(false).await;
    let html = page(&state, READING).await;
    assert_eq!(status(&html), "8");
    assert!(!html.contains(r#"id="finder-panel-filters""#));
    assert!(!html.contains(r#"id="finder-panel-sort""#));
}

#[tokio::test]
async fn the_finder_renders_its_configured_layout() {
    let (_assets, state) = fixture(true).await;
    let stacked = page(&state, "/0002/Einzel").await;
    assert!(panel(&stacked).contains(r#"data-layout="stacked""#));
    let default = page(&state, READING).await;
    assert!(panel(&default).contains(r#"data-layout="columns""#));
}

#[tokio::test]
async fn a_view_whose_fields_are_only_shown_lists_its_units() {
    let (_assets, state) = fixture(true).await;
    let html = page(&state, "/0002/Einzel").await;
    assert!(html.contains(r#"<h2 id="finder-panel-heading">Einzelbrief</h2>"#));
    assert_eq!(status(&html), "1 Brief");
    assert!(units(&html).contains(r#"href="/0002/Einzel/chunk/0""#));
    assert!(units(&html).contains(r#"<span class="unit-value">Anna</span>"#));
}

#[tokio::test]
async fn the_inputs_are_labelled_and_every_id_carries_the_panel_prefix() {
    let (_assets, state) = fixture(true).await;
    let html = page(&state, READING).await;
    assert!(html.contains(
        r#"<button type="submit" id="finder-panel-apply" name="focus" value="finder-panel-apply" hidden>Apply</button>"#
    ));
    assert!(html.contains(r#"<label id="finder-panel-sort-label" for="finder-panel-sort">Sort by</label>"#));
    assert!(html.contains(r#"<select id="finder-panel-sort" name="find.sort" data-on:change="#));
    assert!(html.contains(r#"<option value="" selected>View order</option>"#));
    assert!(html.contains(
        r#"<select id="finder-panel-dir" name="find.dir" aria-labelledby="finder-panel-sort-label finder-panel-dir" data-on:change="#
    ));
    assert!(html.contains(r#"<option value="asc" selected>ascending</option>"#));
    assert!(html.contains(r#"<label class="sr-only" for="finder-panel-narrow-person">Person</label>"#));
    assert!(html.contains(r#"<label for="finder-panel-from-datum">from</label>"#));
    assert!(html.contains(r#"<label for="finder-panel-to-datum">to</label>"#));
    assert!(html.contains(r#"<legend class="sr-only">Datum</legend>"#));
    assert!(html.contains(
        r#"<div class="filters" id="finder-panel-filters"><h3 id="finder-panel-filters-heading">Filters</h3>"#
    ));
    // Every filter is closed until its narrowing term is set.
    assert!(html.contains(r#"<details class="filter" id="finder-panel-filter-ort">"#));
    assert!(html.contains(
        r#"<aside class="finder-panel-body" aria-labelledby="finder-panel-heading" data-layout="columns"><div class="finder-head"><h2 id="finder-panel-heading">"#
    ));
    assert!(html.contains(r#"<a class="entity-label" href="/0002/Briefe/chunk/"#));
    assert!(html.contains(
        r#"<a class="opt" id="finder-panel-opt-ort-Bern" href="/0002/Briefe/chunk/1?find.f.ort=Bern&amp;focus=finder-panel-opt-ort-Bern">"#
    ));
    // Every id of the panel is prefixed: the edition carries source ids.
    let ids: Vec<&str> = panel(&html)
        .split(r#" id=""#)
        .skip(1)
        .map(|id| &id[..id.find('"').unwrap()])
        .collect();
    assert!(!ids.is_empty());
    assert!(ids.iter().all(|id| id.starts_with("finder-panel-")), "{ids:?}");
}

#[tokio::test]
async fn the_toc_panel_is_a_closed_disclosure_like_the_finder() {
    let (_assets, state) = fixture_with_toc(true).await;
    let html = page(&state, &format!("{READING}?panel=toc")).await;
    assert!(html.contains(
        r#"<details class="toc-panel"><summary>Verzeichnis</summary><nav class="toc" data-datei-part="panel-toc">"#
    ));
}

/// The tabs of a page's drawer as (href, label, shown).
fn panel_tabs(html: &str) -> Vec<(String, String, bool)> {
    let Some(start) = html.find(r#"<nav class="panel-tabs">"#) else {
        return Vec::new();
    };
    let nav = &html[start..];
    let nav = &nav[..nav.find("</nav>").expect("nav end")];
    nav.split("<a ")
        .skip(1)
        .map(|a| {
            let href = a.split(r#"href=""#).nth(1).unwrap().split('"').next().unwrap();
            let label = a[a.find('>').unwrap() + 1..a.find("</a>").unwrap()].to_string();
            (href.to_string(), label, a.contains(r#"aria-current="true""#))
        })
        .collect()
}

#[tokio::test]
async fn a_view_with_a_finder_and_a_toc_offers_both_panels_toc_first_and_shown() {
    let (_assets, state) = fixture_with_toc(true).await;
    let html = page(&state, "/0002/Briefe/chunk/1").await;
    assert_eq!(
        panel_tabs(&html),
        [
            ("/0002/Briefe/chunk/1?panel=toc".into(), "Verzeichnis".into(), true),
            ("/0002/Briefe/chunk/1?panel=finder".into(), "Briefe finden".into(), false),
        ]
    );
    assert!(html.contains(
        r#"<a class="panel-handle" href="/0002/Briefe/chunk/1?panel=none" title="Close side panel" aria-label="Close side panel">"#
    ));
    assert!(html.contains(r#"<nav class="toc" data-datei-part="panel-toc">"#));
}

#[tokio::test]
async fn the_finder_is_one_choice_away_and_the_choice_is_carried() {
    let (_assets, state) = fixture_with_toc(true).await;
    let html = page(&state, "/0002/Briefe/chunk/1?panel=finder").await;
    assert!(html.contains(r#"<details class="finder-panel""#));
    assert_eq!(
        panel_tabs(&html),
        [
            ("/0002/Briefe/chunk/1?panel=toc".into(), "Verzeichnis".into(), false),
            ("/0002/Briefe/chunk/1?panel=finder".into(), "Briefe finden".into(), true),
        ]
    );
    assert!(html.contains(r#"href="/0002/Briefe/chunk/2?panel=finder""#));
    assert!(html.contains(r#"href="/0002/Briefe/chunk/0?panel=finder""#));
}

#[tokio::test]
async fn no_panel_shows_neither_and_a_rail_leads_back_to_the_toc() {
    let (_assets, state) = fixture_with_toc(true).await;
    let html = page(&state, "/0002/Briefe/chunk/1?panel=none").await;
    assert!(!html.contains(r#"<nav class="toc" data-datei-part="panel-toc">"#));
    assert!(panel_tabs(&html).is_empty());
    assert!(html.contains(
        r#"<a class="panel-rail" href="/0002/Briefe/chunk/1?panel=toc" title="Open side panel" aria-label="Open side panel">"#
    ));
    assert!(html.contains(r#"href="/0002/Briefe/chunk/2?panel=none""#));
}

#[tokio::test]
async fn a_view_without_a_finder_shows_its_toc_always_and_drops_the_panel() {
    let (_assets, state) = fixture_with_toc(true).await;
    for query in ["", "?panel=none", "?panel=finder", "?panel=toc"] {
        let html = page(&state, &format!("/0002/Plain{query}")).await;
        assert!(html.contains(r#"<nav class="toc" data-datei-part="panel-toc">"#), "{query}");
        assert!(!html.contains("panel-handle"), "{query}");
        assert!(!html.contains("panel=none"), "{query}");
    }
}

#[tokio::test]
async fn an_unknown_panel_value_is_ignored() {
    let (_assets, state) = fixture_with_toc(true).await;
    let html = page(&state, "/0002/Briefe/chunk/1?panel=sidebar").await;
    assert!(!html.contains("panel=sidebar"));
    assert_eq!(panel_tabs(&html).len(), 2);
}

#[tokio::test]
async fn the_unit_select_and_the_slot_forms_carry_the_panel() {
    let (_assets, state) = fixture_with_toc(true).await;
    let html = page(&state, "/0002/Briefe/chunk/1?panel=toc").await;
    let select = &html[html.find(r#"<form class="unit-select""#).expect("select")..];
    let select = &select[..select.find("</form>").unwrap()];
    assert!(select.contains(r#"<input type="hidden" name="panel" value="toc">"#));
}

#[tokio::test]
async fn a_filter_opens_only_with_its_narrowing_term() {
    let (_assets, state) = fixture(true).await;
    let html = page(&state, &format!("{READING}?find.q.ort=Ba")).await;
    assert!(html.contains(r#"<details class="filter" id="finder-panel-filter-ort" open>"#));
    assert!(html.contains(r#"<details class="filter" id="finder-panel-filter-person">"#));
}

#[tokio::test]
async fn a_followed_value_link_selects_the_value_opens_its_filter_and_focuses_it() {
    let (_assets, state) = fixture(true).await;
    let html = page(&state, &format!("{READING}?elem=persName&hi=true")).await;
    let target = support::follow::link_target(&html, "a#finder-panel-opt-ort-Basel");
    let followed = page(&state, &target).await;
    assert_eq!(status(&followed), "3");
    let filter = &followed[followed.find(r#"id="finder-panel-filter-ort""#).unwrap()..];
    assert!(filter.starts_with(r#"id="finder-panel-filter-ort" open>"#));
    assert!(followed.contains(
        r#"<a class="opt selected" id="finder-panel-opt-ort-Basel" href="/0002/Briefe/chunk/1?elem=persName&amp;hi=true&amp;focus=finder-panel-opt-ort-Basel" autofocus>"#
    ));
    assert!(form(&followed).contains(r#"<input type="hidden" name="find.f.ort" value="Basel">"#));
    assert!(form(&followed).contains(r#"<input type="hidden" name="elem" value="persName">"#));
}

#[tokio::test]
async fn submitting_the_form_with_apply_applies_the_order_and_focuses_apply() {
    let (_assets, state) = fixture(true).await;
    let html = page(&state, &format!("{READING}?find.f.ort=Basel&find.sort=person&find.dir=desc")).await;
    let query = support::follow::form_target(&html, "#finder-panel-form", Some("button#finder-panel-apply"));
    assert!(query.contains("focus=finder-panel-apply"), "{query}");
    let applied = page(&state, &query).await;
    assert_eq!(names(&applied), ["Fritz", "Clara", "Anna"]);
    assert!(form(&applied).contains(r#"<option value="person" selected>Person</option>"#));
    assert!(form(&applied).contains(r#"<option value="desc" selected>descending</option>"#));
    // Without a free-text filter, the order takes the focus.
    assert!(applied.contains(r#"<select id="finder-panel-sort" name="find.sort" autofocus"#));
}

#[tokio::test]
async fn a_date_range_reads_x_for_digits_and_dotted_dates() {
    let (_assets, state) = fixture(true).await;
    let typed = page(&state, &format!("{READING}?find.from.datum=185X&find.to.datum=185X")).await;
    let decade = page(&state, &format!("{READING}?find.from.datum=1850&find.to.datum=1859")).await;
    assert!(notices(&typed).is_empty());
    assert_eq!(names(&typed), names(&decade));
    let dotted = page(&state, &format!("{READING}?find.from.datum=1.1.1855&find.to.datum=31.12.1855")).await;
    assert!(notices(&dotted).is_empty());
    assert_eq!(names(&dotted), ["Clara", "Gerda"]);
}

#[tokio::test]
async fn a_date_range_shows_its_forms_its_span_and_a_help() {
    let (_assets, state) = fixture(true).await;
    let html = page(&state, READING).await;
    let filter = &html[html.find(r#"id="finder-panel-filter-datum""#).unwrap()..];
    assert!(filter.contains(r#"placeholder="1854 or 21.10.1854""#));
    assert!(filter.contains(r#"pattern=""#));
    assert!(filter.contains(r#"aria-label="Help on Datum">?</button>"#));
    assert!(filter.contains(r#"id="finder-panel-range-help-datum""#));
    assert!(filter.contains("in this edition. Press Enter to apply."));
}

/// The body of the range filter `id`, from its tag to its end.
fn range_body<'a>(html: &'a str, id: &str) -> &'a str {
    let html = panel(html);
    let from = html.find(&format!(r#"id="finder-panel-filter-{id}""#)).expect("filter");
    let from = from + html[from..].find(r#"<div class="filter-body">"#).unwrap();
    &html[from..from + html[from..].find("</details>").unwrap()]
}

/// The text of the chip of the range filter `id`, whose body holds the chip
/// alone.
fn range_chip(html: &str, id: &str) -> String {
    const OPEN: &str = r#"<div class="filter-body"><ul class="finder-chips" role="list"><li><span class="chip-text">"#;
    let body = range_body(html, id);
    assert!(body.starts_with(OPEN), "{body}");
    assert!(body.ends_with(">×</a></li></ul></div>"), "{body}");
    let text = &body[OPEN.len()..];
    text[..text.find("</span>").unwrap()].to_string()
}

#[tokio::test]
async fn an_applied_range_shows_as_a_chip_in_place_of_its_inputs() {
    let (_assets, state) = fixture(true).await;
    let both = page(&state, &format!("{READING}?find.from.datum=1850&find.to.datum=1860")).await;
    assert_eq!(range_chip(&both, "datum"), "Datum: 1850 – 1860");
    assert!(range_body(&both, "datum").contains(r#"aria-label="Remove Datum: 1850 – 1860">×</a>"#));
    let from = page(&state, &format!("{READING}?find.from.datum=185X")).await;
    assert_eq!(range_chip(&from, "datum"), "Datum: from 185X");
    let numbers = page(&state, &format!("{READING}?find.from.zahl=4&find.to.zahl=9")).await;
    assert_eq!(range_chip(&numbers, "zahl"), "Zahl: 4 – 9");
}

#[tokio::test]
async fn the_form_carries_an_applied_range_whose_inputs_a_chip_replaces() {
    let (_assets, state) = fixture(true).await;
    let html = page(&state, &format!("{READING}?find.from.datum=1850&find.to.datum=1860")).await;
    assert!(form(&html).contains(r#"<input type="hidden" name="find.from.datum" value="1850">"#));
    assert!(form(&html).contains(r#"<input type="hidden" name="find.to.datum" value="1860">"#));
}

#[tokio::test]
async fn a_followed_range_chip_removal_clears_both_bounds_and_focuses_the_from_input() {
    let (_assets, state) = fixture(true).await;
    let html = page(
        &state,
        &format!("{READING}?find.from.datum=1850&find.to.datum=1860&find.f.ort=Basel&find.page=2"),
    )
    .await;
    let target = support::follow::link_target(&html, "#finder-panel-filter-datum a.chip-remove");
    assert_eq!(target, "/0002/Briefe/chunk/1?find.f.ort=Basel&focus=finder-panel-from-datum");
    let cleared = page(&state, &target).await;
    assert!(cleared.contains(r#"<details class="finder-panel" id="finder-panel-root" open>"#));
    assert!(cleared.contains(r#"id="finder-panel-filter-datum" open>"#));
    let body = range_body(&cleared, "datum");
    assert!(
        body.starts_with(r#"<div class="filter-body"><fieldset class="range">"#),
        "{body}"
    );
    assert!(
        body.contains(
            r#"<input id="finder-panel-from-datum" name="find.from.datum" type="text" form="finder-panel-form""#
        ),
        "{body}"
    );
    assert!(
        body.contains(r#"aria-describedby="finder-panel-range-span-datum" autofocus>"#),
        "{body}"
    );
}

#[tokio::test]
async fn a_range_bound_opens_the_range_filter() {
    let (_assets, state) = fixture(true).await;
    let html = page(&state, &format!("{READING}?find.to.datum=1855")).await;
    assert!(html.contains(r#"id="finder-panel-filter-datum" open>"#));
}

#[tokio::test]
async fn a_followed_clear_link_focuses_the_summary_of_its_filter() {
    let (_assets, state) = fixture(true).await;
    let html = page(&state, &format!("{READING}?find.f.ort=Basel")).await;
    let target = support::follow::link_target(&html, "#finder-panel-filter-ort a.clear");
    let cleared = page(&state, &target).await;
    assert!(cleared.contains(r#"<summary id="finder-panel-filter-ort-summary" autofocus>"#));
}

#[tokio::test]
async fn a_followed_toggle_whose_value_is_paged_out_focuses_the_summary_of_its_filter() {
    let (_assets, state) = fixture(true).await;
    let html = page(&state, &format!("{READING}?find.f.person=Hans")).await;
    let target = support::follow::link_target(&html, "a#finder-panel-opt-person-Hans");
    let deselected = page(&state, &target).await;
    assert!(!options(&deselected, "person").contains(&"Hans".to_string()));
    let filter = &deselected[deselected.find(r#"id="finder-panel-filter-person""#).unwrap()..];
    assert!(filter.starts_with(r#"id="finder-panel-filter-person" open>"#));
    assert!(deselected.contains(r#"<summary id="finder-panel-filter-person-summary" autofocus>"#));
}

#[tokio::test]
async fn a_followed_toggle_of_a_non_ascii_value_focuses_its_option() {
    let (_assets, state) = fixture(true).await;
    let html = page(&state, READING).await;
    let target = support::follow::link_target(&html, r#"a[id="finder-panel-opt-ort-Z%C3%BCrich"]"#);
    let followed = page(&state, &target).await;
    assert_eq!(names(&followed), ["Dora", "Gerda"]);
    assert!(followed.contains(r#"<a class="opt selected" id="finder-panel-opt-ort-Z%C3%BCrich""#));
    assert!(followed.contains(r#" autofocus>"#));
}

/// The first shown value of each listed unit, for the chips `chips` and the
/// rest of the query `more`.
async fn found(state: &Arc<ServeState>, chips: &[&str], more: &str) -> Vec<String> {
    let mut uri = format!("{READING}?");
    for chip in chips {
        uri.push_str(&format!("find.text={}&", urlencoding::encode(chip)));
    }
    uri.push_str(more);
    names(&page(state, &uri).await)
}

#[tokio::test]
async fn a_chip_lists_the_units_whose_text_holds_it() {
    let (_assets, state) = fixture_chips(true).await;
    assert_eq!(found(&state, &["Basel"], "").await, ["Anna", "Clara", "Fritz"]);
    assert_eq!(found(&state, &["basel"], "").await, ["Anna", "Clara", "Fritz"]);
    let html = page(&state, &format!("{READING}?find.text=Basel")).await;
    assert_eq!(status(&html), "3");
}

#[tokio::test]
async fn the_free_text_input_has_a_help_button_opening_the_chip_help() {
    let (_assets, state) = fixture_chips(true).await;
    let html = page(&state, READING).await;
    let form = form(&html);
    assert!(form.contains(r#"popovertarget="finder-panel-text-help""#));
    assert!(form.contains(r#"aria-label="Help on Text""#));
    assert!(form.contains(r#"id="finder-panel-text-help""#));
    assert!(form.contains("<h2>Chips</h2>"));
}

#[tokio::test]
async fn two_chips_are_or() {
    let (_assets, state) = fixture_chips(true).await;
    assert_eq!(found(&state, &["Anna", "Zürich"], "").await, ["Anna", "Dora", "Gerda"]);
}

#[tokio::test]
async fn a_chip_and_a_value_are_and() {
    let (_assets, state) = fixture_chips(true).await;
    let html = page(&state, &format!("{READING}?find.text=Basel")).await;
    let href = option_href(&html, "person", "Clara");
    assert_eq!(names(&page(&state, &href).await), ["Clara"]);
}

#[tokio::test]
async fn a_chip_with_a_wildcard_at_the_start_finds_by_ending() {
    let (_assets, state) = fixture_chips(true).await;
    assert_eq!(found(&state, &["*ara"], "").await, ["Clara"]);
}

#[tokio::test]
async fn a_chip_that_finds_nothing_lists_no_unit() {
    let (_assets, state) = fixture_chips(true).await;
    let html = page(&state, &format!("{READING}?find.text=Nirgendwo")).await;
    assert_eq!(status(&html), "0");
    assert!(names(&html).is_empty());
}

#[tokio::test]
async fn without_a_search_a_chip_lists_no_unit_and_says_so() {
    let (_assets, state) = fixture_chips(false).await;
    let html = page(&state, &format!("{READING}?find.text=Basel")).await;
    assert_eq!(status(&html), "0");
    assert!(notices(&html).contains(&"The full-text search is not available for this edition.".to_string()));
    // No chip, no search needed.
    assert_eq!(names(&page(&state, READING).await).len(), 3);
}

#[tokio::test]
async fn the_unit_filter_list_keeps_the_chips_in_its_links() {
    let (_assets, state) = fixture_chips(true).await;
    let html = page(&state, "/0002/Briefe/units?find.text=Basel&q=").await;
    assert!(html.contains("find.text=Basel"), "{html}");
}

/// The chip list of the panel: from `ul.finder-chips` to its end.
fn chip_list(html: &str) -> &str {
    let panel = panel(html);
    let from = panel.find(r#"<ul class="finder-chips" role="list">"#).expect("chip list");
    let list = &panel[from..];
    &list[..list.find("</ul>").expect("chip list end")]
}

/// The texts of the chips, in order.
fn chip_texts(html: &str) -> Vec<String> {
    chip_list(html)
        .split(r#"<span class="chip-text">"#)
        .skip(1)
        .map(|c| c[..c.find('<').unwrap()].to_string())
        .collect()
}

/// The `href` of the remove link of the chip `n` (from 0).
fn remove_href(html: &str, n: usize) -> String {
    let link = chip_list(html)
        .split(r#"<a class="chip-remove""#)
        .nth(n + 1)
        .expect("remove link");
    let at = link.find(r#"href=""#).unwrap() + 6;
    link[at..at + link[at..].find('"').unwrap()].replace("&amp;", "&")
}

#[tokio::test]
async fn a_chip_added_by_plus_or_by_apply_is_listed_and_the_input_is_empty_and_focused() {
    let (_assets, state) = fixture_chips(true).await;
    for focus in ["finder-panel-add", "finder-panel-apply"] {
        let html = page(&state, &format!("{READING}?find.add=Basel&focus={focus}")).await;
        assert_eq!(chip_texts(&html), ["Basel"], "{focus}");
        assert!(
            html.contains(r#"<input id="finder-panel-add" name="find.add" type="search" autofocus>"#),
            "{focus}: {html}"
        );
        assert!(html.contains(r#"<details class="finder-panel" id="finder-panel-root" open>"#));
    }
}

#[tokio::test]
async fn the_form_names_the_filter_and_puts_the_order_first() {
    let (_assets, state) = fixture_chips(true).await;
    let html = page(&state, READING).await;
    assert!(html.contains(r#"<label for="finder-panel-add">Text</label>"#));
    let plus = html.find(r#"aria-label="Add Text""#).expect("plus button");
    assert!(html.contains(r#"value="finder-panel-add" aria-label="Add Text">+</button>"#));
    assert!(html.find(r#"id="finder-panel-sort""#).unwrap() < plus);
}

#[tokio::test]
async fn the_order_comes_first_and_the_chips_follow_plus_in_tab_order() {
    let (_assets, state) = fixture_chips(true).await;
    let html = page(&state, &format!("{READING}?find.text=Basel&find.text=Bern")).await;
    let at = |needle: &str| html.find(needle).unwrap_or_else(|| panic!("{needle}"));
    let input = at(r#"id="finder-panel-add" name="find.add""#);
    let plus = at(r#"aria-label="Add Text""#);
    let chip = at(r#"aria-label="Remove Basel""#);
    let sort = at(r#"id="finder-panel-sort""#);
    assert!(sort < input && input < plus && plus < chip, "{html}");
}

#[tokio::test]
async fn the_form_carries_the_chips() {
    let (_assets, state) = fixture_chips(true).await;
    let html = page(&state, &format!("{READING}?find.text=Basel&find.text=Bern")).await;
    let target = support::follow::form_target(&html, "form#finder-panel-form", Some("button#finder-panel-apply"));
    assert!(target.contains("find.text=Basel&find.text=Bern"), "{target}");
}

#[tokio::test]
async fn removing_a_chip_leaves_the_rest_and_names_the_next_chips_link_as_focus() {
    let (_assets, state) = fixture_chips(true).await;
    let html = page(&state, &format!("{READING}?find.text=Basel&find.text=Bern")).await;
    assert!(chip_list(&html).contains(r#"aria-label="Remove Basel""#));
    assert!(chip_list(&html).contains(r#"aria-label="Remove Bern""#));
    let first = remove_href(&html, 0);
    let last = remove_href(&html, 1);
    assert!(first.ends_with("find.text=Bern&focus=finder-panel-chip-remove-bern"), "{first}");
    assert!(last.ends_with("find.text=Basel&focus=finder-panel-add"), "{last}");
    let after = page(&state, &first).await;
    assert_eq!(chip_texts(&after), ["Bern"]);
    assert!(after.contains(r#"id="finder-panel-chip-remove-bern""#));
    assert!(after.contains(r#"id="finder-panel-chip-remove-bern" href"#));
    assert!(after.contains(" autofocus>"));
    let after = page(&state, &last).await;
    assert_eq!(chip_texts(&after), ["Basel"]);
    assert!(after.contains(r#"type="search" autofocus>"#));
}

#[tokio::test]
async fn a_chip_refused_shows_its_notice_in_the_status_region() {
    let (_assets, state) = fixture_chips(true).await;
    let html = page(&state, &format!("{READING}?find.text=Basel&find.add=basel")).await;
    assert_eq!(chip_texts(&html), ["Basel"]);
    assert!(html.contains(r#"<div class="notices" id="finder-panel-notices" role="status">"#));
    assert!(html.contains(r#"aria-describedby="finder-panel-notices""#));
}

#[tokio::test]
async fn without_a_search_the_chips_are_listed_and_the_panel_says_so() {
    let (_assets, state) = fixture_chips(false).await;
    let html = page(&state, &format!("{READING}?find.text=Basel")).await;
    assert_eq!(chip_texts(&html), ["Basel"]);
}

#[tokio::test]
async fn prev_next_and_unit_links_carry_the_chips_in_order() {
    let (_assets, state) = fixture_chips(true).await;
    let html = page(&state, &format!("{READING}?find.text=Basel&find.text=Bern")).await;
    let panel = panel(&html);
    assert!(panel.contains("find.text=Basel&amp;find.text=Bern"), "{panel}");
    let unit = support::follow::link_target(&html, "a.entity-label");
    assert!(unit.contains("find.text=Basel&find.text=Bern"), "{unit}");
}

/// The header of the results, from its tag to its end.
fn results_head(html: &str) -> &str {
    let html = panel(html);
    let from = html.find(r#"<header class="results-head">"#).expect("header");
    &html[from..from + html[from..].find("</header>").unwrap()]
}

#[tokio::test]
async fn the_filters_toggle_follows_the_heading_before_the_filters_region() {
    let (_assets, state) = fixture(true).await;
    let html = page(&state, READING).await;
    let panel = panel(&html);
    let heading = panel.find(r#"<h2 id="finder-panel-heading">"#).unwrap();
    let toggle = panel.find(TOGGLE).unwrap();
    let filters = panel.find(r#"<section class="finder-filters""#).unwrap();
    assert!(heading < toggle && toggle < filters);
}

#[tokio::test]
async fn the_results_header_holds_the_status_then_the_paging() {
    let (_assets, state) = fixture(true).await;
    let html = page(&state, READING).await;
    let head = results_head(&html);
    let status = head.find(r#"<div class="results-status" role="status"><p>8</p>"#);
    let paging = head.find("Page 1 of 3");
    assert!(status.is_some() && paging.is_some(), "{head}");
    assert!(status < paging);
    let list = panel(&html).find(r#"<ol class="units">"#).unwrap();
    assert!(panel(&html).find("Page 1 of 3").unwrap() < list);
}

#[tokio::test]
async fn a_request_finding_no_unit_says_so_under_a_count_of_zero() {
    let (_assets, state) = fixture(true).await;
    let html = page(&state, &format!("{READING}?find.from.zahl=999")).await;
    assert_eq!(status(&html), "0");
    assert!(html.contains(r#"<p class="no-results">Nothing found.</p>"#));
}

#[tokio::test]
async fn both_regions_are_labelled() {
    let (_assets, state) = fixture(true).await;
    let html = page(&state, READING).await;
    assert!(html.contains(r#"<section class="finder-filters" id="finder-panel-filter-region" aria-label="Filters">"#));
    assert!(html.contains(r#"<section class="finder-results" id="finder-panel-results" aria-label="Results">"#));
}

#[tokio::test]
async fn a_finder_without_form_and_filters_opens_with_the_results_region() {
    let (_assets, state) = fixture(true).await;
    let html = page(&state, "/0002/Einzel").await;
    assert!(html.contains(
        r#"<div class="finder-head"><h2 id="finder-panel-heading">Einzelbrief</h2></div><section class="finder-results""#
    ));
}

#[tokio::test]
async fn without_a_filters_region_the_notices_follow_the_results_header() {
    let (_assets, state) = fixture(true).await;
    let html = page(&state, "/0002/Einzel?find.dir=sideways").await;
    let html = panel(&html);
    let results = &html[html.find(r#"<section class="finder-results""#).unwrap()..];
    let header_end = results.find("</header>").unwrap();
    let notices = results.find(r#"<div class="notices" id="finder-panel-notices" role="status">"#);
    assert_eq!(notices, Some(header_end + "</header>".len()), "{results}");
}

const TOGGLE: &str = r#"id="finder-panel-filters-toggle""#;

/// The toggle link of a page's heading row, from its tag to its end.
fn toggle(html: &str) -> &str {
    let html = panel(html);
    let from = html.find(TOGGLE).expect("toggle");
    let from = html[..from].rfind("<a ").unwrap();
    &html[from..from + html[from..].find("</a>").unwrap() + 4]
}

#[tokio::test]
async fn the_heading_row_offers_to_hide_the_filters() {
    let (_assets, state) = fixture(true).await;
    let html = page(&state, READING).await;
    let link = toggle(&html);
    assert!(link.ends_with(">Hide filters</a>"), "{link}");
    assert!(link.contains("find.filters=hide"), "{link}");
    assert!(link.contains("focus=finder-panel-filters-toggle"), "{link}");
}

#[tokio::test]
async fn hidden_filters_offer_to_show_them_with_what_they_hold() {
    let (_assets, state) = fixture_chips(true).await;
    let html = page(
        &state,
        &format!("{READING}?find.filters=hide&find.text=Basel&find.f.ort=Basel&find.from.zahl=3"),
    )
    .await;
    let link = toggle(&html);
    assert!(
        link.ends_with(">Show filters (3<span class=\"sr-only\"> set</span>)</a>"),
        "{link}"
    );
    assert!(!link.contains("find.filters=hide"), "{link}");
    assert!(link.contains("find.f.ort=Basel"), "{link}");
    let bare = page(&state, &format!("{READING}?find.filters=hide")).await;
    assert!(toggle(&bare).ends_with(">Show filters</a>"));
}

#[tokio::test]
async fn following_the_toggle_focuses_it_and_opens_the_panel() {
    let (_assets, state) = fixture(true).await;
    let html = page(&state, READING).await;
    let target = support::follow::link_target(&html, "a#finder-panel-filters-toggle");
    let followed = page(&state, &target).await;
    let link = toggle(&followed);
    assert!(link.contains("autofocus"), "{link}");
    assert!(link.ends_with(">Show filters</a>"), "{link}");
    assert!(followed.contains(r#"<details class="finder-panel" id="finder-panel-root" open>"#));
}

#[tokio::test]
async fn hidden_filters_are_carried_by_every_link_and_form() {
    let (_assets, state) = fixture(true).await;
    let html = page(&state, &format!("{READING}?find.filters=hide")).await;
    assert!(units(&html).contains(r#"href="/0002/Briefe/chunk/0?find.filters=hide""#));
    assert!(panel(&html)
        .contains(r#"href="/0002/Briefe/chunk/1?find.page=2&amp;find.filters=hide&amp;focus=finder-panel-page-next""#));
    assert!(html.contains(r#"href="/0002/Briefe/chunk/2?find.filters=hide""#));
    let select = &html[html.find(r#"<form class="unit-select""#).expect("select")..];
    let select = &select[..select.find("</form>").unwrap()];
    assert!(select.contains(r#"<input type="hidden" name="find.filters" value="hide">"#));
    assert!(html.contains(r#"<a class="panel-handle" href="/0002/Briefe/chunk/1?panel=none&amp;find.filters=hide""#));
    let none = page(&state, "/0002/Briefe/chunk/1?panel=none&find.filters=hide").await;
    assert!(none.contains(r#"<a class="panel-rail" href="/0002/Briefe/chunk/1?panel=finder&amp;find.filters=hide""#));
    let (_assets, state) = fixture_with_toc(true).await;
    let toc = page(&state, "/0002/Briefe/chunk/1?panel=toc&find.filters=hide").await;
    assert!(panel_tabs(&toc).iter().any(|(href, label, _)| {
        label == "Briefe finden" && href == "/0002/Briefe/chunk/1?panel=finder&amp;find.filters=hide"
    }));
}

#[tokio::test]
async fn with_the_filters_hidden_the_notice_follows_the_results_header() {
    let (_assets, state) = fixture(true).await;
    let html = page(&state, &format!("{READING}?find.filters=hide&find.f.nope=x")).await;
    let results = &panel(&html)[panel(&html).find(r#"id="finder-panel-results""#).unwrap()..];
    let after = &results[results.find("</header>").unwrap() + "</header>".len()..];
    assert!(
        after.starts_with(
            r#"<div class="notices" id="finder-panel-notices" role="status"><p class="notice">There is no filter"#
        ),
        "{after}"
    );
}
