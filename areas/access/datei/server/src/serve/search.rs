//! The reader search page: `/{project}/search`, rendered from the page
//! model ([`datei_web::presenter::search_page`]).

use std::sync::Arc;
use std::time::Instant;

use axum::extract::{RawQuery, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::Extension;
use datei_web::presenter::search::*;
use datei_web::presenter::search_page::{page_model, query_model};
use datei_web::presenter::search_url::SearchRequest;
use datei_web::presenter::Edition;
use datei_web::viewer::focus::Focus;

use super::{not_found_response, Params, Project, ServeState};
use crate::search_service::{HelpFacts, SearchFailure, RETRY_AFTER_SECS};

/// `GET /{project}/search` — the search form, its filters and the search's
/// state. 404 when the project is not published or has no search.
pub(super) async fn search_handler(
    State(state): State<Arc<ServeState>>,
    Extension(gated): Extension<Arc<Project>>,
    Params(project): Params<String>,
    RawQuery(query): RawQuery,
) -> Response {
    let arrived = Instant::now();
    let Some(target) = gated.search(&state.search_service) else {
        return not_found_response();
    };
    let root = gated.root.clone();
    let edition = Edition {
        root: &root,
        title: &target.title,
        links: gated.header_links(),
        theme: gated.page_theme(),
        labels: gated.labels(),
    };
    let raw = query.as_deref().unwrap_or("");
    let focus = Focus::from_raw_query(raw);
    let (request, url_notices) = SearchRequest::parse(raw);
    if let Some(scope) = request.scope.as_deref() {
        if let Some(response) = gated.not_found_unless_published(scope) {
            return response;
        }
    }
    let page = target
        .service
        .run(target.db, target.project.clone(), request, url_notices, arrived)
        .await;
    let label = |request: &SearchRequest| {
        let scope = request.scope.as_deref()?;
        target.project.scope(scope).map(|s| s.label.clone())
    };
    let facts = target.project.help_facts();
    match page {
        Ok(page) => {
            let model = page_model(&state.base, &project, &target.project, &page);
            let label = label(&page.request);
            Html(answer_page(&edition, label.as_deref(), &model, &page.request, &focus, &facts).into_string())
                .into_response()
        }
        // The form keeps what the reader asked, as the search would have
        // read it.
        Err(failure) => {
            let request = target.project.validated(SearchRequest::parse(raw).0, &mut Vec::new());
            failure_response(&edition, label(&request).as_deref(), &request, failure, &facts)
        }
    }
}

/// The status and message of a search that could not be carried out.
fn failure_message(failure: SearchFailure) -> (StatusCode, &'static str) {
    match failure {
        SearchFailure::Busy => (StatusCode::SERVICE_UNAVAILABLE, "Search is busy, please try again in a moment."),
        SearchFailure::Internal => (StatusCode::INTERNAL_SERVER_ERROR, "The search could not be carried out."),
    }
}

/// `response` as a failure's answer: never cached; a busy server says
/// when to retry.
fn failure_headers(mut response: Response, failure: SearchFailure) -> Response {
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    if failure == SearchFailure::Busy {
        response
            .headers_mut()
            .insert(header::RETRY_AFTER, HeaderValue::from(RETRY_AFTER_SECS));
    }
    response
}

/// The answer to a search that could not be carried out: the search page
/// with the form and why, never cached; a busy server says when to retry.
fn failure_response(
    edition: &Edition<'_>,
    label: Option<&str>,
    request: &SearchRequest,
    failure: SearchFailure,
    facts: &HelpFacts<'_>,
) -> Response {
    let (status, message) = failure_message(failure);
    let shown = Shown {
        label,
        query: &query_model(request),
        request,
        notices: &[],
        filters: &[],
        focus: &Focus::default(),
        results: Some(message_box(message, None)),
        facts,
    };
    failure_headers(
        (status, Html(search_page(edition, shown).into_string())).into_response(),
        failure,
    )
}

/// `GET /{project}/search/popover` — the search of the query as a
/// fragment for the reading page's popover: the notices, the filters and
/// the results or the message of its state. The fragment replaces the popover's `.popover-results`,
/// so its root mounts anew each time and its `data-init` focuses the popover.
/// Failures answer 200 with their message, so Datastar patches it; their
/// no-store and retry headers stay. 404 when the project is not published
/// or has no search.
pub(super) async fn popover_handler(
    State(state): State<Arc<ServeState>>,
    Extension(gated): Extension<Arc<Project>>,
    Params(project): Params<String>,
    RawQuery(query): RawQuery,
) -> Response {
    let arrived = Instant::now();
    let Some(target) = gated.search(&state.search_service) else {
        return not_found_response();
    };
    let raw = query.as_deref().unwrap_or("");
    let (request, url_notices) = SearchRequest::parse(raw);
    if let Some(scope) = request.scope.as_deref() {
        if let Some(response) = gated.not_found_unless_published(scope) {
            return response;
        }
    }
    let page = target
        .service
        .run(target.db, target.project.clone(), request, url_notices, arrived)
        .await;
    match page {
        Ok(page) => {
            let model = page_model(&state.base, &project, &target.project, &page);
            let (notices, content) = answer_content(&model, gated.labels());
            (
                [("datastar-selector", POPOVER_TARGET), ("datastar-mode", "replace")],
                Html(popover_fragment(&notices, &model.filters, content).into_string()),
            )
                .into_response()
        }
        Err(failure) => {
            let (_, message) = failure_message(failure);
            let fragment = popover_fragment(&[], &[], Some(message_box(message, None)));
            failure_headers(
                (
                    [("datastar-selector", POPOVER_TARGET), ("datastar-mode", "replace")],
                    Html(fragment.into_string()),
                )
                    .into_response(),
                failure,
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use datei_web::presenter::project_root::ProjectRoot;
    use datei_web::presenter::search_service::NotesIndexed;
    use datei_web::presenter::Base;

    use super::*;

    static DEFAULT_LABELS: datei_web::ir::ui_labels::UiLabels = datei_web::ir::ui_labels::UiLabels::DEFAULT;

    static ROOT: std::sync::LazyLock<ProjectRoot> =
        std::sync::LazyLock::new(|| ProjectRoot::new(&Base::default(), "bibles"));

    fn edition() -> Edition<'static> {
        Edition {
            root: &ROOT,
            title: "Bibles",
            links: Vec::new(),
            theme: None,
            labels: &DEFAULT_LABELS,
        }
    }

    async fn body(response: Response) -> String {
        let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024).await.expect("body");
        String::from_utf8(bytes.to_vec()).expect("utf-8")
    }

    #[tokio::test]
    async fn a_failed_search_answers_500_uncached_with_the_form() {
        let response = failure_response(
            &edition(),
            None,
            &SearchRequest::new("luz"),
            SearchFailure::Internal,
            &facts(&[], &[]),
        );
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        let html = body(response).await;
        assert!(html.contains(r#"<p class="message-text">The search could not be carried out.</p>"#));
        assert!(html.contains(r#"value="luz""#));
    }

    #[tokio::test]
    async fn a_busy_search_answers_503_with_when_to_retry() {
        let response = failure_response(
            &edition(),
            None,
            &SearchRequest::new("luz"),
            SearchFailure::Busy,
            &facts(&[], &[]),
        );
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(response.headers()[header::RETRY_AFTER], RETRY_AFTER_SECS.to_string());
    }

    #[tokio::test]
    async fn a_failed_view_scoped_search_keeps_its_label_and_scope() {
        let request = SearchRequest { scope: Some("letters".into()), ..SearchRequest::new("luz") };
        let response = failure_response(
            &edition(),
            Some("Search the letters"),
            &request,
            SearchFailure::Busy,
            &facts(&[], &[]),
        );
        let html = body(response).await;
        assert!(html.contains(r#"<h1 class="site-heading" data-datei-part="header-heading">Search the letters</h1>"#));
        assert!(html.contains(r#"<input type="hidden" name="scope" value="letters">"#));
    }

    fn facts<'a>(substitutions: &[(&'a str, &'a str)], escapable: &[char]) -> HelpFacts<'a> {
        HelpFacts {
            substitutions: substitutions.to_vec(),
            escapable: escapable.to_vec(),
            notes: NotesIndexed::None,
        }
    }
}
