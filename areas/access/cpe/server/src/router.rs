//! CPE's router: the overview of the projects, the shared static files, each
//! project's assets and one explicit route per configured page, closed by a
//! fallback.
//!
//! ## Routing design
//!
//! The routes are the paths below the mount: a host nests this router at the
//! base, and a handler sees the request path without it. What a handler
//! writes into its answer (a page's links, a `Location`, a cookie's `Path`)
//! is built from the base (`cpe_core::url`), and no handler writes the request
//! path there in any other way.
//!
//! Every page is registered under its full path (`/<project id><route>`), so
//! an unknown path under a project matches no route and reaches the fallback.
//! [`build`] always sets that fallback. It renders the project's not-found
//! page under a loaded project's id, answers 503 under the id of a project
//! that failed to load, and renders CPE's own not-found page otherwise, an
//! unknown project's id included. It never
//! redirects and never puts the request path into the response; see
//! `fallback_handler`.
//!
//! ## Route-param syntax boundary (axum 0.8 / matchit 0.8)
//!
//! axum 0.8 requires `{name}` and `{*path}` syntax; the old `:name`/`*path`
//! panics at startup. CPE's config language and IR keep `:name` syntax
//! (`docs/src/cpe/config-language.md`). The boundary translation is applied
//! only where a route string is handed to `app.route(…)`, via
//! `axum_route(...)`.

use std::collections::{BTreeSet, HashMap};
use std::convert::Infallible;
use std::sync::Arc;

use axum::extract::{Path, Request};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode, Uri};
use axum::response::sse::Event;
use axum::response::{IntoResponse, Redirect, Response, Sse};
use axum::routing::get;
use axum::Router;
use cpe_components::component::browse_form::BROWSE_FRAGMENT_SEGMENT;
use cpe_core::theme::Appearance;
use cpe_core::url::{Base, ROOT};
use cpe_core::util::{hidden_pairs_dropping, normalize_query, search_query_param};
use cpe_web::page::Indexing;
use datastar::prelude::{ElementPatchMode, ExecuteScript, PatchElements, PatchSignals};
use futures_util::stream;

use crate::assets::AssetInventory;
use crate::request::{query_pairs, RequestedAppearance, RequestedLang};
use crate::{static_files, unavailable};

// ── Route-param syntax translation (CPE config syntax → axum 0.8 matchit) ────

/// Translate a CPE config-language route path to the syntax required by axum 0.8
/// (matchit 0.8): `:name` → `{name}` and a trailing `*path` wildcard → `{*path}`.
///
/// CPE's config files and IR use `:name` syntax; this boundary translation is
/// applied **only** where the route string is handed to `app.route(…)`. The
/// config language, the IR and the param-extractor keep `:name`.
///
/// Paths with no param segments pass through unchanged.
/// See the unit tests in the `tests` module for examples.
pub(crate) fn axum_route(route: &str) -> String {
    let mut out = String::with_capacity(route.len() + 4);
    for segment in route.split('/') {
        out.push('/');
        if let Some(name) = segment.strip_prefix(':') {
            // Named parameter: `:name` → `{name}`
            out.push('{');
            out.push_str(name);
            out.push('}');
        } else if let Some(name) = segment.strip_prefix('*') {
            // Wildcard catch-all: `*path` → `{*path}`
            out.push('{');
            out.push('*');
            out.push_str(name);
            out.push('}');
        } else {
            out.push_str(segment);
        }
    }
    // strip the leading extra '/' added before the first (empty) segment from split
    out[1..].to_owned()
}

// ── Status-code mapping ───────────────────────────────────────────────────────

/// Map a page's [`cpe_core::view_data::PageStatus`] to the response's HTTP status:
/// `Ok` → 200, `NotFound` → 404, `Error` → 500.
fn status_code(status: cpe_core::view_data::PageStatus) -> StatusCode {
    match status {
        cpe_core::view_data::PageStatus::Ok => StatusCode::OK,
        cpe_core::view_data::PageStatus::NotFound => StatusCode::NOT_FOUND,
        cpe_core::view_data::PageStatus::Error => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

/// Build CPE's router over the loaded projects.
///
/// `unavailable` holds the ids of the projects that failed to load: no
/// route is registered for them, and the fallback answers their prefix 503.
/// `assets` is every loaded project's asset inventory. Each handler closure
/// gets a clone of `origin_cfg` and resolves its own request's public origin
/// from it, so one process can answer under several hosts.
///
/// `base` is where a host mounts the router. No route holds it: the route
/// paths are the layout of `cpe_core::url` at the root, and `base` goes into
/// what the handlers answer.
///
/// `hidden_ids` holds the ids of the Hidden projects: their pages and their
/// 404 carry the robots meta, and the overview leaves them out. The
/// `X-Robots-Tag` header is not set here but by
/// `request::robots_for_hidden_projects`, layered over this router.
pub(crate) fn build(
    projects: &[Arc<cpe_web::project::Project>],
    unavailable: &[String],
    assets: &AssetInventory,
    origin_cfg: crate::request::OriginConfig,
    base: &Base,
    hidden_ids: &Arc<BTreeSet<String>>,
) -> Router {
    let served = Arc::new(projects.to_vec());
    let listed = projects
        .iter()
        .filter(|project| !hidden_ids.contains(project.id()))
        .cloned()
        .collect();
    // The shared static files for a page without a project (the overview,
    // CPE's own not-found). The viewer's files sit in a directory of the same
    // table, as `document_head` asks for them.
    let mut app = static_routes(Router::new(), &ROOT.static_dir()).route(
        &ROOT.home(),
        get(site_index_handler(Arc::new(listed), origin_cfg.clone(), base.clone())),
    );
    for project in projects {
        let indexing = indexing_of(hidden_ids, project.id());
        let routes = ROOT.project(project.id());
        // The same files once more under the project, where its pages load
        // them from, and the project's own files (a cover image). Both
        // segments start with `_`, which the first segment of a page's route
        // never does (`DiagnosticKind::ReservedRoute`), so neither can
        // collide with a page.
        app = static_routes(app, &routes.static_dir());
        let project_assets = assets.clone();
        let project_id = project.id().to_owned();
        app = app.route(
            &axum_route(&routes.asset("*path")),
            get(move |Path(path): Path<String>, headers: HeaderMap| {
                std::future::ready(project_assets.serve(&project_id, &path, &headers))
            }),
        );
        for (idx, page) in project.config().pages.iter().enumerate() {
            // Build the full path for this page.
            let home = routes.home();
            let p = if page.route == "/" {
                home.trim_end_matches('/').to_owned()
            } else {
                routes.page(&page.route)
            };

            if page.params.is_empty() {
                // Static page: no path parameters — use the simple handler.
                app = app.route(
                    &axum_route(&p),
                    get(make_handler(
                        Arc::clone(project),
                        idx,
                        origin_cfg.clone(),
                        base.clone(),
                        indexing,
                    )),
                );

                // For the root page, also register the trailing-slash form.
                // axum 0.8 does not automatically redirect or match `/<id>/`
                // when only `/<id>` is registered, so both must be explicit.
                if page.route == "/" {
                    app = app.route(
                        &axum_route(&home),
                        get(make_handler(
                            Arc::clone(project),
                            idx,
                            origin_cfg.clone(),
                            base.clone(),
                            indexing,
                        )),
                    );
                }

                if has_browse_form(page) {
                    let browse_path = format!("{p}/{BROWSE_FRAGMENT_SEGMENT}");
                    app = app.route(
                        &axum_route(&browse_path),
                        get(make_browse_fragment_handler(
                            Arc::clone(project),
                            idx,
                            origin_cfg.clone(),
                            base.clone(),
                        )),
                    );
                }

                // No fragment route for the record viewer: every `resource-detail`
                // with media renders `record--viewer`, whose pager pages client-side
                // via the `$plate` signal + `goToPage`, never `@get`
                // (`dsp-incubator cpe/docs/adr/0007-fragment-swaps-are-transient.md`).

                let has_compound_viewer = page
                    .body
                    .iter()
                    .any(|c| matches!(c, cpe_core::ir::Component::CompoundViewer { .. }));
                if has_compound_viewer {
                    let compound_path = format!(
                        "{}/{}",
                        p,
                        cpe_components::component::compound_viewer::COMPOUND_FRAGMENT_SEGMENT
                    );
                    app = app.route(
                        &axum_route(&compound_path),
                        get(make_compound_fragment_handler(
                            Arc::clone(project),
                            idx,
                            origin_cfg.clone(),
                            base.clone(),
                        )),
                    );
                }
            } else {
                // Parameterised page (e.g. `/characters/:id`): translate the
                // CPE `:name` param syntax to axum 0.8's `{name}` syntax before
                // registering. The config/IR are not changed.
                app = app.route(
                    &axum_route(&p),
                    get(make_parameterized_handler(
                        Arc::clone(project),
                        idx,
                        origin_cfg.clone(),
                        base.clone(),
                        indexing,
                    )),
                );

                // No record-viewer fragment route here either (see the note in
                // the static-page branch above).

                if has_browse_form(page) {
                    let browse_path = format!("{p}/{BROWSE_FRAGMENT_SEGMENT}");
                    app = app.route(
                        &axum_route(&browse_path),
                        get(make_browse_fragment_handler_param(
                            Arc::clone(project),
                            idx,
                            origin_cfg.clone(),
                            base.clone(),
                        )),
                    );
                }

                let has_compound_viewer_param = page
                    .body
                    .iter()
                    .any(|c| matches!(c, cpe_core::ir::Component::CompoundViewer { .. }));
                if has_compound_viewer_param {
                    let compound_path = format!(
                        "{}/{}",
                        p,
                        cpe_components::component::compound_viewer::COMPOUND_FRAGMENT_SEGMENT
                    );
                    app = app.route(
                        &axum_route(&compound_path),
                        get(make_compound_fragment_handler_param(
                            Arc::clone(project),
                            idx,
                            origin_cfg.clone(),
                            base.clone(),
                        )),
                    );
                }
            }
        }
    }

    // A router without a fallback of its own inherits the outer router's when
    // it is nested, which would hand CPE's unknown paths to another capability.
    app.fallback(fallback_handler(
        served,
        unavailable.into(),
        Arc::clone(hidden_ids),
        origin_cfg,
        base.clone(),
    ))
}

fn has_browse_form(page: &cpe_core::ir::Page) -> bool {
    page.body
        .iter()
        .any(|c| matches!(c, cpe_core::ir::Component::ResourceList { id: Some(_), .. }))
}

fn page_query(page: &cpe_core::ir::Page, raw: Option<&str>) -> Option<String> {
    if has_browse_form(page) {
        normalize_query(raw, &["datastar"])
    } else {
        raw.map(ToOwned::to_owned)
    }
}

/// Whether the pages of project `id` may be indexed.
fn indexing_of(hidden_ids: &BTreeSet<String>, id: &str) -> Indexing {
    if hidden_ids.contains(id) {
        Indexing::NoIndex
    } else {
        Indexing::Indexable
    }
}

/// Serve the static table, and the viewer's files in its `image-viewer`
/// directory, from `dir`.
fn static_routes(app: Router, dir: &cpe_core::url::StaticDir) -> Router {
    app.route(
        &axum_route(&dir.file("*path")),
        get(|Path(path): Path<String>, headers: HeaderMap| std::future::ready(static_files::serve(&path, &headers))),
    )
    .route(&axum_route(&dir.file("image-viewer/*path")), get(serve_viewer_asset))
}

/// The overview of the projects, at the router's root: one teaser per loaded
/// project that is not hidden. A project that did not load has none.
///
/// `?appearance=` sets the cookie and redirects to the page without it, as
/// on a project's page; no other query key is read or removed. The page is
/// in one of the built-in languages: there is no project to declare any.
fn site_index_handler(
    projects: Arc<Vec<Arc<cpe_web::project::Project>>>,
    origin_cfg: crate::request::OriginConfig,
    base: Base,
) -> impl Fn(Request) -> std::future::Ready<Response> + Clone + Send + 'static {
    move |req: Request| {
        let requested = req
            .extensions()
            .get::<RequestedLang>()
            .cloned()
            .unwrap_or(RequestedLang { prefs: Vec::new(), from_query: false });
        let requested_appearance = req
            .extensions()
            .get::<RequestedAppearance>()
            .cloned()
            .unwrap_or(RequestedAppearance { value: None, from_query: false });
        let public_origin = origin_cfg.resolve(req.headers());
        let secure = is_secure_origin(&public_origin);
        if let Some(redirect) = redirect_without_keys(req.uri(), &["appearance"], &requested_appearance, &base, secure)
        {
            return std::future::ready(redirect);
        }

        let lang = cpe_core::lang::resolve_builtin(&requested.prefs);
        let teasers: Vec<_> = projects.iter().map(|project| project.teaser(&lang)).collect();
        let markup = cpe_web::page::render_site_index(
            &base,
            &teasers,
            &lang,
            requested_appearance.value.unwrap_or_default(),
            &public_origin,
        );
        let mut resp = (StatusCode::OK, markup).into_response();
        attach_lang_cookie(&mut resp, &requested, lang.as_str(), &base, secure);
        std::future::ready(resp)
    }
}

/// The id of the project a path below the base belongs to, if any project
/// has it: the first segment of the undecoded path, byte for byte.
///
/// - Strip exactly one leading `/`.
/// - Take up to the next `/` (or the rest of the string).
/// - An empty segment is `None`; any other is compared with a project id for EXACT STRING EQUALITY
///   by the caller — no percent-decoding, no case-folding, no normalization, no prefix matching.
///
/// This is why `//evil.example/x` belongs to no project, never to
/// `evil.example`: stripping one leading `/` leaves `/evil.example/x`, whose
/// first segment is empty. Whatever asks which project a path belongs to asks
/// this one function, so no two answers differ. The segment is never echoed
/// into a response.
pub(crate) fn project_segment(path: &str) -> Option<&str> {
    let rest = path.strip_prefix('/').unwrap_or(path);
    let segment = rest.split('/').next().unwrap_or(rest);
    (!segment.is_empty()).then_some(segment)
}

/// Router-wide fallback for any path that matched no route registered above.
///
/// **Project resolution** is [`project_segment`]'s, compared with the known
/// project ids.
///
/// - The id of a project that failed to load → 503 ([`unavailable::response_with`]) with
///   `cpe_web::page::render_unavailable_site`, the offline page in CPE's bare chrome and a built-in
///   language: the project exists and is not served, which is not a missing page. An unknown
///   project is not among them and falls to the last case.
/// - A loaded project's id → `cpe_web::page::render_not_found_project`: the project's own 404, full
///   project chrome and its `theme {}`, with the robots meta when the project is hidden.
/// - No match, an unknown project's id included → `cpe_web::page::render_not_found_site`: CPE's own
///   404, product-default knob, built-in language resolution.
///
/// Both 404s carry `Cache-Control: no-store`, as the 503 does.
///
/// **`current_path` for the chrome is pinned**, never the unmatched request
/// path, and no query string is carried over: the project's 404 passes
/// the project's home (`ProjectUrls::home`) with `current_query: None`, and
/// CPE's own and the offline page take no path at all. The failed path therefore appears nowhere in
/// the response — not in the visible copy, not in the lang-switcher or
/// appearance-toggle hrefs `shell_header` builds from
/// `current_path`/`current_query` either. Consequence: the language switcher
/// of a project's 404 navigates to the project home rather than re-rendering
/// the same 404.
///
/// Reads `RequestedLang`/`RequestedAppearance` from request extensions
/// defensively (defaulting to empty prefs / no appearance) — `activation`
/// layers `resolve_request_prefs` over the whole router including this
/// fallback, but router-only tests build a bare `Router` without it,
/// mirroring every other handler in this file.
///
/// O(1), no DB access, no body extractor — a fallback answers all HTTP
/// methods on an unmatched path (a POST to `/nope` renders this page too);
/// every matched route keeps its own method/405 behaviour.
fn fallback_handler(
    projects: Arc<Vec<Arc<cpe_web::project::Project>>>,
    unavailable: Arc<[String]>,
    hidden_ids: Arc<BTreeSet<String>>,
    origin_cfg: crate::request::OriginConfig,
    base: Base,
) -> impl Fn(Request) -> std::future::Ready<Response> + Clone + Send + 'static {
    move |req: Request| {
        let public_origin = origin_cfg.resolve(req.headers());
        let segment = project_segment(req.uri().path());

        let requested = req
            .extensions()
            .get::<RequestedLang>()
            .cloned()
            .unwrap_or(RequestedLang { prefs: Vec::new(), from_query: false });
        let requested_appearance = req
            .extensions()
            .get::<RequestedAppearance>()
            .cloned()
            .unwrap_or(RequestedAppearance { value: None, from_query: false });
        let appearance = requested_appearance.value.unwrap_or_default();

        if segment.is_some_and(|segment| unavailable.iter().any(|id| id == segment)) {
            let lang = cpe_core::lang::resolve_builtin(&requested.prefs);
            let page = cpe_web::page::render_unavailable_site(&base, &lang, appearance);
            return std::future::ready(unavailable::response_with(page));
        }

        let matched_project = segment.and_then(|segment| projects.iter().find(|p| p.id() == segment));

        if let Some(location) =
            matched_project.and_then(|project| slashless_page(project, &base, req.uri(), req.method()))
        {
            return std::future::ready(
                (
                    StatusCode::PERMANENT_REDIRECT,
                    [
                        (header::LOCATION, location),
                        (header::CACHE_CONTROL, "no-cache".to_owned()),
                    ],
                )
                    .into_response(),
            );
        }

        let markup = match matched_project {
            Some(project) => {
                // The raw first segment matched a loaded project id.
                let site = &project.config().site;
                let lang = cpe_core::lang::resolve(&requested.prefs, site);
                let home_path = base.project(project.id()).home();
                let ctx = cpe_components::component::context::RenderContext {
                    base: &base,
                    lang,
                    project_id: project.id(),
                    current_path: &home_path,
                    current_query: None,
                    route_params: &[],
                    appearance,
                    selected_image: 0,
                    strip_open: true,
                    link_routes: &HashMap::new(),
                    media_properties: &HashMap::new(),
                    media_items: &[],
                    linked_document: None,
                    media_thumbs: &HashMap::new(),
                    // Intentionally empty: `render_not_found_project`
                    // never consumes `compound_members`/`compound_parents`/
                    // `class_list_routes` — if that changes, thread the
                    // project's real values here (e.g.
                    // `project.class_list_routes()`) instead.
                    compound_members: &[],
                    compound_parents: &HashMap::new(),
                    class_list_routes: &HashMap::new(),
                    public_origin: &public_origin,
                    incoming_links: None,
                    resource_links: &[],
                };
                cpe_web::page::render_not_found_project(site, &ctx, indexing_of(&hidden_ids, project.id()))
            }
            None => {
                // No loaded project id matches the raw first segment.
                let lang = cpe_core::lang::resolve_builtin(&requested.prefs);
                cpe_web::page::render_not_found_site(&base, &lang, appearance)
            }
        };

        // Not stored, like the 503: the next re-activation may serve what is missing now.
        std::future::ready((StatusCode::NOT_FOUND, [(header::CACHE_CONTROL, "no-store")], markup).into_response())
    }
}

fn slashless_page(
    project: &cpe_web::project::Project,
    base: &Base,
    uri: &Uri,
    method: &axum::http::Method,
) -> Option<String> {
    if method != axum::http::Method::GET && method != axum::http::Method::HEAD {
        return None;
    }
    let rest = uri.path().strip_prefix('/')?.strip_prefix(project.id())?;
    let trimmed = rest.trim_end_matches('/');
    if trimmed.len() == rest.len() || trimmed.is_empty() || !trimmed.starts_with('/') {
        return None;
    }
    let is_page = project
        .config()
        .pages
        .iter()
        .any(|page| page.route != "/" && route_matches(&page.route, trimmed));
    if !is_page {
        return None;
    }
    let path = base.project(project.id()).page(trimmed);
    Some(match uri.query() {
        Some(query) => format!("{path}?{query}"),
        None => path,
    })
}

fn route_matches(route: &str, path: &str) -> bool {
    let (mut route, mut path) = (route.split('/'), path.split('/'));
    loop {
        match (route.next(), path.next()) {
            (None, None) => return true,
            (Some(r), Some(p)) if r.starts_with(':') && !p.is_empty() => {}
            (Some(r), Some(p)) if r == p => {}
            _ => return false,
        }
    }
}

/// Parse a named query parameter as a 1-based `u32`.
///
/// Returns the parsed value when present and `>= 1`; defaults to `1` in all
/// failure cases: absent, empty, non-numeric, zero, or overflow.
/// This function is **total** — it never panics.
fn parse_u32_param(query: Option<&str>, name: &str) -> u32 {
    query_pairs(query)
        .find(|(k, _)| *k == name)
        .and_then(|(_, v)| v.parse::<u32>().ok())
        .filter(|&n| n >= 1)
        .unwrap_or(1)
}

/// Parse the `page=` query parameter as a 1-based `u32` page number.
///
/// Returns the parsed value when present and `>= 1`; defaults to `1` in all
/// failure cases: absent, empty, non-numeric, or zero. On a numeric value
/// that overflows `u32` (`ParseIntError::kind() == IntErrorKind::PosOverflow`)
/// this SATURATES to `u32::MAX` instead of falling back to `1` — the
/// pagination arithmetic behind `Project::page_data` clamps `page` to the
/// last page *before* multiplying, so an absurdly large `page` still lands
/// on the last page like any other out-of-range value, and
/// `canonical_page_redirect` can canonicalise it to that effective page in
/// one hop. Parses itself rather than delegating to `parse_u32_param`, which
/// maps overflow to `1`, same as every other failure case.
fn parse_page_param(query: Option<&str>) -> u32 {
    let raw = query_pairs(query).find(|(k, _)| *k == "page").map(|(_, v)| v);
    match raw {
        None => 1,
        Some(v) => match v.parse::<u32>() {
            Ok(n) if n >= 1 => n,
            Ok(_) => 1,
            Err(e) if e.kind() == &std::num::IntErrorKind::PosOverflow => u32::MAX,
            Err(_) => 1,
        },
    }
}

/// Return the (first) raw value for the `page=` query parameter, borrowed
/// from `query` (no allocation) — empty value included.
///
/// Uses the SAME occurrence semantics as `parse_u32_param`: the first `page`
/// pair wins, regardless of emptiness. A bare `?page` (no `=`) yields
/// `Some("")`. `None` iff no `page` key is present at all. Deliberately
/// **not** `query_param_one`, which skips empty values — that would make
/// `?page=&page=2` non-idempotent under `canonical_page_redirect`.
fn raw_page_param(query: Option<&str>) -> Option<&str> {
    query_pairs(query).find(|(k, _)| *k == "page").map(|(_, v)| v)
}

/// Rebuild `query`'s pairs, dropping every `page` pair (`page=…`, `page=`,
/// bare `page`) and appending exactly one canonical `page=<page>` at the end.
/// Every other pair is kept, in order, re-emitted as `k=v` (a bare key
/// normalises to `k=`); empty-key pairs (`?&page=…`) are skipped. Both of
/// those normalisations make repeated application idempotent.
///
/// `canonical_page_query(None, 2)` → `"page=2"`.
///
/// Deliberately NOT built on `cpe-components`' `override_query_param`:
/// that helper rewrites each matching pair in place
/// (`?page=&page=2` → `page=1&page=1`), which is loop-safe but not
/// canonical — a different semantics than this needs.
fn canonical_page_query(query: Option<&str>, page: u32) -> String {
    let mut kept: Vec<String> = query_pairs(query)
        .filter(|(k, _)| !k.is_empty() && *k != "page")
        .map(|(k, v)| format!("{k}={v}"))
        .collect();
    kept.push(format!("page={page}"));
    kept.join("&")
}

/// Guard-return for the two HTML page handlers: when a **page** request's
/// raw `page` param is present and does not match the effective page after
/// clamping, produce a `303 See Other` to the same path with exactly one
/// canonical `page=<effective>` and every other pair preserved in order.
///
/// `None` (no redirect) when:
/// - `status != 200` (a 404-ing sibling component must not be masked as a 303 → 404 — the visitor
///   should see the real 404, not a redirect to it);
/// - the page has no `List` component with `Pagination::PerPage(_)`;
/// - `raw_page_param(query)` is `None` (no `page` param at all — never redirect just because a
///   request omitted it).
///
/// Otherwise, `raw != effective.to_string()` is the redirect condition
/// (covers out of range, `0`, `abc`, `03`, `+3`, empty — all canonicalise in
/// one hop; `raw := effective` is a fixed point, so this never loops).
///
/// Called as a guard-return right AFTER `Project::page_data` (not before)
/// because it needs the effective (clamped) `page` from the hydrated
/// `ResourceListPage`. The one extra count+hydrate (and the page's side
/// lookups) on an out-of-range request is the accepted cost of that order.
/// `Location` is always a relative `path?query`, never built from
/// `Host`/origin. `path` is the request's public path, the base included.
fn canonical_page_redirect(
    path: &str,
    query: Option<&str>,
    status: StatusCode,
    components: &[cpe_core::view_data::ComponentData],
) -> Option<Response> {
    if status != StatusCode::OK {
        return None;
    }
    let list_page = components.iter().find_map(|c| match c {
        cpe_core::view_data::ComponentData::List(p) if matches!(p.pagination, cpe_core::ir::Pagination::PerPage(_)) => {
            Some(p)
        }
        _ => None,
    })?;
    let raw = raw_page_param(query)?;
    if raw == list_page.page.to_string() {
        return None;
    }
    let location = format!("{path}?{}", canonical_page_query(query, list_page.page));
    Some(Redirect::to(&location).into_response())
}

/// Return the (first) raw value for a single-value query-param key, borrowed
/// from `query` (no allocation).
///
/// `?sort=name` with `key="sort"` → `Some("name")`. Absent key, or a `key=`
/// with no value, → `None`. If the key is repeated, the first **non-empty**
/// value wins — empty values are skipped (`?sort=&sort=name` → `Some("name")`).
/// This differs from `parse_u32_param`, which inspects the first occurrence
/// regardless of emptiness (`?page=&page=2` fails to parse and defaults to 1).
///
/// This function is **total** — it never panics.
fn query_param_one<'q>(query: Option<&'q str>, key: &str) -> Option<&'q str> {
    query_pairs(query).find(|(k, v)| *k == key && !v.is_empty()).map(|(_, v)| v)
}

/// Resolve the effective sort criteria for a `ResourceList` request, in
/// three tiers: (1) the raw `?sort=` value parsed via `Sort::parse_wire` (the
/// built-ins); else (2) the value matched against the list's declared
/// `order-by` keys (`order_options` — the option's
/// `OrderOption::sort`); else (3) `config_sorts`. Tier 3 also covers an
/// absent param, `"default"`, and any unrecognized token — the documented
/// silent "As curated" fallback.
///
/// `name_property` is the list's `order-name-property`: when `Some`, the
/// built-in `name`/`name-desc` rows order by that property instead of `name`.
/// The wire tokens themselves never change.
///
/// Extracted as a standalone pure function so the override/fallback logic is
/// unit-testable without a full router/DB setup.
fn resolve_sorts(
    current_query: Option<&str>,
    config_sorts: &[cpe_core::ir::Sort],
    order_options: &[cpe_core::ir::OrderOption],
    name_property: Option<&str>,
) -> Vec<cpe_core::ir::Sort> {
    match query_param_one(current_query, "sort") {
        Some(raw) => cpe_core::ir::sorts_for_order_key(raw, config_sorts, order_options, name_property),
        None => config_sorts.to_vec(),
    }
}

/// Cap on the number of distinct values a single facet query-param key may
/// contribute to a `TargetIn` where-clause.
pub(crate) const MAX_FACET_VALUES: usize = 256;

pub(crate) fn facet_param_values(query: Option<&str>, key: &str) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    hidden_pairs_dropping(query, &[])
        .into_iter()
        .filter(|(k, value)| k == key && !value.is_empty())
        .map(|(_, value)| value)
        .filter(|value| seen.insert(value.clone()))
        .take(MAX_FACET_VALUES)
        .collect()
}

struct RequestParams<'q>(Option<&'q str>);

impl cpe_core::view_data::PageParams for RequestParams<'_> {
    fn list_page(&self) -> u32 {
        parse_page_param(self.0)
    }

    fn member(&self) -> u32 {
        parse_u32_param(self.0, "member")
    }

    fn reader_page(&self) -> Option<&str> {
        query_param_one(self.0, "page")
    }

    fn sorts(
        &self,
        config: &[cpe_core::ir::Sort],
        options: &[cpe_core::ir::OrderOption],
        name_property: Option<&str>,
    ) -> Vec<cpe_core::ir::Sort> {
        resolve_sorts(self.0, config, options, name_property)
    }

    fn facet_values(&self, property: &str) -> Vec<String> {
        facet_param_values(self.0, property)
    }

    fn search(&self) -> String {
        search_query_param(self.0)
    }
}

const PREFERENCE_COOKIE_MAX_AGE_SECS: u32 = 365 * 24 * 60 * 60;

fn preference_cookie_attrs(base: &Base, secure: bool) -> String {
    let secure = if secure { "; Secure" } else { "" };
    format!(
        "Path={}; Max-Age={PREFERENCE_COOKIE_MAX_AGE_SECS}; SameSite=Lax{secure}",
        base.cookie_path()
    )
}

fn is_secure_origin(public_origin: &str) -> bool {
    public_origin.starts_with("https://")
}

/// Attach a `Set-Cookie: lang=<resolved>` header when the preference came from
/// `?lang=`.
///
/// The cookie value is always the resolved language code (validated before
/// this call), never the raw query-string value. This prevents cookie
/// poisoning with unvalidated input.
fn attach_lang_cookie(resp: &mut Response, requested: &RequestedLang, cookie_value: &str, base: &Base, secure: bool) {
    if requested.from_query {
        let cookie = format!("lang={cookie_value}; {}", preference_cookie_attrs(base, secure));
        let hv = HeaderValue::from_str(&cookie)
            .expect("Set-Cookie value built from a validated language code and base has no control chars");
        resp.headers_mut().insert(header::SET_COOKIE, hv);
    }
}

fn attach_appearance_cookie(resp: &mut Response, requested: &RequestedAppearance, base: &Base, secure: bool) {
    if requested.from_query {
        let cookie = match requested.value {
            Some(Appearance::Dark) => format!("appearance=dark; {}", preference_cookie_attrs(base, secure)),
            // Light is the default; clear any persisted dark choice.
            Some(Appearance::Light) => {
                let secure = if secure { "; Secure" } else { "" };
                format!("appearance=; Path={}; Max-Age=0; SameSite=Lax{secure}", base.cookie_path())
            }
            None => return,
        };
        let hv = HeaderValue::from_str(&cookie)
            .expect("Set-Cookie for appearance has a validated base and no control chars");
        // Append (not insert) so a lang cookie is not displaced.
        resp.headers_mut().append(header::SET_COOKIE, hv);
    }
}

/// Query keys `override_redirect` strips with a 303. `appearance` is live
/// (it sets the appearance cookie); `accent`/`background`/`typeface`/`reset`
/// are retired keys, stripped so an old inbound link carrying one never
/// reaches an href the page emits (pager, language, facet links preserve the
/// query).
const STRIPPED_QUERY_KEYS: &[&str] = &["appearance", "accent", "background", "typeface", "reset"];

/// If the query carries any of `keys` (bare or `key=value`), return a 303 to
/// the SAME path with every such pair dropped and the rest kept in order, and
/// attach the appearance cookie (a no-op unless `?appearance=` parsed).
/// Returns `None` when no pair matches. The `Location` is the base and
/// `uri.path()`, so a caller must be a matched route, never the catch-all
/// fallback (whose path may be `//host/…`, which at a root mount would be
/// written as it is). The overview's route matches `/` alone.
fn redirect_without_keys(
    uri: &Uri,
    keys: &[&str],
    appearance: &RequestedAppearance,
    base: &Base,
    secure: bool,
) -> Option<Response> {
    let pairs: Vec<&str> = uri.query().unwrap_or("").split('&').filter(|kv| !kv.is_empty()).collect();
    let kept: Vec<&str> = pairs
        .iter()
        .copied()
        .filter(|kv| !keys.contains(&kv.split('=').next().unwrap_or(kv)))
        .collect();
    if kept.len() == pairs.len() {
        return None;
    }
    let path = base.request_path(uri.path());
    let location = if kept.is_empty() {
        path
    } else {
        format!("{path}?{}", kept.join("&"))
    };
    // Redirect::to yields 303 See Other (a GET on the clean URL).
    let mut resp = Redirect::to(&location).into_response();
    attach_appearance_cookie(&mut resp, appearance, base, secure);
    Some(resp)
}

/// Project pages: any [`STRIPPED_QUERY_KEYS`] key → 303 to the clean URL,
/// setting only the appearance cookie. A guard-return at the top of each
/// project handler, before any rendering.
fn override_redirect(uri: &Uri, appearance: &RequestedAppearance, base: &Base, secure: bool) -> Option<Response> {
    redirect_without_keys(uri, STRIPPED_QUERY_KEYS, appearance, base, secure)
}

/// Create a handler closure for a specific project page.
///
/// Captures `project` and `page_idx` by value. The handler:
/// 1. Reads `RequestedLang` from request extensions (default: empty prefs, for router-only tests
///    that do not layer the middleware).
/// 2. Resolves the language against the project's declared languages.
/// 3. Builds the page's data with one `Project::page_data` call (`PageScope::Page`); route params
///    are empty for static pages — validation (`UndeclaredRouteParam`) forbids `$param` ids on
///    static routes, so this is a safe invariant.
/// 4. Calls `render_page` to produce the full HTML document.
/// 5. If `from_query` is set, attaches a `Set-Cookie` response header using the resolved language
///    code (never the raw `?lang=` value).
fn make_handler(
    project: Arc<cpe_web::project::Project>,
    page_idx: usize,
    origin_cfg: crate::request::OriginConfig,
    base: Base,
    indexing: Indexing,
) -> impl Fn(Request) -> std::future::Ready<Response> + Clone + Send + 'static {
    move |req: Request| {
        let public_origin = origin_cfg.resolve(req.headers());
        let path = base.request_path(req.uri().path());
        let requested = req
            .extensions()
            .get::<RequestedLang>()
            .cloned()
            .unwrap_or(RequestedLang { prefs: Vec::new(), from_query: false });
        let requested_appearance = req
            .extensions()
            .get::<RequestedAppearance>()
            .cloned()
            .unwrap_or(RequestedAppearance { value: None, from_query: false });

        let page = project
            .config()
            .pages
            .get(page_idx)
            .expect("page index from boot-built router is valid; pages Vec is immutable after boot");

        let lang = cpe_core::lang::resolve(&requested.prefs, &project.config().site);
        let cookie_value = lang.as_str().to_owned();

        // `?appearance=` or a retired knob key: 303 to the clean URL (setting
        // only the appearance cookie). Guard-return before rendering, so the
        // page re-renders from the cookie on the redirected request.
        if let Some(redirect) =
            override_redirect(req.uri(), &requested_appearance, &base, is_secure_origin(&public_origin))
        {
            return std::future::ready(redirect);
        }

        let query_str = page_query(page, req.uri().query());
        let selected_image = crate::request::query_img(req.uri().query());
        let strip_open = crate::request::query_strip(req.uri().query());

        // Static pages have no path params; $param ids on static routes are
        // forbidden by validation (`UndeclaredRouteParam`), so an empty map is
        // always correct.
        let route_params = HashMap::new();
        let params = RequestParams(query_str.as_deref());
        let request = cpe_core::view_data::PageRequest {
            route_params: &route_params,
            params: &params,
            scope: cpe_core::view_data::PageScope::Page,
        };
        let cpe_core::view_data::PageData {
            components,
            status,
            media_items,
            linked_document,
            media_thumbs,
            compound_members,
            compound_parents,
            incoming_links,
            resource_links,
        } = project.page_data(page, &request, &lang);
        let http_status = status_code(status);
        // Canonical page 303 — guard-return, HTML page handler only.
        if let Some(redirect) = canonical_page_redirect(&path, req.uri().query(), http_status, &components) {
            return std::future::ready(redirect);
        }
        let ctx = cpe_components::component::context::RenderContext {
            base: &base,
            lang,
            project_id: project.id(),
            current_path: &path,
            current_query: query_str.as_deref(),
            route_params: &[],
            appearance: requested_appearance.value.unwrap_or_default(),
            selected_image,
            strip_open,
            link_routes: project.class_routes(),
            media_properties: project.media_properties(),
            media_items: &media_items,
            linked_document: linked_document.as_ref(),
            media_thumbs: &media_thumbs,
            compound_members: &compound_members,
            compound_parents: &compound_parents,
            class_list_routes: project.class_list_routes(),
            public_origin: &public_origin,
            incoming_links: incoming_links.as_ref(),
            resource_links: &resource_links,
        };
        let markup = cpe_web::page::render_page(
            &project.config().site,
            page,
            project.narrative(),
            &ctx,
            &components,
            project.data_arks(),
            indexing,
        );

        // Overrides are never `from_query` here (that path 303-redirects above),
        // so only the lang cookie is set on a rendered response.
        let mut resp = (http_status, markup).into_response();
        attach_lang_cookie(&mut resp, &requested, &cookie_value, &base, is_secure_origin(&public_origin));

        std::future::ready(resp)
    }
}

/// Create a handler closure for a page that has path parameters (e.g. `/characters/:id`).
///
/// Extends `make_handler`'s logic with:
/// 1. Axum `Path<HashMap<String,String>>` extraction for the captured params.
/// 2. `route_params` populated in `RenderContext` from the extracted map.
/// 3. One `Project::page_data` call (`PageScope::Page`), which resolves both literal ids and
///    `$param` references.
/// 4. HTTP status mapping: `Ok(Some)` → 200; `Ok(None)` → 404 (page still rendered with the
///    not-found body inside chrome); `Err(QueryError)` → 500 (logged).
fn make_parameterized_handler(
    project: Arc<cpe_web::project::Project>,
    page_idx: usize,
    origin_cfg: crate::request::OriginConfig,
    base: Base,
    indexing: Indexing,
) -> impl Fn(Path<HashMap<String, String>>, Request) -> std::future::Ready<Response> + Clone + Send + 'static {
    move |Path(path_params): Path<HashMap<String, String>>, req: Request| {
        let public_origin = origin_cfg.resolve(req.headers());
        let path = base.request_path(req.uri().path());
        let requested = req
            .extensions()
            .get::<RequestedLang>()
            .cloned()
            .unwrap_or(RequestedLang { prefs: Vec::new(), from_query: false });
        let requested_appearance = req
            .extensions()
            .get::<RequestedAppearance>()
            .cloned()
            .unwrap_or(RequestedAppearance { value: None, from_query: false });

        let page = project
            .config()
            .pages
            .get(page_idx)
            .expect("page index from boot-built router is valid; pages Vec is immutable after boot");

        let lang = cpe_core::lang::resolve(&requested.prefs, &project.config().site);
        let cookie_value = lang.as_str().to_owned();

        // Build route_params from the extracted Path map, preserving the page's
        // declared param order for deterministic downstream use.
        let route_params: Vec<(String, String)> = path_params.iter().map(|(k, v)| (k.clone(), v.clone())).collect();

        // Any stripped key → 303 to the clean URL (guard-return).
        if let Some(redirect) =
            override_redirect(req.uri(), &requested_appearance, &base, is_secure_origin(&public_origin))
        {
            return std::future::ready(redirect);
        }

        let query_str = page_query(page, req.uri().query());
        let selected_image = crate::request::query_img(req.uri().query());
        let strip_open = crate::request::query_strip(req.uri().query());

        let params = RequestParams(query_str.as_deref());
        let request = cpe_core::view_data::PageRequest {
            route_params: &path_params,
            params: &params,
            scope: cpe_core::view_data::PageScope::Page,
        };
        let cpe_core::view_data::PageData {
            components,
            status,
            media_items,
            linked_document,
            media_thumbs,
            compound_members,
            compound_parents,
            incoming_links,
            resource_links,
        } = project.page_data(page, &request, &lang);
        let http_status = status_code(status);
        // Canonical page 303 — guard-return, HTML page handler only.
        if let Some(redirect) = canonical_page_redirect(&path, req.uri().query(), http_status, &components) {
            return std::future::ready(redirect);
        }
        let ctx = cpe_components::component::context::RenderContext {
            base: &base,
            lang,
            project_id: project.id(),
            current_path: &path,
            current_query: query_str.as_deref(),
            route_params: &route_params,
            appearance: requested_appearance.value.unwrap_or_default(),
            selected_image,
            strip_open,
            link_routes: project.class_routes(),
            media_properties: project.media_properties(),
            media_items: &media_items,
            linked_document: linked_document.as_ref(),
            media_thumbs: &media_thumbs,
            compound_members: &compound_members,
            compound_parents: &compound_parents,
            class_list_routes: project.class_list_routes(),
            public_origin: &public_origin,
            incoming_links: incoming_links.as_ref(),
            resource_links: &resource_links,
        };
        let markup = cpe_web::page::render_page(
            &project.config().site,
            page,
            project.narrative(),
            &ctx,
            &components,
            project.data_arks(),
            indexing,
        );

        // Overrides are never `from_query` here (that path 303-redirects above).
        let mut resp = (http_status, markup).into_response();
        attach_lang_cookie(&mut resp, &requested, &cookie_value, &base, is_secure_origin(&public_origin));

        std::future::ready(resp)
    }
}

/// Strip the DataStar `datastar=<json>` marker from a raw request query string.
///
/// Splits on `&`, drops empty pairs and the pair whose key (the part before the first `=`,
/// or the whole pair if there is no `=`) is exactly `"datastar"`, then rejoins the remaining
/// pairs with `&` — same separator, same order. Returns `None` iff `raw_query` is `None`;
/// returns `Some("")` if nothing is left after filtering (callers that want `Option<&str>`
/// with empty-string collapsed to `None` do that themselves, e.g. via
/// `.as_deref().filter(|s| !s.is_empty())`, matching every call site).
fn strip_datastar_marker(raw_query: Option<&str>) -> Option<String> {
    raw_query.map(|q| {
        let kept: Vec<&str> = q
            .split('&')
            .filter(|kv| !kv.is_empty())
            .filter(|kv| {
                let key = kv.split('=').next().unwrap_or(kv);
                key != "datastar"
            })
            .collect();
        kept.join("&")
    })
}

fn strip_fragment_suffix<'a>(full_path: &'a str, segment: &str) -> &'a str {
    let page = full_path.strip_suffix(segment).and_then(|page| page.strip_suffix('/'));
    debug_assert!(
        page.is_some(),
        "{full_path:?} does not end with the fragment segment /{segment}"
    );
    page.unwrap_or(full_path)
}

fn copied_signal_reset_event() -> Event {
    PatchSignals::new("{copied: false, _dataCopied: ''}").into()
}

/// Create a handler closure for a DataStar SSE fragment for the
/// compound-viewer member pager, for a STATIC page (no path params): a
/// URL-writing `pushState` swap for FORWARD clicks only (Back/Forward is a
/// real page load and never reaches this handler).
///
/// This handler is registered at
/// `/{project}/{page}/{COMPOUND_FRAGMENT_SEGMENT}` for every STATIC page
/// whose body contains a `CompoundViewer` component. It renders the viewer +
/// crumb + header controls (and, on an annotated reader, the
/// `#cv-annotations` register) via
/// `cpe_web::page::render_compound_fragment`, resets the annotation signals
/// (annotated readers only), `$copied` and (on a `layout="pages"` swap) the
/// viewer's page-global signals, and pushes the `pushState` +
/// `window.__cpeReaderUrl` update + title/focus `ExecuteScript` — see
/// [`compound_fragment_response`]'s own doc comment for the full event shape
/// and ordering.
fn make_compound_fragment_handler(
    project: Arc<cpe_web::project::Project>,
    page_idx: usize,
    origin_cfg: crate::request::OriginConfig,
    base: Base,
) -> impl Fn(Request) -> std::future::Ready<Response> + Clone + Send + 'static {
    move |req: Request| {
        std::future::ready(compound_fragment_response(
            &project,
            page_idx,
            &origin_cfg,
            &base,
            &req,
            &HashMap::new(),
        ))
    }
}

/// The route-param sibling of [`make_compound_fragment_handler`] — extracts a
/// real `Path<HashMap<String, String>>` (`make_parameterized_handler`'s
/// pattern), because a route-param compound page's `compound-viewer
/// source="$id"` needs the real `:id` value to resolve at all (Incunabula's
/// book reader, `/incunabula/books/:id`).
fn make_compound_fragment_handler_param(
    project: Arc<cpe_web::project::Project>,
    page_idx: usize,
    origin_cfg: crate::request::OriginConfig,
    base: Base,
) -> impl Fn(Path<HashMap<String, String>>, Request) -> std::future::Ready<Response> + Clone + Send + 'static {
    move |Path(path_params): Path<HashMap<String, String>>, req: Request| {
        std::future::ready(compound_fragment_response(
            &project,
            page_idx,
            &origin_cfg,
            &base,
            &req,
            &path_params,
        ))
    }
}

/// Shared body for both compound-fragment handlers above — the only
/// difference between a static and a route-param compound page is whether
/// `route_params` is empty or populated from a real `Path` extraction.
///
/// SSE must NOT 303: `override_redirect` never runs here (only `datastar` is stripped from
/// `current_query`), and a redirect would break the SSE response;
/// `canonical_page_redirect` is never called from any fragment
/// handler, this one included.
///
/// This handler is reached ONLY by a JS-enhanced FORWARD click (a pager
/// step, a rail link, or a page-picker entry). Back/Forward is a real page
/// load: it never calls `@get` and never reaches this handler; see
/// `cpe-components`' `data-on:popstate__window` doc comment
/// (`component::compound_viewer`) for the `location.reload()` mechanism.
/// There is therefore no `pushState`-vs-`replaceState` discrimination to
/// make here — every response always `pushState`s.
///
/// Event order: `PatchElements` for
/// `#compound-viewer`, then an optional `PatchElements` for `#crumb-<id>`,
/// then a `PatchElements` for `#header-controls` (every swap, so the
/// language and appearance hrefs follow the new `?page=`; the appearance is
/// the request's `RequestedAppearance`, as on a full load),
/// then, on an `annotations=#true` reader only, a `PatchElements` for
/// `#cv-annotations` followed by a `PatchSignals` resetting the annotation
/// signals (`cpe_components::component::annotation::annotation_reset_signals_json`), then an
/// optional `PatchSignals` resetting the `<image-viewer>` unit's
/// page-global signals (`layout="pages"` swaps only), then
/// `copied_signal_reset_event()` (every swap), then one `ExecuteScript`
/// combining `pushState` + the `window.__cpeReaderUrl` update + title +
/// focus-restore.
fn compound_fragment_response(
    project: &Arc<cpe_web::project::Project>,
    page_idx: usize,
    origin_cfg: &crate::request::OriginConfig,
    base: &Base,
    req: &Request,
    route_params: &HashMap<String, String>,
) -> Response {
    let public_origin = origin_cfg.resolve(req.headers());
    let requested = req
        .extensions()
        .get::<RequestedLang>()
        .cloned()
        .unwrap_or(RequestedLang { prefs: Vec::new(), from_query: false });
    // The re-sent header toggle reads the appearance, so it must be the
    // request's own (query, else cookie), exactly as a full load resolves it.
    let appearance = req
        .extensions()
        .get::<RequestedAppearance>()
        .and_then(|a| a.value)
        .unwrap_or_default();

    let page = project
        .config()
        .pages
        .get(page_idx)
        .expect("page index from boot-built router is valid; pages Vec is immutable after boot");

    let lang = cpe_core::lang::resolve(&requested.prefs, &project.config().site);

    let raw_query = req.uri().query();
    let filtered_query: Option<String> = strip_datastar_marker(raw_query);
    let current_query: Option<&str> = filtered_query.as_deref().filter(|s| !s.is_empty());

    // Compute current_path: strip the trailing `/_compound` suffix so
    // emitted hrefs remain page-relative (avoid `…/_compound/_compound`).
    let full_path = base.request_path(req.uri().path());
    let current_path = strip_fragment_suffix(
        &full_path,
        cpe_components::component::compound_viewer::COMPOUND_FRAGMENT_SEGMENT,
    );

    // An erroring fragment answers a bare 500; the store then runs no side
    // lookup. The fragment never renders the Apparat's resource links.
    let params = RequestParams(current_query);
    let request = cpe_core::view_data::PageRequest {
        route_params,
        params: &params,
        scope: cpe_core::view_data::PageScope::CompoundFragment,
    };
    let cpe_core::view_data::PageData {
        components: comp_data,
        status,
        media_items,
        linked_document,
        media_thumbs,
        compound_members,
        compound_parents,
        incoming_links,
        ..
    } = project.page_data(page, &request, &lang);
    if status == cpe_core::view_data::PageStatus::Error {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }

    let route_params_vec: Vec<(String, String)> = route_params.iter().map(|(k, v)| (k.clone(), v.clone())).collect();

    let ctx = cpe_components::component::context::RenderContext {
        base,
        lang: lang.clone(),
        project_id: project.id(),
        current_path,
        current_query,
        route_params: &route_params_vec,
        appearance,
        selected_image: 0,
        strip_open: true,
        link_routes: project.class_routes(),
        media_properties: project.media_properties(),
        media_items: &media_items,
        linked_document: linked_document.as_ref(),
        media_thumbs: &media_thumbs,
        compound_members: &compound_members,
        compound_parents: &compound_parents,
        class_list_routes: project.class_list_routes(),
        public_origin: &public_origin,
        incoming_links: incoming_links.as_ref(),
        resource_links: &[],
    };

    // `render_compound_fragment` internally re-derives the viewer
    // markup, crumb line, title, and canonical URL via the SAME calls
    // `render_page` makes for this page — so this handler cannot drift from
    // the full-page render on any of the four.
    let Some(output) = cpe_web::page::render_compound_fragment(
        &project.config().site,
        page,
        project.narrative(),
        &ctx,
        &comp_data,
        project.data_arks(),
    ) else {
        tracing::error!(
            page = page.route.as_str(),
            "_compound fragment handler reached for a page with no resolved \
             CompoundViewer data — registration guard drift"
        );
        return StatusCode::NOT_FOUND.into_response();
    };

    let viewer_event: Event = PatchElements::new(output.viewer.into_string())
        .selector("#compound-viewer")
        .into();

    let mut events = vec![Ok::<Event, Infallible>(viewer_event)];

    if let (Some(crumb), Some(crumb_id)) = (output.crumb, output.crumb_id) {
        let crumb_selector = format!("#{crumb_id}");
        let crumb_event: Event = PatchElements::new(crumb.into_string()).selector(&crumb_selector).into();
        events.push(Ok::<Event, Infallible>(crumb_event));
    }

    // The header controls, on every swap: their language and appearance hrefs
    // must link to the page the address bar is about to show.
    let header_selector = format!("#{}", cpe_core::markup_contract::HEADER_CONTROLS_ID);
    let header_event: Event = PatchElements::new(output.header_controls.into_string())
        .selector(&header_selector)
        .into();
    events.push(Ok::<Event, Infallible>(header_event));

    // The annotation register's target, a second reader patch target outside
    // `#compound-viewer` (`annotations=#true` only; the empty target on a page
    // without a register). Before the signal resets, so a reset of the
    // register's own signals lands on its final DOM.
    if let Some(annotations) = output.annotations {
        let selector = format!("#{}", cpe_components::component::annotation::ANNOTATIONS_TARGET_ID);
        let annotations_event: Event = PatchElements::new(annotations.into_string()).selector(&selector).into();
        events.push(Ok::<Event, Infallible>(annotations_event));
        // Hover, pin and arrival belong to the page just replaced; the
        // toggle (`_annoShow`) is never reset, so it survives the turn. After
        // the viewer patch, so the swapped-in stage's effect re-runs with it.
        let reset = PatchSignals::new(cpe_components::component::annotation::annotation_reset_signals_json());
        events.push(Ok::<Event, Infallible>(reset.into()));
    }

    // Reset the `<image-viewer>` unit's TWO page-global signal
    // groups (`.rv` and the separate `.rv__canvas` zoom-state group — see
    // `component::media::render_viewer_unit`/`render_viewer_canvas` for the
    // exact declared initial values this mirrors) on a `layout="pages"`
    // swap only. Re-declaring `data-signals` on the freshly patched markup
    // does NOT reset an already-changed signal client-side — without this event a
    // visitor who opened Adjust/Details or zoomed in before paging keeps
    // stale drawer/zoom/scale state after the swap. `layout="contents"` has
    // no viewer unit and skips this event entirely. Both signal groups have
    // disjoint top-level keys, so one `PatchSignals` event covers both.
    let is_pages_layout = page.body.iter().any(|c| {
        matches!(
            c,
            cpe_core::ir::Component::CompoundViewer { layout: cpe_core::ir::CompoundLayout::Pages, .. }
        )
    });
    if is_pages_layout {
        // The reset literal is composed by
        // `cpe_components::component::media::viewer_reset_signals_json` (mirrors
        // `component::media`'s own `.rv`/`.rv__canvas` `data-signals`
        // declarations), not hand-written here, so the two can never drift
        // on key set.
        let reset = PatchSignals::new(cpe_components::component::media::viewer_reset_signals_json());
        events.push(Ok::<Event, Infallible>(reset.into()));
    }

    events.push(Ok::<Event, Infallible>(copied_signal_reset_event()));

    // pushState + the window.__cpeReaderUrl update + title + focus script.
    // This handler is reached ONLY by a forward click (see the fn doc comment
    // above), so there is no popstate-vs-forward-click discrimination to make:
    // every response always pushes state, unconditionally.
    //
    // The canonical URL is anchor-free at the source (`share_href_for_reader`
    // and every other reader href/action builder): no call-site stripping is
    // needed.
    let canonical_url = output.canonical_url.as_str();
    // `pushState` must receive a RELATIVE (origin-free) URL, never the
    // absolute `canonical_url`: per the WHATWG spec it throws
    // `SecurityError` if the given URL's origin differs from the document's
    // real origin, a plausible failure mode given `public_origin` is itself
    // derived per-request from headers. A relative URL is
    // always same-origin by construction. `canonical_url` was built from
    // this SAME `public_origin` (via `ctx.public_origin`), so stripping it
    // back off is a guaranteed-matching prefix strip, not a best-effort one.
    let relative_url = canonical_url
        .strip_prefix(public_origin.trim_end_matches('/'))
        .unwrap_or(canonical_url);
    let escaped_relative = cpe_core::util::js_string_escape(relative_url);
    // Both the URL and the title are escaped via `js_string_escape` —
    // titles are free-form prose (an apostrophe, in principle a
    // `</script>` substring, or a line-terminator character would each
    // break the single-quoted JS literal / the surrounding `<script>` tag
    // otherwise).
    let escaped_title = cpe_core::util::js_string_escape(&output.title);

    // `window.__cpeReaderUrl` is the plain, one-way "URL the reader
    // currently shows" value the popstate listener compares against
    // (`cpe_components::component::compound_viewer`'s `READER_URL_SEED_EXPR`/
    // `POPSTATE_RELOAD_EXPR`, NOT a DataStar signal — a swap whose root
    // attribute is unchanged never re-runs the `data-init` that seeds it on a
    // normal page load, so this write, right alongside `pushState`, is what
    // keeps it in sync with the address bar after a JS-enhanced click).
    let script = format!(
        "history.pushState(null, '', '{escaped_relative}'); \
         window.__cpeReaderUrl = '{escaped_relative}'; \
         document.title = '{escaped_title}'; \
         document.getElementById('compound-viewer')?.focus({{ preventScroll: true }});"
    );
    let script_event: Event = ExecuteScript::new(script).into();
    events.push(Ok::<Event, Infallible>(script_event));

    let sse_stream = stream::iter(events);
    Sse::new(sse_stream).into_response()
}

fn make_browse_fragment_handler(
    project: Arc<cpe_web::project::Project>,
    page_idx: usize,
    origin_cfg: crate::request::OriginConfig,
    base: Base,
) -> impl Fn(Request) -> std::future::Ready<Response> + Clone + Send + 'static {
    move |req: Request| {
        std::future::ready(browse_fragment_response(
            &project,
            page_idx,
            &origin_cfg,
            &base,
            &req,
            &HashMap::new(),
        ))
    }
}

fn make_browse_fragment_handler_param(
    project: Arc<cpe_web::project::Project>,
    page_idx: usize,
    origin_cfg: crate::request::OriginConfig,
    base: Base,
) -> impl Fn(Path<HashMap<String, String>>, Request) -> std::future::Ready<Response> + Clone + Send + 'static {
    move |Path(path_params): Path<HashMap<String, String>>, req: Request| {
        std::future::ready(browse_fragment_response(
            &project,
            page_idx,
            &origin_cfg,
            &base,
            &req,
            &path_params,
        ))
    }
}

fn browse_fragment_response(
    project: &Arc<cpe_web::project::Project>,
    page_idx: usize,
    origin_cfg: &crate::request::OriginConfig,
    base: &Base,
    req: &Request,
    path_params: &HashMap<String, String>,
) -> Response {
    let public_origin = origin_cfg.resolve(req.headers());
    let extensions = req.extensions();
    let prefs = extensions
        .get::<RequestedLang>()
        .map(|requested| requested.prefs.clone())
        .unwrap_or_default();
    let appearance = extensions
        .get::<RequestedAppearance>()
        .and_then(|requested| requested.value)
        .unwrap_or_default();
    let site = &project.config().site;
    let lang = cpe_core::lang::resolve(&prefs, site);
    let page = project
        .config()
        .pages
        .get(page_idx)
        .expect("page index from boot-built router is valid; pages Vec is immutable after boot");

    let query = normalize_query(req.uri().query(), &["datastar", "page"]);
    let full_path = base.request_path(req.uri().path());
    let home = base.project(project.id()).home();
    let path = if page.route == "/" {
        home.as_str()
    } else {
        strip_fragment_suffix(&full_path, BROWSE_FRAGMENT_SEGMENT)
    };
    let route_params: Vec<(String, String)> = path_params.iter().map(|(k, v)| (k.clone(), v.clone())).collect();

    let params = RequestParams(query.as_deref());
    let request = cpe_core::view_data::PageRequest {
        route_params: path_params,
        params: &params,
        scope: cpe_core::view_data::PageScope::Page,
    };
    let data = project.page_data(page, &request, &lang);
    let ctx = cpe_components::component::context::RenderContext {
        base,
        lang,
        project_id: project.id(),
        current_path: path,
        current_query: query.as_deref(),
        route_params: &route_params,
        appearance,
        selected_image: crate::request::query_img(query.as_deref()),
        strip_open: crate::request::query_strip(query.as_deref()),
        link_routes: project.class_routes(),
        media_properties: project.media_properties(),
        media_items: &data.media_items,
        linked_document: data.linked_document.as_ref(),
        media_thumbs: &data.media_thumbs,
        compound_members: &data.compound_members,
        compound_parents: &data.compound_parents,
        class_list_routes: project.class_list_routes(),
        public_origin: &public_origin,
        incoming_links: data.incoming_links.as_ref(),
        resource_links: &data.resource_links,
    };
    let output = cpe_web::page::render_browse_fragment(
        site,
        page,
        project.narrative(),
        &ctx,
        &data.components,
        project.data_arks(),
    );

    let header_selector = format!("#{}", cpe_core::markup_contract::HEADER_CONTROLS_ID);
    let events: [Event; 3] = [
        PatchElements::new(output.main.into_string())
            .selector("#main")
            .mode(ElementPatchMode::Inner)
            .into(),
        PatchElements::new(output.header_controls.into_string())
            .selector(&header_selector)
            .into(),
        copied_signal_reset_event(),
    ];
    Sse::new(stream::iter(events.map(Ok::<Event, Infallible>))).into_response()
}

/// Serve an embedded `shared-image-viewer` asset (the module, vendored
/// OpenSeadragon, control sprites). `path` is the wildcard-captured suffix
/// from `static_routes`' `image-viewer/*path`; `shared_image_viewer::asset` is traversal-proof
/// (rejects empty/dot/`..` segments), so the untrusted request tail can be
/// forwarded straight in without a separate check.
async fn serve_viewer_asset(Path(path): Path<String>, headers: HeaderMap) -> Response {
    match shared_image_viewer::asset(&path) {
        Some(a) => crate::static_files::revalidated(&format!("image-viewer/{path}"), a.bytes, a.content_type, &headers),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

pub(crate) fn content_type(path: &str) -> &'static str {
    match path.rsplit_once('.').map(|(_, ext)| ext) {
        Some("js") => "text/javascript",
        Some("css") => "text/css; charset=utf-8",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("svg") => "image/svg+xml",
        Some("webp") => "image/webp",
        Some("woff2") => "font/woff2",
        Some("txt") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

// ── Test-facing names ─────────────────────────────────────────────────────────
//
// The router's tests call these names. Production code reads `PageData`
// through `Project::page_data`, so each one only delegates to that path.

#[cfg(test)]
use cpe_core::view_data::FetchOutcome;

#[cfg(test)]
fn status_for_outcomes(outcomes: &[FetchOutcome]) -> StatusCode {
    status_code(cpe_core::view_data::PageStatus::from_outcomes(outcomes))
}

#[cfg(test)]
fn build_component_data(
    project: &cpe_web::project::Project,
    page: &cpe_core::ir::Page,
    route_params: &HashMap<String, String>,
    current_query: Option<&str>,
    lang: &cpe_core::lang::Lang,
) -> (Vec<cpe_core::view_data::ComponentData>, StatusCode) {
    let params = RequestParams(current_query);
    let request = cpe_core::view_data::PageRequest {
        route_params,
        params: &params,
        scope: cpe_core::view_data::PageScope::Page,
    };
    let data = project.page_data(page, &request, lang);
    (data.components, status_code(data.status))
}

#[cfg(test)]
fn resolve_incoming_links(
    project: &cpe_web::project::Project,
    page: &cpe_core::ir::Page,
    components: &[cpe_core::view_data::ComponentData],
    lang: &cpe_core::lang::Lang,
) -> Option<cpe_core::ir::IncomingLinks> {
    project.page_incoming_links(page, components, lang)
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::Request;
    use axum::middleware::from_fn;
    use tower::ServiceExt;

    use super::*;
    use crate::discovery::discover_sql_folders;
    use crate::request::resolve_request_prefs;

    /// The folder of fixture projects (`alpha`, `gamma`, `delta` to `theta`).
    fn discovery_fixture() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/discovery")
    }

    // --- Unit tests for status_for_outcomes ---

    #[test]
    fn status_for_outcomes_empty_slice_is_200() {
        assert_eq!(status_for_outcomes(&[]), StatusCode::OK);
    }

    #[test]
    fn status_for_outcomes_all_found_is_200() {
        let outcomes = [FetchOutcome::Found, FetchOutcome::Found];
        assert_eq!(status_for_outcomes(&outcomes), StatusCode::OK);
    }

    #[test]
    fn status_for_outcomes_any_not_found_is_404() {
        let outcomes = [FetchOutcome::Found, FetchOutcome::NotFound];
        assert_eq!(status_for_outcomes(&outcomes), StatusCode::NOT_FOUND);
    }

    #[test]
    fn status_for_outcomes_single_not_found_is_404() {
        assert_eq!(status_for_outcomes(&[FetchOutcome::NotFound]), StatusCode::NOT_FOUND);
    }

    #[test]
    fn status_for_outcomes_any_error_is_500() {
        let outcomes = [FetchOutcome::Found, FetchOutcome::Error];
        assert_eq!(status_for_outcomes(&outcomes), StatusCode::INTERNAL_SERVER_ERROR);
    }

    #[test]
    fn status_for_outcomes_error_takes_precedence_over_not_found() {
        // Error (500) beats NotFound (404): the presence of a DB failure
        // dominates over a missing resource.
        let outcomes = [FetchOutcome::NotFound, FetchOutcome::Error];
        assert_eq!(
            status_for_outcomes(&outcomes),
            StatusCode::INTERNAL_SERVER_ERROR,
            "Error must take precedence over NotFound"
        );
    }

    #[test]
    fn status_for_outcomes_single_error_is_500() {
        assert_eq!(status_for_outcomes(&[FetchOutcome::Error]), StatusCode::INTERNAL_SERVER_ERROR);
    }

    fn load_fixture_projects() -> Vec<Arc<cpe_web::project::Project>> {
        discover_sql_folders(&discovery_fixture())
            .iter()
            .map(|d| {
                let (c, dt) = d.sources().expect("fixture sources are readable");
                let narrative_files = d.narrative_files();
                let asset_files = d.asset_files();
                // Discovery fixtures have no narrative/ dir, so narrative_contents
                // returns Ok([]) and we pass &[] to Project::load.
                let ctx = cpe_core::validate::context::ValidationContext {
                    project_id: &d.id,
                    reserved_ids: &["_static"],
                    narrative_files: &narrative_files,
                    narrative_files_complete: false,
                    asset_files: &asset_files,
                };
                Arc::new(cpe_web::project::Project::load(&ctx, &c, &dt, &[]).expect("fixture project loads"))
            })
            .collect()
    }

    #[test]
    fn content_type_known_and_unknown() {
        assert_eq!(content_type("foo.js"), "text/javascript");
        assert_eq!(content_type("foo.unknown"), "application/octet-stream");
    }

    #[test]
    fn content_type_webp() {
        assert_eq!(content_type("cover.webp"), "image/webp");
    }

    // --- The overview of the projects, at `/` ---

    /// The answer to `uri` with `headers`, from the router over `projects` at
    /// `base`, with the request preferences resolved as `activation` layers
    /// them.
    async fn site_index(
        projects: &[Arc<cpe_web::project::Project>],
        base: &Base,
        uri: &str,
        headers: &[(header::HeaderName, &str)],
    ) -> (StatusCode, axum::http::HeaderMap, String) {
        let router = build(
            projects,
            &[],
            &AssetInventory::default(),
            crate::request::OriginConfig::fixed("http://localhost:8080"),
            base,
            &Arc::default(),
        )
        .layer(from_fn(resolve_request_prefs));
        let mut request = Request::builder().uri(uri);
        for (name, value) in headers {
            request = request.header(name, *value);
        }
        let response = router
            .oneshot(request.body(Body::empty()).expect("hand-crafted test request is well-formed"))
            .await
            .expect("oneshot against an in-process router never fails");
        let (parts, body) = response.into_parts();
        let body = axum::body::to_bytes(body, usize::MAX)
            .await
            .expect("response body is small and finite in tests");
        (parts.status, parts.headers, String::from_utf8_lossy(&body).into_owned())
    }

    /// The overview's body at a root mount, in English.
    async fn site_index_body(projects: &[Arc<cpe_web::project::Project>]) -> String {
        let (status, _, body) = site_index(projects, &ROOT, "/", &[]).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body
    }

    fn cpe_base() -> Base {
        Base::parse("/cpe").expect("/cpe is a base")
    }

    #[tokio::test]
    async fn site_index_cookie_appearance_dark_emits_data_appearance() {
        let (status, _, body) = site_index(&[], &ROOT, "/", &[(header::COOKIE, "appearance=dark")]).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("data-appearance=\"dark\""), "{body}");
        assert!(body.contains("href=\"/?appearance=light\""), "the toggle offers light: {body}");
        assert!(!site_index_body(&[]).await.contains("data-appearance"), "light is the default");
    }

    #[tokio::test]
    async fn site_index_emits_theme_and_direction_attrs() {
        let body = site_index_body(&[]).await;
        for attr in [
            "data-accent=\"ochre\"",
            "data-bg=\"tint\"",
            "data-pick=\"newsreader\"",
            "data-direction=\"edition\"",
        ] {
            assert!(body.contains(attr), "{attr}: {body}");
        }
    }

    /// The brand mark is a wordmark and no heading, so the page's one `<h1>`
    /// is the hidden one.
    #[tokio::test]
    async fn site_index_has_exactly_one_visually_hidden_h1() {
        let body = site_index_body(&load_fixture_projects()).await;
        assert_eq!(body.matches("<h1").count(), 1, "{body}");
        assert!(body.contains(r#"<h1 class="visually-hidden">"#), "{body}");
    }

    #[tokio::test]
    async fn site_index_switches_language_and_translates_its_footer() {
        let (status, _, body) = site_index(&[], &cpe_base(), "/?lang=de", &[]).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(body.contains(r#"<html lang="de""#), "{body}");
        for code in ["en", "de", "fr", "it"] {
            assert!(
                body.contains(&format!(r#"hreflang="{code}" href="/cpe/?lang={code}""#)),
                "{code}: {body}"
            );
        }
        assert!(body.contains("Schweizerisches Daten- und Dienstleistungszentrum"), "{body}");
        assert!(!body.contains("Swiss National Data"), "{body}");
        assert!(!body.contains("PoC"), "{body}");
    }

    #[tokio::test]
    async fn site_index_has_skip_link_targeting_main() {
        let body = site_index_body(&[]).await;
        let after_body = body.split_once("<body>").expect("body present").1;
        assert!(
            after_body.starts_with(r##"<a class="skip-link" href="#main">"##),
            "the skip link is the first child of <body>: {body}"
        );
        assert!(body.contains(r#"<main class="shell__main" id="main" tabindex="-1">"#), "{body}");
    }

    /// The toggle's click: the cookie carries the choice, and the redirect
    /// leaves no `?appearance=` in the address.
    #[tokio::test]
    async fn site_index_query_appearance_dark_redirects_clean_and_sets_cookie() {
        for (base, location, cookie) in [
            (ROOT.clone(), "/", "appearance=dark; Path=/; Max-Age=31536000; SameSite=Lax"),
            (
                cpe_base(),
                "/cpe/",
                "appearance=dark; Path=/cpe; Max-Age=31536000; SameSite=Lax",
            ),
        ] {
            let (status, headers, _) = site_index(&[], &base, "/?appearance=dark", &[]).await;
            assert_eq!(status, StatusCode::SEE_OTHER);
            assert_eq!(headers[header::LOCATION], location);
            assert_eq!(headers[header::SET_COOKIE], cookie);
        }
    }

    /// Light is the default, so choosing it clears the cookie.
    #[tokio::test]
    async fn site_index_query_appearance_light_redirects_clean_and_clears_cookie() {
        let (status, headers, _) = site_index(&[], &cpe_base(), "/?appearance=light", &[]).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(headers[header::LOCATION], "/cpe/");
        assert_eq!(headers[header::SET_COOKIE], "appearance=; Path=/cpe; Max-Age=0; SameSite=Lax");
    }

    /// Only `appearance` is removed: any other key is kept by the redirect
    /// and ignored by the page.
    #[tokio::test]
    async fn site_index_keeps_every_other_query_key() {
        let (status, headers, _) = site_index(&[], &cpe_base(), "/?lang=de&appearance=dark&accent=red", &[]).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(headers[header::LOCATION], "/cpe/?lang=de&accent=red");

        let (status, headers, body) = site_index(&[], &cpe_base(), "/?page=2&accent=red", &[]).await;
        assert_eq!(status, StatusCode::OK);
        assert!(!headers.contains_key(header::LOCATION) && !headers.contains_key(header::SET_COOKIE));
        assert!(!body.contains("page=2") && !body.contains("accent=red"), "{body}");
    }

    #[tokio::test]
    async fn site_index_renders_empty_state() {
        let body = site_index_body(&[]).await;
        assert!(body.contains("No projects are being presented yet."), "{body}");
        assert!(
            body.contains("resource-list__empty"),
            "the message has the empty row's treatment: {body}"
        );
        // The heading and the count stand above an empty list too.
        assert!(body.contains("index-list-head") && body.contains("0 projects"), "{body}");
        assert!(body.contains("class=\"shell\""), "{body}");
        assert!(!body.contains("project-list") && !body.contains("class=\"teaser\""), "{body}");
    }

    /// The degenerate crumb line: `CPE`, current and unlinked, with the share
    /// control, whose link is the origin and the base.
    #[tokio::test]
    async fn site_index_has_degenerate_breadcrumb_with_share_control() {
        let body = site_index_body(&[]).await;
        assert!(body.contains("class=\"breadcrumb\""), "{body}");
        assert_eq!(body.matches("breadcrumb__item").count(), 1, "{body}");
        assert!(body.contains("crumb-share"), "{body}");
        assert!(body.contains("href=\"http://localhost:8080/\""), "{body}");

        let (_, _, under_base) = site_index(&[], &cpe_base(), "/", &[]).await;
        assert!(under_base.contains("href=\"http://localhost:8080/cpe/\""), "{under_base}");
    }

    #[tokio::test]
    async fn site_index_lists_known_projects() {
        let projects = load_fixture_projects();
        let body = site_index_body(&projects).await;
        for (id, title) in [("alpha", "Alpha Fixture"), ("gamma", "Gamma Fixture")] {
            assert!(body.contains(&format!("href=\"/{id}/\"")), "{id}: {body}");
            assert!(body.contains(title), "{title}: {body}");
        }
        assert_eq!(body.matches("class=\"teaser\"").count(), projects.len(), "{body}");
        assert!(body.contains(&format!("{} projects", projects.len())), "{body}");
        // In the order the projects were given in, which is by id.
        let at = |id: &str| body.find(&format!("href=\"/{id}/\"")).unwrap_or(usize::MAX);
        assert!(at("alpha") < at("delta") && at("delta") < at("gamma"), "{body}");
        assert!(body.contains("tokens.css") && body.contains("shell.css"), "{body}");
    }

    /// Every URL the page writes has the base in front, once.
    #[tokio::test]
    async fn site_index_writes_every_url_under_the_base() {
        let (status, _, body) = site_index(&load_fixture_projects(), &cpe_base(), "/", &[]).await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            body.contains(r#"<a class="teaser" data-accent="green" href="/cpe/alpha/">"#),
            "{body}"
        );
        assert!(body.contains(r#"<a class="brand" href="/cpe/""#), "{body}");
        assert!(body.contains(r#"href="/cpe/?appearance=dark""#), "{body}");
        assert!(body.contains(r#"href="/cpe/_static/cpe/tokens.css""#), "{body}");
        assert!(body.contains(r#"src="/cpe/_static/cpe/dasch-logo-colour.svg""#), "{body}");
        assert!(!body.replace("_static/cpe/cpe.js", "").contains("/cpe/cpe"), "{body}");
        for path in body.split('"').filter(|text| text.starts_with('/') && !text.starts_with("//")) {
            assert!(path.starts_with("/cpe/"), "{path} leaves the base");
        }
    }

    /// `alpha` declares `theme { accent "green" }`: its teaser carries the
    /// project's accent, and the page its own.
    #[tokio::test]
    async fn site_index_teaser_renders_project_accent_data_attr() {
        let body = site_index_body(&load_fixture_projects()).await;
        assert!(
            body.contains(r#"<a class="teaser" data-accent="green" href="/alpha/">"#),
            "{body}"
        );
        assert!(
            body.contains("<html lang=\"en\" data-direction=\"edition\" data-accent=\"ochre\""),
            "{body}"
        );
    }

    /// `alpha` declares `cover-image "assets/cover.webp"`, one of its own
    /// files.
    #[tokio::test]
    async fn site_index_teaser_with_cover_image_renders_img() {
        let body = site_index_body(&load_fixture_projects()).await;
        assert!(
            body.contains(r#"<img class="teaser__img" src="/alpha/_assets/assets/cover.webp" alt="">"#),
            "{body}"
        );
        assert!(body.contains("Alpha Credit"), "{body}");

        let (_, _, under_base) = site_index(&load_fixture_projects(), &cpe_base(), "/", &[]).await;
        assert!(
            under_base.contains(r#"src="/cpe/alpha/_assets/assets/cover.webp""#),
            "{under_base}"
        );
    }

    /// `gamma` declares no cover and no credit. The credit line is there all
    /// the same, empty, so that titles align across a row.
    #[tokio::test]
    async fn site_index_teaser_without_cover_image_renders_ghost() {
        let projects = load_fixture_projects();
        let gamma: Vec<_> = projects.into_iter().filter(|project| project.id() == "gamma").collect();
        let body = site_index_body(&gamma).await;
        assert!(
            body.contains(r#"<div class="teaser__ghost" aria-hidden="true"></div>"#),
            "{body}"
        );
        assert!(!body.contains("teaser__img"), "{body}");
        assert!(body.contains(r#"<p class="teaser__credit"></p>"#), "{body}");
    }

    #[tokio::test]
    async fn site_index_teaser_footer_shows_enter_cta_and_path() {
        let body = site_index_body(&load_fixture_projects()).await;
        let enter = cpe_components::chrome::ChromeMsg::SiteIndexEnterCta.text(&cpe_core::lang::resolve_builtin(&[]));
        assert!(
            body.contains(&format!(
                r#"<span class="teaser__enter">{enter} <span aria-hidden="true">→</span></span>"#
            )),
            "{body}"
        );
        assert!(body.contains(r#"<span class="teaser__path">/alpha/</span>"#), "{body}");

        let (_, _, under_base) = site_index(&load_fixture_projects(), &cpe_base(), "/", &[]).await;
        assert!(
            under_base.contains(r#"<span class="teaser__path">/cpe/alpha/</span>"#),
            "the path shown is the link's: {under_base}"
        );
    }

    /// `alpha` declares `eyebrow "Test Eyebrow"` and `gamma` none: its
    /// eyebrow line is there, empty.
    #[tokio::test]
    async fn site_index_teaser_eyebrow_renders_when_configured() {
        let projects = load_fixture_projects();
        let only = |id: &str| -> Vec<_> { projects.iter().filter(|project| project.id() == id).cloned().collect() };
        let alpha = site_index_body(&only("alpha")).await;
        assert!(
            alpha.contains(r#"<p class="eyebrow teaser__eyebrow">Test Eyebrow</p>"#),
            "{alpha}"
        );
        let gamma = site_index_body(&only("gamma")).await;
        assert!(gamma.contains(r#"<p class="eyebrow teaser__eyebrow"></p>"#), "{gamma}");
    }

    /// `delta` declares `image-credit "delta-credit"`, the id of a chrome
    /// string: the teaser shows its translation and never the id.
    #[tokio::test]
    async fn site_index_teaser_shows_localized_credit_via_chrome_id() {
        let projects = load_fixture_projects();
        let english = site_index_body(&projects).await;
        assert!(
            english.contains("Delta EN Credit") && !english.contains("delta-credit"),
            "{english}"
        );

        let (_, _, german) = site_index(&projects, &ROOT, "/?lang=de", &[]).await;
        assert!(
            german.contains("Delta DE Credit") && !german.contains("delta-credit"),
            "{german}"
        );
    }

    /// `delta` declares `en` and `de`, and its chrome strings have no other
    /// translation. French and Italian are built in: the page is in them and
    /// `delta`'s teaser in English.
    #[tokio::test]
    async fn site_index_teaser_never_leaks_chrome_id_for_undeclared_language() {
        let projects = load_fixture_projects();
        for lang in ["fr", "it"] {
            let (status, _, body) = site_index(&projects, &ROOT, &format!("/?lang={lang}"), &[]).await;
            assert_eq!(status, StatusCode::OK);
            assert!(body.contains(&format!("<html lang=\"{lang}\"")), "{lang}: {body}");
            assert!(!body.contains("delta-credit"), "{lang}: {body}");
            assert!(body.contains("Delta EN Credit"), "{lang}: {body}");
        }
    }

    #[tokio::test]
    async fn site_index_lang_query_de_localizes_and_sets_cookie() {
        let (status, headers, body) = site_index(&load_fixture_projects(), &cpe_base(), "/?lang=de", &[]).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            headers[header::SET_COOKIE],
            "lang=de; Path=/cpe; Max-Age=31536000; SameSite=Lax"
        );
        assert!(body.contains("<html lang=\"de\""), "{body}");
        for german in ["Zum Inhalt springen", "<h2>Projekte</h2>", "Öffnen "] {
            assert!(body.contains(german), "{german}: {body}");
        }
    }

    #[tokio::test]
    async fn site_index_lang_query_fr_localizes_empty_state() {
        let (status, _, body) = site_index(&[], &ROOT, "/?lang=fr", &[]).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("<html lang=\"fr\""), "{body}");
        assert!(body.contains("Aucun projet n'est encore présenté."), "{body}");
        assert!(body.contains("Aller au contenu"), "{body}");
    }

    /// The cookie holds the language the page is in, never the query's value.
    #[tokio::test]
    async fn site_index_lang_query_unknown_falls_back_to_en() {
        let (status, headers, body) = site_index(&[], &ROOT, "/?lang=zz", &[]).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("<html lang=\"en\""), "{body}");
        assert_eq!(headers[header::SET_COOKIE], "lang=en; Path=/; Max-Age=31536000; SameSite=Lax");
    }

    #[tokio::test]
    async fn site_index_accept_language_fr_localizes() {
        let (status, headers, body) = site_index(&[], &ROOT, "/", &[(header::ACCEPT_LANGUAGE, "fr")]).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("<html lang=\"fr\""), "{body}");
        assert!(body.contains("Aucun projet n'est encore présenté."), "{body}");
        assert!(!headers.contains_key(header::SET_COOKIE), "only `?lang=` sets the cookie");
    }

    #[tokio::test]
    async fn site_index_cookie_lang_de_localizes() {
        let (status, _, body) = site_index(&load_fixture_projects(), &ROOT, "/", &[(header::COOKIE, "lang=de")]).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("<html lang=\"de\""), "{body}");
        assert!(
            body.contains("Zum Inhalt springen") && body.contains("<h2>Projekte</h2>"),
            "{body}"
        );
    }

    #[tokio::test]
    async fn known_project_root_with_trailing_slash() {
        let projects = load_fixture_projects();
        let router = build(
            &projects,
            &[],
            &AssetInventory::default(),
            crate::request::OriginConfig::fixed("http://localhost:8080"),
            &cpe_core::url::ROOT,
            &Arc::default(),
        );
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/alpha/")
                    .body(Body::empty())
                    .expect("hand-crafted test request is well-formed"),
            )
            .await
            .expect("oneshot against an in-process router never fails");
        assert_eq!(response.status(), StatusCode::OK);
        let body_bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("response body is small and finite in tests");
        let body = String::from_utf8(body_bytes.into()).expect("test fixture bodies are valid UTF-8");
        // The fixture config has no description and no chrome/narrative,
        // so we check for the site title and the rendered page structure.
        assert!(body.contains("Alpha Fixture"), "expected site title 'Alpha Fixture' in: {body}");
        assert!(
            !body.contains("Phase 3 wires the real router"),
            "old placeholder text must not appear; got: {body}"
        );
    }

    #[tokio::test]
    async fn known_project_root_no_trailing_slash() {
        let projects = load_fixture_projects();
        let router = build(
            &projects,
            &[],
            &AssetInventory::default(),
            crate::request::OriginConfig::fixed("http://localhost:8080"),
            &cpe_core::url::ROOT,
            &Arc::default(),
        );
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/alpha")
                    .body(Body::empty())
                    .expect("hand-crafted test request is well-formed"),
            )
            .await
            .expect("oneshot against an in-process router never fails");
        assert_eq!(response.status(), StatusCode::OK);
        let body_bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("response body is small and finite in tests");
        let body = String::from_utf8(body_bytes.into()).expect("test fixture bodies are valid UTF-8");
        assert!(body.contains("Alpha Fixture"), "expected site title 'Alpha Fixture' in: {body}");
        assert!(
            !body.contains("Phase 3 wires the real router"),
            "old placeholder text must not appear; got: {body}"
        );
    }

    /// Unknown nested path under a known project → 404 via the router
    /// fallback (the project's not-found page). `?lang=en` forces English — the
    /// alpha fixture declares `languages "de" "en"` (de first, hence
    /// de-default); the middleware must be layered for the fallback to see the
    /// query-derived `RequestedLang`.
    #[tokio::test]
    async fn unknown_nested_path_returns_404() {
        let projects = load_fixture_projects();
        let router = build(
            &projects,
            &[],
            &AssetInventory::default(),
            crate::request::OriginConfig::fixed("http://localhost:8080"),
            &cpe_core::url::ROOT,
            &Arc::default(),
        )
        .layer(from_fn(resolve_request_prefs));
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/alpha/some/sub/path?lang=en")
                    .body(Body::empty())
                    .expect("hand-crafted test request is well-formed"),
            )
            .await
            .expect("oneshot against an in-process router never fails");
        assert_eq!(
            response.status(),
            StatusCode::NOT_FOUND,
            "unknown nested path under a known project must 404 via the router fallback"
        );
        let body_bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("response body is small and finite in tests");
        let body = String::from_utf8(body_bytes.into()).expect("test fixture bodies are valid UTF-8");
        assert!(
            body.contains("404 — not found"),
            "N1 must render the mono nf.code mark, got: {body}"
        );
        assert!(
            body.contains("This page does not exist."),
            "N1 must render nf.path_title, got: {body}"
        );
        assert!(
            body.contains("Alpha Fixture"),
            "N1 must render the resolving project's own chrome, got: {body}"
        );
        assert!(
            body.contains(r#"breadcrumb__current" aria-current="page">Not found</li>"#),
            "N1 has the not-found breadcrumb, got: {body}"
        );
        assert!(
            !body.contains("/some/sub/path"),
            "N1 reflects no part of the unmatched path, got: {body}"
        );
        assert!(!body.contains("search-row"), "N1 must have no search box, got: {body}");
        // No nav item may carry aria-current — the visitor is nowhere in the project.
        let nav_start = body.find("class=\"header__nav\"").expect("nav present");
        let nav_end = body[nav_start..].find("</nav>").expect("nav closing tag present");
        let nav_markup = &body[nav_start..nav_start + nav_end];
        assert!(
            !nav_markup.contains("aria-current"),
            "no nav item may be aria-current on N1, got nav: {nav_markup}"
        );
    }

    #[tokio::test]
    async fn unknown_project_returns_404() {
        let projects = load_fixture_projects();
        let router = build(
            &projects,
            &[],
            &AssetInventory::default(),
            crate::request::OriginConfig::fixed("http://localhost:8080"),
            &cpe_core::url::ROOT,
            &Arc::default(),
        );
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/nonexistent/")
                    .body(Body::empty())
                    .expect("hand-crafted test request is well-formed"),
            )
            .await
            .expect("oneshot against an in-process router never fails");
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        let body_bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("response body is small and finite in tests");
        let body = String::from_utf8(body_bytes.into()).expect("test fixture bodies are valid UTF-8");
        // CPE's own not-found page (`N2` in the messages): mono code + heading,
        // bare chrome, single "All projects" exit to the overview at "/", index
        // footer.
        assert!(
            body.contains("404 — not found"),
            "N2 must render the mono nf.code mark, got: {body}"
        );
        assert!(
            body.contains("This address does not name a project."),
            "N2 must render nf.site_title, got: {body}"
        );
        assert!(
            body.contains("All projects"),
            "N2's one exit must be the all-projects link, got: {body}"
        );
        assert!(
            body.contains("<a href=\"/\"><span>All projects</span>"),
            "N2's all-projects link must point at the site index, got: {body}"
        );
        assert!(
            body.contains("footer-index__rights"),
            "N2 must keep the index footer, got: {body}"
        );
        assert!(
            !body.contains("Or browse"),
            "N2 must have no 'or browse' line (no project pages to offer), got: {body}"
        );
    }

    /// `/nope` (no known project prefix) renders bare chrome (CPE's own not-found page).
    #[tokio::test]
    async fn fallback_unknown_top_level_path_uses_site_chrome() {
        let delta = load_delta_project();
        let router = build(
            &[delta],
            &[],
            &AssetInventory::default(),
            crate::request::OriginConfig::fixed("http://localhost:8080"),
            &cpe_core::url::ROOT,
            &Arc::default(),
        );
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/nope")
                    .body(Body::empty())
                    .expect("hand-crafted test request is well-formed"),
            )
            .await
            .expect("oneshot against an in-process router never fails");
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        let body_bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("response body is small and finite in tests");
        let body = String::from_utf8(body_bytes.into()).expect("test fixture bodies are valid UTF-8");
        assert!(
            body.contains("This address does not name a project."),
            "N2 must render, got: {body}"
        );
        assert!(
            !body.contains("Delta Fixture"),
            "N2 must not carry the project's own chrome, got: {body}"
        );
    }

    /// A POST to an unmatched path also renders the 404 body — the fallback
    /// answers every HTTP method (matched routes keep their own 405 behaviour).
    #[tokio::test]
    async fn fallback_answers_non_get_methods() {
        let projects = load_fixture_projects();
        let router = build(
            &projects,
            &[],
            &AssetInventory::default(),
            crate::request::OriginConfig::fixed("http://localhost:8080"),
            &cpe_core::url::ROOT,
            &Arc::default(),
        );
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/nope")
                    .body(Body::empty())
                    .expect("hand-crafted test request is well-formed"),
            )
            .await
            .expect("oneshot against an in-process router never fails");
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    /// Security invariant: the fallback must never redirect. A path shaped
    /// like `//evil.example/x` combined with `?appearance=dark` (which on
    /// every OTHER route triggers `override_redirect`'s 303-with-`Location`
    /// dance) must still render the 404 body directly, with no `Location`
    /// header — a `Location` here, under a catch-all fallback, would be an
    /// open redirect to `evil.example`.
    #[tokio::test]
    async fn fallback_never_redirects_on_scheme_relative_looking_path() {
        let projects = load_fixture_projects();
        // Layer `resolve_request_prefs` so `?appearance=dark` actually
        // populates `RequestedAppearance` in extensions — without this layer
        // the fallback's defensive `.unwrap_or(...)` default would make the
        // no-redirect assertion pass trivially even if `override_redirect`
        // were wrongly wired in.
        let router = build(
            &projects,
            &[],
            &AssetInventory::default(),
            crate::request::OriginConfig::fixed("http://localhost:8080"),
            &cpe_core::url::ROOT,
            &Arc::default(),
        )
        .layer(from_fn(resolve_request_prefs));
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("//evil.example/x?appearance=dark&accent=red")
                    .body(Body::empty())
                    .expect("hand-crafted test request is well-formed"),
            )
            .await
            .expect("oneshot against an in-process router never fails");
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        assert!(
            response.headers().get(header::LOCATION).is_none(),
            "the fallback must never set a Location header (open-redirect guard)"
        );
        assert!(
            response.headers().get(header::SET_COOKIE).is_none(),
            "the fallback must never set a cookie"
        );
    }

    #[tokio::test]
    async fn a_pages_path_with_a_trailing_slash_redirects_to_the_page() {
        let router = build(
            &[load_delta_project()],
            &[],
            &AssetInventory::default(),
            crate::request::OriginConfig::fixed("http://localhost:8080"),
            &cpe_core::url::ROOT,
            &Arc::default(),
        );
        let send = |method: &str, uri: &str| {
            let request = Request::builder()
                .method(method)
                .uri(uri)
                .body(Body::empty())
                .expect("well-formed");
            router.clone().oneshot(request)
        };

        let response = send("GET", "/delta/characters/c1/?lang=de").await.expect("answers");
        assert_eq!(response.status(), StatusCode::PERMANENT_REDIRECT);
        assert_eq!(response.headers()[header::LOCATION], "/delta/characters/c1?lang=de");
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-cache");
        for (method, uri) in [
            ("GET", "/delta/nope/"),
            ("POST", "/delta/characters/c1/"),
            ("GET", "/delta/characters/"),
            ("GET", "/unknown/characters/c1/"),
            ("GET", "//evil.example/characters/c1/"),
            ("GET", "/delta//evil.example/"),
            ("GET", "/delta/%2F%2Fevil.example/"),
        ] {
            let response = send(method, uri).await.expect("answers");
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "{method} {uri}");
            assert!(response.headers().get(header::LOCATION).is_none(), "{method} {uri}");
        }
        let response = send("GET", "/delta/").await.expect("answers");
        assert_eq!(response.status(), StatusCode::OK);
    }

    #[test]
    fn route_matches_by_segment() {
        assert!(route_matches("/books/:id", "/books/reise"));
        assert!(route_matches("/books", "/books"));
        assert!(!route_matches("/books/:id", "/books"));
        assert!(!route_matches("/books/:id", "/books/reise/x"));
        assert!(!route_matches("/books", "/strips"));
    }

    /// Project-id matching is raw string equality — case is NOT folded.
    /// `DELTA` (uppercased) must not match the loaded `delta` project id, so
    /// this renders CPE's own not-found page (bare chrome), not the project's.
    #[tokio::test]
    async fn fallback_project_id_match_does_not_fold_case() {
        let delta = load_delta_project();
        let router = build(
            &[delta],
            &[],
            &AssetInventory::default(),
            crate::request::OriginConfig::fixed("http://localhost:8080"),
            &cpe_core::url::ROOT,
            &Arc::default(),
        );
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/DELTA/nope")
                    .body(Body::empty())
                    .expect("hand-crafted test request is well-formed"),
            )
            .await
            .expect("oneshot against an in-process router never fails");
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        let body_bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("response body is small and finite in tests");
        let body = String::from_utf8(body_bytes.into()).expect("test fixture bodies are valid UTF-8");
        // CPE's not-found marker (see `unknown_project_returns_404`).
        assert!(
            body.contains("This address does not name a project."),
            "case-mismatched segment must render N2 (site chrome), got: {body}"
        );
    }

    /// Project-id matching is raw, undecoded byte equality — percent-encoded
    /// segments are NOT decoded before the comparison. `%64elta`
    /// must not match `delta`, so this renders CPE's own not-found page.
    #[tokio::test]
    async fn fallback_project_id_match_does_not_percent_decode() {
        let delta = load_delta_project();
        let router = build(
            &[delta],
            &[],
            &AssetInventory::default(),
            crate::request::OriginConfig::fixed("http://localhost:8080"),
            &cpe_core::url::ROOT,
            &Arc::default(),
        );
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/%64elta/nope")
                    .body(Body::empty())
                    .expect("hand-crafted test request is well-formed"),
            )
            .await
            .expect("oneshot against an in-process router never fails");
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        let body_bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("response body is small and finite in tests");
        let body = String::from_utf8(body_bytes.into()).expect("test fixture bodies are valid UTF-8");
        // CPE's not-found marker (see `unknown_project_returns_404`).
        assert!(
            body.contains("This address does not name a project."),
            "percent-encoded segment must render N2 (site chrome), got: {body}"
        );
    }

    /// A matched route keeps its own method behaviour — the fallback only
    /// answers UNMATCHED paths (`fallback_answers_non_get_methods` above).
    /// POSTing to the (GET-only) `/delta` list route
    /// must 405, not fall through to the 404 fallback.
    #[tokio::test]
    async fn matched_route_keeps_method_behaviour_on_post() {
        let delta = load_delta_project();
        let router = build(
            &[delta],
            &[],
            &AssetInventory::default(),
            crate::request::OriginConfig::fixed("http://localhost:8080"),
            &cpe_core::url::ROOT,
            &Arc::default(),
        );
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/delta")
                    .body(Body::empty())
                    .expect("hand-crafted test request is well-formed"),
            )
            .await
            .expect("oneshot against an in-process router never fails");
        assert_eq!(response.status(), StatusCode::METHOD_NOT_ALLOWED);
    }

    /// No-reflection invariant: a marker segment in the failed request path
    /// must appear nowhere in the response — not the body, not any header
    /// (in particular not in a lang-switcher/appearance-toggle href, which
    /// would happen if `current_path` were NOT pinned to the project
    /// home, or to `/` outside a project).
    #[tokio::test]
    async fn fallback_never_reflects_the_failed_path() {
        let delta = load_delta_project();
        let router = build(
            &[delta],
            &[],
            &AssetInventory::default(),
            crate::request::OriginConfig::fixed("http://localhost:8080"),
            &cpe_core::url::ROOT,
            &Arc::default(),
        );
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/delta/MARKER_SEGMENT_XYZ")
                    .body(Body::empty())
                    .expect("hand-crafted test request is well-formed"),
            )
            .await
            .expect("oneshot against an in-process router never fails");
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        assert!(
            !response
                .headers()
                .values()
                .any(|v| v.to_str().unwrap_or("").contains("MARKER_SEGMENT_XYZ")),
            "the failed path must not appear in any response header"
        );
        let body_bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("response body is small and finite in tests");
        let body = String::from_utf8(body_bytes.into()).expect("test fixture bodies are valid UTF-8");
        assert!(
            !body.contains("MARKER_SEGMENT_XYZ"),
            "the failed path must not appear in the body, got: {body}"
        );
    }

    // --- Parameterised route tests ---

    /// Load the delta fixture project, which has a resource-detail page at
    /// `/characters/:id` with two known characters (alice, white-rabbit).
    fn load_delta_project() -> Arc<cpe_web::project::Project> {
        let discovered = discover_sql_folders(&discovery_fixture());
        let delta = discovered
            .iter()
            .find(|d| d.id == "delta")
            .expect("delta fixture must be present in discovery fixtures");
        let (config_src, data_sql) = delta.sources().expect("delta sources readable");
        let narrative_files = delta.narrative_files();
        let asset_files = delta.asset_files();
        let ctx = cpe_core::validate::context::ValidationContext {
            project_id: &delta.id,
            reserved_ids: &["_static"],
            narrative_files: &narrative_files,
            narrative_files_complete: false,
            asset_files: &asset_files,
        };
        Arc::new(cpe_web::project::Project::load(&ctx, &config_src, &data_sql, &[]).expect("delta project loads"))
    }

    /// GET `/delta/characters/alice` → 200 + rendered resource (known property).
    #[tokio::test]
    async fn parameterized_known_id_returns_200_and_resource() {
        let delta = load_delta_project();
        let router = build(
            &[delta],
            &[],
            &AssetInventory::default(),
            crate::request::OriginConfig::fixed("http://localhost:8080"),
            &cpe_core::url::ROOT,
            &Arc::default(),
        );
        let response = router
            .oneshot(
                Request::builder()
                    .uri("/delta/characters/alice")
                    .body(Body::empty())
                    .expect("well-formed request"),
            )
            .await
            .expect("oneshot succeeds");
        assert_eq!(response.status(), StatusCode::OK, "known resource id must return 200");
        let body = String::from_utf8(
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("body readable")
                .into(),
        )
        .expect("UTF-8 body");
        assert!(
            body.contains("Curiouser and curiouser!"),
            "response must contain Alice's known English quote, got: (truncated) {}",
            &body[..body.len().min(600)]
        );
        assert!(
            !body.contains("(component not yet implemented)"),
            "resource-detail must not show placeholder text; got: (truncated) {}",
            &body[..body.len().min(600)]
        );
    }

    /// GET `/delta/characters/alice?lang=de` → 200 + German property values.
    #[tokio::test]
    async fn parameterized_lang_de_returns_german_values() {
        let delta = load_delta_project();
        let router = build(
            &[delta],
            &[],
            &AssetInventory::default(),
            crate::request::OriginConfig::fixed("http://localhost:8080"),
            &cpe_core::url::ROOT,
            &Arc::default(),
        )
        .layer(from_fn(resolve_request_prefs));
        let response = router
            .oneshot(
                Request::builder()
                    .uri("/delta/characters/alice?lang=de")
                    .body(Body::empty())
                    .expect("well-formed request"),
            )
            .await
            .expect("oneshot succeeds");
        assert_eq!(response.status(), StatusCode::OK, "?lang=de must return 200");
        let body = String::from_utf8(
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("body readable")
                .into(),
        )
        .expect("UTF-8 body");
        assert!(
            body.contains("Immer merkwürdiger!"),
            "response must contain Alice's German quote, got: (truncated) {}",
            &body[..body.len().min(600)]
        );
        assert!(
            body.contains("<html lang=\"de\""),
            "response must have <html lang=\"de\">, got: (truncated) {}",
            &body[..body.len().min(400)]
        );
    }

    // --- Static-route literal-id resource-detail tests ---

    /// Load the epsilon fixture project, which has a static `/featured` page with
    /// a literal-id `resource-detail id="res-01"`.
    fn load_epsilon_project() -> Arc<cpe_web::project::Project> {
        let discovered = discover_sql_folders(&discovery_fixture());
        let epsilon = discovered
            .iter()
            .find(|d| d.id == "epsilon")
            .expect("epsilon fixture must be present in discovery fixtures");
        let (config_src, data_sql) = epsilon.sources().expect("epsilon sources readable");
        let narrative_files = epsilon.narrative_files();
        let asset_files = epsilon.asset_files();
        let ctx = cpe_core::validate::context::ValidationContext {
            project_id: &epsilon.id,
            reserved_ids: &["_static"],
            narrative_files: &narrative_files,
            narrative_files_complete: false,
            asset_files: &asset_files,
        };
        Arc::new(cpe_web::project::Project::load(&ctx, &config_src, &data_sql, &[]).expect("epsilon project loads"))
    }

    /// Load the zeta fixture project: a single search-only (non-faceted)
    /// `resource-list id="things" class="Thing"` with a `search-bar
    /// target="things" searches="name"` on `/things`. Used by the
    /// search-query-injection tests.
    fn load_zeta_project() -> Arc<cpe_web::project::Project> {
        let discovered = discover_sql_folders(&discovery_fixture());
        let zeta = discovered
            .iter()
            .find(|d| d.id == "zeta")
            .expect("zeta fixture must be present in discovery fixtures");
        let (config_src, data_sql) = zeta.sources().expect("zeta sources readable");
        let narrative_files = zeta.narrative_files();
        let asset_files = zeta.asset_files();
        let ctx = cpe_core::validate::context::ValidationContext {
            project_id: &zeta.id,
            reserved_ids: &["_static"],
            narrative_files: &narrative_files,
            narrative_files_complete: false,
            asset_files: &asset_files,
        };
        Arc::new(cpe_web::project::Project::load(&ctx, &config_src, &data_sql, &[]).expect("zeta project loads"))
    }

    fn load_eta_project() -> Arc<cpe_web::project::Project> {
        let discovered = discover_sql_folders(&discovery_fixture());
        let eta = discovered
            .iter()
            .find(|d| d.id == "eta")
            .expect("eta fixture must be present in discovery fixtures");
        let (config_src, data_sql) = eta.sources().expect("eta sources readable");
        let narrative_files = eta.narrative_files();
        let asset_files = eta.asset_files();
        let ctx = cpe_core::validate::context::ValidationContext {
            project_id: &eta.id,
            reserved_ids: &["_static"],
            narrative_files: &narrative_files,
            narrative_files_complete: false,
            asset_files: &asset_files,
        };
        Arc::new(cpe_web::project::Project::load(&ctx, &config_src, &data_sql, &[]).expect("eta project loads"))
    }

    /// GET `/epsilon/featured` → 200 + literal-id resource data rendered.
    ///
    /// A static route with a literal-id `resource-detail` must resolve and
    /// render the resource, not the not-found body.
    #[tokio::test]
    async fn static_literal_id_resource_detail_renders_resource() {
        let epsilon = load_epsilon_project();
        let router = build(
            &[epsilon],
            &[],
            &AssetInventory::default(),
            crate::request::OriginConfig::fixed("http://localhost:8080"),
            &cpe_core::url::ROOT,
            &Arc::default(),
        );
        let response = router
            .oneshot(
                Request::builder()
                    .uri("/epsilon/featured")
                    .body(Body::empty())
                    .expect("well-formed request"),
            )
            .await
            .expect("oneshot succeeds");
        assert_eq!(
            response.status(),
            StatusCode::OK,
            "static literal-id resource-detail page must return 200"
        );
        let body = String::from_utf8(
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("body readable")
                .into(),
        )
        .expect("UTF-8 body");
        assert!(
            body.contains("The Featured Resource"),
            "static literal-id resource-detail must render the resource name, got: (truncated) {}",
            &body[..body.len().min(600)]
        );
        assert!(
            body.contains("A static literal-id quote"),
            "static literal-id resource-detail must render the resource quote, got: (truncated) {}",
            &body[..body.len().min(600)]
        );
        assert!(
            !body.contains("could not be found"),
            "static literal-id resource-detail must NOT render the not-found body, got: (truncated) {}",
            &body[..body.len().min(600)]
        );
    }

    /// GET `/delta/characters/unknown-id` → 404 + not-found body.
    #[tokio::test]
    async fn parameterized_unknown_id_returns_404_and_not_found_body() {
        let delta = load_delta_project();
        let router = build(
            &[delta],
            &[],
            &AssetInventory::default(),
            crate::request::OriginConfig::fixed("http://localhost:8080"),
            &cpe_core::url::ROOT,
            &Arc::default(),
        );
        let response = router
            .oneshot(
                Request::builder()
                    .uri("/delta/characters/unknown-id")
                    .body(Body::empty())
                    .expect("well-formed request"),
            )
            .await
            .expect("oneshot succeeds");
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "unknown resource id must return 404");
        let body = String::from_utf8(
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("body readable")
                .into(),
        )
        .expect("UTF-8 body");
        // The not-found body must be rendered inside chrome (not a bare 404).
        // The delta fixture's `resource-detail` declares no `class`, so the
        // class-less fallback copy applies (`nf.id_title_fallback` — no id_msg
        // paragraph, no browse-all exit; see `render_not_found`'s doc comment) —
        // the not-found breadcrumb's current-item text ("Not found") is the
        // most reliable marker regardless of class presence.
        assert!(
            body.contains("class=\"notfound")
                && (body.contains("There is nothing at this address.")
                    || body.contains("Unter dieser Adresse gibt es nichts.")),
            "404 response must contain the N3 not-found anatomy, got: (truncated) {}",
            &body[..body.len().min(600)]
        );
        assert!(
            body.contains("Not found") || body.contains("Nicht gefunden"),
            "404 response must contain the not-found breadcrumb current item, got: \
             (truncated) {}",
            &body[..body.len().min(600)]
        );
        // Chrome must still be present (page rendered even on 404).
        assert!(
            body.contains("Delta Fixture"),
            "404 response must still include site chrome (title), got: (truncated) {}",
            &body[..body.len().min(400)]
        );
    }

    // ── override_redirect: appearance + the retired knob keys ────────────────

    fn no_appearance() -> RequestedAppearance {
        RequestedAppearance { value: None, from_query: false }
    }

    fn set_cookies(resp: &Response) -> Vec<&str> {
        resp.headers()
            .get_all(header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .collect()
    }

    fn location(resp: &Response) -> &str {
        resp.headers()
            .get(header::LOCATION)
            .expect("303 has Location")
            .to_str()
            .expect("ascii")
    }

    /// Each retired key, with a value or bare, is stripped with no cookie;
    /// unrelated params (`lang`, `view=grid`) and a near-miss key survive.
    #[test]
    fn override_redirect_strips_each_retired_key_without_a_cookie() {
        for retired in [
            "accent=green",
            "background=neutral",
            "typeface=figtree",
            "reset",
            "accent",
        ] {
            let raw = format!("/alice-in-daschland/characters?lang=de&{retired}&accents=1&view=grid");
            let uri: Uri = raw.parse().expect("test uri parses");
            let resp = override_redirect(&uri, &no_appearance(), &cpe_core::url::ROOT, false)
                .unwrap_or_else(|| panic!("{retired} must produce a redirect"));
            assert_eq!(resp.status(), StatusCode::SEE_OTHER);
            assert_eq!(
                location(&resp),
                "/alice-in-daschland/characters?lang=de&accents=1&view=grid",
                "{retired}"
            );
            assert!(set_cookies(&resp).is_empty(), "{retired} sets no cookie");
        }
    }

    /// `?appearance=dark` alongside a retired key: both are stripped, and only
    /// the appearance cookie is set.
    #[test]
    fn override_redirect_with_appearance_sets_only_the_appearance_cookie() {
        let uri: Uri = "/alice-in-daschland/?appearance=dark&accent=red&lang=de"
            .parse()
            .expect("test uri parses");
        let appearance = RequestedAppearance { value: Some(Appearance::Dark), from_query: true };
        let resp = override_redirect(&uri, &appearance, &cpe_core::url::ROOT, false).expect("redirect");
        assert_eq!(location(&resp), "/alice-in-daschland/?lang=de");
        assert_eq!(
            set_cookies(&resp),
            vec!["appearance=dark; Path=/; Max-Age=31536000; SameSite=Lax"]
        );
        let resp = override_redirect(&uri, &appearance, &cpe_core::url::ROOT, true).expect("redirect");
        assert_eq!(
            set_cookies(&resp),
            vec!["appearance=dark; Path=/; Max-Age=31536000; SameSite=Lax; Secure"],
            "over HTTPS the cookie is Secure"
        );
    }

    #[test]
    fn override_redirect_none_without_override_keys() {
        let uri: Uri = "/alice-in-daschland/?lang=de".parse().expect("test uri parses");
        assert!(
            override_redirect(&uri, &no_appearance(), &cpe_core::url::ROOT, false).is_none(),
            "no stripped keys → no redirect"
        );
    }

    // ── axum_route: CPE config syntax → axum 0.8 matchit syntax ─────────────

    #[test]
    fn axum_route_translates_named_param() {
        assert_eq!(axum_route("/characters/:id"), "/characters/{id}");
    }

    #[test]
    fn axum_route_translates_wildcard_suffix() {
        assert_eq!(axum_route("/_static/*path"), "/_static/{*path}");
    }

    #[test]
    fn axum_route_no_params_unchanged() {
        assert_eq!(axum_route("/alice-in-daschland/characters"), "/alice-in-daschland/characters");
    }

    #[test]
    fn axum_route_root_unchanged() {
        assert_eq!(axum_route("/"), "/");
    }

    #[test]
    fn axum_route_multi_segment_no_params_unchanged() {
        assert_eq!(axum_route("/alice-in-daschland/"), "/alice-in-daschland/");
    }

    #[test]
    fn axum_route_param_in_middle() {
        // A route with multiple named segments (hypothetical but validates correctness).
        assert_eq!(axum_route("/projects/:proj/pages/:page"), "/projects/{proj}/pages/{page}");
    }

    // ── Unit tests for parse_page_param ──────────────────────────────────────

    #[test]
    fn parse_page_param_absent_query_returns_1() {
        assert_eq!(parse_page_param(None), 1);
    }

    #[test]
    fn parse_page_param_no_page_key_returns_1() {
        assert_eq!(parse_page_param(Some("lang=de")), 1);
        assert_eq!(parse_page_param(Some("img=2&lang=en")), 1);
    }

    #[test]
    fn parse_page_param_empty_value_returns_1() {
        assert_eq!(parse_page_param(Some("page=")), 1);
    }

    #[test]
    fn parse_page_param_non_numeric_returns_1() {
        assert_eq!(parse_page_param(Some("page=bad")), 1);
        assert_eq!(parse_page_param(Some("page=abc")), 1);
    }

    #[test]
    fn parse_page_param_zero_returns_1() {
        // Zero is not a valid 1-based page number.
        assert_eq!(parse_page_param(Some("page=0")), 1);
    }

    #[test]
    fn parse_page_param_negative_returns_1() {
        // u32 parse fails for negative strings.
        assert_eq!(parse_page_param(Some("page=-1")), 1);
    }

    #[test]
    fn parse_page_param_overflow_saturates_to_u32_max() {
        // Value exceeds u32::MAX — saturates rather than falling back to 1:
        // pagination clamps to the last page before multiplying, so an
        // absurd page still lands on the last page.
        assert_eq!(parse_page_param(Some("page=99999999999")), u32::MAX);
        // A 40-digit numeric string lands the same way.
        assert_eq!(
            parse_page_param(Some("page=9999999999999999999999999999999999999999")),
            u32::MAX
        );
    }

    #[test]
    fn parse_page_param_valid_returns_value() {
        assert_eq!(parse_page_param(Some("page=1")), 1);
        assert_eq!(parse_page_param(Some("page=2")), 2);
        assert_eq!(parse_page_param(Some("page=42")), 42);
    }

    #[test]
    fn parse_page_param_first_match_wins() {
        // In a well-formed query, page appears once; if somehow repeated we
        // pick the first occurrence (consistent with query_img / query_lang).
        assert_eq!(parse_page_param(Some("lang=de&page=3&img=0")), 3);
    }

    // ── Unit tests for raw_page_param ─────────────────────────────────────────

    #[test]
    fn raw_page_param_absent_query_returns_none() {
        assert_eq!(raw_page_param(None), None);
    }

    #[test]
    fn raw_page_param_no_page_key_returns_none() {
        assert_eq!(raw_page_param(Some("lang=de")), None);
    }

    #[test]
    fn raw_page_param_bare_key_returns_some_empty() {
        assert_eq!(raw_page_param(Some("page")), Some(""));
    }

    #[test]
    fn raw_page_param_empty_value_returns_some_empty() {
        assert_eq!(raw_page_param(Some("page=")), Some(""));
    }

    #[test]
    fn raw_page_param_first_occurrence_wins_even_when_empty() {
        // Unlike query_param_one, an empty first occurrence is NOT skipped —
        // this is the property canonical_page_query's idempotence relies on.
        assert_eq!(raw_page_param(Some("page=&page=2")), Some(""));
    }

    // ── Unit tests for canonical_page_query ───────────────────────────────────

    #[test]
    fn canonical_page_query_none_query() {
        assert_eq!(canonical_page_query(None, 2), "page=2");
    }

    #[test]
    fn canonical_page_query_drops_all_page_pairs_appends_one() {
        assert_eq!(canonical_page_query(Some("page=&page=2"), 1), "page=1");
        assert_eq!(canonical_page_query(Some("page=999&page=1"), 1), "page=1");
        assert_eq!(canonical_page_query(Some("page&page=2"), 3), "page=3");
    }

    #[test]
    fn canonical_page_query_preserves_other_pairs_in_order() {
        assert_eq!(canonical_page_query(Some("role=R_01&page=999"), 3), "role=R_01&page=3");
    }

    #[test]
    fn canonical_page_query_normalises_bare_key() {
        assert_eq!(canonical_page_query(Some("flag&page=999"), 3), "flag=&page=3");
    }

    #[test]
    fn canonical_page_query_skips_empty_key_pairs() {
        assert_eq!(canonical_page_query(Some("&page=2"), 1), "page=1");
    }

    // ── Unit tests for canonical_page_redirect ────────────────────────────────

    /// Build a one-element `ComponentData` slice carrying a `List` with
    /// `Pagination::PerPage(_)` at the given effective `page`.
    fn per_page_components(page: u32) -> Vec<cpe_core::view_data::ComponentData> {
        vec![cpe_core::view_data::ComponentData::List(
            cpe_core::ir::ResourceListPage {
                items: Vec::new(),
                total: 0,
                page,
                pagination: cpe_core::ir::Pagination::PerPage(20),
                unfiltered_total: None,
                repeated_orders: Vec::new(),
            },
        )]
    }

    /// Same, but `Pagination::Limit` — never carries a pager, so the guard
    /// must never redirect regardless of the raw page param.
    fn limit_components() -> Vec<cpe_core::view_data::ComponentData> {
        vec![cpe_core::view_data::ComponentData::List(
            cpe_core::ir::ResourceListPage {
                items: Vec::new(),
                total: 0,
                page: 1,
                pagination: cpe_core::ir::Pagination::Limit(20),
                unfiltered_total: None,
                repeated_orders: Vec::new(),
            },
        )]
    }

    #[test]
    fn canonical_page_redirect_absent_page_param_returns_none() {
        let components = per_page_components(3);
        assert!(canonical_page_redirect("/proj/characters", Some("role=R_01"), StatusCode::OK, &components).is_none());
    }

    #[test]
    fn canonical_page_redirect_raw_matches_effective_returns_none() {
        let components = per_page_components(3);
        assert!(canonical_page_redirect("/proj/characters", Some("page=3"), StatusCode::OK, &components).is_none());
    }

    fn redirect_location(resp: Response) -> String {
        resp.headers()
            .get(header::LOCATION)
            .expect("redirect must carry a Location header")
            .to_str()
            .expect("Location header must be valid UTF-8")
            .to_owned()
    }

    #[test]
    fn canonical_page_redirect_out_of_range_303s_to_effective_page() {
        let components = per_page_components(3);
        let resp = canonical_page_redirect("/proj/characters", Some("role=R_01&page=999"), StatusCode::OK, &components)
            .expect("out-of-range page must redirect");
        assert_eq!(resp.status(), StatusCode::SEE_OTHER);
        let location = redirect_location(resp);
        assert_eq!(location, "/proj/characters?role=R_01&page=3");
        assert!(location.starts_with('/'));
        assert!(!location.starts_with("//"));
    }

    #[test]
    fn canonical_page_redirect_zero_abc_empty_bare_all_redirect_to_page_1() {
        let components = per_page_components(1);
        for query in ["page=0", "page=abc", "page=", "page"] {
            let resp = canonical_page_redirect("/proj/characters", Some(query), StatusCode::OK, &components)
                .unwrap_or_else(|| panic!("query {query:?} must redirect"));
            let location = redirect_location(resp);
            assert_eq!(
                location, "/proj/characters?page=1",
                "query {query:?} produced unexpected Location"
            );
        }
    }

    #[test]
    fn canonical_page_redirect_repeated_page_key_yields_exactly_one_page_pair() {
        let components = per_page_components(1);
        for query in ["page=&page=2", "page=999&page=1", "page&page=2"] {
            let resp = canonical_page_redirect("/proj/characters", Some(query), StatusCode::OK, &components)
                .unwrap_or_else(|| panic!("query {query:?} must redirect"));
            let location = redirect_location(resp);
            let page_count = location.matches("page=").count();
            assert_eq!(
                page_count, 1,
                "query {query:?} produced Location with {page_count} page= occurrences: {location}"
            );
        }
    }

    #[test]
    fn canonical_page_redirect_bare_key_normalised_and_idempotent() {
        let components = per_page_components(3);
        let resp = canonical_page_redirect("/proj/characters", Some("flag&page=999"), StatusCode::OK, &components)
            .expect("out-of-range page must redirect");
        let location = redirect_location(resp);
        assert_eq!(location, "/proj/characters?flag=&page=3");

        // Idempotence: feeding the produced query back in must yield no redirect.
        let produced_query = location.split('?').nth(1).expect("query present");
        assert!(
            canonical_page_redirect("/proj/characters", Some(produced_query), StatusCode::OK, &components).is_none()
        );
    }

    #[test]
    fn canonical_page_redirect_general_idempotence() {
        let components = per_page_components(3);
        let resp = canonical_page_redirect("/proj/characters", Some("role=R_01&page=999"), StatusCode::OK, &components)
            .expect("out-of-range page must redirect");
        let location = redirect_location(resp);
        let produced_query = location.split('?').nth(1).expect("query present");
        assert!(
            canonical_page_redirect("/proj/characters", Some(produced_query), StatusCode::OK, &components).is_none()
        );
    }

    #[test]
    fn canonical_page_redirect_limit_pagination_returns_none() {
        let components = limit_components();
        assert!(canonical_page_redirect("/proj/characters", Some("page=999"), StatusCode::OK, &components).is_none());
    }

    #[test]
    fn canonical_page_redirect_non_200_status_returns_none() {
        let components = per_page_components(3);
        assert!(
            canonical_page_redirect("/proj/characters", Some("page=999"), StatusCode::NOT_FOUND, &components).is_none()
        );
    }

    // ── Unit tests for facet_param_values ─────────────────────────────────────

    #[test]
    fn facet_param_values_dedupes_preserving_first_occurrence_order() {
        assert_eq!(
            facet_param_values(Some("role=R_02&role=R_01&role=R_02&role=R_03"), "role"),
            vec!["R_02".to_owned(), "R_01".to_owned(), "R_03".to_owned()]
        );
    }

    #[test]
    fn facet_param_values_reads_one_key_and_skips_empty_values() {
        assert_eq!(facet_param_values(None, "role"), Vec::<String>::new());
        assert_eq!(
            facet_param_values(Some("keyword=K_01&role=&role=R_01&page=2"), "role"),
            vec!["R_01".to_owned()]
        );
    }

    #[test]
    fn facet_param_values_decodes_keys_and_values_once() {
        assert_eq!(
            facet_param_values(Some("a%26b=a%26b%3Dc%2Bd+%C3%A9&a%26b=%2525"), "a&b"),
            vec!["a&b=c+d é".to_owned(), "%25".to_owned()]
        );
    }

    #[test]
    fn facet_param_values_caps_at_max() {
        let query: String = (0..300).map(|i| format!("role=V_{i:03}")).collect::<Vec<_>>().join("&");
        let result = facet_param_values(Some(&query), "role");
        assert_eq!(result.len(), MAX_FACET_VALUES);
        let expected: Vec<String> = (0..MAX_FACET_VALUES).map(|i| format!("V_{i:03}")).collect();
        assert_eq!(result, expected);
    }

    #[test]
    fn facet_param_values_duplicates_do_not_consume_cap() {
        // 256 distinct values, each repeated twice, interleaved so a naive
        // "cap before dedupe" implementation would starve on duplicates.
        let mut pairs: Vec<String> = Vec::with_capacity(MAX_FACET_VALUES * 2);
        for i in 0..MAX_FACET_VALUES {
            pairs.push(format!("role=V_{i:03}"));
            pairs.push(format!("role=V_{i:03}"));
        }
        let query = pairs.join("&");
        let result = facet_param_values(Some(&query), "role");
        let expected: Vec<String> = (0..MAX_FACET_VALUES).map(|i| format!("V_{i:03}")).collect();
        assert_eq!(result, expected);
    }

    #[test]
    fn facet_param_values_ignores_empty_and_other_keys() {
        assert_eq!(facet_param_values(Some("role=&keyword=K&role=R"), "role"), vec!["R".to_owned()]);
    }

    // ── Unit tests for query_param_one ────────────────────────────────────────

    #[test]
    fn query_param_one_absent_query_returns_none() {
        assert_eq!(query_param_one(None, "sort"), None);
    }

    #[test]
    fn query_param_one_key_absent_returns_none() {
        assert_eq!(query_param_one(Some("page=1&lang=en"), "sort"), None);
    }

    #[test]
    fn query_param_one_empty_value_returns_none() {
        // A `key=` with no value is treated as absent.
        assert_eq!(query_param_one(Some("sort="), "sort"), None);
    }

    #[test]
    fn query_param_one_returns_value() {
        assert_eq!(query_param_one(Some("sort=id"), "sort"), Some("id"));
    }

    #[test]
    fn query_param_one_first_match_wins_on_repeated_key() {
        assert_eq!(query_param_one(Some("sort=id&sort=class"), "sort"), Some("id"));
    }

    #[test]
    fn query_param_one_mixed_with_other_params() {
        assert_eq!(
            query_param_one(Some("page=2&sort=name-desc&lang=de"), "sort"),
            Some("name-desc")
        );
    }

    // ── Unit tests for resolve_sorts (?sort= override + config fallback) ──────

    fn name_asc_config_sorts() -> Vec<cpe_core::ir::Sort> {
        vec![cpe_core::ir::Sort {
            key: cpe_core::ir::SortKey::Property("name".to_owned()),
            direction: cpe_core::ir::SortDir::Asc,
        }]
    }

    #[test]
    fn resolve_sorts_absent_falls_back_to_config() {
        let config = name_asc_config_sorts();
        assert_eq!(resolve_sorts(None, &config, &[], None), config);
    }

    #[test]
    fn resolve_sorts_literal_default_falls_back_to_config() {
        let config = name_asc_config_sorts();
        assert_eq!(resolve_sorts(Some("sort=default"), &config, &[], None), config);
    }

    #[test]
    fn resolve_sorts_bogus_falls_back_to_config() {
        let config = name_asc_config_sorts();
        assert_eq!(resolve_sorts(Some("sort=bogus"), &config, &[], None), config);
    }

    #[test]
    fn resolve_sorts_id_overrides_config() {
        let config = name_asc_config_sorts();
        assert_eq!(
            resolve_sorts(Some("sort=id"), &config, &[], None),
            vec![cpe_core::ir::Sort {
                key: cpe_core::ir::SortKey::Id,
                direction: cpe_core::ir::SortDir::Asc,
            }]
        );
    }

    #[test]
    fn resolve_sorts_name_desc_overrides_config() {
        let config = name_asc_config_sorts();
        assert_eq!(
            resolve_sorts(Some("sort=name-desc"), &config, &[], None),
            vec![cpe_core::ir::Sort {
                key: cpe_core::ir::SortKey::Property("name".to_owned()),
                direction: cpe_core::ir::SortDir::Desc,
            }]
        );
    }

    /// `order-name-property` swaps the property the built-in name rows order
    /// by, in both directions, without touching the wire token.
    #[test]
    fn resolve_sorts_name_rows_use_the_name_property() {
        let config = name_asc_config_sorts();
        let by = |direction| {
            vec![cpe_core::ir::Sort {
                key: cpe_core::ir::SortKey::Property("sort-key".to_owned()),
                direction,
            }]
        };
        assert_eq!(
            resolve_sorts(Some("sort=name"), &config, &[], Some("sort-key")),
            by(cpe_core::ir::SortDir::Asc)
        );
        assert_eq!(
            resolve_sorts(Some("sort=name-desc"), &config, &[], Some("sort-key")),
            by(cpe_core::ir::SortDir::Desc)
        );
    }

    /// The name property reaches only the name rows: `id`, a declared key and
    /// the config fallback are untouched, and with no name property `name`
    /// still orders by `name`.
    #[test]
    fn resolve_sorts_name_property_reaches_only_the_name_rows() {
        let config = name_asc_config_sorts();
        assert_eq!(
            resolve_sorts(Some("sort=id"), &config, &[], Some("sort-key")),
            vec![cpe_core::ir::Sort {
                key: cpe_core::ir::SortKey::Id,
                direction: cpe_core::ir::SortDir::Asc,
            }]
        );
        assert_eq!(
            resolve_sorts(None, &config, &[], Some("sort-key")),
            config,
            "the config sort is never rewritten, even when it orders by name"
        );
        assert_eq!(
            resolve_sorts(Some("sort=name"), &config, &[], None),
            config,
            "absent name property ⇒ ?sort=name orders by name"
        );
    }

    #[test]
    fn resolve_sorts_class_overrides_config() {
        let config = name_asc_config_sorts();
        assert_eq!(
            resolve_sorts(Some("sort=class"), &config, &[], None),
            vec![cpe_core::ir::Sort {
                key: cpe_core::ir::SortKey::Class,
                direction: cpe_core::ir::SortDir::Asc,
            }]
        );
    }

    #[test]
    fn resolve_sorts_mixed_with_other_params() {
        let config = name_asc_config_sorts();
        assert_eq!(
            resolve_sorts(Some("page=2&sort=id&lang=de"), &config, &[], None),
            vec![cpe_core::ir::Sort {
                key: cpe_core::ir::SortKey::Id,
                direction: cpe_core::ir::SortDir::Asc,
            }]
        );
    }

    // ── resolve_sorts: declared `order-by` options ─────────────────────────────

    fn declared_order_options() -> Vec<cpe_core::ir::OrderOption> {
        vec![
            cpe_core::ir::OrderOption {
                key: "date".to_owned(),
                property: "pub-date".to_owned(),
                direction: cpe_core::ir::SortDir::Asc,
                label: "order-book-date".to_owned(),
            },
            cpe_core::ir::OrderOption {
                key: "extent".to_owned(),
                property: "extent".to_owned(),
                direction: cpe_core::ir::SortDir::Desc,
                label: "order-book-extent".to_owned(),
            },
        ]
    }

    /// Tier 2: a declared key resolves to its option's `Sort` (property +
    /// direction), overriding the config sort.
    #[test]
    fn resolve_sorts_declared_key_overrides_config() {
        let config = name_asc_config_sorts();
        let options = declared_order_options();
        assert_eq!(
            resolve_sorts(Some("page=2&sort=extent"), &config, &options, None),
            vec![cpe_core::ir::Sort {
                key: cpe_core::ir::SortKey::Property("extent".to_owned()),
                direction: cpe_core::ir::SortDir::Desc,
            }]
        );
        assert_eq!(
            resolve_sorts(Some("sort=date"), &config, &options, None),
            vec![options[0].sort()]
        );
    }

    /// Tier 1 still wins: a built-in token is parsed by `Sort::parse_wire`
    /// even when the list declares options.
    #[test]
    fn resolve_sorts_builtin_still_resolves_with_declared_options() {
        let config = name_asc_config_sorts();
        assert_eq!(
            resolve_sorts(Some("sort=id"), &config, &declared_order_options(), None),
            vec![cpe_core::ir::Sort {
                key: cpe_core::ir::SortKey::Id,
                direction: cpe_core::ir::SortDir::Asc,
            }]
        );
    }

    /// Tier 3: an undeclared token (and `default`, and an absent param) still
    /// falls back silently to the config sort — and a key declared by a
    /// DIFFERENT list (here: none passed) means nothing.
    #[test]
    fn resolve_sorts_unknown_token_falls_back_with_declared_options() {
        let config = name_asc_config_sorts();
        let options = declared_order_options();
        assert_eq!(resolve_sorts(Some("sort=bogus"), &config, &options, None), config);
        assert_eq!(resolve_sorts(Some("sort=default"), &config, &options, None), config);
        assert_eq!(resolve_sorts(None, &config, &options, None), config);
        assert_eq!(resolve_sorts(Some("sort=date"), &config, &[], None), config);
    }

    // ── search-bar query injection ─────────────────────────────────────────────

    #[test]
    fn zeta_search_query_narrows_list_and_sets_unfiltered_total() {
        let zeta = load_zeta_project();
        let page = zeta
            .config()
            .pages
            .iter()
            .find(|p| p.route == "/things")
            .expect("things page exists in zeta config");
        let lang = cpe_core::lang::resolve(&[], &zeta.config().site);
        let (components, status) = build_component_data(&zeta, page, &HashMap::new(), Some("q=rab"), &lang);
        assert_eq!(status, StatusCode::OK);
        let list_page = components
            .iter()
            .find_map(|c| match c {
                cpe_core::view_data::ComponentData::List(lp) => Some(lp),
                _ => None,
            })
            .expect("things page has a ResourceList component");
        assert_eq!(list_page.total, 1, "q=rab narrows to the single RabbIT resource");
        assert_eq!(
            list_page.unfiltered_total,
            Some(4),
            "unfiltered_total must be the config-wheres-only count (all 4 Things), even \
             though this page has no facet-panel — search-only narrowing still shows N of M"
        );
    }

    #[test]
    fn zeta_no_query_param_full_list_no_unfiltered_total() {
        let zeta = load_zeta_project();
        let page = zeta
            .config()
            .pages
            .iter()
            .find(|p| p.route == "/things")
            .expect("things page exists in zeta config");
        let lang = cpe_core::lang::resolve(&[], &zeta.config().site);
        let (components, status) = build_component_data(&zeta, page, &HashMap::new(), None, &lang);
        assert_eq!(status, StatusCode::OK);
        let list_page = components
            .iter()
            .find_map(|c| match c {
                cpe_core::view_data::ComponentData::List(lp) => Some(lp),
                _ => None,
            })
            .expect("things page has a ResourceList component");
        assert_eq!(list_page.total, 4, "no ?q= → full list of 4 Things");
        assert_eq!(
            list_page.unfiltered_total, None,
            "no query param at all → unfiltered_total stays None"
        );
    }

    #[test]
    fn zeta_empty_query_param_full_list_no_unfiltered_total() {
        let zeta = load_zeta_project();
        let page = zeta
            .config()
            .pages
            .iter()
            .find(|p| p.route == "/things")
            .expect("things page exists in zeta config");
        let lang = cpe_core::lang::resolve(&[], &zeta.config().site);
        let (components, status) = build_component_data(&zeta, page, &HashMap::new(), Some("q="), &lang);
        assert_eq!(status, StatusCode::OK);
        let list_page = components
            .iter()
            .find_map(|c| match c {
                cpe_core::view_data::ComponentData::List(lp) => Some(lp),
                _ => None,
            })
            .expect("things page has a ResourceList component");
        assert_eq!(list_page.total, 4, "?q= (empty value) → full list of 4 Things");
        assert_eq!(
            list_page.unfiltered_total, None,
            "empty ?q= → inactive search → unfiltered_total stays None"
        );
    }

    #[test]
    fn zeta_whitespace_only_query_full_list_no_unfiltered_total() {
        let zeta = load_zeta_project();
        let page = zeta
            .config()
            .pages
            .iter()
            .find(|p| p.route == "/things")
            .expect("things page exists in zeta config");
        let lang = cpe_core::lang::resolve(&[], &zeta.config().site);
        let (components, status) = build_component_data(&zeta, page, &HashMap::new(), Some("q=%20"), &lang);
        assert_eq!(status, StatusCode::OK, "whitespace-only q must not error");
        let list_page = components
            .iter()
            .find_map(|c| match c {
                cpe_core::view_data::ComponentData::List(lp) => Some(lp),
                _ => None,
            })
            .expect("things page has a ResourceList component");
        assert_eq!(list_page.total, 4, "whitespace-only ?q= → full list of 4 Things");
        assert_eq!(
            list_page.unfiltered_total, None,
            "whitespace-only ?q= is inactive → unfiltered_total stays None, no clause pushed"
        );
    }

    #[test]
    fn zeta_multi_word_query_percent_encoded_space_matches() {
        let zeta = load_zeta_project();
        let page = zeta
            .config()
            .pages
            .iter()
            .find(|p| p.route == "/things")
            .expect("things page exists in zeta config");
        let lang = cpe_core::lang::resolve(&[], &zeta.config().site);
        let (components, status) = build_component_data(&zeta, page, &HashMap::new(), Some("q=quantum%20cat"), &lang);
        assert_eq!(status, StatusCode::OK);
        let list_page = components
            .iter()
            .find_map(|c| match c {
                cpe_core::view_data::ComponentData::List(lp) => Some(lp),
                _ => None,
            })
            .expect("things page has a ResourceList component");
        assert_eq!(
            list_page.items.len(),
            1,
            "\"quantum%20cat\" must decode to \"quantum cat\" and match only Quantum Cat"
        );
        assert_eq!(list_page.items[0].id, "thing-02");
    }

    #[test]
    fn zeta_multi_word_query_plus_encoded_space_matches() {
        let zeta = load_zeta_project();
        let page = zeta
            .config()
            .pages
            .iter()
            .find(|p| p.route == "/things")
            .expect("things page exists in zeta config");
        let lang = cpe_core::lang::resolve(&[], &zeta.config().site);
        let (components, status) = build_component_data(&zeta, page, &HashMap::new(), Some("q=quantum+cat"), &lang);
        assert_eq!(status, StatusCode::OK);
        let list_page = components
            .iter()
            .find_map(|c| match c {
                cpe_core::view_data::ComponentData::List(lp) => Some(lp),
                _ => None,
            })
            .expect("things page has a ResourceList component");
        assert_eq!(
            list_page.items.len(),
            1,
            "\"quantum+cat\" must decode to \"quantum cat\" and match only Quantum Cat"
        );
        assert_eq!(list_page.items[0].id, "thing-02");
    }

    /// GET `/zeta/things?q=rab` → 200 + narrowed list content (full-page `?q=`
    /// narrowing end-to-end).
    #[tokio::test]
    async fn zeta_http_get_things_with_query_narrows_response_body() {
        let zeta = load_zeta_project();
        let router = build(
            &[zeta],
            &[],
            &AssetInventory::default(),
            crate::request::OriginConfig::fixed("http://localhost:8080"),
            &cpe_core::url::ROOT,
            &Arc::default(),
        );
        let response = router
            .oneshot(
                Request::builder()
                    .uri("/zeta/things?q=rab")
                    .body(Body::empty())
                    .expect("well-formed request"),
            )
            .await
            .expect("oneshot succeeds");
        assert_eq!(response.status(), StatusCode::OK);
        let body = String::from_utf8(
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("body readable")
                .into(),
        )
        .expect("UTF-8 body");
        assert!(
            body.contains("RabbIT"),
            "narrowed response must contain the matching resource's name, got: (truncated) {}",
            &body[..body.len().min(600)]
        );
        assert!(
            !body.contains("Quantum Cat"),
            "narrowed response must not contain a non-matching resource's name"
        );
        assert!(
            !body.contains("Looking Glass"),
            "narrowed response must not contain a non-matching resource's name"
        );
        assert!(
            !body.contains("Teapot"),
            "narrowed response must not contain a non-matching resource's name"
        );
    }

    async fn get_eta(uri: &str) -> (StatusCode, HeaderMap, String) {
        let router = build(
            &[load_eta_project()],
            &[],
            &AssetInventory::default(),
            crate::request::OriginConfig::fixed("http://localhost:8080"),
            &cpe_core::url::ROOT,
            &Arc::default(),
        );
        let request = Request::builder().uri(uri).body(Body::empty()).expect("well-formed request");
        let response = router.oneshot(request).await.expect("oneshot succeeds");
        let (status, headers) = (response.status(), response.headers().clone());
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body readable");
        (status, headers, String::from_utf8(bytes.into()).expect("UTF-8 body"))
    }

    async fn browse_fragment(uri: &str) -> String {
        let (status, headers, body) = get_eta(uri).await;
        assert_eq!(status, StatusCode::OK, "{uri}");
        assert!(headers[header::CONTENT_TYPE].to_str().unwrap().starts_with("text/event-stream"));
        body
    }

    fn between<'a>(body: &'a str, start: &str, end: &str) -> &'a str {
        let from = body.find(start).unwrap_or_else(|| panic!("{start} in {body}")) + start.len();
        &body[from..from + body[from..].find(end).unwrap_or_else(|| panic!("{end} in {body}"))]
    }

    fn main_of_page(body: &str) -> &str {
        between(body, r#"<main class="shell__main" id="main" tabindex="-1">"#, "</main>")
    }

    fn main_of_fragment(body: &str) -> &str {
        between(body, "data: elements ", "\n")
    }

    #[tokio::test]
    async fn browse_fragment_fills_main_then_the_header_then_resets_the_receipts() {
        let body = browse_fragment("/eta/widgets/_browse?q=rab").await;
        let events: Vec<&str> = body.split("\n\n").filter(|event| !event.trim().is_empty()).collect();
        assert_eq!(events.len(), 3, "{body}");
        assert!(
            events[0].contains("selector #main") && events[0].contains("mode inner"),
            "{body}"
        );
        assert!(
            events[1].contains(&format!("selector #{}", cpe_core::markup_contract::HEADER_CONTROLS_ID)),
            "{body}"
        );
        assert!(events[2].contains("copied: false, _dataCopied: ''"), "{body}");
    }

    #[tokio::test]
    async fn browse_fragment_shows_the_page_of_the_same_view() {
        for (page, query) in [
            ("/eta/widgets", ""),
            ("/eta/widgets", "q=&sort=default"),
            ("/eta/widgets", "q=widget&sort=name"),
            ("/eta/widgets", "lang=de&category=cat-a"),
            ("/eta/widgets", "q=nothing&category=no-such-value"),
            ("/eta/widgets/w1", ""),
            ("/eta/widgets/w1", "category=cat-a"),
        ] {
            let (status, _, full) = get_eta(&format!("{page}?{query}")).await;
            assert_eq!(status, StatusCode::OK, "{page}?{query}");
            let fragment = browse_fragment(&format!("{page}/_browse?datastar=%7B%7D&page=2&{query}")).await;
            assert_eq!(main_of_fragment(&fragment), main_of_page(&full), "{page}?{query}");
        }
    }

    #[tokio::test]
    async fn a_list_on_a_parameterised_page_keeps_its_scope_in_the_fragment() {
        let body = browse_fragment("/eta/widgets/w1/_browse?sort=name").await;
        let list = between(&body, r#"id="others""#, "</section>");
        assert!(list.contains("Teapot Widget") && !list.contains("Quantum Cat Widget"), "{list}");
        assert!(body.contains("RabbIT Widget"), "the record of the path: {body}");
    }

    #[tokio::test]
    async fn an_unknown_facet_value_counts_as_a_filter_in_the_count_and_the_message() {
        for uri in [
            "/eta/widgets?category=no-such-value",
            "/eta/widgets/_browse?category=no-such-value",
        ] {
            let (_, _, body) = get_eta(uri).await;
            assert!(body.contains("0 of 3"), "{uri}: {body}");
            assert!(body.contains("match these filters."), "{uri}: {body}");
        }
    }

    #[tokio::test]
    async fn search_and_facet_both_narrow_in_either_order() {
        for query in ["q=widget&category=cat-a&sort=name", "category=cat-a&sort=name&q=widget"] {
            let body = browse_fragment(&format!("/eta/widgets/_browse?{query}")).await;
            assert!(body.contains("2 of 3"), "{body}");
            assert!(body.contains("RabbIT Widget") && body.contains("Quantum Cat Widget"), "{body}");
            assert!(!body.contains("Teapot Widget"), "{body}");
            assert!(body.contains(r#"class="filterchip filterchip--query""#), "{body}");
            assert!(body.contains(r#"aria-label="Remove filter: Category A""#), "{body}");
        }
    }

    #[tokio::test]
    async fn a_facet_value_with_special_characters_selects_and_its_chip_removes_only_it() {
        for encoded in ["a%26b%3Dc%2Bd+%C3%A9", "a%26b%3Dc%2Bd%20%C3%A9"] {
            let query = format!("category={encoded}&category=cat-a&q=teapot");
            for uri in [format!("/eta/widgets?{query}"), format!("/eta/widgets/_browse?{query}")] {
                let (status, _, body) = get_eta(&uri).await;
                assert_eq!(status, StatusCode::OK);
                assert!(body.contains("1 of 3") && body.contains("Teapot Widget"), "{body}");
                assert!(
                    body.contains(
                        r#"href="/eta/widgets?category=cat-a&amp;q=teapot" rel="nofollow" aria-label="Remove filter: Category B""#
                    ),
                    "{body}"
                );
            }
        }
    }

    #[tokio::test]
    async fn the_header_links_keep_the_filters_of_a_fragment() {
        let body = browse_fragment("/eta/widgets/_browse?category=cat-a&q=rab&sort=default").await;
        let header = body.split("\n\n").nth(1).expect("the header event");
        for parameter in ["lang=de", "appearance=dark"] {
            let link = header
                .split("href=\"")
                .filter_map(|rest| rest.split('"').next())
                .find(|href| href.contains(parameter))
                .unwrap_or_else(|| panic!("{parameter}: {header}"));
            assert!(
                link.starts_with("/eta/widgets?") && link.contains("category=cat-a") && link.contains("q=rab"),
                "{link}"
            );
        }
    }

    #[tokio::test]
    async fn an_unfiltered_page_links_to_no_facet_and_no_search() {
        for uri in ["/eta/widgets", "/eta/widgets/w1"] {
            let (_, _, body) = get_eta(uri).await;
            for href in body.split("href=\"").skip(1).filter_map(|rest| rest.split('"').next()) {
                assert!(!href.contains("category=") && !href.contains("q="), "{uri}: {href}");
            }
        }
    }

    fn view_links(body: &str) -> Vec<&str> {
        main_of_page(body)
            .split("<a ")
            .skip(1)
            .map(|rest| &rest[..rest.find('>').expect("a tag ends")])
            .filter(|tag| {
                [
                    "pager__",
                    "viewtoggle__opt",
                    "filterchip",
                    "filterbar__clear",
                    "facet-group__clear",
                    "search-empty__act",
                ]
                .iter()
                .any(|class| tag.contains(class))
            })
            .collect()
    }

    const ROBOTS_META: &str = r#"<meta name="robots" content="noindex, nofollow">"#;

    #[tokio::test]
    async fn a_narrowed_page_tells_crawlers_to_leave_it_alone() {
        for query in [
            "category=cat-a",
            "category=a%26b%3Dc%2Bd+%C3%A9",
            "category=no-such-value",
            "q=widget",
            "q=no-match",
            "q=widget&category=cat-a&sort=name",
        ] {
            let (_, _, body) = get_eta(&format!("/eta/widgets?{query}")).await;
            assert!(body.contains(ROBOTS_META), "{query}");
            for link in view_links(&body) {
                assert!(link.contains(r#"rel="nofollow""#), "{query}: {link}");
            }
            if !query.contains("no-such-value") {
                assert!(!view_links(&body).is_empty(), "{query}");
            }
        }
    }

    #[tokio::test]
    async fn a_page_that_is_not_narrowed_stays_open_to_crawlers() {
        for query in [
            "",
            "sort=name",
            "page=2",
            "view=grid",
            "q=",
            "q=&category=&sort=default",
            "other=1",
        ] {
            let (status, _, body) = get_eta(&format!("/eta/widgets?{query}")).await;
            assert_eq!(status, StatusCode::OK, "{query}");
            assert!(!body.contains(r#"name="robots""#), "{query}");
            assert!(!view_links(&body).is_empty(), "{query}: the pager");
            assert!(!body.contains(r#"rel="nofollow""#), "{query}");
        }
    }

    #[tokio::test]
    async fn a_submitted_form_with_empty_fields_is_the_unnarrowed_page() {
        let (status, _, body) = get_eta("/eta/widgets?q=&sort=default&category=").await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("3 widgets") || body.contains("3 Widget"), "{body}");
        assert!(!body.contains("href=\"/eta/widgets?q="), "{body}");
        assert!(!body.contains("filterchip"), "{body}");
    }

    #[tokio::test]
    async fn an_out_of_range_page_beside_empty_fields_redirects_once() {
        let (status, headers, _) = get_eta("/eta/widgets?q=&page=99").await;
        assert!(status.is_redirection(), "{status}");
        let (status, _, _) = get_eta(headers[header::LOCATION].to_str().unwrap()).await;
        assert_eq!(status, StatusCode::OK);
    }

    #[tokio::test]
    async fn browse_fragment_of_a_missing_record_is_still_answered_with_200() {
        let (status, _, page) = get_eta("/eta/widgets/none?sort=name").await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        let fragment = browse_fragment("/eta/widgets/none/_browse?sort=name").await;
        let missing = main_of_fragment(&fragment);
        assert_eq!(missing, main_of_page(&page));
        assert!(missing.contains("404 — not found"), "{missing}");
    }

    #[tokio::test]
    async fn a_list_on_the_home_page_has_its_fragment_under_the_projects_path() {
        let config_src = r#"
site {
    title "Home List"
    languages "en" "de"
}
page id="home" route="/" {
    resource-list id="things" class="Thing"
}
"#;
        let data_sql = "INSERT INTO resources (id, class) VALUES ('T_1', 'Thing');";
        let ctx = cpe_core::validate::context::ValidationContext {
            project_id: "home-list",
            reserved_ids: &["_static"],
            narrative_files: &[],
            narrative_files_complete: false,
            asset_files: &[],
        };
        let project = Arc::new(cpe_web::project::Project::load(&ctx, config_src, data_sql, &[]).expect("loads"));
        let router = build(
            &[project],
            &[],
            &AssetInventory::default(),
            crate::request::OriginConfig::fixed("http://localhost:8080"),
            &cpe_core::url::ROOT,
            &Arc::default(),
        );
        for uri in ["/home-list/", "/home-list/_browse?sort=name"] {
            let request = Request::builder().uri(uri).body(Body::empty()).unwrap();
            let response = router.clone().oneshot(request).await.expect("oneshot succeeds");
            assert_eq!(response.status(), StatusCode::OK, "{uri}");
            let bytes = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
            let body = String::from_utf8(bytes.into()).unwrap();
            assert!(body.contains("@get('/home-list/_browse', {contentType: 'form'})"), "{body}");
            assert!(body.contains(r#"action="/home-list/""#), "{body}");
        }
    }

    // --- Parameterised compound-viewer pages: real-navigation paging ---

    /// A minimal equivalent of `cpe-web`'s `tests/projects/good-compound-viewer-param/`
    /// (that fixture has no `compound_parts` rows, so it cannot answer for a
    /// *known* id): two parameterised pages with a `$id`-sourced
    /// `compound-viewer` —
    /// - `/story/:id` — compound-only (no `resource-detail`);
    /// - `/books/:id` — `resource-detail id="$id"` beside the compound-viewer (the Incunabula
    ///   `/books/:id` reader shape);
    ///
    /// plus one static page with NO `CompoundViewer` at all (`/plain`) —
    /// the `_compound` route-existence negative case.
    fn load_param_compound_project() -> Arc<cpe_web::project::Project> {
        let config_src = r#"
site {
    title "Param Compound"
    languages "de" "en"
}

page id="story" route="/story/:id" {
    compound-viewer source="$id" layout="contents" index="rail"
}

page id="book" route="/books/:id" {
    resource-detail id="$id" title-property="name"
    compound-viewer source="$id" layout="contents" index="rail"
}

page id="plain" route="/plain" {
    narrative file="plain.md"
}
"#;
        let data_sql = "\
INSERT INTO resources (id, class) VALUES ('ST_001', 'Story');
INSERT INTO resources (id, class) VALUES ('SCH_001', 'StoryChapter');
INSERT INTO resources (id, class) VALUES ('SCH_002', 'StoryChapter');
INSERT INTO compound_parts (parent_id, child_id, seq) VALUES ('ST_001', 'SCH_001', 0);
INSERT INTO compound_parts (parent_id, child_id, seq) VALUES ('ST_001', 'SCH_002', 1);
INSERT INTO properties (resource_id, name, seq, value_type, value_text) VALUES ('ST_001', 'name', 0, 'text', 'Alice''s Story');
";
        let ctx = cpe_core::validate::context::ValidationContext {
            project_id: "param-compound",
            reserved_ids: &["_static"],
            narrative_files: &[],
            narrative_files_complete: false,
            asset_files: &[],
        };
        Arc::new(
            cpe_web::project::Project::load(&ctx, config_src, data_sql, &[]).expect("param-compound project loads"),
        )
    }

    /// GET `uri` against a router over the param-compound project; returns
    /// (status, content-type, body).
    async fn get_param_compound(uri: &str) -> (StatusCode, String, String) {
        let router = build(
            &[load_param_compound_project()],
            &[],
            &AssetInventory::default(),
            crate::request::OriginConfig::fixed("http://localhost:8080"),
            &cpe_core::url::ROOT,
            &Arc::default(),
        );
        let response = router
            .oneshot(Request::builder().uri(uri).body(Body::empty()).expect("well-formed request"))
            .await
            .expect("oneshot succeeds");
        let status = response.status();
        let content_type = response
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_owned();
        let body = String::from_utf8(
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("body readable")
                .into(),
        )
        .expect("UTF-8 body");
        (status, content_type, body)
    }

    // --- Incoming links ---

    /// A synthetic strip/page/book bag: `b1`/`b2` BorderStrips (only `b1` is
    /// linked to), Pages `p1`/`p2` that are members of Book `bk1`, and a
    /// `/books/:id` reader page so rung 2 (member inside its parent's reader)
    /// resolves. Page has no detail binding of its own.
    fn load_incoming_project() -> Arc<cpe_web::project::Project> {
        let config_src = r#"
site {
    title "Incoming"
    languages "de" "en"
    chrome {
        string "pages-using" {
            de "Verwendet auf"
            en "Used on"
        }
    }
}

page id="book" route="/books/:id" {
    resource-detail id="$id" class="Book"
    compound-viewer source="$id" layout="contents" index="rail"
}

page id="strip" route="/strips/:id" {
    resource-detail id="$id" class="BorderStrip" {
        incoming-links label="pages-using" class="Page" "strip-left" "strip-right" order="compound-seq"
    }
}

page id="strip-limited" route="/strips-limited/:id" {
    resource-detail id="$id" {
        incoming-links label="pages-using" class="Page" "strip-left" "strip-right" order="compound-seq" limit=1
    }
}
"#;
        let data_sql = "\
INSERT INTO resources (id, class) VALUES ('b1', 'BorderStrip');
INSERT INTO resources (id, class) VALUES ('b2', 'BorderStrip');
INSERT INTO resources (id, class) VALUES ('bk1', 'Book');
INSERT INTO resources (id, class) VALUES ('p1', 'Page');
INSERT INTO resources (id, class) VALUES ('p2', 'Page');
INSERT INTO properties (resource_id, name, seq, value_type, value_text) VALUES ('b1', 'name', 0, 'text', 'Strip one');
INSERT INTO properties (resource_id, name, seq, value_type, value_text) VALUES ('b2', 'name', 0, 'text', 'Strip two');
INSERT INTO properties (resource_id, name, seq, value_type, value_text) VALUES ('bk1', 'name', 0, 'text', 'Book one');
INSERT INTO properties (resource_id, name, seq, value_type, value_text) VALUES ('p1', 'name', 0, 'text', 'a1r');
INSERT INTO properties (resource_id, name, seq, value_type, value_text) VALUES ('p2', 'name', 0, 'text', 'a1v');
INSERT INTO properties (resource_id, name, seq, value_type, target_id) VALUES ('p1', 'strip-left', 0, 'link', 'b1');
INSERT INTO properties (resource_id, name, seq, value_type, target_id) VALUES ('p2', 'strip-right', 0, 'link', 'b1');
INSERT INTO compound_parts (parent_id, child_id, seq) VALUES ('bk1', 'p1', 0);
INSERT INTO compound_parts (parent_id, child_id, seq) VALUES ('bk1', 'p2', 1);
";
        let ctx = cpe_core::validate::context::ValidationContext {
            project_id: "incoming",
            reserved_ids: &["_static"],
            narrative_files: &[],
            narrative_files_complete: false,
            asset_files: &[],
        };
        Arc::new(cpe_web::project::Project::load(&ctx, config_src, data_sql, &[]).expect("incoming project loads"))
    }

    async fn get_incoming(uri: &str) -> (StatusCode, String) {
        let router = build(
            &[load_incoming_project()],
            &[],
            &AssetInventory::default(),
            crate::request::OriginConfig::fixed("http://localhost:8080"),
            &cpe_core::url::ROOT,
            &Arc::default(),
        );
        let response = router
            .oneshot(Request::builder().uri(uri).body(Body::empty()).expect("well-formed request"))
            .await
            .expect("oneshot succeeds");
        let status = response.status();
        let body = String::from_utf8(
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("body readable")
                .into(),
        )
        .expect("UTF-8 body");
        (status, body)
    }

    #[test]
    fn resolve_incoming_links_fetches_rows_for_the_pages_spec() {
        let project = load_incoming_project();
        let page = project.config().pages.iter().find(|p| p.id == "strip").expect("strip page");
        let lang = cpe_core::lang::resolve(&["en".to_owned()], &project.config().site);
        let resource = project.get_resource("b1", &lang).expect("query ok").expect("b1 exists");
        let components = [cpe_core::view_data::ComponentData::Detail(Some(resource))];
        let rows = resolve_incoming_links(&project, page, &components, &lang).expect("Some");
        let ids: Vec<&str> = rows.rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, ["p1", "p2"], "compound-seq order");

        // A page whose resource-detail declares no incoming-links ⇒ None.
        let book = project.config().pages.iter().find(|p| p.id == "book").expect("book page");
        assert!(resolve_incoming_links(&project, book, &components, &lang).is_none());
        // No resolved resource ⇒ None.
        assert!(
            resolve_incoming_links(&project, page, &[cpe_core::view_data::ComponentData::Detail(None)], &lang)
                .is_none()
        );
    }

    #[test]
    fn resolve_incoming_links_honours_small_limit() {
        // A spec whose `limit` is smaller than its full match count.
        let project = load_incoming_project();
        let page = project
            .config()
            .pages
            .iter()
            .find(|p| p.id == "strip-limited")
            .expect("strip-limited page");
        let lang = cpe_core::lang::resolve(&["en".to_owned()], &project.config().site);
        let resource = project.get_resource("b1", &lang).expect("query ok").expect("b1 exists");
        let components = [cpe_core::view_data::ComponentData::Detail(Some(resource))];
        let result = resolve_incoming_links(&project, page, &components, &lang).expect("Some");
        assert_eq!(result.rows.len(), 1, "capped to limit=1");
        assert_eq!(result.total, 2, "uncapped total is still 2");
        assert_eq!(result.rows[0].id, "p1", "compound-seq order, first row");
    }

    #[tokio::test]
    async fn strip_page_renders_incoming_rows_into_the_parents_reader() {
        let (status, body) = get_incoming("/incoming/strips/b1?img=2").await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains(r#"<span class="pgroup__title">Verwendet auf</span>"#), "{body}");
        assert!(
            body.contains(r#"href="/incoming/books/bk1?page=p1"><span class="ref">a1r</span></a>"#),
            "rung 2, the strip page's `img=` not carried over: {body}"
        );
        assert!(
            body.contains(r#"href="/incoming/books/bk1?page=p2"><span class="ref">a1v</span></a>"#),
            "{body}"
        );
    }

    #[tokio::test]
    async fn strip_nothing_links_to_renders_the_empty_sentence() {
        let (status, body) = get_incoming("/incoming/strips/b2").await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains(r#"<span class="pgroup__title">Verwendet auf</span>"#), "{body}");
        assert!(body.contains("Nichts verweist hierher."), "{body}");
    }

    /// The markup of the first element opening with `open` up to its first
    /// `close` — scopes a "no `data-on`" assertion to one element.
    fn element<'o>(body: &'o str, open: &str, close: &str) -> &'o str {
        let start = body.find(open).unwrap_or_else(|| panic!("`{open}` missing, got: {body}"));
        let end = body[start..]
            .find(close)
            .unwrap_or_else(|| panic!("`{close}` after `{open}` missing, got: {body}"));
        &body[start..start + end + close.len()]
    }

    #[tokio::test]
    async fn a_reader_page_keeps_an_unrelated_pair_as_written() {
        let (status, _, body) =
            get_param_compound("/param-compound/books/ST_001?page=SCH_002&x=$expand@get(1)&y=2").await;
        assert_eq!(status, StatusCode::OK);
        let rail = element(&body, "<nav class=\"cv-toc__contents\"", "</nav>");
        assert!(rail.contains("&amp;x=$expand@get(1)&amp;y=2\""), "{rail}");
    }

    #[test]
    fn only_a_page_with_a_browse_form_reads_a_normalised_query() {
        let raw = Some("x=$expand@get(1)&q=&datastar=1");
        let project = load_eta_project();
        let page = |form: bool| {
            let pages = &project.config().pages;
            pages.iter().find(|page| has_browse_form(page) == form).expect("such a page")
        };
        assert_eq!(page_query(page(false), raw).as_deref(), raw);
        assert_eq!(page_query(page(true), raw).as_deref(), Some("x=%24expand%40get%281%29"));
    }

    /// Member paging on a parameterised reader is a real page load AND
    /// progressively enhanced: `?page=<id>` and the legacy `?member=N` both
    /// land on the same member of a full page, and every
    /// active pager step / rail link ALSO carries `data-on:click__prevent`.
    #[tokio::test]
    async fn param_compound_paging_is_real_navigation() {
        for base in ["/param-compound/story/ST_001", "/param-compound/books/ST_001"] {
            for query in ["?page=SCH_002", "?member=2"] {
                let uri = format!("{base}{query}");
                let (status, content_type, body) = get_param_compound(&uri).await;
                assert_eq!(status, StatusCode::OK, "{uri} must answer 200");
                assert!(
                    content_type.contains("text/html"),
                    "{uri} is a full page, got content-type {content_type}"
                );
                let pager = element(&body, "<nav class=\"pg\"", "</nav>");
                assert!(
                    pager.contains(">2 / 2</span>"),
                    "{uri} must land on member 2 of 2, got: {pager}"
                );
                let rail = element(&body, "<nav class=\"cv-toc__contents\"", "</nav>");
                assert!(
                    rail.contains(&format!("href=\"{base}?page=SCH_002\"")) && rail.contains("aria-current=\"page\""),
                    "{uri}: SCH_002 is the current rail entry, got: {rail}"
                );
                // Every active pager step / rail link ALSO carries
                // `data-on:click__prevent` (the `_compound` fragment swap,
                // progressively enhancing the same plain `href` this test
                // already asserts above), unlike an inert boundary span.
                for (name, el) in [("pager", &pager), ("rail", &rail)] {
                    assert!(
                        el.contains("data-on:click__prevent=\"@get('"),
                        "{uri}: the {name}'s active links must carry the fragment-swap @get, got: {el}"
                    );
                }
            }
        }
    }

    /// The `_compound` fragment endpoint: on both parameterised page shapes
    /// it answers a real SSE stream (not the router fallback), with an event
    /// patching `#compound-viewer`.
    #[tokio::test]
    async fn param_compound_fragment_route_exists() {
        for uri in [
            "/param-compound/story/ST_001/_compound?page=SCH_002",
            "/param-compound/books/ST_001/_compound?page=SCH_002",
        ] {
            let (status, content_type, body) = get_param_compound(uri).await;
            assert_eq!(status, StatusCode::OK, "{uri} must answer 200, got: {body}");
            assert!(
                content_type.contains("text/event-stream"),
                "{uri} must answer SSE, got content-type {content_type}"
            );
            assert!(
                body.contains("selector #compound-viewer"),
                "{uri} must patch #compound-viewer, got: {body}"
            );
        }
    }

    /// The route-existence NEGATIVE case: a page with no `CompoundViewer`
    /// component never gets a `_compound` route registered at all, so it 404s
    /// gracefully through the router fallback — not an SSE stream, not a panic.
    #[tokio::test]
    async fn compound_fragment_route_absent_for_page_without_compound_viewer() {
        let (status, content_type, _body) = get_param_compound("/param-compound/plain/_compound").await;
        assert_eq!(status, StatusCode::NOT_FOUND, "must 404 gracefully");
        assert!(
            !content_type.contains("text/event-stream"),
            "must not answer SSE, got content-type {content_type}"
        );
    }

    #[tokio::test]
    async fn param_compound_fragment_resolves_real_route_param_id() {
        let (status, _content_type, body) =
            get_param_compound("/param-compound/books/ST_001/_compound?page=SCH_002").await;
        assert_eq!(status, StatusCode::OK, "got body: {body}");
        assert!(
            body.contains("SCH_002"),
            "the fragment must resolve $id=ST_001's compound member SCH_002 \
             (route-param Path extraction, Step 1), got: {body}"
        );
        assert!(
            body.contains(">2 / 2<") || body.contains("2 / 2"),
            "must land on member 2 of 2, got: {body}"
        );
    }

    // --- The `_compound` fragment's events ---

    /// The morph contract (mirroring DPE's
    /// `morph_contract_project_tabs_open_tag_identical`-style test): the
    /// `_compound` fragment's `#compound-viewer` markup must open with the
    /// byte-identical tag `render_page`'s own CompoundViewer render produces
    /// for the same page/state — both paths go through the SAME
    /// `render_compound_fragment`/`render_component` call internally, so this
    /// guards against drift between the two.
    #[tokio::test]
    async fn compound_fragment_viewer_open_tag_matches_full_page_render() {
        let (full_status, _ct, full_body) = get_param_compound("/param-compound/books/ST_001?page=SCH_002").await;
        assert_eq!(full_status, StatusCode::OK);
        let (frag_status, _ct2, frag_body) =
            get_param_compound("/param-compound/books/ST_001/_compound?page=SCH_002").await;
        assert_eq!(frag_status, StatusCode::OK);

        fn open_tag(body: &str) -> &str {
            let id_pos = body.find(" id=\"compound-viewer\"").expect("compound-viewer id present");
            let start = body[..id_pos].rfind('<').expect("tag start");
            let end = body[start..].find('>').expect("tag end") + start + 1;
            &body[start..end]
        }

        assert_eq!(
            open_tag(&full_body),
            open_tag(&frag_body),
            "full-page and fragment #compound-viewer open tags must be \
             byte-identical (PRD I3), full:\n{full_body}\nfragment:\n{frag_body}"
        );
    }

    /// A `layout="pages"` compound-viewer fixture — the param-compound
    /// project above is `layout="contents"` throughout, which cannot cover
    /// the viewer-signal `PatchSignals` reset (pages-layout only).
    fn load_pages_compound_project() -> Arc<cpe_web::project::Project> {
        let config_src = r#"
site {
    title "Pages Compound"
    languages "de" "en"
}

page id="story" route="/story/:id" {
    compound-viewer source="$id" layout="pages" index="none" media="scan"
}
"#;
        let data_sql = "\
INSERT INTO resources (id, class) VALUES ('ST_001', 'Story');
INSERT INTO resources (id, class) VALUES ('SCH_001', 'StoryChapter');
INSERT INTO resources (id, class) VALUES ('SCH_002', 'StoryChapter');
INSERT INTO resources (id, class) VALUES ('IMG_001', 'Image');
INSERT INTO resources (id, class) VALUES ('IMG_002', 'Image');
INSERT INTO compound_parts (parent_id, child_id, seq) VALUES ('ST_001', 'SCH_001', 0);
INSERT INTO compound_parts (parent_id, child_id, seq) VALUES ('ST_001', 'SCH_002', 1);
INSERT INTO properties (resource_id, name, seq, value_type, target_id) VALUES ('SCH_001', 'scan', 0, 'link', 'IMG_001');
INSERT INTO properties (resource_id, name, seq, value_type, target_id) VALUES ('SCH_002', 'scan', 0, 'link', 'IMG_002');
INSERT INTO representations (resource_id, kind, uri, width, height, seq) VALUES ('IMG_001', 'image', 'https://iiif.example.org/IMG_001/full/max/0/default.jpg', 1000, 1200, 0);
INSERT INTO representations (resource_id, kind, uri, width, height, seq) VALUES ('IMG_002', 'image', 'https://iiif.example.org/IMG_002/full/max/0/default.jpg', 1000, 1200, 0);
";
        let ctx = cpe_core::validate::context::ValidationContext {
            project_id: "pages-compound",
            reserved_ids: &["_static"],
            narrative_files: &[],
            narrative_files_complete: false,
            asset_files: &[],
        };
        Arc::new(
            cpe_web::project::Project::load(&ctx, config_src, data_sql, &[]).expect("pages-compound project loads"),
        )
    }

    /// GET `uri` against a router over the pages-compound project; returns
    /// (status, body). The handler is reached only by a forward click, so
    /// there is nothing to vary per request beyond the URI.
    async fn get_pages_compound(uri: &str) -> (StatusCode, String) {
        let router = build(
            &[load_pages_compound_project()],
            &[],
            &AssetInventory::default(),
            crate::request::OriginConfig::fixed("http://localhost:8080"),
            &cpe_core::url::ROOT,
            &Arc::default(),
        );
        let response = router
            .oneshot(Request::builder().uri(uri).body(Body::empty()).expect("well-formed request"))
            .await
            .expect("oneshot succeeds");
        let status = response.status();
        let body = String::from_utf8(
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("body readable")
                .into(),
        )
        .expect("UTF-8 body");
        (status, body)
    }

    /// SSE event count and shape, `layout="contents"`:
    /// viewer `PatchElements`, crumb `PatchElements`, `#header-controls`
    /// `PatchElements` (sent even with no crumb) — the compound-only
    /// `/story/:id` fixture page has no sibling `ResourceDetail`/
    /// `ResourceList`/`Narrative`, so `render_compound_fragment` returns no
    /// crumb here; the param-compound project's `/books/:id` page (used in
    /// the other tests in this section) DOES pair a `resource-detail`, so
    /// its crumb patch is exercised there. No viewer-signal `PatchSignals`
    /// (contents layout has no viewer unit) — only the `$copied` reset — then
    /// the `ExecuteScript`.
    #[tokio::test]
    async fn compound_fragment_sse_shape_contents_layout() {
        let (status, _ct, body) = get_param_compound("/param-compound/story/ST_001/_compound?page=SCH_002").await;
        assert_eq!(status, StatusCode::OK, "got body: {body}");
        assert_eq!(
            body.matches("selector #compound-viewer").count(),
            1,
            "exactly one viewer PatchElements, got: {body}"
        );
        assert_eq!(
            body.matches("selector #header-controls").count(),
            1,
            "the header controls are patched even without a crumb, got: {body}"
        );
        assert_eq!(
            body.matches("event: datastar-patch-signals").count(),
            1,
            "contents layout: 1 PatchSignals ($copied reset only — no \
             viewer-signal reset, no currentPageQuery signal any more), got: {body}"
        );
        assert!(
            !body.contains("currentPageQuery"),
            "Option B retired the currentPageQuery signal entirely, got: {body}"
        );
        assert!(
            body.contains("selector body"),
            "the ExecuteScript event must target body (its own selector), got: {body}"
        );
    }

    /// SSE event count and shape, `layout="pages"`: the SAME
    /// shape as the contents-layout case (`#header-controls` included),
    /// PLUS one extra `PatchSignals` event resetting the `<image-viewer>` unit's page-global
    /// signals — 2 `PatchSignals` total ($copied + the viewer reset).
    #[tokio::test]
    async fn compound_fragment_sse_shape_pages_layout() {
        let (status, body) = get_pages_compound("/pages-compound/story/ST_001/_compound?page=SCH_002").await;
        assert_eq!(status, StatusCode::OK, "got body: {body}");
        assert_eq!(
            body.matches("selector #compound-viewer").count(),
            1,
            "exactly one viewer PatchElements, got: {body}"
        );
        assert_eq!(
            body.matches("selector #header-controls").count(),
            1,
            "exactly one header-controls PatchElements, got: {body}"
        );
        assert_eq!(
            body.matches("event: datastar-patch-signals").count(),
            2,
            "pages layout: 2 PatchSignals ($copied reset + the Step 3a \
             viewer-signal reset — no currentPageQuery signal any more), got: {body}"
        );
        assert!(
            body.contains("rail: 'closed'") && body.contains("atHome: true"),
            "the viewer-signal reset must cover BOTH the .rv-level and \
             .rv__canvas-level signal groups, got: {body}"
        );
        assert!(
            !body.contains("currentPageQuery"),
            "Option B retired the currentPageQuery signal entirely, got: {body}"
        );
        assert!(
            body.contains("selector body"),
            "the ExecuteScript event must target body (its own selector), got: {body}"
        );
        assert!(
            !body.contains("cv-annotations"),
            "a reader without annotations= patches no register target, got: {body}"
        );
    }

    /// A book composition whose `pages` reader has `annotations=#true`; only
    /// `SCH_002` carries an annotation.
    fn load_annotated_book_project() -> Arc<cpe_web::project::Project> {
        let config_src = r#"
site {
    title "Annotated Book"
    languages "de" "en"
}

page id="book" route="/books/:id" {
    resource-detail id="$id" title-property="name"
    compound-viewer source="$id" layout="pages" index="none" media="scan" annotations=#true
}
"#;
        let data_sql = "\
INSERT INTO resources (id, class) VALUES ('ST_001', 'Story');
INSERT INTO resources (id, class) VALUES ('SCH_001', 'StoryChapter');
INSERT INTO resources (id, class) VALUES ('SCH_002', 'StoryChapter');
INSERT INTO resources (id, class) VALUES ('IMG_001', 'Image');
INSERT INTO resources (id, class) VALUES ('IMG_002', 'Image');
INSERT INTO compound_parts (parent_id, child_id, seq) VALUES ('ST_001', 'SCH_001', 0);
INSERT INTO compound_parts (parent_id, child_id, seq) VALUES ('ST_001', 'SCH_002', 1);
INSERT INTO properties (resource_id, name, seq, value_type, value_text) VALUES ('ST_001', 'name', 0, 'text', 'Book');
INSERT INTO properties (resource_id, name, seq, value_type, target_id) VALUES ('SCH_001', 'scan', 0, 'link', 'IMG_001');
INSERT INTO properties (resource_id, name, seq, value_type, target_id) VALUES ('SCH_002', 'scan', 0, 'link', 'IMG_002');
INSERT INTO representations (resource_id, kind, uri, width, height, seq) VALUES ('IMG_001', 'image', 'https://iiif.example.org/IMG_001/full/max/0/default.jpg', 1000, 1200, 0);
INSERT INTO representations (resource_id, kind, uri, width, height, seq) VALUES ('IMG_002', 'image', 'https://iiif.example.org/IMG_002/full/max/0/default.jpg', 1000, 1200, 0);
INSERT INTO annotations (id, resource_id, shape, x, y, w, h, color) VALUES ('A1', 'SCH_002', 'rectangle', 0.1, 0.1, 0.2, 0.2, '#ff3333');
";
        let ctx = cpe_core::validate::context::ValidationContext {
            project_id: "annotated-book",
            reserved_ids: &["_static"],
            narrative_files: &[],
            narrative_files_complete: false,
            asset_files: &[],
        };
        Arc::new(
            cpe_web::project::Project::load(&ctx, config_src, data_sql, &[]).expect("annotated-book project loads"),
        )
    }

    async fn get_annotated_book(uri: &str) -> (StatusCode, String) {
        let router = build(
            &[load_annotated_book_project()],
            &[],
            &AssetInventory::default(),
            crate::request::OriginConfig::fixed("http://localhost:8080"),
            &cpe_core::url::ROOT,
            &Arc::default(),
        );
        let response = router
            .oneshot(Request::builder().uri(uri).body(Body::empty()).expect("well-formed request"))
            .await
            .expect("oneshot succeeds");
        let status = response.status();
        let body = String::from_utf8(
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("body readable")
                .into(),
        )
        .expect("UTF-8 body");
        (status, body)
    }

    /// An annotated reader's swap patches the register target once, after
    /// the viewer and the crumb and before every signal reset and the script.
    #[tokio::test]
    async fn compound_fragment_patches_the_annotation_register() {
        let (status, body) = get_annotated_book("/annotated-book/books/ST_001/_compound?page=SCH_002").await;
        assert_eq!(status, StatusCode::OK, "got body: {body}");
        assert_eq!(body.matches("selector #cv-annotations").count(), 1, "{body}");
        assert!(body.contains(r#"id="annotation-A1""#), "{body}");
        let at = |needle: &str| body.find(needle).unwrap_or_else(|| panic!("{needle}: {body}"));
        let register = at("selector #cv-annotations");
        assert!(at("selector #compound-viewer") < register, "{body}");
        assert!(at("selector #crumb-") < register, "{body}");
        assert!(register < at("event: datastar-patch-signals"), "{body}");
        assert!(register < at("selector body"), "{body}");
    }

    /// The header controls are patched after the viewer and the crumb and
    /// before the register, so every DOM patch lands before the signal resets.
    #[tokio::test]
    async fn compound_fragment_patches_the_header_controls_between_crumb_and_register() {
        let (status, body) = get_annotated_book("/annotated-book/books/ST_001/_compound?page=SCH_002").await;
        assert_eq!(status, StatusCode::OK, "got body: {body}");
        let at = |needle: &str| body.find(needle).unwrap_or_else(|| panic!("{needle}: {body}"));
        let header = at("selector #header-controls");
        assert!(at("selector #compound-viewer") < header, "{body}");
        assert!(at("selector #crumb-") < header, "{body}");
        assert!(header < at("selector #cv-annotations"), "{body}");
    }

    /// An annotated reader's swap resets hover, pin, arrival and the arrival
    /// note in their own `PatchSignals`, after the register patch, and never
    /// the toggle.
    #[tokio::test]
    async fn compound_fragment_resets_annotation_signals_but_not_the_toggle() {
        for uri in [
            "/annotated-book/books/ST_001/_compound?page=SCH_002",
            "/annotated-book/books/ST_001/_compound?page=SCH_001",
        ] {
            let (status, body) = get_annotated_book(uri).await;
            assert_eq!(status, StatusCode::OK, "got body: {body}");
            let reset = cpe_components::component::annotation::annotation_reset_signals_json();
            assert_eq!(reset, "{_annoHover: '', _annoPin: '', _annoArrive: '', _annoNote: ''}");
            assert_eq!(body.matches(reset.as_str()).count(), 1, "{body}");
            let register = body.find("selector #cv-annotations").expect("register patch");
            let at = body.find(reset.as_str()).expect("annotation reset");
            assert!(register < at, "{body}");
            // The patched markup reads `$_annoShow`; no signal patch writes it.
            assert!(
                body.split("event: ")
                    .filter(|e| e.starts_with("datastar-patch-signals"))
                    .all(|e| !e.contains("_annoShow")),
                "the toggle is never reset: {body}"
            );
        }
    }

    /// A page of an annotated reader without a register still patches the
    /// target, empty, so the previous page's register never lingers.
    #[tokio::test]
    async fn compound_fragment_patches_the_empty_register_target() {
        let (status, body) = get_annotated_book("/annotated-book/books/ST_001/_compound?page=SCH_001").await;
        assert_eq!(status, StatusCode::OK, "got body: {body}");
        assert_eq!(body.matches("selector #cv-annotations").count(), 1, "{body}");
        assert!(body.contains(r#"<div id="cv-annotations"></div>"#), "{body}");
    }

    /// A forward click always emits `history.pushState` and the paired
    /// `window.__cpeReaderUrl` update — never `replaceState` (Back/Forward is
    /// a real page load, see `cpe_components::component::compound_viewer`'s
    /// `data-on:popstate__window` doc comment).
    #[tokio::test]
    async fn compound_fragment_execute_script_pushes_state_on_forward_click() {
        let (status, body) = get_pages_compound("/pages-compound/story/ST_001/_compound?page=SCH_002").await;
        assert_eq!(status, StatusCode::OK, "got body: {body}");
        assert!(
            body.contains("history.pushState(null, '', '"),
            "a forward click must pushState, got: {body}"
        );
        assert!(
            !body.contains("replaceState"),
            "replaceState no longer exists anywhere (Option B), got: {body}"
        );
        assert!(
            body.contains("window.__cpeReaderUrl = '"),
            "the pushState script must also update window.__cpeReaderUrl, \
             the popstate listener's one-way comparison value, got: {body}"
        );
    }

    /// The URL in the `ExecuteScript` payload's `pushState` call is RELATIVE
    /// (origin-free — starts with `/`, no scheme/host), never the absolute
    /// `canonical_url` (`SecurityError` risk per the WHATWG spec if origin
    /// derivation ever mismatches), and carries neither the `_compound`
    /// fragment-endpoint segment nor the `#compound-viewer` anchor (the URL is
    /// anchor-free at the source). The `window.__cpeReaderUrl` update
    /// carries the SAME relative URL — the two must never drift.
    #[tokio::test]
    async fn compound_fragment_execute_script_canonical_url_is_anchor_and_segment_free() {
        let (status, _ct, body) = get_param_compound("/param-compound/books/ST_001/_compound?page=SCH_002").await;
        assert_eq!(status, StatusCode::OK, "got body: {body}");
        let script_at = body.find("history.").expect("history call present");
        let script_tail = &body[script_at..];
        assert!(
            script_tail.starts_with(
                "history.pushState(null, '', '/param-compound/books/ST_001?page=SCH_002'); \
                 window.__cpeReaderUrl = '/param-compound/books/ST_001?page=SCH_002';"
            ),
            "the pushState URL must be RELATIVE (origin-free) — the plain \
             page path+query, no _compound segment, no anchor — and \
             window.__cpeReaderUrl must carry the SAME URL, got: {body}"
        );
        assert!(
            !script_tail.contains("http://localhost:8080"),
            "the pushState URL must never carry the absolute origin (review \
             Fix 5 — SecurityError risk), got: {body}"
        );
        assert!(
            !script_tail.contains("_compound"),
            "the pushState URL must never address the _compound fragment endpoint, got: {body}"
        );
        assert!(
            !script_tail.contains("#compound-viewer"),
            "the pushState URL must never carry the #compound-viewer anchor, got: {body}"
        );
    }

    /// A `_compound` fragment response carries no `X-CPE-Popstate` handling, no
    /// guarded `replaceState` and no `currentPageQuery` `PatchSignals`.
    #[tokio::test]
    async fn compound_fragment_response_never_carries_retired_popstate_machinery() {
        let (status, body) = get_pages_compound("/pages-compound/story/ST_001/_compound?page=SCH_002").await;
        assert_eq!(status, StatusCode::OK, "got body: {body}");
        for needle in ["X-CPE-Popstate", "x-cpe-popstate", "currentPageQuery", "replaceState"] {
            assert!(
                !body.contains(needle),
                "retired popstate machinery `{needle}` must not appear, got: {body}"
            );
        }
    }

    /// Both the title and the URL are escaped via `js_string_escape`
    /// — asserted on a title containing an apostrophe (`ST_001`'s
    /// `name` = "Alice's Story", `title-property="name"` on `/books/:id`).
    #[tokio::test]
    async fn compound_fragment_execute_script_escapes_title_and_url() {
        let (status, _ct, body) = get_param_compound("/param-compound/books/ST_001/_compound?page=SCH_002").await;
        assert_eq!(status, StatusCode::OK, "got body: {body}");
        assert!(
            body.contains("document.title = 'Param Compound \u{2014} Alice\\'s Story';"),
            "the apostrophe in the title must be escaped via js_string_escape, got: {body}"
        );
        assert!(
            body.contains("document.getElementById('compound-viewer')?.focus({ preventScroll: true });"),
            "the focus-restore call must be present and pass preventScroll: true \
             (matching every other programmatic focus call in the codebase), got: {body}"
        );
    }
}
