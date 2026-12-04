//! The unit filter's list: `/{project}/{view}/units?q=…`, the fragment the
//! filter's input requests as the reader focuses or types in it.

use std::collections::HashMap;
use std::sync::Arc;

use axum::extract::{Query, RawQuery};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};
use axum::Extension;
use datei_web::ir::readonly::ReadDb;
use datei_web::presenter::reading_state::ReadingState;
pub use datei_web::presenter::unit_list::*;
use datei_web::viewer::carried_query::{CarriedQuery, PanelSet};
use datei_web::viewer::focus::Focus;
use datei_web::viewer::{HighlightSpec, RequestParams};

use super::{finder, not_found_response, unit_labels, Params, Project, ProjectTarget};

/// `GET /{project}/{view}/units` — the view's units whose label contains
/// `q`, as links carrying the reading state. 404 when the project or view
/// is not published or the view has no unit filter.
pub(super) async fn units_handler(
    Extension(gated): Extension<Arc<Project>>,
    Params((_, view)): Params<(String, String)>,
    Query(query): Query<HashMap<String, String>>,
    RawQuery(raw): RawQuery,
) -> Response {
    let ProjectTarget { db, finders, .. } = gated.target();
    if let Some(response) = gated.not_found_unless_published(&view) {
        return response;
    }
    let params = RequestParams::from_query_map(&query);
    let view_slug = view.clone();
    let read = db
        .with_read_conn(move |c| {
            let Some(view_id) = datei_web::ir::db::find_view_id_by_name_in_conn(c, &view_slug)? else {
                return Ok(None);
            };
            if datei_web::ir::view_config::resolve_unit_select_label(c, view_id)?.is_none() {
                return Ok(None);
            }
            let (labels, window_ids) = unit_labels(c, view_id)?;
            let carried = CarriedQuery::for_view(&datei_web::ReadHandle::new(c), view_id, &params.0)?;
            Ok(Some((labels, window_ids, carried, params)))
        })
        .await;
    let (labels, window_ids, carried, params) = match read {
        Ok(Some(read)) => read,
        Ok(None) => return not_found_response(),
        Err(e) => {
            tracing::error!(error = %e, project_id = %gated.shortcode, view = %view, "read unit list");
            return (StatusCode::INTERNAL_SERVER_ERROR, "internal error").into_response();
        }
    };
    let find = match finders.as_deref().and_then(|f| f.view(&view)) {
        Some(finder) => finder::FinderRequest::parse(raw.as_deref().unwrap_or(""), finder).0,
        None => finder::FinderRequest::default(),
    };
    let reading = ReadingState {
        // The panel is the page's to validate; the link only carries it.
        carried: carried.with_panel(PanelSet { finder: true, toc: true, toc_own: true }, &params.0),
        highlight: HighlightSpec::from_query_map(&query),
        find,
        focus: Focus::default(),
        n: query.get("n").and_then(|n| n.parse().ok()).unwrap_or(0),
        window_id: None,
    };
    let root = gated.root.clone();
    let typed = query.get(TEXT_PARAM).map(String::as_str).unwrap_or("");
    (
        [
            ("datastar-selector", format!("#{LIST_ID}")),
            ("datastar-mode", "inner".to_string()),
        ],
        Html(unit_links(&root, &view, &reading, &labels, &window_ids, typed).into_string()),
    )
        .into_response()
}
