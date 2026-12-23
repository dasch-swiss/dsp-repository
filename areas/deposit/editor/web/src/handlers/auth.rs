//! The editor's extractors: who may reach an editor route, answered by identity through the
//! [`Authenticator`](editor_ports::Authenticator) port.
//! The editor never reads identity's tables: it sees an [`Actor`].

use std::time::SystemTime;

use axum::extract::{FromRequestParts, OptionalFromRequestParts};
use axum::http::header::COOKIE;
use axum::http::request::Parts;
use axum::http::Method;
use axum::response::{IntoResponse, Redirect, Response};
use deposit_shell::sign_in::login_url;
use deposit_shell::view::{Home, Menu, MenuRole, Viewer};
use editor_core::repository::SubmissionRepository;
use editor_ports::{Actor, Group};
use jiff::Timestamp;
use uuid::Uuid;

use crate::shell::EditorState;

/// Every `Cookie` header value on the request, walking all of them rather than the first:
/// HTTP/2 clients are free to split them.
fn cookie_values(headers: &axum::http::HeaderMap) -> Vec<&str> {
    headers.get_all(COOKIE).iter().filter_map(|value| value.to_str().ok()).collect()
}

/// Where to send this request back to once its owner has signed in.
///
/// `GET` only: a `POST`'s destination is a side effect rather than a page, and
/// sending the browser to a `GET` of the same path after sign-in would look like
/// the write happened.
fn destination(parts: &Parts) -> Option<&str> {
    if parts.method != Method::GET {
        return None;
    }
    deposit_shell::sign_in::safe_next(parts.uri.path())
}

/// The signed-in account, as the editor's handlers use it.
#[derive(Debug, Clone)]
pub(crate) struct Account {
    /// [`Actor::account_id`], parsed once into the `Uuid` the editor's records hold.
    pub(crate) id: Uuid,
    pub(crate) actor: Actor,
    /// The header navigation this account is offered: for RDU it carries the review-queue count,
    /// which costs a query, so it is read once per request, never per page. A handler that changes
    /// the count and then renders a page refreshes it first ([`Account::refresh_menu`]).
    menu: Menu,
    path: String,
}

impl Account {
    pub(crate) fn signed_out_at(&self) -> Timestamp {
        Timestamp::try_from(self.actor.signed_out_at).unwrap_or(Timestamp::MAX)
    }

    #[cfg(test)]
    pub(crate) fn for_test(display_name: &str) -> Self {
        let actor = Actor { display_name: display_name.to_string(), ..depositor(&[]) };
        Self {
            id: Uuid::nil(),
            actor,
            menu: Menu::Depositor,
            path: "/editor/projects".to_owned(),
        }
    }

    /// Re-reads the header menu, for a handler that changed the pending count and renders a page.
    pub(crate) async fn refresh_menu(&mut self, state: &EditorState) {
        self.menu = menu(&self.actor, state).await;
    }

    pub(crate) fn viewer(&self) -> Viewer<'_> {
        Viewer {
            name: &self.actor.display_name,
            menu: self.menu,
            path: &self.path,
            bridge_link: self.actor.groups.has(Group::Staff),
        }
    }

    pub(crate) fn home(&self) -> Home {
        self.menu.home()
    }
}

async fn menu(actor: &Actor, state: &EditorState) -> Menu {
    let role = if actor.groups.has(Group::Rdu) {
        MenuRole::Rdu
    } else if actor.groups.has(Group::Depositor) {
        MenuRole::Depositor
    } else {
        MenuRole::Staff
    };
    Menu::for_role(role, SubmissionRepository::count_pending(&*state.editor)).await
}

async fn signed_in(parts: &Parts, state: &EditorState) -> Option<Account> {
    let actor = state
        .authenticator
        .authenticate(&cookie_values(&parts.headers), SystemTime::now())
        .await?;
    match Uuid::parse_str(&actor.account_id) {
        Ok(id) => {
            let menu = menu(&actor, state).await;
            Some(Account { id, actor, menu, path: parts.uri.path().to_owned() })
        }
        // Identity mints every id as a `Uuid`, so this is a broken adapter rather than a
        // visitor's doing; failing closed keeps an id the records cannot hold off every write.
        Err(error) => {
            tracing::error!(error = %error, "the session's account id is not a uuid; treating the request as unauthenticated");
            None
        }
    }
}

/// A live session, or the request never reaches the handler.
#[derive(Debug, Clone)]
pub(crate) struct Authenticated(pub(crate) Account);

impl FromRequestParts<EditorState> for Authenticated {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, state: &EditorState) -> Result<Self, Self::Rejection> {
        let Some(account) = signed_in(parts, state).await else {
            return Err(Redirect::to(&login_url(destination(parts))).into_response());
        };
        if account.actor.groups.holds_rights() {
            Ok(Self(account))
        } else {
            tracing::info!(auth.groups = %account.actor.groups, "refused a page to an account in neither rdu nor depositor");
            Err(crate::shell::forbidden(state, &account, deposit_shell::NOT_FOR_STAFF))
        }
    }
}

/// A live session, whatever its groups. Only the start page takes it.
#[derive(Debug, Clone)]
pub(crate) struct AnyAccount(pub(crate) Account);

impl OptionalFromRequestParts<EditorState> for AnyAccount {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, state: &EditorState) -> Result<Option<Self>, Self::Rejection> {
        Ok(signed_in(parts, state).await.map(Self))
    }
}

/// A live session belonging to an RDU member, or the request never reaches the handler.
///
/// No session redirects to sign in; a session that is not RDU's is a 403 page, because signing in
/// again will not fix it.
#[derive(Debug, Clone)]
pub(crate) struct Rdu(pub(crate) Account);

impl FromRequestParts<EditorState> for Rdu {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, state: &EditorState) -> Result<Self, Self::Rejection> {
        let Authenticated(account) = Authenticated::from_request_parts(parts, state).await?;
        if account.actor.groups.has(Group::Rdu) {
            Ok(Self(account))
        } else {
            // No `http.route` field: the enclosing server span carries it (see identity's
            // `guard`).
            tracing::info!("refused an RDU-only page to an account that is not RDU");
            Err(crate::shell::forbidden(state, &account, deposit_shell::RDU_ONLY))
        }
    }
}

#[cfg(test)]
fn depositor(assigned_shortcodes: &[&str]) -> Actor {
    Actor {
        account_id: uuid::Uuid::nil().to_string(),
        display_name: "A".to_string(),
        groups: Group::Depositor.into(),
        assigned_shortcodes: assigned_shortcodes.iter().map(|s| (*s).to_string()).collect(),
        signed_out_at: SystemTime::UNIX_EPOCH,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::http::{Request, StatusCode};
    use editor_core::records::normalize_shortcode;
    use editor_ports::FakeAuthenticator;

    use super::*;
    use crate::fixtures::{body_string, location, test_state, TestState};

    fn parts(method: &str, uri: &str) -> Parts {
        Request::builder()
            .method(method)
            .uri(uri)
            .body(())
            .expect("the request should build")
            .into_parts()
            .0
    }

    #[test]
    fn test_a_get_is_sent_back_to_where_it_was_going() {
        assert_eq!(
            destination(&parts("GET", "/editor/projects/0801")),
            Some("/editor/projects/0801")
        );
    }

    #[test]
    fn test_a_get_with_a_query_keeps_only_its_path() {
        assert_eq!(
            destination(&parts("GET", "/editor/projects/0801?x=1")),
            Some("/editor/projects/0801")
        );
    }

    #[test]
    fn test_a_write_is_not_sent_back_to_itself() {
        // A POST's destination is a side effect, not a page.
        assert_eq!(destination(&parts("POST", "/editor/projects/0801/sections/overview")), None);
        assert_eq!(destination(&parts("DELETE", "/editor/approved/x/discard")), None);
    }

    fn actor(account_id: &str, group: Group) -> Actor {
        Actor {
            account_id: account_id.to_string(),
            display_name: "A Depositor".to_string(),
            groups: group.into(),
            assigned_shortcodes: vec!["0801".to_string()],
            signed_out_at: SystemTime::now(),
        }
    }

    async fn state_signed_in_as(actor: Actor) -> TestState {
        let (mut state, _) = test_state("editor-auth").await;
        state.authenticator = Arc::new(FakeAuthenticator::new().with_session("token", actor));
        state
    }

    fn session_parts(cookie: Option<&str>) -> Parts {
        let mut request = Request::builder().method("GET").uri("/editor/projects/0801");
        if let Some(cookie) = cookie {
            request = request.header("cookie", cookie);
        }
        request.body(()).expect("the request should build").into_parts().0
    }

    #[tokio::test]
    async fn test_a_session_yields_the_account_with_its_id_parsed() {
        let id = Uuid::new_v4();
        let state = state_signed_in_as(actor(&id.to_string(), Group::Depositor)).await;

        let Authenticated(account) = Authenticated::from_request_parts(&mut session_parts(Some("s=token")), &state)
            .await
            .expect("a live session");
        assert_eq!(account.id, id);
        assert_eq!(account.actor.display_name, "A Depositor");
    }

    #[tokio::test]
    async fn test_no_session_is_sent_to_sign_in_and_back() {
        let state = state_signed_in_as(actor(&Uuid::new_v4().to_string(), Group::Depositor)).await;

        let refused = Authenticated::from_request_parts(&mut session_parts(None), &state)
            .await
            .expect_err("no session");
        assert_eq!(refused.status(), StatusCode::SEE_OTHER);
        assert_eq!(location(&refused).as_deref(), Some("/login?next=/editor/projects/0801"));
    }

    #[tokio::test]
    async fn test_an_account_id_that_is_not_a_uuid_is_no_session() {
        let state = state_signed_in_as(actor("not-a-uuid", Group::Rdu)).await;

        let refused = Authenticated::from_request_parts(&mut session_parts(Some("s=token")), &state)
            .await
            .expect_err("an id the records cannot hold");
        assert_eq!(refused.status(), StatusCode::SEE_OTHER);
        assert_eq!(location(&refused).as_deref(), Some("/login?next=/editor/projects/0801"));
    }

    #[tokio::test]
    async fn test_a_depositor_gets_the_rdu_only_page_rather_than_sign_in() {
        let state = state_signed_in_as(actor(&Uuid::new_v4().to_string(), Group::Depositor)).await;

        let refused = Rdu::from_request_parts(&mut session_parts(Some("s=token")), &state)
            .await
            .expect_err("not RDU");
        assert_eq!(refused.status(), StatusCode::FORBIDDEN);
        let body = body_string(refused).await;
        assert!(body.contains(deposit_shell::RDU_ONLY), "{body}");
        assert!(body.contains("A Depositor"), "{body}");
    }

    #[tokio::test]
    async fn test_an_rdu_session_passes() {
        let state = state_signed_in_as(actor(&Uuid::new_v4().to_string(), Group::Rdu)).await;

        assert!(Rdu::from_request_parts(&mut session_parts(Some("s=token")), &state)
            .await
            .is_ok());
    }

    /// The header's `<nav>`: the page's own links sit in `<main>`, below it.
    fn header_nav(body: &str) -> &str {
        let header = body.split("<main").next().expect("a page has a header above <main>");
        let start = header
            .find(r#"<nav aria-label="Main""#)
            .expect("a signed-in page renders the nav");
        let end = header[start..].find("</nav>").expect("the nav closes") + start;
        &header[start..end]
    }

    async fn page_as(app: &axum::Router, state: &TestState, group: Group, uri: &str) -> (StatusCode, String) {
        use tower::ServiceExt;

        use crate::fixtures::{a_session, a_user, get, with_cookie, SESSION};

        let user = a_user(state, "x@x.test", "A Reader", group, &["0801"]).await;
        let session = a_session(state, user.id).await;
        let response = app
            .clone()
            .oneshot(with_cookie(get(uri), SESSION, &session))
            .await
            .expect("the request should complete");
        (response.status(), body_string(response).await)
    }

    #[tokio::test]
    async fn test_rdu_sees_the_full_menu_with_the_pending_count() {
        let db = crate::fixtures::open_test_db("header-rdu").await;
        let now = Timestamp::now();
        for (shortcode, state) in [("0801d", "submitted"), ("0803d", "in_review")] {
            editor_store::test_support::seed_submission(&db.editor, shortcode, "{}", state, None, now, None, None)
                .await;
        }
        let state = crate::fixtures::state_over(db.editor.clone());
        let app = crate::fixtures::test_app(&state);

        let (status, body) = page_as(&app, &state, Group::Rdu, "/editor/projects").await;

        assert_eq!(status, StatusCode::OK);
        let nav = header_nav(&body);
        for expected in ["Projects", "Review queue (2)", "Approved records", "Accounts"] {
            assert!(nav.contains(expected), "{expected} in {nav}");
        }
    }

    #[tokio::test]
    async fn test_the_review_page_marks_only_the_review_queue_as_current() {
        let db = crate::fixtures::open_test_db("header-current").await;
        editor_store::test_support::seed_submission(
            &db.editor,
            "0801d",
            "{}",
            "submitted",
            None,
            Timestamp::now(),
            None,
            None,
        )
        .await;
        let state = crate::fixtures::state_over(db.editor.clone());
        let app = crate::fixtures::test_app(&state);

        let (status, body) = page_as(&app, &state, Group::Rdu, "/editor/review/0801d").await;

        assert_eq!(status, StatusCode::OK);
        let nav = header_nav(&body);
        assert_eq!(nav.matches("aria-current").count(), 1, "{nav}");
        assert!(nav.contains(r#"aria-current="page">Review queue"#), "{nav}");
    }

    #[tokio::test]
    async fn test_an_unreadable_count_leaves_the_number_off_and_the_page_up() {
        use editor_store::test_support::{Faults, FaultyStore};

        let db = crate::fixtures::open_test_db("header-count-fails").await;
        let sound = crate::fixtures::state_over(db.editor.clone());
        let faulty = sound.with_store(Arc::new(FaultyStore::new(
            db.editor.clone(),
            Faults { submission_count: true, ..Faults::default() },
        )));
        let app = crate::fixtures::test_app(&faulty);

        let (status, body) = page_as(&app, &faulty, Group::Rdu, "/editor/projects").await;

        assert_eq!(status, StatusCode::OK);
        let nav = header_nav(&body);
        assert!(nav.contains("Review queue"), "{nav}");
        assert!(!nav.contains("Review queue ("), "{nav}");
    }

    #[tokio::test]
    async fn test_the_rdu_only_403_carries_the_depositor_menu() {
        let (state, _) = test_state("header-403").await;
        let app = crate::fixtures::test_app(&state);

        let (status, body) = page_as(&app, &state, Group::Depositor, "/editor/review").await;

        assert_eq!(status, StatusCode::FORBIDDEN);
        let nav = header_nav(&body);
        assert!(nav.contains(r#"href="/editor/projects""#), "{nav}");
        assert!(!nav.contains("/editor/review"), "{nav}");
    }

    #[tokio::test]
    async fn test_depositor_in_staff_gets_the_depositor_pages_and_menu() {
        use tower::ServiceExt;

        use crate::fixtures::{a_session, a_user_in, get, with_cookie, SESSION};

        let (state, _) = test_state("depositor-and-staff").await;
        let app = crate::fixtures::test_app(&state);
        let groups = [Group::Depositor, Group::Staff].into_iter().collect();
        let user = a_user_in(&state, "Both", groups, &["0801"]).await;
        let session = a_session(&state, user.id).await;

        let mut statuses = Vec::new();
        for uri in ["/editor/projects", "/editor/review"] {
            let response = app
                .clone()
                .oneshot(with_cookie(get(uri), SESSION, &session))
                .await
                .expect("the request should complete");
            statuses.push(response.status());
            if uri == "/editor/projects" {
                let body = body_string(response).await;
                let nav = header_nav(&body);
                assert!(
                    nav.contains(r#"href="/editor/projects""#) && !nav.contains("/editor/review"),
                    "{nav}"
                );
            }
        }
        assert_eq!(statuses, [StatusCode::OK, StatusCode::FORBIDDEN]);
    }

    #[test]
    fn the_assigned_project_comparison_agrees_with_the_storage_key() {
        // Two expressions of one rule: `may_reach` compares, `normalize_shortcode`
        // keys. If they ever disagreed, a depositor could reach a project whose
        // draft they cannot load — or load someone else's. Checked over the
        // shapes the published set actually contains, mixed case included.
        for (assigned, requested) in [
            ("0801", "0801"),
            ("080C", "080c"),
            ("080c", "080C"),
            ("0801a", "0801A"),
            ("085F", "085f"),
        ] {
            assert!(
                depositor(&[assigned]).may_reach(requested),
                "{assigned} should reach {requested}"
            );
            assert_eq!(
                normalize_shortcode(assigned),
                normalize_shortcode(requested),
                "{assigned} and {requested} must key the same"
            );
        }
        for (assigned, requested) in [("0801", "0803"), ("080C", "080E")] {
            assert!(!depositor(&[assigned]).may_reach(requested));
            assert_ne!(normalize_shortcode(assigned), normalize_shortcode(requested));
        }
    }
}
