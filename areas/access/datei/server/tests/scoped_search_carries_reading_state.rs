//! A view-scoped search keeps the reading state of the page it started
//! from — `hide`, `hide-slot`, `panel`, `pane` on a view with an image pane,
//! and the non-default toggle states —
//! through its form, its results page, its popover and the landing; the
//! project-wide search carries none.

#![allow(clippy::disallowed_methods)]

use std::collections::HashMap;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use datei_server::serve::ServeState;
use datei_store_build::config::{Toggle, ToggleOption};
use datei_store_build::ir::types::SlotKind;
use datei_store_build::ir::view_config::{self, DisplayUnitKind, ViewConfigKey};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{page_setup, search_index, toc, IrDb};
use tempfile::TempDir;
use tower::ServiceExt;

use crate::support;

const FILES: &[(&str, &str)] = &[
    (
        "a.xml",
        r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<ab xml:id="a1">alpha one</ab><ab xml:id="a2">alpha two</ab><ab xml:id="a3">alpha three</ab>
</body></text></TEI>"#,
    ),
    (
        "b.xml",
        r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<ab xml:id="b1">beta one</ab><ab xml:id="b2">beta two</ab><ab xml:id="b3">beta three</ab>
</body></text></TEI>"#,
    ),
];

const DRIVING_FILE: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<TEI xmlns="http://www.tei-c.org/ns/1.0">
  <teiHeader><fileDesc>
    <titleStmt><title>Fixture</title></titleStmt>
    <sourceDesc><listWit>
      <witness xml:id="wA"><abbr>A</abbr></witness>
      <witness xml:id="wB"><abbr>B</abbr></witness>
    </listWit></sourceDesc>
  </fileDesc></teiHeader>
  <text><body><p>n/a</p></body></text>
  <standOff>
    <linkGrp type="alignment" xml:id="W1" n="Window W1" domains="#wA #wB"><link xml:id="W1.1" target="a.xml#a1 b.xml#b1"/></linkGrp>
    <linkGrp type="alignment" xml:id="W2" n="Window W2" domains="#wA #wB"><link xml:id="W2.1" target="a.xml#a2 b.xml#b2"/></linkGrp>
    <linkGrp type="alignment" xml:id="W3" n="Window W3" domains="#wA #wB"><link xml:id="W3.1" target="a.xml#a3 b.xml#b3"/></linkGrp>
  </standOff>
</TEI>"##;

/// The reading state of the unit the search starts from.
const STATE: &str = "hide=wB&hide-slot=syn&panel=none&datei-mode=alt";

/// The four carried parameters as `name=value`.
const PAIRS: [&str; 4] = ["hide=wB", "hide-slot=syn", "panel=none", "datei-mode=alt"];

/// A published edition with one `file_driven` view with a hideable slot,
/// a switchable panel TOC, a reader toggle and a view-scoped search.
fn seed() -> (TempDir, String) {
    let work = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&work.path().join(".tei-ir.sqlite")).expect("open");
    let view = db.ensure_view("driven").expect("view");
    for (path, xml) in FILES {
        let sf = db
            .register_source_file(
                &datei_store_build::files::LogicalPath::new(path).unwrap(),
                path,
                ViewFileKind::Tei,
            )
            .expect("register");
        db.load_source_file(sf, xml, &datei_store_build::odd::conflict::ConflictMap::default())
            .expect("load");
        db.bind_view_file(view, sf, ViewFileKind::Tei, 0).expect("bind");
    }
    let option = |name: &str| ToggleOption {
        name: name.into(),
        label: name.into(),
        levels: Default::default(),
    };
    let toggles = serde_json::to_string(&[Toggle {
        name: "mode".into(),
        label: "Mode".into(),
        options: vec![option("base"), option("alt")],
        default: Some("base".into()),
    }])
    .unwrap();
    let slug = db
        .with_lifecycle_tx(|tx| {
            view_config::set(
                tx,
                view,
                &ViewConfigKey::ViewDisplayUnitKind,
                &DisplayUnitKind::FileDriven.as_sql().to_string(),
            )?;
            datei_store_build::ir::driving_file::load(tx.conn(), view, "fixture.xml", DRIVING_FILE)?;
            page_setup::seed_default(tx.conn(), view)?;
            let item = page_setup::list_grid_items(tx.conn(), view)?[0].id;
            let syn = page_setup::create_slot(
                tx.conn(),
                view,
                "syn",
                SlotKind::FileDriven,
                page_setup::SlotFlags::default(),
                "text",
                None,
            )?;
            page_setup::bind_item_to_slot(tx.conn(), item, Some(syn))?;
            page_setup::set_item_hideable(tx.conn(), view, item, true, "Witness")?;
            view_config::set::<String>(tx, view, &ViewConfigKey::ViewToggles, &toggles)?;
            view_config::set::<String>(tx, view, &ViewConfigKey::SearchScopedLabel, &"Search the driven view".into())?;
            Ok::<_, datei_store_build::ir::IrError>(tx.conn().query_row(
                "SELECT name FROM views WHERE id = ?",
                [view.0],
                |r| r.get::<_, String>(0),
            )?)
        })
        .expect("configure");
    let items: String = ["W1", "W2", "W3"]
        .iter()
        .map(|id| format!(r#"<item corresp="{slug}#{id}"/>"#))
        .collect();
    let toc_xml = format!(
        r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><standOff><list type="toc"><item><list><head>Book</head>{items}</list></item></list></standOff></TEI>"#
    );
    db.with_lifecycle_tx(|tx| toc::load(tx.conn(), "books", toc::TocRole::Panel, "books.xml", &toc_xml))
        .expect("load toc");
    search_index::build(&mut db, |_| {}).expect("build");
    db.close().expect("close");
    (support::publish_all(work.path(), &support::shortcode("0001")), slug)
}

async fn state(assets: &TempDir) -> Arc<ServeState> {
    let labels = HashMap::from([(support::shortcode("0001"), "Bibles".into())]);
    Arc::new(
        crate::support::state(assets.path(), labels, Default::default())
            .await
            .expect("state"),
    )
}

async fn page(state: &Arc<ServeState>, uri: &str) -> String {
    let resp = crate::support::mount(state.clone())
        .oneshot(Request::get(uri).body(Body::empty()).unwrap())
        .await
        .expect("oneshot");
    let status = resp.status();
    let body = axum::body::to_bytes(resp.into_body(), 4 * 1024 * 1024).await.unwrap();
    let body = String::from_utf8_lossy(&body).to_string();
    assert_eq!(status, StatusCode::OK, "{uri}: {body}");
    body
}

/// The `href` values of `html` starting with `prefix`, unescaped.
fn hrefs(html: &str, prefix: &str) -> Vec<String> {
    html.split("href=\"")
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .filter(|href| href.starts_with(prefix))
        .map(|href| href.replace("&amp;", "&"))
        .collect()
}

/// The first `<form>` of `html` as a browser submits it: its hidden
/// inputs with the query `q=alpha` typed.
fn submitted(form: &str) -> String {
    let mut pairs = vec!["q=alpha".to_string()];
    for piece in form.split("<input type=\"hidden\" name=\"").skip(1) {
        let tag = &piece[..piece.find('>').expect("tag end")];
        if tag.contains("disabled") {
            continue;
        }
        let (name, rest) = piece.split_once("\" value=\"").expect("value");
        let value = rest.split('"').next().expect("value end");
        pairs.push(format!("{name}={value}"));
    }
    pairs.join("&")
}

fn assert_carries(url: &str) {
    for pair in PAIRS {
        assert!(
            url.contains(&format!("&{pair}")) || url.contains(&format!("?{pair}")),
            "{pair} in {url}"
        );
    }
}

fn scoped_form(html: &str) -> &str {
    let form = &html[html.find(r#"<form class="scoped-search""#).expect("form")..];
    &form[..form.find("</form>").expect("form end")]
}

#[tokio::test]
async fn the_scoped_search_form_carries_the_reading_state() {
    let (assets, slug) = seed();
    let state = state(&assets).await;
    let unit = page(&state, &format!("/0001/{slug}?w=W2&{STATE}")).await;
    let form = scoped_form(&unit);
    for (name, value) in [
        ("hide", "wB"),
        ("hide-slot", "syn"),
        ("panel", "none"),
        ("datei-mode", "alt"),
    ] {
        assert!(
            form.contains(&format!(r#"<input type="hidden" name="{name}" value="{value}">"#)),
            "{name} in {form}"
        );
    }
}

#[tokio::test]
async fn a_scoped_search_keeps_the_state_on_its_page_and_its_landing() {
    let (assets, slug) = seed();
    let state = state(&assets).await;
    let unit = page(&state, &format!("/0001/{slug}?w=W2&{STATE}")).await;
    let query = submitted(scoped_form(&unit));
    let results = page(&state, &format!("/0001/search?{query}")).await;

    // The page's own form submits the state again.
    let own = &results[results.find(r#"<form class="search-form""#).expect("form")..];
    let again = submitted(&own[..own.find("</form>").expect("form end")]);
    assert_eq!(again.matches("&hide=").count(), 1, "{again}");
    assert_eq!(again.matches("&hide-slot=").count(), 1, "{again}");
    assert!(again.contains("datei-mode=alt"), "{own}");

    let landings = hrefs(&results, &format!("/0001/{slug}?w="));
    assert!(!landings.is_empty(), "{results}");
    for landing in &landings {
        assert_carries(landing);
    }

    let opened = page(&state, &landings[0]).await;
    let nav = &opened[opened.find(r#"<nav class="chunknav">"#).expect("nav")..];
    let nav = &nav[..nav.find("</nav>").expect("nav end")];
    let links = hrefs(nav, "/0001/");
    assert!(!links.is_empty(), "{nav}");
    for link in &links {
        assert_carries(link);
    }
    assert!(
        opened.contains(r#"<div class="edition" data-ignore data-datei-toggle-mode="alt""#),
        "{opened}"
    );
    let back = hrefs(&opened, "/0001/search?");
    assert!(back.iter().any(|href| href.contains("hide=wB")), "{back:?}");
    for href in back.iter().filter(|h| h.contains("scope=")) {
        assert_carries(href);
    }
}

#[tokio::test]
async fn the_popover_results_keep_the_state() {
    let (assets, slug) = seed();
    let state = state(&assets).await;
    let popover = page(&state, &format!("/0001/search/popover?q=alpha&scope={slug}&{STATE}")).await;
    let landings = hrefs(&popover, &format!("/0001/{slug}?w="));
    assert!(!landings.is_empty(), "{popover}");
    for landing in &landings {
        assert_carries(landing);
    }
    for href in hrefs(&popover, "/0001/search?") {
        assert_carries(&href);
    }
}

#[tokio::test]
async fn a_project_wide_result_link_is_the_canonical_project_landing() {
    let (assets, slug) = seed();
    let state = state(&assets).await;
    let plain = page(&state, "/0001/search?q=alpha").await;
    let with_state = page(&state, &format!("/0001/search?q=alpha&{STATE}")).await;
    let first = |html: &str| hrefs(html, &format!("/0001/{slug}?w="))[0].clone();
    let landing = first(&plain);
    assert_eq!(landing, first(&with_state));
    let build = landing
        .split("&build=")
        .nth(1)
        .and_then(|rest| rest.split('&').next())
        .expect("build");
    assert_eq!(
        landing,
        format!("/0001/{slug}?w=W1&build={build}&hit=1.0-0&v=1&q=alpha#hit-1-0-0")
    );
}

#[tokio::test]
async fn a_hostile_carried_value_is_escaped_in_the_input_and_encoded_in_the_href() {
    let (assets, slug) = seed();
    let state = state(&assets).await;
    let hostile = "%22%3C%26";
    let results = page(&state, &format!("/0001/search?q=alpha&scope={slug}&hide={hostile}")).await;
    let own = &results[results.find(r#"<form class="search-form""#).expect("form")..];
    let own = &own[..own.find("</form>").expect("form end")];
    assert!(own.contains(r#"name="hide" value="&quot;&lt;&amp;""#), "{own}");
    let raw = results
        .split("href=\"")
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .find(|href| href.starts_with(&format!("/0001/{slug}?w=")))
        .expect("landing");
    assert!(raw.contains("&amp;hide=%22%3C%26"), "{raw}");
}
