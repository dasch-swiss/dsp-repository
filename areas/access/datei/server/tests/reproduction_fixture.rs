//! Two Rebuilds of the fixture through the fake port serve the same
//! responses over the fixture's route set, and every route of it serves
//! a page.

#![allow(clippy::disallowed_methods)]

use std::sync::Arc;

use axum::body::Body;
use axum::http::Request;
use datei_server::serve::reproduction::{compare, routes, DifferenceReport};
use tempfile::TempDir;
use tower::ServiceExt;

use crate::support::shortcode;

/// The fixture rebuilt from its `MemoryFiles` and published under `0001`.
fn rebuilt_bundle() -> TempDir {
    let dir = TempDir::new().expect("tempdir");
    datei_server_testing::fixture_model(dir.path(), "0001");
    dir
}

fn queries() -> Vec<String> {
    vec!["Hello".to_string(), "zzzz".to_string()]
}

#[tokio::test]
async fn two_rebuilds_serve_the_same_responses() {
    let (first, second) = (rebuilt_bundle(), rebuilt_bundle());
    let report = compare(first.path(), second.path(), "0001", &queries()).await.expect("compare");
    assert_eq!(report, DifferenceReport::default(), "{report}");
}

#[tokio::test]
async fn every_route_of_the_fixture_serves_a_page() {
    let bundle = rebuilt_bundle();
    let state = crate::support::state(bundle.path(), Default::default(), Default::default())
        .await
        .expect("state");
    let routes = routes(&state, &shortcode("0001"), &queries()).await.expect("routes");
    for route in [
        "/0001/main/chunk/2",
        "/0001/driven/chunk/0",
        "/0001/search?q=Hello",
        "/0001/index/persons/p1",
        "/0001/main/chunk/0?find.sort=title",
    ] {
        assert!(routes.contains(route), "{route} missing from {routes:?}");
    }
    let router = crate::support::mount(Arc::new(state));
    for route in &routes {
        let resp = router
            .clone()
            .oneshot(Request::get(route.as_str()).body(Body::empty()).unwrap())
            .await
            .expect("oneshot");
        assert_eq!(resp.status(), 200, "{route}");
        if route == "/0001/search?q=Hello" {
            let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.expect("body");
            assert!(
                String::from_utf8_lossy(&bytes).contains("build="),
                "the search names its hits by build"
            );
        }
    }
}
