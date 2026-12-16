//! Every route that changes state is `POST`: the root's `Sec-Fetch-Site` control exempts `GET` and
//! `HEAD` by necessity, because a navigation from anywhere is a `GET`, so a `GET` that changes
//! state is a `GET` nothing protects. Rust cannot check the converse (a `MethodRouter` cannot be
//! asked which methods it serves), so the assertions live with the handlers.
//!
//! The deposit host serves two apps, the editor and the VRE bridge, so the editor's pages are under
//! its base, [`deposit_shell::apps::EDITOR`]; only `/` and `/api/v1/approved-records` stay at the
//! root. The host is an origin of its own: a shared origin would defeat the `Sec-Fetch-Site`
//! CSRF control. See `docs/src/editor/routing.md`.

use axum::routing::MethodRouter;
use deposit_shell::apps::editor_path;
use shared_rate_limit::RightmostXffKeyExtractor;

use crate::shell::EditorState;

/// Per-IP budget for `GET /api/v1/approved-records`.
///
/// Sized for a CI poller checking in every few minutes, not a browser beacon
/// firing on every page: a low sustained rate with a small burst to absorb a
/// poller's retry without opening the door to a scrape of the whole table on
/// a tight loop.
const APPROVED_RECORDS_BURST: u32 = 5;
const APPROVED_RECORDS_REPLENISH_SECS: u64 = 30;

/// A per-IP rate limit keyed by [`RightmostXffKeyExtractor`].
///
/// A macro rather than a function because the layer's type parameters come from
/// the `governor` crate, which `tower_governor` re-exports only in part — naming
/// the return type would mean a direct dependency on `governor` for a
/// signature.
///
/// `replenish_secs` is the interval at which one unit of the burst comes back,
/// so the sustained rate is `1 / replenish_secs` per second per IP.
macro_rules! per_ip_limit {
    ($replenish_secs:expr, $burst:expr, $what:literal) => {{
        use tower_governor::governor::GovernorConfigBuilder;
        use tower_governor::GovernorLayer;

        let config = GovernorConfigBuilder::default()
            .per_second($replenish_secs)
            .burst_size($burst)
            .key_extractor(RightmostXffKeyExtractor)
            .finish()
            .expect(concat!($what, " GovernorConfig should build from its constants"));
        GovernorLayer { config: std::sync::Arc::new(config) }
    }};
}

pub(crate) type Route = (&'static str, MethodRouter<EditorState>);

/// The editor's routes, declared once. [`crate::Editor::router`] folds them, and [`route_paths`]
/// hands their paths to the root's page-URL normalizer, so a route declared here is labelled with
/// its own template. The root's untraced `/healthz` and `/telemetry/collect` are not, and render no
/// page.
pub(crate) fn routes() -> Vec<Route> {
    use axum::routing::{get, post};

    vec![
        // The service root. The shell's header links here from every page, so without it the
        // 404 page's own header is another 404.
        ("/", get(crate::shell::root)),
        // The base itself names no page; it opens the project list, which answers anyone signed
        // out or without a right itself.
        (editor_path!(""), get(crate::shell::editor_home)),
        (editor_path!("/"), get(crate::shell::editor_home)),
        // Public and unauthenticated on purpose — `crate::handlers::approved::list` takes no
        // `Authenticated`/`Rdu` extractor, which is what "public" looks like from a handler
        // signature. Traced, unlike `/telemetry/collect`: this is the one thing a CI poller
        // actually needs a span for.
        (
            "/api/v1/approved-records",
            get(crate::handlers::approved::list).layer(per_ip_limit!(
                APPROVED_RECORDS_REPLENISH_SECS,
                APPROVED_RECORDS_BURST,
                "approved records"
            )),
        ),
        // --- Authenticated routes ---
        // Every handler below takes `Authenticated`, which is what performs the
        // check: a handler that omits it is public, visibly, in its signature.
        // They take [`crate::handlers::auth`]'s pair.
        (editor_path!("/projects"), get(crate::handlers::projects::list)),
        (editor_path!("/states"), get(crate::handlers::projects::states)),
        // A redirect to the first section. Sections are real URLs rather than
        // fragment swaps, so the form is bookmarkable and Back-friendly.
        (editor_path!("/projects/{shortcode}"), get(crate::handlers::projects::detail)),
        // The form. One URL for the section and the save, so a rejected save
        // re-renders at a path that still answers `GET`.
        (
            editor_path!("/projects/{shortcode}/sections/{section}"),
            get(crate::handlers::sections::show).post(crate::handlers::sections::act),
        ),
        // The agent pickers' type-ahead: a fragment, so a `GET` that never writes.
        (
            editor_path!("/projects/{shortcode}/sections/{section}/agents"),
            get(crate::handlers::sections::agent_search),
        ),
        (
            editor_path!("/projects/{shortcode}/sections/{section}/vocabulary"),
            get(crate::handlers::sections::vocabulary_search),
        ),
        // Adding and removing a row of a repeatable field. Under the section's
        // own URL, and handled by the same module, so a row action resolves
        // through one `context()` — the audience gate, the lock check and the
        // shortcode fold are the section's rather than a second copy of the rule
        // that decides who may write what.
        (
            editor_path!("/projects/{shortcode}/sections/{section}/fields/{field}/add"),
            post(crate::handlers::sections::add_row),
        ),
        (
            editor_path!("/projects/{shortcode}/sections/{section}/fields/{field}/{key}/remove"),
            post(crate::handlers::sections::remove_row),
        ),
        // The entity form: one person or organisation proposal. `{proposal}` is the
        // proposal's `entity_id`, the same value `pages::section` already links to — see
        // `entities.rs`'s module docs for why. One `GET`/`POST` pair, like the section
        // form's.
        (
            editor_path!("/projects/{shortcode}/entities/{proposal}"),
            get(crate::handlers::entities::show).post(crate::handlers::entities::act),
        ),
        // The affiliations picker's type-ahead: a fragment, so a `GET` that never writes.
        (
            editor_path!("/projects/{shortcode}/entities/{proposal}/agents"),
            get(crate::handlers::entities::agent_search),
        ),
        (
            editor_path!("/projects/{shortcode}/entities/{proposal}/fields/{field}/add"),
            post(crate::handlers::entities::add_row),
        ),
        (
            editor_path!("/projects/{shortcode}/entities/{proposal}/fields/{field}/{key}/remove"),
            post(crate::handlers::entities::remove_row),
        ),
        // --- RDU-only routes ---
        // `Rdu` composes `Authenticated`, so these are closed twice over: no
        // session redirects to login, and a depositor's session gets the 403
        // page. Each write shares a URL with the `GET` that renders its form, so
        // a rejected submission re-renders somewhere bookmarkable rather than on
        // a bare 405.
        //
        // The review surfaces carry claim, save and accept-all as an `intent`
        // pair on one `POST` URL per submission, for the same reason. The
        // in-place editor's row controls are the exception, as on the section
        // form: each posts its own `formaction`, and those URLs are POST-only.
        (editor_path!("/review"), get(crate::handlers::review::queue)),
        (
            editor_path!("/review/{shortcode}"),
            get(crate::handlers::review::show).post(crate::handlers::review::act),
        ),
        (
            editor_path!("/review/{shortcode}/fields/{field}/add"),
            post(crate::handlers::review::add_row),
        ),
        (
            editor_path!("/review/{shortcode}/fields/{field}/{key}/remove"),
            post(crate::handlers::review::remove_row),
        ),
        (editor_path!("/approved"), get(crate::handlers::approved::overview)),
        (
            editor_path!("/approved/{id}/discard"),
            get(crate::handlers::approved::discard_form).post(crate::handlers::approved::discard),
        ),
        // Matched before `/editor/projects/{shortcode}`: a static segment outranks a parameter.
        (
            editor_path!("/projects/new"),
            get(crate::handlers::projects::new_form).post(crate::handlers::projects::create),
        ),
        (
            editor_path!("/projects/{shortcode}/remove"),
            get(crate::handlers::projects::remove_form).post(crate::handlers::projects::remove),
        ),
    ]
}

/// The paths of the editor's routes, so the root can label a page view with its route's template
/// without seeing `EditorState`. A path may repeat.
pub fn route_paths() -> impl Iterator<Item = &'static str> {
    routes().into_iter().map(|(path, _)| path)
}

#[cfg(test)]
mod tests {
    use axum::http::StatusCode;
    use editor_ports::Group;
    use tower::ServiceExt;

    use super::*;
    use crate::fixtures::{a_session, a_user, body_string, get, post, test_app, test_state, with_cookie, SESSION};

    /// The editor's base, a `303` to the project list for anyone (no auth extractor).
    const TO_PROJECTS: &[&str] = &["/editor", "/editor/"];

    const OPEN_TO_STAFF: &[&str] = &[
        "/",
        "/editor",
        "/editor/",
        "/logout",
        "/login",
        "/login/code",
        "/login/google",
        "/login/google/callback",
        "/api/v1/approved-records",
    ];

    const GUARDED: &[(&str, &[&str])] = &[
        ("/editor/projects", &["GET"]),
        ("/editor/states", &["GET"]),
        ("/editor/projects/{shortcode}", &["GET"]),
        ("/editor/projects/{shortcode}/sections/{section}", &["GET", "POST"]),
        ("/editor/projects/{shortcode}/sections/{section}/agents", &["GET"]),
        ("/editor/projects/{shortcode}/sections/{section}/vocabulary", &["GET"]),
        ("/editor/projects/{shortcode}/sections/{section}/fields/{field}/add", &["POST"]),
        (
            "/editor/projects/{shortcode}/sections/{section}/fields/{field}/{key}/remove",
            &["POST"],
        ),
        ("/editor/projects/{shortcode}/entities/{proposal}", &["GET", "POST"]),
        ("/editor/projects/{shortcode}/entities/{proposal}/agents", &["GET"]),
        ("/editor/projects/{shortcode}/entities/{proposal}/fields/{field}/add", &["POST"]),
        (
            "/editor/projects/{shortcode}/entities/{proposal}/fields/{field}/{key}/remove",
            &["POST"],
        ),
        ("/editor/review", &["GET"]),
        ("/editor/review/{shortcode}", &["GET", "POST"]),
        ("/editor/review/{shortcode}/fields/{field}/add", &["POST"]),
        ("/editor/review/{shortcode}/fields/{field}/{key}/remove", &["POST"]),
        ("/editor/approved", &["GET"]),
        ("/editor/approved/{id}/discard", &["GET", "POST"]),
        ("/editor/projects/new", &["GET", "POST"]),
        ("/editor/projects/{shortcode}/remove", &["GET", "POST"]),
    ];

    #[tokio::test]
    async fn test_every_editor_route_refuses_a_staff_session_with_the_403_page() {
        for path in route_paths() {
            assert!(
                OPEN_TO_STAFF.contains(&path) || GUARDED.iter().any(|(guarded, _)| *guarded == path),
                "{path} has no Staff expectation: add it to GUARDED or OPEN_TO_STAFF"
            );
        }

        let (state, _) = test_state("routes-staff").await;
        let staff = a_user(&state, "member@dasch.swiss", "A Member", Group::Staff, &["0801"]).await;
        let session = a_session(&state, staff.id).await;
        let app = test_app(&state);

        for (path, methods) in GUARDED {
            assert!(route_paths().any(|declared| declared == *path), "{path} is no longer a route");
            let uri = path
                .replace("{shortcode}", "0801")
                .replace("{section}", "overview")
                .replace("{proposal}", "person-001")
                .replace("{field}", "keywords")
                .replace("{key}", "0")
                .replace("{id}", &uuid::Uuid::new_v4().to_string());
            for method in ["GET", "POST"] {
                let request = match method {
                    "GET" => get(&uri),
                    _ => {
                        let mut request = post(&uri, "intent=save");
                        request.headers_mut().insert("datastar-request", "true".parse().unwrap());
                        request
                    }
                };
                let response = app
                    .clone()
                    .oneshot(with_cookie(request, SESSION, &session))
                    .await
                    .expect("the request should complete");
                if !methods.contains(&method) {
                    assert_eq!(
                        response.status(),
                        StatusCode::METHOD_NOT_ALLOWED,
                        "{method} {uri} is not listed"
                    );
                    continue;
                }
                assert_eq!(response.status(), StatusCode::FORBIDDEN, "{method} {uri}");
                let body = body_string(response).await;
                assert!(body.contains(deposit_shell::NOT_FOR_STAFF), "{method} {uri}: {body}");
                assert!(
                    body.contains(r#"<a href="/vre-bridge" class="text-primary-600"#),
                    "{method} {uri}: {body}"
                );
                assert!(!body.contains("/projects"), "{method} {uri}: {body}");
            }
        }

        for path in TO_PROJECTS {
            for cookie in [Some(session.as_str()), None] {
                let request = match cookie {
                    Some(session) => with_cookie(get(path), SESSION, session),
                    None => get(path),
                };
                let response = app.clone().oneshot(request).await.expect("the request should complete");
                assert_eq!(response.status(), StatusCode::SEE_OTHER, "{path}, session {cookie:?}");
                assert_eq!(
                    crate::fixtures::location(&response).as_deref(),
                    Some("/editor/projects"),
                    "{path}, session {cookie:?}"
                );
            }
        }
    }

    #[test]
    fn test_every_editor_route_but_the_root_ones_is_under_the_editor_base() {
        const AT_THE_ROOT: &[&str] = &["/", "/editor", "/api/v1/approved-records"];
        let base = format!("{}/", deposit_shell::apps::EDITOR);
        for path in route_paths() {
            assert!(
                AT_THE_ROOT.contains(&path) || path.starts_with(&base),
                "{path} is outside the editor's base"
            );
        }
    }

    #[tokio::test]
    async fn test_the_root_paths_of_the_editors_pages_are_no_editor_route() {
        let (state, _) = test_state("routes-root-paths").await;
        let app = test_app(&state);
        for path in ["/projects", "/states", "/review", "/approved", "/projects/0801"] {
            let response = app.clone().oneshot(get(path)).await.expect("the request should complete");
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
        }
    }
}
