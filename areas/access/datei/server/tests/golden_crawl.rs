//! `datei-server` serving the reproduction fixture at `/datei` answers as `golden/crawl.json`
//! records, a checked-in recording of the presenter's responses over `golden/datei.toml`, except
//! for these differences, which this presenter is expected to render differently:
//!
//! - `{base}/` is gone (404); `style.css`, `datastar.js` and `fonts/…` moved under
//!   `{base}/_static/`, where they carry `nosniff` and the asset policy, and a font stylesheet's
//!   name hashes the new prefix;
//! - Datastar actions are written by `shared_datastar` (single-quoted, `retry: 'never'`);
//! - a reading page's edition sits in `section.reading-text`, which binds the arrow keys Prev and
//!   Next name in `aria-keyshortcuts`;
//! - `theme.css` sends a weak ETag, and `no-cache` unless asked for with its current digest;
//! - every Unknown project's 404 carries `no-store`;
//! - no response is compressed (none was: the crawl asked for `identity`).
//!
//! The project is named by the port; the fixture's has no name, so it shows its Shortcode, without
//! a labels file.

use std::collections::BTreeSet;
use std::sync::Arc;

use axum::body::Body;
use axum::http::Request;
use axum::Router;
use datei_server::serve::{build_readonly_state, serve_router};
use datei_server_testing::{build_model, Names};
use datei_web::ir::config_doc::ConfigDoc;
use datei_web::output::bundled_fonts;
use regex::Regex;
use serde_json::Value;
use sha2::{Digest, Sha256};
use tower::ServiceExt;

/// The package directory: the runfiles path under Bazel (`rustc_env`).
pub const GOLDEN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden");

/// The route the recorded `route` is served at now.
fn moved(route: &str) -> String {
    for (from, to) in [
        ("/datei/style.css", "/datei/_static/style.css"),
        ("/datei/datastar.js", "/datei/_static/datastar.js"),
        ("/datei/fonts/", "/datei/_static/fonts/"),
    ] {
        if let Some(rest) = route.strip_prefix(from) {
            return font_stylesheet(&format!("{to}{rest}"));
        }
    }
    route.to_string()
}

/// A font stylesheet's route under its new name, which hashes the prefix it is served under.
fn font_stylesheet(route: &str) -> String {
    let stem = Regex::new(r"/fonts/([a-z0-9-]+)\.[0-9a-f]{8}\.css$").unwrap();
    let Some(found) = stem.captures(route) else {
        return route.to_string();
    };
    ["Jost", "Junicode", "Roboto Mono"]
        .into_iter()
        .filter_map(|family| bundled_fonts::stylesheet_href(family, "/datei/_static"))
        .find(|href| href.contains(&format!("/fonts/{}.", &found[1])))
        .expect("a bundled family")
}

/// `body` with the markup differences listed above written out of it.
fn normalised(body: &str) -> String {
    let body = Regex::new(r#" aria-keyshortcuts="Arrow(?:Left|Right)""#)
        .unwrap()
        .replace_all(body, "");
    let body = without_reading_text(&body)
        .replace("/datei/style.css", "/datei/_static/style.css")
        .replace("/datei/datastar.js", "/datei/_static/datastar.js")
        .replace("/datei/fonts/", "/datei/_static/fonts/");
    let body = Regex::new(r"(fonts/[a-z0-9-]+)\.[0-9a-f]{8}\.css")
        .unwrap()
        .replace_all(&body, "$1.HASH.css");
    let action = Regex::new(r#"(data-on:[a-z0-9_.-]+)="([^"]*)""#).unwrap();
    action
        .replace_all(&body, |c: &regex::Captures<'_>| format!("{}=\"{}\"", &c[1], action_urls(&c[2])))
        .into_owned()
}

/// `body` without the tags of its `section.reading-text`; every other section stays.
fn without_reading_text(body: &str) -> String {
    let Some(open) = body.find(r#"<section class="reading-text""#) else {
        return body.to_string();
    };
    let mut depth = 0;
    let mut start = None;
    for tag in Regex::new(r"<section\b[^>]*>|</section>").unwrap().find_iter(&body[open..]) {
        let start = *start.get_or_insert(tag.end());
        depth += if tag.as_str() == "</section>" { -1 } else { 1 };
        if depth == 0 {
            let after = &body[open + tag.end()..];
            return format!("{}{}{after}", &body[..open], &body[open + start..open + tag.start()]);
        }
    }
    panic!("the reading text is not closed");
}

#[test]
fn only_the_reading_text_s_own_tags_are_written_out() {
    let body = r#"<section>a</section><section class="reading-text" id="x"><div><section>b</section></div></section><section>c</section>"#;
    assert_eq!(
        normalised(body),
        "<section>a</section><div><section>b</section></div><section>c</section>"
    );
}

/// The URLs a Datastar expression requests, in order, or `submit` for a native submit.
fn action_urls(expression: &str) -> String {
    let expression = expression.replace("&quot;", "\"").replace("&amp;", "&");
    let url = Regex::new(r#"@get\(("(?:[^"\\]|\\.)*"|'[^']*')"#).unwrap();
    let urls: Vec<String> = url
        .captures_iter(&expression)
        .map(|c| {
            let literal = &c[1];
            if literal.starts_with('"') {
                serde_json::from_str::<String>(literal).unwrap()
            } else {
                literal
                    .trim_matches('\'')
                    .replace("%27", "'")
                    .replace("%60", "`")
                    .replace("%5C", "\\")
            }
        })
        .collect();
    if urls.is_empty() {
        "submit".into()
    } else {
        format!("get {}", urls.join(" "))
    }
}

fn router() -> (tempfile::TempDir, Router) {
    let dir = tempfile::TempDir::new().unwrap();
    let doc = ConfigDoc::parse(&std::fs::read_to_string(format!("{GOLDEN}/datei.toml")).unwrap()).unwrap();
    let (files, _) = datei_store_build_testing::fixture();
    build_model(dir.path(), "0001", &files, &doc);
    let state = tokio::runtime::Handle::current().block_on(async {
        build_readonly_state(dir.path(), "/datei".parse().unwrap(), &BTreeSet::new(), &Names::default())
            .await
            .unwrap()
    });
    let router = Router::new().nest("/datei", serve_router(Arc::new(state)));
    (dir, router)
}

#[tokio::test(flavor = "multi_thread")]
async fn the_fixture_answers_as_the_golden_crawl_but_for_the_listed_changes() {
    let (_dir, router) = tokio::task::block_in_place(router);
    let golden: Vec<Value> =
        serde_json::from_str(&std::fs::read_to_string(format!("{GOLDEN}/crawl.json")).unwrap()).unwrap();
    let mut differences = Vec::new();
    for record in &golden {
        let recorded = record["route"].as_str().unwrap();
        let route = moved(recorded);
        let mut request = Request::get(&route).header("accept-encoding", "identity");
        if record["datastar_request"].as_bool().unwrap() {
            request = request.header("datastar-request", "true");
        }
        let response = router.clone().oneshot(request.body(Body::empty()).unwrap()).await.unwrap();
        let status = response.status().as_u16();
        let headers = response.headers().clone();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let header = |name: &str| headers.get(name).map(|v| v.to_str().unwrap().to_string());

        if recorded == "/datei/" {
            assert_eq!(status, 404, "{route}: no overview at the base");
            continue;
        }
        let mut want_status = record["status"].as_u64().unwrap() as u16;
        // The Unknown project `FFFF` and paths of no project answer DaTEI's 404 with `no-store`.
        if want_status == 404 && !route.contains("/_static/") && !route.starts_with("/datei/0001") {
            assert_eq!(header("cache-control").as_deref(), Some("no-store"), "{route}");
        }
        if status != want_status {
            differences.push(format!("{route}: status {status}, recorded {want_status}"));
            want_status = status;
        }
        let _ = want_status;
        assert_eq!(header("content-encoding"), None, "{route}");

        for name in ["content-type", "datastar-selector", "datastar-mode", "location"] {
            let want = record["headers"].get(name).and_then(Value::as_str).map(str::to_string);
            if header(name) != want {
                differences.push(format!("{route}: {name} {:?}, recorded {want:?}", header(name)));
            }
        }
        let recorded_etag = record["headers"].get("etag").and_then(Value::as_str);
        let weak = route.contains("/theme.css");
        if recorded_etag.map(|t| if weak { format!("W/{t}") } else { t.to_string() }) != header("etag") {
            differences.push(format!("{route}: etag {:?}, recorded {recorded_etag:?}", header("etag")));
        }
        let cache = header("cache-control");
        let want_cache = record["headers"]
            .get("cache-control")
            .and_then(Value::as_str)
            .map(str::to_string);
        let theme_css = route.contains("/theme.css");
        let current_theme = theme_css && route.contains("?v=") && !route.ends_with("?v=0000");
        let want_cache = if theme_css && !current_theme {
            Some("no-cache".to_string())
        } else if status == 404 && !route.contains("/_static/") && !route.starts_with("/datei/0001") {
            Some("no-store".to_string())
        } else {
            want_cache
        };
        if cache != want_cache {
            differences.push(format!("{route}: cache-control {cache:?}, expected {want_cache:?}"));
        }
        if route.contains("/_static/") && status == 200 || route.ends_with("/logo.svg") {
            assert_eq!(header("x-content-type-options").as_deref(), Some("nosniff"), "{route}");
            assert_eq!(
                header("content-security-policy").as_deref(),
                Some("default-src 'none'; style-src 'unsafe-inline'; sandbox"),
                "{route}"
            );
        }
        assert_eq!(header("x-robots-tag"), None, "{route}: the fixture project is not hidden");
        // The painters' marks (`ir::nav_prepared`, U+0001 to U+0005) are filled before a page is
        // served.
        if header("content-type").is_some_and(|t| t.starts_with("text/html")) {
            assert!(
                !bytes.iter().any(|b| (1..=5).contains(b)),
                "{route}: a painter's mark is left in the page"
            );
        }

        match record.get("body").and_then(Value::as_str) {
            Some(body) => {
                let got = String::from_utf8(bytes.to_vec()).unwrap();
                let (want, got) = (normalised(body), normalised(&got));
                if want != got {
                    let at = want.bytes().zip(got.bytes()).take_while(|(a, b)| a == b).count();
                    let window =
                        |s: &str| s.get(at.saturating_sub(80)..(at + 160).min(s.len())).unwrap_or("").to_string();
                    differences.push(format!(
                        "{route}: body differs at {at}:\n  - {}\n  + {}",
                        window(&want),
                        window(&got)
                    ));
                }
            }
            None => {
                let digest = format!("{:x}", Sha256::digest(&bytes));
                if Some(digest.as_str()) != record["body_sha256"].as_str() {
                    differences.push(format!("{route}: body digest differs"));
                }
            }
        }
    }
    assert!(
        differences.is_empty(),
        "{} differences:\n{}",
        differences.len(),
        differences.join("\n")
    );
}
