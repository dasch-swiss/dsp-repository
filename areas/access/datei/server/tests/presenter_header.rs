//! Every page of a published edition carries the edition header: its
//! title, linking to the edition's start, and its declared links, the
//! one the page stands for marked current.

#![allow(clippy::disallowed_methods)]

use std::collections::HashMap;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use datei_store_build::ir::header::{self, HeaderEntry};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::IrDb;
use datei_store_build::odd::conflict::ConflictMap;
use tempfile::TempDir;
use tower::ServiceExt;

use crate::support;

/// A published edition `0001` with one view of one file; the view's slug.
fn seed() -> (TempDir, String) {
    seed_with_header(|_| Vec::new())
}

/// [`seed`], with the header list `header` gives for the view's slug.
fn seed_with_header(header: impl FnOnce(&str) -> Vec<HeaderEntry>) -> (TempDir, String) {
    let assets = TempDir::new().expect("tempdir");
    let project_dir = assets.path().join("0001");
    std::fs::create_dir_all(&project_dir).expect("mkdir");
    let mut db = IrDb::open(&project_dir.with_extension("sqlite")).expect("open");
    let view = db.ensure_view("Reading text").expect("view");
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("a.xml").unwrap(),
            "a.xml",
            ViewFileKind::Tei,
        )
        .expect("register");
    let tei = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body><p>en el principio</p></body></text></TEI>"#;
    db.load_source_file(sf, tei, &ConflictMap::default()).expect("load");
    db.bind_view_file(view, sf, ViewFileKind::Tei, 0).expect("bind");
    db.rebuild_route_map(view).expect("route map");
    db.materialise_layer_b_identity(view).expect("layer b");
    db.with_lifecycle_tx(|tx| support::seed_default_with_main_text_slot(tx.conn(), view))
        .expect("page setup");
    let slug = db
        .with_lifecycle_tx(|tx| {
            Ok(tx
                .conn()
                .query_row("SELECT name FROM views WHERE id = ?", [view.0], |r| r.get::<_, String>(0))?)
        })
        .expect("slug");
    support::mark_all_published(&mut db, &support::shortcode("0001"));
    let entries = header(&slug);
    db.with_lifecycle_tx(|tx| header::write(tx.conn(), &entries)).expect("header");
    db.close().expect("close");
    (assets, slug)
}

fn labels() -> HashMap<datei_ports::Shortcode, String> {
    HashMap::from([(support::shortcode("0001"), "Sephardic Bibles".into())])
}

async fn get(assets: &TempDir, uri: &str) -> (StatusCode, String) {
    let state = crate::support::state(assets.path(), labels(), Default::default())
        .await
        .expect("state");
    let resp = crate::support::mount(Arc::new(state))
        .oneshot(Request::get(uri).body(Body::empty()).unwrap())
        .await
        .expect("oneshot");
    let status = resp.status();
    let body = axum::body::to_bytes(resp.into_body(), 4 * 1024 * 1024).await.unwrap();
    (status, String::from_utf8_lossy(&body).to_string())
}

const MENU: &str = r#"<button class="site-menu" data-datei-part="header-menu" type="button" popovertarget="datei-site-nav">Menu</button><nav class="site-nav" id="datei-site-nav" data-datei-part="header-nav" aria-label="Edition" popover"#;

const TITLE_LINK: &str = r#"<header class="site-header" data-datei-part="header"><a class="site-title" data-datei-part="header-title" href="/0001">Sephardic Bibles</a>"#;

#[tokio::test]
async fn every_page_of_an_edition_carries_its_header() {
    let (assets, slug) = seed();
    for uri in [
        "/0001".to_string(),
        format!("/0001/{slug}"),
        format!("/0001/{slug}/chunk/0"),
    ] {
        let (status, body) = get(&assets, &uri).await;
        assert_eq!(status, StatusCode::OK, "{uri}");
        assert!(body.contains(TITLE_LINK), "{uri}: {body}");
        assert_eq!(body.matches("<h1").count(), 1, "{uri}");
    }
}

#[tokio::test]
async fn a_declared_view_link_shows_its_label_and_is_current_on_the_view_s_pages() {
    let (assets, slug) = seed_with_header(|slug| vec![view_entry(slug, Some("Letters"))]);
    let (_, landing) = get(&assets, "/0001").await;
    assert!(landing.contains(MENU), "{landing}");
    assert!(
        landing.contains(&format!(
            r#"<a data-datei-part="header-nav-link" href="/0001/{slug}">Letters</a></nav>"#
        )),
        "{landing}"
    );
    for uri in [format!("/0001/{slug}"), format!("/0001/{slug}/chunk/0")] {
        let (_, body) = get(&assets, &uri).await;
        assert!(
            body.contains(&format!(
                r#"<a data-datei-part="header-nav-link" href="/0001/{slug}" aria-current="page">Letters</a>"#
            )),
            "{uri}: {body}"
        );
    }
}

#[tokio::test]
async fn a_declared_view_link_without_a_label_shows_the_view_s_label() {
    let (assets, slug) = seed_with_header(|slug| vec![view_entry(slug, None)]);
    let (_, landing) = get(&assets, "/0001").await;
    assert!(
        landing.contains(&format!(
            r#"<a data-datei-part="header-nav-link" href="/0001/{slug}">Reading text</a>"#
        )),
        "{landing}"
    );
}

fn view_entry(slug: &str, label: Option<&str>) -> HeaderEntry {
    HeaderEntry {
        view: Some(slug.into()),
        index: None,
        search: false,
        label: label.map(Into::into),
    }
}

const LAYER_ORDER_STYLE: &str = "<style>@layer datei-content, datei-edition, datei-chrome, project;";

/// The head of `body`: everything before `</head>`.
fn head(body: &str) -> &str {
    &body[..body.find("</head>").expect("a head")]
}

#[tokio::test]
async fn every_page_declares_the_cascade_layers_before_any_stylesheet() {
    let (assets, slug) = seed();
    for uri in [
        "/0001".to_string(),
        format!("/0001/{slug}"),
        format!("/0001/{slug}/chunk/0"),
    ] {
        let (status, body) = get(&assets, &uri).await;
        assert_eq!(status, StatusCode::OK, "{uri}");
        let head = head(&body);
        let first_style = [head.find("<style"), head.find("<link")]
            .into_iter()
            .flatten()
            .min()
            .expect("a stylesheet");
        assert!(head[first_style..].starts_with(LAYER_ORDER_STYLE), "{uri}: {head}");
    }
}

#[tokio::test]
async fn the_reading_page_imports_its_view_css_into_the_edition_layer() {
    let (assets, slug) = seed();
    let (status, body) = get(&assets, &format!("/0001/{slug}/chunk/0")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        head(&body).contains(&format!(
            "{LAYER_ORDER_STYLE}\n@import url(\"/0001/{slug}/css\") layer(datei-edition);</style>"
        )),
        "{body}"
    );
}
