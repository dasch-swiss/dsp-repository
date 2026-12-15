//! `serve()` and `shutdown_signal`.

use std::sync::atomic::Ordering;

use crate::observability::SUBSCRIBER_READY;

#[tokio::main]
pub(crate) async fn serve() -> std::process::ExitCode {
    use std::process::ExitCode;

    // Before OTel init, so a panic during init is captured; the hook writes to stderr until
    // `SUBSCRIBER_READY` is set.
    crate::observability::install_tracing_panic_hook();
    // Before any HTTP client is built: the VRE bridge's and the profiler's.
    crate::observability::install_crypto_provider();

    // Before OTel, so the log-export decision reads the layered config. Reported rather than
    // `expect`ed: figment's error names the file, key and expected type.
    let config = match crate::config::EditorConfig::load() {
        Ok(config) => config,
        Err(e) => {
            eprintln!("deposit-server: failed to load configuration: {e}");
            eprintln!("  checked: code defaults, ./editor.toml, then EDITOR_* environment variables");
            return ExitCode::FAILURE;
        }
    };

    let (logger_provider, _otel_guard) = crate::observability::init_otel(&config);

    // The panic hook emits structured events from here on.
    SUBSCRIBER_READY.store(true, Ordering::Release);

    let _pyroscope_agent = crate::observability::init_pyroscope();

    // Reported as unset rather than as an invented default path.
    let data_dir = config
        .data_dir
        .as_deref()
        .map_or_else(|| "<unset>".to_string(), |path| path.display().to_string());
    let db_dir = config
        .db_dir
        .as_deref()
        .map_or_else(|| "<unset, in-memory>".to_string(), |path| path.display().to_string());
    tracing::info!(
        env = %config.env,
        public_dir = %config.public_dir.display(),
        data_dir = %data_dir,
        db_dir = %db_dir,
        smtp_host = %config.smtp_host.as_deref().unwrap_or("<unset, console fallback>"),
        "editor configuration loaded"
    );

    // Opened before the listener binds, so a bad mount stops the process with a message naming
    // the cause. Held for the life of the process: a shared-cache in-memory database exists
    // only while a connection to it is open. Identity's first, then the editor's.
    let identity_db =
        match identity_store::Database::open(config.identity_db_source(), config.db_readers, config.db_busy_timeout())
            .await
        {
            Ok(db) => std::sync::Arc::new(db),
            Err(e) => {
                tracing::error!(error = %e, "failed to open identity's database");
                return ExitCode::FAILURE;
            }
        };
    let editor_db = match editor_store::Database::open(
        config.editor_db_source(),
        config.db_readers,
        config.db_busy_timeout(),
    )
    .await
    {
        Ok(db) => std::sync::Arc::new(db),
        Err(e) => {
            tracing::error!(error = %e, "failed to open the editor's database");
            return ExitCode::FAILURE;
        }
    };

    let css_href = crate::assets::resolve_css_href(&config.public_dir);
    let identity_settings = config.identity_settings(css_href.clone());
    let auth = identity_settings.auth();
    let identity = match identity_web::Identity::start(
        identity_settings,
        identity_db.clone(),
        std::sync::Arc::new(editor_store::LiveOpenWork::new(editor_db.clone(), config.data_dir.as_deref())),
    )
    .await
    {
        Ok(identity) => identity,
        Err(e) => {
            tracing::error!(error = %e, "identity could not start");
            return ExitCode::FAILURE;
        }
    };

    let addr: std::net::SocketAddr = config
        .site_addr
        .parse()
        .unwrap_or_else(|e| panic!("invalid site address (EDITOR_SITE_ADDR) {:?}: {e}", config.site_addr));

    // Loud, at `warn`: this deployment puts a live credential on a page.
    if config.reveals_login_code() {
        tracing::warn!(
            "showing login codes on screen: no mail relay, no persistent database, and EDITOR_ENV is not PROD. \
             Intended for the PR preview and local runs. Setting EDITOR_SMTP_HOST or EDITOR_DB_DIR turns it off, \
             and EDITOR_ENV=PROD can never turn it on"
        );
    }

    let editor = editor_web::Editor::start(
        config.editor_settings(css_href.clone()),
        editor_db,
        std::sync::Arc::new(identity_store::LiveAuthenticator::new(identity_db.clone(), auth)),
        std::sync::Arc::new(identity_store::LiveUserDirectory::new(identity_db.clone())),
    )
    .await;

    // After `init_otel`, which installs the meter provider its instruments come from, and before
    // the app, which mounts its pages. It never stops this process: unconfigured, misconfigured or
    // not built, it logs why and does nothing, and its pages say so. Built on a blocking thread,
    // since it checks paths and signs a probe token per key; `start` returns at once.
    let raw = config.vre_bridge_settings();
    let history = config.vre_bridge_history();
    let meter = opentelemetry::global::meter(vre_bridge_server::METER_SCOPE);
    let built = {
        let meter = meter.clone();
        tokio::task::spawn_blocking(move || vre_bridge_server::VreBridge::from_raw(raw, &meter, history)).await
    };
    let bridge = bridge_or_inactive(built, &meter);
    let app = crate::router::build_app(
        identity.router(),
        editor.router(),
        bridge_router(
            &bridge,
            identity_store::LiveBridgeAuthenticator::new(identity_db.clone(), auth),
            identity_store::LiveBridgeDirectory::new(identity_db),
            css_href.clone(),
        ),
        css_href,
        &config.public_dir,
    );
    bridge.start();

    tracing::info!("listening on http://{}", &addr);
    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .unwrap_or_else(|e| panic!("failed to bind to {addr}: {e}"));
    axum::serve(listener, app.into_make_service_with_connect_info::<std::net::SocketAddr>())
        .with_graceful_shutdown(shutdown_signal())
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

/// The bridge the build task returned, or an inactive one when the task did not finish (a panic
/// in `from_raw`), so `/vre-bridge` still answers and `vre_bridge.active` reports `0` on `meter`.
pub(crate) fn bridge_or_inactive(
    built: Result<vre_bridge_server::VreBridge, tokio::task::JoinError>,
    meter: &opentelemetry::metrics::Meter,
) -> vre_bridge_server::VreBridge {
    built.unwrap_or_else(|join| {
        tracing::error!(panicked = join.is_panic(), "the VRE bridge could not be built; it does nothing");
        vre_bridge_server::VreBridge::inactive(vre_bridge_server::Inactive::NotBuilt, meter)
    })
}

/// The bridge's pages over identity's adapters.
pub(crate) fn bridge_router(
    bridge: &vre_bridge_server::VreBridge,
    authenticator: identity_store::LiveBridgeAuthenticator,
    directory: identity_store::LiveBridgeDirectory,
    css_href: String,
) -> axum::Router {
    bridge.router(vre_bridge_server::BridgeWeb {
        authenticator: std::sync::Arc::new(authenticator),
        directory: std::sync::Arc::new(directory),
        css_href,
        traceparent: crate::traceparent::extract_traceparent,
    })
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
mod tests {
    use super::*;
    use crate::test_support::{a_session, a_user, body_string, get, test_state, with_cookie};

    #[tokio::test]
    async fn test_a_bridge_whose_build_panics_still_serves_its_page_as_inactive() {
        use identity_web::test_support::SESSION;
        use tower::ServiceExt;

        let built =
            tokio::task::spawn_blocking(|| -> vre_bridge_server::VreBridge { panic!("from_raw panicked") }).await;
        let bridge = bridge_or_inactive(built, &opentelemetry::global::meter("test"));
        assert_eq!(bridge.inactive_reason(), Some(&vre_bridge_server::Inactive::NotBuilt));

        let (state, _) = test_state("bridge-not-built").await;
        let app = crate::test_support::bridge_router_over(&bridge, &state);
        let id = a_user(&state, "member@dasch.swiss", "A Member", "staff", &[]).await;
        let session = a_session(&state, &id).await;
        let response = app.oneshot(with_cookie(get("/vre-bridge"), SESSION, &session)).await.unwrap();
        assert_eq!(response.status(), axum::http::StatusCode::OK);
        let body = body_string(response).await;
        assert!(body.contains("The bridge is inactive"), "{body}");
        assert!(body.contains("the VRE bridge could not be built"), "{body}");
    }

    /// An active bridge's settings over fresh directories in `root`, its one server's client
    /// built and never reached.
    fn active_settings(root: &std::path::Path) -> vre_bridge_server::RawSettings {
        let path = |name: &str| root.join(name).display().to_string();
        for dir in ["sync", "media", "work", "inputs"] {
            std::fs::create_dir(root.join(dir)).unwrap();
        }
        let key = root.join("signing-key.pem");
        std::fs::write(&key, include_str!("../../vre-bridge/client/testdata/ed25519-private.pem")).unwrap();
        vre_bridge_server::RawSettings {
            sync_dir: Some(path("sync")),
            media_dir: Some(path("media")),
            work_dir: Some(path("work")),
            inputs_dir: Some(path("inputs")),
            lock_file: Some(path("vre-bridge.lock")),
            allowlist: Some("0803=prod".to_owned()),
            servers: Some("prod=https://prod.example.test".to_owned()),
            key_ids: Some("prod=test-kid".to_owned()),
            signing_key_files: Some(format!("prod={}", key.display()).into()),
            ..vre_bridge_server::RawSettings::default()
        }
    }

    /// The bridge's status page as a `staff` account sees it in the assembled app, and the app's
    /// `/healthz` status.
    async fn status_page(bridge: &vre_bridge_server::VreBridge, label: &str) -> (String, axum::http::StatusCode) {
        use identity_web::test_support::SESSION;
        use tower::ServiceExt;

        let (state, _) = test_state(label).await;
        let app = crate::router::build_app(
            crate::test_support::identity_router(&state),
            crate::test_support::editor_router(&state),
            crate::test_support::bridge_router_over(bridge, &state),
            "/assets/app.css".to_owned(),
            "nonexistent-test-dir".as_ref(),
        );
        let id = a_user(&state, "member@dasch.swiss", "A Member", "staff", &[]).await;
        let session = a_session(&state, &id).await;
        let page = app
            .clone()
            .oneshot(with_cookie(get("/vre-bridge"), SESSION, &session))
            .await
            .unwrap();
        assert_eq!(page.status(), axum::http::StatusCode::OK);
        let healthz = app.oneshot(get("/healthz")).await.unwrap().status();
        (body_string(page).await, healthz)
    }

    #[tokio::test]
    async fn test_without_editor_db_dir_no_history_file_is_created_and_the_page_says_none_is_kept() {
        crate::observability::install_crypto_provider();
        let root = tempfile::tempdir().unwrap();
        let config = crate::config::EditorConfig::default();
        assert_eq!(config.db_dir, None);
        let meter = opentelemetry::global::meter(vre_bridge_server::METER_SCOPE);

        let bridge =
            vre_bridge_server::VreBridge::from_raw(active_settings(root.path()), &meter, config.vre_bridge_history());

        assert!(bridge.is_active(), "{:?}", bridge.inactive_reason());
        let (page, _) = status_page(&bridge, "bridge-no-history").await;
        assert!(
            page.contains("No history is kept: <code>EDITOR_DB_DIR</code> is unset."),
            "{page}"
        );
        let mut seen = vec![root.path().to_owned()];
        while let Some(dir) = seen.pop() {
            for entry in std::fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                assert_ne!(
                    path.file_name(),
                    Some(vre_bridge_server::HISTORY_FILE.as_ref()),
                    "{}",
                    path.display()
                );
                if path.is_dir() {
                    seen.push(path);
                }
            }
        }
    }

    #[tokio::test]
    async fn test_with_the_history_file_unusable_the_app_serves_and_the_page_says_it_is_unavailable() {
        crate::observability::install_crypto_provider();
        let root = tempfile::tempdir().unwrap();
        // A directory where the file should be: unusable for root too, unlike a read-only
        // directory.
        let file = root.path().join(vre_bridge_server::HISTORY_FILE);
        std::fs::create_dir(&file).unwrap();
        let meter = opentelemetry::global::meter(vre_bridge_server::METER_SCOPE);

        let bridge = vre_bridge_server::VreBridge::from_raw(active_settings(root.path()), &meter, Some(file));

        assert!(bridge.is_active(), "{:?}", bridge.inactive_reason());
        let (page, healthz) = status_page(&bridge, "bridge-history-unusable").await;
        assert!(page.contains("History unavailable."), "{page}");
        assert_eq!(healthz, axum::http::StatusCode::OK);
    }
}
