//! The editor's and identity's page paths at the root, without the `/editor` base, answer
//! `308 Permanent Redirect` to the same path under the base, query string included, so a bookmark,
//! a stale tab's Datastar `POST` and a sign-in's carried `next` that name one land. Temporary: this
//! module and its merge in [`crate::router`] are to be removed (`areas/deposit/ADR-0004`).
//!
//! Each redirected base matches as itself and with a non-empty remainder (`X` and `X/{*rest}`), on
//! every method, so `/projectsfoo` and `/projects/` stay the area's 404. The `Location` is the
//! request's path and query as received, never decoded, behind the base: it always starts
//! `/editor/`, so no input makes it protocol-relative. Browsers cache a 308; `build_app`'s
//! `Cache-Control: private, no-store` covers these responses and keeps a cached redirect from
//! outliving its removal. The routes stay out of the page-URL normalizer: a redirected path's
//! beacon is labelled `other`.
//!
//! No `fallback` here: merging two routers that both set one panics.

use axum::http::Uri;
use axum::response::Redirect;
use axum::routing::any;
use axum::Router;
use deposit_shell::apps::EDITOR;

/// The editor's and identity's page bases at the root, without the editor's base.
const REDIRECTED_BASES: [&str; 5] = ["/projects", "/states", "/review", "/approved", "/depositors"];

/// The redirects, merged with the capabilities' routers in `build_router`.
pub(crate) fn router() -> Router {
    REDIRECTED_BASES.into_iter().fold(Router::new(), |router, base| {
        router
            .route(base, any(to_the_editor_base))
            .route(&format!("{base}/{{*rest}}"), any(to_the_editor_base))
    })
}

async fn to_the_editor_base(uri: Uri) -> Redirect {
    let old = uri
        .path_and_query()
        .map_or(uri.path(), |path_and_query| path_and_query.as_str());
    Redirect::permanent(&format!("{EDITOR}{old}"))
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::{header, Request, Response, StatusCode};
    use identity_web::test_support::SESSION;
    use tower::ServiceExt;

    use super::REDIRECTED_BASES;
    use crate::test_support::{a_session, a_user, body_string, get, location, post, test_app, test_state, with_cookie};

    const SECTION: &str = "/projects/0801/sections/basic";

    fn assert_redirects(response: &Response<Body>, to: &str, what: &str) {
        assert_eq!(response.status(), StatusCode::PERMANENT_REDIRECT, "{what}");
        assert_eq!(location(response).as_deref(), Some(to), "{what}");
    }

    #[tokio::test]
    async fn test_every_redirected_base_answers_308_with_the_path_and_query_as_received() {
        let app = test_app(&test_state("legacy-bases").await.0);
        for base in REDIRECTED_BASES {
            for old in [base.to_owned(), format!("{base}/a/b?c=d%20e&f=%2F")] {
                let response = app.clone().oneshot(get(&old)).await.unwrap();
                assert_redirects(&response, &format!("/editor{old}"), &old);
            }
        }
    }

    #[tokio::test]
    async fn test_a_same_origin_post_is_redirected_with_its_method_kept() {
        let app = test_app(&test_state("legacy-post").await.0);
        let response = app.oneshot(post(SECTION, "a=b")).await.unwrap();
        assert_redirects(&response, &format!("/editor{SECTION}"), "POST");
    }

    #[tokio::test]
    async fn test_a_cross_site_post_gets_the_csrf_refusal_and_no_redirect() {
        let app = test_app(&test_state("legacy-csrf").await.0);
        let mut request = post(SECTION, "a=b");
        request.headers_mut().insert("sec-fetch-site", "cross-site".parse().unwrap());
        let response = app.oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        assert_eq!(location(&response), None);
    }

    #[tokio::test]
    async fn test_head_is_redirected_and_a_near_miss_is_the_areas_404() {
        let app = test_app(&test_state("legacy-near-miss").await.0);
        let head = Request::builder().method("HEAD").uri("/review").body(Body::empty()).unwrap();
        assert_redirects(&app.clone().oneshot(head).await.unwrap(), "/editor/review", "HEAD");
        // `GET`: an unrouted non-`GET` reaches the static-file fallback, which answers 405.
        for path in ["/projectsfoo", "/projects/", "/editor/nope"] {
            let response = app.clone().oneshot(get(path)).await.unwrap();
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
            assert_eq!(location(&response), None, "{path}");
        }
    }

    #[tokio::test]
    async fn test_the_routes_at_the_root_and_under_the_bridge_are_not_redirected() {
        let public_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../editor/public");
        let state = test_state("legacy-untouched").await.0;
        let app = crate::router::build_app(
            crate::test_support::identity_router(&state),
            crate::test_support::editor_router(&state),
            crate::test_support::bridge_router(&state),
            crate::test_support::CSS_HREF.to_string(),
            &public_dir,
        );
        for (method, path, status) in [
            ("GET", "/vre-bridge", StatusCode::SEE_OTHER),
            ("GET", "/vre-bridge/history", StatusCode::SEE_OTHER),
            ("GET", "/api/v1/approved-records", StatusCode::OK),
            ("GET", "/login", StatusCode::OK),
            ("POST", "/logout", StatusCode::SEE_OTHER),
            ("GET", "/telemetry/collect", StatusCode::METHOD_NOT_ALLOWED),
            ("GET", "/vendor/datastar.js", StatusCode::OK),
            ("GET", "/healthz", StatusCode::OK),
            ("GET", "/", StatusCode::SEE_OTHER),
        ] {
            let request = Request::builder()
                .method(method)
                .uri(path)
                .header("x-forwarded-for", "203.0.113.7")
                .header("sec-fetch-site", "same-origin")
                .body(Body::empty())
                .unwrap();
            let response = app.clone().oneshot(request).await.unwrap();
            assert_eq!(response.status(), status, "{method} {path}");
            assert!(
                !location(&response).is_some_and(|to| to.starts_with("/editor")),
                "{method} {path}"
            );
        }
        // The stylesheet is a build output that may be absent; whatever answers, it is no redirect.
        let response = app.oneshot(get("/assets/app.css")).await.unwrap();
        assert_ne!(response.status(), StatusCode::PERMANENT_REDIRECT);
    }

    #[test]
    fn test_a_redirected_path_is_labelled_as_an_unknown_one() {
        assert_eq!(crate::page_url::normalize_page_url("/projects/0801"), "other");
    }

    #[tokio::test]
    async fn test_the_redirect_is_never_stored() {
        let app = test_app(&test_state("legacy-no-store").await.0);
        let response = app.oneshot(get("/projects")).await.unwrap();
        assert_eq!(response.status(), StatusCode::PERMANENT_REDIRECT);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "private, no-store");
    }

    #[tokio::test]
    async fn test_each_viewer_following_the_redirect_lands_where_the_path_under_the_base_sends_it() {
        let (state, _) = test_state("legacy-follow").await;
        let app = test_app(&state);

        let signed_out = app.clone().oneshot(get("/projects/0801")).await.unwrap();
        assert_redirects(&signed_out, "/editor/projects/0801", "signed out");
        let followed = app.clone().oneshot(get("/editor/projects/0801")).await.unwrap();
        assert_eq!(followed.status(), StatusCode::SEE_OTHER);
        assert_eq!(location(&followed).as_deref(), Some("/login?next=/editor/projects/0801"));

        for (group, old, home) in [
            ("staff", "/projects/0801", deposit_shell::view::Home::BRIDGE),
            ("depositor", "/review", deposit_shell::view::Home::PROJECTS),
        ] {
            let session = a_session(
                &state,
                &a_user(&state, &format!("{group}@dasch.swiss"), "A Reader", group, &[]).await,
            )
            .await;
            let redirect = app.clone().oneshot(with_cookie(get(old), SESSION, &session)).await.unwrap();
            let new = location(&redirect).expect("a redirect");
            assert_redirects(&redirect, &format!("/editor{old}"), group);
            let response = app.clone().oneshot(with_cookie(get(&new), SESSION, &session)).await.unwrap();
            assert_eq!(response.status(), StatusCode::FORBIDDEN, "{group}");
            let body = body_string(response).await;
            assert!(body.contains(home.label), "{group}: {body}");
            assert!(body.contains(&format!(r#"href="{}""#, home.href)), "{group}: {body}");
        }
    }
}
