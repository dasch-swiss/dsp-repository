//! Tests that need both capabilities' stores and the whole app, so none can live in
//! `identity-web`.

mod sign_in {
    use std::time::Duration;

    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use axum::response::Response;
    use axum::Router;
    use identity_store::test_support::{session_exists, touch_session};
    use identity_web::test_support::{LOGIN, SESSION};
    use jiff::Timestamp;
    use tower::ServiceExt;

    use crate::test_support::{
        body_string, cookie_set, get, location, open_test_db, post, state_over, test_app, test_state, urlencode,
        with_cookie, RecordingMailer, TestState,
    };

    const KNOWN: &str = "depositor@example.test";

    async fn a_user(state: &TestState, email: &str) -> String {
        crate::test_support::a_user(state, email, "A Depositor", "depositor", &[]).await
    }

    /// `POST /login` for `email`, carrying `binding` as the login cookie if given.
    async fn request_code(app: &Router, email: &str, binding: Option<&str>) -> Response {
        let form = format!("email={}", urlencode(email));
        let mut request = post("/login", &form);
        if let Some(binding) = binding {
            request = with_cookie(request, LOGIN, binding);
        }
        app.clone().oneshot(request).await.expect("the request should complete")
    }

    /// `POST /login/code` with `code`, bound by `binding`.
    async fn submit_code(app: &Router, code: &str, binding: &str) -> Response {
        let request = with_cookie(post("/login/code", &format!("code={code}")), LOGIN, binding);
        app.clone().oneshot(request).await.expect("the request should complete")
    }

    /// Drive a full sign-in and return the session cookie.
    async fn sign_in(app: &Router, mailer: &RecordingMailer, email: &str) -> String {
        let issued = request_code(app, email, None).await;
        let binding = cookie_set(&issued, LOGIN).expect("a binding must be handed out");
        let code = mailer.last_code().expect("a code must have been sent");
        let response = submit_code(app, &code, &binding).await;
        assert_eq!(response.status(), StatusCode::SEE_OTHER, "sign-in should redirect");
        cookie_set(&response, SESSION).expect("a session cookie must be set")
    }

    #[tokio::test]
    async fn test_a_code_signs_the_user_in_and_rotates_the_cookies() {
        let (state, mailer) = test_state("sign-in").await;
        a_user(&state, KNOWN).await;
        let app = test_app(&state);

        let issued = request_code(&app, KNOWN, None).await;
        let binding = cookie_set(&issued, LOGIN).unwrap();
        let code = mailer.last_code().expect("a six-digit code should have been sent");
        assert_eq!(code.len(), 6);

        let signed_in = submit_code(&app, &code, &binding).await;
        assert_eq!(signed_in.status(), StatusCode::SEE_OTHER);
        assert_eq!(location(&signed_in).as_deref(), Some("/"));
        let session = cookie_set(&signed_in, SESSION).expect("a session cookie");
        assert!(!session.is_empty());
        assert_eq!(
            cookie_set(&signed_in, LOGIN).as_deref(),
            Some(""),
            "the binding has done its job and must not outlive the code it addressed"
        );

        // And the session actually works: `/editor/projects` is behind the guard, so
        // reaching it at all is the proof, and the header names the account.
        let projects = app
            .clone()
            .oneshot(with_cookie(get("/editor/projects"), SESSION, &session))
            .await
            .unwrap();
        assert_eq!(projects.status(), StatusCode::OK);
        assert!(body_string(projects).await.contains("A Depositor"));
    }

    #[tokio::test]
    async fn test_the_destination_survives_the_whole_sign_in_and_is_where_the_user_lands() {
        // The point of `next`: someone who follows a link into a project and is
        // sent to sign in ends up on the project, not on the root wondering
        // where they were going.
        let (state, mailer) = test_state("sign-in-next").await;
        let _ = crate::test_support::a_user(&state, KNOWN, "A Depositor", "depositor", &["0801"]).await;
        let app = test_app(&state);

        // The guard names the destination.
        let guarded = app.clone().oneshot(get("/editor/projects/0801")).await.unwrap();
        assert_eq!(location(&guarded).as_deref(), Some("/login?next=/editor/projects/0801"));

        // The address form carries it on its action.
        let form = app.clone().oneshot(get("/login?next=/editor/projects/0801")).await.unwrap();
        assert!(body_string(form)
            .await
            .contains(r#"action="/login?next=/editor/projects/0801""#));

        // Issuing carries it on to the code screen.
        let issued = app
            .clone()
            .oneshot(post(
                "/login?next=/editor/projects/0801",
                &format!("email={}", urlencode(KNOWN)),
            ))
            .await
            .unwrap();
        assert_eq!(location(&issued).as_deref(), Some("/login/code?next=/editor/projects/0801"));
        let binding = cookie_set(&issued, LOGIN).expect("a binding");
        let code = mailer.last_code().expect("a code");

        // And spending the code lands on it.
        let signed_in = app
            .clone()
            .oneshot(with_cookie(
                post("/login/code?next=/editor/projects/0801", &format!("code={code}")),
                LOGIN,
                &binding,
            ))
            .await
            .unwrap();
        assert_eq!(location(&signed_in).as_deref(), Some("/editor/projects/0801"));
        let session = cookie_set(&signed_in, SESSION).expect("a session");

        // `/editor/projects/{shortcode}` is a redirect into the form's first section, so
        // arriving is a 303 followed by a page — the point being that the
        // destination is reachable with the session just minted, not that it is
        // itself a page.
        let arrived = app
            .clone()
            .oneshot(with_cookie(get("/editor/projects/0801"), SESSION, &session))
            .await
            .unwrap();
        assert_eq!(arrived.status(), StatusCode::SEE_OTHER);
        let section = location(&arrived).expect("the project redirects into its form");
        assert_eq!(section, "/editor/projects/0801/sections/overview");

        let form = app
            .clone()
            .oneshot(with_cookie(get(&section), SESSION, &session))
            .await
            .unwrap();
        assert_eq!(form.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn test_a_session_past_its_absolute_expiry_is_refused_and_deleted() {
        let db = open_test_db("absolute-expiry").await;
        let mailer = RecordingMailer::new();
        let state = state_over(db.identity.clone(), db.editor.clone(), mailer.clone(), |settings| {
            settings.login_cooldown = Duration::ZERO
        });
        a_user(&state, KNOWN).await;
        let app = test_app(&state);
        let session = sign_in(&app, &mailer, KNOWN).await;

        // Age it past its absolute expiry, which is never extended.
        let expired = Timestamp::now() - jiff::SignedDuration::from_mins(1);
        db.identity.set_session_expiry(&session, expired).await;

        let refused = app
            .clone()
            .oneshot(with_cookie(get("/editor/projects"), SESSION, &session))
            .await
            .unwrap();
        assert_eq!(
            refused.status(),
            StatusCode::SEE_OTHER,
            "an expired session must not reach a guarded page"
        );
        assert_eq!(location(&refused).as_deref(), Some("/login?next=/editor/projects"));
        assert!(!session_exists(&state.identity.store, &session).await, "and must not linger");
    }

    #[tokio::test]
    async fn test_an_idle_session_is_refused_even_before_its_absolute_expiry() {
        let db = open_test_db("idle-expiry").await;
        let mailer = RecordingMailer::new();
        let state = state_over(db.identity.clone(), db.editor.clone(), mailer.clone(), |settings| {
            settings.login_cooldown = Duration::ZERO;
            settings.session_idle = Duration::from_secs(60);
        });
        a_user(&state, KNOWN).await;
        let app = test_app(&state);
        let session = sign_in(&app, &mailer, KNOWN).await;

        let stale = Timestamp::now() - jiff::SignedDuration::from_mins(5);
        touch_session(&db.identity, &session, stale).await;

        let refused = app
            .clone()
            .oneshot(with_cookie(get("/editor/projects"), SESSION, &session))
            .await
            .unwrap();
        assert_eq!(refused.status(), StatusCode::SEE_OTHER);
        assert_eq!(location(&refused).as_deref(), Some("/login?next=/editor/projects"));
        assert!(!session_exists(&state.identity.store, &session).await);
    }

    #[tokio::test]
    async fn test_the_login_posts_are_refused_without_sec_fetch_site() {
        let (state, mailer) = test_state("csrf").await;
        a_user(&state, KNOWN).await;
        let app = test_app(&state);

        for (uri, form) in [
            ("/login", format!("email={}", urlencode(KNOWN))),
            ("/login/code", "code=123456".to_string()),
            ("/logout", String::new()),
        ] {
            let request = Request::builder()
                .method("POST")
                .uri(uri)
                .header("x-forwarded-for", "203.0.113.7")
                .header("content-type", "application/x-www-form-urlencoded")
                .body(Body::from(form))
                .unwrap();
            assert_eq!(
                app.clone().oneshot(request).await.unwrap().status(),
                StatusCode::FORBIDDEN,
                "{uri} must be refused without the header"
            );
        }
        assert!(mailer.sent().is_empty());
    }
}

mod depositors {
    use std::time::Duration;

    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use editor_store::test_support::{seed_draft, seed_submission};
    use identity_store::test_support::{
        find_user, find_user_by_email, record_code_issued, record_failed_login, session_exists,
    };
    use identity_web::test_support::SESSION;
    use jiff::{SignedDuration, Timestamp};
    use tower::ServiceExt;

    use crate::test_support::{
        a_session, a_user, body_string, get, location, open_test_db, post, state_over, test_app, test_state, urlencode,
        RecordingMailer, TestState,
    };

    const DEPOSITOR_EMAIL: &str = "a.depositor@example.test";

    fn as_session(request: Request<Body>, session: &str) -> Request<Body> {
        crate::test_support::with_cookie(request, SESSION, session)
    }

    /// An RDU account, by id, with a live session.
    async fn rdu(state: &TestState) -> (String, String) {
        let user = a_user(state, "rdu@dasch.swiss", "An Admin", "rdu", &[]).await;
        let session = a_session(state, &user).await;
        (user, session)
    }

    /// A depositor account, by id, with a live session.
    async fn depositor(state: &TestState, email: &str, shortcodes: &[&str]) -> (String, String) {
        let user = a_user(state, email, "A Depositor", "depositor", shortcodes).await;
        let session = a_session(state, &user).await;
        (user, session)
    }

    /// What the editor is told about the account `user` once they sign in: the access an
    /// assigned project grants.
    async fn access_of(state: &TestState, user: &str) -> editor_ports::Actor {
        let session = a_session(state, user).await;
        state
            .authenticator
            .authenticate(&[&format!("{SESSION}={session}")], std::time::SystemTime::now())
            .await
            .expect("a fresh session should authenticate")
    }

    fn form_body(name: &str, email: &str, shortcodes: &str) -> String {
        format!(
            "name={}&email={}&shortcodes={}",
            urlencode(name),
            urlencode(email),
            urlencode(shortcodes)
        )
    }

    #[tokio::test]
    async fn test_rdu_creates_a_depositor_with_a_name_address_and_projects() {
        let (state, _) = test_state("dep-create").await;
        let (_, session) = rdu(&state).await;
        let app = test_app(&state);

        let response = app
            .clone()
            .oneshot(as_session(
                post("/editor/depositors", &form_body("A Depositor", DEPOSITOR_EMAIL, "0801, 080C")),
                &session,
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        assert_eq!(location(&response).as_deref(), Some("/editor/depositors"));

        let created = find_user_by_email(&state.identity.store, DEPOSITOR_EMAIL)
            .await
            .expect("the account should exist");
        assert_eq!(created.name, "A Depositor");
        assert_eq!(created.shortcodes, vec!["0801".to_string(), "080C".to_string()]);
        // The role is never taken from the form: RDU membership is
        // configuration's to decide.
        assert_eq!(created.groups, ["depositor"]);
        let access = access_of(&state, &created.id).await;
        assert!(access.may_reach("0801"));
        assert!(!access.may_reach("0803"));
    }

    #[tokio::test]
    async fn test_the_list_names_an_assigned_shortcode_only_until_rdu_creates_its_project() {
        let (state, _) = test_state("dep-unknown-project").await;
        let (_, session) = rdu(&state).await;
        depositor(&state, DEPOSITOR_EMAIL, &["9a01"]).await;
        let app = test_app(&state);
        let list = || async {
            let response = app
                .clone()
                .oneshot(as_session(get("/editor/depositors"), &session))
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            body_string(response).await
        };
        let warning = r#"Neither published nor created: <code class="font-mono">9a01</code>."#;

        let before = list().await;
        assert!(before.contains(warning), "{before}");

        let created = app
            .clone()
            .oneshot(as_session(
                post("/editor/projects/new", "shortcode=9A01&name=A+created+project"),
                &session,
            ))
            .await
            .unwrap();
        assert_eq!(created.status(), StatusCode::SEE_OTHER, "RDU's project creation should succeed");

        let after = list().await;
        assert!(!after.contains("Neither published nor created"), "{after}");
    }

    #[tokio::test]
    async fn test_an_edit_changes_the_three_fields_and_leaves_everything_else_alone() {
        // The record is rebuilt from the stored one, so the fields this surface
        // does not own survive. Without that, correcting a name would silently
        // clear the account's failure counter and its last-code stamp.
        let (state, _) = test_state("dep-update").await;
        let (_, session) = rdu(&state).await;
        let (target, _) = depositor(&state, DEPOSITOR_EMAIL, &["0801", "080C"]).await;
        let created_at = find_user(&state.identity.store, &target).await.unwrap().created_at;
        let issued = Timestamp::now() - SignedDuration::from_hours(3);
        record_code_issued(&state.identity.store, &target, issued).await;
        record_failed_login(
            &state.identity.store,
            &target,
            Timestamp::now(),
            Timestamp::now() - SignedDuration::from_hours(1),
        )
        .await;
        let app = test_app(&state);

        let response = app
            .clone()
            .oneshot(as_session(
                post(
                    &format!("/editor/depositors/{target}/edit"),
                    &form_body("A. Depositor", "renamed@example.test", "0812"),
                ),
                &session,
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::SEE_OTHER);

        let updated = find_user(&state.identity.store, &target).await.unwrap();
        assert_eq!(updated.name, "A. Depositor");
        assert_eq!(updated.email, "renamed@example.test");
        assert_eq!(updated.shortcodes, vec!["0812".to_string()]);
        assert_eq!(updated.groups, ["depositor"]);
        assert_eq!(updated.failed_logins, 1, "the failure counter is not the form's to reset");
        assert!(updated.last_code_at.is_some(), "nor is the last-code stamp");
        assert_eq!(updated.created_at, created_at);

        // And the assigned-project change is what access now follows.
        let access = access_of(&state, &updated.id).await;
        assert!(!access.may_reach("0801"));
        assert!(access.may_reach("0812"));
    }

    #[tokio::test]
    async fn test_dropping_a_shortcode_leaves_the_projects_draft_alone() {
        // A draft is keyed by shortcode, not by user, so it belongs to the
        // project. Taking away an assigned project takes away access and nothing else,
        // and RDU still sees the draft.
        let (state, _) = test_state("dep-update-draft").await;
        let (_, session) = rdu(&state).await;
        let (target, _) = depositor(&state, DEPOSITOR_EMAIL, &["0801"]).await;
        seed_draft(&state.editor, "0801", "{}", Some(&target), Timestamp::now(), Timestamp::now()).await;
        let app = test_app(&state);

        app.clone()
            .oneshot(as_session(
                post(
                    &format!("/editor/depositors/{target}/edit"),
                    &form_body("A Depositor", DEPOSITOR_EMAIL, ""),
                ),
                &session,
            ))
            .await
            .unwrap();

        let updated_by = state.editor.account_column("drafts", "updated_by").await;
        assert_eq!(updated_by.len(), 1, "the draft survives");
        assert_eq!(updated_by[0], Some(target.clone()), "and still names its last editor");
    }

    #[tokio::test]
    async fn test_removal_deletes_the_account_and_every_session_belonging_to_it() {
        // The sessions half is what stops a removed depositor going on using the tab they
        // already had open.
        let db = open_test_db("dep-remove").await;
        let state = state_over(db.identity.clone(), db.editor.clone(), RecordingMailer::new(), |settings| {
            settings.login_cooldown = Duration::ZERO
        });
        let (_, rdu_session) = rdu(&state).await;
        let (target, their_session) = depositor(&state, DEPOSITOR_EMAIL, &["0801"]).await;
        let second_session = a_session(&state, &target).await;
        let app = test_app(&state);

        let response = app
            .clone()
            .oneshot(as_session(
                post(&format!("/editor/depositors/{target}/remove"), ""),
                &rdu_session,
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        assert_eq!(location(&response).as_deref(), Some("/editor/depositors"));

        assert!(find_user(&state.identity.store, &target).await.is_none());
        for session in [&their_session, &second_session] {
            assert!(!session_exists(&state.identity.store, session).await);
        }
        // And the assigned projects went with it, so nothing is left pointing at a
        // row that is gone.
        assert_eq!(db.identity.count_rows("user_shortcodes").await, 0);

        // The session they were holding no longer opens anything.
        let after = app
            .clone()
            .oneshot(as_session(get("/editor/projects/0801"), &their_session))
            .await
            .unwrap();
        assert_eq!(after.status(), StatusCode::SEE_OTHER);
        assert_eq!(location(&after).as_deref(), Some("/login?next=/editor/projects/0801"));
    }

    #[tokio::test]
    async fn test_removal_keeps_the_work_and_makes_its_author_unknown() {
        // The editor's rows keep the author's id: the account is gone from
        // identity's store, so the id names nobody and the review queue's "last
        // editor" reads as unknown, while the project's work survives.
        let (state, _) = test_state("dep-remove-work").await;
        let (_, rdu_session) = rdu(&state).await;
        let (target, _) = depositor(&state, DEPOSITOR_EMAIL, &["0801"]).await;
        seed_draft(&state.editor, "0801", "{}", Some(&target), Timestamp::now(), Timestamp::now()).await;
        seed_submission(
            &state.editor,
            "0812",
            "{}",
            "submitted",
            Some(&target),
            Timestamp::now(),
            None,
            None,
        )
        .await;
        let app = test_app(&state);

        app.clone()
            .oneshot(as_session(
                post(&format!("/editor/depositors/{target}/remove"), ""),
                &rdu_session,
            ))
            .await
            .unwrap();

        let updated_by = state.editor.account_column("drafts", "updated_by").await;
        assert_eq!(updated_by.len(), 1, "the draft survives");
        assert_eq!(updated_by[0], Some(target.clone()));
        let submitted_by = state.editor.account_column("submissions", "submitted_by").await;
        assert_eq!(submitted_by.len(), 1, "the submission survives and stays pending");
        assert_eq!(submitted_by[0], Some(target.clone()));
        assert_eq!(
            find_user(&state.identity.store, &target).await,
            None,
            "the id names no account any more"
        );
    }

    #[tokio::test]
    async fn test_the_confirmation_names_the_address_and_the_work_that_becomes_unreturnable() {
        // Both are irreversible and neither is obvious: the address is RDU's
        // only channel to this person, and a pending submission with no author
        // can be approved or rejected but never returned.
        let (state, _) = test_state("dep-remove-confirm").await;
        let (_, rdu_session) = rdu(&state).await;
        let (target, _) = depositor(&state, DEPOSITOR_EMAIL, &["0801"]).await;
        seed_submission(
            &state.editor,
            "0801",
            "{}",
            "submitted",
            Some(&target),
            Timestamp::now(),
            None,
            None,
        )
        .await;
        let app = test_app(&state);

        let response = app
            .clone()
            .oneshot(as_session(get(&format!("/editor/depositors/{target}/remove")), &rdu_session))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = body_string(response).await;
        assert!(body.contains(DEPOSITOR_EMAIL), "{body}");
        assert!(body.contains("0801"), "{body}");
        assert!(body.contains("no longer be returned"), "{body}");

        assert!(
            find_user(&state.identity.store, &target).await.is_some(),
            "the confirmation must change nothing"
        );
    }

    #[tokio::test]
    async fn test_every_write_shares_its_url_with_a_get_that_renders_a_page() {
        // Two invariants.
        //
        // A state-changing `GET` is the one thing the `Sec-Fetch-Site` control
        // cannot cover, because a navigation from anywhere is a `GET` — so no
        // `GET` here may write.
        //
        // And every write must post to a URL that *answers* `GET`, because a
        // rejected submission re-renders at the path it posted to. A write
        // posting to a path with no `GET` strands it on a bare 405 — no body, no
        // shell, no way back.
        let (state, _) = test_state("dep-method").await;
        let (_, session) = rdu(&state).await;
        let (target, _) = depositor(&state, DEPOSITOR_EMAIL, &["0801"]).await;
        let app = test_app(&state);

        for uri in [
            "/editor/depositors".to_string(),
            format!("/editor/depositors/{target}/edit"),
            format!("/editor/depositors/{target}/remove"),
        ] {
            let response = app.clone().oneshot(as_session(get(&uri), &session)).await.unwrap();
            assert_eq!(response.status(), StatusCode::OK, "every write URL must answer GET: {uri}");
        }

        // The old URL is gone rather than merely unused, so nothing can post to
        // a path with no `GET` again without adding one back. The two statuses
        // differ because an unmatched request falls through to the `ServeDir`
        // fallback, whose not-found service is `GET`-only: a `GET` reaches the
        // 404 page, a `POST` gets 405 from the fallback itself. Neither is the
        // update handler, which is the point.
        let gone = app
            .clone()
            .oneshot(as_session(get(&format!("/editor/depositors/{target}")), &session))
            .await
            .unwrap();
        assert_eq!(gone.status(), StatusCode::NOT_FOUND);
        let gone = app
            .clone()
            .oneshot(as_session(post(&format!("/editor/depositors/{target}"), ""), &session))
            .await
            .unwrap();
        assert_eq!(gone.status(), StatusCode::METHOD_NOT_ALLOWED);

        let after = find_user(&state.identity.store, &target).await.unwrap();
        assert_eq!(after.name, "A Depositor", "no GET on this surface may change anything");
        assert_eq!(after.shortcodes, vec!["0801".to_string()]);
    }

    #[tokio::test]
    async fn test_both_capabilities_show_rdu_the_same_review_queue_count() {
        // Two adapters, one per capability's port, read the count: each must be wired to the real
        // store.
        let (state, _) = test_state("review-queue-count").await;
        let (reviewer, session) = rdu(&state).await;
        seed_submission(&state.editor, "0801", "{}", "submitted", None, Timestamp::now(), None, None).await;
        seed_submission(&state.editor, "0802", "{}", "in_review", None, Timestamp::now(), None, None).await;
        seed_submission(
            &state.editor,
            "0803",
            "{}",
            "approved",
            None,
            Timestamp::now(),
            Some(&reviewer),
            Some(Timestamp::now()),
        )
        .await;
        let app = test_app(&state);

        for uri in ["/editor/depositors", "/editor/review"] {
            let response = app.clone().oneshot(as_session(get(uri), &session)).await.unwrap();
            assert_eq!(response.status(), StatusCode::OK, "{uri}");
            let body = body_string(response).await;
            let header = body.split("<main").next().unwrap_or_default();
            assert!(header.contains(r#"aria-label="Main""#), "{uri}: {header}");
            assert!(header.contains("Review queue (2)"), "{uri}: {header}");
        }
    }
}

mod sections {
    use axum::body::Body;
    use axum::extract::Request;
    use axum::http::StatusCode;
    use identity_web::test_support::SESSION;
    use tower::ServiceExt;

    use crate::test_support::{a_session, a_user, test_app, test_state};

    const OVERVIEW: &str = "/editor/projects/0801d/sections/overview";

    #[tokio::test]
    async fn a_save_with_no_sec_fetch_site_never_reaches_the_handler() {
        // The CSRF control wraps every route, and every write in this
        // service depends on it. Asserted here because a new write route is
        // exactly where the assumption would go untested.
        let (state, _) = test_state("section-csrf").await;
        let user = a_user(&state, "d@example.test", "A Depositor", "depositor", &["0801d"]).await;
        let session = a_session(&state, &user).await;
        let app = test_app(&state);

        let mut request = Request::builder()
            .method("POST")
            .uri(OVERVIEW)
            .header("content-type", "application/x-www-form-urlencoded")
            .body(Body::from("name=Cross+Site"))
            .expect("the request should build");
        request.headers_mut().append(
            axum::http::header::COOKIE,
            format!("{SESSION}={session}").parse().expect("a cookie"),
        );
        let response = app.clone().oneshot(request).await.expect("completes");
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
    }
}

mod header_menu {
    use std::collections::BTreeSet;

    use deposit_shell::view::Menu;

    /// A menu link to a path no capability declares is a dead link, and no one
    /// capability sees both the header and the other's routes.
    #[test]
    fn test_every_header_menu_href_and_cross_link_is_a_declared_route() {
        let declared: BTreeSet<&str> = editor_web::route_paths()
            .chain(identity_web::route_paths())
            .chain(vre_bridge_server::VreBridge::every_route_path())
            .collect();
        for menu in [Menu::Depositor, Menu::Rdu { pending_reviews: Some(1) }] {
            for (label, href) in menu.items() {
                assert!(
                    declared.contains(href),
                    "the {menu:?} menu links {label:?} to {href}, which no capability declares as a route"
                );
            }
        }
        let editor = deposit_shell::view::Viewer {
            name: "A Member",
            menu: Menu::Staff,
            path: "/editor/projects",
            bridge_link: true,
        };
        let editor = deposit_shell::view::page("t", None, "/a.css", Some(editor), Default::default()).into_string();
        let bridge = deposit_shell::view::BridgeViewer {
            name: "A Member",
            path: "/vre-bridge",
            nav: &[],
            editor_link: true,
        };
        let bridge =
            deposit_shell::view::bridge_page("t", None, "/a.css", Some(bridge), Default::default()).into_string();
        for (header, label) in [(editor, ">VRE Bridge</a>"), (bridge, ">Metadata Editor</a>")] {
            let link = &header[..header.find(label).unwrap_or_else(|| panic!("{label} missing: {header}"))];
            let href = link
                .rsplit(r#"<a href=""#)
                .next()
                .and_then(|rest| rest.split('"').next())
                .unwrap();
            assert!(
                declared.contains(href),
                "{label} links {href}, which no capability declares as a route"
            );
        }
    }
}

mod bridge_link {
    use axum::http::StatusCode;
    use identity_web::test_support::SESSION;
    use tower::ServiceExt;

    use crate::test_support::{a_session, body_string, get, test_app, test_state, with_cookie};

    /// The editor and identity set the header's VRE Bridge link from their own groups, the bridge
    /// admits through `may_see_bridge`: over every group combination, the link shows exactly for
    /// the accounts the bridge's page admits.
    #[tokio::test]
    async fn test_the_header_links_the_bridge_exactly_for_the_accounts_its_page_admits() {
        let (state, _) = test_state("bridge-link-groups").await;
        let app = test_app(&state);
        let all = ["depositor", "staff", "rdu"];
        for mask in 0..(1 << all.len()) {
            let groups: Vec<&str> = (0..all.len()).filter(|i| mask & (1 << i) != 0).map(|i| all[i]).collect();
            let email = format!("member-{mask}@dasch.swiss");
            let user =
                identity_store::test_support::seed_user_in(&state.identity.store, &email, "A Member", &groups, &[])
                    .await;
            let session = a_session(&state, &user).await;
            let ask = |path: &'static str| with_cookie(get(path), SESSION, &session);

            let bridge = app.clone().oneshot(ask("/vre-bridge")).await.unwrap().status();
            assert!(
                [StatusCode::OK, StatusCode::FORBIDDEN].contains(&bridge),
                "{groups:?}: /vre-bridge answered {bridge}"
            );
            let admitted = bridge == StatusCode::OK;
            for path in ["/editor/projects", "/editor/depositors"] {
                let body = body_string(app.clone().oneshot(ask(path)).await.unwrap()).await;
                let linked = body.contains(r#"<a href="/vre-bridge" class="text-sm"#);
                assert_eq!(linked, admitted, "{groups:?} on {path}: {body}");
            }
        }
    }
}
