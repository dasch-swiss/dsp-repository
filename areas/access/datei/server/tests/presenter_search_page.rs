//! The reader search page, `/{project}/search`: the Search link, the form
//! and how it round-trips, the filters, the notices, the search's states
//! and its results.

#![allow(clippy::disallowed_methods)]

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode};
use datei_server::serve::ServeState;
use datei_store_build::ir::readonly::{JournalMode, ReadDb, ReadModel};
use datei_store_build::ir::search_dimensions::Dimension;
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{db as ir_db, search_index, IrDb};
use datei_store_build::odd::conflict::ConflictMap;
use datei_web::presenter::search_url::SearchRequest;
use tempfile::TempDir;
use tower::ServiceExt;

use crate::support;

/// Witness and Book filter; Hand only groups.
const DIMENSIONS: &str = r#"[
    {"id":"hand","name":"Hand","element":"hi","label":{"attribute":"n"},"filter":false},
    {"id":"wit","name":"Witness","element":"div","attr":{"name":"type","equals":"wit"},
     "label":{"attribute":"n"},"filter":true},
    {"id":"book","name":"Book","element":"div","attr":{"name":"type","equals":"book"},
     "label":{"attribute":"n"},"filter":true}]"#;

/// Verses, grouped by witness.
const VERSES: &str = r#"[{"id":"verses","name":"Verses","element":"ab",
    "attr":{"name":"type","equals":"verse"},"label":{"attribute":"n"},"grouping":"wit"}]"#;

/// Lines, not grouped.
const LINES: &str = r#"[{"id":"lines","name":"Lines","element":"l","label":{"attribute":"n"}}]"#;

/// A view: its label, its body, its result sets (empty for none) and the
/// element its file is split at (empty for one chunk).
type ViewDef<'a> = (&'a str, String, &'a str, &'a str);

/// A view's further `view_config` row: its label, the key and the value.
type ConfigRow<'a> = (&'a str, &'a str, &'a str);

/// A live IR DB at `dir` holding `views` with the further rows `rows`, and
/// the dimensions, indexed when `index`.
fn live(dir: &Path, views: &[ViewDef], rows: &[ConfigRow], index: bool) {
    let mut db = IrDb::open(&dir.join(".tei-ir.sqlite")).expect("open");
    for (n, (label, body, sets, split)) in views.iter().enumerate() {
        let view = db.ensure_view(label).expect("view");
        let file = format!("{n}.xml");
        let sf = db
            .register_source_file(
                &datei_store_build::files::LogicalPath::new(&file).unwrap(),
                &file,
                ViewFileKind::Tei,
            )
            .expect("register");
        let tei =
            format!(r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body>{body}</body></text></TEI>"#);
        db.load_source_file(sf, &tei, &ConflictMap::default()).expect("load");
        db.bind_view_file(view, sf, ViewFileKind::Tei, 0).expect("bind");
        let mut config = Vec::new();
        if !sets.is_empty() {
            config.push(("search.result_sets".to_string(), sets.to_string()));
        }
        if !split.is_empty() {
            config.push((format!("split_config.{}.mode", sf.0), "per_element".into()));
            config.push((format!("split_config.{}.split_element", sf.0), split.to_string()));
            config.push(("granularity.preamble_as_separate_chunk".into(), "true".into()));
        }
        for (_, key, value) in rows.iter().filter(|(view, _, _)| view == label) {
            config.push((key.to_string(), value.to_string()));
        }
        for (key, value) in config {
            db.with_lifecycle_tx(|tx| {
                Ok(tx.conn().execute(
                    "INSERT INTO view_config (view_id, key, value) VALUES (?1, ?2, ?3)",
                    rusqlite::params![view.0, key, value],
                )?)
            })
            .expect("config");
        }
        db.rebuild_route_map(view).expect("route map");
        db.materialise_layer_b_identity(view).expect("layer b");
        db.with_lifecycle_tx(|tx| support::seed_default_with_main_text_slot(tx.conn(), view))
            .expect("page setup");
    }
    let dimensions: Vec<Dimension> = serde_json::from_str(DIMENSIONS).expect("dimensions");
    db.with_lifecycle_tx(|tx| IrDb::set_search_dimensions_in_conn(tx.conn(), &dimensions))
        .expect("set dimensions");
    if index {
        search_index::build(&mut db, |_| {}).expect("build");
    }
    db.close().expect("close");
}

/// `views` published as the edition `bibles`.
fn publish(views: &[ViewDef], index: bool) -> TempDir {
    publish_with(views, &[], index)
}

/// [`publish`] with the further rows `rows`.
fn publish_with(views: &[ViewDef], rows: &[ConfigRow], index: bool) -> TempDir {
    let work = TempDir::new().expect("tempdir");
    live(work.path(), views, rows, index);
    support::publish_all(work.path(), &support::shortcode("0001"))
}

/// The edition `bibles`, searchable when `index`: a Bibles-shaped reading
/// text — 1553 with Genesis and Exodus, 1726 with Genesis only — its
/// verses grouped by witness, and a view of notes listing its units.
fn assets(index: bool) -> TempDir {
    let book =
        |n: &str, word: &str| format!(r#"<div type="book" n="{n}"><ab type="verse" n="{n} 1">{word}</ab></div>"#);
    let reading = format!(
        r#"<div type="wit" n="1553">{}{}</div><div type="wit" n="1726">{}</div>"#,
        book("GEN", "ojo"),
        book("EXO", "ojo luz"),
        book("GEN", "ojo"),
    );
    publish(
        &[
            ("Reading text", reading, VERSES, ""),
            ("Notes", "<p>ojo nota</p>".to_string(), "", ""),
        ],
        index,
    )
}

/// An edition with many results: 25 witnesses of one verse each, grouped,
/// and 120 lines in a plain listing.
fn many() -> TempDir {
    let witnesses: String = (1..=25)
        .map(|w| format!(r#"<div type="wit" n="W{w:02}"><ab type="verse" n="V{w}">ojo</ab></div>"#))
        .collect();
    let lines: String = (1..=120).map(|l| format!(r#"<l n="L{l:03}">ojo</l>"#)).collect();
    publish(
        &[
            ("Witnesses", witnesses, VERSES, ""),
            ("Poem", format!("<lg>{lines}</lg>"), LINES, ""),
        ],
        true,
    )
}

pub(crate) async fn state(assets: &TempDir) -> Arc<ServeState> {
    let config = HashMap::from([(support::shortcode("0001"), "Sephardic Bibles".into())]);
    Arc::new(
        crate::support::state(assets.path(), config, Default::default())
            .await
            .expect("state"),
    )
}

async fn get_on(state: &Arc<ServeState>, uri: &str) -> (StatusCode, HeaderMap, String) {
    let resp = crate::support::mount(state.clone())
        .oneshot(Request::get(uri).body(Body::empty()).unwrap())
        .await
        .expect("oneshot");
    let status = resp.status();
    let headers = resp.headers().clone();
    let body = axum::body::to_bytes(resp.into_body(), 4 * 1024 * 1024).await.unwrap();
    (status, headers, String::from_utf8_lossy(&body).to_string())
}

/// The page at `uri`, which answers 200.
pub(crate) async fn page(state: &Arc<ServeState>, uri: &str) -> String {
    let (status, _, body) = get_on(state, uri).await;
    assert_eq!(status, StatusCode::OK, "{uri}: {body}");
    body
}

/// The slug of the first view of the edition.
pub(crate) async fn first_view(assets: &TempDir) -> String {
    let db = ReadModel::open(&assets.path().join("0001.sqlite"), JournalMode::Rollback)
        .await
        .expect("open");
    db.with_read_conn(|c| {
        Ok(ir_db::list_views_with_slug_and_label_in_conn(c)?
            .into_iter()
            .map(|(_, slug, _)| slug)
            .next()
            .expect("a view"))
    })
    .await
    .expect("slug")
}

/// The part of `html` from `start` to the first `end` after it, inclusive.
fn between<'a>(html: &'a str, start: &str, end: &str) -> &'a str {
    let from = html.find(start).unwrap_or_else(|| panic!("{start} in {html}"));
    let len = html[from..].find(end).unwrap_or_else(|| panic!("{end} after {start}"));
    &html[from..from + len + end.len()]
}

/// An attribute value as the HTML writes it, unescaped.
fn unescape(value: &str) -> String {
    value
        .replace("&quot;", "\"")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

/// The attributes of the tag starting at `tag` (`<input …>`), unescaped;
/// a boolean attribute has an empty value.
fn attributes(tag: &str) -> Vec<(String, String)> {
    let inner = tag.trim_start_matches(|c| c != ' ').trim_end_matches('>');
    let mut out = Vec::new();
    let mut rest = inner.trim();
    while !rest.is_empty() {
        let name_end = rest.find(['=', ' ']).unwrap_or(rest.len());
        let name = rest[..name_end].to_string();
        rest = &rest[name_end..];
        if let Some(quoted) = rest.strip_prefix("=\"") {
            let close = quoted.find('"').expect("closing quote");
            out.push((name, unescape(&quoted[..close])));
            rest = quoted[close + 1..].trim_start();
        } else {
            out.push((name, String::new()));
            rest = rest.trim_start();
        }
    }
    out
}

/// The query the page's search form submits, as a browser builds it:
/// every enabled field in document order, a radio or checkbox only when
/// checked. `uncheck` names a checkbox the reader clears first.
fn submit(html: &str, uncheck: Option<&str>) -> String {
    let form = between(html, "<form", "</form>");
    let mut pairs = Vec::new();
    for piece in form.split("<input").skip(1) {
        let tag = &piece[..piece.find('>').expect("tag end") + 1];
        let attrs = attributes(tag);
        let attr = |name: &str| attrs.iter().find(|(n, _)| n == name).map(|(_, v)| v.clone());
        let Some(name) = attr("name") else { continue };
        if attr("disabled").is_some() {
            continue;
        }
        let value = attr("value").unwrap_or_default();
        match attr("type").as_deref() {
            Some("radio") if attr("checked").is_none() => continue,
            Some("checkbox") if attr("checked").is_none() || uncheck == Some(name.as_str()) => continue,
            _ => {}
        }
        pairs.push(format!("{}={}", urlencoding::encode(&name), urlencoding::encode(&value)));
    }
    pairs.join("&")
}

/// The first href in `html` after `marker`, unescaped.
fn href_after(html: &str, marker: &str) -> String {
    let at = html.find(marker).unwrap_or_else(|| panic!("{marker}"));
    let rest = &html[at..];
    let start = rest.find("href=\"").expect("href") + "href=\"".len();
    let end = rest[start..].find('"').expect("href end");
    unescape(&rest[start..start + end])
}

#[tokio::test]
async fn every_page_of_an_edition_with_search_links_to_it() {
    let assets = assets(true);
    let state = state(&assets).await;
    let view = first_view(&assets).await;
    let nav = r#"<a data-datei-part="header-nav-link" href="/0001/search">Search</a></nav>"#;
    for uri in [
        "/0001".to_string(),
        format!("/0001/{view}"),
        format!("/0001/{view}/chunk/0"),
    ] {
        assert!(page(&state, &uri).await.contains(nav), "{uri}");
    }
    let search = page(&state, "/0001/search").await;
    assert!(search
        .contains(r#"<a data-datei-part="header-nav-link" href="/0001/search" aria-current="page">Search</a></nav>"#));
}

#[tokio::test]
async fn an_edition_without_search_has_only_its_title_in_the_header() {
    let assets = assets(false);
    let state = state(&assets).await;
    let body = page(&state, "/0001").await;
    assert!(body.contains(
        r#"<header class="site-header" data-datei-part="header"><a class="site-title" data-datei-part="header-title" href="/0001">Sephardic Bibles</a></header>"#
    ));
    let (status, _, _) = get_on(&state, "/0001/search").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn an_unpublished_edition_has_no_search() {
    let assets = assets(true);
    let state = state(&assets).await;
    let (status, _, _) = get_on(&state, "/other/search").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn without_a_query_the_page_shows_the_form_and_the_filters() {
    let state = state(&assets(true)).await;
    let body = page(&state, "/0001/search").await;
    assert!(body.contains(r#"<h1 class="site-heading" data-datei-part="header-heading">Search</h1>"#));
    assert!(body.contains(r#"<form class="search-form" role="search""#));
    assert!(body.contains(r#"<label class="sr-only" for="q">Search words</label>"#));
    assert!(body.contains(r#"<section class="filters" id="filters""#));
    assert!(body.contains(r#"id="filter-wit""#));

    let body = page(&state, "/0001/search?f.wit=1553").await;
    assert!(body.contains(r#"<a class="opt selected""#));
}

#[tokio::test]
async fn a_query_that_cannot_run_shows_its_notice() {
    let state = state(&assets(true)).await;
    let body = page(&state, "/0001/search?q=a*").await;
    assert!(body.contains(
        r#"<p class="notice">Please narrow your search: a word ending in * needs at least 2 characters before the *.</p>"#
    ));
}

#[tokio::test]
async fn nothing_found_states_the_query_and_its_settings() {
    let state = state(&assets(true)).await;
    let body = page(&state, "/0001/search?q=zzz").await;
    assert!(body.contains(r#"<p class="message-text">Nothing found for “zzz”.</p>"#));
    assert!(body.contains(r#"<p class="message-settings">Diplomatic form · case-insensitive</p>"#));

    let body = page(&state, "/0001/search?q=zzz&form=norm").await;
    assert!(body.contains(r#"<p class="message-settings">Normalized form · case-insensitive · typo tolerance off</p>"#));

    let body = page(&state, "/0001/search?q=zzz&f.wit=1553&f.book=EXO").await;
    assert!(body
        .contains(r#"<p class="message-settings">Diplomatic form · case-insensitive · Witness: 1553 · Book: EXO</p>"#));
}

#[tokio::test]
async fn a_search_without_a_free_slot_is_busy() {
    let state = state(&assets(true)).await;
    let permits = state.search("0001").expect("search").service.permits().clone();
    let _held = permits
        .acquire_many_owned(u32::try_from(datei_server::search_service::MAX_CONCURRENT_SEARCHES).unwrap())
        .await
        .expect("permits");
    let (status, headers, body) = get_on(&state, "/0001/search?q=ojo").await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(headers["retry-after"], "2");
    assert_eq!(headers["cache-control"], "no-store");
    assert!(body.contains(r#"<p class="message-text">Search is busy, please try again in a moment.</p>"#));
    assert!(body.contains(r#"value="ojo""#));
}

#[tokio::test]
async fn the_filters_of_a_filtered_request() {
    let state = state(&assets(true)).await;
    // EXO is only in 1553: with 1726 selected, both selections are
    // selected and unavailable.
    let body = page(&state, "/0001/search?q=ojo&f.wit=1726&f.book=EXO").await;
    let filters = between(&body, r#"<section class="filters""#, "</section>");
    insta::with_settings!({ prepend_module_to_snapshot => false }, {
        insta::assert_snapshot!(filters.replace("><", ">\n<"));
    });
}

#[tokio::test]
async fn submitting_the_search_form_applies_the_options_without_a_focus() {
    let state = state(&assets(true)).await;
    let body = page(&state, "/0001/search?q=ojo&form=norm&case=1").await;
    let target = support::follow::form_target(&body, "form.search-form", None);
    assert_eq!(target, "/0001/search?q=ojo&form=norm&case=1&fuzzy=0");
}

#[tokio::test]
async fn the_option_the_focus_names_is_autofocused() {
    let state = state(&assets(true)).await;
    let body = page(&state, "/0001/search?q=ojo&focus=search-switch-form-dipl").await;
    let doc = scraper::Html::parse_document(&body);
    let select = |css: &str| {
        let selector = scraper::Selector::parse(css).expect("selector");
        doc.select(&selector).count()
    };
    assert_eq!(select("input#search-switch-form-dipl[autofocus]"), 1);
    assert_eq!(select(".search-options [autofocus]"), 1);
}

#[tokio::test]
async fn each_option_switches_through_datastar_and_the_form_carries_a_disabled_focus() {
    let state = state(&assets(true)).await;
    let body = page(&state, "/0001/search?q=ojo&form=norm").await;
    let doc = scraper::Html::parse_document(&body);
    let selector = scraper::Selector::parse(".search-options input[name]:not([type=hidden])").expect("selector");
    let options: Vec<_> = doc.select(&selector).collect();
    assert_eq!(options.len(), 5);
    for option in options {
        let action = option.value().attr("data-on:change").expect("an action");
        assert!(action.contains("requestSubmit()"), "{action}");
        // The `focus` input is disabled again once the submission has
        // read it, so a page restored by Back sends none on a plain Search.
        assert!(action.ends_with("[name=focus]').disabled = true)"), "{action}");
        assert!(action.contains("[name=focus]"), "{action}");
    }
    assert!(body.contains(r#"<input type="hidden" name="focus" disabled autocomplete="off">"#));
}

#[tokio::test]
async fn a_followed_filter_option_link_applies_the_filter_and_focuses_the_option() {
    let state = state(&assets(true)).await;
    let body = page(&state, "/0001/search?q=ojo&f.wit=1553").await;
    let target = support::follow::link_target(&body, "a#search-opt-book-EXO");
    let next = page(&state, &target).await;

    let doc = scraper::Html::parse_document(&next);
    let select = |css: &str| {
        let selector = scraper::Selector::parse(css).expect("selector");
        doc.select(&selector).count()
    };
    assert_eq!(select("a#search-opt-book-EXO.selected[autofocus]"), 1);
    assert_eq!(select("a#search-opt-wit-1553.selected"), 1);
    assert_eq!(select("#filter-book-summary[aria-expanded=true]"), 1);
    assert_eq!(select("div#filter-book-body"), 1);
    assert!(next.contains(r#"value="ojo""#), "{next}");
}

#[tokio::test]
async fn a_followed_clear_link_focuses_the_summary_of_its_filter() {
    let state = state(&assets(true)).await;
    let body = page(&state, "/0001/search?q=ojo&f.wit=1553").await;
    let target = support::follow::link_target(&body, "div#filter-wit a.clear");
    let next = page(&state, &target).await;

    let doc = scraper::Html::parse_document(&next);
    let selector =
        scraper::Selector::parse("div#filter-wit > h3 > a#filter-wit-summary[aria-expanded=true][autofocus]")
            .expect("selector");
    assert_eq!(doc.select(&selector).count(), 1);
}

#[tokio::test]
async fn a_request_whose_focus_names_no_element_renders_its_state() {
    let state = state(&assets(true)).await;
    let body = page(&state, "/0001/search?q=ojo&f.wit=1553&focus=search-opt-none").await;
    assert!(body.contains(r#"value="ojo""#), "{body}");
    assert!(body.contains(r#"class="opt selected" id="search-opt-wit-1553""#), "{body}");
}

#[tokio::test]
async fn typo_tolerance_round_trips_through_the_form() {
    let state = state(&assets(true)).await;
    let read = |query: &str| SearchRequest::parse(query).0;

    // Off by default.
    let body = page(&state, "/0001/search?q=ojo&form=norm").await;
    assert!(!read(&submit(&body, None)).fuzzy);

    let body = page(&state, "/0001/search?q=ojo&form=norm&fuzzy=1").await;
    assert!(read(&submit(&body, None)).fuzzy);
    assert!(!read(&submit(&body, Some("fuzzy"))).fuzzy);

    // Diplomatic form, the default, hides the switch (chrome.css); its
    // value is kept either way.
    let body = page(&state, "/0001/search?q=ojo&fuzzy=1").await;
    assert!(body.contains(r#"<div class="option fuzzy-option">"#));
    assert!(read(&submit(&body, None)).fuzzy);
    let body = page(&state, "/0001/search?q=ojo&form=norm&case=1&fuzzy=1").await;
    assert!(read(&submit(&body, None)).fuzzy);
}

#[tokio::test]
async fn a_new_search_from_a_listing_on_its_own_starts_at_the_overview() {
    let state = state(&assets(true)).await;
    let body = page(&state, "/0001/search?q=ojo&set=units&page=2&f.wit=1553").await;
    let submitted = SearchRequest::parse(&submit(&body, None)).0;
    assert_eq!(submitted.target, None);
    assert_eq!(submitted.q, "ojo");
    assert_eq!(
        submitted.filters.get("wit").map(|v| v.iter().cloned().collect::<Vec<_>>()),
        Some(vec!["1553".to_string()])
    );
}

#[tokio::test]
async fn reader_text_is_escaped() {
    let state = state(&assets(true)).await;
    let body = page(&state, "/0001/search?q=%3Cscript%3Ex%3C%2Fscript%3E&f.wit=%3Cb%3Ey%3C%2Fb%3E").await;
    assert!(body.contains(r#"value="&lt;script&gt;x&lt;/script&gt;""#));
    assert!(body.contains("Witness has no value “&lt;b&gt;y&lt;/b&gt;”; it was ignored."));
}

#[tokio::test]
async fn special_characters_round_trip_through_the_form_and_the_links() {
    let state = state(&assets(true)).await;
    let q = r#"\"*&#% ojo Ωλ"#;
    let body = page(&state, &format!("/0001/search?q={}", urlencoding::encode(q))).await;
    assert_eq!(SearchRequest::parse(&submit(&body, None)).0.q, q);
    let link = href_after(&body, r#"id="filter-book""#);
    let query = link.split_once('?').map(|(_, query)| query).expect("a query");
    assert_eq!(SearchRequest::parse(query).0.q, q);
}

#[tokio::test]
async fn separators_are_named_in_their_notice() {
    let state = state(&assets(true)).await;
    let body = page(&state, "/0001/search?q=ojo%3Bluz").await;
    assert!(body.contains(r#"<p class="notice">These characters are not searched: ;.</p>"#));
}

#[tokio::test]
async fn address_problems_are_one_notice() {
    let state = state(&assets(true)).await;
    let body = page(&state, "/0001/search?q=ojo&v=9&form=x&page=2").await;
    assert_eq!(
        body.matches("Part of the address could not be read and was ignored.").count(),
        1
    );
    let body = page(&state, "/0001/search?q=ojo&view=nope&set=nada").await;
    assert!(body.contains("The view “nope” is not searched; it was ignored."));
}

/// `html` with the build and the hit of every landing link replaced, so a
/// snapshot does not depend on the index's fingerprint or row ids.
fn redacted(html: &str) -> String {
    let build = regex::Regex::new(r"build=[0-9a-f]+").unwrap();
    let hit = regex::Regex::new(r"hit=[0-9.-]+").unwrap();
    let mark = regex::Regex::new(r"#hit-[0-9-]+").unwrap();
    let html = build.replace_all(html, "build=[build]");
    let html = hit.replace_all(&html, "hit=[hit]");
    mark.replace_all(&html, "#hit-[mark]").replace("><", ">\n<")
}

/// The results column of `html`.
fn results_of(html: &str) -> String {
    between(html, r#"<div class="search-results">"#, "</main>").to_owned()
}

#[tokio::test]
async fn a_grouped_and_a_plain_listing() {
    let state = state(&assets(true)).await;
    let first = page(&state, "/0001/search?q=ojo").await;
    let again = page(&state, "/0001/search?q=ojo").await;
    assert_eq!(first, again);
    insta::with_settings!({ prepend_module_to_snapshot => false }, {
        insta::assert_snapshot!(redacted(&results_of(&first)));
    });
}

#[tokio::test]
async fn a_filtered_result_lists_only_what_the_filter_keeps() {
    let state = state(&assets(true)).await;
    let body = page(&state, "/0001/search?q=ojo&f.book=EXO").await;
    insta::with_settings!({ prepend_module_to_snapshot => false }, {
        insta::assert_snapshot!(redacted(&results_of(&body)));
    });
}

#[tokio::test]
async fn snippets_mark_exactly_the_hit() {
    let state = state(&assets(true)).await;
    let body = page(&state, "/0001/search?q=luz").await;
    assert!(body.contains(r#"<span class="snippet-text" dir="auto">ojo <mark>luz</mark></span>"#));
    // `nata` finds `nota` by typo tolerance.
    let body = page(&state, "/0001/search?q=nata&form=norm&fuzzy=1").await;
    assert!(body.contains(r#"<mark class="approx">nota</mark>"#));
    assert!(body.contains(r#"<span class="chip">approximate</span>"#));
}

#[tokio::test]
async fn a_listing_shown_on_its_own_pages_its_entries_and_leads_back() {
    let state = state(&many()).await;
    let overview = page(&state, "/0001/search?q=ojo").await;
    let show_all = href_after(&overview, r#"class="show-all""#);
    assert!(overview.contains(">Show all 120</a>"));
    let body = page(&state, &show_all).await;
    let own = between(&body, r#"<section class="on-its-own">"#, "</section>");
    assert!(own.contains(r#"<a class="back" href="/0001/search?v=1&amp;q=ojo">← All results</a>"#));
    assert!(own.contains(r#"<h2>Lines</h2><span class="count">120 entries</span>"#));
    assert!(own.contains(r#"<span aria-current="page">Page 1 of 3</span>"#));
    let next = href_after(own, ">Page 1 of 3<");
    let body = page(&state, &next).await;
    assert!(body.contains(r#"<span aria-current="page">Page 2 of 3</span>"#));
    assert!(body.contains(">←</a>"));
}

#[tokio::test]
async fn a_page_past_the_last_shows_the_last() {
    let state = state(&many()).await;
    let overview = page(&state, "/0001/search?q=ojo").await;
    let show_all = href_after(&overview, r#"class="show-all""#);
    let body = page(&state, &format!("{show_all}&page=99")).await;
    assert!(body.contains(r#"<p class="notice">Page 99 does not exist; showing page 3.</p>"#));
    assert!(body.contains(r#"<span aria-current="page">Page 3 of 3</span>"#));
}

#[tokio::test]
async fn groups_page_by_ten() {
    let state = state(&many()).await;
    let overview = page(&state, "/0001/search?q=ojo").await;
    assert!(overview.contains(r#"<span aria-current="page">Groups 1–10 of 25</span>"#));
    let next = href_after(&overview, ">Groups 1–10 of 25<");
    let body = page(&state, &next).await;
    assert!(body.contains(r#"<span aria-current="page">Groups 11–20 of 25</span>"#));
    assert!(body.contains("<h3>W11</h3>"));
    assert!(body.contains(r#"<a class="back" href="/0001/search?v=1&amp;q=ojo">← All results</a>"#));
}

#[tokio::test]
async fn a_page_of_groups_past_the_only_one_says_so() {
    let assets = assets(true);
    let state = state(&assets).await;
    let view = first_view(&assets).await;
    let body = page(&state, &format!("/0001/search?q=ojo&in={view}&set=verses&gpage=2")).await;
    assert!(body.contains(r#"<p class="notice">Page 2 does not exist; showing page 1.</p>"#));
    assert!(body.contains("<h3>1726</h3>"));
}

#[tokio::test]
async fn the_search_form_opens_its_help_in_a_popover() {
    let state = state(&assets(true)).await;
    let body = page(&state, "/0001/search").await;
    assert!(body.contains(
        r#"<button class="search-help-button" type="button" popovertarget="search-help" aria-label="Search help">?</button>"#
    ));
    assert!(body.contains(
        r#"<div id="search-help" class="datei-popover search-help" popover role="dialog" aria-labelledby="search-help-label">"#
    ));
    let options = between(&body, "<h2>Options</h2>", "</section>");
    assert!(options.contains("Normalization widens the search"));
    assert!(options.contains(
        "This covers, for example, words hyphenated across a line or modernised spellings, as \
         far as the edition records them."
    ));
    let writing = between(&body, "<h2>Writing a search</h2>", "</section>");
    assert!(writing.contains(
        "<p>Where an edition records corrections or alternatives (such as deleted and added \
         text), each version is searched: a word is found in any version, and a phrase within \
         one version.</p>"
    ));
    let not_searchable = between(&body, "<h2>Not searchable</h2>", "</ul>");
    for item in [
        "Attribute values other than normalised forms, including printed ones such as verse numbers",
        "Text added by styles (CSS), such as brackets or icons, e.g. “[sic]”",
        "The header of a file and back matter; by default also inline notes, running heads and catchwords",
    ] {
        assert!(not_searchable.contains(&format!("<li>{item}</li>")), "{item}");
    }
}

/// The landing link of the first entry of the results page `html`: the
/// URL without its fragment, and the fragment.
fn first_landing(html: &str) -> (String, String) {
    let link = href_after(html, r#"class="entry""#);
    let (url, fragment) = link.split_once('#').expect("a fragment");
    (url.to_string(), fragment.to_string())
}

/// The ids of the marks drawn on `html`, in order.
fn mark_ids(html: &str) -> Vec<String> {
    html.split(r#"<mark class="datei-search-hit"#)
        .skip(1)
        .filter_map(|m| {
            let tag = &m[..m.find('>').expect("tag end")];
            let at = tag.find(r#"id=""#)? + r#"id=""#.len();
            Some(tag[at..at + tag[at..].find('"').expect("id end")].to_string())
        })
        .collect()
}

#[tokio::test]
async fn a_landing_marks_what_the_result_counted_and_leads_back() {
    let state = state(&assets(true)).await;
    let results = page(&state, "/0001/search?q=ojo&f.book=EXO").await;
    let (url, fragment) = first_landing(&results);
    let body = page(&state, &url).await;
    // Only Exodus is counted: one mark, the requested one.
    assert_eq!(body.matches(r#"<mark class="datei-search-hit""#).count(), 1);
    assert!(body.contains(&format!(
        r#"<mark class="datei-search-hit" id="{fragment}" tabindex="-1" autofocus>ojo</mark>"#
    )));
    let focused = page(&state, &format!("{url}&focus=datei-reading-text")).await;
    for body in [&body, &focused] {
        assert_eq!(body.matches("autofocus").count(), 1, "the hit alone takes the focus");
    }
    let bar = between(&body, r#"<div class="landing-bar">"#, "</nav>");
    let back = href_after(bar, r#"class="back""#);
    assert_eq!(back, "/0001/search?v=1&q=ojo&f.book=EXO");
    // Previous and next lead to the plain neighbouring units.
    assert!(!bar.contains("build="));
}

#[tokio::test]
async fn a_landing_whose_search_no_longer_applies_shows_the_unit() {
    let state = state(&assets(true)).await;
    let results = page(&state, "/0001/search?q=ojo").await;
    let (url, _) = first_landing(&results);
    let plain_unit = url.split_once('?').unwrap().0.to_string();

    // A stale build: the unit and the way back, no marks.
    let build = regex::Regex::new(r"build=[0-9a-f]+").unwrap();
    let stale = build.replace(&url, "build=000000000000");
    let body = page(&state, &stale).await;
    assert!(mark_ids(&body).is_empty());
    assert!(body.contains("← Back to results"));
    assert!(body.contains(r#"<tei-ab"#));

    // No hit: every occurrence marked, none requested.
    let hit = regex::Regex::new(r"&hit=[0-9.-]+").unwrap();
    let body = page(&state, &hit.replace(&url, "")).await;
    let ids = mark_ids(&body);
    assert_eq!(ids.len(), 3, "{body}");

    // A hit that is not found: the same.
    let body = page(&state, &hit.replace(&url, "&hit=99999.0-0")).await;
    assert_eq!(mark_ids(&body).len(), 3);

    // An empty search is no search: the plain unit.
    let plain = page(&state, &plain_unit).await;
    assert_eq!(page(&state, &format!("{plain_unit}?q=")).await, plain);
}

#[tokio::test]
async fn a_landing_at_a_durable_id_is_marked() {
    let state = state(&assets(true)).await;
    let results = page(&state, "/0001/search?q=luz").await;
    let (url, fragment) = first_landing(&results);
    let unit = page(&state, url.split_once('?').unwrap().0).await;
    let ab_id = {
        let at = unit.find("<tei-ab id=\"").expect("ab") + "<tei-ab id=\"".len();
        unit[at..at + unit[at..].find('"').unwrap()].to_string()
    };
    let body = page(&state, &format!("{url}&at={}", urlencoding::encode(&ab_id))).await;
    assert_eq!(mark_ids(&body), [fragment]);
}

/// An edition of one view split at `pb`, the word "luz" across the break.
fn pages() -> TempDir {
    publish(
        &[("Pages", r#"<p>sol lu<pb break="no" n="2"/>z mar</p>"#.to_string(), "", "pb")],
        true,
    )
}

#[tokio::test]
async fn a_hit_across_units_is_marked_in_both() {
    let state = state(&pages()).await;
    let results = page(&state, "/0001/search?q=luz").await;
    let (url, fragment) = first_landing(&results);
    let body = page(&state, &url).await;
    assert!(
        body.contains(&format!(
            r#"sol <mark class="datei-search-hit" id="{fragment}" tabindex="-1" autofocus>lu</mark>"#
        )),
        "{body}"
    );
    let next = url.replacen("/chunk/0?", "/chunk/1?", 1);
    let body = page(&state, &next).await;
    assert!(
        body.contains(&format!(
            r#"<mark class="datei-search-hit" id="{fragment}" tabindex="-1" autofocus>z</mark> mar"#
        )),
        "{body}"
    );
}

#[tokio::test]
async fn a_capped_unit_keeps_the_requested_mark() {
    let words = vec!["ojo"; 1100].join(" ");
    let state = state(&publish(&[("Long", format!("<p>{words}</p>"), "", "")], true)).await;
    let results = page(&state, "/0001/search?q=ojo").await;
    let (url, fragment) = first_landing(&results);
    // The last occurrence, past the cap.
    let row = fragment.split('-').nth(1).expect("row");
    let last = format!("hit-{row}-1099-1099");
    let hit = regex::Regex::new(r"&hit=[0-9.-]+").unwrap();
    let body = page(&state, &hit.replace(&url, format!("&hit={row}.1099-1099").as_str())).await;
    let ids = mark_ids(&body);
    assert_eq!(ids.len(), datei_store_build::ir::search_query::MAX_MARKED_OCCURRENCES);
    assert!(ids.contains(&last));
    assert!(body.contains(&format!(r#"id="{last}" tabindex="-1" autofocus>ojo</mark>"#)));
}

/// Letters with a view-scoped search offering the book filter — Genesis
/// only in the letters, Exodus only in the other view.
pub(crate) fn scoped() -> TempDir {
    let text = |wit: &str, book: &str| {
        format!(
            r#"<div type="wit" n="{wit}"><div type="book" n="{book}"><ab type="verse" n="{book} 1">ojo</ab></div></div>"#
        )
    };
    publish_with(
        &[
            ("Letters", text("1553", "GEN"), VERSES, ""),
            ("Other", text("1726", "EXO"), VERSES, ""),
        ],
        &[
            ("Letters", "search.scoped_label", "Search the letters"),
            ("Letters", "search.scoped_filters", r#"["book"]"#),
        ],
        true,
    )
}

/// The ids of the filters `html` shows, in order.
fn filter_ids(html: &str) -> Vec<String> {
    html.split(r#"class="filter" id="filter-"#)
        .skip(1)
        .map(|rest| rest[..rest.find('"').expect("id end")].to_string())
        .collect()
}

/// The values of the options of filter `id` in `html`, from their element ids.
fn option_values(html: &str, id: &str) -> Vec<String> {
    let from = html
        .find(&format!(r#"id="filter-{id}""#))
        .unwrap_or_else(|| panic!("filter {id} in {html}"));
    let filter = &html[from..];
    let filter = &filter[..filter.find(r#"class="filter" id="#).unwrap_or(filter.len())];
    let prefix = format!(r#"id="search-opt-{id}-"#);
    filter
        .split(&prefix)
        .skip(1)
        .map(|rest| {
            urlencoding::decode(&rest[..rest.find('"').expect("value end")])
                .expect("utf-8")
                .into_owned()
        })
        .collect()
}

#[tokio::test]
async fn a_view_scoped_search_is_the_search_page_with_the_view_s_label_and_filters() {
    let assets = scoped();
    let state = state(&assets).await;
    let letters = first_view(&assets).await;
    let body = page(&state, &format!("/0001/search?q=ojo&scope={letters}")).await;
    assert!(body.contains("<title>Search the letters</title>"));
    assert!(body.contains(r#"<h1 class="site-heading" data-datei-part="header-heading">Search the letters</h1>"#));
    assert!(body.contains(r#"<a data-datei-part="header-nav-link" href="/0001/search" aria-current="page">Search</a>"#));
    assert_eq!(filter_ids(&body), ["book"]);
    assert_eq!(option_values(&body, "book"), ["GEN"]);

    // A new search from it stays scoped.
    let submitted = SearchRequest::parse(&submit(&body, None)).0;
    assert_eq!(submitted.scope, Some(letters.clone()));
    // So does a filter link.
    let link = href_after(&body, r#"id="filter-book""#);
    assert_eq!(SearchRequest::parse(link.split_once('?').unwrap().1).0.scope, Some(letters));

    // The project search offers every filter and value.
    let body = page(&state, "/0001/search?q=ojo").await;
    assert_eq!(filter_ids(&body), ["view", "wit", "book"]);
    assert_eq!(option_values(&body, "book"), ["GEN", "EXO"]);
}

#[tokio::test]
async fn a_scope_naming_an_unpublished_view_answers_404() {
    let assets = scoped();
    let letters = first_view(&assets).await;
    rusqlite::Connection::open(assets.path().join("0001.sqlite"))
        .expect("open")
        .execute(
            "DELETE FROM view_config WHERE key = 'view.published' \
             AND view_id = (SELECT id FROM views WHERE name = ?1)",
            [&letters],
        )
        .expect("unpublish");
    let state = state(&assets).await;
    for path in ["search", "search/popover"] {
        let (status, _, _) = get_on(&state, &format!("/0001/{path}?q=ojo&scope={letters}")).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
    }
}

#[tokio::test]
async fn a_view_with_a_view_scoped_search_shows_its_form_on_every_reading_page() {
    let assets = scoped();
    let state = state(&assets).await;
    let letters = first_view(&assets).await;
    let form = format!(
        r#"<input id="scoped-search-q" name="q" type="search"><button class="scoped-search-help" type="button" popovertarget="scoped-search-help" aria-label="Search help">?</button><input type="hidden" name="form" value="norm"><input type="hidden" name="scope" value="{letters}"></form>"#
    );
    let body = page(&state, &format!("/0001/{letters}")).await;
    assert!(body.contains(&form), "{body}");
    let header = between(&body, "<header class=\"site-header\" data-datei-part=\"header\">", "</header>");
    assert!(
        header.contains(&form) && header.contains(r#"<form class="scoped-search" data-datei-part="header-search""#),
        "the form is in the edition header: {header}"
    );
    let results = page(&state, &format!("/0001/search?q=ojo&scope={letters}")).await;
    let landing = href_after(&results, r#"class="entry""#);
    let body = page(&state, &landing).await;
    assert!(body.contains(&form), "{body}");
}

#[tokio::test]
async fn a_view_scoped_search_answers_its_popover_with_a_fragment() {
    let assets = scoped();
    let state = state(&assets).await;
    let letters = first_view(&assets).await;
    let (status, headers, body) = get_on(&state, &format!("/0001/search/popover?q=ojo&scope={letters}")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers["datastar-selector"], "#scoped-search-results > .popover-results");
    assert_eq!(headers["datastar-mode"], "replace");
    assert!(body.starts_with(r#"<div class="popover-results" data-init=""#), "{body}");
    assert_eq!(filter_ids(&body), ["book"]);
    assert!(body.contains(r#"class="entry""#), "{body}");
    // The results page's message for a query that finds nothing.
    let none = page(&state, &format!("/0001/search/popover?q=nichts&scope={letters}")).await;
    assert!(none.contains("Nothing found for “nichts”."), "{none}");
}

#[tokio::test]
async fn a_busy_popover_says_so() {
    let assets = scoped();
    let state = state(&assets).await;
    let letters = first_view(&assets).await;
    let permits = state.search("0001").expect("search").service.permits().clone();
    let _held = permits
        .acquire_many_owned(u32::try_from(datei_server::search_service::MAX_CONCURRENT_SEARCHES).unwrap())
        .await
        .expect("permits");
    let (status, headers, body) = get_on(&state, &format!("/0001/search/popover?q=ojo&scope={letters}")).await;
    // 200, so Datastar patches the message.
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers["retry-after"], "2");
    assert_eq!(headers["cache-control"], "no-store");
    assert_eq!(headers["datastar-mode"], "replace");
    assert!(body.contains("Search is busy, please try again in a moment."));
}

#[tokio::test]
async fn a_reading_page_with_a_view_scoped_search_carries_its_popover() {
    let assets = scoped();
    let state = state(&assets).await;
    let letters = first_view(&assets).await;
    let body = page(&state, &format!("/0001/{letters}")).await;
    let doc = scraper::Html::parse_document(&body);
    let attr = |selector: &str, name: &str| {
        let selector = scraper::Selector::parse(selector).expect("selector");
        doc.select(&selector)
            .next()
            .unwrap_or_else(|| panic!("{selector:?}"))
            .value()
            .attr(name)
            .map(str::to_owned)
    };
    let form = "form.scoped-search";
    assert!(attr(form, "novalidate").is_some());
    assert!(attr(form, "data-indicator:_busy").is_some());
    let submit = attr(form, "data-on:submit").expect("submit action");
    assert!(submit.contains("@get('/0001/search/popover', "), "{submit}");
    let popover = "div#scoped-search-results[popover]";
    assert_eq!(
        attr(popover, "data-attr:aria-busy").as_deref(),
        Some("$_busy ? 'true' : 'false'")
    );
    assert!(attr(popover, "data-on:toggle").is_some());
    assert!(attr("div#scoped-search-results > div.popover-results", "class").is_some());
    assert_eq!(attr(popover, "aria-labelledby").as_deref(), Some("scoped-search-results-label"));
    let text = |selector: &str| {
        let selector = scraper::Selector::parse(selector).expect("selector");
        doc.select(&selector)
            .next()
            .unwrap_or_else(|| panic!("{selector:?}"))
            .text()
            .collect::<String>()
    };
    let head = "div#scoped-search-results > div.datei-popover-head";
    assert_eq!(
        text(&format!("{head} > span#scoped-search-results-label.datei-popover-label")),
        text("form.scoped-search label")
    );
    let close = format!("{head} > button.datei-popover-close");
    assert_eq!(attr(&close, "type").as_deref(), Some("button"));
    assert_eq!(attr(&close, "popovertarget").as_deref(), Some("scoped-search-results"));
    assert_eq!(attr(&close, "popovertargetaction").as_deref(), Some("hide"));
    let header = between(&body, "<header class=\"site-header\" data-datei-part=\"header\">", "</header>");
    assert!(header.contains("</div><div class=\"scoped-search-results\""), "{header}");
}

#[tokio::test]
async fn submitting_the_scoped_search_form_leads_to_the_results_page() {
    let assets = scoped();
    let state = state(&assets).await;
    let letters = first_view(&assets).await;
    let body = page(&state, &format!("/0001/{letters}")).await;
    let target = support::follow::form_target(&body, "form.scoped-search", None);
    let results = page(&state, &target.replacen("q=&", "q=ojo&", 1)).await;
    assert!(results.contains(r#"class="entry""#), "{results}");
}

#[tokio::test]
async fn a_popover_filter_link_runs_its_own_search_in_the_popover() {
    let assets = scoped();
    let state = state(&assets).await;
    let letters = first_view(&assets).await;
    let body = page(&state, &format!("/0001/search/popover?q=ojo&scope={letters}")).await;
    let doc = scraper::Html::parse_document(&body);
    let selector = scraper::Selector::parse(".filter a.opt").expect("selector");
    let link = doc.select(&selector).next().expect("a filter link");
    assert!(link.value().attr("data-indicator:_busy").is_some());
    let action = link.value().attr("data-on:click__prevent").expect("action");
    assert!(action.contains("@get('/0001/search/popover?"), "{action}");
}

/// The reading page's `h1` of the `Letters` view of [`scoped`], with
/// `heading` stored as its `view.heading` when given.
async fn letters_h1s(heading: Option<&str>) -> Vec<String> {
    let text = r#"<div type="wit" n="1553"><div type="book" n="GEN"><ab type="verse" n="GEN 1">ojo</ab></div></div>"#;
    let rows: Vec<(&str, &str, &str)> = heading.map(|h| ("Letters", "view.heading", h)).into_iter().collect();
    let assets = publish_with(&[("Letters", text.to_string(), VERSES, "")], &rows, true);
    let state = state(&assets).await;
    let letters = first_view(&assets).await;
    let h1 = |body: &str| {
        let h1 = between(body, "<h1", "</h1>");
        h1[h1.find('>').unwrap() + 1..h1.len() - "</h1>".len()].to_string()
    };
    let landing = page(&state, &format!("/0001/{letters}")).await;
    let reading = page(&state, &format!("/0001/{letters}/chunk/0")).await;
    let results = page(&state, &format!("/0001/search?q=ojo&scope={letters}")).await;
    let landed = page(&state, &href_after(&results, r#"class="entry""#)).await;
    vec![h1(&landing), h1(&reading), h1(&landed)]
}

#[tokio::test]
async fn the_reading_page_heading_is_the_view_s_label() {
    assert_eq!(letters_h1s(None).await, ["Letters", "Letters", "Letters"]);
}

#[tokio::test]
async fn the_reading_page_heading_is_the_view_heading_when_set() {
    assert_eq!(letters_h1s(Some("Briefe")).await, ["Briefe", "Briefe", "Briefe"]);
}

#[tokio::test]
async fn the_reading_page_title_is_the_unit_label() {
    let assets = scoped();
    let state = state(&assets).await;
    let letters = first_view(&assets).await;
    let body = page(&state, &format!("/0001/{letters}")).await;
    let title = between(&body, "<title>", "</title>");
    assert_eq!(title, "<title>Chunk 1</title>", "{body}");
}

/// How many `<h1` a page has, and whether the one is in the site header.
fn h1s(body: &str) -> (usize, bool) {
    let header = between(body, "<header class=\"site-header\" data-datei-part=\"header\">", "</header>");
    (body.matches("<h1").count(), header.contains("<h1"))
}

#[tokio::test]
async fn every_page_has_one_h1_in_the_header_or_for_the_project_page_in_main() {
    let assets = scoped();
    let state = state(&assets).await;
    let letters = first_view(&assets).await;
    let reading = page(&state, &format!("/0001/{letters}/chunk/0")).await;
    let search = page(&state, "/0001/search").await;
    let scoped_search = page(&state, &format!("/0001/search?q=ojo&scope={letters}")).await;
    let landing = page(&state, "/0001").await;
    for (name, body) in [
        ("reading", &reading),
        ("search", &search),
        ("scoped search", &scoped_search),
    ] {
        assert_eq!(h1s(body), (1, true), "{name}");
    }
    assert_eq!(h1s(&landing), (1, false), "project page");
    assert!(
        between(&landing, "<main", "</main>").contains("<h1"),
        "the project page's h1 is in main"
    );
}

#[tokio::test]
async fn the_view_filter_shows_the_configured_label() {
    let work = TempDir::new().expect("tempdir");
    live(
        work.path(),
        &[
            ("Reading text", "<p>ojo</p>".to_string(), "", ""),
            ("Notes", "<p>ojo nota</p>".to_string(), "", ""),
        ],
        &[],
        true,
    );
    let mut db = IrDb::open(&work.path().join(".tei-ir.sqlite")).expect("open");
    db.with_lifecycle_tx(|tx| IrDb::set_view_filter_label_in_conn(tx.conn(), "Korpus"))
        .expect("label");
    db.close().expect("close");
    let assets = support::publish_all(work.path(), &support::shortcode("0001"));
    let state = state(&assets).await;
    let body = page(&state, "/0001/search?view=view-2").await;
    let filter = between(&body, r#"id="filter-view""#, "Clear Korpus");
    assert!(filter.contains("Korpus"), "{filter}");
    assert!(body.contains("Clear Korpus"), "{body}");
}

/// The elements `css` selects in `html`.
fn count(html: &str, css: &str) -> usize {
    let selector = scraper::Selector::parse(css).expect("selector");
    scraper::Html::parse_document(html).select(&selector).count()
}

#[tokio::test]
async fn a_single_filter_group_is_shown_open_under_its_name_without_a_disclosure() {
    let assets = scoped();
    let state = state(&assets).await;
    let letters = first_view(&assets).await;
    let body = page(&state, &format!("/0001/search?q=ojo&scope={letters}")).await;
    assert_eq!(filter_ids(&body), ["book"]);
    assert_eq!(count(&body, "section#filters details"), 0);
    assert_eq!(count(&body, "section#filters > h2#filters-heading"), 1);
    assert_eq!(count(&body, "div#filter-book > h3#filter-book-summary"), 1);
    assert_eq!(count(&body, r#"div#filter-book ul[role="group"][aria-label="Book"]"#), 1);

    let body = page(&state, &format!("/0001/search?q=ojo&scope={letters}&f.book=GEN")).await;
    assert_eq!(count(&body, "div#filter-book a.clear"), 1);
}

#[tokio::test]
async fn a_filter_groups_state_decides_whether_it_is_open() {
    let state = state(&many()).await;
    let wit = |query: &str| {
        let state = state.clone();
        let uri = format!("/0001/search?q=ojo{query}");
        async move { page(&state, &uri).await }
    };
    let expanded = |body: &str| count(body, "#filter-wit-summary[aria-expanded=true]");

    // Unset: today's rule — a large group is closed, a selection opens it.
    let body = wit("").await;
    assert_eq!(count(&body, "div#filter-wit"), 1);
    assert_eq!(expanded(&body), 0);
    let body = wit("&f.wit=W01").await;
    assert_eq!(expanded(&body), 1);
    assert_eq!(count(&body, "#filter-wit .filter-selected"), 0);

    // `open` keeps a large group open.
    let body = wit("&open=wit").await;
    assert_eq!(expanded(&body), 1);

    // `closed` closes it even with a selection, shows no options and shows
    // their number with its word.
    let body = wit("&f.wit=W01&f.wit=W02&closed=wit").await;
    assert_eq!(expanded(&body), 0);
    assert_eq!(count(&body, "#filter-wit .options"), 0);
    assert_eq!(count(&body, "#filter-wit a.clear"), 0);
    let link = between(&body, r#"id="filter-wit-summary""#, "</a>");
    assert!(
        link.contains(r#"<span class="filter-selected">2<span class="sr-only"> selected</span></span>"#),
        "{link}"
    );

    // Named in both: closed.
    let body = wit("&f.wit=W01&open=wit&closed=wit").await;
    assert_eq!(expanded(&body), 0);
}

#[tokio::test]
async fn a_filter_groups_state_survives_an_option_change_and_a_filter_toggle() {
    let state = state(&many()).await;
    let body = page(&state, "/0001/search?q=ojo&open=wit&closed=book").await;
    let submitted = SearchRequest::parse(&submit(&body, None)).0;
    assert_eq!(submitted.open, std::collections::BTreeSet::from(["wit".to_string()]));
    assert_eq!(submitted.closed, std::collections::BTreeSet::from(["book".to_string()]));

    let target = support::follow::link_target(&body, "a#search-opt-wit-W01");
    let (request, _) = SearchRequest::parse(target.split_once('?').expect("query").1);
    assert_eq!(request.open, std::collections::BTreeSet::from(["wit".to_string()]));
    assert_eq!(request.closed, std::collections::BTreeSet::from(["book".to_string()]));
}

#[tokio::test]
async fn a_state_for_a_group_that_is_not_offered_is_dropped() {
    let state = state(&assets(true)).await;
    let body = page(&state, "/0001/search?q=ojo&open=nothing&closed=other").await;
    let submitted = SearchRequest::parse(&submit(&body, None)).0;
    assert!(submitted.open.is_empty() && submitted.closed.is_empty());
}

#[tokio::test]
async fn each_group_of_several_links_to_the_same_search_with_its_state_flipped() {
    let state = state(&many()).await;
    let query = "q=ojo&open=wit&f.wit=W01";
    let body = page(&state, &format!("/0001/search?{query}")).await;
    let base = SearchRequest::parse(query).0;
    for id in ["wit", "view"] {
        let selector = format!("div#filter-{id} > h3 > a#filter-{id}-summary");
        let target = support::follow::link_target(&body, &selector);
        let shown = count(&body, &format!("#filter-{id}-summary[aria-expanded=true]")) == 1;
        let expected = format!("/0001/search?{}#filter-{id}", base.with_group_open(id, !shown).to_query());
        assert_eq!(target, expected, "{id} (shown open: {shown})");
    }
    assert_eq!(count(&body, "#filter-wit-summary[aria-controls=filter-wit-body]"), 1);
    assert_eq!(count(&body, "div#filter-wit-body"), 1);
}

#[tokio::test]
async fn following_a_group_toggle_keeps_every_other_state_and_selection() {
    let state = state(&many()).await;
    let body = page(&state, "/0001/search?q=ojo&open=wit&closed=view&f.wit=W01").await;
    let target = support::follow::link_target(&body, "a#filter-wit-summary");
    let (path, _) = target.split_once('#').expect("fragment");
    let (request, _) = SearchRequest::parse(path.split_once('?').expect("query").1);
    assert_eq!(request.group_state("wit"), Some(false));
    assert_eq!(request.group_state("view"), Some(false));
    assert_eq!(request.q, "ojo");
    assert_eq!(request.filters["wit"], std::collections::BTreeSet::from(["W01".to_string()]));

    let closed = page(&state, path).await;
    assert_eq!(count(&closed, "#filter-wit-summary[aria-expanded=false]"), 1);
    assert_eq!(count(&closed, "#filter-view-summary[aria-expanded=false]"), 1);
    assert_eq!(count(&closed, "#filter-wit a.opt"), 0);
    assert_eq!(count(&closed, "#filter-wit-summary .filter-selected"), 1);
}

#[tokio::test]
async fn a_single_group_has_no_toggle_and_the_popover_has_plain_disclosures() {
    let assets = scoped();
    let state = state(&assets).await;
    let letters = first_view(&assets).await;
    let body = page(&state, &format!("/0001/search?q=ojo&scope={letters}")).await;
    assert_eq!(count(&body, "[aria-expanded]"), 0);
    assert_eq!(count(&body, "div#filter-book > h3 a"), 0);

    let many = self::state(&many()).await;
    let fragment = page(&many, "/0001/search/popover?q=ojo").await;
    assert!(count(&fragment, "details.filter") >= 2);
    assert_eq!(count(&fragment, "[aria-expanded]"), 0);
    assert_eq!(count(&fragment, "#filter-wit-summary"), 0);
}

#[tokio::test]
async fn a_suffix_and_an_infix_are_found_from_the_search_page_and_the_quick_search() {
    let assets = scoped();
    let state = state(&assets).await;
    let letters = first_view(&assets).await;
    for q in ["*jo", "*ojo*"] {
        for path in ["search", "search/popover"] {
            let body = page(&state, &format!("/0001/{path}?q={q}&scope={letters}")).await;
            assert!(body.contains("<mark>ojo</mark>"), "{path} {q}: {body}");
        }
    }
}

#[tokio::test]
async fn test_landing_renders_inside_the_level_stamped_element() {
    let assets = assets(true);
    let live = assets.path().join("0001.sqlite");
    let mut db = IrDb::open(&live).expect("open");
    let spelling = support::realisations(&[support::SPELLING_REALISATION]);
    db.with_lifecycle_tx(|tx| IrDb::set_realisations_in_conn(tx.conn(), &spelling))
        .expect("declare");
    db.close().expect("close");
    let state = state(&assets).await;
    let results = page(&state, "/0001/search?q=ojo&f.book=EXO").await;
    let (url, fragment) = first_landing(&results);
    let body = page(&state, &url).await;
    let stamp = body.find(r#"data-datei-level-spelling="norm""#).expect("stamp");
    let mark = body.find(&format!(r#"id="{fragment}""#)).expect("mark");
    assert!(stamp < mark, "the mark sits inside the stamped element");
}
