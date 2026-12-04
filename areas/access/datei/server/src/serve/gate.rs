//! The project gate: one middleware over every route and the fallback, which reads the project
//! state once per request. Before discovery every path answers 503. A path under a ready
//! project's prefix reaches its handler with the project as an `Extension<Arc<Project>>`; one
//! under a pending or failed project's prefix answers 503. When the project is hidden, every
//! answer under its prefix carries `X-Robots-Tag: noindex, nofollow` (`areas/access/CONTEXT.md`,
//! hidden projects). A first segment that discovery did not list is an Unknown project: 404 with
//! `Cache-Control: no-store` and no robots header, whatever the hidden set holds. `_static` is no
//! project.

use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::{header, HeaderName, HeaderValue};
use axum::middleware::Next;
use axum::response::Response;

use super::{unavailable, Admission, ServeState};

const X_ROBOTS_TAG: HeaderName = HeaderName::from_static("x-robots-tag");

pub(super) async fn layer(State(state): State<Arc<ServeState>>, mut request: Request, next: Next) -> Response {
    let path = request.uri().path().trim_start_matches('/');
    let first = path.split('/').next().unwrap_or("");
    let project = match state.admit(first) {
        Admission::NotDiscovered => return unavailable::response(),
        // `_static` alone would match `/{project}` without a project to hand it: DaTEI's 404.
        Admission::NoProject if first == "_static" && path == first => return super::not_found_response(),
        Admission::NoProject => return next.run(request).await,
        Admission::Unknown => return unknown_project(),
        Admission::Unavailable { hidden } => return robots(unavailable::response(), hidden),
        Admission::Ready(project) => project,
    };
    let hidden = project.hidden;
    request.extensions_mut().insert(project);
    robots(next.run(request).await, hidden)
}

/// `response`, with `X-Robots-Tag` when the project is hidden.
fn robots(mut response: Response, hidden: bool) -> Response {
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
