//! Application configuration.
//!
//! Layered configuration following Twelve-Factor App Factor III, mirroring
//! `DpeConfig`:
//! 1. Defaults (in code)
//! 2. Config file (optional `editor.toml`)
//! 3. Environment variables (`EDITOR_*` prefix, override all)

use std::fmt;
use std::path::{Path, PathBuf};

use figment::providers::{Env, Format, Serialized, Toml};
use figment::Figment;
use identity_web::CODE_TTL;
use serde::{Deserialize, Serialize};

/// A configured value that must never reach a log.
///
/// The `Debug` implementation is the point: `EditorConfig` derives `Debug`, and
/// without this a single `{:?}` anywhere — a panic message, a startup dump, a
/// future `tracing::debug!` — would print the relay password.
///
/// `Serialize` is required because figment seeds its defaults by serializing
/// `EditorConfig::default()`, where this is `None`. Nothing else serializes the
/// config, and nothing should.
#[derive(Clone, Serialize)]
pub struct Secret(String);

impl<'de> Deserialize<'de> for Secret {
    /// Hand-written, and load-bearing.
    ///
    /// figment magic-parses environment values, so `EDITOR_SMTP_PASSWORD=1234567890` arrives as a
    /// number. A derived `Deserialize` on this newtype would reject it, and figment's type-mismatch
    /// error prints the value it found — straight to stderr through `serve()`'s config-load report.
    /// [`Secret`]'s redacting [`fmt::Debug`] cannot help with that: the value leaks while it is
    /// being turned *into* a `Secret`, upstream of the type. Accepting every scalar shape and
    /// stringifying it removes the failure, and with it the message.
    ///
    /// One edge worth knowing: a password figment reads as a *number* is stringified back from the
    /// parsed value, so a leading zero (`0755`) or a trailing one (`1.10`) is not preserved. It
    /// fails closed — the relay rejects the credential — but choose a password that is not purely
    /// numeric.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(AnyScalar).map(Secret)
    }
}

/// Any scalar, as text: what [`Secret`] and the VRE bridge's settings are read through.
struct AnyScalar;

impl serde::de::Visitor<'_> for AnyScalar {
    type Value = String;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Deliberately says nothing about what was found.
        f.write_str("a scalar value")
    }

    fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<String, E> {
        Ok(value.to_string())
    }

    fn visit_string<E: serde::de::Error>(self, value: String) -> Result<String, E> {
        Ok(value)
    }

    fn visit_u64<E: serde::de::Error>(self, value: u64) -> Result<String, E> {
        Ok(value.to_string())
    }

    fn visit_i64<E: serde::de::Error>(self, value: i64) -> Result<String, E> {
        Ok(value.to_string())
    }

    fn visit_u128<E: serde::de::Error>(self, value: u128) -> Result<String, E> {
        Ok(value.to_string())
    }

    fn visit_i128<E: serde::de::Error>(self, value: i128) -> Result<String, E> {
        Ok(value.to_string())
    }

    fn visit_f64<E: serde::de::Error>(self, value: f64) -> Result<String, E> {
        Ok(value.to_string())
    }

    fn visit_bool<E: serde::de::Error>(self, value: bool) -> Result<String, E> {
        Ok(value.to_string())
    }
}

/// An optional setting read as text whatever figment parsed it as.
fn optional_text<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<String>, D::Error> {
    struct Text(String);

    impl<'de> Deserialize<'de> for Text {
        fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            deserializer.deserialize_any(AnyScalar).map(Text)
        }
    }

    Ok(Option::<Text>::deserialize(deserializer)?.map(|Text(text)| text))
}

/// The VRE bridge's settings, `EDITOR_VRE_BRIDGE_*`, tabled with their defaults in
/// `docs/src/vre-bridge/operations.md`. Each is read as text and handed to the bridge unchecked:
/// the bridge parses them and applies the defaults, and a value it refuses leaves the bridge
/// inactive rather than failing this load (`areas/deposit/ADR-0005`: the bridge never stops
/// `deposit-server`). All unset, the bridge does nothing.
#[derive(Debug, Default, Deserialize, Serialize)]
pub struct VreBridgeConfig {
    #[serde(default, deserialize_with = "optional_text")]
    pub vre_bridge_sync_dir: Option<String>,
    #[serde(default, deserialize_with = "optional_text")]
    pub vre_bridge_media_dir: Option<String>,
    #[serde(default, deserialize_with = "optional_text")]
    pub vre_bridge_lock_file: Option<String>,
    #[serde(default, deserialize_with = "optional_text")]
    pub vre_bridge_allowlist: Option<String>,
    #[serde(default, deserialize_with = "optional_text")]
    pub vre_bridge_servers: Option<String>,
    #[serde(default, deserialize_with = "optional_text")]
    pub vre_bridge_iiif_bases: Option<String>,
    #[serde(default, deserialize_with = "optional_text")]
    pub vre_bridge_key_ids: Option<String>,
    /// Paths, but held as a [`Secret`]: a key pasted where its path belongs must not reach a log.
    #[serde(default)]
    pub vre_bridge_signing_key_files: Option<Secret>,
    #[serde(default, deserialize_with = "optional_text")]
    pub vre_bridge_service_name: Option<String>,
    #[serde(default, deserialize_with = "optional_text")]
    pub vre_bridge_inputs_dir: Option<String>,
    #[serde(default, deserialize_with = "optional_text")]
    pub vre_bridge_work_dir: Option<String>,
    #[serde(default, deserialize_with = "optional_text")]
    pub vre_bridge_nightly_at: Option<String>,
    #[serde(default, deserialize_with = "optional_text")]
    pub vre_bridge_time_zone: Option<String>,
    #[serde(default, deserialize_with = "optional_text")]
    pub vre_bridge_dump_retries: Option<String>,
    #[serde(default, deserialize_with = "optional_text")]
    pub vre_bridge_dump_retry_secs: Option<String>,
    #[serde(default, deserialize_with = "optional_text")]
    pub vre_bridge_request_timeout_secs: Option<String>,
    #[serde(default, deserialize_with = "optional_text")]
    pub vre_bridge_export_timeout_secs: Option<String>,
    #[serde(default, deserialize_with = "optional_text")]
    pub vre_bridge_export_poll_secs: Option<String>,
    #[serde(default, deserialize_with = "optional_text")]
    pub vre_bridge_download_timeout_secs: Option<String>,
    #[serde(default, deserialize_with = "optional_text")]
    pub vre_bridge_file_timeout_secs: Option<String>,
    #[serde(default, deserialize_with = "optional_text")]
    pub vre_bridge_max_dump_bytes: Option<String>,
    #[serde(default, deserialize_with = "optional_text")]
    pub vre_bridge_max_unpacked_bytes: Option<String>,
    #[serde(default, deserialize_with = "optional_text")]
    pub vre_bridge_max_file_bytes: Option<String>,
    #[serde(default, deserialize_with = "optional_text")]
    pub vre_bridge_max_project_files_bytes: Option<String>,
    #[serde(default, deserialize_with = "optional_text")]
    pub vre_bridge_project_files_timeout_secs: Option<String>,
    #[serde(default, deserialize_with = "optional_text")]
    pub vre_bridge_overrides: Option<String>,
}

impl Secret {
    /// The plaintext. Named so that every use is greppable.
    pub fn expose(&self) -> &str {
        &self.0
    }

    #[cfg(test)]
    pub(crate) fn for_test(value: &str) -> Self {
        Self(value.to_string())
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(redacted)")
    }
}

/// Why the configuration could not be used.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    /// A value of the wrong type, or a malformed `editor.toml`.
    #[error(transparent)]
    Load(#[from] Box<figment::Error>),

    /// Every value parsed, but the combination is not usable. Separate from
    /// [`Self::Load`] because figment cannot express a rule that spans two keys,
    /// and those are the rules that silently lock people out.
    #[error("invalid configuration: {0}")]
    Invalid(String),
}

/// Metadata editor configuration.
///
/// Loaded from defaults → `editor.toml` (optional) → `EDITOR_*` env vars.
#[derive(Debug, Deserialize, Serialize)]
pub struct EditorConfig {
    /// Address the HTTP server binds to. Default `127.0.0.1:4100` — deliberately
    /// not DPE's 4000, so both services can run locally at the same time.
    /// Production: `0.0.0.0:8080` via `EDITOR_SITE_ADDR`.
    pub site_addr: String,

    /// Directory served as static assets by `ServeDir` (vendored JS, the
    /// telemetry beacon, and the compiled `app.css`). Default
    /// `areas/deposit/editor/public`, resolved relative to the working directory,
    /// which is the workspace root under `just dev-editor`. Set via
    /// `EDITOR_PUBLIC_DIR`.
    pub public_dir: PathBuf,

    /// Directory holding the published project/person/organization set baked
    /// into the image, set via `EDITOR_DATA_DIR`. Deliberately has **no
    /// default**: the only plausible one is a relative path into DPE's tree,
    /// which the editor does not own, and which would hide the dependency from
    /// the code that reads records. Every environment that reads them sets the
    /// variable — the image to `/app/server/data`, `just dev-editor` to DPE's
    /// checked-out data. `None` therefore means "no data directory
    /// configured", and is reported as such at startup.
    pub data_dir: Option<PathBuf>,

    /// Deployment environment, `DEV` or `PROD`. `DEV` additionally exports logs
    /// over OTLP when an endpoint is configured; `PROD` logs to stdout only.
    /// Set via `EDITOR_ENV`.
    pub env: String,

    /// Directory holding the SQLite database, set via `EDITOR_DB_DIR`.
    ///
    /// **No default, and unset means in-memory** — not a path. That is the
    /// preview-safety default: the Cloud Run PR preview has no mounted volume
    /// and is publicly reachable, so a publicly reachable preview must not be
    /// able to accumulate state. It also means tests and `just dev-editor` need
    /// no volume.
    ///
    /// Production sets it to the mount Infra provides. It names the
    /// **directory**, never the database file: SQLite creates `-wal` and `-shm`
    /// siblings next to the file, which is impossible if the file itself is the
    /// mount point. Startup writes and removes a probe file in it, so a
    /// wrong-uid or root-owned mount fails with a message that says so.
    pub db_dir: Option<PathBuf>,

    /// Size of the reader connection pool, set via `EDITOR_DB_READERS`.
    ///
    /// The writer pool is always one connection: SQLite permits a single writer
    /// at a time, so a second would move the queue from the pool into SQLite.
    pub db_readers: usize,

    /// SQLite `busy_timeout` in milliseconds, set via `EDITOR_DB_BUSY_TIMEOUT_MS`.
    ///
    /// Applied per connection, because that is the only place it has effect. It
    /// is a backstop rather than the primary defence: writes serialise in the
    /// pool and open `BEGIN IMMEDIATE`, so a reader waiting on a checkpoint is
    /// the case it actually covers.
    pub db_busy_timeout_ms: u64,

    /// SMTP relay host, set via `EDITOR_SMTP_HOST`.
    ///
    /// **No default, and unset means the console transport**: codes
    /// are written to the log and the service stays usable. That is the
    /// development and PR-preview default — the Cloud Run preview is publicly
    /// reachable, so it must not be able to send mail through the shared relay
    /// or spend its daily quota.
    pub smtp_host: Option<String>,

    /// SMTP port, set via `EDITOR_SMTP_PORT`. The default 587 is submission with
    /// STARTTLS; production sets 25.
    pub smtp_port: u16,

    /// SMTP username, set via `EDITOR_SMTP_USERNAME`.
    pub smtp_username: Option<String>,

    /// SMTP password, set via `EDITOR_SMTP_PASSWORD`.
    pub smtp_password: Option<Secret>,

    /// Envelope sender, set via `EDITOR_SMTP_FROM`.
    ///
    /// `noreply@dasch.swiss` rather than a university address: a login code
    /// arriving from `dasch.unibas.ch` reads as a phishing attempt to a
    /// depositor. Its domain is the DKIM signing domain (`d=`), so it must be a
    /// domain the configured selector's key is published under.
    pub smtp_from: String,

    /// Path of the DKIM private key file, set via `EDITOR_DKIM_PRIVATE_KEY_FILE`.
    pub dkim_private_key_file: Option<PathBuf>,

    /// DKIM selector, set via `EDITOR_DKIM_SELECTOR`.
    ///
    /// The DNS label under which the public key is published
    /// (`<selector>._domainkey.<From: domain>`). Must contain a non-digit:
    /// figment reads an all-digit value as a number and refuses to load it.
    pub dkim_selector: Option<String>,

    /// Whether a **configured but failing** relay falls back to writing the code
    /// to the log, set via `EDITOR_SMTP_BREAK_GLASS`.
    ///
    /// Off by default, deliberately. On, a transient relay error — a rate limit,
    /// a TLS blip — writes a live login code into the log pipeline, where it is
    /// retained for weeks and readable by everyone with log access. Off, a failed
    /// send rolls the code back and reports a generic failure.
    ///
    /// It exists because a relay that is broken for hours otherwise locks out
    /// every user including RDU. Turning it on is an incident response, and the
    /// failure log line names it so the remedy is found from the error itself.
    pub smtp_break_glass: bool,

    /// Seconds before another code may be sent to the same address,
    /// set via `EDITOR_LOGIN_COOLDOWN_SECS`.
    ///
    /// Validated to be shorter than [`CODE_TTL`]: a cooldown longer than the
    /// code's life means three wrong entries leave a legitimate user with a dead
    /// code and no way to ask for another, for the difference between the two.
    pub login_cooldown_secs: u64,

    /// Consecutive failed authentications an account tolerates before it is
    /// throttled, set via `EDITOR_LOGIN_MAX_FAILED`.
    ///
    /// Ten for this population, far below NIST SP 800-63B-4's ceiling of 100.
    /// The counter is per **account** and survives code invalidation and
    /// resend, because a per-code counter hands out a fresh budget on every
    /// resend.
    pub login_max_failed: u32,

    /// How long the throttle lasts once the account hits the cap, set via
    /// `EDITOR_LOGIN_LOCKOUT_SECS`.
    ///
    /// Time-based rather than permanent because the counter clears only on a
    /// successful authentication, which a locked-out account cannot perform. A
    /// permanent lock would need an unlock control that does not exist.
    pub login_lockout_secs: u64,

    /// The most codes that may be sent across **all** users in 24 hours, set via
    /// `EDITOR_MAIL_DAILY_CAP`.
    ///
    /// The relay is shared with other senders and its limit is not published to
    /// us, so this bounds abuse of it rather than tracking a known quota. Without
    /// the cap, an attacker looping resend across the known addresses exhausts
    /// the relay's allowance and locks out every user, RDU included — a login
    /// denial of service that costs nothing to mount.
    pub mail_daily_cap: u64,

    /// The most codes that may be sent to a **single account** in 24 hours, set
    /// via `EDITOR_MAIL_ACCOUNT_DAILY_CAP`.
    ///
    /// [`Self::mail_daily_cap`] alone does not bound this. The resend cooldown is per address, so
    /// one address can be sent far more codes a day than the global cap allows, and the per-IP
    /// limit on `POST /login` does not bind first — one attacker, from one address they know is
    /// registered, could spend the entire shared budget and stop everyone signing in, RDU included.
    /// The arithmetic is in `docs/src/editor/authentication.md`.
    ///
    /// Twenty is far above any legitimate use: a person who cannot sign in
    /// after twenty codes in a day has a problem no further code solves.
    pub mail_account_daily_cap: u64,

    /// Absolute session lifetime in seconds, set via
    /// `EDITOR_SESSION_ABSOLUTE_SECS`. Set at creation and never extended.
    pub session_absolute_secs: u64,

    /// Idle session timeout in seconds, set via `EDITOR_SESSION_IDLE_SECS`.
    pub session_idle_secs: u64,

    /// Comma-separated addresses that always have an RDU account, set
    /// via `EDITOR_RDU_EMAILS`.
    ///
    /// A single string rather than a `Vec<String>` because that is what an
    /// environment variable is; splitting it here keeps the parsing in one
    /// tested place instead of relying on how a config library happens to coerce
    /// a list out of an env value.
    ///
    /// Unset is legitimate — a fresh checkout and the PR preview both run with
    /// no accounts at all.
    pub rdu_emails: Option<String>,

    #[serde(default, deserialize_with = "optional_text")]
    pub google_client_id: Option<String>,

    #[serde(default)]
    pub google_client_secret: Option<Secret>,

    #[serde(default, deserialize_with = "optional_text")]
    pub google_redirect_url: Option<String>,

    /// The VRE bridge's settings, at the top level of the configuration like every other key.
    #[serde(flatten)]
    pub vre_bridge: VreBridgeConfig,
}

impl Default for EditorConfig {
    fn default() -> Self {
        Self {
            site_addr: "127.0.0.1:4100".to_string(),
            public_dir: PathBuf::from("areas/deposit/editor/public"),
            data_dir: None,
            env: "DEV".to_string(),
            db_dir: None,
            db_readers: 4,
            db_busy_timeout_ms: 5_000,
            smtp_host: None,
            smtp_port: 587,
            smtp_username: None,
            smtp_password: None,
            smtp_from: "noreply@dasch.swiss".to_string(),
            dkim_private_key_file: None,
            dkim_selector: None,
            smtp_break_glass: false,
            login_cooldown_secs: 60,
            login_max_failed: 10,
            login_lockout_secs: 900,
            mail_daily_cap: 500,
            mail_account_daily_cap: 20,
            // Twelve hours: long enough that a working day needs one sign-in,
            // short enough that a session left open overnight is gone by morning.
            session_absolute_secs: 12 * 60 * 60,
            // Two hours idle. The editor is used in long sittings on one form,
            // so a shorter timeout would sign people out mid-edit.
            session_idle_secs: 2 * 60 * 60,
            rdu_emails: None,
            google_client_id: None,
            google_client_secret: None,
            google_redirect_url: None,
            vre_bridge: VreBridgeConfig::default(),
        }
    }
}

fn is_google_redirect_url(url: &str, throwaway: bool) -> bool {
    let Ok(parsed) = url::Url::parse(url) else {
        return false;
    };
    let empty_authority = url.split_once("://").is_none_or(|(_, rest)| rest.starts_with('/'));
    if empty_authority
        || url.chars().any(char::is_whitespace)
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return false;
    }
    match (parsed.scheme(), parsed.host_str()) {
        ("https", Some(_)) => true,
        ("http", Some("localhost" | "127.0.0.1")) => throwaway,
        _ => false,
    }
}

fn present(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

/// RFC 6376 `selector`: one or more dot-separated labels, each non-empty and
/// made of letters, digits and hyphens.
fn is_dkim_selector(value: &str) -> bool {
    value
        .split('.')
        .all(|label| !label.is_empty() && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
}

impl EditorConfig {
    /// Load configuration from defaults → `editor.toml` → `EDITOR_*` env vars,
    /// and validate the rules that span more than one key.
    ///
    /// Validation is inside `load` rather than a `validate()` a caller has to
    /// remember: a separate call is one refactor away from being dropped, and
    /// what it guards — a cooldown that outlives the code it gates — locks
    /// people out silently rather than failing loudly.
    pub fn load() -> Result<Self, ConfigError> {
        let config: Self = Figment::new()
            .merge(Serialized::defaults(EditorConfig::default()))
            .merge(Toml::file("editor.toml"))
            .merge(Env::prefixed("EDITOR_"))
            .extract()
            .map_err(Box::new)?;
        config.validate()?;
        Ok(config)
    }

    /// The rules figment cannot express, each one a way to lock users out
    /// without any single value looking wrong.
    fn validate(&self) -> Result<(), ConfigError> {
        let invalid = |message: String| Err(ConfigError::Invalid(message));

        if self.login_cooldown_secs == 0 {
            return invalid(
                "EDITOR_LOGIN_COOLDOWN_SECS must be at least 1 — a zero cooldown lets a loop send one mail per \
                 request and exhaust the relay quota"
                    .to_string(),
            );
        }
        if self.login_cooldown_secs >= CODE_TTL.as_secs() {
            return invalid(format!(
                "EDITOR_LOGIN_COOLDOWN_SECS ({}) must be shorter than the {}-second code lifetime: three wrong \
                 entries invalidate a code, and a cooldown that outlives it leaves a legitimate user with no way to \
                 ask for another for the difference",
                self.login_cooldown_secs,
                CODE_TTL.as_secs()
            ));
        }
        if self.login_max_failed == 0 {
            return invalid(
                "EDITOR_LOGIN_MAX_FAILED must be at least 1 — zero locks out every account on its first attempt"
                    .to_string(),
            );
        }
        if self.login_max_failed > 100 {
            return invalid(format!(
                "EDITOR_LOGIN_MAX_FAILED ({}) is above NIST SP 800-63B-4's ceiling of 100 consecutive failed \
                 attempts per account",
                self.login_max_failed
            ));
        }
        if self.login_lockout_secs == 0 {
            return invalid(
                "EDITOR_LOGIN_LOCKOUT_SECS must be at least 1 — a zero lockout makes the failure counter decorative"
                    .to_string(),
            );
        }
        if self.mail_daily_cap == 0 {
            return invalid(
                "EDITOR_MAIL_DAILY_CAP must be at least 1 — zero refuses every code and no one can sign in".to_string(),
            );
        }
        if self.mail_account_daily_cap == 0 {
            return invalid(
                "EDITOR_MAIL_ACCOUNT_DAILY_CAP must be at least 1 — zero refuses every code and no one can sign in"
                    .to_string(),
            );
        }
        if self.mail_account_daily_cap > self.mail_daily_cap {
            return invalid(format!(
                "EDITOR_MAIL_ACCOUNT_DAILY_CAP ({}) is above EDITOR_MAIL_DAILY_CAP ({}), so the global cap always \
                 refuses first and the per-account cap is dead configuration — an operator who set it believes one \
                 address is bounded when nothing bounds it",
                self.mail_account_daily_cap, self.mail_daily_cap
            ));
        }
        if self.session_absolute_secs == 0 || self.session_idle_secs == 0 {
            return invalid(
                "EDITOR_SESSION_ABSOLUTE_SECS and EDITOR_SESSION_IDLE_SECS must both be at least 1 — zero expires \
                 every session at the moment it is created"
                    .to_string(),
            );
        }
        // Upper bounds, because the deadline arithmetic is not total.
        // `chrono`'s `DateTime + TimeDelta` panics on overflow, and a duration
        // large enough to reach that is accepted by every other rule here — so
        // an absurd value validates, boots, and panics on the first sign-in.
        // A year is far beyond any sane session and nowhere near the edge.
        const MAX_DURATION_SECS: u64 = 365 * 24 * 60 * 60;
        for (name, value) in [
            ("EDITOR_SESSION_ABSOLUTE_SECS", self.session_absolute_secs),
            ("EDITOR_SESSION_IDLE_SECS", self.session_idle_secs),
            ("EDITOR_LOGIN_LOCKOUT_SECS", self.login_lockout_secs),
        ] {
            if value > MAX_DURATION_SECS {
                return invalid(format!(
                    "{name} ({value}) is longer than a year, which is past anything the deadline arithmetic can \
                     represent safely"
                ));
            }
        }
        if self.session_idle_secs > self.session_absolute_secs {
            return invalid(format!(
                "EDITOR_SESSION_IDLE_SECS ({}) is longer than EDITOR_SESSION_ABSOLUTE_SECS ({}), so the idle timeout \
                 can never be reached and is dead configuration",
                self.session_idle_secs, self.session_absolute_secs
            ));
        }
        // Half a credential authenticates as nobody, and the relay's rejection
        // is indistinguishable from a wrong password.
        if self.smtp_username.is_some() != self.smtp_password.is_some() {
            return invalid(
                "EDITOR_SMTP_USERNAME and EDITOR_SMTP_PASSWORD must be set together — one without the other \
                 authenticates as nobody"
                    .to_string(),
            );
        }
        // The dangerous combination, and the reason it needs a guard rather than a
        // warning: with no relay every code is written to the log, and the
        // service otherwise behaves perfectly normally. Nothing fails, nobody
        // notices, and every login code for the life of the deployment is
        // retained in the log pipeline for anyone with log access to read.
        //
        // Development, `just dev-editor`, `just run-docker-editor` and the Cloud
        // Run PR preview all run as `DEV`, where the console transport is the
        // point. Only `PROD` is refused.
        if self.env == "PROD" && self.smtp_host.is_none() {
            return invalid(
                "EDITOR_ENV=PROD requires EDITOR_SMTP_HOST. Without a relay every login code is written to the log \
                 instead of being sent, which is correct for development and a standing credential leak in \
                 production. Set the relay, or set EDITOR_ENV=DEV if this is not a production deployment"
                    .to_string(),
            );
        }
        // Unsigned mail through the production relay is quarantined by the
        // recipient's DMARC check: nothing fails here, and no login code arrives.
        if self.env == "PROD" && self.smtp_host.is_some() && self.dkim().is_none() {
            return invalid(
                "EDITOR_ENV=PROD with EDITOR_SMTP_HOST requires EDITOR_DKIM_SELECTOR and \
                 EDITOR_DKIM_PRIVATE_KEY_FILE. Mail sent through this relay without a DKIM signature is quarantined \
                 under the From domain's DMARC policy, so no login code would arrive"
                    .to_string(),
            );
        }
        if self.smtp_break_glass && self.smtp_host.is_none() {
            return invalid(
                "EDITOR_SMTP_BREAK_GLASS has no effect without EDITOR_SMTP_HOST — with no relay configured, every \
                 code already goes to the log"
                    .to_string(),
            );
        }
        // Half a signing key signs nothing, and the mail goes out unsigned.
        if self.dkim_selector.is_some() != self.dkim_private_key_file.is_some() {
            return invalid(
                "EDITOR_DKIM_SELECTOR and EDITOR_DKIM_PRIVATE_KEY_FILE must be set together — one without the other \
                 cannot sign"
                    .to_string(),
            );
        }
        // The selector is a DNS name, so it is public and may be echoed. A quoted
        // value (`docker stack deploy` keeps single quotes) or an underscore would
        // sign with a selector no DNS record answers.
        if let Some(selector) = &self.dkim_selector {
            if !is_dkim_selector(selector) {
                return invalid(format!(
                    "EDITOR_DKIM_SELECTOR ({selector:?}) is not a DNS selector: it must be one or more \
                     dot-separated labels of letters, digits and hyphens, with no quotes or underscores"
                ));
            }
        }
        // Never echoed: this message reaches stderr, the log pipeline, and a
        // private key pasted where the path belongs must not follow it there. The
        // length catches one pasted without its PEM lines: every RSA key of 1024
        // bits or more is longer than 255 characters in base64, and no key path is.
        if let Some(path) = &self.dkim_private_key_file {
            let value = path.to_string_lossy();
            if value.contains('\n') || value.contains("PRIVATE KEY") || value.len() > 255 {
                return invalid(
                    "EDITOR_DKIM_PRIVATE_KEY_FILE must be the path of a key file, not the key itself (the value is \
                     not repeated here: it would put a private key in the log)"
                        .to_string(),
                );
            }
        }
        if self.dkim().is_some() && self.smtp_host.is_none() {
            return invalid(
                "EDITOR_DKIM_SELECTOR and EDITOR_DKIM_PRIVATE_KEY_FILE have no effect without EDITOR_SMTP_HOST — \
                 with no relay configured, the console transport sends nothing to sign"
                    .to_string(),
            );
        }
        let google = [
            ("EDITOR_GOOGLE_CLIENT_ID", present(self.google_client_id.as_deref()).is_some()),
            (
                "EDITOR_GOOGLE_CLIENT_SECRET",
                present(self.google_client_secret.as_ref().map(Secret::expose)).is_some(),
            ),
            (
                "EDITOR_GOOGLE_REDIRECT_URL",
                present(self.google_redirect_url.as_deref()).is_some(),
            ),
        ];
        if google.iter().any(|(_, set)| *set) {
            if let Some((missing, _)) = google.iter().find(|(_, set)| !*set) {
                return invalid(format!(
                    "{missing} is unset, but other EDITOR_GOOGLE_* settings are set. Google sign-in needs all three \
                     of EDITOR_GOOGLE_CLIENT_ID, EDITOR_GOOGLE_CLIENT_SECRET and EDITOR_GOOGLE_REDIRECT_URL; unset \
                     them all to offer only the emailed code"
                ));
            }
        }
        if let Some((_, _, url)) = self.google() {
            if !is_google_redirect_url(url, self.is_throwaway()) {
                return invalid(
                    "EDITOR_GOOGLE_REDIRECT_URL must be an absolute https URL; http is accepted only for localhost or \
                     127.0.0.1 in a deployment with no relay, no EDITOR_DB_DIR and not EDITOR_ENV=PROD"
                        .to_string(),
                );
            }
        }
        // The position, never the value. This message reaches stderr through
        // `serve()`'s config-load report, which is container stderr and therefore
        // the log pipeline — and an address in a log is exactly what must not happen. The operator
        // holds the configuration, so an index is just as actionable.
        for (index, address) in self.rdu_addresses().iter().enumerate() {
            if !identity_web::is_plausible_address(address) {
                return invalid(format!(
                    "EDITOR_RDU_EMAILS entry {} cannot be an email address. Every entry becomes an account that \
                     administers the service, so a typo here is an administrator who can never sign in (the value is \
                     not repeated here: it would put an address in the log)",
                    index + 1
                ));
            }
        }
        Ok(())
    }

    /// Whether this deployment may show a login code on screen instead of
    /// requiring it to be read out of the log.
    ///
    /// **All three conditions, and each is load-bearing.** The predicate is
    /// deliberately self-contained rather than leaning on
    /// [`Self::validate`]'s `PROD`-requires-a-relay rule: a guard you can read
    /// in one place is a guard nobody has to reconstruct.
    ///
    /// - **Not `PROD`.** The published image sets `EDITOR_ENV=PROD`, so a production container is
    ///   excluded by its own default before anything else is considered.
    /// - **No relay.** With one unset every code is already written to the log in plaintext, so
    ///   showing it to the browser that just asked for it discloses nothing the deployment is not
    ///   already doing. With a relay configured the code goes to a mailbox and the screen must not
    ///   be a second channel.
    /// - **In-memory database.** `EDITOR_DB_DIR` unset means every account, session and code dies
    ///   with the process. This is the condition that separates a throwaway deployment from a real
    ///   one: an environment holding accounts people actually use has to mount a volume, or it
    ///   loses them on every restart.
    ///
    /// Together they describe exactly one thing — a deployment with no relay,
    /// no durable state and no production flag — which is the PR preview and
    /// a local run, nothing else. See `docs/src/editor/authentication.md`.
    pub fn reveals_login_code(&self) -> bool {
        self.is_throwaway()
    }

    /// Whether this deployment is a throwaway: not `PROD`, no relay, no durable
    /// state.
    ///
    /// The condition above, named and tested on its own rather than folded into
    /// [`Self::reveals_login_code`], because what makes it safe is the
    /// conjunction of three environment facts and not the one decision that
    /// currently reads it.
    pub fn is_throwaway(&self) -> bool {
        self.env != "PROD" && self.smtp_host.is_none() && self.db_dir.is_none()
    }

    /// The configured RDU addresses, split and trimmed.
    pub fn rdu_addresses(&self) -> Vec<String> {
        self.rdu_emails
            .iter()
            .flat_map(|list| list.split(','))
            .map(str::trim)
            .filter(|address| !address.is_empty())
            .map(str::to_string)
            .collect()
    }

    /// The SMTP credentials, present only when both halves are.
    pub fn smtp_credentials(&self) -> Option<(&str, &str)> {
        match (&self.smtp_username, &self.smtp_password) {
            (Some(username), Some(password)) => Some((username.as_str(), password.expose())),
            _ => None,
        }
    }

    pub fn google(&self) -> Option<(&str, &str, &str)> {
        Some((
            present(self.google_client_id.as_deref())?,
            present(self.google_client_secret.as_ref().map(Secret::expose))?,
            present(self.google_redirect_url.as_deref())?,
        ))
    }

    /// The DKIM selector and key file, present only when both are.
    pub fn dkim(&self) -> Option<(&str, &Path)> {
        match (&self.dkim_selector, &self.dkim_private_key_file) {
            (Some(selector), Some(key_file)) => Some((selector.as_str(), key_file.as_path())),
            _ => None,
        }
    }

    /// Whether logs should additionally be exported over OTLP. True only in
    /// `DEV`; production logs to stdout and is scraped from there.
    pub fn exports_otlp_logs(&self) -> bool {
        self.env == "DEV"
    }

    /// Where identity's database lives: `identity.sqlite` in the configured directory, or a
    /// named in-memory database when `EDITOR_DB_DIR` is unset.
    ///
    /// The in-memory name is fixed rather than random, because a shared-cache
    /// in-memory database is scoped to the process and there is one per process.
    /// It is never bare `:memory:`; see `identity_store::Source::Memory`.
    pub fn identity_db_source(&self) -> identity_store::Source {
        match &self.db_dir {
            Some(dir) => identity_store::Source::Directory(dir.clone()),
            None => identity_store::Source::Memory("identity".to_string()),
        }
    }

    /// Where the editor's database lives: `editor.sqlite` beside identity's, or a second named
    /// in-memory database. The names differ, so the two never share one.
    pub fn editor_db_source(&self) -> editor_store::Source {
        match &self.db_dir {
            Some(dir) => editor_store::Source::Directory(dir.clone()),
            None => editor_store::Source::Memory("editor".to_string()),
        }
    }

    /// The VRE bridge's history: `vre-bridge.sqlite` beside identity's and the editor's
    /// databases, or none when `EDITOR_DB_DIR` is unset.
    pub fn vre_bridge_history(&self) -> Option<std::path::PathBuf> {
        self.db_dir.as_ref().map(|dir| dir.join(vre_bridge_server::HISTORY_FILE))
    }

    /// The configured `busy_timeout`.
    pub fn db_busy_timeout(&self) -> std::time::Duration {
        std::time::Duration::from_millis(self.db_busy_timeout_ms)
    }

    /// The VRE bridge's settings, for `VreBridge::from_raw`, which checks them.
    pub fn vre_bridge_settings(&self) -> vre_bridge_server::RawSettings {
        let c = &self.vre_bridge;
        vre_bridge_server::RawSettings {
            sync_dir: c.vre_bridge_sync_dir.clone(),
            media_dir: c.vre_bridge_media_dir.clone(),
            lock_file: c.vre_bridge_lock_file.clone(),
            allowlist: c.vre_bridge_allowlist.clone(),
            servers: c.vre_bridge_servers.clone(),
            iiif_bases: c.vre_bridge_iiif_bases.clone(),
            key_ids: c.vre_bridge_key_ids.clone(),
            signing_key_files: c
                .vre_bridge_signing_key_files
                .as_ref()
                .map(|files| files.expose().to_owned().into()),
            service_name: c.vre_bridge_service_name.clone(),
            inputs_dir: c.vre_bridge_inputs_dir.clone(),
            work_dir: c.vre_bridge_work_dir.clone(),
            nightly_at: c.vre_bridge_nightly_at.clone(),
            time_zone: c.vre_bridge_time_zone.clone(),
            dump_retries: c.vre_bridge_dump_retries.clone(),
            dump_retry_secs: c.vre_bridge_dump_retry_secs.clone(),
            request_timeout_secs: c.vre_bridge_request_timeout_secs.clone(),
            export_timeout_secs: c.vre_bridge_export_timeout_secs.clone(),
            export_poll_secs: c.vre_bridge_export_poll_secs.clone(),
            download_timeout_secs: c.vre_bridge_download_timeout_secs.clone(),
            file_timeout_secs: c.vre_bridge_file_timeout_secs.clone(),
            max_dump_bytes: c.vre_bridge_max_dump_bytes.clone(),
            max_unpacked_bytes: c.vre_bridge_max_unpacked_bytes.clone(),
            max_file_bytes: c.vre_bridge_max_file_bytes.clone(),
            max_project_files_bytes: c.vre_bridge_max_project_files_bytes.clone(),
            project_files_timeout_secs: c.vre_bridge_project_files_timeout_secs.clone(),
            overrides: c.vre_bridge_overrides.clone(),
        }
    }
}

#[cfg(test)]
// `figment::Jail::expect_with` fixes its closure's return type to `Result<(), figment::Error>`.
#[expect(
    clippy::result_large_err,
    reason = "figment::Jail's closure signature, not ours to shrink"
)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_sensible() {
        let config = EditorConfig::default();
        assert_eq!(config.site_addr, "127.0.0.1:4100");
        assert_eq!(config.public_dir, PathBuf::from("areas/deposit/editor/public"));
        assert_eq!(config.data_dir, None);
        assert_eq!(config.env, "DEV");
        assert_eq!(config.db_dir, None);
        assert_eq!(config.db_readers, 4);
        assert_eq!(config.db_busy_timeout_ms, 5_000);
    }

    #[test]
    fn database_defaults_to_in_memory_so_a_preview_cannot_accumulate_state() {
        // The Cloud Run PR preview has no mounted volume and is publicly
        // reachable. If the default were a path, the preview would persist login
        // codes, sessions and drafts in its ephemeral filesystem for as long as
        // the revision lived.
        figment::Jail::expect_with(|_| {
            let config = EditorConfig::load().expect("config should load");
            assert!(matches!(config.identity_db_source(), identity_store::Source::Memory(_)));
            assert!(matches!(config.editor_db_source(), editor_store::Source::Memory(_)));
            assert_eq!(config.vre_bridge_history(), None, "no history without a database directory");
            Ok(())
        });
    }

    #[test]
    fn db_dir_env_override_selects_a_file_database() {
        figment::Jail::expect_with(|jail| {
            jail.set_env("EDITOR_DB_DIR", "/data/editor");
            let config = EditorConfig::load().expect("config should load");
            assert_eq!(config.db_dir, Some(PathBuf::from("/data/editor")));
            assert_eq!(
                config.identity_db_source(),
                identity_store::Source::Directory(PathBuf::from("/data/editor"))
            );
            assert_eq!(
                config.editor_db_source(),
                editor_store::Source::Directory(PathBuf::from("/data/editor"))
            );
            assert_eq!(
                config.vre_bridge_history(),
                Some(PathBuf::from("/data/editor/vre-bridge.sqlite"))
            );
            Ok(())
        });
    }

    #[test]
    fn db_pool_and_timeout_env_overrides() {
        figment::Jail::expect_with(|jail| {
            jail.set_env("EDITOR_DB_READERS", "8");
            jail.set_env("EDITOR_DB_BUSY_TIMEOUT_MS", "2500");
            let config = EditorConfig::load().expect("config should load");
            assert_eq!(config.db_readers, 8);
            assert_eq!(config.db_busy_timeout(), std::time::Duration::from_millis(2500));
            Ok(())
        });
    }

    #[test]
    fn default_site_addr_parses_and_differs_from_dpe() {
        // The default is a bind address, and it must not collide with DPE's
        // 4000 — both run locally during editor development.
        let addr: std::net::SocketAddr = EditorConfig::default().site_addr.parse().expect("default must parse");
        assert_ne!(addr.port(), 4000);
    }

    #[test]
    fn site_addr_env_override() {
        // Jail isolates env + cwd so EDITOR_* overrides are tested without
        // touching the real environment.
        figment::Jail::expect_with(|jail| {
            jail.set_env("EDITOR_SITE_ADDR", "0.0.0.0:8080");
            let config = EditorConfig::load().expect("config should load");
            assert_eq!(config.site_addr, "0.0.0.0:8080");
            Ok(())
        });
    }

    #[test]
    fn public_dir_env_override() {
        figment::Jail::expect_with(|jail| {
            jail.set_env("EDITOR_PUBLIC_DIR", "/app/public");
            let config = EditorConfig::load().expect("config should load");
            assert_eq!(config.public_dir, PathBuf::from("/app/public"));
            Ok(())
        });
    }

    #[test]
    fn data_dir_env_override() {
        figment::Jail::expect_with(|jail| {
            jail.set_env("EDITOR_DATA_DIR", "/app/server/data");
            let config = EditorConfig::load().expect("config should load");
            assert_eq!(config.data_dir, Some(PathBuf::from("/app/server/data")));
            Ok(())
        });
    }

    #[test]
    fn data_dir_is_unset_without_the_env_var() {
        // No default on purpose. The only plausible one is a relative path into
        // DPE's tree (`areas/access/dpe/server/data`), which the editor does not own;
        // baking it in would let a records reader silently resolve another
        // module's directory instead of failing on an unconfigured seam.
        figment::Jail::expect_with(|_| {
            let config = EditorConfig::load().expect("config should load without EDITOR_DATA_DIR");
            assert_eq!(config.data_dir, None);
            Ok(())
        });
    }

    #[test]
    fn env_env_override_switches_otlp_log_export() {
        figment::Jail::expect_with(|jail| {
            jail.set_env("EDITOR_ENV", "PROD");
            // A relay and a signing key, because PROD without either is refused.
            jail.set_env("EDITOR_SMTP_HOST", "smtp-relay.gmail.com");
            jail.set_env("EDITOR_DKIM_SELECTOR", "dasch-deposit-prod-2026");
            jail.set_env("EDITOR_DKIM_PRIVATE_KEY_FILE", "/run/secrets/dkim.pem");
            let config = EditorConfig::load().expect("config should load");
            assert_eq!(config.env, "PROD");
            assert!(!config.exports_otlp_logs());
            Ok(())
        });
    }

    #[test]
    fn toml_file_overrides_defaults_and_env_overrides_toml() {
        // Pins the layer order: editor.toml beats the code defaults, EDITOR_*
        // beats editor.toml.
        figment::Jail::expect_with(|jail| {
            jail.create_file(
                "editor.toml",
                "site_addr = \"127.0.0.1:4200\"\nenv = \"PROD\"\nsmtp_host = \"smtp-relay.gmail.com\"\n\
                 dkim_selector = \"dasch-deposit-prod-2026\"\ndkim_private_key_file = \"/run/secrets/dkim.pem\"\n",
            )?;
            let from_file = EditorConfig::load().expect("config should load");
            assert_eq!(from_file.site_addr, "127.0.0.1:4200");
            assert_eq!(from_file.env, "PROD");

            jail.set_env("EDITOR_SITE_ADDR", "127.0.0.1:4300");
            let from_env = EditorConfig::load().expect("config should load");
            assert_eq!(from_env.site_addr, "127.0.0.1:4300");
            Ok(())
        });
    }

    #[test]
    fn rdu_addresses_split_trim_and_drop_blanks() {
        figment::Jail::expect_with(|jail| {
            jail.set_env("EDITOR_RDU_EMAILS", " a@dasch.swiss , b@dasch.swiss ,, ");
            let config = EditorConfig::load().expect("config should load");
            assert_eq!(
                config.rdu_addresses(),
                vec!["a@dasch.swiss".to_string(), "b@dasch.swiss".to_string()]
            );
            Ok(())
        });
    }

    #[test]
    fn no_rdu_addresses_is_a_legitimate_state() {
        // A fresh checkout and the PR preview both run with no accounts.
        figment::Jail::expect_with(|_| {
            assert!(EditorConfig::load().expect("config should load").rdu_addresses().is_empty());
            Ok(())
        });
    }

    #[test]
    fn a_malformed_rdu_address_stops_startup() {
        // Every entry becomes an account that administers the service, so a typo
        // is an administrator who can never sign in — and the failure would
        // otherwise appear as "my code never arrives".
        figment::Jail::expect_with(|jail| {
            jail.set_env("EDITOR_RDU_EMAILS", "a@dasch.swiss,not-an-address");
            let error = EditorConfig::load().expect_err("a malformed address must be refused");
            let rendered = error.to_string();
            assert!(rendered.contains("EDITOR_RDU_EMAILS"), "{rendered}");
            assert!(rendered.contains("entry 2"), "the position must be named: {rendered}");
            assert!(
                !rendered.contains("not-an-address") && !rendered.contains("dasch.swiss"),
                "no configured address may appear in a message that reaches stderr: {rendered}"
            );
            Ok(())
        });
    }

    #[test]
    fn a_cooldown_at_or_over_the_code_lifetime_is_refused() {
        // Three wrong entries invalidate a code; a cooldown that outlives it
        // leaves a legitimate user with no way to ask for another.
        figment::Jail::expect_with(|jail| {
            jail.set_env("EDITOR_LOGIN_COOLDOWN_SECS", CODE_TTL.as_secs().to_string());
            let error = EditorConfig::load().expect_err("the cooldown must be shorter than the code lifetime");
            assert!(error.to_string().contains("shorter than"), "{error}");
            Ok(())
        });
    }

    #[test]
    fn half_a_relay_credential_is_refused() {
        figment::Jail::expect_with(|jail| {
            jail.set_env("EDITOR_SMTP_HOST", "smtp.example.test");
            jail.set_env("EDITOR_SMTP_USERNAME", "user");
            let error = EditorConfig::load().expect_err("a username without a password must be refused");
            assert!(error.to_string().contains("must be set together"), "{error}");
            Ok(())
        });
    }

    #[test]
    fn an_absurd_duration_is_refused_before_it_can_overflow_a_deadline() {
        // `chrono`'s `DateTime + TimeDelta` panics on overflow, so a value this
        // large would validate, boot, and panic on the first sign-in.
        figment::Jail::expect_with(|jail| {
            jail.set_env("EDITOR_SESSION_ABSOLUTE_SECS", "9000000000000");
            let error = EditorConfig::load().expect_err("an absurd session lifetime must be refused");
            assert!(error.to_string().contains("longer than a year"), "{error}");
            Ok(())
        });
    }

    #[test]
    fn an_idle_timeout_longer_than_the_absolute_expiry_is_refused() {
        figment::Jail::expect_with(|jail| {
            jail.set_env("EDITOR_SESSION_ABSOLUTE_SECS", "3600");
            jail.set_env("EDITOR_SESSION_IDLE_SECS", "7200");
            let error = EditorConfig::load().expect_err("dead configuration must be refused");
            assert!(error.to_string().contains("dead configuration"), "{error}");
            Ok(())
        });
    }

    #[test]
    fn a_per_account_cap_above_the_global_one_is_refused() {
        // Same shape as the idle/absolute rule: the global cap always refuses
        // first, so the per-account value can never bind. An operator who sets
        // it believes one address is bounded when nothing bounds it, which is
        // the exact gap the per-account cap exists to close.
        figment::Jail::expect_with(|jail| {
            jail.set_env("EDITOR_MAIL_DAILY_CAP", "100");
            jail.set_env("EDITOR_MAIL_ACCOUNT_DAILY_CAP", "500");
            let error = EditorConfig::load().expect_err("dead configuration must be refused");
            assert!(error.to_string().contains("dead configuration"), "{error}");
            Ok(())
        });
    }

    #[test]
    fn a_zero_per_account_cap_is_refused() {
        figment::Jail::expect_with(|jail| {
            jail.set_env("EDITOR_MAIL_ACCOUNT_DAILY_CAP", "0");
            let error = EditorConfig::load().expect_err("a zero cap must be refused");
            assert!(error.to_string().contains("EDITOR_MAIL_ACCOUNT_DAILY_CAP"), "{error}");
            Ok(())
        });
    }

    #[test]
    fn the_default_per_account_cap_leaves_the_global_budget_out_of_one_addresss_reach() {
        // The cooldown lets one address be sent 1,440 codes a day, nearly three
        // times the global budget, so the per-account default has to be far
        // below the global one or the global cap stays exhaustible from a single
        // address.
        let config = EditorConfig::default();
        assert!(
            config.mail_account_daily_cap * 10 < config.mail_daily_cap,
            "one address must not be able to spend a meaningful share of the shared budget: {} vs {}",
            config.mail_account_daily_cap,
            config.mail_daily_cap
        );
    }

    #[test]
    fn production_without_a_relay_is_refused() {
        // The failure this prevents is silent: with no relay the service works
        // normally and writes every login code to the log.
        figment::Jail::expect_with(|jail| {
            jail.set_env("EDITOR_ENV", "PROD");
            let error = EditorConfig::load().expect_err("production without a relay must be refused");
            assert!(error.to_string().contains("EDITOR_SMTP_HOST"), "{error}");
            Ok(())
        });
    }

    #[test]
    fn production_with_a_relay_loads() {
        figment::Jail::expect_with(|jail| {
            jail.set_env("EDITOR_ENV", "PROD");
            jail.set_env("EDITOR_SMTP_HOST", "smtp-relay.gmail.com");
            jail.set_env("EDITOR_DKIM_SELECTOR", "dasch-deposit-prod-2026");
            jail.set_env("EDITOR_DKIM_PRIVATE_KEY_FILE", "/run/secrets/dkim.pem");
            let config = EditorConfig::load().expect("production with a relay should load");
            assert!(!config.exports_otlp_logs());
            Ok(())
        });
    }

    #[test]
    fn development_without_a_relay_is_the_normal_case() {
        // `just dev-editor`, the test suite and the PR preview all run this way.
        figment::Jail::expect_with(|_| {
            let config = EditorConfig::load().expect("development without a relay must load");
            assert_eq!(config.env, "DEV");
            assert_eq!(config.smtp_host, None);
            Ok(())
        });
    }

    #[test]
    fn break_glass_without_a_relay_is_refused_as_a_misunderstanding() {
        // With no relay every code already goes to the log, so the
        // variable would look like it was doing something and not be.
        figment::Jail::expect_with(|jail| {
            jail.set_env("EDITOR_SMTP_BREAK_GLASS", "true");
            let error = EditorConfig::load().expect_err("break-glass without a relay must be refused");
            assert!(error.to_string().contains("no effect"), "{error}");
            Ok(())
        });
    }

    #[test]
    fn test_production_with_a_relay_but_no_dkim_is_refused() {
        figment::Jail::expect_with(|jail| {
            jail.set_env("EDITOR_ENV", "PROD");
            jail.set_env("EDITOR_SMTP_HOST", "smtp.example.test");
            let error = EditorConfig::load().expect_err("production without DKIM must be refused");
            let rendered = error.to_string();
            assert!(rendered.contains("EDITOR_DKIM_SELECTOR"), "{rendered}");
            assert!(rendered.contains("EDITOR_DKIM_PRIVATE_KEY_FILE"), "{rendered}");
            Ok(())
        });
    }

    #[test]
    fn test_half_a_dkim_configuration_is_refused() {
        for (name, value) in [
            ("EDITOR_DKIM_SELECTOR", "dasch-deposit-prod-2026"),
            ("EDITOR_DKIM_PRIVATE_KEY_FILE", "/run/secrets/dkim.pem"),
        ] {
            figment::Jail::expect_with(|jail| {
                jail.set_env("EDITOR_SMTP_HOST", "smtp.example.test");
                jail.set_env(name, value);
                let error = EditorConfig::load().expect_err("half a DKIM configuration must be refused");
                assert!(error.to_string().contains("must be set together"), "{error}");
                Ok(())
            });
        }
    }

    #[test]
    fn test_a_dkim_selector_that_is_not_a_dns_name_is_refused() {
        // A single-quoted value is what `docker stack deploy` hands over from an
        // `env_file`; figment strips only double quotes.
        for selector in ["", "'dasch-deposit-prod-2026'", "dasch_deposit", "a..b"] {
            figment::Jail::expect_with(|jail| {
                jail.set_env("EDITOR_SMTP_HOST", "smtp.example.test");
                jail.set_env("EDITOR_DKIM_SELECTOR", selector);
                jail.set_env("EDITOR_DKIM_PRIVATE_KEY_FILE", "/run/secrets/dkim.pem");
                let error = EditorConfig::load().expect_err("a malformed selector must be refused");
                assert!(error.to_string().contains("is not a DNS selector"), "{selector:?}: {error}");
                Ok(())
            });
        }
    }

    #[test]
    fn test_a_pem_in_the_key_file_variable_is_refused_without_echoing_it() {
        figment::Jail::expect_with(|jail| {
            jail.set_env("EDITOR_SMTP_HOST", "smtp.example.test");
            jail.set_env("EDITOR_DKIM_SELECTOR", "dasch-deposit-prod-2026");
            jail.set_env(
                "EDITOR_DKIM_PRIVATE_KEY_FILE",
                "-----BEGIN PRIVATE KEY-----\nSECRETMARKER123\n-----END PRIVATE KEY-----",
            );
            let error = EditorConfig::load().expect_err("a PEM in the path variable must be refused");
            let rendered = error.to_string();
            assert!(rendered.contains("not the key itself"), "{rendered}");
            assert!(
                !rendered.contains("SECRETMARKER123") && !rendered.contains("BEGIN"),
                "the key material must not be repeated: {rendered}"
            );
            Ok(())
        });
        // The same key with its PEM lines dropped: one line, no `PRIVATE KEY`.
        figment::Jail::expect_with(|jail| {
            jail.set_env("EDITOR_SMTP_HOST", "smtp.example.test");
            jail.set_env("EDITOR_DKIM_SELECTOR", "dasch-deposit-prod-2026");
            let body = format!(
                "MIICdQIBADANBgkqhkiG9w0BAQEFAASCAl8wggJbAgEAAoGBSECRETMARKER123{}",
                "A".repeat(800)
            );
            jail.set_env("EDITOR_DKIM_PRIVATE_KEY_FILE", &body);
            let error = EditorConfig::load().expect_err("a bare key body in the path variable must be refused");
            let rendered = error.to_string();
            assert!(rendered.contains("not the key itself"), "{rendered}");
            assert!(
                !rendered.contains("SECRETMARKER123"),
                "the key material must not be repeated: {rendered}"
            );
            Ok(())
        });
    }

    #[test]
    fn test_dkim_without_a_relay_is_refused_as_a_misunderstanding() {
        figment::Jail::expect_with(|jail| {
            jail.set_env("EDITOR_DKIM_SELECTOR", "dasch-deposit-prod-2026");
            jail.set_env("EDITOR_DKIM_PRIVATE_KEY_FILE", "/run/secrets/dkim.pem");
            let error = EditorConfig::load().expect_err("DKIM without a relay must be refused");
            assert!(error.to_string().contains("no effect"), "{error}");
            Ok(())
        });
    }

    #[test]
    fn the_relay_password_never_appears_in_a_debug_rendering() {
        // `EditorConfig` derives `Debug`, so one `{:?}` anywhere — a panic
        // message, a future debug log — would otherwise print the credential.
        figment::Jail::expect_with(|jail| {
            jail.set_env("EDITOR_SMTP_HOST", "smtp.example.test");
            jail.set_env("EDITOR_SMTP_USERNAME", "user");
            jail.set_env("EDITOR_SMTP_PASSWORD", "hunter2");
            let config = EditorConfig::load().expect("config should load");
            assert_eq!(config.smtp_credentials(), Some(("user", "hunter2")));
            let rendered = format!("{config:?}");
            assert!(!rendered.contains("hunter2"), "{rendered}");
            assert!(rendered.contains("redacted"), "{rendered}");
            Ok(())
        });
    }

    #[test]
    fn a_relay_password_never_reaches_the_error_message_whatever_shape_it_takes() {
        // figment magic-parses environment values, so a password that looks like
        // a number, a float or a boolean does not arrive as a string. A derived
        // `Deserialize` rejected those, and figment's type-mismatch error prints
        // the value it found — to stderr, through `serve()`'s config-load report.
        // The redacting `Debug` cannot help: the leak is upstream of the type.
        for password in ["1234567890", "9876.54", "true", "false", "-42", "0755"] {
            figment::Jail::expect_with(|jail| {
                jail.set_env("EDITOR_SMTP_HOST", "smtp.example.test");
                jail.set_env("EDITOR_SMTP_USERNAME", "user");
                jail.set_env("EDITOR_SMTP_PASSWORD", password);
                // The two places it could surface: the error figment builds when
                // the value does not fit the type, and any rendering of the
                // stored secret. Not the whole config dump — that contains
                // unrelated `false`s and would only test the test.
                let rendered = match EditorConfig::load() {
                    Ok(config) => format!("{:?}", config.smtp_password),
                    Err(e) => format!("{e}"),
                };
                assert!(
                    !rendered.contains(password),
                    "the password {password:?} reached a rendered string: {rendered}"
                );
                Ok(())
            });
        }
    }

    #[test]
    fn a_numeric_relay_password_is_still_usable() {
        // Not only silent — correct. Rejecting it would have been a startup
        // failure for a legitimate password.
        figment::Jail::expect_with(|jail| {
            jail.set_env("EDITOR_SMTP_HOST", "smtp.example.test");
            jail.set_env("EDITOR_SMTP_USERNAME", "user");
            jail.set_env("EDITOR_SMTP_PASSWORD", "1234567890");
            let config = EditorConfig::load().expect("a numeric password must load");
            assert_eq!(config.smtp_credentials(), Some(("user", "1234567890")));
            Ok(())
        });
    }

    /// Every `EDITOR_VRE_BRIDGE_*` variable with a value of its kind, and the field it lands in.
    const VRE_BRIDGE: [(&str, &str); 25] = [
        ("SYNC_DIR", "/srv/stand-in/sync"),
        ("MEDIA_DIR", "/srv/stand-in/media"),
        ("LOCK_FILE", "/var/lib/deposit/vre-bridge.lock"),
        ("ALLOWLIST", "0803=prod,083C=prod"),
        ("SERVERS", "prod=https://api.dasch.swiss"),
        ("IIIF_BASES", "prod=https://iiif.dasch.swiss"),
        ("KEY_IDS", "prod=dsp-repository-prod-2026-11"),
        ("SERVICE_NAME", "dsp-repository-prod"),
        ("INPUTS_DIR", "/app/vre-bridge/inputs"),
        ("WORK_DIR", "/var/lib/deposit/vre-bridge-work"),
        ("NIGHTLY_AT", "03:30"),
        ("TIME_ZONE", "Europe/Zurich"),
        ("DUMP_RETRIES", "4"),
        ("DUMP_RETRY_SECS", "600"),
        ("REQUEST_TIMEOUT_SECS", "60"),
        ("EXPORT_TIMEOUT_SECS", "1800"),
        ("EXPORT_POLL_SECS", "10"),
        ("DOWNLOAD_TIMEOUT_SECS", "1200"),
        ("FILE_TIMEOUT_SECS", "120"),
        ("MAX_DUMP_BYTES", "1073741824"),
        ("MAX_UNPACKED_BYTES", "2147483648"),
        ("MAX_FILE_BYTES", "268435456"),
        ("MAX_PROJECT_FILES_BYTES", "1073741825"),
        ("PROJECT_FILES_TIMEOUT_SECS", "2400"),
        ("OVERRIDES", "on"),
    ];

    const SIGNING_KEY_FILES: &str = "prod=/run/secrets/vre_bridge_signing_key_prod.pem";

    fn vre_bridge_fields(raw: &vre_bridge_server::RawSettings) -> [Option<&str>; 25] {
        [
            &raw.sync_dir,
            &raw.media_dir,
            &raw.lock_file,
            &raw.allowlist,
            &raw.servers,
            &raw.iiif_bases,
            &raw.key_ids,
            &raw.service_name,
            &raw.inputs_dir,
            &raw.work_dir,
            &raw.nightly_at,
            &raw.time_zone,
            &raw.dump_retries,
            &raw.dump_retry_secs,
            &raw.request_timeout_secs,
            &raw.export_timeout_secs,
            &raw.export_poll_secs,
            &raw.download_timeout_secs,
            &raw.file_timeout_secs,
            &raw.max_dump_bytes,
            &raw.max_unpacked_bytes,
            &raw.max_file_bytes,
            &raw.max_project_files_bytes,
            &raw.project_files_timeout_secs,
            &raw.overrides,
        ]
        .map(Option::as_deref)
    }

    fn assert_every_vre_bridge_setting_read(config: &EditorConfig) {
        let raw = config.vre_bridge_settings();
        assert_eq!(vre_bridge_fields(&raw), VRE_BRIDGE.map(|(_, value)| Some(value)));
        assert_eq!(raw.signing_key_files, Some(SIGNING_KEY_FILES.to_owned().into()));
    }

    #[test]
    fn test_vre_bridge_every_setting_read_from_the_environment_alone() {
        figment::Jail::expect_with(|jail| {
            for (var, value) in VRE_BRIDGE {
                jail.set_env(format!("EDITOR_VRE_BRIDGE_{var}"), value);
            }
            jail.set_env("EDITOR_VRE_BRIDGE_SIGNING_KEY_FILES", SIGNING_KEY_FILES);
            assert_every_vre_bridge_setting_read(&EditorConfig::load().expect("config should load"));
            Ok(())
        });
    }

    #[test]
    fn test_vre_bridge_every_setting_read_from_editor_toml() {
        figment::Jail::expect_with(|jail| {
            let mut toml = format!("vre_bridge_signing_key_files = \"{SIGNING_KEY_FILES}\"\n");
            for (var, value) in VRE_BRIDGE {
                let key = format!("vre_bridge_{}", var.to_ascii_lowercase());
                // Numbers as TOML integers, as an operator would write them.
                if value.bytes().all(|b| b.is_ascii_digit()) {
                    toml.push_str(&format!("{key} = {value}\n"));
                } else {
                    toml.push_str(&format!("{key} = \"{value}\"\n"));
                }
            }
            jail.create_file("editor.toml", &toml)?;
            assert_every_vre_bridge_setting_read(&EditorConfig::load().expect("config should load"));
            Ok(())
        });
    }

    #[test]
    fn test_vre_bridge_unset_by_default_and_the_bridge_inactive() {
        figment::Jail::expect_with(|_| {
            let raw = EditorConfig::load().expect("config should load").vre_bridge_settings();
            assert_eq!(vre_bridge_fields(&raw), [None; 25]);
            assert!(raw.signing_key_files.is_none());
            let bridge = vre_bridge_server::VreBridge::from_raw(raw, &opentelemetry::global::meter("test"), None);
            assert_eq!(bridge.inactive_reason(), Some(&vre_bridge_server::Inactive::NotConfigured));
            Ok(())
        });
    }

    #[test]
    fn test_vre_bridge_overrides_an_empty_value_as_production_renders_it_is_off_and_on_is_on() {
        figment::Jail::expect_with(|jail| {
            let overrides_on = || {
                EditorConfig::load()
                    .expect("config should load")
                    .vre_bridge_settings()
                    .overrides_setting()
                    .is_on()
            };
            assert!(!overrides_on(), "unset");
            jail.set_env("EDITOR_VRE_BRIDGE_OVERRIDES", "");
            assert!(!overrides_on(), "empty");
            jail.set_env("EDITOR_VRE_BRIDGE_OVERRIDES", "on");
            assert!(overrides_on(), "on");
            Ok(())
        });
    }

    #[test]
    fn test_vre_bridge_a_malformed_number_loads_and_reaches_the_bridge() {
        // The bridge refuses it and stays inactive; the editor still starts.
        figment::Jail::expect_with(|jail| {
            jail.set_env("EDITOR_VRE_BRIDGE_DUMP_RETRIES", "three");
            jail.set_env("EDITOR_VRE_BRIDGE_EXPORT_POLL_SECS", "1.5");
            let raw = EditorConfig::load().expect("config should load").vre_bridge_settings();
            assert_eq!(raw.dump_retries.as_deref(), Some("three"));
            assert_eq!(raw.export_poll_secs.as_deref(), Some("1.5"));
            Ok(())
        });
    }

    #[test]
    fn test_vre_bridge_a_key_pasted_into_signing_key_files_never_reaches_a_rendering_whatever_shape() {
        for keys in [
            "prod=MC4CAQAwBQYDK2VwBCIEIFAKEKEYMATERIAL0000000000000000000000000000==",
            "1234567890",
            "123456789012345678901234567890",
            "9876.54",
            "true",
        ] {
            figment::Jail::expect_with(|jail| {
                jail.set_env("EDITOR_VRE_BRIDGE_SIGNING_KEY_FILES", keys);
                let rendered = match EditorConfig::load() {
                    Ok(config) => format!("{config:?} {:?}", config.vre_bridge_settings()),
                    Err(e) => format!("{e}"),
                };
                let secret = keys.trim_start_matches("prod=");
                assert!(
                    !rendered.contains(secret),
                    "the keys {keys:?} reached a rendered string: {rendered}"
                );
                Ok(())
            });
        }
    }

    const GOOGLE: [(&str, &str); 3] = [
        ("EDITOR_GOOGLE_CLIENT_ID", "123-abc.apps.googleusercontent.com"),
        ("EDITOR_GOOGLE_CLIENT_SECRET", "GOCSPX-s3cr3t-value"),
        (
            "EDITOR_GOOGLE_REDIRECT_URL",
            "https://editor.example.test/login/google/callback",
        ),
    ];

    #[test]
    fn test_google_each_partial_combination_is_refused_naming_the_first_missing_setting() {
        for set in [vec![0], vec![1], vec![2], vec![0, 1], vec![0, 2], vec![1, 2]] {
            figment::Jail::expect_with(|jail| {
                for &index in &set {
                    jail.set_env(GOOGLE[index].0, GOOGLE[index].1);
                }
                let first_missing = (0..3).find(|index| !set.contains(index)).unwrap();
                let error = EditorConfig::load().expect_err("a partial Google configuration must be refused");
                let rendered = error.to_string();
                assert!(
                    rendered.contains(&format!("{} is unset", GOOGLE[first_missing].0)),
                    "{set:?}: {rendered}"
                );
                assert!(!rendered.contains("s3cr3t"), "{rendered}");
                Ok(())
            });
        }
    }

    #[test]
    fn test_google_a_blank_setting_counts_as_unset() {
        figment::Jail::expect_with(|jail| {
            for (name, value) in GOOGLE {
                jail.set_env(name, value);
            }
            jail.set_env("EDITOR_GOOGLE_CLIENT_SECRET", " ");
            let rendered = EditorConfig::load().expect_err("a blank secret is refused").to_string();
            assert!(rendered.contains("EDITOR_GOOGLE_CLIENT_SECRET is unset"), "{rendered}");
            Ok(())
        });
    }

    #[test]
    fn test_google_all_three_or_none_is_accepted() {
        figment::Jail::expect_with(|jail| {
            assert_eq!(EditorConfig::load().expect("none set loads").google(), None);
            for (name, value) in GOOGLE {
                jail.set_env(name, value);
            }
            let config = EditorConfig::load().expect("all three set loads");
            assert_eq!(config.google(), Some((GOOGLE[0].1, GOOGLE[1].1, GOOGLE[2].1)));
            Ok(())
        });
    }

    #[test]
    fn test_google_a_numeric_client_id_is_read_as_text() {
        figment::Jail::expect_with(|jail| {
            for (name, value) in GOOGLE {
                jail.set_env(name, value);
            }
            jail.set_env("EDITOR_GOOGLE_CLIENT_ID", "1234567890");
            assert_eq!(
                EditorConfig::load().expect("loads").google_client_id.as_deref(),
                Some("1234567890")
            );
            Ok(())
        });
    }

    #[test]
    fn test_google_the_secret_never_appears_in_a_debug_rendering_or_an_error() {
        for secret in ["GOCSPX-s3cr3t-value", "1234567890", "true"] {
            figment::Jail::expect_with(|jail| {
                for (name, value) in GOOGLE {
                    jail.set_env(name, value);
                }
                jail.set_env("EDITOR_GOOGLE_CLIENT_SECRET", secret);
                let config = EditorConfig::load().expect("loads");
                let rendered = format!("{config:?}");
                assert!(!rendered.contains(secret), "{rendered}");

                jail.set_env("EDITOR_GOOGLE_REDIRECT_URL", "ftp://example.test/callback");
                let error = EditorConfig::load().expect_err("a bad redirect URL is refused").to_string();
                assert!(!error.contains(secret), "{error}");
                Ok(())
            });
        }
    }

    #[test]
    fn test_google_redirect_url_must_be_https_except_local_http_in_a_throwaway() {
        let throwaway = EditorConfig::default();
        assert!(throwaway.is_throwaway());
        let durable = EditorConfig {
            db_dir: Some(PathBuf::from("/var/lib/editor")),
            ..EditorConfig::default()
        };
        for (url, in_throwaway, in_durable) in [
            ("https://editor.example.test/login/google/callback", true, true),
            ("http://localhost:4100/login/google/callback", true, false),
            ("http://127.0.0.1:4100/login/google/callback", true, false),
            ("http://localhost/login/google/callback", true, false),
            ("http://editor.example.test/login/google/callback", false, false),
            ("http://localhost@evil.example/login/google/callback", false, false),
            ("http://localhost.evil.example/callback", false, false),
            ("http://localhost:4100x/callback", false, false),
            ("https://user:pass@editor.example.test/callback", false, false),
            ("https://user@editor.example.test/callback", false, false),
            ("https:///callback", false, false),
            ("/login/google/callback", false, false),
            ("https://editor.example.test/ callback", false, false),
        ] {
            for (config, expected) in [(&throwaway, in_throwaway), (&durable, in_durable)] {
                let config = EditorConfig {
                    google_client_id: Some("id".to_string()),
                    google_client_secret: Some(Secret("secret".to_string())),
                    google_redirect_url: Some(url.to_string()),
                    db_dir: config.db_dir.clone(),
                    ..EditorConfig::default()
                };
                assert_eq!(
                    config.validate().is_ok(),
                    expected,
                    "{url} (throwaway: {})",
                    config.is_throwaway()
                );
            }
        }
    }

    #[test]
    fn load_with_defaults() {
        figment::Jail::expect_with(|_| {
            let config = EditorConfig::load().expect("default config should load");
            assert_eq!(config.env, "DEV");
            assert!(config.exports_otlp_logs());
            Ok(())
        });
    }
}

#[cfg(test)]
mod reveal_tests {
    use super::*;

    /// A preview-shaped configuration: no relay, no volume, `DEV`.
    fn preview() -> EditorConfig {
        EditorConfig { env: "DEV".to_string(), ..EditorConfig::default() }
    }

    #[test]
    fn test_a_throwaway_deployment_may_show_the_code() {
        // The PR preview and a local run: nothing here survives the process and
        // the code is already going to the log in plaintext.
        assert!(preview().reveals_login_code());
    }

    #[test]
    fn test_a_throwaway_deployment_needs_all_three_conditions_not_any_one() {
        // The conjunction is the whole safety argument: any one of a relay, a
        // durable database or PROD is enough to make a deployment real, and
        // reading it as a disjunction is how "it's only a preview" ends up
        // showing a login code on something holding accounts people use.
        //
        // Asserted against `is_throwaway` directly: comparing it with
        // `reveals_login_code` would be a tautology, since that method *is* this
        // predicate.
        assert!(preview().is_throwaway(), "no relay, no durable state, not PROD");
        let relay = EditorConfig { smtp_host: Some("relay.test".to_string()), ..preview() };
        let durable = EditorConfig { db_dir: Some(std::path::PathBuf::from("/data")), ..preview() };
        let production = EditorConfig { env: "PROD".to_string(), ..preview() };
        for (config, why) in [
            (relay, "a relay"),
            (durable, "a durable database"),
            (production, "PROD"),
        ] {
            assert!(!config.is_throwaway(), "{why} alone must make it a real deployment");
            assert!(!config.reveals_login_code(), "{why} alone must stop the code being shown");
        }
    }

    #[test]
    fn test_a_configured_relay_turns_it_off() {
        // The code now goes to a mailbox. The screen must not be a second
        // channel for it.
        let config = EditorConfig {
            smtp_host: Some("smtp-relay.gmail.com".to_string()),
            ..preview()
        };
        assert!(!config.reveals_login_code());
    }

    #[test]
    fn test_a_durable_database_turns_it_off() {
        // This is the condition that separates a throwaway deployment from a
        // real one. An environment holding accounts people use must mount a
        // volume, and that alone withdraws the reveal — even with no relay, and
        // even outside PROD.
        let config = EditorConfig { db_dir: Some(std::path::PathBuf::from("/data")), ..preview() };
        assert!(!config.reveals_login_code());
    }

    #[test]
    fn test_production_never_shows_it_whatever_else_is_set() {
        // Belt and braces. `validate` already refuses `PROD` without a relay or
        // without DKIM, so none of these three can even start — the predicate still answers
        // false, so it does not depend on that rule holding.
        for config in [
            EditorConfig { env: "PROD".to_string(), ..EditorConfig::default() },
            EditorConfig {
                env: "PROD".to_string(),
                smtp_host: Some("smtp-relay.gmail.com".to_string()),
                ..EditorConfig::default()
            },
            EditorConfig {
                env: "PROD".to_string(),
                smtp_host: Some("smtp-relay.gmail.com".to_string()),
                db_dir: Some(std::path::PathBuf::from("/data")),
                ..EditorConfig::default()
            },
        ] {
            assert!(!config.reveals_login_code(), "{:?}", config.env);
        }
    }

    #[test]
    fn test_the_published_image_is_excluded_by_its_own_default() {
        // The image (`areas/deposit/server/BUILD.bazel`) sets EDITOR_ENV=PROD and leaves
        // EDITOR_DB_DIR unset. That combination refuses to start without a
        // relay, but the reveal is off regardless of how it is resolved.
        let image = EditorConfig { env: "PROD".to_string(), ..EditorConfig::default() };
        assert!(!image.reveals_login_code());
    }
}
