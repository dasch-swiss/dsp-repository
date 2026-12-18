//! A router over fixture models nested at `/datei`, a request helper, and the helpers the moved
//! renderer and presenter tests share.

pub mod cross_links;
pub mod dom_compare;
pub mod follow;
pub mod presenter;
pub mod render;

use std::collections::BTreeSet;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{HeaderMap, Request};
use axum::Router;
use datei_server::serve::{build_readonly_state, serve_router};
use datei_server_testing::{fixture_model, Names};
pub use datei_store_build_testing::support::{default_render, seed_default_with_main_text_slot, slug, Shown};
pub use presenter::{
    mark_all_published, mark_published, mount, publish, publish_all, set_published_views, shortcode, state,
};
use tower::ServiceExt;

/// The realisation `spelling`, whose project level is `norm`.
pub const SPELLING_REALISATION: &str =
    r#"{"name":"spelling","places":[{"element":"w","attribute":"norm"}],"level":"norm"}"#;

/// The realisations the JSON `objects` declare.
pub fn realisations(objects: &[&str]) -> Vec<datei_store_build::config::realisation::Realisation> {
    serde_json::from_str(&format!("[{}]", objects.join(","))).expect("realisations")
}

/// The fixture's model under each of `models`, served at `/datei` with `hidden` hidden.
pub async fn fixture_router(models: &[&str], hidden: &[&str], names: Names) -> (tempfile::TempDir, Router) {
    let dir = tempfile::TempDir::new().unwrap();
    for sc in models {
        fixture_model(dir.path(), sc);
    }
    router_over(dir, hidden, names).await
}

/// The models in `dir` served at `/datei` with `hidden` hidden.
pub async fn router_over(dir: tempfile::TempDir, hidden: &[&str], names: Names) -> (tempfile::TempDir, Router) {
    let hidden: BTreeSet<_> = hidden.iter().map(|sc| shortcode(sc)).collect();
    let state = build_readonly_state(dir.path(), "/datei".parse().unwrap(), &hidden, &names)
        .await
        .unwrap();
    (dir, Router::new().nest("/datei", serve_router(Arc::new(state))))
}

/// What `router` answers for `uri`: status, headers, body.
pub async fn get(router: &Router, uri: &str) -> (u16, HeaderMap, Vec<u8>) {
    let response = router
        .clone()
        .oneshot(Request::get(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let (status, headers) = (response.status().as_u16(), response.headers().clone());
    let body = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap().to_vec();
    (status, headers, body)
}

/// `html` without the unit navigation's arrow-key bindings (`data-on:keydown__window`), for
/// tests of the navigation's other markup; `unit_nav` tests the bindings.
pub fn without_step_keys(html: &str) -> String {
    const ATTR: &str = r#" data-on:keydown__window=""#;
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(at) = rest.find(ATTR) {
        out.push_str(&rest[..at]);
        let value = &rest[at + ATTR.len()..];
        rest = &value[value.find('"').expect("attribute end") + 1..];
    }
    out.push_str(rest);
    out
}
