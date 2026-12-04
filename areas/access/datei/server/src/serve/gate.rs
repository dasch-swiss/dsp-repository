//! The project gate: one middleware over every route and the fallback, which reads the project
//! state once per request. A path under a served project's prefix reaches its handler with the
//! project as an `Extension<Arc<Project>>`, and, when the project is hidden, every answer carries
//! `X-Robots-Tag: noindex, nofollow` (`areas/access/CONTEXT.md`, hidden projects). A first segment
//! that names no served project is an Unknown project: 404 with `Cache-Control: no-store` and no
//! robots header, whatever the hidden set holds. `_static` is no project.

use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::{header, HeaderName, HeaderValue};
use axum::middleware::Next;
use axum::response::Response;

use super::ServeState;

const X_ROBOTS_TAG: HeaderName = HeaderName::from_static("x-robots-tag");

pub(super) async fn layer(State(state): State<Arc<ServeState>>, mut request: Request, next: Next) -> Response {
    let path = request.uri().path().trim_start_matches('/');
    let first = path.split('/').next().unwrap_or("");
    match first {
        // `_static` alone would match `/{project}` without a project to hand it: DaTEI's 404.
        "_static" if path == first => return super::not_found_response(),
        "" | "_static" => return next.run(request).await,
        _ => {}
    }
    let Some(project) = state.projects.get(first).cloned() else {
        return unknown_project();
    };
    let hidden = project.hidden;
    request.extensions_mut().insert(project);
    let mut response = next.run(request).await;
    if hidden {
        response
            .headers_mut()
            .insert(X_ROBOTS_TAG, HeaderValue::from_static("noindex, nofollow"));
    }
    response
}

/// An Unknown project's answer: DaTEI's 404, never cached, since the project may be served after
/// the next activation.
fn unknown_project() -> Response {
    let mut response = super::not_found_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}
