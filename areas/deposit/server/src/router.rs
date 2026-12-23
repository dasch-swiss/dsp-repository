//! App router assembly, kept separate from `serve()` (which does I/O + global
//! setup) so the routing is unit-testable. What this module owns is the layer
//! order and the traced/untraced split: the editor's and identity's routers
//! arrive built, and their route tables live with them.
//!
//! The deposit host serves two apps, the editor and the VRE bridge, so the editor's
//! pages are under its base, `/editor` (`deposit_shell::apps::EDITOR`); `/`, sign-in
//! and the infrastructure routes stay at the root. The host is an origin of its
//! own: a shared origin would defeat the `Sec-Fetch-Site` CSRF control. See
//! `docs/src/editor/routing.md`.
//!
//! **Method discipline.** Every route that changes state is `POST`: the
//! `Sec-Fetch-Site` control exempts `GET` and `HEAD` by necessity, because a
//! navigation from anywhere is a `GET`, so a `GET` that changes state is a `GET`
//! nothing protects. Rust cannot check the converse — a `MethodRouter` cannot
//! be asked which methods it serves — so the assertions live with the
//! handlers.

use axum::extract::DefaultBodyLimit;
use axum::Router;

/// Request body cap on the traced routes. The largest committed project (29 KB of JSON)
/// form-encodes to about 40 KB as a whole and a request posts one section or one entity, so this
/// leaves headroom while replacing axum's 2 MiB default, now that the text inputs carry no
/// `maxlength`.
const MAX_REQUEST_BODY: usize = 256 * 1024;

/// The whole app: the traced router plus the routes that must stay untraced,
/// with the CSRF middleware and then the security headers wrapped around all of
/// them.
///
/// The traced/untraced split is positional — an Axum layer wraps only routes
/// declared before it — so it is invisible in the route table and silently
/// reversible by moving one line. `serve()` uses this function so the untraced
/// routes cannot drift from the ones the tests assemble.
///
/// [`crate::csrf::require_same_origin`] is applied **after every route**, so it
/// covers every route here including any added later. Putting it inside
/// `build_router` would leave `/telemetry/collect` unprotected. The security
/// headers, `Cache-Control: private, no-store` included, wrap it in turn, so
/// CSRF refusals carry them too.
pub(crate) fn build_app(
    identity: Router,
    editor: Router,
    bridge: Router,
    css_href: String,
    public_dir: &std::path::Path,
) -> Router {
    use axum::http::{header, HeaderValue, StatusCode};
    use axum::routing::get;
    use tower_http::set_header::SetResponseHeaderLayer;

    build_router(identity, editor, bridge, css_href, public_dir)
        // --- Untraced routes (declared AFTER build_router's .layer() calls) ---
        // A liveness probe every 30s would otherwise mint one span per probe
        // and bury the real traffic.
        .route("/healthz", get(|| async { StatusCode::OK }))
        .route("/version", get(|| async { deposit_shell::VERSION }))
        // The browser beacon: fire-and-forget, unauthenticated, and reachable
        // before login, so it is rate-limited per client IP. Untraced for the
        // same reason as /healthz — tracing it would attach a server span to
        // every page's telemetry upload. Shared with DPE via `shared-telemetry`;
        // "editor" names the OTel instrumentation scope (`editor.browser`).
        .route(
            "/telemetry/collect",
            shared_telemetry::collector::collect_route("editor", crate::page_url::normalize_page_url).layer({
                use tower_governor::governor::GovernorConfigBuilder;
                use tower_governor::GovernorLayer;

                let config = GovernorConfigBuilder::default()
                    .per_second(1)
                    .burst_size(10)
                    .key_extractor(shared_rate_limit::RightmostXffKeyExtractor)
                    .finish()
                    .expect("beacon GovernorConfig should build with valid defaults");
                GovernorLayer { config: std::sync::Arc::new(config) }
            }),
        )
        // --- CSRF: declare new routes above this line, never below the layers ---
        .layer(axum::middleware::from_fn(crate::csrf::require_same_origin))
        // --- Security headers: `docs/src/editor/routing.md#request-middleware` ---
        .layer(SetResponseHeaderLayer::overriding(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static("frame-ancestors 'none'"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            header::X_FRAME_OPTIONS,
            HeaderValue::from_static("DENY"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        ))
        // Every response but a static file, whatever its content type, so a new route is
        // covered without opting in.
        .layer(SetResponseHeaderLayer::overriding(
            header::CACHE_CONTROL,
            |response: &axum::response::Response| {
                let is_static_file = response.extensions().get::<StaticFile>().is_some();
                (!is_static_file).then(|| HeaderValue::from_static("private, no-store"))
            },
        ))
}

/// Marks a response as a file `ServeDir` found, the one kind the `no-store` layer leaves cacheable.
#[derive(Clone, Copy)]
struct StaticFile;

async fn mark_static_file(mut response: axum::response::Response) -> axum::response::Response {
    let status = response.status();
    if status.is_success() || status == axum::http::StatusCode::NOT_MODIFIED {
        response.extensions_mut().insert(StaticFile);
    }
    response
}

/// Assemble the traced app router: the editor's routes merged with identity's, the VRE
/// bridge's and the redirects into the editor's base ([`crate::legacy`]). Static assets are
/// served from `public_dir`, falling back to the app's 404.
///
/// Every route in `editor`, `identity` and `bridge` is wrapped by the body limit and the OTel
/// layers. Routes that must stay **untraced** — `/healthz` and the telemetry beacon — are added by
/// [`build_app`] after this returns, so they are outside the body limit too.
fn build_router(
    identity: Router,
    editor: Router,
    bridge: Router,
    css_href: String,
    public_dir: &std::path::Path,
) -> Router {
    use axum::routing::get;
    use axum_tracing_opentelemetry::middleware::{OtelAxumLayer, OtelInResponseLayer};
    use tower_http::services::ServeDir;

    let serve_dir = ServeDir::new(public_dir).not_found_service(get(crate::shell::not_found).with_state(css_href));
    let static_files = Router::new()
        .fallback_service(serve_dir)
        .layer(axum::middleware::map_response(mark_static_file));

    // --- Traced routes (declared BEFORE .layer()) ---
    editor
        .merge(identity)
        .merge(bridge)
        .merge(crate::legacy::router())
        // Static assets + 404 fallback.
        .fallback_service(static_files)
        // --- Body limit: enforced by the extractor that reads the body (`Form`) ---
        .layer(DefaultBodyLimit::max(MAX_REQUEST_BODY))
        // --- OTel layers ---
        // Axum layers wrap in reverse declaration order:
        // - OtelInResponseLayer (declared first) runs INNER — injects traceparent into response headers
        // - OtelAxumLayer (declared second) runs OUTER — creates the server span from the request
        .layer(OtelInResponseLayer)
        .layer(OtelAxumLayer::default())
        .layer(axum::middleware::from_fn(identity_web::keep_callback_query_out_of_spans))
}

#[cfg(test)]
#[path = "router_google_tests.rs"]
mod google_tests;

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::extract::Request;
    use axum::http::StatusCode;
    use identity_web::ISSUE_BURST;
    use tower::ServiceExt;

    use super::{build_app, build_router};
    use crate::test_support::{bridge_router, editor_router, identity_router, test_state, TestState, CSS_HREF};

    // Static assets come from a nonexistent dir: these tests target the
    // fallback and /healthz, never a real static file.
    const NO_PUBLIC_DIR: &str = "nonexistent-test-dir";

    fn app(state: TestState) -> axum::Router {
        build_app(
            identity_router(&state),
            editor_router(&state),
            bridge_router(&state),
            CSS_HREF.to_string(),
            NO_PUBLIC_DIR.as_ref(),
        )
    }

    fn traced(state: TestState) -> axum::Router {
        build_router(
            identity_router(&state),
            editor_router(&state),
            bridge_router(&state),
            CSS_HREF.to_string(),
            NO_PUBLIC_DIR.as_ref(),
        )
    }

    async fn status_of(app: axum::Router, uri: &str) -> StatusCode {
        let req = Request::builder().uri(uri).body(Body::empty()).unwrap();
        app.oneshot(req).await.unwrap().status()
    }

    #[tokio::test]
    async fn unknown_path_falls_back_to_not_found() {
        assert_eq!(
            status_of(app(test_state("router").await.0), "/no-such-page").await,
            StatusCode::NOT_FOUND
        );
    }

    #[tokio::test]
    async fn root_is_served_so_the_shell_header_is_not_a_dead_end() {
        // Every page's header links to `/`, so without this route the 404 page's
        // own header is another 404.
        let app = app(test_state("router").await.0);
        let response = app
            .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        assert_eq!(
            response
                .headers()
                .get(axum::http::header::LOCATION)
                .and_then(|v| v.to_str().ok()),
            Some("/login")
        );
    }

    #[tokio::test]
    async fn test_root_answers_each_role_through_the_live_session() {
        use identity_web::test_support::SESSION;

        use crate::test_support::{a_session, a_user, get, location, with_cookie};

        let (state, _) = test_state("router-root-roles").await;
        let app = app(state.clone());
        for (role, target) in [
            ("rdu", "/editor/projects"),
            ("depositor", "/editor/projects"),
            ("staff", "/vre-bridge"),
        ] {
            let id = a_user(&state, &format!("{role}@dasch.swiss"), "A Reader", role, &["0801"]).await;
            let session = a_session(&state, &id).await;
            let response = app.clone().oneshot(with_cookie(get("/"), SESSION, &session)).await.unwrap();
            assert_eq!(response.status(), StatusCode::SEE_OTHER, "{role}");
            assert_eq!(location(&response).as_deref(), Some(target), "{role}");
        }
    }

    #[tokio::test]
    async fn test_staff_live_session_is_refused_by_both_capabilities() {
        use identity_web::test_support::SESSION;

        use crate::test_support::{a_session, a_user, body_string, get, with_cookie};

        let (state, _) = test_state("router-staff").await;
        let app = app(state.clone());
        let id = a_user(&state, "member@dasch.swiss", "A Member", "staff", &["0801"]).await;
        let session = a_session(&state, &id).await;
        for uri in [
            "/editor/projects",
            "/editor/projects/0801",
            "/editor/review",
            "/editor/depositors",
        ] {
            let response = app.clone().oneshot(with_cookie(get(uri), SESSION, &session)).await.unwrap();
            assert_eq!(response.status(), StatusCode::FORBIDDEN, "{uri}");
            assert!(body_string(response).await.contains(deposit_shell::NOT_FOR_STAFF), "{uri}");
        }
    }

    #[tokio::test]
    async fn test_the_vre_bridge_page_is_staffs_through_the_live_session() {
        use identity_web::test_support::SESSION;

        use crate::test_support::{a_session, a_user, body_string, get, with_cookie};

        let (state, _) = test_state("router-bridge").await;
        let app = app(state.clone());
        for (role, status) in [
            ("staff", StatusCode::OK),
            ("rdu", StatusCode::OK),
            ("depositor", StatusCode::FORBIDDEN),
        ] {
            let id = a_user(&state, &format!("{role}@dasch.swiss"), "A Reader", role, &[]).await;
            let session = a_session(&state, &id).await;
            let response = app
                .clone()
                .oneshot(with_cookie(get("/vre-bridge"), SESSION, &session))
                .await
                .unwrap();
            assert_eq!(response.status(), status, "{role}");
            let body = body_string(response).await;
            assert!(body.contains("DaSCH VRE Bridge"), "{role}: {body}");
            if status == StatusCode::FORBIDDEN {
                assert!(body.contains(deposit_shell::STAFF_ONLY), "{role}: {body}");
            }
        }
    }

    #[tokio::test]
    async fn test_the_bridge_refresh_is_refused_cross_site_and_to_any_session_but_staff() {
        use identity_web::test_support::SESSION;

        use crate::test_support::{a_session, a_user, body_string, location, post, with_cookie};

        const REFRESH: &str = "/vre-bridge/projects/0803/refresh";
        let (state, _) = test_state("router-bridge-refresh").await;
        let app = app(state.clone());
        let staff = a_session(&state, &a_user(&state, "staff@dasch.swiss", "A Member", "staff", &[]).await).await;
        let depositor = a_session(
            &state,
            &a_user(&state, "dep@dasch.swiss", "A Depositor", "depositor", &[]).await,
        )
        .await;

        let mut cross_site = with_cookie(post(REFRESH, ""), SESSION, &staff);
        cross_site.headers_mut().insert("sec-fetch-site", "cross-site".parse().unwrap());
        let refused = app.clone().oneshot(cross_site).await.unwrap();
        assert_eq!(refused.status(), StatusCode::FORBIDDEN);
        assert!(
            !body_string(refused).await.contains("DaSCH VRE Bridge"),
            "refused before the bridge"
        );

        let signed_out = app.clone().oneshot(post(REFRESH, "")).await.unwrap();
        assert_eq!(signed_out.status(), StatusCode::SEE_OTHER);
        assert_eq!(location(&signed_out).as_deref(), Some("/login?next=/vre-bridge"));

        let response = app
            .clone()
            .oneshot(with_cookie(post(REFRESH, ""), SESSION, &depositor))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        assert!(body_string(response).await.contains(deposit_shell::STAFF_ONLY));

        // The test app's bridge is inactive: staff's refresh starts nothing and returns to its
        // page.
        let response = app
            .clone()
            .oneshot(with_cookie(post(REFRESH, ""), SESSION, &staff))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        assert_eq!(location(&response).as_deref(), Some("/vre-bridge"));
    }

    #[tokio::test]
    async fn test_an_override_is_refused_cross_site_and_an_inactive_bridge_returns_staff_to_its_page() {
        use identity_web::test_support::SESSION;

        use crate::test_support::{a_session, a_user, body_string, location, post, with_cookie};

        const OVERRIDES: &str = "/vre-bridge/overrides";
        const FORM: &str = "action=remove&shortcode=0803";
        let (state, _) = test_state("router-bridge-overrides").await;
        let app = app(state.clone());
        let staff = a_session(&state, &a_user(&state, "staff@dasch.swiss", "A Member", "staff", &[]).await).await;

        let mut cross_site = with_cookie(post(OVERRIDES, FORM), SESSION, &staff);
        cross_site.headers_mut().insert("sec-fetch-site", "cross-site".parse().unwrap());
        let refused = app.clone().oneshot(cross_site).await.unwrap();
        assert_eq!(refused.status(), StatusCode::FORBIDDEN);
        assert!(
            !body_string(refused).await.contains("DaSCH VRE Bridge"),
            "refused before the bridge"
        );

        // The test app's bridge is inactive with its overrides on.
        let response = app
            .clone()
            .oneshot(with_cookie(post(OVERRIDES, FORM), SESSION, &staff))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        assert_eq!(location(&response).as_deref(), Some("/vre-bridge"));
    }

    #[tokio::test]
    async fn test_a_bridge_refusal_logs_the_account_and_never_its_address() {
        use identity_web::test_support::SESSION;

        use crate::test_support::{a_session, a_user, get, with_cookie};

        const CANARY: &str = "canary-addr@example.invalid";
        let (state, _) = test_state("router-bridge-refusal").await;
        let app = app(state.clone());
        let id = a_user(&state, CANARY, "A Depositor", "depositor", &[]).await;
        let session = a_session(&state, &id).await;
        let (response, lines) =
            super::google_tests::captured(&app, with_cookie(get("/vre-bridge"), SESSION, &session)).await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        let refusal = lines
            .iter()
            .find(|line| line.contains("refused a VRE bridge page"))
            .unwrap_or_else(|| panic!("no refusal line: {lines:#?}"));
        assert!(refusal.contains(&format!("auth.subject={id}")), "{refusal}");
        assert!(refusal.contains("auth.groups=depositor"), "{refusal}");
        for line in &lines {
            assert!(!line.contains(CANARY), "the address reached a span or event: {line}");
        }
    }

    #[tokio::test]
    async fn test_the_vre_bridge_page_is_traced_under_its_normalised_route() {
        use identity_web::test_support::SESSION;

        use crate::test_support::{a_session, a_user, get, with_cookie};

        assert_eq!(crate::page_url::normalize_page_url("/vre-bridge?notice=x"), "/vre-bridge");
        let (state, _) = test_state("router-bridge-span").await;
        let app = app(state.clone());
        let id = a_user(&state, "member@dasch.swiss", "A Member", "staff", &[]).await;
        let session = a_session(&state, &id).await;
        let (response, lines) =
            super::google_tests::captured(&app, with_cookie(get("/vre-bridge"), SESSION, &session)).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert!(lines.iter().any(|line| line.contains("http.route=/vre-bridge")), "{lines:#?}");
    }

    #[tokio::test]
    async fn the_project_routes_are_closed_to_a_request_with_no_session() {
        // The guard is an extractor, so this is what "closed by default" looks
        // like from outside: no session, no page, and the destination is kept.
        let app = app(test_state("router").await.0);
        for (uri, expected) in [
            ("/editor/projects", "/login?next=/editor/projects"),
            ("/editor/projects/0801", "/login?next=/editor/projects/0801"),
        ] {
            let response = app
                .clone()
                .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::SEE_OTHER, "{uri}");
            assert_eq!(
                response
                    .headers()
                    .get(axum::http::header::LOCATION)
                    .and_then(|v| v.to_str().ok()),
                Some(expected),
                "{uri}"
            );
        }
    }

    #[tokio::test]
    async fn healthz_is_ok() {
        assert_eq!(status_of(app(test_state("router").await.0), "/healthz").await, StatusCode::OK);
    }

    #[tokio::test]
    async fn healthz_is_not_part_of_the_traced_router() {
        // Pinning the positional split: `/healthz` answers through `build_app`
        // but is absent from `build_router`, so moving its declaration above the
        // `.layer()` calls turns this 404 into a 200 and fails the test, instead
        // of silently minting a span per liveness probe.
        //
        // Asserted structurally rather than via the traceparent response header,
        // which only appears once the OTel subscriber is installed — `serve()`'s
        // job, not a unit test's.
        assert_eq!(
            status_of(traced(test_state("router").await.0), "/healthz").await,
            StatusCode::NOT_FOUND
        );
    }

    #[tokio::test]
    async fn version_answers_the_unstamped_build_to_a_request_with_no_session_and_is_not_stored() {
        use axum::http::header;

        use crate::test_support::{body_string, get};

        let response = app(test_state("router").await.0).oneshot(get("/version")).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "private, no-store");
        assert_eq!(response.headers()[header::CONTENT_TYPE], "text/plain; charset=utf-8");
        assert_eq!(body_string(response).await, "dev");
    }

    #[tokio::test]
    async fn version_is_not_part_of_the_traced_router() {
        assert_eq!(
            status_of(traced(test_state("router").await.0), "/version").await,
            StatusCode::NOT_FOUND
        );
    }

    /// A beacon request as Traefik delivers it. The `x-forwarded-for` header is
    /// not optional decoration: the rate limiter keys on it, and with neither an
    /// XFF header nor `ConnectInfo` the extractor cannot produce a key and
    /// `tower_governor` answers 500. In production Traefik always appends one.
    ///
    /// `sec-fetch-site` is not decoration either: the CSRF middleware wraps the
    /// beacon too, and `navigator.sendBeacon` to the page's own origin sends
    /// exactly this value.
    fn beacon_request(method: &str) -> Request<Body> {
        Request::builder()
            .method(method)
            .uri("/telemetry/collect")
            .header("x-forwarded-for", "203.0.113.7")
            .header("origin", "https://edit.dasch.swiss")
            .header("sec-fetch-site", "same-origin")
            .header("content-type", "application/json")
            .body(Body::from(r#"{"signals":[],"connection":null}"#))
            .unwrap()
    }

    #[tokio::test]
    async fn telemetry_beacon_is_wired_and_untraced() {
        // Same positional invariant as /healthz: the beacon must sit after the
        // OTel layers, or every page's telemetry upload mints a server span.
        let app = app(test_state("router").await.0);
        let status = app.oneshot(beacon_request("POST")).await.unwrap().status();
        assert_eq!(status, StatusCode::NO_CONTENT);

        // Absent from the traced router, so it cannot have drifted above the
        // `.layer()` calls. An unmatched POST lands on the `ServeDir` fallback's
        // not-found service, which is GET-only and so answers 405 rather than
        // 404 — the point is that it is not the beacon's 204.
        let traced = traced(test_state("router").await.0);
        let status = traced.oneshot(beacon_request("POST")).await.unwrap().status();
        assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
        assert_ne!(status, StatusCode::NO_CONTENT);
    }

    #[tokio::test]
    async fn telemetry_beacon_rejects_get() {
        // The beacon mutates nothing, but method discipline is the invariant the
        // no-state-change-on-GET rule rests on; a GET must not reach it.
        let app = app(test_state("router").await.0);
        let status = app.oneshot(beacon_request("GET")).await.unwrap().status();
        assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
    }

    #[tokio::test]
    async fn telemetry_beacon_is_rate_limited_per_ip() {
        // Burst is 10 at 1/s; the 11th back-to-back request from one IP must be
        // throttled. Without this the beacon is the one endpoint an anonymous
        // client can drive without limit.
        let app = app(test_state("router").await.0);
        let mut statuses = Vec::new();
        for _ in 0..12 {
            statuses.push(app.clone().oneshot(beacon_request("POST")).await.unwrap().status());
        }
        assert!(
            statuses.contains(&StatusCode::TOO_MANY_REQUESTS),
            "expected throttling within 12 requests, got {statuses:?}"
        );

        // A different IP has its own bucket, so one noisy client cannot deny the
        // endpoint to everyone else.
        let other = Request::builder()
            .method("POST")
            .uri("/telemetry/collect")
            .header("x-forwarded-for", "198.51.100.4")
            .header("origin", "https://edit.dasch.swiss")
            .header("sec-fetch-site", "same-origin")
            .header("content-type", "application/json")
            .body(Body::from(r#"{"signals":[],"connection":null}"#))
            .unwrap();
        assert_eq!(app.oneshot(other).await.unwrap().status(), StatusCode::NO_CONTENT);
    }

    #[tokio::test]
    async fn the_login_rate_limit_counts_submissions_and_not_page_loads() {
        // Pins both halves: the mechanism — `MethodRouter::merge` of a layered
        // `post(...)` into an unlayered `get(...)` — is invisible in the route
        // table and would silently start covering `GET` if someone replaced the
        // merge with a `.layer()` on the whole route, spending an office's shared
        // NAT budget on people reading the form.
        let (state, _) = test_state("rate-limit").await;
        let app = app(state);

        let mut form_loads = Vec::new();
        for _ in 0..(ISSUE_BURST + 10) {
            let request = Request::builder()
                .method("GET")
                .uri("/login")
                .header("x-forwarded-for", "198.51.100.77")
                .body(Body::empty())
                .unwrap();
            form_loads.push(app.clone().oneshot(request).await.unwrap().status());
        }
        assert!(
            !form_loads.contains(&StatusCode::TOO_MANY_REQUESTS),
            "reading the form must never be throttled, got {form_loads:?}"
        );

        let mut submissions = Vec::new();
        for _ in 0..(ISSUE_BURST + 5) {
            let request = Request::builder()
                .method("POST")
                .uri("/login")
                .header("x-forwarded-for", "198.51.100.77")
                .header("sec-fetch-site", "same-origin")
                .header("content-type", "application/x-www-form-urlencoded")
                .body(Body::from("email=nobody@example.test"))
                .unwrap();
            submissions.push(app.clone().oneshot(request).await.unwrap().status());
        }
        assert!(
            submissions.contains(&StatusCode::TOO_MANY_REQUESTS),
            "submitting must be throttled past the burst, got {submissions:?}"
        );

        // A different address has its own bucket, so one noisy client cannot
        // deny sign-in to everyone behind a different egress.
        let other = Request::builder()
            .method("POST")
            .uri("/login")
            .header("x-forwarded-for", "203.0.113.201")
            .header("sec-fetch-site", "same-origin")
            .header("content-type", "application/x-www-form-urlencoded")
            .body(Body::from("email=nobody@example.test"))
            .unwrap();
        assert_eq!(app.oneshot(other).await.unwrap().status(), StatusCode::SEE_OTHER);
    }

    fn login_post(forwarded_for: &str, body: String) -> Request<Body> {
        Request::builder()
            .method("POST")
            .uri("/login")
            .header("x-forwarded-for", forwarded_for)
            .header("sec-fetch-site", "same-origin")
            .header("content-type", "application/x-www-form-urlencoded")
            .body(Body::from(body))
            .unwrap()
    }

    #[tokio::test]
    async fn a_form_body_over_the_limit_is_refused_and_a_normal_one_is_not() {
        // The limit is enforced when `Form` reads the body, so this goes through
        // the whole `build_app` stack to show CSRF and the other layers do not
        // change the answer.
        let app = app(test_state("body-limit").await.0);

        let oversized = format!("email={}", "a".repeat(super::MAX_REQUEST_BODY + 1));
        let response = app.clone().oneshot(login_post("203.0.113.210", oversized)).await.unwrap();
        assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);

        let response = app
            .oneshot(login_post("203.0.113.211", "email=nobody@example.test".to_string()))
            .await
            .unwrap();
        assert_ne!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
    }

    #[tokio::test]
    async fn csrf_middleware_covers_the_untraced_routes_too() {
        // Pinning the CSRF layer around the beacon specifically: the beacon
        // is declared *after* the OTel layers, so a CSRF layer added inside
        // `build_router` would have left it — the only pre-auth POST in the app
        // — unprotected, with no test failing.
        let app = app(test_state("router").await.0);
        let unprotected = Request::builder()
            .method("POST")
            .uri("/telemetry/collect")
            .header("x-forwarded-for", "203.0.113.7")
            .header("content-type", "application/json")
            .body(Body::from(r#"{"signals":[],"connection":null}"#))
            .unwrap();
        assert_eq!(
            app.oneshot(unprotected).await.unwrap().status(),
            StatusCode::FORBIDDEN,
            "a POST with no Sec-Fetch-Site must be refused before it reaches the beacon"
        );
    }

    #[tokio::test]
    async fn every_response_forbids_framing_and_sniffing() {
        // A real public dir, so `/favicon.ico` reaches `ServeDir`.
        let public_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../editor/public");
        let state = test_state("router").await.0;
        let app = build_app(
            identity_router(&state),
            editor_router(&state),
            bridge_router(&state),
            CSS_HREF.to_string(),
            &public_dir,
        );
        // The 403 is CSRF's refusal: it fails if the headers move inside CSRF.
        for (method, uri, status) in [
            ("GET", "/login", StatusCode::OK),
            ("GET", "/", StatusCode::SEE_OTHER),
            ("GET", "/favicon.ico", StatusCode::OK),
            ("POST", "/login", StatusCode::FORBIDDEN),
        ] {
            let request = Request::builder().method(method).uri(uri).body(Body::empty()).unwrap();
            let response = app.clone().oneshot(request).await.unwrap();
            assert_eq!(response.status(), status, "{method} {uri}");
            let headers = response.headers();
            assert_eq!(headers["content-security-policy"], "frame-ancestors 'none'", "{method} {uri}");
            assert_eq!(headers["x-frame-options"], "DENY", "{method} {uri}");
            assert_eq!(headers["x-content-type-options"], "nosniff", "{method} {uri}");
        }
    }

    #[tokio::test]
    async fn pages_are_not_stored_and_static_assets_stay_cacheable() {
        use identity_web::test_support::SESSION;

        use crate::test_support::{a_session, a_user, get, with_cookie};

        let public_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../editor/public");
        let state = test_state("router").await.0;
        let user = a_user(&state, "rdu@example.test", "A Reviewer", "rdu", &[]).await;
        let session = a_session(&state, &user).await;
        let app = build_app(
            identity_router(&state),
            editor_router(&state),
            bridge_router(&state),
            CSS_HREF.to_string(),
            &public_dir,
        );

        // One page from each capability's router.
        for uri in ["/editor/projects", "/editor/depositors"] {
            let response = app.clone().oneshot(with_cookie(get(uri), SESSION, &session)).await.unwrap();
            assert_eq!(response.status(), StatusCode::OK, "{uri}");
            assert_eq!(response.headers()["cache-control"], "private, no-store", "{uri}");
        }
        // The 404 comes through the static-file service without being a file; the JSON shows the
        // rule does not depend on the content type; the 403 is CSRF's, so it fails if this layer
        // moves inside CSRF.
        for (request, status) in [
            (get("/no-such-page"), StatusCode::NOT_FOUND),
            (get("/api/v1/approved-records"), StatusCode::OK),
            (
                Request::builder().method("POST").uri("/login").body(Body::empty()).unwrap(),
                StatusCode::FORBIDDEN,
            ),
        ] {
            let uri = request.uri().clone();
            let response = app.clone().oneshot(request).await.unwrap();
            assert_eq!(response.status(), status, "{uri}");
            assert_eq!(response.headers()["cache-control"], "private, no-store", "{uri}");
        }

        // The hashed stylesheet is a build output, absent here; `ServeDir` serves it like these.
        for uri in ["/vendor/datastar.js", "/logo.svg"] {
            let response = app.clone().oneshot(get(uri)).await.unwrap();
            assert_eq!(response.status(), StatusCode::OK, "{uri}");
            assert!(response.headers().get("cache-control").is_none(), "{uri}");
        }
    }

    #[tokio::test]
    async fn healthz_stays_reachable_without_sec_fetch_site() {
        // The liveness probe is a GET from Traefik, which sends no
        // `Sec-Fetch-*`. A CSRF check that applied to GET would fail every
        // probe and take the service out of rotation.
        assert_eq!(status_of(app(test_state("router").await.0), "/healthz").await, StatusCode::OK);
    }
}
