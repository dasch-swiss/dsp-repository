//! The index pages: `/{project}/index/{slug}` lists an index's entities,
//! `/{project}/index/{slug}/{id}` one entity with all its occurrences.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use axum::extract::{RawQuery, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::Extension;
use datei_web::ir::indexes::{self, IndexEntity, Initial, LoadedIndex, Placed};
use datei_web::ir::readonly::{ReadDb, ReadModel};
use datei_web::ir::registers::{occurrences_of, Registers};
use datei_web::ir::search_strings::TextFolder;
use datei_web::ir::{IrDb, IrError, NodeId, ViewId};
pub use datei_web::presenter::index::*;
use datei_web::presenter::search_page::PageLinks;
use datei_web::presenter::Edition;
use rusqlite::Connection;

use super::{internal_error_response, not_found_response, Params, Project, ServeState};
use crate::search_service::{SearchFailure, RETRY_AFTER_SECS};

/// The first value of `name` in the raw query, as a form submits it.
fn param(raw: Option<&str>, name: &str) -> Option<String> {
    url::form_urlencoded::parse(raw.unwrap_or("").as_bytes())
        .find(|(n, _)| n == name)
        .map(|(_, v)| v.into_owned())
}

/// `GET /{project}/index/{slug}` — the index's entities, narrowed by
/// initial and name, a page of them with their first occurrences.
pub(super) async fn index_handler(
    State(state): State<Arc<ServeState>>,
    Extension(gated): Extension<Arc<Project>>,
    Params((_, slug)): Params<(String, String)>,
    RawQuery(raw): RawQuery,
) -> Response {
    let arrived = Instant::now();
    let Some(target) = gated.indexes() else {
        return not_found_response();
    };
    let root = gated.root.clone();
    let Some(index) = target.indexes.by_slug(&slug) else {
        return not_found_response();
    };
    let raw = raw.as_deref();
    let group = param(raw, "initial").and_then(|initial| {
        index.groups.iter().position(|g| match g {
            Initial::NonLetter => initial == NON_LETTER,
            Initial::Letter(letter) => *letter == initial,
        })
    });
    let q = param(raw, "q").unwrap_or_default().trim().to_string();
    let name = target.indexes.folder.fold(&q);
    let narrowed = index.narrowed(group, &name);
    let size = index.index.page_size as usize;
    let (number, count, resolved_from) = resolve_page(param(raw, "page").as_deref(), narrowed.len(), size);
    let entities: Vec<IndexEntity> = narrowed
        .iter()
        .skip((number - 1) * size)
        .take(size)
        .map(|e| (*e).clone())
        .collect();
    let shown = match shown(&state, &target, index, &entities, Some(OCCURRENCES_SHOWN + 1), arrived).await {
        Ok(shown) => shown,
        Err(failure) => return failure_response(failure),
    };
    let href = |page: usize| index_href(&root, &index.index.slug, query_initial(index, group), &q, page);
    let links = PageLinks {
        number,
        count,
        resolved_from,
        prev_href: (number > 1).then(|| href(number - 1)),
        next_href: (number < count).then(|| href(number + 1)),
    };
    let edition = Edition {
        root: &root,
        title: &target.title,
        links: gated.header_links(),
        theme: gated.page_theme(),
    };
    let page = index_page(&edition, index, group, &q, &entities, &shown, &links);
    Html(page.into_string()).into_response()
}

/// `GET /{project}/index/{slug}/{id}` — one entity with all its
/// occurrences, paged.
pub(super) async fn entity_handler(
    State(state): State<Arc<ServeState>>,
    Extension(gated): Extension<Arc<Project>>,
    Params((_, slug, id)): Params<(String, String, String)>,
    RawQuery(raw): RawQuery,
) -> Response {
    let arrived = Instant::now();
    let Some(target) = gated.indexes() else {
        return not_found_response();
    };
    let root = gated.root.clone();
    let Some(index) = target.indexes.by_slug(&slug) else {
        return not_found_response();
    };
    let Some(entity) = index.entities.iter().find(|e| e.xml_id == id).cloned() else {
        return not_found_response();
    };
    let shown = match shown(&state, &target, index, std::slice::from_ref(&entity), None, arrived).await {
        Ok(mut shown) => shown.remove(&entity.node).expect("every entity is shown"),
        Err(failure) => return failure_response(failure),
    };
    let (number, count, resolved_from) = resolve_page(
        param(raw.as_deref(), "page").as_deref(),
        shown.occurrences.len(),
        OCCURRENCES_PER_PAGE,
    );
    let base = root.entity(&index.index.slug, &entity.xml_id);
    let href = |page: usize| match page {
        1 => base.clone(),
        n => format!("{base}?page={n}"),
    };
    let links = PageLinks {
        number,
        count,
        resolved_from,
        prev_href: (number > 1).then(|| href(number - 1)),
        next_href: (number < count).then(|| href(number + 1)),
    };
    let occurrences: Vec<Placed> = shown
        .occurrences
        .iter()
        .skip((number - 1) * OCCURRENCES_PER_PAGE)
        .take(OCCURRENCES_PER_PAGE)
        .cloned()
        .collect();
    let edition = Edition {
        root: &root,
        title: &target.title,
        links: gated.header_links(),
        theme: gated.page_theme(),
    };
    let page = entity_page(&edition, index, &entity, shown.link.as_ref(), &occurrences, &links);
    Html(page.into_string()).into_response()
}

/// What an index page's work runs on.
pub(super) struct IndexTarget {
    pub title: String,
    pub db: Arc<ReadModel>,
    pub indexes: Arc<ProjectIndexes>,
}

/// Per entity of `entities`, its link and its occurrences (at most `limit`),
/// read under a search slot within the budget counted from `arrived`.
async fn shown(
    state: &ServeState,
    target: &IndexTarget,
    index: &LoadedIndex,
    entities: &[IndexEntity],
    limit: Option<usize>,
    arrived: Instant,
) -> Result<HashMap<NodeId, Shown>, SearchFailure> {
    let indexes = target.indexes.clone();
    let register_view = indexes.register_view(index);
    let nodes: Vec<NodeId> = entities.iter().map(|e| e.node).collect();
    state
        .search_service
        .blocking(target.db.clone(), arrived, "index", move |conn, deadline| {
            let found = occurrences_of(conn, &indexes.registers, &nodes)?;
            if Instant::now() >= deadline {
                return Ok(None);
            }
            let mut placed = indexes::place(conn, &found, &indexes.views)?;
            if Instant::now() >= deadline {
                return Ok(None);
            }
            let own: HashMap<NodeId, Vec<NodeId>> = nodes.iter().map(|&n| (n, vec![n])).collect();
            let mut links = match &register_view {
                Some(view) => indexes::place(conn, &own, std::slice::from_ref(view))?,
                None => HashMap::new(),
            };
            Ok(Some(
                nodes
                    .iter()
                    .map(|node| {
                        let mut occurrences = placed.remove(node).unwrap_or_default();
                        if let Some(limit) = limit {
                            occurrences.truncate(limit);
                        }
                        let link = links.remove(node).and_then(|mut l| l.pop());
                        (*node, Shown { link, occurrences })
                    })
                    .collect(),
            ))
        })
        .await
        .and_then(|shown: Option<_>| shown.ok_or(SearchFailure::Busy))
}

/// The answer when an index page could not be read: 503 with when to
/// retry, or 500; never cached.
fn failure_response(failure: SearchFailure) -> Response {
    match failure {
        SearchFailure::Busy => {
            let mut response = (StatusCode::SERVICE_UNAVAILABLE, [(header::CACHE_CONTROL, "no-store")]).into_response();
            response
                .headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from(RETRY_AFTER_SECS));
            response
        }
        SearchFailure::Internal => internal_error_response(),
    }
}

/// The project's indexes, loaded on one pooled connection.
pub(super) async fn load(
    db: &ReadModel,
    published: Arc<Vec<(ViewId, String, String)>>,
) -> Result<Option<ProjectIndexes>, IrError> {
    db.with_read_conn(move |c| load_indexes(c, &published)).await
}

/// The occurrences unit `n` of `view` shows: `None` unless the view names
/// an index and the unit's container root is one of its entities.
pub(super) fn unit_occurrences(
    conn: &Connection,
    indexes: &ProjectIndexes,
    view: ViewId,
    n: usize,
) -> Result<Option<UnitOccurrences>, IrError> {
    let Some((at, roots)) = indexes.unit_roots.get(&view) else {
        return Ok(None);
    };
    let index = &indexes.indexes[*at];
    let Some(&root) = roots.get(n) else {
        return Ok(None);
    };
    let Some(entity) = index.entities.iter().find(|e| e.node == root) else {
        return Ok(None);
    };
    let found = occurrences_of(conn, &indexes.registers, &[root])?;
    let mut occurrences = indexes::place(conn, &found, &indexes.views)?.remove(&root).unwrap_or_default();
    occurrences.truncate(OCCURRENCES_SHOWN + 1);
    Ok(Some(UnitOccurrences {
        index_name: index.index.name.clone(),
        index_slug: index.index.slug.clone(),
        entity_xml_id: entity.xml_id.clone(),
        occurrences,
    }))
}

/// `None` when the project declares no index whose register file it
/// holds.
pub fn load_indexes(
    conn: &Connection,
    published: &[(ViewId, String, String)],
) -> Result<Option<ProjectIndexes>, IrError> {
    let declared = indexes::read(conn)?;
    if declared.is_empty() {
        return Ok(None);
    }
    let registers = Registers::load(conn)?;
    let profile = IrDb::get_search_profile_in_conn(conn)?;
    let folder = TextFolder::new(&profile);
    let mut loaded = Vec::new();
    for index in &declared {
        let file = registers
            .iter()
            .find(|(r, _)| r.file == index.register)
            .and_then(|(_, file)| file);
        let Some(file) = file else {
            tracing::warn!(index = %index.id, register = %index.register,
                "index left out — its register file is not in the project");
            continue;
        };
        loaded.push(indexes::load(conn, index, file, &profile, &folder)?);
    }
    if loaded.is_empty() {
        return Ok(None);
    }
    let published: Vec<(String, ViewId)> = published.iter().map(|(id, slug, _)| (slug.clone(), *id)).collect();
    let mut unit_roots = HashMap::new();
    for (_, view) in &published {
        let Some(id) = datei_web::ir::view_config::resolve_occurrences_index(conn, *view)? else {
            continue;
        };
        let Some(at) = loaded.iter().position(|i| i.index.id == id) else {
            continue;
        };
        let roots = datei_web::ir::route::list_route_map_ordered(conn, *view)?
            .iter()
            .map(|chunk| chunk.root_node_id)
            .collect();
        unit_roots.insert(*view, (at, roots));
    }
    Ok(Some(ProjectIndexes {
        indexes: loaded,
        registers,
        folder,
        views: indexes::place_views(conn, &published)?,
        unit_roots,
    }))
}
