//! The answer for what DaTEI knows and cannot serve yet: status 503, shaped as `cpe-server`'s. Its
//! text names an update too: a project answers it while its first model builds, at start-up after a
//! deploy or when an announcement adds it.
//!
//! Before discovery every path, and afterwards a pending or failed project's prefix, answer 503
//! with `Retry-After` and `Cache-Control: no-store`, so that no client and no cache takes the
//! answer for a missing page. 404 is kept for an Unknown project, which is not there.

use axum::http::{header, StatusCode};
use axum::response::{Html, IntoResponse, Response};

/// Seconds a client is asked to wait before it asks again.
const RETRY_AFTER: &str = "30";

/// A plain page in English that references no URL: no stylesheet, script, font, image or link.
/// Before discovery every path is answered with it, the static files included, so anything it
/// asked for would be answered 503 too.
const PAGE: &str = concat!(
    "<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\">",
    "<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">",
    "<title>DaTEI — temporarily unavailable</title><style>",
    "body{margin:0;font:1rem/1.5 system-ui,sans-serif;color:#1c1b19;background:#f7f4ee}",
    "main{max-width:34rem;margin:0 auto;padding:4rem 1.5rem}",
    "h1{margin:0 0 1rem;font-size:1.5rem;line-height:1.25}",
    "p{margin:0}",
    "</style></head><body><main><h1>Temporarily unavailable</h1>",
    "<p>This part of the site is being updated or could not be loaded. Please try again shortly.</p>",
    "</main></body></html>",
);

/// The 503 response. It takes nothing from the request, so it can echo nothing.
pub(crate) fn response() -> Response {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        [(header::RETRY_AFTER, RETRY_AFTER), (header::CACHE_CONTROL, "no-store")],
        Html(PAGE),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_references_no_url() {
        for reference in [
            "href", "src", "url(", "@import", "<link", "<script", "<img", "<a ", "http", "//",
        ] {
            assert!(!PAGE.contains(reference), "the page holds {reference:?}");
        }
        assert_eq!(PAGE.matches("<h1>").count(), 1);
        assert!(!PAGE.contains("http-equiv"), "no refresh");
    }
}
