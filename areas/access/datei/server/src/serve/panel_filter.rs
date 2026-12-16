//! The navigation panel's fast filter: `/{project}/{view}/toc?toc-q=…`, the
//! panel's entries narrowed by the typed term, the fragment the filter's
//! input requests as the reader types in it.

use std::collections::HashMap;
use std::sync::Arc;

use axum::extract::{Query, RawQuery};
use axum::response::{Html, IntoResponse, Response};
use axum::Extension;
use datei_web::ir::readonly::ReadDb;
use datei_web::presenter::reading_state::ReadingState;
use datei_web::presenter::{panel_filter_results, PanelBody, PANEL_FILTER_RESULTS};
use datei_web::viewer::carried_query::CarriedQuery;
use datei_web::viewer::focus::Focus;
use datei_web::viewer::{HighlightSpec, RequestParams};

use super::{
    carried_find, internal_error_response, not_found_response, read_panel, resolve_unit, unit_labels, Params, Project,
    ProjectTarget, ReadPanel, UnitAddress,
};

/// `GET /{project}/{view}/toc` — the entries of the navigation panel of
/// the unit the query addresses (`w`, `n`, as the reading routes take
/// them), narrowed by `toc-q` and linking with the carried reading state,
/// for the fast filter's region. 404 when the project or view is not
/// published, the unit is unknown, or the view's panel has no fast filter.
pub(super) async fn results_handler(
    Extension(gated): Extension<Arc<Project>>,
    Params((_, view)): Params<(String, String)>,
    Query(query): Query<HashMap<String, String>>,
    RawQuery(raw): RawQuery,
) -> Response {
    let ProjectTarget { db, finders, views, .. } = gated.target();
    if let Some(response) = gated.not_found_unless_published(&view) {
        return response;
    }
    let root = gated.root.clone();
    let links = datei_web::viewer::entity_links::EntityLinks::presenter(root.project(), views.into_iter().collect());
    let (find, _, has_finder) = carried_find(finders.as_deref(), &view, raw.as_deref().unwrap_or(""));
    let address = UnitAddress::from_query_map(0, &query);
    let highlight = HighlightSpec::from_query_map(&query);
    let params = RequestParams::from_query_map(&query);
    let (view_slug, read_root) = (view.clone(), root.clone());
    let group_toggle_label = gated.labels().entries_of().to_string();
    let read = db
        .with_read_conn(move |c| {
            let view_slug = view_slug.as_str();
            let Some(view_id) = datei_web::ir::db::find_view_id_by_name_in_conn(c, view_slug)? else {
                return Ok(None);
            };
            if datei_web::ir::view_config::resolve_panel_filter_label(c, view_id)?.is_none() {
                return Ok(None);
            }
            let Some(n) = resolve_unit(c, view_id, &address)? else {
                return Ok(None);
            };
            let (labels, window_ids) = unit_labels(c, view_id)?;
            if n >= labels.len() {
                return Ok(None);
            }
            let carried = CarriedQuery::for_view(&datei_web::ReadHandle::new(c), view_id, &params.0)?;
            let params = &carried.overlay(&params);
            let base = ReadingState {
                carried,
                highlight,
                find,
                focus: Focus::default(),
                n,
                window_id: window_ids.get(n).cloned(),
            };
            let panel = read_panel(
                c,
                view_id,
                view_slug,
                &read_root,
                &base,
                has_finder,
                params,
                &links,
                &group_toggle_label,
            )?;
            Ok(Some((panel, base)))
        })
        .await;
    let (panel, base) = match read {
        Ok(Some(read)) => read,
        Ok(None) => return not_found_response(),
        Err(e) => {
            tracing::error!(error = %e, project_id = %gated.shortcode, view = %view, "read panel filter");
            return internal_error_response();
        }
    };
    let ReadPanel { toc, toc_name, carried, panel_table, panel_filter, .. } = panel;
    let (Some(_), Some(filter)) = (toc_name, panel_filter) else {
        return not_found_response();
    };
    let state = ReadingState { carried, ..base };
    let body = match &panel_table {
        Some(table) => PanelBody::Table(table),
        None => PanelBody::Toc(&toc),
    };
    (
        [
            ("datastar-selector", format!("#{PANEL_FILTER_RESULTS}")),
            ("datastar-mode", "inner".to_string()),
        ],
        Html(panel_filter_results(&root, &view, body, &state, &filter).into_string()),
    )
        .into_response()
}
