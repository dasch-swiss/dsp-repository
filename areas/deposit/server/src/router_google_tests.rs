use std::sync::{Arc, Mutex};

use axum::http::StatusCode;
use identity_store::google::mock::MockIssuer;
use identity_web::test_support::{GOOGLE, SESSION};
use tower::ServiceExt;
use tracing_subscriber::layer::SubscriberExt;

use super::build_app;
use crate::test_support::{
    bridge_router, cookie_set, editor_router, get, identity, location, post, test_state, with_cookie, TestState,
    CSS_HREF,
};

const REDIRECT: &str = "http://127.0.0.1/login/google/callback";

async fn google_app(label: &str) -> (axum::Router, MockIssuer, TestState) {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let issuer = MockIssuer::start().await;
    let (state, _) = test_state(label).await;
    let identity = identity(&state)
        .with_google(issuer.adapter(REDIRECT, identity_store::google::RETRY_INTERVAL))
        .router();
    let app = build_app(
        identity,
        editor_router(&state),
        bridge_router(&state),
        CSS_HREF.to_string(),
        "nonexistent-test-dir".as_ref(),
    );
    (app, issuer, state)
}

async fn at_callback(app: &axum::Router) -> (String, String) {
    let started = app.clone().oneshot(post("/login/google", "")).await.unwrap();
    assert_eq!(started.status(), StatusCode::SEE_OTHER);
    let pre_auth = cookie_set(&started, GOOGLE).expect("start sets the pre-auth cookie");
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let at_google = client.get(location(&started).unwrap()).send().await.unwrap();
    let back = at_google.headers()["location"].to_str().unwrap().to_string();
    (pre_auth, back.strip_prefix("http://127.0.0.1").unwrap().to_string())
}

fn query_value(uri: &str, name: &str) -> String {
    reqwest::Url::parse(&format!("http://h{uri}"))
        .unwrap()
        .query_pairs()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.into_owned())
        .unwrap_or_else(|| panic!("{name} in {uri}"))
}

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<String>>>);

#[derive(Default)]
struct Text(String);

impl tracing::field::Visit for Text {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        self.0.push_str(&format!(" {}={value:?}", field.name()));
    }

    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        self.0.push_str(&format!(" {}={value}", field.name()));
    }
}

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Capture {
    fn on_new_span(
        &self,
        attrs: &tracing::span::Attributes<'_>,
        _: &tracing::Id,
        _: tracing_subscriber::layer::Context<'_, S>,
    ) {
        let mut text = Text(format!("span {}", attrs.metadata().name()));
        attrs.record(&mut text);
        self.0.lock().unwrap().push(text.0);
    }

    fn on_record(
        &self,
        _: &tracing::Id,
        values: &tracing::span::Record<'_>,
        _: tracing_subscriber::layer::Context<'_, S>,
    ) {
        let mut text = Text("record".to_string());
        values.record(&mut text);
        self.0.lock().unwrap().push(text.0);
    }

    fn on_event(&self, event: &tracing::Event<'_>, _: tracing_subscriber::layer::Context<'_, S>) {
        let mut text = Text(format!("event {}", event.metadata().target()));
        event.record(&mut text);
        self.0.lock().unwrap().push(text.0);
    }
}

pub(super) async fn captured(
    app: &axum::Router,
    request: axum::extract::Request,
) -> (axum::response::Response, Vec<String>) {
    let capture = Capture::default();
    let _guard = tracing::subscriber::set_default(tracing_subscriber::registry().with(capture.clone()));
    let response = app.clone().oneshot(request).await.unwrap();
    let lines = capture.0.lock().unwrap().clone();
    (response, lines)
}

#[tokio::test]
async fn test_google_callback_through_build_app_signs_in() {
    let (app, _issuer, state) = google_app("google-build-app").await;
    let (pre_auth, uri) = at_callback(&app).await;

    let response = app.clone().oneshot(with_cookie(get(&uri), GOOGLE, &pre_auth)).await.unwrap();

    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_eq!(location(&response).as_deref(), Some("/"));
    let session = cookie_set(&response, SESSION).expect("a session cookie");
    assert!(!session.is_empty());
    let user = identity_store::test_support::find_user_by_email(&state.identity.store, "ada@dasch.swiss")
        .await
        .expect("the Staff account");
    assert_eq!(user.groups, ["staff"]);
}

#[tokio::test]
async fn test_google_callback_span_carries_neither_code_nor_state() {
    let (app, _issuer, _state) = google_app("google-span").await;
    let (pre_auth, uri) = at_callback(&app).await;
    let (code, state) = (query_value(&uri, "code"), query_value(&uri, "state"));

    let (response, lines) = captured(&app, with_cookie(get(&uri), GOOGLE, &pre_auth)).await;

    assert_eq!(response.status(), StatusCode::SEE_OTHER, "{lines:#?}");
    let server_span = lines
        .iter()
        .find(|line| line.starts_with("span HTTP request"))
        .unwrap_or_else(|| panic!("no server span: {lines:#?}"));
    assert!(server_span.contains("url.path=/login/google/callback"), "{server_span}");
    assert!(
        lines.iter().any(|line| line.contains("http.route=/login/google/callback")),
        "{lines:#?}"
    );
    for line in &lines {
        for field in ["url.query", "url.full", "http.target"] {
            assert!(!line.contains(field), "{field}: {line}");
        }
        assert!(!line.contains(&code), "the code reached a span or event: {line}");
        assert!(!line.contains(&state), "the state reached a span or event: {line}");
    }
}

#[tokio::test]
async fn test_url_query_on_another_route_is_still_recorded() {
    let (app, _issuer, _state) = google_app("google-span-other").await;

    let (response, lines) = captured(&app, get("/login?next=/editor/projects")).await;

    assert_eq!(response.status(), StatusCode::OK);
    assert!(
        lines
            .iter()
            .any(|line| line.starts_with("span HTTP request") && line.contains("url.query=next=/editor/projects")),
        "{lines:#?}"
    );
}
