//! The editor's handlers. Only these modules use axum; the views in `pages/`, `form/` and
//! `entity/` do not.

use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use axum::http::{StatusCode, Uri};
use axum::response::{IntoResponse, Redirect, Response};
use editor_core::agents::AgentScope;
use editor_core::draft::ProjectDraft;
use editor_core::form::{registry, Shape};

use crate::form::widgets::{agent_results, appended_field};
use crate::handlers::auth::Account;
use crate::shell::EditorState;

pub(crate) mod approved;
pub(crate) mod auth;
pub(crate) mod entities;
pub(crate) mod projects;
pub(crate) mod review;
pub(crate) mod sections;

/// The header the vendored Datastar bundle sets on every fetch it makes.
///
/// Presence is the whole test: the bundle sends the literal `true`, and a
/// request that carries the name at all came from it. A hand-built request can
/// set it too, which changes nothing that matters: it is not a permission, only
/// a statement of which answer the client can process.
pub(crate) const DATASTAR_REQUEST: &str = "datastar-request";

/// A write sent by the Datastar bundle: the editor's forms answer only Datastar's request
/// (ADR-0004), so every form write handler takes this extractor.
///
/// A `POST` without [`DATASTAR_REQUEST`] (a click before the bundle loaded, or a hand-built
/// request) is refused here, once, before the handler runs: nothing is applied, and the answer is a
/// `303` to the page's plain `GET` ([`page_of`]), which renders the form as stored. A handler that
/// takes it is never reached by a plain form post, so it renders each outcome one way only.
pub(crate) struct Enhanced;

impl<S: Send + Sync> FromRequestParts<S> for Enhanced {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        if parts.headers.contains_key(DATASTAR_REQUEST) {
            return Ok(Self);
        }
        tracing::info!("refused a form write not sent by Datastar; nothing was applied");
        Err(Redirect::to(&page_of(&parts.uri)).into_response())
    }
}

/// The page a form write belongs to: the write's own path, which every form write shares with
/// the `GET` that renders it, cut before `/fields/` for a row action. The query rides along.
fn page_of(uri: &Uri) -> String {
    let path = uri.path();
    let path = path.find("/fields/").map_or(path, |at| &path[..at]);
    match uri.query() {
        Some(query) => format!("{path}?{query}"),
        None => path.to_string(),
    }
}

/// The answer to a write whose result is another page: Datastar processes a body only on a 200,
/// and runs a `text/javascript` one as a script, once per response.
pub(crate) fn navigate(url: &str) -> axum::response::Response {
    // Every handler test that navigates checks its target is under the editor's base.
    #[cfg(test)]
    assert!(
        url.strip_prefix(deposit_shell::apps::EDITOR)
            .is_some_and(|rest| rest.starts_with('/')),
        "navigate to {url}, outside the editor's base"
    );
    // A JSON string is a JavaScript string literal, so the URL cannot end the expression.
    let target = serde_json::to_string(url).unwrap_or_default();
    (
        StatusCode::OK,
        [(axum::http::header::CONTENT_TYPE, "text/javascript")],
        format!("window.location.assign({target})"),
    )
        .into_response()
}

/// What a surface calls itself when storage does not answer: the full log
/// message, and the noun the problem page uses ("page" or "form").
pub(crate) struct StorageSurface {
    pub(crate) log: &'static str,
    pub(crate) noun: &'static str,
}

/// Storage would not answer, so the surface cannot show what it should.
pub(crate) fn storage_error(
    state: &EditorState,
    user: &Account,
    surface: StorageSurface,
    what: &str,
    error: &impl std::fmt::Display,
) -> Response {
    tracing::error!(error = %error, operation = what, "{}", surface.log);
    crate::shell::render(
        state,
        "Page unavailable — DaSCH Metadata Editor",
        StatusCode::INTERNAL_SERVER_ERROR,
        Some(user),
        deposit_shell::pages::problem::unavailable(
            &format!(
                "The editor could not reach its database, so this {} is not showing what it should. Try again; if it \
             keeps happening, the service needs attention.",
                surface.noun
            ),
            user.viewer().menu.home(),
        ),
    )
}

/// The query a type-ahead search sends: the picker it is for and what was typed. Both `Option`s
/// and no other key is read (Datastar adds its own), so a malformed request is a 404 or an empty
/// result rather than a 400, which would drop the response and fire the page's telemetry error
/// listener.
#[derive(Debug, serde::Deserialize)]
pub(crate) struct SearchParams {
    pub(crate) r#for: Option<String>,
    pub(crate) q: Option<String>,
}

const MAX_PICKER_NAME: usize = 200;

/// The field id a search's `for` starts with, when it is a picker name a form can have: at most
/// [`MAX_PICKER_NAME`] characters of `[A-Za-z0-9._-]`. The name is echoed into markup and a
/// JavaScript string, so nothing else is let through; the caller still checks the root is a field
/// of its own form.
pub(crate) fn picker_root(name: &str) -> Option<&str> {
    if name.len() > MAX_PICKER_NAME || !name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    {
        return None;
    }
    name.split('.').next()
}

/// The agent ids `field`'s stored value holds: the contributors of the attribution rows, the ids
/// of the agent rows, and none for a shape whose agents an append search does not add.
fn stored_agent_ids(field: &registry::Field, draft: &ProjectDraft) -> Vec<String> {
    let rows = draft
        .get(field.id)
        .and_then(serde_json::Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    match field.shape {
        Some(Shape::AttributionRows) => rows
            .iter()
            .filter_map(|row| row.get("contributor").and_then(serde_json::Value::as_str))
            .map(str::to_string)
            .collect(),
        Some(Shape::AgentRows) => rows.iter().filter_map(serde_json::Value::as_str).map(str::to_string).collect(),
        _ => Vec::new(),
    }
}

/// The answer to a type-ahead search for the picker `unique` of `field`: the results fragment,
/// 200 for every `query`, nothing written.
///
/// An append search (`unique` as `append_unique` makes it) excludes the agents `field` holds and
/// offers to append them; every other picker excludes nothing and offers a choice. Appending is
/// valid only for attribution and agent rows, so a forged `.new` on any other field is answered
/// with an empty container, never with an option that appends. `propose` adds the propose buttons
/// to an empty result, where the form dispatches them.
pub(crate) fn agent_search_response(
    unique: &str,
    field: &registry::Field,
    draft: &ProjectDraft,
    agents: &AgentScope<'_>,
    query: Option<&str>,
    propose: bool,
) -> Response {
    let appending = appended_field(unique) == Some(field.id);
    let appendable = matches!(field.shape, Some(Shape::AttributionRows | Shape::AgentRows));
    let forged = appended_field(unique).is_some() && !(appending && appendable);
    let held = if appending && appendable {
        stored_agent_ids(field, draft)
    } else {
        Vec::new()
    };
    let exclude: Vec<&str> = held.iter().map(String::as_str).collect();
    let query = if forged { "" } else { query.unwrap_or_default() };
    let results = agent_results(unique, query, agents, &exclude, propose);
    (StatusCode::OK, axum::response::Html(results.into_string())).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_write_is_sent_back_to_the_page_it_belongs_to() {
        let page = |uri: &str| page_of(&uri.parse::<Uri>().expect("a uri"));
        assert_eq!(page("/editor/review/0801"), "/editor/review/0801");
        assert_eq!(
            page("/editor/projects/0801/sections/dataset"),
            "/editor/projects/0801/sections/dataset"
        );
        assert_eq!(
            page("/editor/projects/0801/sections/dataset/fields/keywords/add"),
            "/editor/projects/0801/sections/dataset"
        );
        assert_eq!(
            page("/editor/projects/0801/entities/person-1/fields/sameAs/r0/remove"),
            "/editor/projects/0801/entities/person-1"
        );
        assert_eq!(
            page("/editor/projects/0801/entities/person-1?section=contributors"),
            "/editor/projects/0801/entities/person-1?section=contributors"
        );
    }

    /// Walks the real route table, so a `POST` route added without [`Enhanced`] is caught: every
    /// route either serves no `POST` (405), is one of the plain-post forms, or refuses a post
    /// without [`DATASTAR_REQUEST`] with a `303` to its page and nothing stored.
    #[tokio::test]
    async fn every_datastar_write_refuses_a_plain_post_and_stores_nothing() {
        use editor_core::records::{Submission, SubmissionState};
        use editor_core::repository::{DraftRepository, EntityProposalRepository, SubmissionRepository};
        use editor_ports::Group;
        use jiff::Timestamp;
        use tower::ServiceExt;
        use uuid::Uuid;

        use crate::fixtures::{a_session, a_user, location, post, test_app, test_state, with_cookie, SESSION};

        // Plain `<form method="post">` forms, which answer a post without the header by design;
        // posting them here would create or remove a project.
        const PLAIN_POSTS: [&str; 3] = [
            "/editor/projects/new",
            "/editor/projects/{shortcode}/remove",
            "/editor/approved/{id}/discard",
        ];
        const DATASTAR_WRITES: [&str; 9] = [
            "/editor/projects/{shortcode}/sections/{section}",
            "/editor/projects/{shortcode}/sections/{section}/fields/{field}/add",
            "/editor/projects/{shortcode}/sections/{section}/fields/{field}/{key}/remove",
            "/editor/projects/{shortcode}/entities/{proposal}",
            "/editor/projects/{shortcode}/entities/{proposal}/fields/{field}/add",
            "/editor/projects/{shortcode}/entities/{proposal}/fields/{field}/{key}/remove",
            "/editor/review/{shortcode}",
            "/editor/review/{shortcode}/fields/{field}/add",
            "/editor/review/{shortcode}/fields/{field}/{key}/remove",
        ];

        let (state, _) = test_state("plain-post-every-route").await;
        let app = test_app(&state);
        let depositor = a_user(&state, "d@example.test", "A Depositor", Group::Depositor, &["0801d"]).await;
        let depositor_session = a_session(&state, depositor.id).await;
        let mut propose = post("/editor/projects/0801d/sections/overview", "intent=propose-person");
        propose
            .headers_mut()
            .insert(DATASTAR_REQUEST, "true".parse().expect("a header value"));
        app.clone()
            .oneshot(with_cookie(propose, SESSION, &depositor_session))
            .await
            .expect("the request should complete");
        let proposal = EntityProposalRepository::list_for_shortcode(&*state.editor, "0801d")
            .await
            .expect("read")
            .into_iter()
            .next()
            .expect("a proposal")
            .entity_id;
        SubmissionRepository::create(
            &*state.editor,
            &Submission {
                id: Uuid::new_v4(),
                shortcode: "0801d".to_string(),
                payload: "{}".to_string(),
                state: SubmissionState::Submitted,
                submitted_by: Some(depositor.id),
                submitted_at: Timestamp::now(),
                reviewed_by: None,
                reviewed_at: None,
                reviewer_note: None,
                review_state: None,
            },
        )
        .await
        .expect("the submission should store");
        // RDU passes both `Authenticated` and `Rdu`, so every write reaches `Enhanced`.
        let rdu = a_user(&state, "rdu@example.test", "A Reviewer", Group::Rdu, &[]).await;
        let session = a_session(&state, rdu.id).await;

        let snapshot = || async {
            format!(
                "{:?} {:?} {:?}",
                DraftRepository::find(&*state.editor, "0801d").await.expect("read"),
                EntityProposalRepository::list_for_shortcode(&*state.editor, "0801d")
                    .await
                    .expect("read"),
                SubmissionRepository::find_by_shortcode(&*state.editor, "0801d")
                    .await
                    .expect("read"),
            )
        };
        let before = snapshot().await;

        let mut refused = Vec::new();
        for (template, _) in crate::routes::routes() {
            if PLAIN_POSTS.contains(&template) {
                continue;
            }
            let uri = template
                .replace("{shortcode}", "0801d")
                .replace("{section}", "overview")
                .replace("{proposal}", &proposal)
                .replace("{field}", "givenNames")
                .replace("{key}", "r0")
                .replace("{id}", &Uuid::nil().to_string());
            let response = app
                .clone()
                .oneshot(with_cookie(post(&uri, "intent=save"), SESSION, &session))
                .await
                .expect("the request should complete");
            if response.status() == StatusCode::METHOD_NOT_ALLOWED {
                continue;
            }
            assert_eq!(response.status(), StatusCode::SEE_OTHER, "{template}");
            let page = uri.find("/fields/").map_or(uri.as_str(), |at| &uri[..at]);
            assert_eq!(location(&response).as_deref(), Some(page), "{template}");
            refused.push(template);
        }
        assert_eq!(refused, DATASTAR_WRITES);
        assert_eq!(snapshot().await, before, "nothing was stored");
    }
}
