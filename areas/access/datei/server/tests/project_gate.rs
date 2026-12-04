//! The project gate: a hidden project's answers all carry `X-Robots-Tag`, and its pages the
//! robots meta tag; a project not hidden carries neither; an Unknown project answers 404 with
//! `no-store` and neither, even when the hidden set names it. Names come from the port.

use datei_server_testing::Names;

use crate::support::{fixture_router, get};

const META: &str = r#"<meta name="robots" content="noindex, nofollow">"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_hidden_project_carries_the_robots_header_on_every_answer_and_the_meta_tag_on_its_pages() {
    let (_dir, router) = fixture_router(&["0001", "0002"], &["0001", "0003"], Names::default()).await;
    for (uri, status) in [
        ("/datei/0001", 200),
        ("/datei/0001/main/chunk/0", 200),
        ("/datei/0001/search?q=Hello", 200),
        ("/datei/0001/search/popover?q=Hello", 200),
        ("/datei/0001/index/persons", 200),
        ("/datei/0001/theme.css", 200),
        ("/datei/0001/logo.svg", 404),
        ("/datei/0001/", 404),
        ("/datei/0001/main/chunk/99", 404),
        ("/datei/0001/a/b/c/d/e", 404),
    ] {
        let (got, headers, body) = get(&router, uri).await;
        assert_eq!(got, status, "{uri}");
        assert_eq!(
            headers.get("x-robots-tag").map(|v| v.to_str().unwrap()),
            Some("noindex, nofollow"),
            "{uri}"
        );
        let body = String::from_utf8(body).unwrap();
        if headers
            .get("content-type")
            .is_some_and(|v| v.to_str().unwrap().starts_with("text/html"))
            && body.starts_with("<!DOCTYPE")
        {
            assert!(
                body.contains(META),
                "{uri}: a hidden project's page carries the robots meta tag"
            );
        }
    }
    for uri in [
        "/datei/0002",
        "/datei/0002/main/chunk/0",
        "/datei/0002/search/popover?q=Hello",
        "/datei/0002/nope",
    ] {
        let (_, headers, body) = get(&router, uri).await;
        assert!(headers.get("x-robots-tag").is_none(), "{uri}");
        assert!(!String::from_utf8(body).unwrap().contains(META), "{uri}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unknown_project_answers_404_with_no_store_and_no_robots_header_even_when_hidden() {
    let (_dir, router) = fixture_router(&["0001"], &["0003"], Names::default()).await;
    for uri in [
        "/datei/0003",
        "/datei/0003/main/chunk/0",
        "/datei/0003/theme.css",
        "/datei/ffff",
        "/datei/nope",
    ] {
        let (status, headers, _) = get(&router, uri).await;
        assert_eq!(status, 404, "{uri}");
        assert_eq!(
            headers.get("cache-control").map(|v| v.to_str().unwrap()),
            Some("no-store"),
            "{uri}"
        );
        assert!(headers.get("x-robots-tag").is_none(), "{uri}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_base_serves_no_overview() {
    let (_dir, router) = fixture_router(&["0001"], &[], Names::default()).await;
    for uri in [
        "/datei/",
        "/datei/style.css",
        "/datei/datastar.js",
        "/datei/fonts/jost-regular.woff2",
    ] {
        assert_eq!(get(&router, uri).await.0, 404, "{uri}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_project_is_shown_under_the_name_the_port_gives_else_its_shortcode() {
    let (_dir, router) = fixture_router(&["0001", "0002"], &[], Names::with("0001", "Gottfried Keller")).await;
    let named = String::from_utf8(get(&router, "/datei/0001/main/chunk/0").await.2).unwrap();
    assert!(named.contains("Gottfried Keller"), "the page names the project");
    let unnamed = String::from_utf8(get(&router, "/datei/0002/main/chunk/0").await.2).unwrap();
    assert!(unnamed.contains(">0002<"), "a project without a name shows its Shortcode");
}
