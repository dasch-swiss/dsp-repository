//! A project's chrome theme as the presenter serves it: its stylesheet and
//! fonts linked after the chrome's, its logo in the header, and the default
//! chrome for a project without a theme or with one that does not parse.

#![allow(clippy::disallowed_methods)]

use std::collections::HashMap;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{header, HeaderMap, Request, StatusCode};
use axum::Router;
use datei_server::serve::Base;
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::IrDb;
use datei_store_build::odd::conflict::ConflictMap;
use scraper::{Html, Selector};
use tempfile::TempDir;
use tower::ServiceExt;

use crate::support;

const BASE: &str = "/edition";

const THEME: &str = r##"
fonts = ["Junicode"]
home_url = "https://example.org/project"
logo_svg = '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 4 4"><rect width="4" height="4"/></svg>'
css = '[data-datei-part~="menu"] { font-style: italic }'

[tokens]
primary = "#7a3b2e"
"##;

/// A published edition `0001` with one view of one file, storing `theme`
/// as its theme text when given; the view's slug.
fn seed(theme: Option<&str>) -> (TempDir, String) {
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
    let slug = db
        .with_lifecycle_tx(|tx| {
            support::seed_default_with_main_text_slot(tx.conn(), view)?;
            Ok(support::slug(tx.conn(), view))
        })
        .expect("page setup");
    if let Some(theme) = theme {
        db.with_lifecycle_tx(|tx| {
            Ok(tx
                .conn()
                .execute("INSERT INTO project_meta(key, value) VALUES('theme_toml', ?1)", [theme])?)
        })
        .expect("theme");
    }
    support::mark_all_published(&mut db, &support::shortcode("0001"));
    db.close().expect("close");
    (assets, slug)
}

async fn app(assets: &TempDir, base: &str) -> Router {
    let labels = HashMap::from([(support::shortcode("0001"), "Sephardic Bibles".into())]);
    let state = crate::support::state(assets.path(), labels, base.parse::<Base>().expect("base"))
        .await
        .expect("state");
    crate::support::mount(Arc::new(state))
}

async fn get(app: &Router, uri: &str, headers: &[(header::HeaderName, &str)]) -> (StatusCode, HeaderMap, String) {
    let mut request = Request::get(uri);
    for (name, value) in headers {
        request = request.header(name, *value);
    }
    let resp = app
        .clone()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .expect("oneshot");
    let status = resp.status();
    let headers = resp.headers().clone();
    let body = axum::body::to_bytes(resp.into_body(), 4 * 1024 * 1024).await.unwrap();
    (status, headers, String::from_utf8_lossy(&body).to_string())
}

/// The `href`s of a page's stylesheet links, in order.
fn stylesheets(html: &str) -> Vec<String> {
    let doc = Html::parse_document(html);
    let links = Selector::parse(r#"head link[rel="stylesheet"]"#).unwrap();
    doc.select(&links)
        .filter_map(|l| l.value().attr("href").map(str::to_owned))
        .collect()
}

/// The edition's screens: the project page, the view list's first unit.
fn screens(slug: &str, base: &str) -> Vec<String> {
    vec![format!("{base}/0001"), format!("{base}/0001/{slug}/chunk/0")]
}

#[tokio::test]
async fn a_project_without_a_theme_links_the_chrome_alone() {
    let (assets, slug) = seed(None);
    let app = app(&assets, "").await;
    for uri in screens(&slug, "") {
        let (status, _, html) = get(&app, &uri, &[]).await;
        assert_eq!(status, StatusCode::OK, "{uri}");
        assert_eq!(stylesheets(&html), ["/_static/style.css"], "{uri}");
    }
    let (_, _, css) = get(&app, "/_static/style.css", &[]).await;
    assert!(css.contains("--datei-primary: #4a5867;"), "{css}");
}

#[tokio::test]
async fn a_theme_is_linked_after_the_chrome_under_the_base() {
    let (assets, slug) = seed(Some(THEME));
    let app = app(&assets, BASE).await;
    for uri in screens(&slug, BASE) {
        let (status, _, html) = get(&app, &uri, &[]).await;
        assert_eq!(status, StatusCode::OK, "{uri}");
        let links = stylesheets(&html);
        assert_eq!(links.len(), 3, "{uri}: {links:?}");
        assert_eq!(links[0], format!("{BASE}/_static/style.css"), "{uri}");
        assert!(
            links[1].starts_with(&format!("{BASE}/_static/fonts/junicode")),
            "{uri}: {links:?}"
        );
        let theme_css = format!("{BASE}/0001/theme.css?v=");
        assert!(links[2].starts_with(&theme_css), "{uri}: {links:?}");
    }
    let (_, _, html) = get(&app, &format!("{BASE}/0001"), &[]).await;
    let linked = stylesheets(&html)[2].clone();
    let (status, headers, css) = get(&app, &linked, &[]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CONTENT_TYPE], "text/css; charset=utf-8");
    assert_eq!(headers[header::CACHE_CONTROL], "public, max-age=31536000, immutable");
    let digest = linked.rsplit("?v=").next().unwrap();
    assert!(headers[header::ETAG].to_str().unwrap().contains(digest), "{linked}");
    assert!(
        css.starts_with("@layer project {\n:root {\n  --datei-primary: #7a3b2e;\n}\n"),
        "{css}"
    );
    assert!(css.contains(r#"[data-datei-part~="menu"]"#), "{css}");
    assert!(css.trim_end().ends_with('}'), "{css}");

    let (_, _, html) = get(&app, &format!("{BASE}/0001"), &[]).await;
    let font_css = stylesheets(&html)[1].clone();
    let (status, _, faces) = get(&app, &font_css, &[]).await;
    assert_eq!(status, StatusCode::OK);
    assert!(faces.contains(&format!("url(\"{BASE}/_static/fonts/")), "{faces}");
}

#[tokio::test]
async fn the_header_shows_the_logo_linked_to_the_home_url() {
    let (assets, slug) = seed(Some(THEME));
    let app = app(&assets, BASE).await;
    for uri in screens(&slug, BASE) {
        let (_, _, html) = get(&app, &uri, &[]).await;
        let doc = Html::parse_document(&html);
        let logo = Selector::parse(r#"header a[data-datei-part="header-logo"] > img"#).unwrap();
        let img = doc.select(&logo).next().unwrap_or_else(|| panic!("{uri}: {html}"));
        assert_eq!(img.value().attr("src"), Some(format!("{BASE}/0001/logo.svg").as_str()));
        assert_eq!(img.value().attr("alt"), Some("Sephardic Bibles"));
        let link = img.parent().and_then(scraper::ElementRef::wrap).unwrap();
        assert_eq!(link.value().attr("href"), Some("https://example.org/project"));
    }
    let (status, headers, svg) = get(&app, &format!("{BASE}/0001/logo.svg"), &[]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CONTENT_TYPE], "image/svg+xml");
    assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    assert_eq!(
        headers[header::CONTENT_SECURITY_POLICY],
        "default-src 'none'; style-src 'unsafe-inline'; sandbox"
    );
    assert!(svg.contains("<rect"), "{svg}");
}

#[tokio::test]
async fn the_theme_stylesheet_answers_a_matching_etag_with_not_modified() {
    let (assets, _) = seed(Some(THEME));
    let app = app(&assets, "").await;
    let (_, headers, _) = get(&app, "/0001/theme.css", &[]).await;
    let etag = headers[header::ETAG].to_str().unwrap().to_owned();
    assert!(etag.starts_with("W/\"") && etag.ends_with('"'), "{etag}");
    let (status, headers, body) = get(&app, "/0001/theme.css", &[(header::IF_NONE_MATCH, &etag)]).await;
    assert_eq!(status, StatusCode::NOT_MODIFIED);
    assert_eq!(headers[header::ETAG], etag.as_str());
    assert_eq!(body, "");
}

#[tokio::test]
async fn a_stored_theme_that_does_not_parse_leaves_the_default_chrome() {
    let (assets, slug) = seed(Some("tokens = [unclosed"));
    let app = app(&assets, "").await;
    for uri in screens(&slug, "") {
        let (status, _, html) = get(&app, &uri, &[]).await;
        assert_eq!(status, StatusCode::OK, "{uri}");
        assert_eq!(stylesheets(&html), ["/_static/style.css"], "{uri}");
    }
    let (status, _, _) = get(&app, "/0001/theme.css", &[]).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn the_theme_stylesheet_answers_its_tag_unweakened_in_a_list_or_any_etag_with_not_modified() {
    let (assets, _) = seed(Some(THEME));
    let app = app(&assets, "").await;
    let (_, headers, _) = get(&app, "/0001/theme.css", &[]).await;
    let etag = headers[header::ETAG].to_str().unwrap().to_owned();
    for tag in [
        etag.trim_start_matches("W/").to_owned(),
        "*".to_owned(),
        format!("\"other\", {etag}"),
    ] {
        let (status, _, _) = get(&app, "/0001/theme.css", &[(header::IF_NONE_MATCH, &tag)]).await;
        assert_eq!(status, StatusCode::NOT_MODIFIED, "{tag}");
    }
}

#[tokio::test]
async fn without_a_home_url_the_logo_stands_beside_the_title_as_decoration() {
    let theme = THEME.replace("home_url = \"https://example.org/project\"\n", "");
    let (assets, _) = seed(Some(&theme));
    let app = app(&assets, "").await;
    let (_, _, html) = get(&app, "/0001", &[]).await;
    let doc = Html::parse_document(&html);
    let logo = Selector::parse(r#"header span[data-datei-part="header-logo"] > img"#).unwrap();
    let img = doc.select(&logo).next().unwrap_or_else(|| panic!("{html}"));
    assert_eq!(img.value().attr("alt"), Some(""));
    assert_eq!(img.value().attr("src"), Some("/0001/logo.svg"));
}

#[tokio::test]
async fn the_wiborada_like_theme_is_served_with_jost_from_the_presenter() {
    let theme = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../core/tests/fixtures/themes/wiborada-like.toml"),
    )
    .expect("fixture");
    let (assets, slug) = seed(Some(&theme));
    let app = app(&assets, BASE).await;
    let (_, _, html) = get(&app, &format!("{BASE}/0001/{slug}/chunk/0"), &[]).await;
    let links = stylesheets(&html);
    let jost = links
        .iter()
        .find(|href| href.starts_with(&format!("{BASE}/_static/fonts/jost.")))
        .unwrap_or_else(|| panic!("{links:?}"));
    let (status, _, faces) = get(&app, jost, &[]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(faces.matches("font-family: \"Jost\"").count(), 4, "{faces}");
    for face in faces.split("src: url(\"").skip(1) {
        let href = &face[..face.find('"').expect("url end")];
        let (status, headers, _) = get(&app, href, &[]).await;
        assert_eq!(status, StatusCode::OK, "{href}");
        assert_eq!(headers[header::CONTENT_TYPE], "font/woff2", "{href}");
    }
    let (_, _, css) = get(&app, &format!("{BASE}/0001/theme.css"), &[]).await;
    assert!(css.contains("--datei-font-ui: Jost, sans-serif;"), "{css}");
}
