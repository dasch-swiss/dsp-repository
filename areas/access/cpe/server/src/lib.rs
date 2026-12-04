//! `cpe-server`: CPE's configuration, its router and the activation of its projects.
//!
//! This crate is a library only; a composition root owns `main`, the listener
//! and the tracing layers, mounts [`Cpe::router`] and calls [`Cpe::follow`], or
//! [`Cpe::activate`] to load once. [`validate`] loads every project once and
//! serves none, for a host's strict check.
//! Nothing here may name a type of `cpe-core`, `cpe-store`, `cpe-store-build`,
//! `cpe-web`, `cpe-components` or `cpe-image-viewer` in a `pub` signature:
//! that boundary is what lets a host depend on this crate and `cpe-ports`
//! alone. `tests::no_pub_item_names_another_cpe_crate` holds it, and relies on
//! this file and `config.rs` importing no CPE crate with `use`. It has one
//! exception: the `hooks` parameter of the doc-hidden `Cpe::activate_with_hooks`
//! and `Cpe::follow_with_hooks` names `cpe_store_build::hook::Hook`, the seam a
//! host that supplies hooks writes them against anyway. The test allows that
//! parameter and nothing else.
//!
//! CPE never stops its host. Nothing here fails or panics on what it finds: a
//! configuration that is refused, a projects folder that is missing, a port
//! that cannot be read and a project that does not load are logged and
//! answered over HTTP (see `unavailable`).
//!
//! A project's store comes from the two ports and from nowhere else (ADR-0008, ADR-0012): the
//! archive projection's snapshot, and the config, narrative and curation the project deposited,
//! read through the bytes port. `activation` is where it is built, and [`Cpe::follow`] and
//! [`Cpe::activate`] are the ways in that a host is meant to use.

mod activation;
mod assets;
mod config;
mod discovery;
mod follow;
mod inputs;
mod request;
mod router;
mod static_files;
mod unavailable;

use std::path::Path;
use std::sync::{Arc, PoisonError, RwLock};

pub use config::CpeConfig;

/// One project CPE serves, as a host needs it to link there. CPE's own list
/// of them is the overview at its base, which leaves the Hidden projects out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectSummary {
    /// The project id: its folder's name and its URL segment.
    pub id: String,
    /// `site.title`, in the project's default language.
    pub title: String,
    /// The path of the project's start page, [`Cpe::base`] included.
    pub url: String,
}

/// What [`validate`] found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Validation {
    /// Why the check fails as a whole: CPE's configuration is refused, the inputs directory is not
    /// there, no project folder is found, or the check panicked outside a project's own load.
    pub error: Option<String>,
    /// Every folder with a `SHORTCODE`, sorted by folder name. A folder with none is no project and
    /// is not in it.
    pub projects: Vec<ProjectReport>,
}

impl Validation {
    /// Whether no project and no project's inputs failed, and nothing stopped the check. An unknown
    /// project does not fail it: a project not released where the check runs is expected.
    #[must_use]
    pub fn passes(&self) -> bool {
        self.error.is_none() && !self.projects.iter().any(ProjectReport::failed)
    }
}

/// One project folder, as [`validate`] found it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectReport {
    /// The folder's name, which is the project id when the folder is a project.
    pub folder: String,
    /// The shortcode the folder's `SHORTCODE` declares; `None` for a folder discovery skips.
    pub shortcode: Option<String>,
    pub outcome: ProjectOutcome,
    /// The data-free check of the inputs shipped for its shortcode; `None` when [`validate`] was
    /// given no inputs directory, or the folder declares no valid shortcode.
    pub inputs: Option<InputsCheck>,
}

impl ProjectReport {
    /// Whether the folder fails the check: it does not load, or its shipped inputs fail.
    #[must_use]
    pub fn failed(&self) -> bool {
        matches!(self.outcome, ProjectOutcome::Failed { .. }) || matches!(self.inputs, Some(InputsCheck::Failed { .. }))
    }
}

/// How one project folder came out of [`validate`]. Every text is ready to print.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectOutcome {
    /// It loads and would be served. Each warning is one diagnostic, located in its config.
    Served { warnings: Vec<String> },
    /// `sync` knows no such project: it would answer 404, and nothing of it is checked.
    Unknown { reason: String },
    /// It does not load and would answer 503; the report is the one CPE logs.
    Failed { report: String },
}

/// How a project's shipped inputs came out of [`validate`]'s data-free check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputsCheck {
    /// Its config parses, its remodel block loads and declares the folder's shortcode, and every
    /// narrative file it names is there in its base or default-language form.
    Passed,
    /// The inputs directory ships nothing for its shortcode.
    NoneShipped,
    /// What is wrong with them, ready to print.
    Failed { report: String },
}

/// Load every project folder from `projection` and `files` once, as [`Cpe::activate`] does,
/// serve nothing, and report how each came out: the strict check a host runs before it ships a
/// project, where [`Cpe::activate`] would only take a failing project offline. Given `inputs`, a
/// directory laid out as the VRE bridge ships a project's inputs, it also runs the data-free check
/// on what it ships for each project folder's shortcode ([`ProjectReport::inputs`]).
///
/// Finding no project folder fails the check, as does an `inputs` that is not a directory: either
/// would otherwise pass with nothing checked.
///
/// It knows no host's hooks: a project whose hook only a host supplies fails with
/// `hook-not-registered`.
///
/// Blocking, and it never panics: a panic outside a project's own load is [`Validation::error`].
pub fn validate(
    config: &CpeConfig,
    projection: &dyn cpe_ports::ArchiveProjection,
    files: &dyn cpe_ports::DepositedFiles,
    inputs: Option<&Path>,
) -> Validation {
    let failed = |error: String| Validation { error: Some(error), projects: Vec::new() };
    if let Some(reason) = config.refusal() {
        return failed(format!("CPE's configuration is refused: {reason}"));
    }
    if let Some(inputs) = inputs.filter(|inputs| !inputs.is_dir()) {
        return failed(format!(
            "the inputs directory {} is missing or not a directory",
            inputs.display()
        ));
    }
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        activation::validate(config, projection, files, inputs)
    })) {
        Ok(projects) if projects.is_empty() => {
            failed(format!("no project folder under {}", config.projects_dir.display()))
        }
        Ok(projects) => Validation { error: None, projects },
        Err(payload) => failed(format!("CPE's check panicked: {}", activation::panic_message(payload.as_ref()))),
    }
}

/// The route that answered a request, as its template with [`Cpe::base`] in
/// front, e.g. `/cpe/incunabula/books/{id}`. The response of every route
/// carries one in its extensions; the answer for a path that matches no route
/// carries none, so a host that names a span by it never names one by a path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchedRoute(String);

impl MatchedRoute {
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// CPE, built from its config. Cheap to clone, and every clone and every
/// router taken from one shares what [`Cpe::activate`] and [`Cpe::follow`] store.
#[derive(Clone)]
pub struct Cpe {
    config: Arc<CpeConfig>,
    base: Arc<cpe_core::url::Base>,
    /// `None` until the projects are loaded. A guard is held only to read or
    /// replace the `Arc`, never across an `.await`.
    active: Arc<RwLock<Option<Arc<activation::Activated>>>>,
    /// The host's hooks the last [`Cpe::activate_with_hooks`] was given, kept before it loads
    /// anything, so every re-activation loads with them even if that activation stored nothing.
    hooks: Arc<RwLock<Vec<cpe_store_build::hook::Hook>>>,
}

impl Cpe {
    /// CPE with no project loaded: every path is answered 503 until
    /// [`Cpe::activate`] or [`Cpe::follow`] has run. Does no I/O and cannot fail. A
    /// configuration that is refused is logged here, and then neither loads
    /// anything.
    #[must_use]
    pub fn new(config: &CpeConfig) -> Self {
        if let Some(reason) = config.refusal() {
            tracing::error!(
                reason,
                "CPE's configuration is refused and CPE is unavailable: where its router is mounted, every path answers 503; \
                 with `CPE_BASE` refused the base is empty, and a host that serves CPE only under a base does not mount it"
            );
        } else if config.derives_origin() {
            tracing::info!(
                "CPE_PUBLIC_ORIGIN is not set: the origin of CPE's absolute URLs is derived per request \
                 from X-Forwarded-Proto and Host"
            );
        }
        Self {
            config: Arc::new(config.clone()),
            base: Arc::new(config.base_or_root()),
            active: Arc::default(),
            hooks: Arc::default(),
        }
    }

    /// Load every project folder that holds a `SHORTCODE`, each from what
    /// the two ports serve for that shortcode: its config, narrative and
    /// curation from `files`, and a store built from `projection`'s snapshot.
    /// Serve them from then on.
    ///
    /// Blocking: it reads the projects folder and asks each port for each
    /// project, so an async host calls it inside `spawn_blocking`, after its
    /// listener is bound. It returns nothing and never panics. A project
    /// that fails to load is logged with its id and answers 503 on its
    /// prefix, and the others are served and, unless hidden, listed at the base; a project
    /// with no Ready token, and any other path that names no project, is CPE's not-found. A later
    /// call loads everything again and replaces what is served, whatever failed; if it
    /// panics outside a project's own load, what was served before stays. Only
    /// [`Cpe::follow`] holds a re-activation back, and a host that follows does
    /// not call this on the same `Cpe` as well.
    ///
    /// "Never panics" rests on unwinding: a binary built with
    /// `panic = "abort"` loses it.
    pub fn activate(&self, projection: &dyn cpe_ports::ArchiveProjection, files: &dyn cpe_ports::DepositedFiles) {
        self.activate_with_hooks(projection, files, &[]);
    }

    /// [`Cpe::activate`], with `hooks` beside `cpe-store-build`'s own table of hooks. A
    /// project's hook is the one row that names its folder in either. A folder that two rows
    /// name, in both tables or twice in `hooks`, does not load and answers 503 on its prefix.
    ///
    /// For a host that prototypes projects outside this repository, and so writes their hooks
    /// against `cpe-store-build`'s `hook` seam itself; nothing in this repository calls it.
    #[doc(hidden)]
    pub fn activate_with_hooks(
        &self,
        projection: &dyn cpe_ports::ArchiveProjection,
        files: &dyn cpe_ports::DepositedFiles,
        hooks: &[cpe_store_build::hook::Hook],
    ) {
        if self.config.refusal().is_some() {
            return;
        }
        hooks.clone_into(&mut self.hooks.write().unwrap_or_else(PoisonError::into_inner));
        let config = &self.config;
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            activation::from_ports(config, projection, files, hooks)
        })) {
            Ok(activated) => self.store(activated),
            Err(payload) => tracing::error!(
                panic = activation::panic_message(payload.as_ref()),
                "CPE's activation panicked; what was served before is still served"
            ),
        }
    }

    /// [`Cpe::activate`], and again on every announcement `projection` makes for a shortcode a
    /// project folder declares (ADR-0012). Blocking until the first activation is done; the later
    /// ones run on a thread of their own, `cpe-reactivate`, which holds both ports and so lives,
    /// with `projection`'s own announcing, for as long as the process does.
    ///
    /// It subscribes before the first activation, so a change made while that runs is followed.
    /// A re-activation replaces what is served only if every project served before is served
    /// again or is no longer in the archive projection. Otherwise what was served stays, the
    /// projects that held it back are logged, and it is tried once more after `retry_after`
    /// (`docs/src/cpe/operations.md`, *Refresh*).
    pub fn follow(
        &self,
        projection: Arc<dyn cpe_ports::ArchiveProjection>,
        files: Arc<dyn cpe_ports::DepositedFiles>,
        retry_after: std::time::Duration,
    ) {
        self.follow_with_hooks(projection, files, retry_after, &[]);
    }

    /// [`Cpe::follow`], activating with `hooks` as [`Cpe::activate_with_hooks`] does. They are
    /// kept before the first activation runs, and every re-activation loads with them, whether or
    /// not the first activation stored anything.
    #[doc(hidden)]
    pub fn follow_with_hooks(
        &self,
        projection: Arc<dyn cpe_ports::ArchiveProjection>,
        files: Arc<dyn cpe_ports::DepositedFiles>,
        retry_after: std::time::Duration,
        hooks: &[cpe_store_build::hook::Hook],
    ) {
        if self.config.refusal().is_some() {
            return;
        }
        let (announce, announced) = std::sync::mpsc::channel();
        projection.subscribe(Arc::new(follow::Announcements(announce)));
        self.activate_with_hooks(projection.as_ref(), files.as_ref(), hooks);
        let cpe = self.clone();
        let spawned = std::thread::Builder::new()
            .name("cpe-reactivate".to_owned())
            .spawn(move || follow::run(&cpe, &announced, projection.as_ref(), files.as_ref(), retry_after));
        if let Err(error) = spawned {
            tracing::error!(%error, "CPE cannot follow the archive projection's announcements: a restart refreshes it");
        }
    }

    /// CPE over the project folders that hold a `config.kdl` and a
    /// `data.sql`, each opened from that SQL text, its config and narrative
    /// read from the folder. Blocking: it reads the projects folder.
    ///
    /// Test support: it lets the tests load their `data.sql` fixtures without
    /// the ports.
    ///
    /// A folder without a `data.sql`, and a project that does not load, are
    /// answered 503 on their prefix; the others are served.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn from_sql_folders(config: &CpeConfig) -> Self {
        let cpe = Self::new(config);
        if config.refusal().is_none() {
            cpe.store(activation::from_sql_folders(config));
        }
        cpe
    }

    fn store(&self, activated: activation::Activated) {
        let activated = Some(Arc::new(activated));
        let replaced = std::mem::replace(&mut *self.active.write().unwrap_or_else(PoisonError::into_inner), activated);
        // The projects served before are dropped here, after the guard: requests do not wait for
        // it.
        drop(replaced);
    }

    /// The host's hooks the last activation was given.
    fn hooks(&self) -> Vec<cpe_store_build::hook::Hook> {
        self.hooks.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn activated(&self) -> Option<Arc<activation::Activated>> {
        self.active.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// The path a host mounts [`Cpe::router`] at: empty for the root of the
    /// host, else a path like `/cpe`, with a leading slash and no trailing
    /// one. This is `CPE_BASE`, and the one source of it: CPE writes it in
    /// front of every link, redirect and cookie path, so a router mounted
    /// anywhere else serves pages whose links leave the mount.
    ///
    /// Empty too when the configured value is refused. CPE then answers 503
    /// on every path, wherever it is mounted; a host that serves CPE only
    /// under a base has nowhere to mount it, and serves no CPE.
    #[must_use]
    pub fn base(&self) -> &str {
        self.base.as_str()
    }

    /// CPE's routes: the overview of the projects at the root, the shared
    /// static files, each project's assets and pages, and CPE's own
    /// fallback. It carries no tracing layer, and a
    /// host's layer sees one service here and no route: the route that
    /// answered is in the response's extensions, as [`MatchedRoute`].
    ///
    /// The routes are the paths below [`Cpe::base`]: the host removes the
    /// base before the request arrives here, as `axum::Router::nest` does.
    ///
    /// The router has one service, a fallback that answers every path and
    /// method: 503 until the projects are loaded, and the loaded projects'
    /// router from then on, whenever this router was taken. Because it has a
    /// fallback of its own, a host that nests it keeps its own fallback for
    /// its own paths only.
    pub fn router(&self) -> axum::Router {
        let cpe = self.clone();
        axum::Router::new().fallback(move |request: axum::extract::Request| {
            let activated = cpe.activated();
            async move {
                match activated {
                    Some(activated) => {
                        // A router's error type is `Infallible`.
                        let Ok(response) = tower::ServiceExt::oneshot(activated.router.clone(), request).await;
                        response
                    }
                    None => unavailable::response(),
                }
            }
        })
    }

    /// The projects CPE serves, sorted by id; empty until they are loaded.
    /// The Hidden projects are included; the overview at the base leaves them
    /// out.
    #[must_use]
    pub fn projects(&self) -> Vec<ProjectSummary> {
        self.activated().map(|activated| activated.projects.clone()).unwrap_or_default()
    }
}

#[cfg(test)]
mod base_tests;

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use axum::body::Body;
    use axum::http::{header, Request, StatusCode};
    use tower::ServiceExt;

    use super::*;

    pub(crate) fn fixture() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/discovery")
    }

    pub(crate) fn config_for(projects_dir: &Path) -> CpeConfig {
        CpeConfig {
            projects_dir: projects_dir.to_owned(),
            ..CpeConfig::default()
        }
    }

    pub(crate) async fn get(cpe: &Cpe, uri: &str) -> (StatusCode, axum::http::HeaderMap, String) {
        let response = cpe
            .router()
            .oneshot(
                Request::builder()
                    .uri(uri)
                    .body(Body::empty())
                    .expect("hand-crafted test request is well-formed"),
            )
            .await
            .expect("oneshot against an in-process router never fails");
        let (parts, body) = response.into_parts();
        let body = axum::body::to_bytes(body, usize::MAX)
            .await
            .expect("response body is small and finite in tests");
        (parts.status, parts.headers, String::from_utf8_lossy(&body).into_owned())
    }

    pub(crate) fn assert_unavailable(status: StatusCode, headers: &axum::http::HeaderMap, what: &str) {
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{what}");
        assert!(headers.contains_key(header::RETRY_AFTER), "{what}: Retry-After");
        assert_eq!(headers[header::CACHE_CONTROL], "no-store", "{what}");
    }

    /// A projects folder with a copy of the `delta` fixture, a project whose
    /// config does not validate and a folder without a `data.sql`.
    fn mixed_projects() -> tempfile::TempDir {
        let root = tempfile::tempdir().expect("a temporary directory");
        let good = root.path().join("delta");
        std::fs::create_dir(&good).expect("the project folder is created");
        for file in ["config.kdl", "data.sql"] {
            std::fs::copy(fixture().join("delta").join(file), good.join(file)).expect("the fixture file is copied");
        }
        let broken = root.path().join("broken");
        std::fs::create_dir(&broken).expect("the project folder is created");
        std::fs::write(broken.join("config.kdl"), "this is { not a project\n").expect("config.kdl is written");
        std::fs::write(broken.join("data.sql"), "").expect("data.sql is written");
        let no_data = root.path().join("no-data");
        std::fs::create_dir(&no_data).expect("the project folder is created");
        std::fs::copy(fixture().join("gamma/config.kdl"), no_data.join("config.kdl"))
            .expect("the fixture file is copied");
        root
    }

    #[tokio::test]
    async fn before_anything_is_loaded_every_path_and_method_is_answered_503() {
        let cpe = Cpe::new(&config_for(&fixture()));
        assert!(cpe.projects().is_empty());
        for uri in [
            "/",
            "/delta/",
            "/_static/cpe/tokens.css",
            "/alpha/_static/cpe/tokens.css",
            "/alpha/_assets/assets/cover.webp",
            "/nope",
        ] {
            let (status, headers, body) = get(&cpe, uri).await;
            assert_unavailable(status, &headers, uri);
            assert!(!body.contains("nope"), "the 503 page names no request path: {body}");
            // The plain page: a failed project's offline page would load files no path serves yet.
            assert!(
                !body.contains("This project is temporarily unavailable") && !body.contains("_static"),
                "{uri}: {body}"
            );
        }
        let post = Request::builder()
            .method("POST")
            .uri("/anything/at/all")
            .body(Body::empty())
            .expect("hand-crafted test request is well-formed");
        let response = cpe
            .router()
            .oneshot(post)
            .await
            .expect("oneshot against an in-process router never fails");
        assert_unavailable(response.status(), response.headers(), "POST");
    }

    #[tokio::test]
    async fn a_loaded_project_is_served_and_a_failed_one_answers_503_on_its_prefix() {
        let root = mixed_projects();
        let cpe = Cpe::from_sql_folders(&config_for(root.path()));

        let (status, _, body) = get(&cpe, "/delta/").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(body.contains("Delta Fixture"), "{body}");

        for uri in ["/broken", "/broken/", "/broken/any/page", "/no-data/", "/no-data/x?y=1"] {
            let (status, headers, _) = get(&cpe, uri).await;
            assert_unavailable(status, &headers, uri);
        }

        let (status, headers, _) = get(&cpe, "/delta/no-such-page").await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert!(!headers.contains_key(header::LOCATION));
    }

    /// The folders hold a `config.kdl` and no `SHORTCODE`: the legacy path keeps reading them.
    #[tokio::test]
    async fn from_sql_folders_serves_its_folders_without_a_shortcode_while_activation_finds_none() {
        let root = mixed_projects();
        assert!(crate::discovery::discover_for_activation(root.path()).projects.is_empty());
        let cpe = Cpe::from_sql_folders(&config_for(root.path()));
        let (status, _, body) = get(&cpe, "/delta/").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(body.contains("Delta Fixture"), "{body}");
    }

    #[tokio::test]
    async fn a_path_that_names_no_project_is_cpes_not_found() {
        let root = mixed_projects();
        let cpe = Cpe::from_sql_folders(&config_for(root.path()));
        for uri in [
            "/nope",
            "/nope/deeper",
            "/BROKEN/",
            "/%62roken/",
            "//evil.example/x",
            "/brokenx/",
        ] {
            let (status, headers, body) = get(&cpe, uri).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
            assert!(!headers.contains_key(header::LOCATION), "{uri} must not redirect");
            assert!(body.contains("This address does not name a project."), "{uri}: {body}");
            assert!(!body.contains("evil.example"), "{uri} must not be echoed: {body}");
        }
    }

    #[tokio::test]
    async fn the_overview_lists_the_served_projects_and_none_that_failed() {
        let root = mixed_projects();
        let cpe = Cpe::from_sql_folders(&config_for(root.path()));

        let (status, headers, body) = get(&cpe, "/").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(!headers.contains_key(header::LOCATION));
        assert!(body.contains("href=\"/delta/\"") && body.contains("Delta Fixture"), "{body}");
        assert!(body.contains("1 project<"), "the count is of the served projects: {body}");
        for failed in ["broken", "no-data"] {
            assert!(!body.contains(failed), "{failed} answers 503 and is not listed: {body}");
        }
    }

    #[tokio::test]
    async fn a_missing_projects_folder_leaves_the_overview_empty_and_every_other_path_not_found() {
        let cpe = Cpe::from_sql_folders(&config_for(&fixture().join("no-such-folder")));
        assert!(cpe.projects().is_empty());
        let (status, _, body) = get(&cpe, "/").await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("No projects are being presented yet."), "{body}");
        for uri in ["/delta/", "/incunabula/books"] {
            let (status, _, _) = get(&cpe, uri).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
        }
        let (status, _, _) = get(&cpe, "/_static/cpe/tokens.css").await;
        assert_eq!(status, StatusCode::OK, "the shared static files need no project");
    }

    #[tokio::test]
    async fn a_refused_configuration_answers_503_and_loads_nothing() {
        let config = CpeConfig {
            public_origin: Some("https://repository.dasch.swiss/cpe".to_owned()),
            ..config_for(&fixture())
        };
        for cpe in [Cpe::new(&config), Cpe::from_sql_folders(&config)] {
            assert!(cpe.projects().is_empty());
            for uri in ["/", "/delta/", "/_static/cpe/tokens.css"] {
                let (status, headers, _) = get(&cpe, uri).await;
                assert_unavailable(status, &headers, uri);
            }
        }
    }

    #[test]
    fn projects_lists_the_served_projects_with_their_urls() {
        let root = mixed_projects();
        let cpe = Cpe::from_sql_folders(&config_for(root.path()));
        assert_eq!(
            cpe.projects(),
            vec![ProjectSummary {
                id: "delta".to_owned(),
                title: "Delta Fixture".to_owned(),
                url: "/delta/".to_owned(),
            }]
        );
    }

    #[tokio::test]
    async fn the_request_preferences_reach_the_handlers() {
        let root = mixed_projects();
        let cpe = Cpe::from_sql_folders(&config_for(root.path()));
        let (status, headers, _) = get(&cpe, "/delta/?lang=en").await;
        assert_eq!(status, StatusCode::OK);
        let cookie = headers.get(header::SET_COOKIE).expect("an explicit ?lang= sets the cookie");
        assert!(
            cookie.to_str().expect("the cookie is ASCII").starts_with("lang=en"),
            "{cookie:?}"
        );
    }

    #[tokio::test]
    async fn the_image_viewer_route_is_not_shadowed_by_the_static_table() {
        let cpe = Cpe::from_sql_folders(&config_for(&fixture()));
        for uri in [
            "/_static/image-viewer/image-viewer.js",
            "/delta/_static/image-viewer/image-viewer.js",
        ] {
            let (status, _, _) = get(&cpe, uri).await;
            assert_eq!(status, StatusCode::OK, "{uri}");
        }
    }

    /// Two pages whose routes axum cannot tell apart. `Router::route` panics on such a pair, so the
    /// project must be refused before its routes are registered.
    #[tokio::test]
    async fn a_project_whose_routes_collide_is_unavailable_and_stops_nothing() {
        let root = mixed_projects();
        let clash = root.path().join("clash");
        std::fs::create_dir(&clash).expect("the project folder is created");
        let config = std::fs::read_to_string(fixture().join("delta/config.kdl")).expect("the fixture is readable");
        let second = "page id=\"other\" route=\"/characters/:name\" {\n    resource-detail id=\"$name\" title-property=\"name\"\n}\n";
        std::fs::write(clash.join("config.kdl"), format!("{config}\n{second}")).expect("config.kdl is written");
        std::fs::copy(fixture().join("delta/data.sql"), clash.join("data.sql")).expect("the fixture file is copied");

        let cpe = Cpe::from_sql_folders(&config_for(root.path()));
        let (status, _, _) = get(&cpe, "/delta/").await;
        assert_eq!(status, StatusCode::OK, "the other project is served");
        let (status, headers, _) = get(&cpe, "/clash/").await;
        assert_unavailable(status, &headers, "/clash/");
    }

    mod validation {
        use cpe_ports::FakeArchiveProjection;

        use super::config_for;
        use crate::activation::tests::{configs, projects, snapshot, things_of, things_with_narrative, THINGS};
        use crate::{validate, InputsCheck, ProjectOutcome, ProjectReport};

        /// The fixture config with a second page whose id is taken: a validation error.
        fn broken() -> String {
            format!("{}\npage id=\"home\" route=\"/again\"\n", things_of("0002"))
        }

        /// The fixture config under `0004`, labelling a property no Thing has: a validation
        /// warning.
        fn unused_label() -> String {
            format!(
                "{}\nlabels {{\n    property \"colour\" {{\n        en \"Colour\"\n        de \"Farbe\"\n    }}\n}}\n",
                things_of("0004")
            )
        }

        fn report<'a>(reports: &'a [ProjectReport], folder: &str) -> &'a ProjectReport {
            reports
                .iter()
                .find(|report| report.folder == folder)
                .unwrap_or_else(|| panic!("{folder} is reported: {reports:?}"))
        }

        /// `things` (0001) is valid, `broken` (0002) fails validation, `unknown` (0003) has no
        /// Ready token and `labelled` (0004) loads with a warning.
        fn validated() -> (tempfile::TempDir, crate::Validation) {
            let root = projects(&[
                ("things", "0001"),
                ("broken", "0002"),
                ("unknown", "0003"),
                ("labelled", "0004"),
            ]);
            let validation = validate(
                &config_for(root.path()),
                &FakeArchiveProjection::default()
                    .with_project(snapshot("0001", "Brass lamp"))
                    .with_project(snapshot("0002", "Brass lamp"))
                    .with_project(snapshot("0004", "Brass lamp")),
                &configs(&[
                    ("0001", THINGS),
                    ("0002", &broken()),
                    ("0003", &things_of("0003")),
                    ("0004", &unused_label()),
                ]),
                None,
            );
            (root, validation)
        }

        #[test]
        fn a_valid_project_is_served_a_broken_one_failed_with_its_report_and_one_without_a_token_unknown() {
            let (_root, validation) = validated();
            assert_eq!(validation.error, None);
            let reports = &validation.projects;

            let things = report(reports, "things");
            assert_eq!(things.shortcode.as_deref(), Some("0001"));
            assert_eq!(things.outcome, ProjectOutcome::Served { warnings: Vec::new() });

            let ProjectOutcome::Failed { report: text } = &report(reports, "broken").outcome else {
                panic!("broken fails: {reports:?}");
            };
            assert!(
                text.starts_with("0002/config.kdl:"),
                "the report is located in the config: {text}"
            );

            assert!(
                matches!(&report(reports, "unknown").outcome, ProjectOutcome::Unknown { reason } if reason.contains("0003")),
                "{reports:?}"
            );
            assert!(!validation.passes(), "a failed project fails the check");
        }

        #[test]
        fn a_served_projects_warnings_are_in_its_outcome() {
            let (_root, validation) = validated();
            let ProjectOutcome::Served { warnings } = &report(&validation.projects, "labelled").outcome else {
                panic!("labelled is served: {validation:?}");
            };
            assert_eq!(warnings.len(), 1, "{warnings:?}");
            assert!(
                warnings[0].starts_with("0004/config.kdl:") && warnings[0].contains("colour"),
                "{warnings:?}"
            );
        }

        #[test]
        fn a_folder_with_a_malformed_shortcode_is_failed_and_one_with_none_is_not_reported() {
            let root = projects(&[]);
            std::fs::create_dir(root.path().join("malformed")).expect("the folder is created");
            std::fs::write(root.path().join("malformed/SHORTCODE"), "08x3\n").expect("SHORTCODE is written");
            std::fs::create_dir(root.path().join("notes")).expect("the folder is created");
            let validation = validate(&config_for(root.path()), &FakeArchiveProjection::default(), &configs(&[]), None);

            let malformed = report(&validation.projects, "malformed");
            assert_eq!(malformed.shortcode, None);
            assert!(
                matches!(&malformed.outcome, ProjectOutcome::Failed { report } if report.contains("\"08x3\"")),
                "{malformed:?}"
            );
            assert!(
                validation.projects.iter().all(|report| report.folder != "notes"),
                "{validation:?}"
            );
        }

        #[test]
        fn only_unknown_projects_besides_the_served_pass_and_a_refused_configuration_fails() {
            let root = projects(&[("things", "0001"), ("unknown", "0003")]);
            let projection = FakeArchiveProjection::default().with_project(snapshot("0001", "Brass lamp"));
            let files = configs(&[("0001", THINGS)]);
            let validation = validate(&config_for(root.path()), &projection, &files, None);
            assert!(validation.passes(), "{validation:?}");

            let refused = crate::CpeConfig { base: "no-slash".to_owned(), ..config_for(root.path()) };
            let validation = validate(&refused, &projection, &files, None);
            assert!(validation.error.as_deref().is_some_and(|error| error.contains("CPE_BASE")));
            assert!(!validation.passes());
        }

        /// An inputs directory shipping, per `(shortcode, config, narrative files)`, that config
        /// and those files under `narrative/`.
        fn inputs(shipped: &[(&str, &str, &[&str])]) -> tempfile::TempDir {
            let root = tempfile::tempdir().expect("a temporary directory");
            for (shortcode, config, narrative) in shipped {
                let dir = root.path().join(shortcode);
                std::fs::create_dir_all(dir.join("narrative")).expect("the inputs folder is created");
                std::fs::write(dir.join("config.kdl"), config).expect("config.kdl is written");
                for name in *narrative {
                    std::fs::write(dir.join("narrative").join(name), "# A narrative\n")
                        .expect("the narrative is written");
                }
            }
            root
        }

        /// The data-free check of the inputs `shipped` for one project folder, `things`, declaring
        /// `0001`, which `sync` does not know: there is no stand-in data for it.
        fn checked(shipped: &[(&str, &str, &[&str])]) -> crate::Validation {
            let root = projects(&[("things", "0001")]);
            let inputs = inputs(shipped);
            validate(
                &config_for(root.path()),
                &FakeArchiveProjection::default(),
                &configs(&[]),
                Some(inputs.path()),
            )
        }

        fn failed_inputs(validation: &crate::Validation) -> &str {
            match &report(&validation.projects, "things").inputs {
                Some(InputsCheck::Failed { report }) => report,
                other => panic!("the inputs fail: {other:?}"),
            }
        }

        #[test]
        fn the_data_free_check_fails_on_shipped_inputs_whose_configuration_does_not_parse() {
            let validation = checked(&[("0001", "site { title \"unclosed\n", &[])]);
            assert!(failed_inputs(&validation).starts_with("0001/config.kdl"), "{validation:?}");
            assert!(!validation.passes());
        }

        #[test]
        fn the_data_free_check_needs_a_narratives_base_file_or_default_language_variant_only() {
            // The fixture's site declares "en" "de": "en" is its default language.
            let config = things_with_narrative("0001");
            let validation = checked(&[("0001", &config, &["home.de.md"])]);
            assert!(failed_inputs(&validation).contains("'home.md'"), "{validation:?}");
            assert!(!validation.passes());

            for held in [&["home.md"][..], &["home.en.md"]] {
                let validation = checked(&[("0001", &config, held)]);
                assert_eq!(
                    report(&validation.projects, "things").inputs,
                    Some(InputsCheck::Passed),
                    "{held:?}"
                );
                assert!(validation.passes(), "{validation:?}");
            }
        }

        #[test]
        fn the_data_free_check_refuses_a_narrative_name_the_deposited_files_refuse_even_when_shipped() {
            for name in ["my page.md", ".x.md"] {
                let config = things_with_narrative("0001").replace("home.md", name);
                let validation = checked(&[("0001", &config, &[name])]);
                assert!(
                    failed_inputs(&validation).contains(&format!("'{name}', which is not a file name")),
                    "{validation:?}"
                );
                assert!(!validation.passes());
            }
        }

        #[test]
        fn the_data_free_check_follows_no_symbolic_link_for_the_narrative_folder() {
            let root = projects(&[("things", "0001")]);
            let shipped = inputs(&[("0001", &things_with_narrative("0001"), &[])]);
            let elsewhere = tempfile::tempdir().expect("a temporary directory");
            std::fs::write(elsewhere.path().join("home.md"), "# Elsewhere\n").expect("the narrative is written");
            let narrative = shipped.path().join("0001/narrative");
            std::fs::remove_dir(&narrative).expect("the narrative folder is removed");
            std::os::unix::fs::symlink(elsewhere.path(), &narrative).expect("the link is created");
            let validation = validate(
                &config_for(root.path()),
                &FakeArchiveProjection::default(),
                &configs(&[]),
                Some(shipped.path()),
            );
            assert_eq!(failed_inputs(&validation), "0001/narrative is not a directory");
        }

        /// The report the full load gives for project `things` (0001) with `config` and stand-in
        /// data.
        fn fully_loaded(config: &str) -> String {
            let root = projects(&[("things", "0001")]);
            let validation = validate(
                &config_for(root.path()),
                &FakeArchiveProjection::default().with_project(snapshot("0001", "Brass lamp")),
                &configs(&[("0001", config)]),
                None,
            );
            match &report(&validation.projects, "things").outcome {
                ProjectOutcome::Failed { report } => report.clone(),
                other => panic!("the full load fails: {other:?}"),
            }
        }

        #[test]
        fn the_data_free_check_refuses_a_default_language_the_site_does_not_declare_as_the_full_load_does() {
            let config = THINGS.replace(
                "languages \"en\" \"de\"\n",
                "languages \"en\" \"de\"\n    default-language \"xx\"\n",
            );
            assert_ne!(config, THINGS, "the fixture declares its languages");
            let validation = checked(&[("0001", &config, &[])]);
            assert!(failed_inputs(&validation).contains("default-language 'xx'"), "{validation:?}");
            assert_eq!(failed_inputs(&validation), fully_loaded(&config));
            assert!(!validation.passes());
        }

        #[test]
        fn the_data_free_check_refuses_a_site_without_a_required_language_as_the_full_load_does() {
            let config = THINGS.replace("languages \"en\" \"de\"", "languages \"en\" \"fr\"");
            assert_ne!(config, THINGS, "the fixture declares its languages");
            let validation = checked(&[("0001", &config, &[])]);
            assert!(failed_inputs(&validation).contains("must include 'de'"), "{validation:?}");
            assert_eq!(failed_inputs(&validation), fully_loaded(&config));
            assert!(!validation.passes());
        }

        #[test]
        fn the_data_free_check_fails_when_the_mappings_shortcode_is_not_the_folders() {
            let validation = checked(&[("0001", &things_of("0002"), &[])]);
            assert!(
                failed_inputs(&validation).contains("declares shortcode 0002, but the folder's SHORTCODE is 0001"),
                "{validation:?}"
            );
            assert!(!validation.passes());
        }

        #[test]
        fn the_data_free_check_fails_on_a_folder_whose_shortcode_is_not_valid() {
            let root = projects(&[("things", "0001"), ("malformed", "08x3")]);
            let inputs = inputs(&[("0001", THINGS, &[])]);
            let validation = validate(
                &config_for(root.path()),
                &FakeArchiveProjection::default(),
                &configs(&[]),
                Some(inputs.path()),
            );
            assert_eq!(report(&validation.projects, "things").inputs, Some(InputsCheck::Passed));
            let malformed = report(&validation.projects, "malformed");
            assert!(matches!(malformed.outcome, ProjectOutcome::Failed { .. }), "{malformed:?}");
            assert_eq!(
                malformed.inputs, None,
                "a folder without a valid shortcode has no inputs to look up"
            );
            assert!(!validation.passes());
        }

        #[test]
        fn a_project_with_neither_stand_in_data_nor_shipped_inputs_passes() {
            let validation = checked(&[]);
            let things = report(&validation.projects, "things");
            assert!(matches!(things.outcome, ProjectOutcome::Unknown { .. }), "{things:?}");
            assert_eq!(things.inputs, Some(InputsCheck::NoneShipped));
            assert!(validation.passes(), "{validation:?}");
        }

        #[test]
        fn the_check_fails_with_no_project_folder_and_with_an_inputs_directory_that_is_not_there() {
            let empty = projects(&[]);
            let validation = validate(
                &config_for(empty.path()),
                &FakeArchiveProjection::default(),
                &configs(&[]),
                None,
            );
            assert!(
                validation
                    .error
                    .as_deref()
                    .is_some_and(|error| error.starts_with("no project folder")),
                "{validation:?}"
            );
            assert!(!validation.passes());

            let root = projects(&[("things", "0001")]);
            let missing = empty.path().join("inputs");
            let validation = validate(
                &config_for(root.path()),
                &FakeArchiveProjection::default(),
                &configs(&[]),
                Some(&missing),
            );
            assert!(
                validation
                    .error
                    .as_deref()
                    .is_some_and(|error| error.contains("missing or not a directory")),
                "{validation:?}"
            );
            assert!(!validation.passes());
        }
    }

    /// The names of the other CPE crates. `cpe_ports` is not among them: its
    /// types are the one thing of CPE a host may see beside this crate's own.
    const OTHER_CPE_CRATES: &[&str] = &[
        "cpe_core",
        "cpe_store",
        "cpe_store_build",
        "cpe_web",
        "cpe_components",
        "cpe_image_viewer",
    ];

    /// The one parameter a `pub` signature may name another CPE crate in, and the signatures that
    /// may hold it (see the crate doc).
    const BOUNDARY_EXCEPTION: (&[&str], &str) = (
        &["pub fn activate_with_hooks(", "pub fn follow_with_hooks("],
        "hooks: &[cpe_store_build::hook::Hook]",
    );

    /// The other CPE crates `signature` names, outside the one parameter the boundary allows.
    fn forbidden_names(signature: &str) -> Vec<&'static str> {
        let (functions, parameter) = BOUNDARY_EXCEPTION;
        let checked = if functions.iter().any(|function| signature.starts_with(function)) {
            signature.replacen(parameter, "", 1)
        } else {
            signature.to_owned()
        };
        OTHER_CPE_CRATES.iter().copied().filter(|name| checked.contains(name)).collect()
    }

    /// `source` up to its test module, without comment lines.
    fn production_lines(source: &str) -> Vec<&str> {
        source
            .lines()
            .take_while(|line| !line.starts_with("#[cfg(test)]"))
            .filter(|line| !line.trim_start().starts_with("//"))
            .collect()
    }

    /// Every `pub` item of a file, each as the text from `pub` to the `{` or
    /// `;` that ends its signature.
    fn pub_signatures(lines: &[&str]) -> Vec<String> {
        let mut signatures = Vec::new();
        let mut current: Option<String> = None;
        for line in lines {
            let trimmed = line.trim();
            if current.is_none() && trimmed.starts_with("pub ") {
                current = Some(String::new());
            }
            if let Some(signature) = current.as_mut() {
                signature.push_str(trimmed);
                signature.push(' ');
                let is_field = !signature.starts_with("pub fn ") && signature.contains(':');
                if trimmed.ends_with('{') || trimmed.ends_with(';') || (is_field && trimmed.ends_with(',')) {
                    signatures.extend(current.take());
                }
            }
        }
        signatures
    }

    /// A text check over the two files that hold every `pub` item of the
    /// crate. It is sound because neither imports another CPE crate with
    /// `use` (asserted below), so a signature can only name such a type by
    /// its full path.
    #[test]
    fn no_pub_item_names_another_cpe_crate() {
        let lib = include_str!("lib.rs");
        let config = include_str!("config.rs");

        let lib_lines = production_lines(lib);
        for line in &lib_lines {
            let line = line.trim();
            assert!(
                !line.starts_with("pub mod "),
                "a public module would publish all its items: {line}"
            );
            assert!(
                !line.starts_with("pub use ") || line == "pub use config::CpeConfig;",
                "a re-export this test does not read: {line}"
            );
        }

        let mut signatures = 0;
        for (file, lines) in [("lib.rs", lib_lines), ("config.rs", production_lines(config))] {
            for line in &lines {
                let line = line.trim();
                let is_use = line.starts_with("use ") || (line.starts_with("pub") && line.contains(" use "));
                assert!(
                    !(is_use && line.contains("cpe_")),
                    "{file} imports a CPE crate, which hides its types from this test: {line}"
                );
                let is_trait_impl = line.starts_with("impl") && line.contains(" for ");
                assert!(
                    !(is_trait_impl && OTHER_CPE_CRATES.iter().any(|name| line.contains(name))),
                    "{file}: a trait impl is public API and names another CPE crate: {line}"
                );
            }
            for signature in pub_signatures(&lines) {
                signatures += 1;
                let names = forbidden_names(&signature);
                assert!(names.is_empty(), "{file}: a pub item names {names:?}: {signature}");
            }
        }
        assert!(signatures > 0, "the pub items were not found");
    }

    #[test]
    fn the_signature_reader_sees_a_forbidden_type() {
        let lines = [
            "impl Cpe {",
            "    pub fn project(",
            "        &self,",
            "    ) -> cpe_web::project::Project {",
            "    }",
            "}",
        ];
        let signatures = pub_signatures(&lines);
        assert_eq!(signatures.len(), 1);
        assert!(signatures[0].contains("cpe_web"), "{signatures:?}");
    }

    #[test]
    fn the_boundary_exception_is_the_hooks_parameter_alone() {
        let lines = [
            "    pub fn activate_with_hooks(",
            "        &self,",
            "        hooks: &[cpe_store_build::hook::Hook],",
            "        project: cpe_web::project::Project,",
            "    ) {",
        ];
        let signatures = pub_signatures(&lines);
        assert_eq!(signatures.len(), 1);
        assert_eq!(forbidden_names(&signatures[0]), ["cpe_web"]);

        // `cpe_store` is a prefix of `cpe_store_build`, so both are found.
        let elsewhere = "pub fn activate_more(&self, hooks: &[cpe_store_build::hook::Hook]) {";
        assert!(forbidden_names(elsewhere).contains(&"cpe_store_build"));
        let twice =
            "pub fn activate_with_hooks(hooks: &[cpe_store_build::hook::Hook], more: &[cpe_store_build::hook::Hook]) {";
        assert!(forbidden_names(twice).contains(&"cpe_store_build"));
        for allowed in [
            "pub fn activate_with_hooks( &self, hooks: &[cpe_store_build::hook::Hook], ) {",
            "pub fn follow_with_hooks( &self, retry_after: Duration, hooks: &[cpe_store_build::hook::Hook], ) {",
        ] {
            assert!(forbidden_names(allowed).is_empty(), "{allowed}");
        }
    }
}
