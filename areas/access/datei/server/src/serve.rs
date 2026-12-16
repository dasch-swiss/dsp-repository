//! The presenter: DaTEI's read-only public surface over the read models its activation builds. It
//! renders through `datei-web`'s viewer, the same render path the Configurator (dsp-incubator)
//! previews with, and is GET-only. Every URL a page writes starts with the [`Base`] a host nests
//! the router at; the router's own routes are relative to it.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::Instant;

use axum::extract::{Query, RawQuery, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, MethodRouter};
use axum::{Extension, Router};
use datei_ports::{ProjectNames, Shortcode};
use datei_web::ir::output::view_css_asset_name;
use datei_web::ir::readonly::{ReadDb, ReadModel};
use datei_web::ir::search_query::SearchError;
use datei_web::ir::ui_labels::UiLabels;
use datei_web::ir::IrError;
pub use datei_web::presenter::base::{Base, BaseError};
use datei_web::presenter::project_root::ProjectRoot;
use datei_web::presenter::reading_state::ReadingState;
use datei_web::presenter::search_page::{landing_model, mark_map};
use datei_web::presenter::search_url::Landing;
use datei_web::presenter::theme::LoadedTheme;
use datei_web::presenter::*;
use datei_web::processing::dom_generator_ir::MarkMap;
use datei_web::viewer::carried_query::{CarriedQuery, Panel, PanelSet};
use datei_web::viewer::focus::Focus;
use datei_web::viewer::{HighlightSpec, RequestParams};

use crate::search_service::{ProjectSearch, SearchService};

mod finder;
mod gate;
mod panel_filter;
#[cfg(feature = "reproduction")]
pub mod reproduction;
mod search;
mod statics;
mod theme;
mod unavailable;
mod unit_list;

// ===== Read-only application state =====================================

/// A project the presenter serves: its read model and what is loaded with it, its name and
/// whether it is hidden. Built by [`load_project`] from the model and the name alone; no file is
/// read after the model is built.
pub struct Project {
    pub shortcode: Shortcode,
    /// The project's name from [`ProjectNames`], else its Shortcode.
    pub name: String,
    /// Whether the project is in the hidden set: every response under its prefix carries
    /// `X-Robots-Tag`, and every page the robots meta tag.
    pub hidden: bool,
    pub db: Arc<ReadModel>,
    /// The root of the project's URLs.
    root: ProjectRoot,
    /// The published views, in document order.
    published: Vec<String>,
    search: Option<Arc<ProjectSearch>>,
    finders: Option<Arc<finder::ProjectFinders>>,
    /// The edition header's links.
    headers: Vec<header_links::HeaderLink>,
    theme: Option<Arc<theme::ServedTheme>>,
    /// The words of the presenter's controls.
    labels: Arc<UiLabels>,
}

/// The presenter's state: the base, the hidden set, and what DaTEI knows of its projects.
pub struct ServeState {
    /// The path prefix the host mounts the router at; every URL a page writes starts with it.
    base: Base,
    hidden: BTreeSet<Shortcode>,
    /// Written by the activation, read once per request by the gate. Never held across an
    /// `.await` or a build: a reader clones what it needs and drops the guard.
    discovery: RwLock<Discovery>,
    search_service: SearchService,
}

/// Whether DaTEI has asked its port for projects, and what it knows of each one listed.
pub enum Discovery {
    /// Every route answers 503.
    NotRun,
    /// A shortcode not in the map is an Unknown project.
    Ran(HashMap<Shortcode, ProjectState>),
}

/// What DaTEI knows of a listed project.
pub enum ProjectState {
    /// Its read model is not built yet: 503.
    Pending,
    Ready(Arc<Project>),
    /// Its build or its loading failed, or its marker shows two interrupted builds: 503. Why is
    /// logged when it fails.
    Failed,
}

/// Where a project stands with DaTEI, for the follow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Standing {
    /// Discovery has not run.
    NotDiscovered,
    Unknown,
    /// Pending or failed.
    Unserved,
    Ready,
}

/// What the gate does with a request, from the first segment of its path.
pub(crate) enum Admission {
    /// Discovery has not run: 503 for every route.
    NotDiscovered,
    /// The base itself or `_static`: no project.
    NoProject,
    Unknown,
    /// A listed project that is pending or failed: 503.
    Unavailable {
        hidden: bool,
    },
    Ready(Arc<Project>),
}

/// What a search of a published project runs on.
pub struct SearchTarget {
    /// The edition's display name.
    pub title: String,
    pub db: Arc<ReadModel>,
    pub project: Arc<ProjectSearch>,
    pub service: SearchService,
}

impl Project {
    /// The 404 answer unless `view` is a published view of the project.
    pub(crate) fn not_found_unless_published(&self, view: &str) -> Option<Response> {
        (!self.published.iter().any(|v| v == view)).then(not_found_response)
    }

    /// The project's search; `None` when it has no searchable index and view.
    pub fn search(&self, service: &SearchService) -> Option<SearchTarget> {
        Some(SearchTarget {
            title: self.name.clone(),
            db: self.db.clone(),
            project: self.search.clone()?,
            service: service.clone(),
        })
    }

    /// The project's chrome theme, when it has one.
    fn theme(&self) -> Option<&theme::ServedTheme> {
        self.theme.as_deref()
    }

    /// What the project's pages show of its theme.
    fn page_theme(&self) -> Option<&LoadedTheme> {
        self.theme().map(|theme| &theme.page)
    }

    /// The words of the project's controls.
    pub(crate) fn labels(&self) -> &UiLabels {
        &self.labels
    }

    /// The links of the project's edition header.
    fn header_links(&self) -> Vec<header_links::HeaderLink> {
        self.headers.clone()
    }

    /// The project's name, published views and read model, owned, for a handler to move into a
    /// read closure.
    fn target(&self) -> ProjectTarget {
        ProjectTarget {
            title: self.name.clone(),
            views: self.published.clone(),
            db: self.db.clone(),
            finders: self.finders.clone(),
        }
    }
}

/// A resolved project: its display name, published views and read-only DB
/// handle — all owned.
struct ProjectTarget {
    title: String,
    views: Vec<String>,
    db: Arc<ReadModel>,
    finders: Option<Arc<finder::ProjectFinders>>,
}

/// Builds a [`Project`] from its read model `db`: its published views, search, finders, header
/// links and theme, and its name from `names`, else its Shortcode. A search or finders that
/// cannot be loaded leave the project without them, logged; published
/// views that cannot be read fail the project.
pub async fn load_project(
    db: ReadModel,
    shortcode: Shortcode,
    base: &Base,
    hidden: bool,
    names: &dyn ProjectNames,
) -> Result<Project, IrError> {
    let key = shortcode.clone();
    let listed = Arc::new(db.with_read_conn(datei_web::ir::db::published_views_in_conn).await?);
    let published = listed.iter().map(|(_, name, _)| name.clone()).collect();
    let search = match load_search(&db, listed.clone()).await {
        Ok(search) => search.map(Arc::new),
        Err(e) => {
            tracing::warn!(project_id = %key, error = %e, "project stays without search");
            None
        }
    };
    let entries = match db.with_read_conn(datei_web::ir::header::read).await {
        Ok(entries) => entries,
        Err(e) => {
            tracing::warn!(project_id = %key, error = %e, "project keeps the default header");
            Vec::new()
        }
    };
    let labels = match db.with_read_conn(datei_web::ir::ui_labels::read).await {
        Ok(labels) => labels,
        Err(e) => {
            tracing::warn!(project_id = %key, error = %e, "project keeps the default labels");
            UiLabels::default()
        }
    };
    let root = ProjectRoot::new(base, key.as_str()).with_hidden(hidden);
    let headers = header_links::resolve(&entries, &root, &listed, search.is_some().then_some(labels.search()));
    let finders = {
        let listed = listed.clone();
        match db.with_read_conn(move |c| finder::load(c, &listed)).await {
            Ok(loaded) => loaded.map(Arc::new),
            Err(e) => {
                tracing::warn!(project_id = %key, error = %e, "project stays without finders");
                None
            }
        }
    };
    let theme = theme::load(&db, &key, &root).await.map(Arc::new);
    let name = names.name(&shortcode).unwrap_or_else(|| shortcode.to_string());
    Ok(Project {
        shortcode,
        name,
        hidden,
        db: Arc::new(db),
        root,
        published,
        search,
        finders,
        headers,
        theme,
        labels: Arc::new(labels),
    })
}

impl ServeState {
    /// A state at `base` before discovery: every route answers 503.
    pub fn new(base: Base, hidden: BTreeSet<Shortcode>) -> Self {
        ServeState {
            base,
            hidden,
            discovery: RwLock::new(Discovery::NotRun),
            search_service: SearchService::new(),
        }
    }

    /// A state at `base` whose discovery listed exactly `projects`, each ready.
    #[cfg(feature = "reproduction")]
    pub fn serving(base: Base, hidden: BTreeSet<Shortcode>, projects: impl IntoIterator<Item = Project>) -> Self {
        let state = Self::new(base, hidden);
        let ready = projects
            .into_iter()
            .map(|p| (p.shortcode.clone(), ProjectState::Ready(Arc::new(p))))
            .collect();
        *state.write() = Discovery::Ran(ready);
        state
    }

    /// The base the host mounts the router at.
    pub fn base(&self) -> &Base {
        &self.base
    }

    /// Whether `shortcode` is in the hidden set.
    pub fn is_hidden(&self, shortcode: &Shortcode) -> bool {
        self.hidden.contains(shortcode)
    }

    /// Records discovery: every project of `listed` is pending, every other shortcode Unknown.
    pub(crate) fn discovered(&self, listed: &[Shortcode]) {
        let pending = listed.iter().map(|sc| (sc.clone(), ProjectState::Pending)).collect();
        // Dropped after the lock is released, as [`Self::set`]'s caller drops what it replaced.
        let replaced = std::mem::replace(&mut *self.write(), Discovery::Ran(pending));
        drop(replaced);
    }

    /// Sets the state of the known project `shortcode`; an Unknown project stays Unknown. Returns
    /// the state replaced, or `state` itself when the project is Unknown, for the caller to drop
    /// after the lock is released: the last drop of a model must not hold every request waiting.
    pub(crate) fn set(&self, shortcode: &Shortcode, state: ProjectState) -> ProjectState {
        match &mut *self.write() {
            Discovery::Ran(projects) => match projects.get_mut(shortcode) {
                Some(slot) => std::mem::replace(slot, state),
                None => state,
            },
            Discovery::NotRun => state,
        }
    }

    /// Makes the Unknown project `shortcode` known and pending; returns whether it was Unknown.
    /// Nothing changes before discovery.
    pub(crate) fn add_pending(&self, shortcode: &Shortcode) -> bool {
        let mut discovery = self.write();
        let Discovery::Ran(projects) = &mut *discovery else {
            return false;
        };
        if projects.contains_key(shortcode) {
            return false;
        }
        projects.insert(shortcode.clone(), ProjectState::Pending);
        true
    }

    /// Makes `shortcode` Unknown, so it answers 404. Returns the state it had, for the caller to
    /// drop after the lock is released, as [`Self::set`].
    pub(crate) fn withdraw(&self, shortcode: &Shortcode) -> Option<ProjectState> {
        match &mut *self.write() {
            Discovery::Ran(projects) => projects.remove(shortcode),
            Discovery::NotRun => None,
        }
    }

    /// Where `shortcode` stands.
    pub(crate) fn standing(&self, shortcode: &Shortcode) -> Standing {
        match &*self.read() {
            Discovery::NotRun => Standing::NotDiscovered,
            Discovery::Ran(projects) => match projects.get(shortcode) {
                None => Standing::Unknown,
                Some(ProjectState::Ready(_)) => Standing::Ready,
                Some(ProjectState::Pending | ProjectState::Failed) => Standing::Unserved,
            },
        }
    }

    /// The listed projects still pending.
    pub(crate) fn pending(&self) -> Vec<Shortcode> {
        match &*self.read() {
            Discovery::NotRun => Vec::new(),
            Discovery::Ran(projects) => projects
                .iter()
                .filter(|(_, state)| matches!(state, ProjectState::Pending))
                .map(|(sc, _)| sc.clone())
                .collect(),
        }
    }

    /// What the gate does with a path whose first segment is `first`, read under one lock.
    pub(crate) fn admit(&self, first: &str) -> Admission {
        let discovery = self.read();
        let Discovery::Ran(projects) = &*discovery else {
            return Admission::NotDiscovered;
        };
        if first.is_empty() || first == "_static" {
            return Admission::NoProject;
        }
        match projects.get_key_value(first) {
            None => Admission::Unknown,
            Some((_, ProjectState::Ready(project))) => Admission::Ready(project.clone()),
            Some((shortcode, ProjectState::Pending | ProjectState::Failed)) => {
                Admission::Unavailable { hidden: self.is_hidden(shortcode) }
            }
        }
    }

    /// The ready projects, by Shortcode.
    #[cfg(feature = "reproduction")]
    pub fn ready_projects(&self) -> std::collections::BTreeMap<Shortcode, Arc<Project>> {
        match &*self.read() {
            Discovery::NotRun => std::collections::BTreeMap::new(),
            Discovery::Ran(projects) => projects
                .iter()
                .filter_map(|(sc, state)| match state {
                    ProjectState::Ready(project) => Some((sc.clone(), project.clone())),
                    ProjectState::Pending | ProjectState::Failed => None,
                })
                .collect(),
        }
    }

    /// The project `shortcode` when it is ready.
    #[cfg(feature = "reproduction")]
    pub fn ready(&self, shortcode: &Shortcode) -> Option<Arc<Project>> {
        match &*self.read() {
            Discovery::Ran(projects) => match projects.get(shortcode) {
                Some(ProjectState::Ready(project)) => Some(project.clone()),
                _ => None,
            },
            Discovery::NotRun => None,
        }
    }

    fn read(&self) -> RwLockReadGuard<'_, Discovery> {
        self.discovery.read().unwrap_or_else(PoisonError::into_inner)
    }

    fn write(&self) -> RwLockWriteGuard<'_, Discovery> {
        self.discovery.write().unwrap_or_else(PoisonError::into_inner)
    }

    /// The search of the project `shortcode` on this state's search service, for tests that
    /// search without a request; `None` for an Unknown project or one without search.
    #[cfg(feature = "reproduction")]
    pub fn search(&self, shortcode: &str) -> Option<SearchTarget> {
        self.ready(&shortcode.parse::<Shortcode>().ok()?)?.search(&self.search_service)
    }
}

/// Opens every read model `<SHORTCODE>.sqlite` in `dir` and loads its [`Project`], for the tests
/// and `tei_compare`, which serve the read models already in a directory. A model that cannot be
/// opened or loaded is logged and left out. A file whose name is not a Shortcode with `.sqlite` is
/// ignored.
#[cfg(feature = "reproduction")]
pub async fn build_readonly_state(
    dir: &std::path::Path,
    base: Base,
    hidden: &BTreeSet<Shortcode>,
    names: &dyn ProjectNames,
) -> Result<ServeState, String> {
    let entries = std::fs::read_dir(dir).map_err(|e| format!("read_dir({}): {e}", dir.display()))?;
    let mut models = Vec::new();
    for entry in entries {
        let path = match entry {
            Ok(entry) => entry.path(),
            Err(e) => {
                tracing::warn!(dir = %dir.display(), error = %e, "skipping an unreadable directory entry");
                continue;
            }
        };
        let Some(shortcode) = path
            .file_name()
            .and_then(std::ffi::OsStr::to_str)
            .and_then(|name| name.strip_suffix(".sqlite"))
            .and_then(|stem| stem.parse::<Shortcode>().ok())
        else {
            continue;
        };
        if path.is_file() {
            models.push((shortcode, path));
        }
    }
    models.sort();
    let mut projects = Vec::new();
    for (shortcode, path) in models {
        let db = match ReadModel::open(&path, datei_web::ir::readonly::JournalMode::Rollback).await {
            Ok(db) => db,
            Err(e) => {
                tracing::warn!(project_id = %shortcode, error = %e, "skipping project — read model not served");
                continue;
            }
        };
        let is_hidden = hidden.contains(&shortcode);
        match load_project(db, shortcode.clone(), &base, is_hidden, names).await {
            Ok(project) => {
                tracing::info!(project_id = %shortcode, "serving read model");
                projects.push(project);
            }
            Err(e) => tracing::warn!(project_id = %shortcode, error = %e, "skipping project — not loaded"),
        }
    }
    Ok(ServeState::serving(base, hidden.clone(), projects))
}

/// The search of a project's DB, on one pooled connection.
async fn load_search(
    db: &ReadModel,
    published: Arc<Vec<(datei_web::ir::ViewId, String, String)>>,
) -> Result<Option<ProjectSearch>, SearchError> {
    db.with_read_conn(move |c| Ok(crate::search_service::load_search(c, &published)))
        .await
        .map_err(SearchError::from)
        .and_then(std::convert::identity)
}

// ===== Router =========================================================

/// Builds DaTEI's GET-only router, its routes registered without the base: a host nests it at
/// the base (`Router::nest`). Every path under the base is DaTEI's: what matches no route gets
/// DaTEI's 404 from the router's fallback, and the project gate ([`gate::layer`]) wraps the
/// routes and the fallback alike, so a hidden project's prefix carries `X-Robots-Tag` on every
/// answer and an Unknown project answers 404 with `no-store`.
pub fn serve_router<S: Clone + Send + Sync + 'static>(state: Arc<ServeState>) -> Router<S> {
    routes()
        .into_iter()
        .fold(Router::new(), |router, (pattern, handler)| router.route(pattern, handler))
        .fallback(fallback_handler)
        .layer(axum::middleware::from_fn_with_state(state.clone(), gate::layer))
        .with_state(state)
}

/// The route patterns of [`serve_router`], relative to the base; `{x}` matches one path segment.
#[cfg(feature = "reproduction")]
pub fn route_patterns() -> Vec<&'static str> {
    routes().into_iter().map(|(pattern, _)| pattern).collect()
}

/// Every route of the presenter: the one place that lists them.
fn routes() -> Vec<(&'static str, MethodRouter<Arc<ServeState>>)> {
    vec![
        ("/_static/{*path}", get(statics::handler)),
        ("/{project}", get(project_handler)),
        ("/{project}/theme.css", get(theme_css_handler)),
        ("/{project}/logo.svg", get(logo_handler)),
        ("/{project}/search", get(search::search_handler)),
        ("/{project}/search/popover", get(search::popover_handler)),
        ("/{project}/{view}", get(view_root_handler)),
        ("/{project}/{view}/css", get(view_css_handler)),
        ("/{project}/{view}/units", get(unit_list::units_handler)),
        ("/{project}/{view}/toc", get(panel_filter::results_handler)),
        ("/{project}/{view}/chunk/{n}", get(chunk_handler)),
    ]
}

async fn fallback_handler() -> Response {
    not_found_response()
}

/// A project's theme stylesheet; 404 for a project without a theme.
async fn theme_css_handler(
    Extension(gated): Extension<Arc<Project>>,
    Query(query): Query<HashMap<String, String>>,
    headers: axum::http::HeaderMap,
) -> Response {
    match gated.theme() {
        Some(loaded) => theme::stylesheet(loaded, query.get("v").map(String::as_str), &headers),
        None => not_found_response(),
    }
}

/// A project's logo; 404 for a project whose theme has none.
async fn logo_handler(Extension(gated): Extension<Arc<Project>>) -> Response {
    gated.theme().and_then(theme::logo).unwrap_or_else(not_found_response)
}

/// The views to list for a project: every published view with at least
/// one unit, in document order. A unitless view is omitted so a listed
/// view always resolves to a readable first page.
///
/// Where the units come from depends on the view's unit model, the same
/// split [`read_view_page`] makes: `route_map` for a view that pages
/// chunks, a bound TEI file for a view with no chunking, the unit table
/// or the driving file for the other kinds. Testing only `route_map`
/// would omit every view without chunks, which has no rows there by
/// design.
///
/// One `with_read_conn` (a single pool checkout) reads every view's slug,
/// label, and unit count.
async fn project_views(db: &ReadModel, published: &[String]) -> Result<Vec<ListedView>, IrError> {
    let published = published.to_vec();
    db.with_read_conn(move |c| {
        // Slug + label in one read, ordered by id; keep only published
        // views with units. A presence check only — `list_route_map_for_conn`
        // reads `route_map` directly (no Layer-B render-order join), which
        // is all we need to know a view has something to read.
        let mut chunked: Vec<ListedView> = Vec::new();
        for (id, slug, label) in datei_web::ir::db::list_views_with_slug_and_label_in_conn(c)? {
            if !published.contains(&slug) {
                continue;
            }
            let (units, fault) = view_units(c, id)?;
            if units == 0 {
                continue;
            }
            chunked.push(ListedView { slug, label, fault });
        }

        Ok(chunked)
    })
    .await
}

/// How many units the view `id` has, and its fault when its driving file
/// declares windows of which none resolves.
fn view_units(c: &rusqlite::Connection, id: datei_web::ir::ViewId) -> Result<(usize, Option<String>), IrError> {
    use datei_web::ir::view_config::UnitModel;
    Ok(match datei_web::ir::view_config::resolve_unit_model(c, id)? {
        UnitModel::Chunks => (datei_web::ir::route::list_route_map_for_conn(c, id)?.len(), None),
        // The one unit exists as soon as there is a file to read.
        UnitModel::Whole => (
            usize::from(
                datei_web::ir::view_files::list_bindings(c, id)?
                    .iter()
                    .any(|b| b.kind == datei_web::ir::view_files::ViewFileKind::Tei),
            ),
            None,
        ),
        // A driven view distinguishes "nothing to say yet" from "said
        // something that does not resolve". The first two health states
        // are legitimately empty and stay unlisted; the third is a fault,
        // and a fault that vanishes from the index cannot be diagnosed.
        UnitModel::DrivenWindows => {
            use datei_web::ir::driving_file_resolve::GridHealth;
            match datei_web::ir::driving_file_resolve::grid_health(c, id)? {
                GridHealth::NotLoaded | GridHealth::DeclaredNothing => (0, None),
                GridHealth::Readable { windows } => (windows as usize, None),
                // Deliberately not a diagnosis: a declared absence lands
                // here too, and "nothing resolves" would accuse a file
                // that is doing exactly what it says. The counts are what
                // the operator needs to tell the two apart.
                GridHealth::NothingResolved { windows, cells } => (
                    windows as usize,
                    Some(format!("{windows} windows, {cells} cells, nothing to display")),
                ),
            }
        }
    })
}

/// `GET /{project}` — the project page listing the project's views. 404 when
/// the project is not published or has no discovered DB.
async fn project_handler(Extension(gated): Extension<Arc<Project>>) -> Response {
    let target = gated.target();
    let ProjectTarget { title, views, db, .. } = target;

    let listed = async {
        let listed = project_views(&db, &views).await?;
        let landing = db
            .with_read_conn(|c| match datei_web::ir::toc::landing_toc(c)? {
                Some(toc_id) => datei_web::ir::toc_read::resolve_toc(c, toc_id).map(Some),
                None => Ok(None),
            })
            .await?;
        Ok::<_, IrError>((listed, landing))
    }
    .await;
    match listed {
        Ok((views, landing)) => {
            let root = gated.root.clone();
            let edition = Edition {
                root: &root,
                title: &title,
                links: gated.header_links(),
                theme: gated.page_theme(),
                labels: gated.labels(),
            };
            let page = match landing {
                Some(toc) => landing_page(&edition, &views, &toc),
                None => project_view_list(&edition, &views),
            };
            Html(page.into_string()).into_response()
        }
        Err(e) => {
            tracing::error!(error = %e, project_id = %gated.shortcode, "list project views");
            internal_error_response()
        }
    }
}

/// `GET /{project}/{view}/css` — the presenter's per-view CSS route. Resolves
/// the view slug to the slug-keyed `processed` asset and returns its bytes.
/// 404 when the project is unpublished or the composed CSS was never
/// generated (the page still renders, unstyled).
async fn view_css_handler(
    Extension(gated): Extension<Arc<Project>>,
    Params((_, view)): Params<(String, String)>,
) -> Response {
    let target = gated.target();
    if let Some(response) = gated.not_found_unless_published(&view) {
        return response;
    }
    let db = target.db;
    let name = view_css_asset_name(&view, "processed");

    let result = db.read_output_asset(&name).await;
    match result {
        Ok(Some(asset)) => (
            StatusCode::OK,
            [
                ("content-type", asset.content_type.as_str()),
                ("etag", asset.etag.as_str()),
            ],
            asset.bytes,
        )
            .into_response(),
        Ok(None) => (
            StatusCode::NOT_FOUND,
            [("content-type", "text/plain; charset=utf-8")],
            "asset not generated yet",
        )
            .into_response(),
        Err(e) => {
            tracing::error!(error = %e, project_id = %gated.shortcode, view = %view, "read css asset");
            internal_error_response()
        }
    }
}

/// Read + render chunk `n` of the view named `view_slug`. `Ok(None)` (→ 404)
/// when the view slug is unknown, the view has no chunks, or `n` is out of
/// range. One `with_read_conn` = one pool checkout.
/// Which unit of the view the request addresses.
///
/// The three are mutually exclusive by construction, which two
/// `Option<String>`s beside `n` could not say. They also fail
/// differently, and deliberately: an unresolvable `DurableId` falls
/// back to the position it arrived with, while an unresolvable
/// `WindowId` is a 404 — a durable id cites a node that may sit in a
/// unit this view no longer has, whereas a window id names the unit
/// itself, so naming one the view does not declare is an error rather
/// than a near miss.
#[derive(Debug, Clone, PartialEq, Eq)]
enum UnitAddress {
    /// `/chunk/{n}` — a position in the view's display order.
    Position(usize),
    /// `?at=` — a durable node id, resolved to the unit holding it,
    /// carrying the position the request arrived with. An id that does
    /// not resolve falls back to that position, so the variant has to
    /// hold it: the path segment is gone by the time resolution fails.
    DurableId { id: String, fallback: usize },
    /// `?w=` — a driving file's declared `<linkGrp xml:id>`.
    WindowId(String),
    /// `?unit=` — a unit's distinct label, as the unit filter submits it,
    /// carrying the position the request arrived with: a label the view
    /// does not have falls back to it.
    Label { label: String, fallback: usize },
}

impl UnitAddress {
    /// Read the address out of a request's path position and query.
    ///
    /// `?w=` beats `?at=` beats `?unit=` beats `?n=` beats the path
    /// position: each names its unit more precisely than the one after it,
    /// and a URL carrying two is answered by the more precise. `?unit=` is
    /// the label a unit filter submits; an `?n=` that is not a number is
    /// ignored.
    fn from_query_map(n: usize, query: &HashMap<String, String>) -> Self {
        let n = query.get("n").and_then(|n| n.parse().ok()).unwrap_or(n);
        if let Some(w) = query.get("w").filter(|w| !w.is_empty()) {
            return UnitAddress::WindowId(w.clone());
        }
        if let Some(at) = query.get("at").filter(|a| !a.is_empty()) {
            return UnitAddress::DurableId { id: at.clone(), fallback: n };
        }
        if let Some(label) = query.get(UNIT_PARAM).filter(|l| !l.is_empty()) {
            return UnitAddress::Label { label: label.clone(), fallback: n };
        }
        UnitAddress::Position(n)
    }
}

/// The position in the view `view_id` that `address` names; `None` for a
/// window id the view does not declare.
fn resolve_unit(
    c: &rusqlite::Connection,
    view_id: datei_web::ir::ViewId,
    address: &UnitAddress,
) -> Result<Option<usize>, IrError> {
    Ok(Some(match address {
        UnitAddress::Position(n) => *n,
        // A durable id beats the positional chunk: it is the half of
        // the URL that still means something after a re-chunk, which
        // is the whole reason it exists. An id that does not resolve
        // in this view leaves the position alone rather than 404ing
        // the page.
        UnitAddress::DurableId { id, fallback } => {
            match datei_web::ir::cross_view::find_chunk_for_durable_id(c, view_id, id)? {
                Some(resolved) => resolved,
                None => *fallback,
            }
        }
        // A window id names the unit itself, so one this view does
        // not declare is a 404 — the same answer an out-of-range
        // position gets, and for the same reason.
        UnitAddress::WindowId(window_id) => {
            match datei_web::ir::driven_grid_read::window_position(c, view_id, window_id)? {
                Some(position) => position,
                None => return Ok(None),
            }
        }
        UnitAddress::Label { label, fallback } => {
            let (labels, _) = unit_labels(c, view_id)?;
            distinct_labels(&labels).iter().position(|l| l == label).unwrap_or(*fallback)
        }
    }))
}

/// The view's unit labels in display order, and a driven view's window
/// ids in the same order (empty for any other view). How many units a view
/// has, and what they are called, comes from the pipeline that produced
/// them: `route_map` for a view that pages chunks, the view itself for one
/// with no chunking, the driving file's windows for a driven view.
fn unit_labels(
    c: &rusqlite::Connection,
    view_id: datei_web::ir::ViewId,
) -> Result<(Vec<String>, Vec<String>), IrError> {
    use datei_web::ir::view_config::UnitModel;
    Ok(match datei_web::ir::view_config::resolve_unit_model(c, view_id)? {
        UnitModel::Chunks => (datei_web::ir::chunk_labels::ordered_labels(c, view_id)?, Vec::new()),
        // The one unit is the whole view, so it carries the view's name.
        UnitModel::Whole => (
            datei_web::ir::db::list_views_with_slug_and_label_in_conn(c)?
                .into_iter()
                .filter(|(id, _, _)| *id == view_id)
                .map(|(_, _, label)| label)
                .collect(),
            Vec::new(),
        ),
        UnitModel::DrivenWindows => {
            let windows = datei_web::ir::driven_grid_read::list_driven_windows_ordered(c, view_id)?;
            windows.into_iter().map(|w| (w.label, w.window_id)).unzip()
        }
    })
}

/// The position `address` names in the view named `view_slug`; `None`
/// when the view or the window is unknown.
async fn resolve_position(db: &ReadModel, view_slug: String, address: UnitAddress) -> Result<Option<usize>, IrError> {
    db.with_read_conn(move |c| match datei_web::ir::db::find_view_id_by_name_in_conn(c, &view_slug)? {
        Some(view_id) => resolve_unit(c, view_id, &address),
        None => Ok(None),
    })
    .await
}

#[allow(clippy::too_many_arguments)]
async fn read_view_page(
    db: &ReadModel,
    root: ProjectRoot,
    focus: Focus,
    view_slug: String,
    address: UnitAddress,
    highlight: HighlightSpec,
    params: RequestParams,
    marks: Option<MarkMap>,
    links: datei_web::viewer::entity_links::EntityLinks,
    finder_label: Option<String>,
    find: finder::FinderRequest,
    group_toggle_label: String,
) -> Result<Option<ViewPage>, IrError> {
    db.with_read_conn(move |c| {
        let (view_slug, address) = (view_slug.as_str(), &address);
        let (highlight, marks, links) = (&highlight, marks.as_ref(), &links);
        let Some(view_id) = datei_web::ir::db::find_view_id_by_name_in_conn(c, view_slug)? else {
            return Ok(None); // unknown view slug → 404
        };
        let Some(n) = resolve_unit(c, view_id, address)? else {
            return Ok(None);
        };

        // A driven view pages windows: prev/next address by id, so a
        // regenerated driving file that shifts positions does not move a
        // reader following the arrows. The TOC opens the branch holding
        // this window.
        let (labels, window_ids) = unit_labels(c, view_id)?;
        let id_at = |i: usize| window_ids.get(i).cloned();
        let window_id = id_at(n);
        let prev_window_id = n.checked_sub(1).and_then(id_at);
        let next_window_id = id_at(n + 1);
        let total = labels.len();
        if total == 0 || n >= total {
            return Ok(None); // empty view or out-of-range unit → 404
        }

        // The toggle states resolve before the render, which reads them
        // as `param("datei-{name}")`.
        let carried = CarriedQuery::for_view(&datei_web::ReadHandle::new(c), view_id, &params.0)?;
        let params = &carried.overlay(&params);

        let fonts = datei_web::ir::IrDb::get_adopted_fonts_in_conn(c)?;
        let unit_select_label = datei_web::ir::view_config::resolve_unit_select_label(c, view_id)?;
        let unit_nav = datei_web::ir::view_config::resolve_unit_nav(c, view_id)?;
        let page_width = datei_web::ir::view_config::resolve_page_width(c, view_id)?;
        let heading = match datei_web::ir::view_config::resolve_view_heading(c, view_id)? {
            Some(heading) => heading,
            None => datei_web::ir::db::list_views_with_slug_and_label_in_conn(c)?
                .into_iter()
                .find(|(id, _, _)| *id == view_id)
                .map(|(_, _, label)| label)
                .unwrap_or_default(),
        };

        let base = ReadingState {
            carried,
            highlight: highlight.clone(),
            find,
            focus,
            n,
            window_id,
        };
        let ReadPanel { toc, toc_name, panels, carried, panel_table, panel_filter } = read_panel(
            c,
            view_id,
            view_slug,
            &root,
            &base,
            finder_label.is_some(),
            params,
            links,
            &group_toggle_label,
        )?;
        let state = ReadingState { carried, ..base };

        // Same value-variant slice the Configurator passes → the same
        // rendered HTML (the viewer render contract), but for the trigger
        // links, which here link the unit's reading route.
        let variants = datei_web::ir::view_spec::materialize_value_variants(c, view_id)?;
        let body_html = datei_web::viewer::render_html_for_chunk_with_links(
            &datei_web::ReadHandle::new(c),
            view_id,
            n,
            &variants,
            highlight,
            params,
            marks,
            &state.trigger_links(&root, view_slug, links),
        )?;
        let viewers = datei_web::viewer::iiif_image_viewer::render_image_viewers_for_chunk(
            &datei_web::ReadHandle::new(c),
            view_id,
            n,
            params,
            state.carried.pane_hidden(),
            None,
        )?;
        let (action, position) = state.form_target(&root, view_slug);
        let column_control = datei_web::viewer::column_control::render_column_control(
            &datei_web::ReadHandle::new(c),
            view_id,
            &action,
            &state.carried,
            &|except| state.hidden_inputs(position.clone(), except),
            &state.focus,
        )?;
        let toggles = datei_web::ir::view_config::resolve_toggles(c, view_id)?;
        let toggle_controls = (!toggles.is_empty()).then(|| {
            datei_web::viewer::toggle_controls::toggle_controls(
                &toggles,
                &state.carried,
                &action,
                &|except| state.hidden_inputs(position.clone(), except),
                &state.focus,
            )
        });
        Ok(Some(ViewPage {
            body_html,
            labels,
            fonts,
            state,
            column_control,
            toggle_controls,
            toc,
            toc_name,
            panel_table,
            panel_filter,
            panels,
            prev_window_id,
            next_window_id,
            unit_select_label,
            unit_nav,
            heading,
            page_width,
            finder_label,
            viewers,
        }))
    })
    .await
}

/// A unit's navigation panel, as [`read_panel`] reads it.
struct ReadPanel {
    /// The panel TOC's entries; empty for a table's panel.
    toc: Vec<datei_web::ir::toc_read::ResolvedEntry>,
    /// The panel's name; `None` when the view has no panel.
    toc_name: Option<String>,
    panels: PanelSet,
    /// The request's carried query with the panel it chose.
    carried: CarriedQuery,
    /// The painted table, when the panel shows one.
    panel_table: Option<datei_web::viewer::PanelTable>,
    panel_filter: Option<PanelFilter>,
}

/// The navigation panel of the unit `base` reads, `base.carried` holding
/// the request's carried query without its panel: the view's `panel.table`
/// painted for this unit, else the panel TOC naming this view, resolved
/// now rather than captured: the headings it shows belong to the windows,
/// which a driving-file reload replaces. A view with neither has no panel,
/// and a `panel.table` that cannot be painted leaves it without one. A
/// table, or a TOC whose every link names this view, is the view's own,
/// and the reader can hide it. `finder` says whether the view has a finder
/// panel; `params` are the request's parameters with the toggles overlaid.
#[allow(clippy::too_many_arguments)]
fn read_panel(
    c: &rusqlite::Connection,
    view_id: datei_web::ir::ViewId,
    view_slug: &str,
    root: &ProjectRoot,
    base: &ReadingState,
    finder: bool,
    params: &RequestParams,
    links: &datei_web::viewer::entity_links::EntityLinks,
    group_toggle_label: &str,
) -> Result<ReadPanel, IrError> {
    let panel_label = datei_web::ir::view_config::resolve_panel_label(c, view_id)?;
    // The state a group's toggle link starts from: the panel the request
    // chose, a table's panel being the TOC the reader can switch.
    let toggle_state = ReadingState {
        carried: base
            .carried
            .clone()
            .with_panel(PanelSet { finder, toc: true, toc_own: true }, &params.0),
        ..base.clone()
    };
    let (toc, toc_name, toc_own, ready_table) = match datei_web::ir::view_config::resolve_panel_table(c, view_id)? {
        Some(table) => {
            let ready = match datei_web::ir::view_config::panel_table_state(c, view_id, &table)? {
                datei_web::ir::view_config::PanelTableState::Ready(id) => Some(id),
                _ => None,
            };
            let name = ready.map(|_| panel_label.unwrap_or(table));
            (Vec::new(), name, true, ready)
        }
        None => match datei_web::ir::toc::panel_toc_for_view(c, view_slug)? {
            Some((toc_id, name)) => {
                let toc = datei_web::ir::toc_read::resolve_toc(c, toc_id)?;
                let own = toc
                    .iter()
                    .flat_map(|e| e.links())
                    .all(|l| l.view_name.as_deref() == Some(view_slug));
                (toc, Some(panel_label.unwrap_or(name)), own, None)
            }
            None => (Vec::new(), None, false, None),
        },
    };
    let panels = PanelSet { finder, toc: toc_name.is_some(), toc_own };
    let carried = base.carried.clone().with_panel(panels, &params.0);
    // The panel's fast filter, and the term narrowing it; the carried
    // query holds a term only for a view with the filter.
    let panel_filter = match datei_web::ir::view_config::resolve_panel_filter_label(c, view_id)? {
        Some(label) => {
            let filter = match carried.groups().filter() {
                "" => None,
                term => {
                    let profile = datei_web::ir::IrDb::get_search_profile_in_conn(c)?;
                    let folder = datei_web::ir::search_strings::TextFolder::new(&profile);
                    datei_web::viewer::toc_filter::TocFilter::new(folder, term)
                }
            };
            Some(PanelFilter { label, filter })
        }
        None => None,
    };
    // The table is painted only for the panel that shows it.
    let panel_table = match ready_table {
        Some(table_id) if panels.shown(carried.panel()) == Panel::Toc => Some(datei_web::viewer::render_panel_table(
            &datei_web::ReadHandle::new(c),
            view_id,
            table_id,
            base.n,
            params,
            &carried,
            &ReadingState { carried: carried.clone(), ..base.clone() }.trigger_links(root, view_slug, links),
            &|key, open| toggle_state.group_href(root, view_slug, key, open),
            group_toggle_label,
            panel_filter.as_ref().and_then(|f| f.filter.as_ref()),
        )?),
        _ => None,
    };
    Ok(ReadPanel { toc, toc_name, panels, carried, panel_table, panel_filter })
}

/// What a reading route's query asks of its unit.
struct UnitRequest {
    address: UnitAddress,
    highlight: HighlightSpec,
    params: RequestParams,
    /// The search the reader came from, when the URL carries one.
    landing: Option<Landing>,
    /// The raw query, which carries the finder's state.
    raw_query: String,
}

impl UnitRequest {
    /// The request for the unit at path position `n`, from the query as a
    /// map and as raw text (the landing keeps repeated parameters).
    fn read(n: usize, query: &HashMap<String, String>, raw: Option<&str>) -> Self {
        Self {
            address: UnitAddress::from_query_map(n, query),
            highlight: HighlightSpec::from_query_map(query),
            params: RequestParams::from_query_map(query),
            landing: raw
                .and_then(Landing::parse)
                .map(|(landing, _)| landing)
                .filter(|landing| !landing.request.q.trim().is_empty()),
            raw_query: raw.unwrap_or("").to_string(),
        }
    }
}

/// `GET /{project}/{view}/chunk/{n}` — render chunk `n` of the view.
async fn chunk_handler(
    State(state): State<Arc<ServeState>>,
    Extension(gated): Extension<Arc<Project>>,
    Params((_, view, n)): Params<(String, String, usize)>,
    Query(query): Query<HashMap<String, String>>,
    RawQuery(raw): RawQuery,
) -> Response {
    let arrived = Instant::now();
    let request = UnitRequest::read(n, &query, raw.as_deref());
    serve_view_chunk(state, gated, view, request, arrived).await
}

/// `GET /{project}/{view}` — a view opens at its first chunk (position 0).
async fn view_root_handler(
    State(state): State<Arc<ServeState>>,
    Extension(gated): Extension<Arc<Project>>,
    Params((_, view)): Params<(String, String)>,
    Query(query): Query<HashMap<String, String>>,
    RawQuery(raw): RawQuery,
) -> Response {
    let arrived = Instant::now();
    let request = UnitRequest::read(0, &query, raw.as_deref());
    serve_view_chunk(state, gated, view, request, arrived).await
}

/// Shared body for the two reading routes: resolve the published project,
/// render chunk `n`, and frame it in the reading page. A landing from a
/// search result marks the unit's occurrences and adds the way back to
/// the results; whatever fails on the search side leaves the unit
/// unmarked.
async fn serve_view_chunk(
    state: Arc<ServeState>,
    gated: Arc<Project>,
    view: String,
    request: UnitRequest,
    arrived: Instant,
) -> Response {
    let target = gated.target();
    let ProjectTarget { title, views, db, finders } = target;
    if let Some(response) = gated.not_found_unless_published(&view) {
        return response;
    }
    let root = gated.root.clone();
    // Links into another view land on the views this presenter publishes.
    let links = datei_web::viewer::entity_links::EntityLinks::presenter(root.project(), views.into_iter().collect());
    let UnitRequest { mut address, highlight, params, landing, raw_query } = request;
    let search = gated.search(&state.search_service);
    let mut landed = None;
    if let (Some(landing), Some(search)) = (landing, &search) {
        let position = resolve_position(&db, view.clone(), address.clone()).await;
        if let Ok(Some(n)) = position {
            let marks = search
                .service
                .landing(
                    db.clone(),
                    search.project.clone(),
                    landing.clone(),
                    &view,
                    n,
                    params.clone(),
                    arrived,
                )
                .await
                .ok()
                .flatten();
            address = UnitAddress::Position(n);
            landed = Some(landing_model(
                &state.base,
                gated.shortcode.as_str(),
                &search.project,
                &landing,
                marks.as_ref(),
            ));
        }
    }
    let marks = landed.as_ref().map(mark_map);
    let view_for_read = view.clone();
    // The address is moved into the read, so keep a rendering
    // of it for the error log.
    let addressed = format!("{address:?}");
    let finder = finders.as_deref().and_then(|f| f.view(&view));
    let finder_label = finder.map(|f| f.settings().label.clone());
    let (find, find_notices, _) = carried_find(finders.as_deref(), &view, &raw_query);

    // A search hit the request lands on takes the focus instead.
    let focus = if landed.as_ref().is_some_and(|model| model.requested) {
        Focus::default()
    } else {
        Focus::from_query_map(&params.0)
    };
    let page = read_view_page(
        &db,
        root.clone(),
        focus,
        view_for_read,
        address,
        highlight,
        params,
        marks,
        links,
        finder_label,
        find,
        gated.labels().entries_of().to_string(),
    )
    .await;
    match page {
        Ok(Some(page)) => {
            // Only the panel that is shown asks the search about the chips.
            let chips = match finder {
                Some(_) if matches!(page.panels.shown(page.state.carried.panel()), Panel::Finder) => {
                    finder::evaluate_chips(search.as_ref(), &db, &view, &page.state.find.chips, arrived).await
                }
                _ => finder::ChipOutcome::none(),
            };
            let edition = Edition {
                root: &root,
                title: &title,
                links: gated.header_links(),
                theme: gated.page_theme(),
                labels: gated.labels(),
            };
            let back = landed.map(|model| model.back_to_results_href);
            let scoped = search.as_ref().and_then(|s| {
                let scoped = s.project.scope(&view)?;
                Some(ScopedConfig {
                    label: scoped.label.as_str(),
                    result_name: scoped.result_name.as_deref(),
                    result_sets: s.project.has_result_sets(&view),
                    filters: !scoped.filters.is_empty(),
                    facts: s.project.help_facts(),
                })
            });
            Html(
                view_reading_page(
                    &edition,
                    &view,
                    &page,
                    finder.map(|finder| FinderPanel {
                        finder,
                        notices: finder::panel_notices(&find_notices, finder, &chips),
                        chips,
                        help: search.as_ref().map(|s| s.project.help_facts()),
                    }),
                    scoped,
                    back.as_deref(),
                )
                .into_string(),
            )
            .into_response()
        }
        Ok(None) => not_found_response(),
        Err(e) => {
            tracing::error!(error = %e, project_id = %gated.shortcode, view = %view, unit = %addressed, "render view chunk");
            internal_error_response()
        }
    }
}

/// A route's path parameters. A path whose parameters do not parse (a unit that is not a number,
/// a segment that is not UTF-8) answers DaTEI's 404, which never echoes the path, where axum's
/// rejection would.
pub(crate) struct Params<T>(pub T);

impl<S: Send + Sync, T: serde::de::DeserializeOwned + Send> axum::extract::FromRequestParts<S> for Params<T> {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut axum::http::request::Parts, state: &S) -> Result<Self, Response> {
        match axum::extract::Path::<T>::from_request_parts(parts, state).await {
            Ok(axum::extract::Path(params)) => Ok(Params(params)),
            Err(_) => Err(not_found_response()),
        }
    }
}

fn not_found_response() -> Response {
    (
        StatusCode::NOT_FOUND,
        [("content-type", "text/plain; charset=utf-8")],
        "not found",
    )
        .into_response()
}

fn internal_error_response() -> Response {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        [("content-type", "text/plain; charset=utf-8")],
        "internal error",
    )
        .into_response()
}

// ===== Chrome (presenter GUI) — never styles edition content ==========

/// The presenter's chrome stylesheet, `serve/chrome.css`, served as
/// `/style.css`: edition header, home page, edition cards, reading-page
/// chrome. Its `:root` defines the `--datei-*` design tokens every chrome
/// rule reads; it loads no web font itself (a project's theme may link
/// bundled ones after it). Every
/// chrome rule is scoped under `.chrome` (the global popover frame and its
/// backdrop excepted, as the edition's popovers need them) and never targets `tei-*` edition
/// content. Its defaults for the edition's content (background, links,
/// popover frame) sit in the lowest layer, `datei-content`, so the edition's
/// own per-view CSS overrides each of them.
pub(crate) const PRESENTER_CSS: &str = include_str!("serve/chrome.css");

/// The finder's part of the reading state the address `raw` carries for
/// `view`: its request and the notices parsing it raised, the default when
/// the view has no finder; and whether it has one. The reading page and its
/// fragments take it from here, so none of them parses the finder's
/// parameters itself.
pub(super) fn carried_find(
    finders: Option<&finder::ProjectFinders>,
    view: &str,
    raw: &str,
) -> (finder::FinderRequest, Vec<finder::FinderNotice>, bool) {
    match finders.and_then(|f| f.view(view)) {
        Some(finder) => {
            let (request, notices) = finder::FinderRequest::parse(raw, finder);
            (request, notices, true)
        }
        None => (finder::FinderRequest::default(), Vec::new(), false),
    }
}

#[cfg(test)]
mod chrome_stylesheet_tests {
    use super::PRESENTER_CSS;

    /// The `:root` block that opens the stylesheet, and the rules after it.
    fn split_root() -> (&'static str, &'static str) {
        let start = PRESENTER_CSS.find(":root {").expect(":root block");
        let end = start + PRESENTER_CSS[start..].find('}').expect(":root closes");
        (&PRESENTER_CSS[start..end], &PRESENTER_CSS[end + 1..])
    }

    #[test]
    fn the_panel_opens_scrolled_to_the_current_entry() {
        let (_, rules) = split_root();
        let rule = rules
            .split('}')
            .find(|rule| rule.contains("scroll-initial-target: nearest"))
            .expect("a scroll-initial-target rule");
        for selector in [
            ".toc-current",
            ".panel-table a[aria-current]",
            ".finder-panel-body .units a[aria-current=\"page\"]",
        ] {
            assert!(rule.contains(selector), "{selector}");
        }
    }

    /// The `--datei-*` declarations of `:root`, as (name, value) in order.
    fn root_tokens() -> Vec<(String, String)> {
        let (root, _) = split_root();
        let declaration = regex::Regex::new(r"--datei-([a-z0-9-]+):\s*([^;]+);").unwrap();
        declaration
            .captures_iter(root)
            .map(|c| (c[1].to_string(), c[2].trim().to_string()))
            .collect()
    }

    /// A theme reaches the image viewer's shadow DOM through the
    /// iiif-image tokens only: each of the viewer's hooks reads one.
    #[test]
    fn the_image_viewer_hooks_read_the_iiif_image_tokens() {
        let (_, rules) = split_root();
        let rule = rules
            .split('}')
            .find(|rule| rule.contains(".chrome image-viewer {"))
            .expect("the image viewer's rule");
        for hook in ["stage", "control", "control-bg", "focus"] {
            assert!(
                rule.contains(&format!("--iv-{hook}: var(--datei-iiif-image-{hook});")),
                "--iv-{hook} in {rule}"
            );
        }
    }

    #[test]
    fn root_defines_exactly_the_contract_tokens_with_their_defaults() {
        let contract: Vec<(String, String)> = datei_web::chrome_contract::TOKENS
            .iter()
            .map(|t| (t.name.to_string(), t.default.to_string()))
            .collect();
        assert_eq!(
            root_tokens(),
            contract,
            "serve/chrome.css :root and chrome_contract::TOKENS must list the same tokens, \
             in the same order, with the same defaults"
        );
    }

    #[test]
    fn every_font_family_and_size_in_the_rules_reads_a_token() {
        let (_, rules) = split_root();
        let declaration = regex::Regex::new(r"(?:^|[;{}\s])(font(?:-family|-size)?):\s*([^;}]+)").unwrap();
        let family = r"var\(--datei-[a-z0-9-]+\)";
        let size = r"var\(--datei-size-[a-z0-9-]+\)";
        let family_only = regex::Regex::new(&format!("^{family}$")).unwrap();
        let size_only = regex::Regex::new(&format!("^{size}$")).unwrap();
        // The shorthand: optional style and weight, the size (with an optional
        // line height), then the family.
        let shorthand = regex::Regex::new(&format!(r"^(?:[a-z0-9]+ )*{size}(?:/[0-9.]+(?:em)?)? {family}$")).unwrap();
        let declarations: Vec<_> = declaration.captures_iter(rules).collect();
        assert!(declarations.len() > 50, "the font declarations are found");
        let offending: Vec<String> = declarations
            .iter()
            .filter(|c| {
                let value = c[2].trim();
                match &c[1] {
                    "font-family" => !family_only.is_match(value),
                    "font-size" => !size_only.is_match(value),
                    _ => value != "inherit" && !shorthand.is_match(value),
                }
            })
            .map(|c| c[0].trim().to_string())
            .collect();
        assert!(
            offending.is_empty(),
            "font declarations outside :root in serve/chrome.css that read no \
             var(--datei-…) token; add a token to :root and chrome_contract::TOKENS: {offending:#?}"
        );
    }

    #[test]
    fn every_token_a_rule_reads_is_defined_on_root() {
        let (root, rules) = split_root();
        let read = regex::Regex::new(r"var\(--datei-([a-z0-9-]+)").unwrap();
        for token in read.captures_iter(rules).map(|c| c[1].to_string()) {
            assert!(
                root.contains(&format!("--datei-{token}:")),
                "a rule reads --datei-{token}, which :root does not define: \
                 define it on :root in serve/chrome.css and in chrome_contract::TOKENS, \
                 or read an existing token"
            );
        }
    }

    #[test]
    fn every_contract_token_is_read() {
        let (root, rules) = split_root();
        for token in datei_web::chrome_contract::TOKENS {
            let read = format!("var(--datei-{})", token.name);
            assert!(
                rules.contains(&read) || root.contains(&read),
                "--datei-{} is in chrome_contract::TOKENS but no rule or token reads it",
                token.name
            );
        }
    }

    /// A rule outside the layer blocks would be unlayered and win over every
    /// layer, a project's theme included: the stylesheet is a `datei-chrome`
    /// block, then a `datei-content` block, and nothing else.
    #[test]
    fn every_rule_sits_in_the_chrome_or_the_content_layer() {
        let comments = regex::Regex::new(r"(?s)/\*.*?\*/").unwrap();
        let css = comments.replace_all(PRESENTER_CSS, "");
        let mut rest = css.trim();
        for layer in [super::CHROME_LAYER, super::CONTENT_LAYER] {
            let opening = format!("@layer {layer} {{");
            let body = rest
                .strip_prefix(opening.as_str())
                .unwrap_or_else(|| panic!("serve/chrome.css's next block is not `{opening}`; put the rule in a layer"));
            let mut depth = 1;
            let close = body
                .char_indices()
                .find(|&(_, c)| {
                    match c {
                        '{' => depth += 1,
                        '}' => depth -= 1,
                        _ => {}
                    }
                    depth == 0
                })
                .map(|(i, _)| i)
                .expect("the layer block closes");
            rest = body[close + 1..].trim();
        }
        assert!(
            rest.is_empty(),
            "serve/chrome.css has rules after its layer blocks; put them inside one: {rest}"
        );
    }

    #[test]
    fn colours_come_only_from_the_root_tokens() {
        let (_, rules) = split_root();
        let literal = regex::Regex::new(r"#[0-9a-fA-F]{3,8}\b|rgba?\(|hsla?\(").unwrap();
        let offending: Vec<&str> = rules.lines().filter(|line| literal.is_match(line)).collect();
        assert!(
            offending.is_empty(),
            "colour literals outside :root in serve/chrome.css; read a \
             var(--datei-…) token instead, or add a token to :root and \
             chrome_contract::TOKENS: {offending:#?}"
        );
    }
}
