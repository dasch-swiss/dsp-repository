//! `serve()`, `shutdown_signal`, and the setup of CPE that `serve` and `validate` share.

use std::collections::BTreeSet;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use cpe_server::Cpe;
use datei_server::{Datei, DateiConfig};
use dpe_server::Dpe;

/// The directory of `sync`'s data when `SYNC_DATA_DIR` is not set: the
/// committed one, relative to the repository root, where a local run starts.
const DEFAULT_SYNC_DATA_DIR: &str = "areas/access/sync/data";

/// The directory of `media`'s data when `MEDIA_DATA_DIR` is not set: the
/// committed one, relative to the repository root, where a local run starts.
const DEFAULT_MEDIA_DATA_DIR: &str = "areas/access/media/data";

/// The directory a data variable names, `default` when it is unset or empty: a deployment that
/// passes an empty value (a compose file's `${VAR}` of an unset variable) means "not set".
fn data_dir(value: Option<String>, default: &str) -> String {
    value.filter(|value| !value.is_empty()).unwrap_or_else(|| default.to_owned())
}

/// The interval the poll variable `name` names in seconds, given its `value`. Unset or empty is
/// `default`; `0` or a value that is not a whole number of seconds is logged and `default`, never a
/// stop.
fn poll_interval(name: &str, value: Option<&str>, default: Duration) -> Duration {
    match value.filter(|value| !value.is_empty()) {
        None => default,
        Some(value) => match value.parse::<u64>() {
            Ok(secs) if secs > 0 => Duration::from_secs(secs),
            _ => {
                tracing::warn!(
                    variable = name,
                    value,
                    default_secs = default.as_secs(),
                    "{name} is not a positive whole number of seconds: the default is used"
                );
                default
            }
        },
    }
}

/// What CPE runs on in both verbs: its configuration, from `cpe.toml` and `CPE_*`, and the data
/// directories of its two ports, from `SYNC_DATA_DIR` and `MEDIA_DATA_DIR`.
pub(crate) struct CpeSetup {
    pub(crate) config: cpe_server::CpeConfig,
    pub(crate) sync_data_dir: String,
    pub(crate) media_data_dir: String,
}

/// [`CpeSetup`] from the environment. Cannot fail: a configuration CPE refuses is kept, with its
/// reason, for CPE to report.
pub(crate) fn cpe_setup_from_env() -> CpeSetup {
    CpeSetup {
        config: cpe_server::CpeConfig::load(),
        sync_data_dir: data_dir(std::env::var("SYNC_DATA_DIR").ok(), DEFAULT_SYNC_DATA_DIR),
        media_data_dir: data_dir(std::env::var("MEDIA_DATA_DIR").ok(), DEFAULT_MEDIA_DATA_DIR),
    }
}

/// How long CPE and DaTEI each wait before they try a failed re-activation or rebuild once more,
/// in intervals of the poll that announces to them.
const RETRY_AFTER_POLLS: u32 = 10;

/// `ACCESS_HIDDEN_PROJECTS`, split, trimmed and upper-cased; the entries that are
/// not a shortcode come back separately, as written but trimmed, for the caller to log.
/// Unset, empty and blank all mean no Hidden project.
fn parse_hidden_projects(value: Option<&str>) -> (BTreeSet<String>, Vec<String>) {
    let mut hidden = BTreeSet::new();
    let mut rejected = Vec::new();
    for entry in value
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
    {
        let shortcode = entry.to_ascii_uppercase();
        if cpe_ports::is_shortcode(&shortcode) {
            hidden.insert(shortcode);
        } else {
            rejected.push(entry.to_owned());
        }
    }
    (hidden, rejected)
}

/// The Access Area's one list of Hidden projects, from `ACCESS_HIDDEN_PROJECTS`, for each
/// capability that presents projects: CPE and DaTEI; not DPE, whose
/// metadata record is public by design. A bad entry, or a value that is not UTF-8, is
/// ignored and logged, and never stops the binary.
fn hidden_projects_from_env() -> BTreeSet<String> {
    let value = match std::env::var("ACCESS_HIDDEN_PROJECTS") {
        Ok(value) => Some(value),
        Err(std::env::VarError::NotPresent) => None,
        Err(std::env::VarError::NotUnicode(_)) => {
            tracing::warn!("ACCESS_HIDDEN_PROJECTS is not UTF-8 and is ignored: no project is hidden");
            None
        }
    };
    let (hidden, rejected) = parse_hidden_projects(value.as_deref());
    for entry in &rejected {
        tracing::warn!(
            entry = entry.as_str(),
            "ACCESS_HIDDEN_PROJECTS: an entry is not a shortcode and is ignored"
        );
    }
    if hidden.is_empty() {
        tracing::info!("hidden projects: none");
    } else {
        let listed: Vec<&str> = hidden.iter().map(String::as_str).collect();
        tracing::info!("hidden projects: {}", listed.join(", "));
    }
    hidden
}

/// The app the composition root serves, and which presenting capabilities are in it.
pub(crate) struct App {
    pub(crate) router: Router,
    pub(crate) cpe: bool,
    pub(crate) datei: bool,
}

/// The app the composition root serves over DPE's router, with CPE and DaTEI each mounted at its
/// base when it can be.
///
/// A capability is left out without a base (`CPE_BASE` unset or refused by CPE; DaTEI not
/// given): `nest` panics on an empty path, and a capability at the root would answer DPE's
/// paths. It is left out too when the app cannot be built with it at its base: axum panics on
/// two handlers for one path and method, and no base may stop the binary. Each mount is tried
/// inside its own `catch_unwind` on a clone of the router before it, with the whole app built
/// once over it, as a route declared after the mount can be the one that collides; so a mount
/// that panics leaves the others serving. A panic of the build with neither is the binary's own.
fn app(dpe: Router, cpe: &Cpe, datei: Option<&Datei>) -> App {
    let mut capabilities = Router::new().merge(dpe);
    let cpe_is_mounted =
        !cpe.base().is_empty() && try_mount("CPE_BASE", cpe.base(), &mut capabilities, |router| mount_cpe(router, cpe));
    let datei_is_mounted = datei.is_some_and(|datei| {
        try_mount("DATEI_BASE", datei.base().as_str(), &mut capabilities, |router| {
            mount(router, datei.base().as_str(), datei.router(), datei.router())
        })
    });
    App {
        router: assemble(capabilities),
        cpe: cpe_is_mounted,
        datei: datei_is_mounted,
    }
}

/// Replaces `capabilities` with `mount` of it when the app builds over the result, and says
/// whether it did; a panic is logged naming `variable` and `base`, and leaves `capabilities` as
/// it was.
fn try_mount(variable: &str, base: &str, capabilities: &mut Router, mount: impl FnOnce(Router) -> Router) -> bool {
    use std::panic::{catch_unwind, AssertUnwindSafe};

    let before = capabilities.clone();
    match catch_unwind(AssertUnwindSafe(|| {
        let mounted = mount(before);
        let _ = assemble(mounted.clone());
        mounted
    })) {
        Ok(mounted) => {
            *capabilities = mounted;
            true
        }
        Err(panic) => {
            let reason = panic
                .downcast_ref::<String>()
                .map(String::as_str)
                .or_else(|| panic.downcast_ref::<&str>().copied())
                .unwrap_or("the router's build panicked");
            tracing::error!(
                variable,
                base,
                reason,
                "the router's build with a capability at {variable} panicked: it is not mounted, and the others are served"
            );
            false
        }
    }
}

/// Assembles the app over the capabilities' routes: compression, the OTel layers and the
/// baseline headers, then the untraced routes. Panics where a route collides.
///
/// Kept separate from `serve()` (which does I/O and process-global setup) so
/// the traced/untraced route order — routes declared after `.layer()` are not
/// wrapped by it — is unit-testable.
fn assemble(capabilities: Router) -> Router {
    use axum::http::{header, HeaderValue, StatusCode};
    use axum::routing::get;
    use axum_tracing_opentelemetry::middleware::{OtelAxumLayer, OtelInResponseLayer};
    use tower_http::compression::predicate::{DefaultPredicate, NotForContentType, Predicate};
    use tower_http::compression::CompressionLayer;
    use tower_http::set_header::SetResponseHeaderLayer;

    capabilities
        // --- Compression ---
        // The Access Area's one compression layer: no capability compresses its own answers.
        // gzip and brotli, as the client accepts; fonts are compressed already, and the default
        // predicate leaves out images, server-sent events and tiny bodies.
        .layer(
            CompressionLayer::new().compress_when(DefaultPredicate::new().and(NotForContentType::const_new("font/"))),
        )
        // --- OTel layers ---
        // Axum layers wrap in reverse declaration order:
        // - OtelInResponseLayer (declared first) runs INNER — injects traceparent into response headers
        // - OtelAxumLayer (declared second) runs OUTER — creates the server span from the request
        .layer(OtelInResponseLayer)
        .layer(OtelAxumLayer::default())
        // --- Baseline headers ---
        // `if_not_present`: an answer's own policy (CPE's on its SVGs) is kept. Neither directive
        // restricts scripts, styles, images or connections, so no page can break.
        .layer(SetResponseHeaderLayer::if_not_present(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        ))
        .layer(SetResponseHeaderLayer::if_not_present(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static("base-uri 'self'; object-src 'none'"),
        ))
        // --- Untraced routes ---
        // Routes declared AFTER .layer() calls are NOT wrapped by those layers.
        .route("/healthz", get(|| async { StatusCode::OK }))
        .route(
            "/version",
            get(|| async { ([(header::CACHE_CONTROL, "no-store")], access_version::VERSION) }),
        )
        .route(
            "/telemetry/collect",
            // "dpe" names the OTel instrumentation scope (`dpe.browser`) the
            // dashboards filter on: DPE's telemetry identity, not this crate's
            // name. Do not change it.
            shared_telemetry::collector::collect_route("dpe", dpe_server::normalize_page_url).layer({
                use shared_rate_limit::RightmostXffKeyExtractor;
                use tower_governor::governor::GovernorConfigBuilder;
                use tower_governor::GovernorLayer;

                let governor_conf = GovernorConfigBuilder::default()
                    .per_second(1)
                    .burst_size(10)
                    .key_extractor(RightmostXffKeyExtractor)
                    .finish()
                    .expect("GovernorConfig should build with valid defaults");
                GovernorLayer { config: std::sync::Arc::new(governor_conf) }
            }),
        )
}

/// `router` with CPE's routes under [`Cpe::base`], the one source of that path: CPE writes it
/// in front of every link it renders. CPE's request spans are named by its route (CPE's router
/// is one fallback, so the OTel layer sees no route of its own).
fn mount_cpe(router: Router, cpe: &Cpe) -> Router {
    let root = cpe.router();
    let traced = root.clone().layer(axum::middleware::from_fn(name_span_by_cpe_route));
    mount(router, cpe.base(), root, traced)
}

/// `router` with a capability's router nested at `base`, `traced` answering below it and
/// `root`, the same router without request-naming layers, answering `<base>/`.
///
/// Nested, never merged: a capability's router ends in a fallback of its own, as DPE's does,
/// and two routers with a fallback each cannot be merged. A fallback is no route, so nesting it
/// collides with none, and a route `router` has under the base still answers.
///
/// Panics on an empty base, and when `router` has a route for `<base>/` that answers every
/// method, as the one declared here does.
fn mount(router: Router, base: &str, root: Router, traced: Router) -> Router {
    use axum::extract::{MatchedPath, Request};
    use axum::http::Uri;

    router.nest(base, traced).route(
        // `nest` matches the base and what follows `<base>/`, and not
        // `<base>/` itself, which would fall through to DPE.
        &format!("{base}/"),
        axum::routing::any(move |mut request: Request| {
            let root = root.clone();
            async move {
                // The capability's router takes the path below the base, as from `nest`:
                // here its root, with the request's query. A query that a
                // URI was parsed with parses again, so `None` is no query.
                let below = request.uri().query().and_then(|query| format!("/?{query}").parse().ok());
                *request.uri_mut() = below.unwrap_or(Uri::from_static("/"));
                // This route's own match, which the capability would report as a route of its own.
                request.extensions_mut().remove::<MatchedPath>();
                // A router's error type is `Infallible`.
                let Ok(response) = tower::ServiceExt::oneshot(root, request).await;
                response
            }
        }),
    )
}

/// Names the request span by the route of CPE that answered. To the OTel
/// layer CPE is one service, so it names every CPE request by its method alone.
///
/// The name is set on the OpenTelemetry span: `tracing-opentelemetry` drops a
/// recorded `otel.name` once the span has been entered. `http.route` stays as
/// the layer set it, empty: a second record adds a second attribute of that
/// key.
async fn name_span_by_cpe_route(
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    use opentelemetry::trace::TraceContextExt;
    use tracing_opentelemetry::OpenTelemetrySpanExt;

    let method = request.method().clone();
    let response = next.run(request).await;
    if let Some(route) = response.extensions().get::<cpe_server::MatchedRoute>() {
        tracing::Span::current()
            .context()
            .span()
            .update_name(format!("{method} {}", route.as_str()));
    }
    response
}

/// Starts CPE's activation on the blocking pool and returns at once: reading
/// the ports takes seconds, and CPE answers 503 until it is done. The task ends
/// with the first activation; CPE follows `projection`'s announcements on a
/// thread of its own from then on.
fn activate_in_background(
    cpe: &Cpe,
    projection: impl cpe_ports::ArchiveProjection + 'static,
    files: impl cpe_ports::DepositedFiles + 'static,
    retry_after: Duration,
) -> tokio::task::JoinHandle<()> {
    let cpe = cpe.clone();
    tokio::task::spawn_blocking(move || cpe.follow(Arc::new(projection), Arc::new(files), retry_after))
}

/// The paths DaTEI's base may neither be nor sit under: DPE's, the binary's own routes and the ARK
/// resolver's.
const NOT_DATEIS: [&str; 5] = ["/dpe", "/healthz", "/version", "/telemetry", "/ark:"];

/// Why DaTEI may not be mounted at `base` beside CPE at `cpe_base` (empty: no CPE), or `None`.
fn datei_base_refusal(base: &str, cpe_base: &str) -> Option<String> {
    let at_or_under = |path: &str| {
        base.strip_prefix(path)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    };
    NOT_DATEIS
        .iter()
        .copied()
        .chain((!cpe_base.is_empty()).then_some(cpe_base))
        .find(|path| at_or_under(path))
        .map(|path| format!("DATEI_BASE is {path} or a path under it"))
}

/// DaTEI's configuration, or `None` when DaTEI is not to be mounted: `DATEI_BASE` unset or empty,
/// a configuration DaTEI refuses, or a base [`datei_base_refusal`] refuses. Each is logged; none
/// stops the binary.
fn datei_config(from_env: Result<Option<DateiConfig>, String>, cpe_base: &str) -> Option<DateiConfig> {
    match from_env {
        Ok(None) => {
            tracing::warn!("DATEI_BASE is not set: DaTEI is not mounted");
            None
        }
        Err(reason) => {
            tracing::error!(reason, "DaTEI's configuration is refused: DaTEI is not mounted");
            None
        }
        Ok(Some(config)) => match datei_base_refusal(config.base.as_str(), cpe_base) {
            Some(reason) => {
                tracing::error!(
                    datei_base = config.base.as_str(),
                    reason,
                    "DATEI_BASE is refused: DaTEI is not mounted"
                );
                None
            }
            None => Some(config),
        },
    }
}

/// The hidden set as DaTEI takes it. [`parse_hidden_projects`] keeps only shortcodes, so every
/// entry parses.
fn datei_hidden(hidden: &BTreeSet<String>) -> BTreeSet<datei_ports::Shortcode> {
    hidden.iter().filter_map(|shortcode| shortcode.parse().ok()).collect()
}

/// Starts DaTEI's activation and returns at once: once `cpe_activation`, CPE's first activation,
/// has ended (at once without one, and also when it panicked), `Datei::activate` runs on the
/// blocking pool, so a rebuild never competes with CPE's for memory. After start-up it follows the
/// port's announcements until `shutdown` is set, which stops it at its next cancellation check;
/// the runtime waits for it at exit.
fn activate_datei_in_background(
    datei: Arc<Datei>,
    cpe_activation: Option<tokio::task::JoinHandle<()>>,
    files: Arc<dyn datei_ports::DateiFiles>,
    names: Arc<dyn datei_ports::ProjectNames>,
    shutdown: Arc<AtomicBool>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        if let Some(cpe_activation) = cpe_activation {
            if let Err(error) = cpe_activation.await {
                tracing::error!(%error, "CPE's first activation did not end normally; DaTEI activates now");
            }
        }
        let activation = tokio::task::spawn_blocking(move || datei.activate(files, names, shutdown));
        if let Err(error) = activation.await {
            tracing::error!(%error, "DaTEI's activation did not end normally");
        }
    })
}

/// Sets DaTEI's shutdown flag when dropped. DaTEI's activation returns only once the flag is set
/// (or its port drops the listener), and the runtime waits for it at exit, so `serve` holds one to
/// end it however `serve` ends, a panic included.
struct ShutdownOnDrop(Arc<AtomicBool>);

impl Drop for ShutdownOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

#[tokio::main]
pub(crate) async fn serve() -> ExitCode {
    // Before OTel init, so a panic during init is captured.
    crate::observability::install_tracing_panic_hook();

    let (logger_provider, _otel_guard) = crate::observability::init_otel();

    let _pyroscope_agent = crate::observability::init_pyroscope();

    let dpe_config = dpe_server::DpeConfig::load().expect("failed to load DPE configuration");
    tracing::info!(data_dir = %dpe_config.data_dir.display(), "DPE configuration loaded");

    if let Some(ref site_id) = dpe_config.fathom_site_id {
        tracing::info!(fathom_site_id = %site_id, "Fathom Analytics enabled");
    }

    if let Some(ref url) = dpe_config.ark_resolver_base_url {
        tracing::info!(
            ark_resolver_base_url = %url,
            "this deployment publishes ARKs that resolve to itself, and serves the /ark:/ resolver"
        );
    }

    if dpe_config.show_placeholder_values {
        tracing::info!("Placeholder values (MISSING/CALCULATED) will be shown in the UI");
    }

    let dpe = Dpe::new(&dpe_config);
    tokio::task::spawn_blocking({
        let dpe = dpe.clone();
        move || dpe.warm()
    });

    // None of these calls can fail: a CPE or a DaTEI that cannot be served must not stop DPE.
    let CpeSetup { config: mut cpe_config, sync_data_dir, media_data_dir } = cpe_setup_from_env();
    let hidden = hidden_projects_from_env();
    let datei_hidden = datei_hidden(&hidden);
    cpe_config.hidden_shortcodes = hidden;
    let cpe = Cpe::new(&cpe_config);

    let addr: std::net::SocketAddr = std::env::var("DPE_SITE_ADDR")
        .unwrap_or_else(|_| "127.0.0.1:4000".to_string())
        .parse()
        .expect("invalid site address (DPE_SITE_ADDR)");
    let sync_poll = poll_interval(
        "SYNC_POLL_SECS",
        std::env::var("SYNC_POLL_SECS").ok().as_deref(),
        sync_store::DEFAULT_POLL_INTERVAL,
    );
    let media_poll = poll_interval(
        "MEDIA_POLL_SECS",
        std::env::var("MEDIA_POLL_SECS").ok().as_deref(),
        media_store::DEFAULT_POLL_INTERVAL,
    );
    let datei = datei_config(
        DateiConfig::from_env(datei_hidden, media_poll.saturating_mul(RETRY_AFTER_POLLS)),
        cpe.base(),
    )
    .map(|config| Arc::new(Datei::new(&config)));

    let App { router: app, cpe: cpe_is_mounted, datei: datei_is_mounted } = app(dpe.router(), &cpe, datei.as_deref());
    let shutdown = Arc::new(AtomicBool::new(false));
    let _shutdown_on_drop = ShutdownOnDrop(shutdown.clone());

    tracing::info!("listening on http://{}", &addr);
    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .unwrap_or_else(|e| panic!("failed to bind to {addr}: {e}"));

    // After the bind: the port takes connections before CPE or DaTEI reads anything.
    let datei_files = media_store::LiveDateiFiles::new(&media_data_dir).with_poll_interval(media_poll);
    let mut cpe_activation = None;
    if !cpe_is_mounted {
        // A base that CPE refused is logged by CPE, and one that cannot be
        // mounted by `app`, each with the reason.
        if cpe_config.base.is_empty() {
            tracing::warn!("CPE_BASE is not set: CPE is not mounted, and DPE is served alone");
        }
    } else {
        if !std::path::Path::new(&sync_data_dir).is_dir() {
            tracing::warn!(
                sync_data_dir = sync_data_dir.as_str(),
                "SYNC_DATA_DIR names no directory: every project of CPE's will fail to load and answer 503"
            );
        }
        if !std::path::Path::new(&media_data_dir).is_dir() {
            tracing::warn!(
                media_data_dir = media_data_dir.as_str(),
                "MEDIA_DATA_DIR names no directory: every project of CPE's will fail to load and answer 503"
            );
        }
        tracing::info!(
            cpe_base = cpe.base(),
            projects_dir = %cpe_config.projects_dir.display(),
            sync_data_dir = sync_data_dir.as_str(),
            media_data_dir = media_data_dir.as_str(),
            "CPE is mounted and activates in the background"
        );
        cpe_activation = Some(activate_in_background(
            &cpe,
            sync_store::LiveArchiveProjection::new(sync_data_dir).with_poll_interval(sync_poll),
            media_store::LiveDepositedFiles::new(&media_data_dir),
            sync_poll.saturating_mul(RETRY_AFTER_POLLS),
        ));
    }
    if let Some(datei) = datei.filter(|_| datei_is_mounted) {
        if !std::path::Path::new(&media_data_dir).is_dir() {
            tracing::warn!(
                media_data_dir = media_data_dir.as_str(),
                "MEDIA_DATA_DIR names no directory: DaTEI lists no project"
            );
        }
        tracing::info!(
            datei_base = datei.base().as_str(),
            media_data_dir = media_data_dir.as_str(),
            "DaTEI is mounted and activates in the background, after CPE's first activation"
        );
        activate_datei_in_background(
            datei,
            cpe_activation,
            Arc::new(datei_files),
            Arc::new(dpe.project_names()),
            shutdown.clone(),
        );
    }

    axum::serve(listener, app.into_make_service_with_connect_info::<std::net::SocketAddr>())
        // DaTEI's flag is set as the signal arrives, so a build in progress stops at its next
        // cancellation check while the connections drain; the runtime waits for it at exit.
        .with_graceful_shutdown(async move {
            shutdown_signal().await;
            shutdown.store(true, Ordering::SeqCst);
        })
        .await
        .expect("server exited with error");

    // Blocking I/O (thread joins, uploads, OTLP flush): run via spawn_blocking so the
    // Tokio runtime does not deadlock.
    tokio::task::spawn_blocking(move || {
        if let Some(agent) = _pyroscope_agent {
            if let Ok(ready) = agent.stop() {
                ready.shutdown();
            }
        }
        // Flush OTel logs before dropping the trace/metrics guard — log records
        // may reference trace context that becomes invalid after guard drop.
        if let Some(provider) = logger_provider {
            let _ = provider.force_flush();
            let _ = provider.shutdown();
        }
        drop(_otel_guard);
    })
    .await
    .ok();

    ExitCode::SUCCESS
}

async fn shutdown_signal() {
    let ctrl_c = async {
        tokio::signal::ctrl_c().await.expect("failed to install Ctrl+C handler");
    };

    #[cfg(unix)]
    let terminate = async {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("failed to install SIGTERM handler")
            .recv()
            .await;
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }

    tracing::info!("shutdown signal received, flushing telemetry");
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::BTreeSet;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{mpsc, Arc, Mutex, OnceLock, PoisonError};
    use std::time::Duration;

    use axum::body::Body;
    use axum::extract::Request;
    use axum::http::{header, HeaderMap, StatusCode};
    use axum::Router;
    use cpe_ports::{
        ArchiveProjection, ClassIri, DataArk, DepositedFiles, FakeArchiveProjection, FakeDepositedFiles,
        ProjectSnapshot, ProjectionError, PropertyIri, Resource, ResourceIri, Value, ValueKind, DATA_ARK_PREFIX,
    };
    use cpe_server::{Cpe, CpeConfig};
    use datei_ports::{DateiFiles, FileSource, LogicalPath, PortError, ProjectNames, Shortcode};
    use datei_ports_fake::{FakeDateiFiles, FakeProjectNames, Unannounced};
    use datei_server::{Datei, DateiConfig};
    use media_store::LiveDepositedFiles;
    use sync_store::LiveArchiveProjection;
    use tower::ServiceExt;

    use super::{
        activate_datei_in_background, activate_in_background, data_dir, datei_base_refusal, datei_config,
        parse_hidden_projects, poll_interval, ShutdownOnDrop, DEFAULT_MEDIA_DATA_DIR, DEFAULT_SYNC_DATA_DIR,
    };

    const BASE: &str = "/cpe";

    /// What CPE's own not-found page says, and no page of DPE.
    const CPE_NOT_FOUND: &str = "This address does not name a project.";

    /// A `DpeConfig` pointing at the committed data and public dirs, resolved
    /// relative to this crate's manifest dir so the test does not depend on
    /// the process's working directory.
    fn test_dpe_config() -> dpe_server::DpeConfig {
        dpe_server::DpeConfig {
            data_dir: concat!(env!("CARGO_MANIFEST_DIR"), "/../dpe/server/data").into(),
            public_dir: concat!(env!("CARGO_MANIFEST_DIR"), "/../dpe/public").into(),
            ..dpe_server::DpeConfig::default()
        }
    }

    fn dpe() -> dpe_server::Dpe {
        dpe_server::Dpe::new(&test_dpe_config())
    }

    fn app(dpe: &dpe_server::Dpe, cpe: &Cpe) -> axum::Router {
        super::app(dpe.router(), cpe, None).router
    }

    fn repository_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
    }

    pub(crate) fn cpe_config(projects_dir: &Path, base: &str) -> CpeConfig {
        let mut config = CpeConfig::default();
        config.projects_dir = projects_dir.to_owned();
        config.base = base.to_owned();
        config
    }

    /// A project built from archive project `0001`.
    pub(crate) const THINGS: &str = r#"
site {
    title "Things Fixture"
    languages "en" "de"
}
page id="home" route="/"
page id="thing" route="/things/:id" {
    resource-detail id="$id" title-property="name" {
        show-properties "name"
    }
}
remodel {
    shortcode "0001"
    class "Thing" iri="http://www.knora.org/ontology/0001/things#Thing" {
        id from="iri"
        property "name" iri="http://www.knora.org/ontology/0001/things#hasName" type="text"
    }
}
"#;

    /// The snapshot of a Things project: `0001`, or another shortcode whose config is
    /// [`THINGS`] with that shortcode.
    pub(crate) fn things_snapshot(shortcode: &str) -> ProjectSnapshot {
        ProjectSnapshot {
            shortcode: shortcode.to_owned(),
            resources: vec![Resource {
                iri: ResourceIri(format!("http://rdfh.ch/{shortcode}/lamp")),
                ark: DataArk(format!("{DATA_ARK_PREFIX}{shortcode}/lamp")),
                class: ClassIri("http://www.knora.org/ontology/0001/things#Thing".to_owned()),
                label: "Brass lamp".to_owned(),
                values: vec![Value {
                    property: PropertyIri("http://www.knora.org/ontology/0001/things#hasName".to_owned()),
                    uuid: Some("v1".to_owned()),
                    kind: ValueKind::Text { text: "Brass lamp".to_owned(), lang: None },
                }],
                file: None,
                part_of: Vec::new(),
                seqnum: None,
                annotation: None,
            }],
            list_nodes: Vec::new(),
        }
    }

    /// A projects folder with one Things project per `(id, shortcode)`, each a folder holding
    /// its `SHORTCODE`.
    pub(crate) fn projects_folder(projects: &[(&str, &str)]) -> tempfile::TempDir {
        let root = tempfile::tempdir().expect("a temporary directory");
        for (id, shortcode) in projects {
            let dir = root.path().join(id);
            std::fs::create_dir(&dir).expect("the project folder is created");
            std::fs::write(dir.join("SHORTCODE"), shortcode).expect("SHORTCODE is written");
        }
        root
    }

    /// The deposited files of the Things projects `0001`, `0002` and `0003`: each one's config.
    /// `0001` is titled "Things Fixture", and every other "Other Fixture <shortcode>", so two
    /// served projects can be told apart.
    fn things_files() -> FakeDepositedFiles {
        ["0001", "0002", "0003"]
            .into_iter()
            .fold(FakeDepositedFiles::default(), |files, shortcode| {
                let mut config = THINGS.replace("shortcode \"0001\"", &format!("shortcode \"{shortcode}\""));
                if shortcode != "0001" {
                    config = config.replace("\"Things Fixture\"", &format!("\"Other Fixture {shortcode}\""));
                }
                files.with_file(shortcode, "config.kdl", config)
            })
    }

    /// CPE at `base` over the project `folders` (folder, shortcode), of which 0001 and 0003
    /// are served and 0002 fails, and `hidden` the shortcodes of the Hidden projects. The
    /// folder is returned to keep it for the test's length.
    fn activated(base: &str, folders: &[(&str, &str)], hidden: &[&str]) -> (tempfile::TempDir, Cpe) {
        let root = projects_folder(folders);
        let mut config = cpe_config(root.path(), base);
        config.hidden_shortcodes = hidden.iter().map(|&shortcode| shortcode.to_owned()).collect();
        let cpe = Cpe::new(&config);
        cpe.activate(
            &FakeArchiveProjection::default()
                .with_project(things_snapshot("0001"))
                .with_project(things_snapshot("0003"))
                .with_unavailable("0002"),
            &things_files(),
        );
        (root, cpe)
    }

    /// CPE at `base` with `things` (0001) and `other` (0003) served and `offline` (0002)
    /// failed, and `hidden` the shortcodes of the Hidden projects.
    fn things_other_and_offline(base: &str, hidden: &[&str]) -> (tempfile::TempDir, Cpe) {
        activated(base, &[("things", "0001"), ("other", "0003"), ("offline", "0002")], hidden)
    }

    /// CPE at `base` with `things` served and `offline` failed, nothing hidden.
    fn things_and_offline(base: &str) -> (tempfile::TempDir, Cpe) {
        activated(base, &[("things", "0001"), ("offline", "0002")], &[])
    }

    /// Incunabula from the committed folder and data, activated once.
    fn incunabula() -> &'static Cpe {
        static CPE: OnceLock<Cpe> = OnceLock::new();
        CPE.get_or_init(|| {
            let root = repository_root();
            let cpe = Cpe::new(&cpe_config(&root.join("areas/access/cpe/projects"), BASE));
            cpe.activate(
                &LiveArchiveProjection::new(root.join(DEFAULT_SYNC_DATA_DIR)),
                &LiveDepositedFiles::new(root.join(DEFAULT_MEDIA_DATA_DIR)),
            );
            cpe
        })
    }

    /// A request carrying `ConnectInfo`, as every real request does under
    /// `into_make_service_with_connect_info`: the OAI rate limiter's key
    /// extractor falls back to it when there is no `X-Forwarded-For` header,
    /// and errors the request (not merely declining to limit it) without one.
    fn request_with_peer(uri: &str) -> Request<Body> {
        use axum::extract::ConnectInfo;

        let mut req = Request::builder().uri(uri).body(Body::empty()).unwrap();
        req.extensions_mut()
            .insert(ConnectInfo(std::net::SocketAddr::from(([127, 0, 0, 1], 12345))));
        req
    }

    /// The answer to `method` on `uri`, from a peer.
    async fn answer(app: &axum::Router, method: &str, uri: &str) -> (StatusCode, HeaderMap, String) {
        let mut req = request_with_peer(uri);
        *req.method_mut() = method.parse().expect("a valid method");
        let response = app.clone().oneshot(req).await.unwrap();
        let (parts, body) = response.into_parts();
        let body = axum::body::to_bytes(body, usize::MAX).await.expect("the body is finite");
        (parts.status, parts.headers, String::from_utf8_lossy(&body).into_owned())
    }

    async fn status_of(app: axum::Router, uri: &str) -> StatusCode {
        app.oneshot(request_with_peer(uri)).await.unwrap().status()
    }

    async fn get(app: &axum::Router, uri: &str) -> (StatusCode, HeaderMap, String) {
        answer(app, "GET", uri).await
    }

    fn assert_unavailable(status: StatusCode, headers: &HeaderMap, what: &str) {
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{what}");
        assert!(headers.contains_key(header::RETRY_AFTER), "{what}: Retry-After");
        assert_eq!(headers[header::CACHE_CONTROL], "no-store", "{what}");
    }

    async fn traceparent_header_of(app: axum::Router, uri: &str) -> Option<String> {
        let req = Request::builder().uri(uri).body(Body::empty()).unwrap();
        let response = app.oneshot(req).await.unwrap();
        response.headers().get("traceparent").map(|v| v.to_str().unwrap().to_string())
    }

    /// The name and the request path of every span the test process has ended.
    static ENDED_SPANS: Mutex<Vec<EndedSpan>> = Mutex::new(Vec::new());

    #[derive(Clone, Debug)]
    struct EndedSpan {
        name: String,
        path: Option<String>,
    }

    #[derive(Debug)]
    struct KeepEndedSpans;

    impl opentelemetry_sdk::trace::SpanExporter for KeepEndedSpans {
        async fn export(
            &self,
            batch: Vec<opentelemetry_sdk::trace::SpanData>,
        ) -> opentelemetry_sdk::error::OTelSdkResult {
            let attribute = |span: &opentelemetry_sdk::trace::SpanData, key: &str| {
                span.attributes
                    .iter()
                    .find(|attribute| attribute.key.as_str() == key)
                    .map(|attribute| attribute.value.as_str().into_owned())
            };
            let mut ended = ENDED_SPANS.lock().unwrap_or_else(PoisonError::into_inner);
            for span in &batch {
                ended.push(EndedSpan {
                    name: span.name.to_string(),
                    path: attribute(span, "url.path"),
                });
            }
            Ok(())
        }
    }

    /// The span of the one request for `path`, which no other test may ask
    /// for: the spans of all tests are kept together.
    fn span_of(path: &str) -> EndedSpan {
        let found: Vec<EndedSpan> = ENDED_SPANS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|span| span.path.as_deref() == Some(path))
            .cloned()
            .collect();
        assert_eq!(found.len(), 1, "one request span for {path}: {found:?}");
        found[0].clone()
    }

    /// `OtelInResponseLayer` only writes `traceparent` when a `tracing-opentelemetry` layer is
    /// on the global subscriber and a text-map propagator is set, both of which `serve()` does.
    /// This sets up an equivalent once per test process, so pages get a real span id to inject;
    /// it is global for the whole test binary. Its exporter keeps what ends in [`ENDED_SPANS`].
    fn init_test_otel() {
        static INIT: std::sync::Once = std::sync::Once::new();
        INIT.call_once(|| {
            use opentelemetry::trace::TracerProvider as _;
            use tracing_subscriber::layer::SubscriberExt;

            opentelemetry::global::set_text_map_propagator(
                opentelemetry_sdk::propagation::TraceContextPropagator::new(),
            );
            let provider = opentelemetry_sdk::trace::SdkTracerProvider::builder()
                .with_simple_exporter(KeepEndedSpans)
                .build();
            let tracer = provider.tracer("access-server-test");
            let otel_layer = tracing_opentelemetry::layer().with_tracer(tracer);
            let subscriber = tracing_subscriber::registry().with(otel_layer);
            // Set once for the whole test binary; ignore failure if another test beat us to it.
            let _ = tracing::subscriber::set_global_default(subscriber);
        });
    }

    /// The one thing this crate exists to get right: routes declared after
    /// the OTel layers carry no `traceparent` response header, and the
    /// capabilities' pages — declared before them — do.
    #[tokio::test]
    async fn untraced_routes_carry_no_traceparent_header_and_the_capabilities_pages_do() {
        init_test_otel();
        let (_folder, cpe) = things_and_offline(BASE);
        let router = app(&dpe(), &cpe);

        for uri in ["/healthz", "/version"] {
            assert_eq!(
                traceparent_header_of(router.clone(), uri).await,
                None,
                "{uri} is declared after the OTel layers"
            );
        }
        assert!(
            traceparent_header_of(router.clone(), "/dpe/projects").await.is_some(),
            "a DPE page is declared before the OTel layers"
        );
        for uri in ["/cpe/things/", "/cpe/", "/cpe/nope", "/cpe/offline/"] {
            assert!(
                traceparent_header_of(router.clone(), uri).await.is_some(),
                "{uri}: CPE is mounted before the OTel layers"
            );
        }
    }

    #[tokio::test]
    async fn untraced_post_to_telemetry_collect_carries_no_traceparent_header() {
        init_test_otel();
        let router = app(&dpe(), &Cpe::new(&CpeConfig::default()));
        let req = Request::builder()
            .method("POST")
            .uri("/telemetry/collect")
            .header("content-type", "application/json")
            .body(Body::from("{}"))
            .unwrap();
        let response = router.oneshot(req).await.unwrap();
        assert_eq!(
            response.headers().get("traceparent"),
            None,
            "/telemetry/collect is declared after the OTel layers"
        );
    }

    /// A path that matches no route must not become a span name: that set
    /// has no bound.
    #[tokio::test]
    async fn a_cpe_requests_span_is_named_by_its_route_and_never_by_an_unmatched_path() {
        init_test_otel();
        let (_folder, cpe) = things_and_offline(BASE);
        let router = app(&dpe(), &cpe);

        // A record that is not there: the route matches, whatever it answers.
        let record = "/cpe/things/things/no-such-thing-e5f6";
        assert_eq!(status_of(router.clone(), record).await, StatusCode::NOT_FOUND);
        assert_eq!(span_of(record).name, "GET /cpe/things/things/{id}");

        for path in ["/cpe/no-such-project/a1b2", "/cpe/things/no-such-page-c3d4"] {
            assert_eq!(status_of(router.clone(), path).await, StatusCode::NOT_FOUND);
            assert_eq!(span_of(path).name, "GET", "{path}");
        }

        // The overview, with and without the slash, under a base no other test asks for.
        let folder = projects_folder(&[("things", "0001")]);
        let cpe = Cpe::new(&cpe_config(folder.path(), "/overview-g7h8"));
        cpe.activate(
            &FakeArchiveProjection::default().with_project(things_snapshot("0001")),
            &things_files(),
        );
        let router = app(&dpe(), &cpe);
        for path in ["/overview-g7h8", "/overview-g7h8/"] {
            assert_eq!(status_of(router.clone(), path).await, StatusCode::OK, "{path}");
            assert_eq!(span_of(path).name, "GET /overview-g7h8/", "{path}");
        }
    }

    #[tokio::test]
    async fn the_assembled_router_serves_dpe_and_a_static_asset() {
        let (_folder, cpe) = things_and_offline(BASE);
        let router = app(&dpe(), &cpe);

        for uri in [
            "/dpe/projects",
            "/dpe/projects/0803",
            "/dpe/oai?verb=Identify",
            "/favicon.ico",
        ] {
            assert_eq!(status_of(router.clone(), uri).await, StatusCode::OK, "{uri}");
        }
    }

    #[tokio::test]
    async fn a_project_is_served_under_the_base_with_and_without_the_trailing_slash() {
        let (_folder, cpe) = things_and_offline(BASE);
        let router = app(&dpe(), &cpe);

        let (status, headers, with_slash) = get(&router, "/cpe/things/").await;
        assert_eq!(status, StatusCode::OK, "{with_slash}");
        assert!(with_slash.contains("Things Fixture"), "{with_slash}");
        assert!(
            with_slash.contains("href=\"/cpe/things/_static/cpe/tokens.css\""),
            "the page loads its stylesheet from under the base: {with_slash}"
        );
        assert!(!headers.contains_key(header::LOCATION));

        let (status, headers, without_slash) = get(&router, "/cpe/things").await;
        assert_eq!(status, StatusCode::OK);
        assert!(!headers.contains_key(header::LOCATION), "no redirect to the slash");
        assert!(without_slash.contains("<title>Things Fixture</title>"), "{without_slash}");

        let (status, _, body) = get(&router, "/cpe/things/things/lamp").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(body.contains("Brass lamp"), "{body}");
    }

    #[tokio::test]
    async fn the_shared_stylesheet_is_served_under_the_base_and_under_a_project() {
        let (_folder, cpe) = things_and_offline(BASE);
        let router = app(&dpe(), &cpe);
        for uri in ["/cpe/_static/cpe/tokens.css", "/cpe/things/_static/cpe/tokens.css"] {
            let (status, headers, body) = get(&router, uri).await;
            assert_eq!(status, StatusCode::OK, "{uri}");
            assert!(
                headers[header::CONTENT_TYPE].to_str().unwrap().starts_with("text/css"),
                "{uri}: {headers:?}"
            );
            assert!(!body.is_empty(), "{uri}");
        }
    }

    /// The page policy `assemble` adds to an answer that sets none.
    const PAGE_CSP: &str = "base-uri 'self'; object-src 'none'";

    /// The policy CPE sends with its SVGs (`cpe_server`'s `ASSET_CSP`).
    const SVG_CSP: &str = "default-src 'none'; style-src 'unsafe-inline'; sandbox";

    /// Every value of `name` in `headers`, so a header sent twice is seen twice.
    fn values_of(headers: &HeaderMap, name: header::HeaderName) -> Vec<&str> {
        headers.get_all(name).iter().map(|value| value.to_str().unwrap()).collect()
    }

    /// `headers` carry one `nosniff` and one Content-Security-Policy, `policy`.
    fn assert_baseline(headers: &HeaderMap, policy: &str, what: &str) {
        assert_eq!(values_of(headers, header::X_CONTENT_TYPE_OPTIONS), ["nosniff"], "{what}");
        assert_eq!(values_of(headers, header::CONTENT_SECURITY_POLICY), [policy], "{what}");
    }

    #[tokio::test]
    async fn a_dpe_page_and_a_cpe_page_carry_the_baseline_headers_and_the_health_check_does_not() {
        let (_folder, cpe) = things_and_offline(BASE);
        let router = app(&dpe(), &cpe);
        for uri in [
            "/dpe/projects",
            "/dpe/projects/0803",
            "/favicon.ico",
            "/cpe/",
            "/cpe/things/",
        ] {
            let (status, headers, _) = get(&router, uri).await;
            assert_eq!(status, StatusCode::OK, "{uri}");
            assert_baseline(&headers, PAGE_CSP, uri);
        }
        let (status, headers, _) = get(&router, "/healthz").await;
        assert_eq!(status, StatusCode::OK);
        assert!(!headers.contains_key(header::CONTENT_SECURITY_POLICY), "{headers:?}");
        assert!(!headers.contains_key(header::X_CONTENT_TYPE_OPTIONS), "{headers:?}");
    }

    /// The `Content-Encoding` of the answer to `uri` for a client sending `accept_encoding`, and
    /// its status.
    async fn encoding_of(app: &axum::Router, uri: &str, accept_encoding: Option<&str>) -> (StatusCode, Option<String>) {
        let mut req = request_with_peer(uri);
        if let Some(accept) = accept_encoding {
            req.headers_mut()
                .insert(header::ACCEPT_ENCODING, accept.parse().expect("a header value"));
        }
        let response = app.clone().oneshot(req).await.unwrap();
        let encoding = response
            .headers()
            .get(header::CONTENT_ENCODING)
            .map(|value| value.to_str().unwrap().to_owned());
        (response.status(), encoding)
    }

    #[tokio::test]
    async fn a_dpe_page_and_a_cpe_page_answer_compressed_to_a_client_that_accepts_it_and_not_otherwise() {
        let (_folder, cpe) = things_and_offline(BASE);
        let router = app(&dpe(), &cpe);
        for uri in ["/dpe/projects", "/cpe/things/"] {
            for (accept, expected) in [(Some("gzip"), Some("gzip")), (Some("br"), Some("br")), (None, None)] {
                let (status, encoding) = encoding_of(&router, uri, accept).await;
                assert_eq!(status, StatusCode::OK, "{uri}");
                assert_eq!(encoding.as_deref(), expected, "{uri} for {accept:?}");
            }
        }
    }

    #[tokio::test]
    async fn cpes_404_and_a_failed_projects_503_carry_the_baseline_headers() {
        let (_folder, cpe) = things_and_offline(BASE);
        let router = app(&dpe(), &cpe);
        let (status, headers, _) = get(&router, "/cpe/nope").await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_baseline(&headers, PAGE_CSP, "CPE's 404");
        let (status, headers, _) = get(&router, "/cpe/offline/").await;
        assert_unavailable(status, &headers, "a failed project");
        assert_baseline(&headers, PAGE_CSP, "a failed project's 503");
    }

    #[tokio::test]
    async fn an_svg_of_a_project_or_of_cpe_carries_the_svg_policy_and_not_the_page_policy() {
        let folder = projects_folder(&[("things", "0001")]);
        let assets = folder.path().join("things/assets");
        std::fs::create_dir(&assets).expect("the assets folder is created");
        std::fs::write(assets.join("logo.svg"), "<svg xmlns=\"http://www.w3.org/2000/svg\"/>")
            .expect("the SVG is written");
        let cpe = Cpe::new(&cpe_config(folder.path(), BASE));
        cpe.activate(
            &FakeArchiveProjection::default().with_project(things_snapshot("0001")),
            &things_files(),
        );
        let router = app(&dpe(), &cpe);
        for uri in [
            "/cpe/things/_assets/assets/logo.svg",
            "/cpe/_static/cpe/dasch-logo-colour.svg",
            "/cpe/things/_static/cpe/dasch-fingerprint.svg",
        ] {
            let (status, headers, _) = get(&router, uri).await;
            assert_eq!(status, StatusCode::OK, "{uri}");
            assert_baseline(&headers, SVG_CSP, uri);
        }
    }

    #[tokio::test]
    async fn a_static_file_that_is_no_svg_carries_one_nosniff_and_the_page_policy() {
        let (_folder, cpe) = things_and_offline(BASE);
        let router = app(&dpe(), &cpe);
        for uri in [
            "/cpe/_static/cpe/tokens.css",
            "/cpe/things/_static/cpe/cpe.js",
            "/cpe/_static/datastar.js",
        ] {
            let (status, headers, _) = get(&router, uri).await;
            assert_eq!(status, StatusCode::OK, "{uri}");
            assert_baseline(&headers, PAGE_CSP, uri);
        }
    }

    /// The base is CPE's overview, with and without the slash: `nest` answers the first and the
    /// mount's own route the second.
    #[tokio::test]
    async fn the_base_is_cpes_overview_of_the_projects_it_serves() {
        let (_folder, cpe) = things_and_offline(BASE);
        let router = app(&dpe(), &cpe);

        let (status, headers, overview) = get(&router, "/cpe/").await;
        assert_eq!(status, StatusCode::OK, "{overview}");
        assert!(!headers.contains_key(header::LOCATION), "no redirect to or from the slash");
        assert!(
            overview.contains("href=\"/cpe/things/\"") && overview.contains("Things Fixture"),
            "the served project is listed with its link under the base: {overview}"
        );
        assert!(
            !overview.contains("/cpe/offline"),
            "a project that answers 503 is not linked: {overview}"
        );
        assert!(
            overview.contains("href=\"/cpe/_static/cpe/tokens.css\""),
            "the page loads its stylesheet from under the base: {overview}"
        );
        for path in overview
            .split('"')
            .filter(|text| text.starts_with('/') && !text.starts_with("//"))
        {
            assert!(path.starts_with("/cpe/"), "{path} leaves the base");
        }

        for uri in ["/cpe", "/cpe?page=2", "/cpe/?page=2"] {
            let (status, headers, body) = get(&router, uri).await;
            assert_eq!(status, StatusCode::OK, "{uri}");
            assert!(!headers.contains_key(header::LOCATION), "{uri} must not redirect");
            assert_eq!(body, overview, "{uri} is the same page");
        }

        // The appearance toggle of the overview, from either form of the base.
        for uri in ["/cpe?appearance=dark", "/cpe/?appearance=dark"] {
            let (status, headers, _) = get(&router, uri).await;
            assert_eq!(status, StatusCode::SEE_OTHER, "{uri}");
            assert_eq!(headers[header::LOCATION], "/cpe/", "{uri}");
            assert_eq!(
                headers[header::SET_COOKIE],
                "appearance=dark; Path=/cpe; Max-Age=31536000; SameSite=Lax",
                "{uri}"
            );
        }
    }

    /// The one exit of CPE's not-found page.
    #[tokio::test]
    async fn the_all_projects_link_of_cpes_not_found_leads_to_the_overview() {
        let (_folder, cpe) = things_and_offline(BASE);
        let router = app(&dpe(), &cpe);

        let (status, _, not_found) = get(&router, "/cpe/nope").await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert!(not_found.contains("<a href=\"/cpe/\"><span>All projects</span>"), "{not_found}");
        let (status, _, overview) = get(&router, "/cpe/").await;
        assert_eq!(status, StatusCode::OK);
        assert!(overview.contains("href=\"/cpe/things/\""), "{overview}");
    }

    #[tokio::test]
    async fn a_path_that_names_no_project_is_cpes_not_found() {
        let (_folder, cpe) = things_and_offline(BASE);
        let router = app(&dpe(), &cpe);
        for uri in ["/cpe/nope", "/cpe/nope/deeper", "/cpe/THINGS/"] {
            let (status, headers, body) = get(&router, uri).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
            assert!(body.contains(CPE_NOT_FOUND), "{uri}: {body}");
            assert!(!headers.contains_key(header::LOCATION), "{uri} must not redirect");
        }
    }

    /// The base followed by `/` is CPE's root, whatever the projects are
    /// called: the base is removed from the path, not read as a project.
    #[tokio::test]
    async fn the_base_with_a_slash_is_cpes_root_even_beside_a_project_named_like_the_base() {
        let folder = projects_folder(&[("cpe", "0001")]);
        let cpe = Cpe::new(&cpe_config(folder.path(), BASE));
        cpe.activate(
            &FakeArchiveProjection::default().with_project(things_snapshot("0001")),
            &things_files(),
        );
        let router = app(&dpe(), &cpe);

        for uri in ["/cpe", "/cpe/", "/cpe/?page=2"] {
            let (status, _, body) = get(&router, uri).await;
            assert_eq!(status, StatusCode::OK, "{uri}");
            assert!(
                body.contains("href=\"/cpe/cpe/\"") && !body.contains("<title>Things Fixture"),
                "{uri} is the overview, which links to the project: {body}"
            );
        }
        let (status, _, body) = get(&router, "/cpe/cpe/").await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("<title>Things Fixture"), "{body}");

        for uri in ["/cpe", "/cpe/"] {
            let root = router.clone().oneshot(request_with_peer(uri)).await.unwrap();
            assert_eq!(
                root.extensions()
                    .get::<cpe_server::MatchedRoute>()
                    .map(cpe_server::MatchedRoute::as_str),
                Some("/cpe/"),
                "{uri}: the overview's route, reported once and with the base"
            );
        }
    }

    #[tokio::test]
    async fn a_project_that_failed_to_activate_answers_503_on_its_prefix() {
        let (_folder, cpe) = things_and_offline(BASE);
        let router = app(&dpe(), &cpe);
        for uri in ["/cpe/offline", "/cpe/offline/", "/cpe/offline/things/lamp"] {
            let (status, headers, _) = get(&router, uri).await;
            assert_unavailable(status, &headers, uri);
        }
        assert_eq!(status_of(router.clone(), "/cpe/things/").await, StatusCode::OK);
        assert_eq!(status_of(router, "/dpe/projects").await, StatusCode::OK);
    }

    /// `validate` fails on this fixture; `serve` has no strict start.
    #[tokio::test]
    async fn a_project_validate_fails_on_takes_only_itself_offline_in_serve() {
        let root = projects_folder(&[("things", "0001"), ("broken", "0002")]);
        let cpe = Cpe::new(&cpe_config(root.path(), BASE));
        let files = things_files().with_file("0002", "config.kdl", crate::validate::tests::broken_things("0002"));
        let projection = FakeArchiveProjection::default()
            .with_project(things_snapshot("0001"))
            .with_project(things_snapshot("0002"));
        assert!(!cpe_server::validate(&cpe_config(root.path(), BASE), &projection, &files, None).passes());

        activate_in_background(&cpe, projection, files, Duration::from_secs(60))
            .await
            .expect("the activation task ends");
        let router = app(&dpe(), &cpe);
        let (status, headers, _) = get(&router, "/cpe/broken/").await;
        assert_unavailable(status, &headers, "/cpe/broken/");
        assert_eq!(status_of(router.clone(), "/cpe/things/").await, StatusCode::OK);
        assert_eq!(status_of(router, "/dpe/projects").await, StatusCode::OK);
    }

    #[tokio::test]
    async fn an_unknown_path_under_a_project_is_not_found_and_not_cpes_own_page() {
        let (_folder, cpe) = things_and_offline(BASE);
        let router = app(&dpe(), &cpe);

        let (status, _, body) = get(&router, "/cpe/things/no-such-page").await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert!(
            body.contains("Things Fixture") && !body.contains(CPE_NOT_FOUND),
            "the project's not-found page: {body}"
        );

        for uri in [
            "/cpe/things/_static/no-such-file.css",
            "/cpe/things/_assets/no-such-file.png",
            "/cpe/_static/no-such-file.css",
        ] {
            assert_eq!(status_of(router.clone(), uri).await, StatusCode::NOT_FOUND, "{uri}");
        }
    }

    /// A project's `SHORTCODE` is beside its assets on disk.
    #[tokio::test]
    async fn a_path_that_climbs_out_of_its_folder_is_not_found() {
        let (folder, cpe) = things_and_offline(BASE);
        let marker = "0001";
        let shortcode = std::fs::read_to_string(folder.path().join("things/SHORTCODE")).expect("SHORTCODE is there");
        assert_eq!(shortcode, marker, "the file the paths below climb to is there");
        let router = app(&dpe(), &cpe);
        for uri in [
            "/cpe/%2e%2e/x",
            "/cpe/../x",
            "/cpe/things/_assets/..%2fSHORTCODE",
            "/cpe/things/_assets/../SHORTCODE",
            "/cpe/things/_assets/%2e%2e/SHORTCODE",
            "/cpe/things/_assets/SHORTCODE",
            "/cpe/things/_static/..%2f..%2fSHORTCODE",
        ] {
            let (status, headers, body) = get(&router, uri).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
            assert!(!headers.contains_key(header::LOCATION), "{uri} must not redirect");
            assert!(!body.contains(marker), "{uri} must not serve SHORTCODE: {body}");
        }
    }

    /// With the query keys that make CPE redirect on its pages.
    #[tokio::test]
    async fn a_scheme_relative_looking_path_is_never_redirected_under_the_base_or_outside_it() {
        let (_folder, cpe) = things_and_offline(BASE);
        let router = app(&dpe(), &cpe);

        for uri in [
            "/cpe//evil.example/x",
            "/cpe//evil.example/x?appearance=dark&accent=red",
            "/cpe///evil.example/x",
        ] {
            let (status, headers, body) = get(&router, uri).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
            assert!(body.contains(CPE_NOT_FOUND), "{uri}: {body}");
            assert!(!headers.contains_key(header::LOCATION), "{uri} must not redirect");
            assert!(!headers.contains_key(header::SET_COOKIE), "{uri} must set no cookie");
            assert!(!body.contains("evil.example"), "{uri} must not be echoed: {body}");
        }

        let (status, headers, body) = get(&router, "/cpe/things//evil.example/x?appearance=dark").await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert!(!headers.contains_key(header::LOCATION));
        assert!(!body.contains("evil.example"), "{body}");

        for uri in [
            "//evil.example/x",
            "//evil.example/x?appearance=dark&accent=red",
            "//evil.example/cpe/things/",
        ] {
            let (status, headers, body) = get(&router, uri).await;
            assert!(!status.is_redirection(), "{uri}: {status}");
            assert!(!headers.contains_key(header::LOCATION), "{uri} must not redirect");
            assert!(!body.contains(CPE_NOT_FOUND), "{uri} is DPE's to answer");
        }
    }

    /// A retired query key is removed with a redirect to the same page.
    #[tokio::test]
    async fn a_redirect_and_a_cookie_of_cpe_stay_under_the_base() {
        let (_folder, cpe) = things_and_offline(BASE);
        let router = app(&dpe(), &cpe);

        let (status, headers, _) = get(&router, "/cpe/things/?accent=red").await;
        assert!(status.is_redirection(), "{status}");
        assert_eq!(headers[header::LOCATION], "/cpe/things/");

        let (status, headers, _) = get(&router, "/cpe/things/?lang=de").await;
        assert_eq!(status, StatusCode::OK);
        let cookie = headers[header::SET_COOKIE].to_str().unwrap();
        assert!(cookie.starts_with("lang=de"), "{cookie}");
        assert!(
            cookie.split("; ").any(|attribute| attribute == "Path=/cpe"),
            "the cookie is CPE's and is not sent to DPE: {cookie}"
        );
    }

    #[tokio::test]
    async fn a_path_outside_the_base_is_dpes_to_answer_as_without_cpe() {
        let (_folder, cpe) = things_and_offline(BASE);
        let with_cpe = app(&dpe(), &cpe);
        let without_cpe = app(&dpe(), &Cpe::new(&CpeConfig::default()));

        for uri in [
            "/",
            "/nope",
            "/cpex",
            "/cpex/things/",
            "/things/",
            "/_static/cpe/tokens.css",
            "/%2e%2e/x",
            "/things/_assets/..%2fconfig.kdl",
            "/assets/no-such-file.css",
            "/favicon.ico",
            "/robots.txt",
        ] {
            let (status, headers, body) = get(&with_cpe, uri).await;
            let (expected_status, expected_headers, _) = get(&without_cpe, uri).await;
            assert_eq!(status, expected_status, "{uri}");
            assert_eq!(headers.get(header::LOCATION), expected_headers.get(header::LOCATION), "{uri}");
            assert_eq!(
                headers.get(header::CONTENT_TYPE),
                expected_headers.get(header::CONTENT_TYPE),
                "{uri}"
            );
            assert_ne!(status, StatusCode::SERVICE_UNAVAILABLE, "{uri}");
            assert!(
                !body.contains(CPE_NOT_FOUND) && !body.contains("Things Fixture"),
                "{uri} is not CPE's: {body}"
            );
        }
    }

    #[tokio::test]
    async fn until_cpe_is_activated_its_base_answers_503_and_everything_else_is_served() {
        let folder = projects_folder(&[("things", "0001")]);
        let router = app(&dpe(), &Cpe::new(&cpe_config(folder.path(), BASE)));
        for uri in [
            "/cpe",
            "/cpe/",
            "/cpe/things/",
            "/cpe/things/things/lamp",
            "/cpe/_static/cpe/tokens.css",
            "/cpe/nope",
            "/cpe//evil.example/x",
        ] {
            let (status, headers, body) = get(&router, uri).await;
            assert_unavailable(status, &headers, uri);
            assert!(!body.contains("evil.example"), "{uri} must not be echoed");
        }
        for uri in ["/healthz", "/dpe/projects", "/favicon.ico"] {
            assert_eq!(status_of(router.clone(), uri).await, StatusCode::OK, "{uri}");
        }
    }

    /// A projection that says when it is asked and answers once the test
    /// lets it.
    struct HeldProjection {
        asked: Mutex<mpsc::Sender<()>>,
        release: Mutex<mpsc::Receiver<()>>,
    }

    impl ArchiveProjection for HeldProjection {
        fn snapshot(&self, shortcode: &str) -> Result<ProjectSnapshot, ProjectionError> {
            let _ = self.asked.lock().unwrap().send(());
            // Returns when the test sends, or drops its end.
            let _ = self.release.lock().unwrap().recv_timeout(Duration::from_secs(30));
            FakeArchiveProjection::default()
                .with_project(things_snapshot("0001"))
                .snapshot(shortcode)
        }
    }

    #[tokio::test]
    async fn dpe_and_the_health_check_answer_while_cpe_activates() {
        let folder = projects_folder(&[("things", "0001")]);
        let cpe = Cpe::new(&cpe_config(folder.path(), BASE));
        let router = app(&dpe(), &cpe);
        let (asked, was_asked) = mpsc::channel();
        let (release, released) = mpsc::channel();

        let activation = activate_in_background(
            &cpe,
            HeldProjection { asked: Mutex::new(asked), release: Mutex::new(released) },
            things_files(),
            Duration::from_secs(60),
        );
        tokio::task::spawn_blocking(move || was_asked.recv_timeout(Duration::from_secs(30)))
            .await
            .unwrap()
            .expect("activation asks the projection");
        assert!(!activation.is_finished(), "activation is held");

        for uri in ["/healthz", "/dpe/projects", "/dpe/projects/0803"] {
            assert_eq!(status_of(router.clone(), uri).await, StatusCode::OK, "{uri}");
        }
        for uri in ["/cpe/things/", "/cpe/", "/cpe/_static/cpe/tokens.css"] {
            let (status, headers, _) = get(&router, uri).await;
            assert_unavailable(status, &headers, uri);
        }

        release.send(()).expect("activation is waiting");
        activation.await.expect("activation does not panic");
        assert_eq!(status_of(router.clone(), "/cpe/things/").await, StatusCode::OK);
        assert_eq!(status_of(router, "/healthz").await, StatusCode::OK);
    }

    /// As on an image older than the one that ships the data.
    #[tokio::test]
    async fn without_syncs_data_directory_dpe_serves_and_incunabula_answers_503() {
        let root = repository_root();
        let cpe = Cpe::new(&cpe_config(&root.join("areas/access/cpe/projects"), BASE));
        let router = app(&dpe(), &cpe);

        activate_in_background(
            &cpe,
            LiveArchiveProjection::new(root.join("areas/access/sync/no-such-directory")),
            LiveDepositedFiles::new(root.join(DEFAULT_MEDIA_DATA_DIR)),
            Duration::from_secs(60),
        )
        .await
        .expect("activation does not panic");

        for uri in ["/healthz", "/dpe/projects"] {
            assert_eq!(status_of(router.clone(), uri).await, StatusCode::OK, "{uri}");
        }
        for uri in ["/cpe/incunabula/", "/cpe/incunabula", "/cpe/incunabula/books"] {
            let (status, headers, _) = get(&router, uri).await;
            assert_unavailable(status, &headers, uri);
        }
        let (status, _, body) = get(&router, "/cpe/nope").await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert!(body.contains(CPE_NOT_FOUND), "{body}");
    }

    #[tokio::test]
    async fn incunabula_is_served_under_the_base_from_the_committed_data() {
        let router = app(&dpe(), incunabula());

        let (status, headers, with_slash) = get(&router, "/cpe/incunabula/").await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            with_slash.contains("<h1>Die Bilderfolgen der Basler Frühdrucke"),
            "Incunabula's start page"
        );
        assert!(!headers.contains_key(header::LOCATION));
        let (status, headers, without_slash) = get(&router, "/cpe/incunabula").await;
        assert_eq!(status, StatusCode::OK);
        assert!(!headers.contains_key(header::LOCATION), "no redirect to the slash");
        assert!(
            without_slash.contains("<h1>Die Bilderfolgen der Basler Frühdrucke"),
            "the same page without the slash"
        );

        for uri in [
            "/cpe/_static/cpe/tokens.css",
            "/cpe/incunabula/_static/cpe/tokens.css",
            "/cpe/incunabula/books/bereitung",
        ] {
            assert_eq!(status_of(router.clone(), uri).await, StatusCode::OK, "{uri}");
        }
        let (status, _, body) = get(&router, "/cpe/incunabula/no-such-page").await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert!(!body.contains(CPE_NOT_FOUND), "the project's not-found page");
        let folder = repository_root().join("areas/access/cpe/projects/incunabula");
        assert!(folder.join("PROVENANCE.md").is_file(), "the file the path climbs to is there");
        let (status, _, body) = get(&router, "/cpe/incunabula/_assets/..%2fPROVENANCE.md").await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert!(
            !body.contains("where the store comes from"),
            "PROVENANCE.md is not served: {body}"
        );
    }

    /// Writes `bytes` as `path` by a rename, so a reader never sees half of it.
    fn replace_file(path: &Path, bytes: &str) {
        let temporary = path.with_extension("tmp");
        std::fs::write(&temporary, bytes).expect("the file is written");
        std::fs::rename(&temporary, path).expect("the file is renamed");
    }

    fn things_quads(name: &str) -> String {
        const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
        const DAO: &str = "https://ontology.dasch.swiss/dao#";
        const THINGS_ONTOLOGY: &str = "http://www.knora.org/ontology/0001/things#";
        let lamp = "<http://rdfh.ch/0001/lamp>";
        let value = "<urn:dsp:value:v1>";
        [
            format!("{lamp} <{RDF}type> <{DAO}Resource>"),
            format!("{lamp} <{DAO}sourceClass> <{THINGS_ONTOLOGY}Thing>"),
            format!("{lamp} <http://www.w3.org/2000/01/rdf-schema#label> \"{name}\""),
            format!("{lamp} <{THINGS_ONTOLOGY}hasName> {value}"),
            format!("{value} <{RDF}type> <{DAO}Value>"),
            format!("{value} <{RDF}value> \"{name}\""),
            format!("{value} <{DAO}sourceProperty> <{THINGS_ONTOLOGY}hasName>"),
            format!("{value} <{DAO}valueHasOrder> \"0\"^^<http://www.w3.org/2001/XMLSchema#integer>"),
            format!("{value} <{DAO}valueHasUUID> \"v1\""),
        ]
        .map(|triple| format!("{triple} <urn:dsp:project:0001> .\n"))
        .concat()
    }

    /// A project's data is replaced under a running CPE as the VRE bridge replaces it: a generation
    /// written beside the served one in both subtrees, then the `media` token, then the `sync` one.
    /// The token is written from the format by hand, as this crate does not see `shared-stand-in`.
    #[tokio::test]
    async fn cpe_serves_a_replaced_generation_without_a_restart() {
        const NAME: &str = "Brass lamp";
        const RENAMED: &str = "Copper lamp";
        let data = tempfile::tempdir().expect("a temporary directory");
        let (sync, media) = (data.path().join("sync"), data.path().join("media"));
        let publish = |generation: &str, name: &str| {
            for (subtree, file, content) in [
                (&media, "config.kdl", THINGS.to_owned()),
                (&sync, "snapshot.nq", things_quads(name)),
            ] {
                let directory = subtree.join("0001").join(generation);
                std::fs::create_dir_all(&directory).expect("the generation directory is created");
                std::fs::write(directory.join(file), content).expect("the generation is written");
            }
            let token = format!(
                r#"{{"token_version":1,"generation":"{generation}","previous_generation":null,"as_of":"2026-11-20T00:00:00Z","server":"prod","interim_format_version":1,"transformation_version":1,"inputs_digest":"sha256:{}"}}"#,
                "0".repeat(64)
            );
            replace_file(&media.join("0001/.ready"), &token);
            replace_file(&sync.join("0001/.ready"), &token);
        };
        publish("20261007T000000Z-00000000", NAME);
        let folder = projects_folder(&[("things", "0001")]);
        let cpe = Cpe::new(&cpe_config(folder.path(), BASE));
        let router = app(&dpe(), &cpe);

        activate_in_background(
            &cpe,
            LiveArchiveProjection::new(&sync).with_poll_interval(Duration::from_millis(100)),
            LiveDepositedFiles::new(&media),
            Duration::from_secs(1),
        )
        .await
        .expect("activation does not panic");
        let page = "/cpe/things/things/lamp";
        let (status, _, body) = get(&router, page).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(body.contains(NAME) && !body.contains(RENAMED), "{body}");

        publish("20261120T000000Z-00000001", RENAMED);

        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            let (status, _, body) = get(&router, page).await;
            if status == StatusCode::OK && body.contains(RENAMED) {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the replaced generation is not served: {status}"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// A path written here would be a second source of the base, and the
    /// links CPE renders would leave a mount made from it.
    #[test]
    fn no_source_outside_the_tests_writes_cpes_or_dateis_base() {
        fn sources_under(dir: &Path, found: &mut Vec<PathBuf>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    sources_under(&path, found);
                } else if path.extension().is_some_and(|extension| extension == "rs") {
                    found.push(path);
                }
            }
        }

        let mut sources = Vec::new();
        sources_under(Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/src")), &mut sources);
        let mut found_in_tests = false;
        for path in &sources {
            let source = std::fs::read_to_string(path).unwrap();
            let (production, tests) = source.split_once("#[cfg(test)]").unwrap_or((&source, ""));
            for base in ["\"/cpe", "\"/datei"] {
                assert!(!production.contains(base), "{} writes {base}", path.display());
            }
            found_in_tests |= tests.contains("\"/cpe") && tests.contains("\"/datei");
        }
        // This file is one of them, and its tests name both bases.
        assert!(found_in_tests, "the search reads the sources and finds the tests' constants");
    }

    /// A route of the binary's own or of DPE's is declared for one path, and
    /// CPE's nested fallback takes what no route answers.
    #[tokio::test]
    async fn a_base_that_is_a_route_of_the_binarys_or_of_dpes_leaves_that_route_answering() {
        let folder = projects_folder(&[("things", "0001")]);
        for base in [
            "/healthz",
            "/version",
            "/telemetry/collect",
            "/telemetry",
            "/dpe",
            "/dpe/projects",
            "/dpe/projects/0803",
            "/dpe/oai",
        ] {
            let cpe = Cpe::new(&cpe_config(folder.path(), base));
            cpe.activate(
                &FakeArchiveProjection::default().with_project(things_snapshot("0001")),
                &things_files(),
            );
            let super::App { router, cpe: cpe_is_mounted, .. } = super::app(dpe().router(), &cpe, None);
            assert!(cpe_is_mounted, "{base}");

            for uri in [
                "/healthz",
                "/version",
                "/dpe/projects",
                "/dpe/projects/0803",
                "/dpe/oai?verb=Identify",
            ] {
                assert_eq!(status_of(router.clone(), uri).await, StatusCode::OK, "{base}: {uri}");
            }
            let beacon = Request::builder()
                .method("POST")
                .uri("/telemetry/collect")
                .header("content-type", "application/json")
                .header("x-forwarded-for", "192.0.2.1")
                .body(Body::from("{}"))
                .unwrap();
            let status = router.clone().oneshot(beacon).await.unwrap().status();
            assert_ne!(status, StatusCode::NOT_FOUND, "{base}: the beacon's route answers");
            assert_ne!(status, StatusCode::SERVICE_UNAVAILABLE, "{base}: the beacon's route answers");

            let (status, headers, body) = get(&router, &format!("{base}/things/")).await;
            if base == "/dpe/projects" {
                assert_eq!(status, StatusCode::PERMANENT_REDIRECT, "{base}: {body}");
                assert_eq!(headers[header::LOCATION], "/dpe/projects/things");
                let (status, _, body) = get(&router, &format!("{base}/things/things/lamp")).await;
                assert_eq!(status, StatusCode::OK, "{base}: CPE is under it: {body}");
            } else {
                assert_eq!(status, StatusCode::OK, "{base}: CPE is under it: {body}");
            }
        }
    }

    /// The one route the mount declares is `<base>/`, for every method. DPE's
    /// slashed routes are under `/dpe`; `/cpe/` is declared here so the mount
    /// meets a second handler for that path.
    #[tokio::test]
    async fn a_base_whose_mount_panics_is_not_mounted_and_dpe_is_served_alone() {
        use std::panic::{catch_unwind, AssertUnwindSafe};

        let (_folder, cpe) = things_and_offline(BASE);
        let taken = || dpe().router().route("/cpe/", axum::routing::any(|| async { "taken" }));

        assert!(
            catch_unwind(AssertUnwindSafe(|| super::assemble(super::mount_cpe(taken(), &cpe)))).is_err(),
            "the mount panics on a second handler for every method of one path"
        );

        let super::App { router, cpe: cpe_is_mounted, .. } = super::app(taken(), &cpe, None);
        assert!(!cpe_is_mounted);
        for uri in ["/healthz", "/dpe/projects", "/favicon.ico"] {
            assert_eq!(status_of(router.clone(), uri).await, StatusCode::OK, "{uri}");
        }
        let (status, _, body) = get(&router, "/cpe/").await;
        assert_eq!((status, body.as_str()), (StatusCode::OK, "taken"));
        for uri in ["/cpe", "/cpe/things/", "/cpe/_static/cpe/tokens.css"] {
            let (status, _, body) = get(&router, uri).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
            assert!(
                !body.contains(CPE_NOT_FOUND) && !body.contains("Things Fixture"),
                "{uri} is DPE's: {body}"
            );
        }
    }

    const ROBOTS_META: &str = r#"<meta name="robots" content="noindex, nofollow">"#;

    #[test]
    fn hidden_projects_unset_empty_or_blank_are_none() {
        for value in [None, Some(""), Some("  "), Some(" , ")] {
            assert_eq!(parse_hidden_projects(value), (BTreeSet::new(), Vec::new()), "{value:?}");
        }
    }

    /// Catches whitespace, stray commas and case left unnormalised.
    #[test]
    fn hidden_projects_are_trimmed_and_upper_cased() {
        let (hidden, rejected) = parse_hidden_projects(Some(",083c, 086A ,,"));
        assert_eq!(hidden, BTreeSet::from(["083C".to_owned(), "086A".to_owned()]));
        assert!(rejected.is_empty(), "{rejected:?}");
    }

    /// Catches one bad entry that rejects the whole list, or that passes through. A rejected
    /// entry is as written, trimmed, so the warning names what the operator wrote.
    #[test]
    fn a_hidden_project_that_is_no_shortcode_is_rejected_alone() {
        let (hidden, rejected) = parse_hidden_projects(Some("083C,83C, 0803x ,/cpe/x"));
        assert_eq!(hidden, BTreeSet::from(["083C".to_owned()]));
        assert_eq!(rejected, ["83C", "0803x", "/cpe/x"]);
    }

    /// Catches a layer that covers some answers of a Hidden project and misses others.
    #[tokio::test]
    async fn every_answer_under_a_hidden_projects_prefix_carries_x_robots_tag() {
        let (_folder, cpe) = things_other_and_offline(BASE, &["0001", "0002"]);
        let router = app(&dpe(), &cpe);
        let cases = [
            ("GET", "/cpe/things", StatusCode::OK),
            ("GET", "/cpe/things/", StatusCode::OK),
            ("HEAD", "/cpe/things", StatusCode::OK),
            ("HEAD", "/cpe/things/", StatusCode::OK),
            ("GET", "/cpe/things/?lang=de", StatusCode::OK),
            ("GET", "/cpe/things/things/lamp", StatusCode::OK),
            ("GET", "/cpe/things/?appearance=dark", StatusCode::SEE_OTHER),
            ("GET", "/cpe/things/no-such-page", StatusCode::NOT_FOUND),
            // `nest` hands CPE `/things/` for this path, so it is the project's page.
            ("GET", "/cpe//things/", StatusCode::OK),
        ];
        for (method, uri, expected) in cases {
            let (status, headers, _) = answer(&router, method, uri).await;
            assert_eq!(status, expected, "{method} {uri}");
            assert_eq!(headers["x-robots-tag"], "noindex, nofollow", "{method} {uri}");
        }
    }

    /// Catches a header that leaks outside the Hidden project, or a path match that differs
    /// from the fallback's.
    #[tokio::test]
    async fn no_answer_outside_a_hidden_projects_prefix_carries_x_robots_tag() {
        let (_folder, cpe) = things_other_and_offline(BASE, &["0001", "0002"]);
        let router = app(&dpe(), &cpe);
        let uris = [
            "/cpe/other",
            "/cpe/other/",
            "/cpe/other/?lang=de",
            "/cpe/other/?appearance=dark",
            "/cpe/other/no-such-page",
            "/cpe",
            "/cpe/",
            "/cpe/THINGS/",
            "/dpe/projects",
        ];
        for uri in uris {
            let (_, headers, _) = get(&router, uri).await;
            assert!(!headers.contains_key("x-robots-tag"), "{uri}: {headers:?}");
        }
    }

    /// Catches the header without the meta, or the meta on every project.
    #[tokio::test]
    async fn a_hidden_projects_pages_and_404_carry_the_robots_meta_and_no_other_project_does() {
        let (_folder, cpe) = things_other_and_offline(BASE, &["0001", "0002"]);
        let router = app(&dpe(), &cpe);
        for uri in ["/cpe/things/", "/cpe/things/things/lamp", "/cpe/things/no-such-page"] {
            let (_, _, body) = get(&router, uri).await;
            assert!(body.contains(ROBOTS_META), "{uri}: {body}");
        }
        for uri in ["/cpe/other/", "/cpe/other/no-such-page", "/cpe/"] {
            let (_, _, body) = get(&router, uri).await;
            assert!(!body.contains("name=\"robots\""), "{uri}: {body}");
        }
    }

    /// Catches an overview that still lists a Hidden project, or counts it.
    #[tokio::test]
    async fn the_overview_lists_and_counts_only_the_projects_that_are_not_hidden() {
        let (_folder, cpe) = things_other_and_offline(BASE, &["0001", "0002"]);
        let router = app(&dpe(), &cpe);
        let (status, _, overview) = get(&router, "/cpe").await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            overview.contains("href=\"/cpe/other/\"") && overview.contains("Other Fixture 0003"),
            "the project that is not hidden is listed: {overview}"
        );
        assert!(overview.contains(">1 project<"), "the count of one project: {overview}");
        assert!(
            !overview.contains("/cpe/things") && !overview.contains("Things Fixture"),
            "the Hidden project is not mentioned: {overview}"
        );
    }

    /// Catches hiding that changes anything beyond the header and the meta.
    #[tokio::test]
    async fn a_hidden_project_answers_as_it_would_unhidden_apart_from_the_header_and_the_meta() {
        let (_hidden_folder, hidden) = things_other_and_offline(BASE, &["0001"]);
        let (_shown_folder, shown) = things_other_and_offline(BASE, &[]);
        let (hidden_status, _, hidden_body) = get(&app(&dpe(), &hidden), "/cpe/things/").await;
        let (shown_status, _, shown_body) = get(&app(&dpe(), &shown), "/cpe/things/").await;
        assert_eq!(hidden_status, shown_status);
        assert!(hidden_body.contains(ROBOTS_META), "{hidden_body}");
        assert_eq!(hidden_body.replace(ROBOTS_META, ""), shown_body);
    }

    /// Catches an unavailable Hidden project whose shortcode was never mapped to its id.
    #[tokio::test]
    async fn an_unavailable_hidden_project_answers_503_with_x_robots_tag() {
        let (_folder, cpe) = things_other_and_offline(BASE, &["0001", "0002"]);
        let router = app(&dpe(), &cpe);
        let (status, headers, _) = get(&router, "/cpe/offline/").await;
        assert_unavailable(status, &headers, "/cpe/offline/");
        assert_eq!(headers["x-robots-tag"], "noindex, nofollow");
    }

    /// Catches a layer that matches the full path instead of the path CPE sees once the base
    /// is stripped.
    #[tokio::test]
    async fn a_hidden_project_is_hidden_under_any_base() {
        let (_folder, cpe) = things_other_and_offline("/presentations", &["0001"]);
        let router = app(&dpe(), &cpe);
        let (status, headers, _) = get(&router, "/presentations/things/").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(headers["x-robots-tag"], "noindex, nofollow");
        let (status, _, overview) = get(&router, "/presentations").await;
        assert_eq!(status, StatusCode::OK);
        assert!(overview.contains("href=\"/presentations/other/\""), "{overview}");
        assert!(!overview.contains("/presentations/things"), "{overview}");
    }

    #[test]
    fn a_data_directory_that_is_unset_or_empty_is_the_default() {
        assert_eq!(data_dir(None, "default"), "default");
        assert_eq!(data_dir(Some(String::new()), "default"), "default");
        assert_eq!(data_dir(Some("/data".to_owned()), "default"), "/data");
    }

    /// Catches a zero or unparseable value spinning or stopping a poll.
    #[test]
    fn a_poll_interval_that_is_unset_empty_zero_or_no_number_is_the_default() {
        let default = Duration::from_secs(7);
        for value in [None, Some(""), Some("0"), Some("abc"), Some("-5"), Some("1.5")] {
            assert_eq!(poll_interval("MEDIA_POLL_SECS", value, default), default, "{value:?}");
        }
    }

    #[test]
    fn a_poll_interval_of_whole_seconds_is_taken() {
        let default = Duration::from_secs(7);
        assert_eq!(poll_interval("MEDIA_POLL_SECS", Some("1"), default), Duration::from_secs(1));
        assert_eq!(poll_interval("MEDIA_POLL_SECS", Some("120"), default), Duration::from_secs(120));
    }

    /// Whether `path` is a regular file, not followed if a symlink, as the stand-in readers check.
    fn is_regular_file(path: &Path) -> bool {
        std::fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_file())
    }

    /// Or a run from the checkout serves no project.
    #[test]
    fn the_default_sync_data_directory_is_the_committed_one_with_0803s_ready_token() {
        assert!(is_regular_file(
            &repository_root().join(DEFAULT_SYNC_DATA_DIR).join("0803/.ready")
        ));
    }

    /// A run from the checkout finds the committed media data, or it serves no project.
    #[test]
    fn the_default_media_data_directory_is_the_committed_one_with_0803s_ready_token() {
        assert!(is_regular_file(
            &repository_root().join(DEFAULT_MEDIA_DATA_DIR).join("0803/.ready")
        ));
    }

    /// Each store maps its token to the port's provenance itself; equal tokens must give equal
    /// provenance on both ports, or a reader takes one generation for two.
    #[test]
    fn both_ports_serve_0803s_committed_tokens_as_equal_provenance() {
        let root = repository_root();
        let sync = LiveArchiveProjection::new(root.join(DEFAULT_SYNC_DATA_DIR))
            .provenance("0803")
            .expect("the sync token is read");
        let media = LiveDepositedFiles::new(root.join(DEFAULT_MEDIA_DATA_DIR))
            .provenance("0803")
            .expect("the media token is read");

        assert!(sync.is_some());
        assert_eq!(sync, media);
    }

    /// Nothing of CPE's answers at the root either.
    #[tokio::test]
    async fn without_a_base_cpe_is_not_mounted_and_dpe_is_served_alone() {
        let (_folder, unset) = things_and_offline("");
        let (_folder, refused) = things_and_offline("cpe/");
        assert_eq!(unset.projects().len(), 1, "the unset base is the root, and CPE activates");
        assert!(refused.projects().is_empty(), "a refused base is not activated");

        let dpe_alone = [
            "/things/",
            "/things/things/lamp",
            "/offline/",
            "/_static/cpe/tokens.css",
            "/cpe",
            "/cpe/",
            "/cpe/things/",
            "/cpe/_static/cpe/tokens.css",
        ];
        for (what, cpe) in [("unset", &unset), ("refused", &refused)] {
            assert_eq!(cpe.base(), "", "{what}");
            let router = app(&dpe(), cpe);
            for uri in dpe_alone {
                let (status, _, body) = get(&router, uri).await;
                assert_eq!(status, StatusCode::NOT_FOUND, "{what}: {uri}");
                assert!(
                    !body.contains(CPE_NOT_FOUND) && !body.contains("Things Fixture"),
                    "{what}: {uri} is DPE's: {body}"
                );
            }
            for uri in ["/healthz", "/dpe/projects", "/favicon.ico"] {
                assert_eq!(status_of(router.clone(), uri).await, StatusCode::OK, "{what}: {uri}");
            }
        }
    }

    // --- DaTEI ---

    const DATEI_BASE: &str = "/datei";

    /// What DaTEI's own not-found answer says, and no page of DPE.
    const DATEI_NOT_FOUND: &str = "not found";

    /// DaTEI at [`DATEI_BASE`] over a read-model directory the caller keeps, `hidden` its Hidden
    /// projects; not activated, so every route answers 503.
    fn datei(read_model_dir: &Path, hidden: &[&str]) -> Arc<Datei> {
        Arc::new(Datei::new(&DateiConfig {
            base: DATEI_BASE.parse().unwrap(),
            read_model_dir: read_model_dir.to_owned(),
            hidden: hidden.iter().map(|shortcode| shortcode.parse().unwrap()).collect(),
            retry_after: Duration::from_secs(3600),
        }))
    }

    fn app_with_datei(dpe: Router, cpe: &Cpe, datei: &Datei) -> super::App {
        super::app(dpe, cpe, Some(datei))
    }

    /// A `DateiFiles` that says when `projects()` is asked, and serves `inner`.
    struct Observed {
        inner: FakeDateiFiles,
        asked: Mutex<mpsc::Sender<()>>,
    }

    impl DateiFiles for Observed {
        fn projects(&self) -> Result<Vec<Shortcode>, PortError> {
            let _ = self.asked.lock().unwrap().send(());
            self.inner.projects()
        }

        fn project(&self, shortcode: &Shortcode) -> Result<Box<dyn FileSource>, PortError> {
            self.inner.project(shortcode)
        }
    }

    fn observed(inner: FakeDateiFiles) -> (Arc<dyn DateiFiles>, mpsc::Receiver<()>) {
        let (asked, was_asked) = mpsc::channel();
        (Arc::new(Observed { inner, asked: Mutex::new(asked) }), was_asked)
    }

    fn no_names() -> Arc<dyn ProjectNames> {
        Arc::new(FakeProjectNames::new())
    }

    /// Activates `datei` over no project, after nothing, and waits for it.
    async fn discovered(datei: &Arc<Datei>) {
        let (files, _) = observed(FakeDateiFiles::new());
        activate_datei_in_background(datei.clone(), None, files, no_names(), Arc::default())
            .await
            .expect("DaTEI's activation ends");
    }

    /// What `f` logs, as the formatter writes it, beside what it returns. A subscriber of the
    /// calling thread's own: the test process's global one is the OTel exporter's.
    fn logs_of<T>(f: impl FnOnce() -> T) -> (T, String) {
        #[derive(Clone, Default)]
        struct Buffer(Arc<Mutex<Vec<u8>>>);
        impl std::io::Write for Buffer {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let buffer = Buffer::default();
        let writer = buffer.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(move || writer.clone())
            .finish();
        let value = tracing::subscriber::with_default(subscriber, f);
        let logs = String::from_utf8_lossy(&buffer.0.lock().unwrap()).into_owned();
        (value, logs)
    }

    /// `page` without its `traceparent` meta tag, which names the request's own span.
    fn without_traceparent(page: &str) -> String {
        match page.find("<meta name=\"traceparent\"") {
            Some(start) => {
                let end = start + page[start..].find('>').expect("the tag ends");
                format!("{}{}", &page[..start], &page[end + 1..])
            }
            None => page.to_owned(),
        }
    }

    #[test]
    fn a_datei_base_that_is_unset_or_another_capabilitys_leaves_datei_unmounted_with_a_log_line() {
        let config = |base: &str| DateiConfig {
            base: base.parse().unwrap(),
            read_model_dir: PathBuf::from("/nowhere"),
            hidden: BTreeSet::new(),
            retry_after: Duration::from_secs(3600),
        };
        let (config_of_none, logs) = logs_of(|| datei_config(Ok(None), BASE));
        assert!(config_of_none.is_none());
        assert!(logs.contains("DATEI_BASE is not set: DaTEI is not mounted"), "{logs}");
        let (refused, logs) = logs_of(|| datei_config(Err("DATEI_READ_MODEL_DIR is not set".to_owned()), BASE));
        assert!(refused.is_none());
        assert!(logs.contains("DaTEI's configuration is refused"), "{logs}");
        for base in [
            "/dpe",
            "/dpe/datei",
            "/healthz",
            "/version",
            "/version/datei",
            "/telemetry",
            "/telemetry/collect",
            "/cpe",
            "/cpe/datei",
        ] {
            let (refused, logs) = logs_of(|| datei_config(Ok(Some(config(base))), BASE));
            assert!(refused.is_none(), "{base}");
            assert!(logs.contains("DATEI_BASE is refused") && logs.contains(base), "{base}: {logs}");
        }
        assert!(datei_base_refusal("/ark:", BASE).is_some());
        for base in ["/datei", "/dpex", "/cpe-datei", "/editions/datei"] {
            assert_eq!(
                datei_config(Ok(Some(config(base))), BASE).map(|c| c.base),
                Some(config(base).base),
                "{base}"
            );
        }
        assert!(
            datei_config(Ok(Some(config("/cpe"))), "").is_some(),
            "no CPE, no CPE base to avoid"
        );
    }

    #[tokio::test]
    async fn a_dateis_span_is_named_by_its_route_and_never_by_an_unmatched_path() {
        init_test_otel();
        let dir = tempfile::tempdir().unwrap();
        let (_folder, cpe) = things_and_offline(BASE);
        let router = app_with_datei(dpe().router(), &cpe, &datei(dir.path(), &[])).router;

        let view = "/datei/0ABC/span-view-k2m4";
        assert_eq!(status_of(router.clone(), view).await, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(span_of(view).name, "GET /datei/{project}/{view}");
        let unmatched = "/datei/0ABC/a/b/c/span-n5p6";
        assert_eq!(status_of(router.clone(), unmatched).await, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(span_of(unmatched).name, "GET");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_path_under_dateis_base_that_matches_no_route_is_dateis_404_and_not_dpes() {
        let dir = tempfile::tempdir().unwrap();
        let datei = datei(dir.path(), &[]);
        let (_folder, cpe) = things_and_offline(BASE);
        let router = app_with_datei(dpe().router(), &cpe, &datei).router;
        discovered(&datei).await;

        for uri in [
            "/datei",
            "/datei/",
            "/datei/0ABC",
            "/datei/0ABC/a/b/c/d",
            "/datei/nope/x/y/z",
        ] {
            let (status, headers, body) = get(&router, uri).await;
            assert_eq!((status, body.as_str()), (StatusCode::NOT_FOUND, DATEI_NOT_FOUND), "{uri}");
            assert_baseline(&headers, PAGE_CSP, uri);
        }
    }

    /// The answers DPE and CPE give with and without DaTEI beside them are the same, while DaTEI
    /// has not activated.
    #[tokio::test]
    async fn with_datei_mounted_and_its_activation_held_dpe_and_cpe_answer_as_without_it() {
        let dir = tempfile::tempdir().unwrap();
        let (_folder, cpe) = things_and_offline(BASE);
        let with_datei = app_with_datei(dpe().router(), &cpe, &datei(dir.path(), &[]));
        assert!(with_datei.cpe && with_datei.datei);
        let without = app(&dpe(), &cpe);

        for uri in [
            "/healthz",
            "/dpe/projects",
            "/dpe/projects/0803",
            "/favicon.ico",
            "/cpe/",
            "/cpe/things/",
            "/cpe/nope",
            "/cpe/offline/",
            "/nope",
        ] {
            let (status, _, body) = get(&with_datei.router, uri).await;
            let (expected_status, _, expected) = get(&without, uri).await;
            assert_eq!(
                (status, without_traceparent(&body)),
                (expected_status, without_traceparent(&expected)),
                "{uri}"
            );
        }
        for uri in [
            "/datei",
            "/datei/",
            "/datei/0ABC",
            "/datei/0ABC/theme.css",
            "/datei/_static/style.css",
        ] {
            let (status, headers, _) = get(&with_datei.router, uri).await;
            assert_unavailable(status, &headers, uri);
        }
    }

    #[tokio::test]
    async fn version_answers_the_unstamped_build_uncached_beside_dpe_cpe_and_datei() {
        let dir = tempfile::tempdir().unwrap();
        let (_folder, cpe) = things_and_offline(BASE);
        let with_datei = app_with_datei(dpe().router(), &cpe, &datei(dir.path(), &[]));
        assert!(with_datei.cpe && with_datei.datei);

        let (status, headers, body) = get(&with_datei.router, "/version").await;
        assert_eq!((status, body.as_str()), (StatusCode::OK, "dev"));
        assert_eq!(values_of(&headers, header::CACHE_CONTROL), ["no-store"]);
        assert_eq!(values_of(&headers, header::CONTENT_TYPE), ["text/plain; charset=utf-8"]);
    }

    #[tokio::test]
    async fn a_mount_that_panics_leaves_the_other_capabilities_serving() {
        let dir = tempfile::tempdir().unwrap();
        let (_folder, cpe) = things_and_offline(BASE);
        let datei = datei(dir.path(), &[]);

        let taken = dpe().router().route("/datei/", axum::routing::any(|| async { "taken" }));
        let (assembled, logs) = logs_of(|| app_with_datei(taken, &cpe, &datei));
        assert!(assembled.cpe && !assembled.datei);
        assert!(logs.contains("DATEI_BASE") && logs.contains("it is not mounted"), "{logs}");
        assert_eq!(status_of(assembled.router.clone(), "/cpe/things/").await, StatusCode::OK);
        assert_eq!(status_of(assembled.router.clone(), "/dpe/projects").await, StatusCode::OK);
        assert_eq!(status_of(assembled.router, "/datei/0ABC").await, StatusCode::NOT_FOUND);

        let taken = dpe().router().route("/cpe/", axum::routing::any(|| async { "taken" }));
        let (assembled, logs) = logs_of(|| app_with_datei(taken, &cpe, &datei));
        assert!(!assembled.cpe && assembled.datei);
        assert!(logs.contains("CPE_BASE") && logs.contains("it is not mounted"), "{logs}");
        assert_eq!(
            status_of(assembled.router.clone(), "/datei/0ABC").await,
            StatusCode::SERVICE_UNAVAILABLE
        );
        assert_eq!(status_of(assembled.router, "/dpe/projects").await, StatusCode::OK);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn datei_activates_when_cpe_is_not_mounted() {
        let dir = tempfile::tempdir().unwrap();
        let datei = datei(dir.path(), &[]);
        let router = app_with_datei(dpe().router(), &Cpe::new(&CpeConfig::default()), &datei).router;
        let (files, was_asked) = observed(FakeDateiFiles::new());

        activate_datei_in_background(datei, None, files, no_names(), Arc::default())
            .await
            .expect("DaTEI's activation ends");

        was_asked.try_recv().expect("DaTEI asked its port for projects");
        assert_eq!(status_of(router, "/datei/0ABC").await, StatusCode::NOT_FOUND, "discovery ran");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn datei_activates_once_cpes_first_activation_has_ended() {
        let folder = projects_folder(&[("things", "0001")]);
        let cpe = Cpe::new(&cpe_config(folder.path(), BASE));
        let (cpe_asked, cpe_was_asked) = mpsc::channel();
        let (release, released) = mpsc::channel();
        let cpe_activation = activate_in_background(
            &cpe,
            HeldProjection { asked: Mutex::new(cpe_asked), release: Mutex::new(released) },
            things_files(),
            Duration::from_secs(60),
        );
        tokio::task::spawn_blocking(move || cpe_was_asked.recv_timeout(Duration::from_secs(30)))
            .await
            .unwrap()
            .expect("CPE's activation asks the projection");
        let dir = tempfile::tempdir().unwrap();
        let (files, was_asked) = observed(FakeDateiFiles::new());

        let activation = activate_datei_in_background(
            datei(dir.path(), &[]),
            Some(cpe_activation),
            files,
            no_names(),
            Arc::default(),
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(was_asked.try_recv().is_err(), "DaTEI waits for CPE's first activation");
        assert!(!activation.is_finished());

        release.send(()).expect("CPE's activation is waiting");
        activation.await.expect("DaTEI's activation ends");
        was_asked.try_recv().expect("DaTEI asked its port for projects");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn datei_activates_when_cpes_activation_panics() {
        let cpe_activation = tokio::task::spawn_blocking(|| panic!("CPE's activation panics"));
        let dir = tempfile::tempdir().unwrap();
        let (files, was_asked) = observed(FakeDateiFiles::new());

        activate_datei_in_background(datei(dir.path(), &[]), Some(cpe_activation), files, no_names(), Arc::default())
            .await
            .expect("DaTEI's activation ends");

        was_asked.try_recv().expect("DaTEI asked its port for projects");
    }

    /// A file source whose first file read says so and returns once the test lets it.
    struct HeldSource {
        inner: Box<dyn FileSource>,
        asked: Mutex<Option<mpsc::Sender<()>>>,
        release: Mutex<mpsc::Receiver<()>>,
    }

    impl FileSource for HeldSource {
        fn layout(&self) -> Result<Vec<u8>, PortError> {
            self.inner.layout()
        }

        fn configuration(&self) -> Result<Vec<u8>, PortError> {
            self.inner.configuration()
        }

        fn file(&self, path: &LogicalPath) -> Result<Vec<u8>, PortError> {
            if let Some(asked) = self.asked.lock().unwrap().take() {
                let _ = asked.send(());
                let _ = self.release.lock().unwrap().recv_timeout(Duration::from_secs(30));
            }
            self.inner.file(path)
        }
    }

    /// One project, `0ABC`, whose first file read is held.
    struct HeldFiles {
        inner: FakeDateiFiles,
        source: Mutex<Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>>,
    }

    impl DateiFiles for HeldFiles {
        fn projects(&self) -> Result<Vec<Shortcode>, PortError> {
            self.inner.projects()
        }

        fn project(&self, shortcode: &Shortcode) -> Result<Box<dyn FileSource>, PortError> {
            let (asked, release) = self.source.lock().unwrap().take().expect("one project, asked once");
            Ok(Box::new(HeldSource {
                inner: self.inner.project(shortcode)?,
                asked: Mutex::new(Some(asked)),
                release: Mutex::new(release),
            }))
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_shutdown_during_a_datei_build_ends_the_activation_and_leaves_no_marker() {
        let dir = tempfile::tempdir().unwrap();
        let inner = FakeDateiFiles::new();
        inner.put(
            "0ABC".parse().unwrap(),
            datei_store_build_testing::builder_where(|_| true).build(),
        );
        let (asked, was_asked) = mpsc::channel();
        let (release, released) = mpsc::channel();
        let files = Arc::new(HeldFiles { inner, source: Mutex::new(Some((asked, released))) });
        let shutdown = Arc::new(AtomicBool::new(false));

        let activation =
            activate_datei_in_background(datei(dir.path(), &[]), None, files, no_names(), shutdown.clone());
        tokio::task::spawn_blocking(move || was_asked.recv_timeout(Duration::from_secs(60)))
            .await
            .unwrap()
            .expect("the build reads a file");
        assert!(
            std::fs::read_dir(dir.path())
                .unwrap()
                .any(|entry| entry.unwrap().file_name() == "0ABC.rebuilding"),
            "the build is under way"
        );
        shutdown.store(true, Ordering::SeqCst);
        release.send(()).expect("the read is waiting");

        tokio::time::timeout(Duration::from_secs(60), activation)
            .await
            .expect("the activation ends at its next cancellation check")
            .expect("DaTEI's activation ends");
        let left: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert!(left.is_empty(), "no marker, no build files: {left:?}");
    }

    /// DaTEI at [`DATEI_BASE`] with one project, `083C`, hidden: the reproduction fixture under
    /// the golden crawl's configuration, whose theme has tokens, the bundled Jost and a logo,
    /// built and ready; and CPE beside it.
    async fn themed_and_hidden() -> (tempfile::TempDir, tempfile::TempDir, axum::Router) {
        let dir = tempfile::tempdir().unwrap();
        let datei = datei(dir.path(), &["083C"]);
        let configuration =
            std::fs::read(repository_root().join("areas/access/datei/server/tests/golden/datei.toml")).unwrap();
        let mut project = datei_store_build_testing::builder_where(|_| true);
        project.configuration(configuration);
        let files = FakeDateiFiles::new();
        files.put("083C".parse().unwrap(), project.build());
        let (folder, cpe) = things_and_offline(BASE);
        let router = app_with_datei(dpe().router(), &cpe, &datei).router;
        activate_datei_in_background(datei, None, Arc::new(Unannounced(Arc::new(files))), no_names(), Arc::default())
            .await
            .expect("DaTEI's activation ends");
        (dir, folder, router)
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_hidden_datei_project_carries_x_robots_tag_through_the_host_on_every_answer_under_its_prefix() {
        let (_dir, _folder, router) = themed_and_hidden().await;

        let (status, headers, page) = get(&router, "/datei/083C").await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert_eq!(
            values_of(&headers, header::HeaderName::from_static("x-robots-tag")),
            ["noindex, nofollow"]
        );
        assert!(page.contains(ROBOTS_META), "the page carries the robots meta tag");
        for (uri, expected) in [
            ("/datei/083C/", StatusCode::NOT_FOUND),
            ("/datei/083C/theme.css", StatusCode::OK),
            ("/datei/083C/a/b/c/d", StatusCode::NOT_FOUND),
        ] {
            let (status, headers, body) = get(&router, uri).await;
            assert_eq!(status, expected, "{uri}: {body}");
            assert_eq!(
                values_of(&headers, header::HeaderName::from_static("x-robots-tag")),
                ["noindex, nofollow"],
                "{uri}"
            );
            if status == StatusCode::NOT_FOUND {
                assert_eq!(body, DATEI_NOT_FOUND, "{uri} is answered by DaTEI");
            }
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_themed_datei_projects_theme_logo_and_font_keep_their_headers_under_the_host() {
        let (_dir, _folder, router) = themed_and_hidden().await;

        let (status, headers, page) = get(&router, "/datei/083C").await;
        assert_eq!(status, StatusCode::OK);
        assert_baseline(&headers, PAGE_CSP, "a DaTEI page");
        let start = page.find("/datei/083C/theme.css?v=").expect("the page links theme.css");
        let theme = &page[start..start + page[start..].find('"').expect("the link ends")];

        let (status, headers, _) = get(&router, theme).await;
        assert_eq!(status, StatusCode::OK, "{theme}");
        assert!(
            headers[header::CACHE_CONTROL].to_str().unwrap().contains("immutable"),
            "{headers:?}"
        );
        let etag = headers[header::ETAG].to_str().unwrap().to_owned();
        assert!(etag.starts_with("W/\""), "{etag}");
        let mut req = request_with_peer(theme);
        req.headers_mut().insert(header::IF_NONE_MATCH, etag.parse().unwrap());
        let held = router.clone().oneshot(req).await.unwrap();
        assert_eq!(held.status(), StatusCode::NOT_MODIFIED);
        assert_eq!(held.headers()[header::ETAG], etag.as_str());
        assert!(held.headers()[header::CACHE_CONTROL].to_str().unwrap().contains("immutable"));

        let (status, logo, _) = get(&router, "/datei/083C/logo.svg").await;
        assert_eq!(status, StatusCode::OK);
        let (status, cpes, _) = get(&router, "/cpe/_static/cpe/dasch-logo-colour.svg").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            values_of(&logo, header::CONTENT_SECURITY_POLICY),
            values_of(&cpes, header::CONTENT_SECURITY_POLICY),
            "DaTEI's logo keeps the policy CPE sends on an SVG"
        );
        assert_baseline(&logo, SVG_CSP, "DaTEI's logo");

        // The page links the family's stylesheet, which names each face by its digest.
        let start = page.find("/datei/_static/fonts/").expect("the page links the theme's font");
        let stylesheet = &page[start..start + page[start..].find('"').expect("the link ends")];
        let (status, _, css) = get(&router, stylesheet).await;
        assert_eq!(status, StatusCode::OK, "{stylesheet}");
        let start = css
            .find("/datei/_static/fonts/jost-regular.")
            .expect("the stylesheet names Jost's regular face");
        let font = &css[start..start + css[start..].find(".woff2").expect("a woff2") + ".woff2".len()];
        let (status, encoding) = encoding_of(&router, font, Some("gzip, br")).await;
        assert_eq!((status, encoding), (StatusCode::OK, None), "a font is never compressed");
        let (_, headers, _) = get(&router, font).await;
        assert!(
            headers[header::CACHE_CONTROL].to_str().unwrap().contains("immutable"),
            "{headers:?}"
        );
        assert_eq!(values_of(&headers, header::X_CONTENT_TYPE_OPTIONS), ["nosniff"]);

        for (accept, expected) in [(Some("gzip"), Some("gzip")), (Some("br"), Some("br")), (None, None)] {
            let (status, encoding) = encoding_of(&router, "/datei/083C", accept).await;
            assert_eq!(
                (status, encoding.as_deref()),
                (StatusCode::OK, expected),
                "a DaTEI page for {accept:?}"
            );
        }
    }

    /// The reproduction fixture under the golden crawl's configuration, delivered by the bridge
    /// (flat stored names and a manifest, read by `media`'s adapter) and under its logical paths
    /// (the port's fake), each built by its own DaTEI behind the host.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_project_in_the_bridges_layout_renders_the_same_pages_as_under_its_logical_paths() {
        let configuration =
            std::fs::read(repository_root().join("areas/access/datei/server/tests/golden/datei.toml")).unwrap();
        let media = tempfile::tempdir().unwrap();
        let (delivered, paths) = datei_bridge_fixture::fixture(configuration.clone());
        datei_bridge_fixture::write_project(
            media.path(),
            "0ABC",
            datei_bridge_fixture::GENERATION,
            &*datei_bridge_fixture::source_of(delivered),
            &paths,
        );
        let logical = FakeDateiFiles::new();
        logical.put("0ABC".parse().unwrap(), datei_bridge_fixture::fixture(configuration).0);

        let ports: [Arc<dyn DateiFiles>; 2] = [
            Arc::new(Unannounced(Arc::new(media_store::LiveDateiFiles::new(media.path())))),
            Arc::new(Unannounced(Arc::new(logical))),
        ];
        let mut served = Vec::new();
        for files in ports {
            let dir = tempfile::tempdir().unwrap();
            let datei = datei(dir.path(), &[]);
            let router = app_with_datei(dpe().router(), &Cpe::new(&CpeConfig::default()), &datei).router;
            activate_datei_in_background(datei, None, files, no_names(), Arc::default())
                .await
                .expect("DaTEI's activation ends");
            served.push((dir, router));
        }

        for uri in [
            "/datei/0ABC",
            "/datei/0ABC/main",
            "/datei/0ABC/driven",
            "/datei/0ABC/theme.css",
        ] {
            let (status, _, bridge) = get(&served[0].1, uri).await;
            let (expected_status, _, logical) = get(&served[1].1, uri).await;
            assert_eq!((status, expected_status), (StatusCode::OK, StatusCode::OK), "{uri}: {bridge}");
            assert_eq!(without_traceparent(&bridge), without_traceparent(&logical), "{uri}");
        }
    }

    /// `media`'s poll wired to DaTEI's follow: a project served from a generation the bridge
    /// wrote serves the next one once its Ready token names it, without a restart; it answers 503
    /// while the new model builds, never from a half-built one.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_bridge_written_project_serves_its_next_generation_once_its_ready_token_names_it() {
        const HOME: &str = "https://example.org/edition";
        const NEXT_HOME: &str = "https://example.org/next-edition";
        const NEXT_GENERATION: &str = "20261202T000000Z-1e6f2b8c";
        let configuration = String::from_utf8(
            std::fs::read(repository_root().join("areas/access/datei/server/tests/golden/datei.toml")).unwrap(),
        )
        .unwrap();
        assert!(configuration.contains(HOME), "the golden theme links its home page");
        let media = tempfile::tempdir().unwrap();
        let (delivered, paths) = datei_bridge_fixture::fixture(configuration.clone());
        datei_bridge_fixture::write_project(
            media.path(),
            "0ABC",
            datei_bridge_fixture::GENERATION,
            &*datei_bridge_fixture::source_of(delivered),
            &paths,
        );
        let dir = tempfile::tempdir().unwrap();
        let datei = datei(dir.path(), &[]);
        let router = app_with_datei(dpe().router(), &Cpe::new(&CpeConfig::default()), &datei).router;
        let files = media_store::LiveDateiFiles::new(media.path()).with_poll_interval(Duration::from_millis(50));
        let shutdown = Arc::new(AtomicBool::new(false));
        // A failed assertion still ends the follow, which the test's runtime waits for.
        let _shutdown_on_drop = ShutdownOnDrop(shutdown.clone());
        let activation = activate_datei_in_background(datei, None, Arc::new(files), no_names(), shutdown.clone());

        let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
        let first = loop {
            let (status, _, page) = get(&router, "/datei/0ABC").await;
            if status == StatusCode::OK {
                break page;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "the first generation is served: {status}"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        assert!(first.contains(&format!("\"{HOME}\"")), "the first generation's home link");

        let (next, _) = datei_bridge_fixture::fixture(configuration.replace(HOME, NEXT_HOME));
        datei_bridge_fixture::write_project(
            media.path(),
            "0ABC",
            NEXT_GENERATION,
            &*datei_bridge_fixture::source_of(next),
            &paths,
        );
        let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
        loop {
            let (status, _, page) = get(&router, "/datei/0ABC").await;
            assert!(
                status == StatusCode::OK || status == StatusCode::SERVICE_UNAVAILABLE,
                "a model or 503 while the new one builds: {status}"
            );
            if page.contains(NEXT_HOME) {
                break;
            }
            assert!(tokio::time::Instant::now() < deadline, "the next generation is served");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        shutdown.store(true, Ordering::SeqCst);
        tokio::time::timeout(Duration::from_secs(60), activation)
            .await
            .expect("the follow ends at the shutdown")
            .expect("DaTEI's activation ends");
    }
}
