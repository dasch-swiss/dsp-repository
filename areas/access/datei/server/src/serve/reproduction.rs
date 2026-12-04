//! What a finished read model serves, and how it compares: the routes a
//! project serves, derived from its read model and configuration, and
//!
//! - the differences between two directories of read models over them ([`compare`]);
//! - the differences between two running servers over a read model's route set, and the time each
//!   unit route takes ([`compare_urls`], [`time_routes`]);
//! - the fragment the Configurator (dsp-incubator) preview renders for every unit, written to files
//!   ([`dump_preview`]).

use std::collections::BTreeSet;
use std::fmt;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use axum::body::Body;
use axum::http::Request;
use datei_ports::Shortcode;
use datei_web::ir::readonly::ReadDb;
use datei_web::ir::IrError;
use datei_web::presenter::project_root::ProjectRoot;
use datei_web::presenter::search_url::encode;
use datei_web::presenter::toc_href;
use datei_web::viewer::carried_query::CarriedQuery;
use datei_web::viewer::{render_preview_fragment, HighlightSpec, RequestParams};
use tower::ServiceExt;

use super::{build_readonly_state, serve_router, view_units, Base, ServeState};

/// Names no project: the comparison shows every project under its Shortcode.
struct Unnamed;

impl datei_ports::ProjectNames for Unnamed {
    fn name(&self, _: &Shortcode) -> Option<String> {
        None
    }
}

/// The lines of a changed body the report shows, at most.
const HUNK_LINES: usize = 20;

/// The changed routes the report shows with their hunks, at most.
const SHOWN_CHANGES: usize = 50;

/// Why two read-model directories could not be compared.
#[derive(Debug, thiserror::Error)]
pub enum CompareError {
    #[error("`{}` cannot be served: {error}", .dir.display())]
    Serve { dir: std::path::PathBuf, error: String },
    #[error("neither directory serves the Shortcode {0}")]
    NotServed(String),
    #[error("{url} cannot be fetched: {error}")]
    Fetch { url: String, error: String },
    #[error("`{}` cannot be written: {error}", .path.display())]
    Write { path: std::path::PathBuf, error: std::io::Error },
    #[error("`{}` is not empty", .0.display())]
    OutNotEmpty(std::path::PathBuf),
    #[error(transparent)]
    Ir(#[from] IrError),
}

/// What differs between two read-model directories over the union of their route sets.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct DifferenceReport {
    /// Routes in the candidate's route set only.
    pub added: Vec<String>,
    /// Routes in the baseline's route set only.
    pub removed: Vec<String>,
    /// Routes in both sets whose status, content type or body differ.
    pub changed: Vec<Changed>,
}

/// One route both directories serve differently.
#[derive(Debug, PartialEq, Eq)]
pub struct Changed {
    pub route: String,
    pub baseline_status: u16,
    pub candidate_status: u16,
    /// The first differing lines of the two bodies, `-` for the baseline
    /// and `+` for the candidate, with the content types when they differ.
    pub hunk: String,
}

impl DifferenceReport {
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty() && self.changed.is_empty()
    }
}

impl fmt::Display for DifferenceReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            f,
            "{} changed, {} added, {} removed",
            self.changed.len(),
            self.added.len(),
            self.removed.len()
        )?;
        for c in self.changed.iter().take(SHOWN_CHANGES) {
            writeln!(f, "changed {} ({} → {})", c.route, c.baseline_status, c.candidate_status)?;
            for line in c.hunk.lines() {
                writeln!(f, "  {line}")?;
            }
        }
        if self.changed.len() > SHOWN_CHANGES {
            writeln!(f, "and {} more changed", self.changed.len() - SHOWN_CHANGES)?;
        }
        for route in &self.added {
            writeln!(f, "added {route}")?;
        }
        for route in &self.removed {
            writeln!(f, "removed {route}")?;
        }
        Ok(())
    }
}

/// Every route the project `shortcode` serves, sorted: the site and project
/// pages, each listed view's stylesheet and units, the unit list of each view with a unit filter,
/// the target of every resolved link of the landing TOC and of each view's panel TOC, the
/// search help and the results and popover of each of `queries` when the
/// project has a search, each index page and entity page, and each listed
/// view's first unit ordered by each sortable finder field, and the theme's
/// stylesheet and logo when the project has them. Empty when the state does
/// not serve `shortcode`.
pub async fn routes(
    state: &ServeState,
    shortcode: &Shortcode,
    queries: &[String],
) -> Result<BTreeSet<String>, IrError> {
    let mut out = BTreeSet::new();
    let Some(project) = state.ready(shortcode) else {
        return Ok(out);
    };
    let db = &project.db;
    let root = project.root.clone();
    out.insert(format!("{}/style.css", state.base.statics()));
    out.insert(root.project().to_string());

    let published = project.published.clone();
    let (view_routes, listed) = {
        let root = root.clone();
        db.with_read_conn(move |c| {
            use datei_web::ir::toc;
            let mut routes = Vec::new();
            let mut listed = Vec::new();
            for (id, slug, _) in datei_web::ir::db::list_views_with_slug_and_label_in_conn(c)? {
                if !published.contains(&slug) {
                    continue;
                }
                let (units, _) = view_units(c, id)?;
                if units == 0 {
                    continue;
                }
                routes.push(root.view(&slug));
                routes.push(root.view_css(&slug));
                routes.extend((0..units).map(|n| root.chunk(&slug, n)));
                if units > 1 && datei_web::ir::view_config::resolve_unit_select_label(c, id)?.is_some() {
                    routes.push(format!("{}/units?q=", root.view(&slug)));
                }
                if let Some((toc, _)) = toc::panel_toc_for_view(c, &slug)? {
                    routes.extend(toc_targets(c, &root, toc)?);
                }
                listed.push(slug);
            }
            if let Some(toc) = toc::landing_toc(c)? {
                routes.extend(toc_targets(c, &root, toc)?);
            }
            Ok((routes, listed))
        })
        .await?
    };
    out.extend(view_routes);

    if project.search.is_some() {
        for q in queries {
            out.insert(format!("{}?q={}", root.search(), encode(q)));
            out.insert(format!("{}/popover?q={}", root.search(), encode(q)));
        }
    }
    if let Some(indexes) = &project.indexes {
        for loaded in &indexes.indexes {
            out.insert(root.index(&loaded.index.slug));
            for entity in &loaded.entities {
                out.insert(root.entity(&loaded.index.slug, &entity.xml_id));
            }
        }
    }
    if let Some(theme) = &project.theme {
        out.insert(root.theme_css());
        if theme.page.has_logo() {
            out.insert(root.logo());
        }
    }
    if let Some(finders) = &project.finders {
        for slug in &listed {
            let Some(finder) = finders.view(slug) else {
                continue;
            };
            for field in finder.fields().filter(|f| f.sortable) {
                out.insert(format!("{}?find.sort={}", root.chunk(slug, 0), encode(&field.id)));
            }
        }
    }
    Ok(out)
}

/// The URL of every resolved link of the TOC `toc`.
fn toc_targets(c: &rusqlite::Connection, root: &ProjectRoot, toc: i64) -> Result<Vec<String>, IrError> {
    let mut out = Vec::new();
    for entry in datei_web::ir::toc_read::resolve_toc(c, toc)? {
        for link in entry.links() {
            if let (Some(view), None) = (&link.view_name, link.unresolved) {
                out.push(toc_href(root, view, &link.target, None));
            }
        }
    }
    Ok(out)
}

/// Serves the read-model directories `baseline` and `candidate` (each holding
/// `{SHORTCODE}.sqlite`, as `DATEI_READ_MODEL_DIR` does) and compares what they answer for
/// `shortcode` over the union of their route sets, one route at a time.
/// Status, content type and body are compared as served.
pub async fn compare(
    baseline: &Path,
    candidate: &Path,
    shortcode: &str,
    queries: &[String],
) -> Result<DifferenceReport, CompareError> {
    let load = |dir: &Path| {
        let dir = dir.to_path_buf();
        async move {
            build_readonly_state(&dir, Base::default(), &BTreeSet::new(), &Unnamed)
                .await
                .map_err(|error| CompareError::Serve { dir, error })
        }
    };
    let (old, new) = (load(baseline).await?, load(candidate).await?);
    let served = |state: &ServeState| state.ready_projects().keys().any(|k| k.as_str() == shortcode);
    let key: Shortcode = match shortcode.parse() {
        Ok(key) if served(&old) || served(&new) => key,
        _ => return Err(CompareError::NotServed(shortcode.to_string())),
    };
    let old_routes = routes(&old, &key, queries).await?;
    let new_routes = routes(&new, &key, queries).await?;

    let old = serve_router(Arc::new(old));
    let new = serve_router(Arc::new(new));
    let mut report = DifferenceReport {
        added: new_routes.difference(&old_routes).cloned().collect(),
        removed: old_routes.difference(&new_routes).cloned().collect(),
        changed: Vec::new(),
    };
    for route in old_routes.intersection(&new_routes) {
        let (a, b) = (answer(&old, route).await, answer(&new, route).await);
        report.changed.extend(change(route, &a, &b));
    }
    Ok(report)
}

/// The state serving the read-model directory `data` and the key of `shortcode`, which it
/// serves.
async fn open_served(data: &Path, shortcode: &str) -> Result<(ServeState, Shortcode), CompareError> {
    let state = build_readonly_state(data, Base::default(), &BTreeSet::new(), &Unnamed)
        .await
        .map_err(|error| CompareError::Serve { dir: data.to_path_buf(), error })?;
    match shortcode.parse() {
        Ok(key) if state.ready(&key).is_some() => Ok((state, key)),
        _ => Err(CompareError::NotServed(shortcode.to_string())),
    }
}

/// The routes of `shortcode` in the read-model directory `data` as [`routes`] lists them,
/// each unit route also with `panel=none`.
pub async fn url_routes(data: &Path, shortcode: &str, queries: &[String]) -> Result<BTreeSet<String>, CompareError> {
    let (state, key) = open_served(data, shortcode).await?;
    let mut out = routes(&state, &key, queries).await?;
    let panel_none: Vec<String> = out
        .iter()
        .filter(|r| r.contains("/chunk/"))
        .map(|r| format!("{r}{}panel=none", if r.contains('?') { '&' } else { '?' }))
        .collect();
    out.extend(panel_none);
    Ok(out)
}

/// Writes, for every published view of `shortcode` in the read-model directory `data`
/// with units, one file `{out}/{view slug}/{n}.html` per unit holding the
/// fragment the Configurator preview renders for it with no query: the
/// engine's output without the page shell. Returns the number of files
/// written. An `out` that exists and holds anything is refused.
pub async fn dump_preview(data: &Path, shortcode: &str, out: &Path) -> Result<usize, CompareError> {
    let occupied = out.read_dir().is_ok_and(|mut entries| entries.next().is_some());
    if occupied {
        return Err(CompareError::OutNotEmpty(out.to_path_buf()));
    }
    let (state, key) = open_served(data, shortcode).await?;
    let project = state.ready(&key).expect("open_served returns a ready project");
    let db = &project.db;
    let published = project.published.clone();
    let (shortcode, out) = (shortcode.to_string(), out.to_path_buf());
    db.with_read_conn(move |c| Ok(dump_views(c, &published, &shortcode, &out)))
        .await?
}

/// [`dump_preview`] over the read connection `c`.
fn dump_views(
    c: &rusqlite::Connection,
    published: &[String],
    shortcode: &str,
    out: &Path,
) -> Result<usize, CompareError> {
    let no_query = std::collections::HashMap::new();
    let highlight = HighlightSpec::from_query_map(&no_query);
    let mut written = 0;
    for (id, slug, _) in datei_web::ir::db::list_views_with_slug_and_label_in_conn(c)? {
        if !published.contains(&slug) {
            continue;
        }
        let (units, _) = view_units(c, id)?;
        if units == 0 {
            continue;
        }
        let dir = out.join(&slug);
        std::fs::create_dir_all(&dir).map_err(|error| CompareError::Write { path: dir.clone(), error })?;
        let carried = CarriedQuery::for_view(&datei_web::ReadHandle::new(c), id, &no_query)?;
        let params = carried.overlay(&RequestParams::from_query_map(&no_query));
        let spec = datei_web::ir::view_spec::materialize(c, id)?;
        for n in 0..units {
            let html = render_preview_fragment(
                &datei_web::ReadHandle::new(c),
                id,
                n,
                &spec.value_variants,
                &highlight,
                &params,
                shortcode,
            )?;
            let path = dir.join(format!("{n}.html"));
            std::fs::write(&path, html).map_err(|error| CompareError::Write { path, error })?;
            written += 1;
        }
    }
    Ok(written)
}

/// The HTTP client of the URL mode: a 4xx or 5xx is an answer, a redirect
/// is not followed, no `Accept-Encoding` is sent, and a request takes at
/// most a minute.
fn agent() -> ureq::Agent {
    ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .timeout_global(Some(std::time::Duration::from_secs(60)))
            .build(),
    )
}

/// The largest body the URL mode reads.
const BODY_LIMIT: u64 = 64 * 1024 * 1024;

/// The status, content type and body bytes `agent` is answered by `origin`
/// + `route`; a trailing `/` of `origin` is dropped.
fn fetch_raw(agent: &ureq::Agent, origin: &str, route: &str) -> Result<(u16, String, Vec<u8>), CompareError> {
    let url = format!("{}{route}", origin.trim_end_matches('/'));
    let fail = |e: ureq::Error| CompareError::Fetch { url: url.clone(), error: e.to_string() };
    let mut resp = agent.get(&url).call().map_err(fail)?;
    let status = resp.status().as_u16();
    let content_type = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let bytes = resp.body_mut().with_config().limit(BODY_LIMIT).read_to_vec().map_err(fail)?;
    Ok((status, content_type, bytes))
}

/// What `agent` is answered by `origin` + `route`.
fn fetch(agent: &ureq::Agent, origin: &str, route: &str) -> Result<Answer, CompareError> {
    let (status, content_type, bytes) = fetch_raw(agent, origin, route)?;
    Ok(Answer {
        status,
        content_type,
        body: String::from_utf8_lossy(&bytes).into_owned(),
    })
}

/// What the servers at the origins `baseline` and `candidate` answer
/// differently over `routes`, one route at a time. One route set is
/// compared, so nothing is added or removed.
pub fn compare_urls(
    routes: &BTreeSet<String>,
    baseline: &str,
    candidate: &str,
) -> Result<DifferenceReport, CompareError> {
    let agent = agent();
    let mut report = DifferenceReport::default();
    for route in routes {
        let a = fetch(&agent, baseline, route)?;
        let b = fetch(&agent, candidate, route)?;
        report.changed.extend(change(route, &a, &b));
    }
    Ok(report)
}

/// The time one route took to serve in full.
#[derive(Debug, PartialEq)]
pub struct Timing {
    pub route: String,
    pub median_ms: f64,
    pub size_bytes: usize,
    /// The HTTP status of the answer.
    pub status: u16,
}

/// The time a page of `size_bytes` may take: 20 ms, plus 10 ms per
/// 100,000 bytes, proportionally, beyond 200,000.
fn budget_ms(size_bytes: usize) -> f64 {
    20.0 + size_bytes.saturating_sub(200_000) as f64 / 10_000.0
}

impl Timing {
    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }

    pub fn over_budget(&self) -> bool {
        self.median_ms > budget_ms(self.size_bytes)
    }
}

impl fmt::Display for Timing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "timing\t{}\t{:.1}\t{}\t{:.1}\t",
            self.route,
            self.median_ms,
            self.size_bytes,
            budget_ms(self.size_bytes),
        )?;
        if !self.is_success() {
            write!(f, "ERR {}", self.status)
        } else if self.over_budget() {
            f.write_str("OVER")
        } else {
            f.write_str("ok")
        }
    }
}

/// The median of three timed requests, after one warm-up request, of each
/// unit route of `routes` at the origin `candidate`; a time runs from
/// before the request to after the whole body is read.
pub fn time_routes(routes: &BTreeSet<String>, candidate: &str) -> Result<Vec<Timing>, CompareError> {
    let agent = agent();
    let mut out = Vec::new();
    for route in routes.iter().filter(|r| r.contains("/chunk/")) {
        fetch_raw(&agent, candidate, route)?;
        let mut runs = Vec::new();
        for _ in 0..3 {
            let start = Instant::now();
            let (status, _, bytes) = fetch_raw(&agent, candidate, route)?;
            runs.push((start.elapsed().as_secs_f64() * 1000.0, bytes.len(), status));
        }
        runs.sort_by(|a, b| a.0.total_cmp(&b.0));
        out.push(Timing {
            route: route.clone(),
            median_ms: runs[1].0,
            size_bytes: runs[1].1,
            status: runs[1].2,
        });
    }
    Ok(out)
}

/// How `route` changed from answer `a` to `b`; `None` when they are equal.
fn change(route: &str, a: &Answer, b: &Answer) -> Option<Changed> {
    (a != b).then(|| Changed {
        route: route.to_string(),
        baseline_status: a.status,
        candidate_status: b.status,
        hunk: hunk(a, b),
    })
}

/// What a router answers for one route.
#[derive(PartialEq, Eq)]
struct Answer {
    status: u16,
    content_type: String,
    body: String,
}

async fn answer(router: &axum::Router, route: &str) -> Answer {
    let resp = router
        .clone()
        .oneshot(Request::get(route).body(Body::empty()).expect("a request"))
        .await
        .expect("the router answers");
    let status = resp.status().as_u16();
    let content_type = resp
        .headers()
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.expect("the body");
    Answer {
        status,
        content_type,
        body: String::from_utf8_lossy(&bytes).into_owned(),
    }
}

/// The first differing lines of two answers, a line ending at each tag.
fn hunk(a: &Answer, b: &Answer) -> String {
    let mut out = String::new();
    if a.content_type != b.content_type {
        out.push_str(&format!(
            "- content-type: {}\n+ content-type: {}\n",
            a.content_type, b.content_type
        ));
    }
    let split = |body: &str| -> Vec<String> { body.replace("><", ">\n<").lines().map(str::to_string).collect() };
    let (old, new) = (split(&a.body), split(&b.body));
    let start = old.iter().zip(&new).take_while(|(x, y)| x == y).count();
    let common_tail = old[start..]
        .iter()
        .rev()
        .zip(new[start..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    for line in old[start..old.len() - common_tail].iter().take(HUNK_LINES) {
        out.push_str(&format!("- {line}\n"));
    }
    for line in new[start..new.len() - common_tail].iter().take(HUNK_LINES) {
        out.push_str(&format!("+ {line}\n"));
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::disallowed_methods)]

    use datei_server_testing::{fixture_model, shortcode};
    use tempfile::TempDir;

    use super::*;

    /// The fixture's model, every view published, as `0001.sqlite` in a new directory.
    fn bundle() -> TempDir {
        let dir = TempDir::new().expect("tempdir");
        fixture_model(dir.path(), "0001");
        dir
    }

    /// `sql` run on the model.
    fn edit(data: &Path, sql: &str) {
        let conn = rusqlite::Connection::open(data.join("0001.sqlite")).expect("open");
        conn.execute_batch(sql).expect(sql);
    }

    fn queries() -> Vec<String> {
        vec!["Hello".to_string(), "zzzz".to_string()]
    }

    #[tokio::test]
    async fn the_route_set_holds_every_family() {
        let data = bundle();
        let state = build_readonly_state(data.path(), Base::default(), &BTreeSet::new(), &Unnamed)
            .await
            .expect("state");
        let routes = routes(&state, &shortcode("0001"), &queries()).await.expect("routes");
        for route in [
            "/0001",
            "/0001/main",
            "/0001/main/css",
            "/0001/main/chunk/2",
            "/0001/driven/chunk/0",
            "/0001/driven?w=W.1",
            "/0001/search?q=Hello",
            "/0001/search/popover?q=zzzz",
            "/0001/index/persons",
            "/0001/index/persons/p1",
            "/0001/main/chunk/0?find.sort=title",
        ] {
            assert!(routes.contains(route), "{route} missing from {routes:?}");
        }
    }

    #[tokio::test]
    async fn a_bundle_compared_with_itself_has_no_difference() {
        let data = bundle();
        let report = compare(data.path(), data.path(), "0001", &queries()).await.expect("compare");
        assert_eq!(report, DifferenceReport::default());
    }

    #[tokio::test]
    async fn a_changed_label_is_a_changed_route_with_its_hunk() {
        let (old, new) = (bundle(), bundle());
        edit(new.path(), "UPDATE views SET label = 'Renamed' WHERE name = 'driven';");
        let report = compare(old.path(), new.path(), "0001", &queries()).await.expect("compare");
        let changed = report
            .changed
            .iter()
            .find(|c| c.route == "/0001/driven/chunk/0")
            .expect("the unit changed");
        assert!(changed.hunk.contains("Renamed"), "{}", changed.hunk);
    }

    #[tokio::test]
    async fn a_route_served_on_one_side_only_is_added_or_removed() {
        let (old, new) = (bundle(), bundle());
        edit(new.path(), "DELETE FROM project_meta WHERE key = 'indexes_json';");
        let entity = "/0001/index/persons/p1".to_string();
        let report = compare(old.path(), new.path(), "0001", &queries()).await.expect("compare");
        assert!(report.removed.contains(&entity), "{report}");
        let report = compare(new.path(), old.path(), "0001", &queries()).await.expect("compare");
        assert!(report.added.contains(&entity), "{report}");
    }

    #[test]
    fn a_status_difference_is_a_change_naming_both_statuses() {
        let answer = |status| Answer {
            status,
            content_type: "text/html".to_string(),
            body: "<p>a</p>".to_string(),
        };
        let changed = change("/0001", &answer(200), &answer(404)).expect("a change");
        assert_eq!((changed.baseline_status, changed.candidate_status), (200, 404));
    }

    #[test]
    fn the_budget_grows_by_10_ms_per_100_kb_beyond_200_kb() {
        assert_eq!(budget_ms(150_000), 20.0);
        assert!((budget_ms(927_000) - 92.7).abs() < 1e-9);
    }

    #[tokio::test]
    async fn a_shortcode_neither_bundle_serves_is_an_error() {
        let data = bundle();
        let err = compare(data.path(), data.path(), "FFFF", &queries())
            .await
            .expect_err("not served");
        assert!(matches!(err, CompareError::NotServed(ref s) if s == "FFFF"), "{err}");
    }
}
