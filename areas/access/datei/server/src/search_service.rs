//! The presenter's search service: what one project's searches share, the
//! limit on searches running at once, and a search's answer.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use datei_web::ir::readonly::ReadModel;
use datei_web::ir::search_dimensions::BUILT_IN_VIEW_NAME;
use datei_web::ir::search_query::{
    self, unit_hits, Availability, Filter, LandingMarks, Listing, OccurrenceId, SearchError, SearchOutcome, Selected,
    UnknownTarget, Vocabulary, BUDGET,
};
use datei_web::ir::view_config::{
    resolve_search_result_sets, resolve_search_scoped_filters, resolve_search_scoped_label,
    resolve_search_scoped_result_name,
};
use datei_web::ir::{IrDb, ViewId};
pub use datei_web::presenter::search_service::*;
use datei_web::presenter::search_url::{clip, Build, Landing, SearchRequest, UrlNotice};
use datei_web::processing::substitution::RealisationRender;
use datei_web::viewer::carried_query::CarriedQuery;
use datei_web::viewer::RequestParams;
use datei_web::ReadHandle;
use rusqlite::{Connection, OptionalExtension};
use tokio::sync::Semaphore;

/// The searches that run at once; further ones wait in arrival order.
pub const MAX_CONCURRENT_SEARCHES: usize = 4;

/// The `Retry-After` seconds of a [`SearchFailure::Busy`] answer.
pub const RETRY_AFTER_SECS: u64 = 2;

/// Limits the searches running at once. Cloning shares the limit.
#[derive(Debug, Clone)]
pub struct SearchService {
    permits: Arc<Semaphore>,
}

impl Default for SearchService {
    fn default() -> Self {
        Self::new()
    }
}

impl SearchService {
    pub fn new() -> Self {
        Self::with_capacity(MAX_CONCURRENT_SEARCHES)
    }

    pub fn with_capacity(capacity: usize) -> Self {
        Self { permits: Arc::new(Semaphore::new(capacity)) }
    }

    /// The limit's semaphore, for tests that hold a slot.
    #[cfg(feature = "reproduction")]
    pub fn permits(&self) -> &Arc<Semaphore> {
        &self.permits
    }

    /// Runs one search of `project`. `arrived` is when the request came in:
    /// the wait for a slot counts toward the search [`BUDGET`], and a
    /// search that cannot start within it is [`SearchFailure::Busy`]. The
    /// slot is held until the search's blocking work ends, even if this
    /// future is dropped.
    pub async fn run(
        &self,
        db: Arc<ReadModel>,
        project: Arc<ProjectSearch>,
        request: SearchRequest,
        url_notices: Vec<UrlNotice>,
        arrived: Instant,
    ) -> Result<SearchPage, SearchFailure> {
        let mut notices: Vec<PageNotice> = url_notices.into_iter().map(PageNotice::Url).collect();
        let mut request = project.validated(request, &mut notices);
        let searched = request.clone();
        let (availability, state) = self
            .blocking(db, arrived, "search", move |conn, deadline| {
                run_blocking(conn, &project, &searched, deadline)
            })
            .await?
            .ok_or(SearchFailure::Busy)?;
        // What the results found missing goes like what validation drops.
        if let SearchState::Found { results, .. } = &state {
            match &results.unknown_target {
                Some(UnknownTarget::Listing(id)) => {
                    notices.push(PageNotice::ListingNotFound(clip(id)));
                    request.target = None;
                }
                Some(UnknownTarget::Group(value)) => {
                    notices.push(PageNotice::GroupNotFound(clip(value)));
                    if let Some(t) = &mut request.target {
                        t.group = None;
                        t.page = None;
                    }
                }
                None => {}
            }
        }
        Ok(SearchPage { request, notices, availability, state })
    }

    /// The marks of the unit at display `position` of the view `view_slug`
    /// for the search `landing` carries, under the same slot and budget as
    /// [`run`](Self::run). `Ok(None)`, with nothing run, when the landing's
    /// build is not the project's (the unit is shown without marks), the
    /// view is not a searched view of the project or `q` is empty; the
    /// path's view is the one searched, whatever the `view` parameter says.
    /// The search's filters apply as the results applied them (validated
    /// first), so only the occurrences the results counted are marked; a
    /// deadline passed while compiling them marks nothing. Any `Err`
    /// ([`SearchFailure::Busy`], [`SearchFailure::Internal`]) means the
    /// caller shows the unit without marks, never an error page.
    #[allow(clippy::too_many_arguments)]
    pub async fn landing(
        &self,
        db: Arc<ReadModel>,
        project: Arc<ProjectSearch>,
        landing: Landing,
        view_slug: &str,
        position: usize,
        params: RequestParams,
        arrived: Instant,
    ) -> Result<Option<LandingMarks>, SearchFailure> {
        let Some(view) = project.views.iter().find(|v| v.slug == view_slug) else {
            return Ok(None);
        };
        if landing.build.as_ref() != Some(&project.build) || landing.request.q.trim().is_empty() {
            return Ok(None);
        }
        let view = view.id;
        // The filters the results counted under; what validation drops does
        // not count.
        let request = project.validated(landing.request, &mut Vec::new());
        self.blocking(db, arrived, "landing", move |conn, deadline| {
            let Some(selected) =
                Selected::new(&project.values, &[], &ProjectSearch::selections(&request), Some(deadline))
            else {
                return Ok(None);
            };
            let filter = selected.filter();
            // The levels the page renders at: the view's toggles as `params` hold them.
            let render = CarriedQuery::for_view(&ReadHandle::new(conn), view, &params.0)?
                .realisation()
                .clone();
            let hit = landing.hit.map(|h| OccurrenceId {
                row_id: h.row,
                first: h.first as usize,
                last: h.last as usize,
            });
            search_query::landing_marks(
                conn,
                &project.vocab,
                &project.profile,
                &request.q,
                request.switches(),
                view,
                &render,
                position,
                hit,
                filter.as_ref(),
                deadline,
            )
        })
        .await
    }

    /// Runs `work`, named `what` in the log, on a pooled connection under a
    /// slot, within the search [`BUDGET`] counted from `arrived`; `work`
    /// gets the deadline. The slot is held until the blocking work ends,
    /// even if this future is dropped.
    pub(crate) async fn blocking<T: Send + 'static>(
        &self,
        db: Arc<ReadModel>,
        arrived: Instant,
        what: &'static str,
        work: impl FnOnce(&Connection, Instant) -> Result<T, SearchError> + Send + 'static,
    ) -> Result<T, SearchFailure> {
        let deadline = arrived + BUDGET;
        let permit = tokio::time::timeout_at(deadline.into(), self.permits.clone().acquire_owned())
            .await
            .map_err(|_| SearchFailure::Busy)?
            .expect("the search semaphore is never closed");
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(SearchFailure::Busy);
        }
        let held = move |conn: &Connection| {
            let _permit = permit;
            work(conn, deadline)
        };
        match db.with_conn_within(remaining, held).await {
            Ok(Some(Ok(found))) => Ok(found),
            Ok(Some(Err(e))) => {
                tracing::error!(error = %e, "{what} failed");
                Err(SearchFailure::Internal)
            }
            Ok(None) => Err(SearchFailure::Busy),
            Err(e) => {
                tracing::error!(error = %e, "pooled read failed");
                Err(SearchFailure::Internal)
            }
        }
    }
}

/// The options the request leaves available, then its search and listing,
/// on one connection; `None` when the deadline passed before the options
/// were known. An empty query runs no search.
fn run_blocking(
    conn: &Connection,
    project: &ProjectSearch,
    request: &SearchRequest,
    deadline: Instant,
) -> Result<Option<(Availability, SearchState)>, SearchError> {
    let Some((selected, availability)) = project.selected(request, deadline) else {
        return Ok(None);
    };
    if request.q.trim().is_empty() {
        return Ok(Some((availability, SearchState::NoQuery)));
    }
    search(conn, project, request, selected.filter(), deadline).map(|state| Some((availability, state)))
}

/// The search of `request` under `filter`, and its listing.
fn search(
    conn: &Connection,
    project: &ProjectSearch,
    request: &SearchRequest,
    filter: Option<Filter>,
    deadline: Instant,
) -> Result<SearchState, SearchError> {
    let switches = request.switches();
    let views = project.searched_ids(request);
    let outcome = search_query::search(
        conn,
        &project.vocab,
        &project.profile,
        &request.q,
        switches,
        Some(&views),
        filter.as_ref(),
        deadline,
    )?;
    let (words, notices) = match outcome {
        SearchOutcome::Blocked(notice) => return Ok(SearchState::Blocked(notice)),
        SearchOutcome::TooBroad => return Ok(SearchState::TooBroad),
        SearchOutcome::Matched { words, notices } => (words, notices),
    };
    let listing = request
        .target
        .as_ref()
        .map_or(Listing::Overview, |t| Listing::Target(t.as_listing()));
    let renders = scoped_render(conn, project, request)?;
    let Some(results) =
        search_query::results(conn, switches.form, &words, listing, Some(&project.values), &renders, deadline)?
    else {
        return Ok(SearchState::TooBroad);
    };
    Ok(SearchState::Found { notices, results })
}

/// What the scoped view renders at the levels the request's toggles select, as the page and the
/// landing resolve them; empty for the project search, whose views render at the levels they
/// show with no toggle held.
fn scoped_render(
    conn: &Connection,
    project: &ProjectSearch,
    request: &SearchRequest,
) -> Result<HashMap<ViewId, RealisationRender>, SearchError> {
    let Some(view) = request
        .scope
        .as_deref()
        .and_then(|slug| project.views.iter().find(|v| v.slug == slug))
    else {
        return Ok(HashMap::new());
    };
    let query: HashMap<String, String> = request.carried.clone().into_iter().collect();
    let carried = CarriedQuery::for_view(&ReadHandle::new(conn), view.id, &query)?;
    Ok(HashMap::from([(view.id, carried.realisation().clone())]))
}

/// `None` unless the project has a built index and at least one view
/// that is searched ([`search_query::searched_views`]) and in
/// `published`. An index built by another engine version is
/// [`SearchError::EngineVersionMismatch`]: every search of it would
/// fail.
pub fn load_search(
    conn: &Connection,
    published: &[(ViewId, String, String)],
) -> Result<Option<ProjectSearch>, SearchError> {
    let profile = IrDb::get_search_profile_in_conn(conn)?;
    let Some(vocab) = Vocabulary::load(conn)? else {
        return Ok(None);
    };
    search_query::check_engine_version(conn)?;
    let fingerprint: Option<String> = conn
        .query_row("SELECT fingerprint FROM search_index_meta WHERE id = 1", [], |r| r.get(0))
        .optional()?;
    let Some(build) = fingerprint.as_deref().and_then(Build::of) else {
        return Ok(None);
    };
    let searched = search_query::searched_views(conn)?;
    let mut views = Vec::new();
    for (id, slug, _label) in published {
        let id = *id;
        if !searched.contains(&id) {
            continue;
        }
        let set_ids = resolve_search_result_sets(conn, id)?.into_iter().map(|set| set.id).collect();
        views.push(SearchedView { id, slug: slug.clone(), set_ids, scoped: None });
    }
    if views.is_empty() {
        return Ok(None);
    }
    let dimensions = IrDb::get_search_dimensions_in_conn(conn)?;
    let ids: Vec<ViewId> = views.iter().map(|v| v.id).collect();
    let values = search_query::load_dimension_values(conn, &ids, &dimensions, None)?.expect("no deadline");
    for (view, view_values) in views.iter_mut().zip(&values.views) {
        let Some(label) = resolve_search_scoped_label(conn, view.id)? else {
            continue;
        };
        let filters = resolve_search_scoped_filters(conn, view.id)?
            .into_iter()
            .map(|id| {
                let dimension = values
                    .dimensions
                    .iter()
                    .find(|v| v.id == id)
                    .expect("values are loaded for every dimension");
                let present = search_query::values_in_files(dimension, &view_values.files);
                (id, present)
            })
            .collect();
        let result_name = resolve_search_scoped_result_name(conn, view.id)?;
        view.scoped = Some(ScopedSearch { label, result_name, filters });
    }
    let view_filter_label =
        IrDb::get_view_filter_label_in_conn(conn)?.unwrap_or_else(|| BUILT_IN_VIEW_NAME.to_string());
    Ok(Some(ProjectSearch {
        vocab,
        profile,
        view_filter_label,
        build,
        views,
        dimensions,
        values,
    }))
}

/// What each free-text chip finds in the units of `view` (labelled
/// `label`), in the order given, searched as [`chip_phrase`] with
/// [`chip_switches`]. A chip the deadline overtook, and every later
/// one, is [`ChipHits::NotInTime`].
pub fn chip_hits(
    project: &ProjectSearch,
    conn: &Connection,
    view: ViewId,
    label: &str,
    chips: &[String],
    deadline: Instant,
) -> Result<Vec<ChipHits>, SearchError> {
    let mut out = Vec::with_capacity(chips.len());
    for chip in chips {
        if Instant::now() >= deadline {
            out.push(ChipHits::NotInTime);
            continue;
        }
        let outcome = search_query::search(
            conn,
            &project.vocab,
            &project.profile,
            &chip_phrase(chip),
            chip_switches(),
            Some(&[view]),
            None,
            deadline,
        )?;
        out.push(match outcome {
            SearchOutcome::TooBroad if Instant::now() >= deadline => ChipHits::NotInTime,
            // A phrase the parse blocks was refused before the chip was added.
            SearchOutcome::Blocked(_) | SearchOutcome::TooBroad => ChipHits::TooBroad,
            // A chip with a word cut at the term cap would drop units.
            SearchOutcome::Matched { words, .. } if any_incomplete(&words) => ChipHits::TooBroad,
            SearchOutcome::Matched { words, .. } => match unit_hits(conn, view, label, &words, deadline)? {
                Some(units) => ChipHits::Units(units),
                None => ChipHits::NotInTime,
            },
        });
    }
    Ok(out)
}
