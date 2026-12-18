//! `EditorState`, and the response glue around `deposit-shell`'s pages.

/// Shared state for the editor's handlers. Cheap to clone: everything heavy is behind an `Arc`.
#[derive(Clone)]
pub(crate) struct EditorState {
    /// Unhashed in dev, content-hashed in release.
    pub(crate) css_href: String,
    /// The editor's store, behind its ports, so a test can make a chosen storage call fail.
    pub(crate) editor: std::sync::Arc<dyn editor_core::repository::EditorRepositories>,
    /// Who a request's session belongs to, for the editor's extractors (`handlers::auth`). The
    /// editor reads no identity table: this port and [`Self::directory`] are what it asks.
    pub(crate) authenticator: std::sync::Arc<dyn editor_ports::Authenticator>,
    /// The names behind the account ids the editor's records hold.
    pub(crate) directory: std::sync::Arc<dyn editor_ports::UserDirectory>,
    /// The published project set, read once at startup from `EDITOR_DATA_DIR`. An immutable
    /// snapshot, so not behind a port.
    pub(crate) published: std::sync::Arc<editor_core::published::PublishedProjects>,
    /// The `temporalCoverage` resolution tables, read once at startup from `EDITOR_DATA_DIR`:
    /// the same tables `access-server validate` and `dpe-api-oai` decide with. Empty without a
    /// data directory, which refuses every free-text period at submit (the fail-safe way).
    pub(crate) temporal: std::sync::Arc<TemporalTables>,
    /// The persons and organizations a project may refer to by id, read once at startup from
    /// `EDITOR_DATA_DIR`. Empty makes every agent reference unresolvable.
    pub(crate) agents: std::sync::Arc<editor_core::agents::Agents>,
}

/// The two tables `unresolved_temporal_coverage` reads, kept together because two adjacent
/// map arguments are silently swappable.
#[derive(Default)]
pub(crate) struct TemporalTables {
    pub(crate) periods: std::collections::HashMap<String, shared_metadata::w3cdtf::W3cdtfRange>,
    pub(crate) enrichment: std::collections::HashMap<String, shared_metadata::temporal_enrichment::EnrichedDate>,
}

/// Render a page inside the document shell: the one place a `Markup` becomes a `Response`.
///
/// `viewer` is the signed-in account; the header shows its display name, never its address: it is
/// on every page and in every screenshot of one.
pub(crate) fn render(
    state: &EditorState,
    title: &str,
    status: axum::http::StatusCode,
    viewer: Option<&crate::handlers::auth::Account>,
    content: maud::Markup,
) -> axum::response::Response {
    use axum::response::IntoResponse;

    let traceparent = crate::traceparent::extract_traceparent();
    let body = deposit_shell::view::page(
        title,
        traceparent.as_deref(),
        &state.css_href,
        viewer.map(crate::handlers::auth::Account::viewer),
        content,
    );
    (status, axum::response::Html(body.into_string())).into_response()
}

/// A 403 rendered as a page, so it is not a dead end. Only authenticated requests reach it,
/// so the header renders signed in.
pub(crate) fn forbidden(
    state: &EditorState,
    viewer: &crate::handlers::auth::Account,
    message: &str,
) -> axum::response::Response {
    render(
        state,
        "No access — DaSCH Metadata Editor",
        axum::http::StatusCode::FORBIDDEN,
        Some(viewer),
        deposit_shell::pages::forbidden::forbidden(message, viewer.home()),
    )
}

/// `GET /`. The shell's logo links here from every page: each account goes to its home, an
/// account in `rdu` or `depositor` to `/editor/projects`, one that is only Staff to the VRE bridge.
pub(crate) async fn root(viewer: Option<crate::handlers::auth::AnyAccount>) -> axum::response::Response {
    use axum::response::{IntoResponse, Redirect};

    let Some(crate::handlers::auth::AnyAccount(account)) = viewer else {
        return Redirect::to(&deposit_shell::sign_in::login_url(None)).into_response();
    };
    Redirect::to(account.home().href).into_response()
}

/// `GET /editor` and `GET /editor/`: a `303` to the project list, a page choice rather than a
/// moved resource, as [`root`] answers. Takes no extractor: the project list decides who may see
/// it.
pub(crate) async fn editor_home() -> axum::response::Redirect {
    axum::response::Redirect::to(deposit_shell::apps::editor_path!("/projects"))
}

/// An instant as a page shows it: UTC, and labelled so. Shared so the surfaces that render
/// one cannot disagree on the format.
pub(crate) fn format_instant(at: chrono::DateTime<chrono::Utc>) -> String {
    at.format("%Y-%m-%d %H:%M UTC").to_string()
}

/// An instant's time of day with no date, for a status such as "Saved at" that only ever shows a
/// moment of the current visit, labelled UTC as [`format_instant`]'s is.
pub(crate) fn format_time(at: chrono::DateTime<chrono::Utc>) -> String {
    at.format("%H:%M UTC").to_string()
}

/// Every created project's registration, by its stored key.
pub(crate) async fn created_projects(
    state: &EditorState,
) -> Result<
    std::collections::BTreeMap<String, editor_core::records::CreatedProject>,
    editor_core::repository::RepositoryError,
> {
    Ok(editor_core::repository::CreatedProjectRepository::list(&*state.editor)
        .await?
        .into_iter()
        .map(|project| (project.shortcode.clone(), project))
        .collect())
}

/// A project's shortcode spelling (`080C`) and name as RDU's lists and pages show them, from the
/// stored, folded key (`080c`): the published set's; for a created project, the rule
/// `/editor/projects` uses ([`editor_core::creation::shown`]) over `draft`, the payload the row is
/// about, and the registration; otherwise the key and no name. One copy, shared by `review` and
/// `approved`.
pub(crate) fn project_label(
    state: &EditorState,
    created: &std::collections::BTreeMap<String, editor_core::records::CreatedProject>,
    stored: &str,
    draft: Option<&editor_core::draft::ProjectDraft>,
) -> (String, Option<String>) {
    if let Some(project) = state.published.get(stored) {
        return (project.shortcode.clone(), Some(project.name.clone()));
    }
    match created.get(stored) {
        Some(project) => (
            editor_core::creation::shown(draft, "shortcode", &project.shortcode).to_string(),
            Some(editor_core::creation::shown(draft, "name", &project.name).to_string()),
        ),
        None => (stored.to_string(), None),
    }
}

/// A 404 for a project or account id that names nothing. Always renders signed out, as the
/// root's fallback does.
pub(crate) fn not_found(state: &EditorState, viewer: &crate::handlers::auth::Account) -> axum::response::Response {
    render(
        state,
        "Page not found — DaSCH Metadata Editor",
        axum::http::StatusCode::NOT_FOUND,
        None,
        deposit_shell::pages::not_found::not_found(viewer.home()),
    )
}

#[cfg(test)]
mod tests {

    use super::*;
    use crate::fixtures;

    #[tokio::test]
    async fn forbidden_renders_the_page_shell_with_a_403_and_a_way_out() {
        // The reader is signed in, so the header renders their name and a way out.
        let (state, _) = fixtures::test_state("forbidden").await;
        let account = crate::handlers::auth::Account::for_test("A Depositor");
        let response = forbidden(&state, &account, "This project is not assigned to your account.");
        assert_eq!(response.status(), axum::http::StatusCode::FORBIDDEN);
        let body = fixtures::body_string(response).await;
        assert!(body.starts_with("<!DOCTYPE html>"), "{body}");
        assert!(body.contains("This project is not assigned to your account."), "{body}");
        assert!(body.contains(r#"<a href="/editor/projects""#), "{body}");
        assert!(body.contains("A Depositor"), "{body}");
    }

    async fn root_as(groups: Option<&[editor_ports::Group]>) -> axum::http::Response<axum::body::Body> {
        use tower::ServiceExt;

        let (state, _) = fixtures::test_state("root").await;
        let mut request = fixtures::get("/");
        if let Some(groups) = groups {
            let held = groups.iter().copied().collect();
            let user = fixtures::a_user_in(&state, "A Reader", held, &["0801"]).await;
            let session = fixtures::a_session(&state, user.id).await;
            request = fixtures::with_cookie(request, fixtures::SESSION, &session);
        }
        fixtures::test_app(&state)
            .oneshot(request)
            .await
            .expect("the request should complete")
    }

    #[tokio::test]
    async fn test_root_signed_out_redirects_to_login() {
        let response = root_as(None).await;
        assert_eq!(response.status(), axum::http::StatusCode::SEE_OTHER);
        assert_eq!(fixtures::location(&response).as_deref(), Some("/login"));
    }

    #[tokio::test]
    async fn test_root_rdu_and_depositor_redirect_to_projects() {
        use editor_ports::Group::{Depositor, Rdu, Staff};
        for groups in [&[Staff, Rdu][..], &[Depositor], &[Depositor, Staff]] {
            let response = root_as(Some(groups)).await;
            assert_eq!(response.status(), axum::http::StatusCode::SEE_OTHER, "{groups:?}");
            assert_eq!(fixtures::location(&response).as_deref(), Some("/editor/projects"), "{groups:?}");
        }
    }

    #[tokio::test]
    async fn test_root_staff_only_redirects_to_the_vre_bridge() {
        let response = root_as(Some(&[editor_ports::Group::Staff])).await;
        assert_eq!(response.status(), axum::http::StatusCode::SEE_OTHER);
        assert_eq!(fixtures::location(&response).as_deref(), Some("/vre-bridge"));
    }

    #[tokio::test]
    async fn test_editor_pages_carry_the_bridge_link_exactly_for_staff_accounts() {
        use editor_ports::Group::{Depositor, Rdu, Staff};
        use tower::ServiceExt;

        let (state, _) = fixtures::test_state("bridge-link").await;
        let app = fixtures::test_app(&state);
        for (groups, menu_hrefs, linked) in [
            (&[Staff][..], &[][..], true),
            (
                &[Staff, Rdu],
                &[
                    "/editor/projects",
                    "/editor/review",
                    "/editor/approved",
                    "/editor/depositors",
                ],
                true,
            ),
            (&[Depositor, Staff], &["/editor/projects"], true),
            (&[Depositor], &["/editor/projects"], false),
        ] {
            let user = fixtures::a_user_in(&state, "A Reader", groups.iter().copied().collect(), &["0801"]).await;
            let session = fixtures::a_session(&state, user.id).await;
            let request = fixtures::with_cookie(fixtures::get("/editor/projects"), fixtures::SESSION, &session);
            let body = fixtures::body_string(app.clone().oneshot(request).await.unwrap()).await;
            assert_eq!(
                body.contains(r#"<a href="/vre-bridge" class="text-sm"#),
                linked,
                "{groups:?}: {body}"
            );
            let menu = body
                .split(r#"<nav aria-label="Main""#)
                .nth(1)
                .map(|nav| &nav[..nav.find("</nav>").unwrap()]);
            let shown: Vec<&str> = menu
                .map(|nav| {
                    nav.split(r#"href=""#)
                        .skip(1)
                        .map(|rest| &rest[..rest.find('"').unwrap()])
                        .collect()
                })
                .unwrap_or_default();
            assert_eq!(shown, menu_hrefs, "{groups:?}");
        }
    }

    #[tokio::test]
    async fn test_editor_status_pages_link_staff_to_the_bridge_and_others_to_projects() {
        let (state, _) = fixtures::test_state("status-home").await;
        let mut parts = axum::http::Request::builder().uri("/x").body(()).unwrap().into_parts().0;
        for (role, link) in [
            (
                editor_ports::Group::Staff,
                r#"<a href="/vre-bridge" class="text-primary-600 underline underline-offset-2">Go to the VRE Bridge</a>"#,
            ),
            (
                editor_ports::Group::Depositor,
                r#"<a href="/editor/projects" class="text-primary-600 underline underline-offset-2">Go to your projects</a>"#,
            ),
            (
                editor_ports::Group::Rdu,
                r#"<a href="/editor/projects" class="text-primary-600 underline underline-offset-2">Go to your projects</a>"#,
            ),
        ] {
            let user = fixtures::a_user(&state, "x@x.test", "A Reader", role, &[]).await;
            let session = fixtures::a_session(&state, user.id).await;
            parts.headers.insert(
                axum::http::header::COOKIE,
                format!("{}={session}", fixtures::SESSION).parse().unwrap(),
            );
            let crate::handlers::auth::AnyAccount(account) =
                <crate::handlers::auth::AnyAccount as axum::extract::OptionalFromRequestParts<EditorState>>::from_request_parts(&mut parts, &state)
                    .await
                    .unwrap()
                    .expect("a live session");
            for response in [forbidden(&state, &account, "nope"), not_found(&state, &account)] {
                let body = fixtures::body_string(response).await;
                assert!(body.contains(link), "{role}: {body}");
            }
        }
    }
}
