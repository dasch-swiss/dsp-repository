//! `{base}/_static/{*path}`: the chrome stylesheet (`style.css`), the Datastar client
//! (`datastar.js`) and the bundled fonts (`fonts/{file}`), from a fixed table. A path the table
//! does not hold is DaTEI's 404, so nothing is read from a path a request names.

use std::sync::Arc;

use axum::extract::State;
use axum::http::{header, HeaderValue};
use axum::response::{IntoResponse, Response};
use datei_web::output::bundled_fonts;

use super::{not_found_response, Params, ServeState, PRESENTER_CSS};

/// The policy of a static file: it runs nothing and loads nothing, as CPE sends it on its assets.
pub(crate) const ASSET_CSP: &str = "default-src 'none'; style-src 'unsafe-inline'; sandbox";

/// The vendored Datastar client, CPE's `public/vendor/datastar.js` (ADR-0007, seam rule 1).
pub(crate) const DATASTAR_JS: &[u8] = include_bytes!("../../../../cpe/public/vendor/datastar.js");

pub(super) async fn handler(State(state): State<Arc<ServeState>>, Params(path): Params<String>) -> Response {
    let mut response = match path.as_str() {
        "style.css" => ([(header::CONTENT_TYPE, "text/css; charset=utf-8")], PRESENTER_CSS).into_response(),
        "datastar.js" => ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8")], DATASTAR_JS).into_response(),
        _ => {
            let font = path
                .strip_prefix("fonts/")
                .and_then(|file| bundled_fonts::asset(file, &state.base().statics()));
            match font {
                Some((content_type, bytes)) => (
                    [
                        (header::CONTENT_TYPE, content_type),
                        (header::CACHE_CONTROL, bundled_fonts::CACHE_CONTROL),
                    ],
                    bytes,
                )
                    .into_response(),
                None => return not_found_response(),
            }
        }
    };
    let headers = response.headers_mut();
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(ASSET_CSP));
    response
}
