//! Every route that changes state is `POST`: the root's `Sec-Fetch-Site` control exempts `GET`.

use axum::routing::MethodRouter;
use deposit_shell::apps::editor_path;
use shared_rate_limit::RightmostXffKeyExtractor;

use crate::shell::IdentityState;

/// Per-IP budget for `POST /login`, the endpoint that sends mail.
///
/// Deliberately generous: DaSCH staff and a depositing project team can share
/// one NAT address, so a tight bucket denies sign-in to a whole office. This is
/// not the control that protects the relay quota (the global daily cap is) or
/// bounds guessing (the per-account counter is); what it stops is one host
/// driving the endpoint flat out.
pub const ISSUE_BURST: u32 = 20;
const ISSUE_REPLENISH_SECS: u64 = 30;

/// Per-IP budget for `POST /login/code`. Higher than the issue budget: entering
/// a code is a thing a legitimate user does repeatedly and a thing that sends no
/// mail.
const VERIFY_BURST: u32 = 30;
const VERIFY_REPLENISH_SECS: u64 = 5;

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

pub(crate) type Route = (&'static str, MethodRouter<IdentityState>);

/// Declared once: [`crate::Identity::router`] folds them, and [`route_paths`] hands their paths
/// to the root's page-URL normalizer.
pub(crate) fn routes(google: bool) -> Vec<Route> {
    use axum::routing::{get, post};

    use crate::handlers::{depositors, google as google_handlers, login};

    let mut routes = vec![
        // The two login endpoints. The rate limit is on the POST alone, merged
        // in rather than layered over the whole route: a limit that counted page
        // loads would spend an office's budget on people reading the form.
        (
            "/login",
            get(login::login_form).merge(post(login::login_submit).layer(per_ip_limit!(
                ISSUE_REPLENISH_SECS,
                ISSUE_BURST,
                "login"
            ))),
        ),
        (
            "/login/code",
            get(login::code_form).merge(post(login::code_submit).layer(per_ip_limit!(
                VERIFY_REPLENISH_SECS,
                VERIFY_BURST,
                "code"
            ))),
        ),
        // Not rate-limited: signing out costs nothing and refusing it would
        // strand a user in a session they asked to end.
        ("/logout", post(login::logout)),
        // --- RDU-only routes ---
        // Every handler below takes identity's `Rdu`, which composes `Authenticated`: no session
        // redirects to login, and a depositor's session gets the 403 page. Each write shares a
        // URL with the `GET` that renders its form, so a rejected submission re-renders somewhere
        // bookmarkable rather than on a bare 405.
        (editor_path!("/depositors"), get(depositors::list).post(depositors::create)),
        (editor_path!("/depositors/new"), get(depositors::create_form)),
        (
            editor_path!("/depositors/{id}/edit"),
            get(depositors::edit_form).post(depositors::update),
        ),
        (
            editor_path!("/depositors/{id}/remove"),
            get(depositors::remove_form).post(depositors::remove),
        ),
    ];
    if google {
        routes.extend([
            (
                "/login/google",
                get(google_handlers::start_form).merge(post(google_handlers::start).layer(per_ip_limit!(
                    ISSUE_REPLENISH_SECS,
                    ISSUE_BURST,
                    "google start"
                ))),
            ),
            (
                crate::handlers::google::CALLBACK_PATH,
                get(google_handlers::callback).layer(per_ip_limit!(
                    VERIFY_REPLENISH_SECS,
                    VERIFY_BURST,
                    "google callback"
                )),
            ),
        ]);
    }
    routes
}

/// The paths of identity's routes, so the root can label a page view with its route's template
/// without seeing `IdentityState`. A path may repeat.
pub fn route_paths() -> impl Iterator<Item = &'static str> {
    routes(true).into_iter().map(|(path, _)| path)
}

#[cfg(test)]
mod tests {
    use axum::http::StatusCode;
    use identity_core::records::Group;
    use tower::ServiceExt;

    use super::*;
    use crate::fixtures::{a_session, a_user, body_string, get, post, test_app, test_state, with_cookie};

    const OPEN_TO_STAFF: &[&str] = &[
        "/",
        "/logout",
        "/login",
        "/login/code",
        "/login/google",
        "/login/google/callback",
    ];

    const GUARDED: &[(&str, &[&str])] = &[
        ("/editor/depositors", &["GET", "POST"]),
        ("/editor/depositors/new", &["GET"]),
        ("/editor/depositors/{id}/edit", &["GET", "POST"]),
        ("/editor/depositors/{id}/remove", &["GET", "POST"]),
    ];

    #[tokio::test]
    async fn test_every_identity_route_refuses_a_staff_session_with_the_403_page() {
        for path in route_paths() {
            assert!(
                OPEN_TO_STAFF.contains(&path) || GUARDED.iter().any(|(guarded, _)| *guarded == path),
                "{path} has no Staff expectation: add it to GUARDED or OPEN_TO_STAFF"
            );
        }

        let (state, _) = test_state("routes-staff").await;
        let staff = a_user(&state, "member@dasch.swiss", "A Member", Group::Staff, &["0801"]).await;
        let target = a_user(&state, "depositor@example.test", "A Depositor", Group::Depositor, &[]).await;
        let session = a_session(&state, staff.id).await;
        let app = test_app(&state);

        for (path, methods) in GUARDED {
            assert!(route_paths().any(|declared| declared == *path), "{path} is no longer a route");
            let uri = path.replace("{id}", &target.id.to_string());
            for method in ["GET", "POST"] {
                let request = match method {
                    "GET" => get(&uri),
                    _ => post(&uri, "name=X&email=x%40example.test&shortcodes="),
                };
                let request = with_cookie(request, identity_core::cookie::SESSION, &session);
                let response = app.clone().oneshot(request).await.expect("the request should complete");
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
    }

    #[test]
    fn test_the_depositors_pages_are_under_the_editor_base_and_sign_in_stays_at_the_root() {
        let base = format!("{}/", deposit_shell::apps::EDITOR);
        for path in route_paths() {
            let sign_in = path == "/logout" || path == "/login" || path.starts_with("/login/");
            assert_eq!(!sign_in, path.starts_with(&base), "{path}");
        }
        assert!(
            route_paths().any(|path| path.starts_with(&base)),
            "no depositors route was checked"
        );
    }

    #[tokio::test]
    async fn test_identity_pages_carry_the_bridge_link_exactly_for_staff_accounts() {
        use identity_core::records::Groups;

        let (state, _) = test_state("bridge-link").await;
        let app = test_app(&state);
        for (index, (groups, linked)) in [
            (&[Group::Staff][..], true),
            (&[Group::Staff, Group::Rdu], true),
            (&[Group::Depositor, Group::Staff], true),
            (&[Group::Depositor], false),
        ]
        .into_iter()
        .enumerate()
        {
            let held: Groups = groups.iter().copied().collect();
            let user = a_user(&state, &format!("reader{index}@example.test"), "A Reader", held, &[]).await;
            let session = a_session(&state, user.id).await;
            let request = with_cookie(get("/editor/depositors"), identity_core::cookie::SESSION, &session);
            let body = body_string(app.clone().oneshot(request).await.unwrap()).await;
            assert_eq!(
                body.contains(r#"<a href="/vre-bridge" class="text-sm"#),
                linked,
                "{groups:?}: {body}"
            );
        }
    }
}
