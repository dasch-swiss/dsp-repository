//! `identity-web`: identity's pages, handlers and routes behind the [`Identity`] facade
//! (`areas/deposit/ADR-0004`). The root names no `identity-core` type: it passes plain
//! [`IdentitySettings`] in and merges the router out.

#[cfg(test)]
mod fixtures;
mod handlers;
mod pages;
mod routes;
mod shell;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
mod traceparent;

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use identity_core::login::AuthConfig;
/// What the root's configuration check reads: the login code's lifetime and the address shape.
pub use identity_core::login::{is_plausible_address, CODE_TTL};
use identity_core::repository::IdentityRepositories;
use identity_ports::OpenWork;

pub use crate::handlers::google::{keep_callback_query_out_of_spans, CallbackQuery};
pub use crate::routes::route_paths;
#[cfg(any(test, feature = "test-support"))]
pub use crate::routes::ISSUE_BURST;
use crate::shell::IdentityState;

/// No `Debug`: it holds the RDU members' addresses, and no address may reach a log.
#[derive(Clone)]
pub struct IdentitySettings {
    pub css_href: String,
    pub login_cooldown: Duration,
    pub login_max_failed: u32,
    pub login_lockout: Duration,
    pub mail_daily_cap: u64,
    pub mail_account_daily_cap: u64,
    pub session_absolute: Duration,
    pub session_idle: Duration,
    pub smtp_break_glass: bool,
    /// `None` selects the console transport.
    pub smtp_host: Option<String>,
    pub smtp_port: u16,
    pub smtp_credentials: Option<(String, SmtpPassword)>,
    /// Selector and key file for DKIM-signing every sent message; `None` sends unsigned.
    pub dkim: Option<(String, PathBuf)>,
    pub smtp_from: String,
    pub rdu_addresses: Vec<String>,
    pub reveal_login_code: bool,
    pub google: Option<GoogleSettings>,
}

impl IdentitySettings {
    #[must_use]
    pub fn auth(&self) -> AuthConfig {
        AuthConfig {
            cooldown: self.login_cooldown,
            max_failed: self.login_max_failed,
            lockout: self.login_lockout,
            daily_cap: self.mail_daily_cap,
            account_daily_cap: self.mail_account_daily_cap,
            session_absolute: self.session_absolute,
            session_idle: self.session_idle,
            break_glass: self.smtp_break_glass,
        }
    }
}

/// The relay password, with a redacted `Debug`.
#[derive(Clone)]
pub struct SmtpPassword(String);

impl SmtpPassword {
    #[must_use]
    pub fn new(value: String) -> Self {
        Self(value)
    }
}

impl fmt::Debug for SmtpPassword {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SmtpPassword(redacted)")
    }
}

#[derive(Clone)]
pub struct GoogleSettings {
    pub client_id: String,
    pub client_secret: String,
    pub redirect_url: String,
}

impl fmt::Debug for GoogleSettings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GoogleSettings")
            .field("client_id", &self.client_id)
            .field("client_secret", &"redacted")
            .field("redirect_url", &self.redirect_url)
            .finish()
    }
}

/// Each is fatal: with no administrator nobody can administer the service, and a misconfigured
/// relay would otherwise fail at the first login.
#[derive(Debug, thiserror::Error)]
pub enum StartupError {
    #[error("failed to create the configured RDU accounts: {0}")]
    Rdu(identity_core::repository::RepositoryError),
    #[error("failed to configure the SMTP relay: {0}")]
    Mail(identity_store::mail::SmtpSetupError),
    #[error("failed to configure Google sign-in: {0}")]
    Google(identity_store::google::GoogleSetupError),
}

pub struct Identity {
    state: IdentityState,
}

impl Identity {
    /// Create the configured RDU accounts or add them to `rdu`, build the mailer and spawn the
    /// hourly sweep, in that order.
    pub async fn start(
        settings: IdentitySettings,
        store: Arc<dyn IdentityRepositories>,
        open_work: Arc<dyn OpenWork>,
    ) -> Result<Self, StartupError> {
        let changed = handlers::accounts::ensure_rdu(&*store, &settings.rdu_addresses, jiff::Timestamp::now())
            .await
            .map_err(StartupError::Rdu)?;
        tracing::info!(
            rdu.configured = settings.rdu_addresses.len(),
            rdu.changed = changed,
            "RDU accounts reconciled with configuration"
        );

        let mailer = identity_store::mail::mailer(
            settings.smtp_host.as_deref(),
            settings.smtp_port,
            settings
                .smtp_credentials
                .as_ref()
                .map(|(username, password)| (username.as_str(), password.0.as_str())),
            settings
                .dkim
                .as_ref()
                .map(|(selector, key_file)| (selector.as_str(), key_file.as_path())),
            &settings.smtp_from,
        )
        .map_err(StartupError::Mail)?;
        tracing::info!(mail.transport = %mailer.describe(), "mail transport ready");

        let google = match &settings.google {
            Some(google) => Some(Arc::new(
                identity_store::google::GoogleOidc::google(
                    &google.client_id,
                    &google.client_secret,
                    &google.redirect_url,
                )
                .map_err(StartupError::Google)?,
            ) as Arc<dyn identity_core::google::GoogleSignIn>),
            None => None,
        };
        tracing::info!(google.configured = google.is_some(), "Google sign-in");

        spawn_sweep(Arc::clone(&store));

        Ok(Self {
            state: IdentityState {
                auth: settings.auth(),
                css_href: settings.css_href,
                reveal_login_code: settings.reveal_login_code,
                known_addresses: if settings.reveal_login_code {
                    settings.rdu_addresses.clone()
                } else {
                    Vec::new()
                },
                store,
                open_work,
                mailer,
                google,
            },
        })
    }

    /// Untraced and without CSRF: the root wraps them in its layers.
    pub fn router(&self) -> axum::Router {
        routes::routes(self.state.google.is_some())
            .into_iter()
            .fold(axum::Router::new(), |router, (path, handlers)| router.route(path, handlers))
            .with_state(self.state.clone())
    }
}

#[cfg(any(test, feature = "test-support"))]
impl Identity {
    /// None of [`Identity::start`]'s startup work, and the login code is never revealed.
    #[must_use]
    pub fn for_test(
        store: Arc<dyn IdentityRepositories>,
        open_work: Arc<dyn OpenWork>,
        mailer: Arc<dyn identity_core::mail::Mailer>,
        auth: AuthConfig,
    ) -> Self {
        Self {
            state: IdentityState {
                css_href: "/assets/app.css".to_string(),
                store,
                open_work,
                mailer,
                auth,
                reveal_login_code: false,
                known_addresses: Vec::new(),
                google: None,
            },
        }
    }

    #[must_use]
    pub fn with_google(mut self, google: impl identity_core::google::GoogleSignIn + 'static) -> Self {
        self.state.google = Some(Arc::new(google));
        self
    }
}

/// The only thing that bounds unused login codes, sessions and the append-only send log.
/// Detached rather than drained on shutdown: the next start sweeps what is left.
fn spawn_sweep(store: Arc<dyn IdentityRepositories>) {
    use identity_core::repository::{LoginCodeRepository, MailSendRepository, SessionRepository};

    const CLEANUP_INTERVAL: Duration = Duration::from_secs(60 * 60);
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(CLEANUP_INTERVAL);
        // The first tick completes immediately; the sweep is for what has
        // aged out, so start one interval in.
        ticker.tick().await;
        loop {
            ticker.tick().await;
            let now = jiff::Timestamp::now();
            // Pruned at the caps' own window: a shorter one would hand back spent budget.
            let window_start = now - identity_core::login::delta(identity_core::login::SEND_WINDOW);
            match (
                LoginCodeRepository::delete_expired(&*store, now).await,
                SessionRepository::delete_expired(&*store, now).await,
                MailSendRepository::delete_before(&*store, window_start).await,
            ) {
                (Ok(codes), Ok(sessions), Ok(sends)) if codes > 0 || sessions > 0 || sends > 0 => {
                    tracing::info!(codes, sessions, sends, "swept expired login codes, sessions and send records");
                }
                (Ok(_), Ok(_), Ok(_)) => {}
                (codes, sessions, sends) => {
                    // Not fatal — nothing depends on the sweep succeeding,
                    // and it runs again in an hour.
                    if let Err(error) = codes {
                        tracing::warn!(error = %error, "could not sweep expired login codes");
                    }
                    if let Err(error) = sessions {
                        tracing::warn!(error = %error, "could not sweep expired sessions");
                    }
                    if let Err(error) = sends {
                        tracing::warn!(error = %error, "could not prune the mail send log");
                    }
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_debug_of_google_settings_hides_the_secret() {
        let settings = GoogleSettings {
            client_id: "client.apps.googleusercontent.com".to_string(),
            client_secret: "s3cr3t-value".to_string(),
            redirect_url: "https://editor.example.test/login/google/callback".to_string(),
        };
        let rendered = format!("{settings:?}");
        assert!(!rendered.contains("s3cr3t-value"), "{rendered}");
        assert!(rendered.contains("client.apps.googleusercontent.com"), "{rendered}");
    }

    fn settings(google: Option<GoogleSettings>) -> IdentitySettings {
        IdentitySettings {
            css_href: "/assets/app.css".to_string(),
            login_cooldown: Duration::from_secs(60),
            login_max_failed: 10,
            login_lockout: Duration::from_secs(900),
            mail_daily_cap: 500,
            mail_account_daily_cap: 20,
            session_absolute: Duration::from_secs(3600),
            session_idle: Duration::from_secs(600),
            smtp_break_glass: false,
            smtp_host: None,
            smtp_port: 587,
            smtp_credentials: None,
            dkim: None,
            smtp_from: "editor@example.test".to_string(),
            rdu_addresses: Vec::new(),
            reveal_login_code: false,
            google,
        }
    }

    #[tokio::test]
    async fn test_start_mounts_the_google_routes_only_when_configured_and_fetches_nothing() {
        use tower::ServiceExt;

        let _ = rustls::crypto::ring::default_provider().install_default();
        let google = GoogleSettings {
            client_id: "client.apps.googleusercontent.com".to_string(),
            client_secret: "s3cr3t-value".to_string(),
            redirect_url: "https://editor.example.test/login/google/callback".to_string(),
        };
        for (configured, expected) in [
            (Some(google), axum::http::StatusCode::SEE_OTHER),
            (None, axum::http::StatusCode::NOT_FOUND),
        ] {
            let store = crate::fixtures::open_test_db(&format!("start-google-{}", expected.as_u16()))
                .await
                .identity;
            let identity = Identity::start(settings(configured), store, Arc::new(identity_ports::FakeOpenWork::new()))
                .await
                .expect("starts without reaching Google");
            let response = identity.router().oneshot(crate::fixtures::get("/login/google")).await.unwrap();
            assert_eq!(response.status(), expected);
        }
    }

    #[tokio::test]
    async fn test_the_login_page_lists_the_rdu_addresses_only_where_the_code_is_revealed() {
        use tower::ServiceExt;

        for reveal in [true, false] {
            let store = crate::fixtures::open_test_db(&format!("start-known-addresses-{reveal}"))
                .await
                .identity;
            let identity = Identity::start(
                IdentitySettings {
                    rdu_addresses: vec!["rdu@example.test".to_string()],
                    reveal_login_code: reveal,
                    ..settings(None)
                },
                store,
                Arc::new(identity_ports::FakeOpenWork::new()),
            )
            .await
            .expect("starts");
            let response = identity.router().oneshot(crate::fixtures::get("/login")).await.unwrap();
            let body = crate::fixtures::body_string(response).await;
            assert_eq!(body.contains("rdu@example.test"), reveal, "reveal: {reveal}: {body}");
        }
    }
}
