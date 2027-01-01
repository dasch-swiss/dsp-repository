//! Actions for `dsp auth login`.
//!
//! Reads the user's password via a `PasswordSource` indirection so tests can
//! inject a static password without touching the real TTY. See Step 5 of the
//! implementation plan.

use std::io::{BufRead, IsTerminal, Write};
use std::path::Path;

use jiff::Timestamp;

use crate::actions::auth::prompt::{ask_server, ask_user};
use crate::actions::auth_state::read_auth_state;
use crate::cli::LoginArgs;
use crate::client::DspClient;
use crate::config::auth_cache::ServerEntry;
use crate::config::{AuthCache, Config, ResolvedToken, TokenOrigin, login_command};
use crate::diagnostic::Diagnostic;
use crate::render::auth::AuthLoginOutcome;
use crate::render::{MetaContext, Renderer};
use crate::util::text::sanitise_and_cap;

// PasswordSource is a deliberate trait-injected seam for tests; keep it.
trait PasswordSource {
    fn read(&self, prompt: &str) -> Result<String, Diagnostic>;
    fn is_terminal(&self) -> bool;
    fn ask_user(&self, remembered: Option<&str>) -> Result<String, Diagnostic>;
}

struct TtyPasswordSource;

impl PasswordSource for TtyPasswordSource {
    fn is_terminal(&self) -> bool {
        std::io::stdin().is_terminal()
    }

    fn ask_user(&self, remembered: Option<&str>) -> Result<String, Diagnostic> {
        ask_user(remembered, &mut std::io::stdin().lock(), &mut std::io::stderr())
    }

    fn read(&self, prompt: &str) -> Result<String, Diagnostic> {
        if self.is_terminal() {
            // rpassword opens /dev/tty itself. If that fails (sandboxed/container
            // env without /dev/tty), surface a user-actionable message rather
            // than Diagnostic::Internal.
            rpassword::prompt_password(prompt).map_err(|_| {
                Diagnostic::Usage(
                    "could not open terminal for password prompt; pass --user and pipe the password via stdin instead"
                        .into(),
                )
            })
        } else {
            let mut line = String::new();
            // A read failure here (closed pipe, no data on stdin) is a bad
            // invocation, not a CLI bug — surface it as Usage rather than the
            // From<io::Error> default of Internal.
            std::io::stdin()
                .read_line(&mut line)
                .map_err(|e| Diagnostic::Usage(format!("could not read password from stdin: {e}")))?;
            // Strip a single trailing line terminator via the shared helper.
            // See `crate::actions::auth::trim_line_ending` for the rationale:
            // a bare trailing `\r` is NOT stripped (it may be a legitimate
            // password char), so we must not use `trim_end_matches`.
            crate::actions::auth::trim_line_ending(&mut line);
            Ok(line)
        }
    }
}

/// Resolve the password to use for login.
///
/// A non-empty `DSP_PASSWORD` value takes precedence over the interactive
/// prompt / stdin. The env value is passed in (not read here) so this stays
/// pure and unit-testable without mutating process env.
///
/// SECURITY: `DSP_PASSWORD` is a plaintext password, typically living in a
/// `.env` file on disk. Use it only for **local / dev / test** setups —
/// **never a production password**. For non-interactive use against real
/// environments, prefer a scoped, expiring token (`DSP_TOKEN`) over a
/// durable master credential. See dsp-cli/ADR-0007.
fn resolve_password(
    env_password: Option<String>,
    source: &dyn PasswordSource,
    user: &str,
    server: &str,
) -> Result<String, Diagnostic> {
    let password = match env_password {
        Some(p) if !p.is_empty() => p,
        _ => source.read(&format!("Password for {} on {server}: ", sanitise_and_cap(user)))?,
    };
    if password.is_empty() {
        return Err(Diagnostic::Usage(format!(
            "no password given. Run `{}` in a terminal, or pass --user and pipe the password via stdin",
            login_command(server)
        )));
    }
    Ok(password)
}

pub fn ensure_server(args: &mut LoginArgs) -> Result<(), Diagnostic> {
    let in_terminal = std::io::stdin().is_terminal() && std::io::stderr().is_terminal();
    ensure_server_with(args, in_terminal, &mut std::io::stdin().lock(), &mut std::io::stderr())
}

fn ensure_server_with(
    args: &mut LoginArgs,
    in_terminal: bool,
    input: &mut dyn BufRead,
    out: &mut dyn Write,
) -> Result<(), Diagnostic> {
    let server = args.server.as_deref().filter(|s| !s.trim().is_empty());
    if args.interactive && !in_terminal {
        let command = server.map_or("dsp auth login -i".to_string(), |s| login_command(&sanitise_and_cap(s)));
        return Err(Diagnostic::Usage(format!(
            "--interactive needs a terminal. Run `{command}` in one"
        )));
    }
    if server.is_some() {
        return Ok(());
    }
    if !args.interactive {
        return Err(Diagnostic::Usage(
            "no server specified. Run `dsp auth login -i` in a terminal to be asked for it, \
or provide one via --server <prod|dev|…|URL>, DSP_SERVER or a .env file"
                .into(),
        ));
    }
    args.server = Some(ask_server(input, out)?);
    Ok(())
}

fn resolve_user(
    args: &LoginArgs,
    cfg: &Config,
    password_may_wait_on_pipe: bool,
    source: &dyn PasswordSource,
    cache_path: Option<&Path>,
) -> Result<String, Diagnostic> {
    if let Some(user) = args.user.as_ref().filter(|u| !u.trim().is_empty()) {
        return Ok(user.clone());
    }
    let cache = load_cache(cache_path)?;
    let remembered = cache.user(&cfg.server);
    if args.interactive {
        return source.ask_user(remembered);
    }
    remembered
        .filter(|_| !password_may_wait_on_pipe)
        .map(str::to_string)
        .ok_or_else(|| {
            Diagnostic::Usage(format!(
                "no user specified for {}. Run `{}` in a terminal to be asked for it, \
or provide one via --user <email|username|IRI> or DSP_USER",
                cfg.server,
                login_command(&cfg.server)
            ))
        })
}

fn load_cache(path: Option<&Path>) -> Result<AuthCache, Diagnostic> {
    match path {
        Some(p) => AuthCache::load_from(p),
        None => AuthCache::load(),
    }
}

/// Log in to a DSP server.
///
/// Authenticates with the DSP-API, stores the token in the auth cache, and
/// renders the outcome. Password resolution order: `DSP_PASSWORD` env var
/// (local/dev only — see `resolve_password`), then the TTY prompt, then
/// stdin when stdin is not a terminal (see dsp-cli/ADR-0007).
pub fn run(
    args: &LoginArgs,
    cfg: &Config,
    client: &dyn DspClient,
    renderer: &mut dyn Renderer,
) -> Result<(), Diagnostic> {
    let env_password = std::env::var("DSP_PASSWORD").ok();
    run_impl(args, cfg, client, renderer, &TtyPasswordSource, env_password, None)
}

/// Internal entry point that accepts an explicit cache path (for tests) and an
/// injectable `PasswordSource`. Production callers use `run`; tests use this
/// directly to inject a tempdir-backed cache path and a static password.
fn run_impl(
    args: &LoginArgs,
    cfg: &Config,
    client: &dyn DspClient,
    renderer: &mut dyn Renderer,
    password_source: &dyn PasswordSource,
    env_password: Option<String>,
    cache_path: Option<&Path>,
) -> Result<(), Diagnostic> {
    let has_env_password = env_password.as_deref().is_some_and(|p| !p.is_empty());
    let password_may_wait_on_pipe = !has_env_password && !password_source.is_terminal();
    let user = resolve_user(args, cfg, password_may_wait_on_pipe, password_source, cache_path)?;
    let password = resolve_password(env_password, password_source, &user, &cfg.server)?;

    let response = client.login(&cfg.server, &user, &password)?;

    let entry = ServerEntry {
        token: response.token.clone(),
        user: Some(response.user.clone()),
        acquired_at: Some(Timestamp::now()),
        expires_at: response.expires_at,
    };

    let mut cache = load_cache(cache_path)?;
    cache.set_entry(&cfg.server, entry);
    match cache_path {
        Some(p) => cache.save_to(p)?,
        None => cache.save()?,
    }

    // Build the dsp-cli/ADR-0007 auth-state via the shared helper. After a successful
    // login the token is stored in the cache as a Cache-origin token with the
    // returned user name. Synthesize a Cache-origin ResolvedToken so that
    // `read_auth_state` picks the correct branch and looks up the user from the
    // cache (which now contains `response.user`).
    let resolved_for_meta = ResolvedToken { token: response.token.clone(), origin: TokenOrigin::Cache };
    let meta = MetaContext {
        server_label: cfg.server.clone(),
        auth_state: read_auth_state(Some(&resolved_for_meta), &cache, &cfg.server),
        filter_warning: None,
        count_caveat: None,
        count_cost: None,
    };

    let outcome = AuthLoginOutcome {
        server: cfg.server.clone(),
        user: response.user,
        expires_at: response.expires_at,
    };

    renderer.auth_login(&outcome, &meta)
}

#[cfg(test)]
mod tests {
    use jiff::Timestamp;
    use tempfile::TempDir;

    use super::{PasswordSource, ensure_server_with, resolve_password, run_impl};
    use crate::cli::{FormatArgs, LoginArgs};
    use crate::client::DspClient;
    use crate::config::auth_cache::ServerEntry;
    use crate::config::{AuthCache, Config};
    use crate::diagnostic::Diagnostic;
    use crate::model::LoginResponse;
    use crate::render::auth::{AuthLoginOutcome, AuthLogoutOutcome, AuthSetTokenOutcome, AuthStatusOutcome};
    use crate::render::{Format, MetaContext, Renderer};

    // ── local mock client ─────────────────────────────────────────────────────

    struct MockDspClient {
        result: Result<LoginResponse, Diagnostic>,
        user_sent: std::cell::RefCell<Option<String>>,
    }

    impl MockDspClient {
        fn ok(token: &str, user: &str, expires_at: Option<Timestamp>) -> Self {
            Self {
                result: Ok(LoginResponse { token: token.to_string(), user: user.to_string(), expires_at }),
                user_sent: Default::default(),
            }
        }

        fn err(diag: Diagnostic) -> Self {
            Self { result: Err(diag), user_sent: Default::default() }
        }
    }

    impl DspClient for MockDspClient {
        fn login(&self, _server: &str, user: &str, _password: &str) -> Result<LoginResponse, Diagnostic> {
            *self.user_sent.borrow_mut() = Some(user.to_string());
            self.result.clone()
        }

        fn resolve_project(&self, _server: &str, _project: &str) -> Result<crate::model::ProjectRef, Diagnostic> {
            unimplemented!("resolve_project not used by login tests")
        }

        fn create_project_dump(
            &self,
            _server: &str,
            _project_iri: &str,
            _options: crate::model::DumpOptions,
            _token: &str,
        ) -> Result<crate::model::CreateDumpOutcome, Diagnostic> {
            unimplemented!("create_project_dump not used by login tests")
        }

        fn get_project_dump_status(
            &self,
            _server: &str,
            _project_iri: &str,
            _dump_id: &str,
            _token: &str,
        ) -> Result<crate::model::DumpTask, Diagnostic> {
            unimplemented!("get_project_dump_status not used by login tests")
        }

        fn download_project_dump(
            &self,
            _server: &str,
            _project_iri: &str,
            _dump_id: &str,
            _token: &str,
            _dest: &mut dyn std::io::Write,
        ) -> Result<u64, Diagnostic> {
            unimplemented!("download_project_dump not used by login tests")
        }

        fn find_project_dumps(
            &self,
            _server: &str,
            _project_iri: &str,
            _token: &str,
        ) -> Result<Option<Vec<crate::model::DumpTask>>, Diagnostic> {
            unimplemented!("find_project_dumps not used by these tests")
        }

        fn delete_project_dump(
            &self,
            _server: &str,
            _project_iri: &str,
            _dump_id: &str,
            _token: &str,
        ) -> Result<(), Diagnostic> {
            unimplemented!("delete_project_dump not used by login tests")
        }

        fn list_projects(&self, _server: &str, _token: Option<&str>) -> Result<Vec<crate::model::Project>, Diagnostic> {
            Err(Diagnostic::NotImplemented("list_projects not used in login.rs tests".into()))
        }

        fn describe_project(
            &self,
            _server: &str,
            _project: &str,
            _token: Option<&str>,
        ) -> Result<crate::model::ProjectDetail, Diagnostic> {
            Err(Diagnostic::NotImplemented("describe_project not used in login.rs tests".into()))
        }

        fn list_data_models(
            &self,
            _server: &str,
            _project_iri: &str,
            _token: Option<&str>,
        ) -> Result<Vec<crate::model::DataModel>, Diagnostic> {
            Err(Diagnostic::NotImplemented("list_data_models not used in login.rs tests".into()))
        }

        fn describe_data_model(
            &self,
            _server: &str,
            _data_model_iri: &str,
            _token: Option<&str>,
        ) -> Result<crate::model::DataModelDetail, Diagnostic> {
            unimplemented!("describe_data_model not used in login tests")
        }

        fn describe_resource_type(
            &self,
            _server: &str,
            _data_model_iri: &str,
            _resource_type: &str,
            _token: Option<&str>,
        ) -> Result<crate::model::ResourceTypeDetail, Diagnostic> {
            unimplemented!("describe_resource_type not used in login tests")
        }

        fn data_model_structure(
            &self,
            _server: &str,
            _data_model_iri: &str,
            _token: Option<&str>,
        ) -> Result<crate::model::DataModelStructure, Diagnostic> {
            unimplemented!("data_model_structure not used in login tests")
        }

        fn list_resources(
            &self,
            _server: &str,
            _project_iri: &str,
            _resource_type_iri: &str,
            _order_by: Option<&str>,
            _page: u32,
            _token: Option<&str>,
        ) -> Result<crate::model::ResourcePage, Diagnostic> {
            unimplemented!("list_resources not used in login tests")
        }

        fn search_resources_by_label(
            &self,
            _server: &str,
            _project_iri: &str,
            _resource_type_iri: &str,
            _term: &str,
            _page: u32,
            _token: Option<&str>,
        ) -> Result<crate::model::ResourcePage, Diagnostic> {
            unimplemented!("search_resources_by_label not used in login tests")
        }

        fn describe_resource(
            &self,
            _server: &str,
            _resource_iri: &str,
            _token: Option<&str>,
            _with_values: bool,
        ) -> Result<crate::model::ResourceDetail, Diagnostic> {
            unimplemented!("describe_resource not used in login tests")
        }

        fn verify_token(&self, _server: &str, _token: &str) -> Result<(), Diagnostic> {
            unimplemented!("verify_token not used by login tests")
        }

        fn resource_counts(
            &self,
            _server: &str,
            _project_iri: &str,
            _token: Option<&str>,
        ) -> Result<std::collections::HashMap<String, u64>, Diagnostic> {
            Ok(std::collections::HashMap::new())
        }

        fn list_vocabularies(
            &self,
            _server: &str,
            _project_iri: &str,
            _token: Option<&str>,
        ) -> Result<Vec<crate::model::Vocabulary>, Diagnostic> {
            unimplemented!("not exercised by this file's tests")
        }

        fn describe_vocabulary(
            &self,
            _server: &str,
            _iri: &str,
            _token: Option<&str>,
        ) -> Result<crate::model::VocabularyTree, Diagnostic> {
            unimplemented!("not exercised by this file's tests")
        }

        fn sparql_query(
            &self,
            _server: &str,
            _token: &str,
            _query: &str,
            _accept: &str,
            _timeout_secs: u64,
        ) -> Result<crate::client::sparql::SparqlResponse, Diagnostic> {
            Err(Diagnostic::Internal("not used in this test".into()))
        }
    }

    // ── static password source ────────────────────────────────────────────────

    struct StaticPasswordSource(String);

    impl PasswordSource for StaticPasswordSource {
        fn is_terminal(&self) -> bool {
            true
        }

        fn ask_user(&self, remembered: Option<&str>) -> Result<String, Diagnostic> {
            Ok(format!("asked, offering {remembered:?}"))
        }

        fn read(&self, _prompt: &str) -> Result<String, Diagnostic> {
            Ok(self.0.clone())
        }
    }

    struct PipedPasswordSource;

    impl PasswordSource for PipedPasswordSource {
        fn is_terminal(&self) -> bool {
            false
        }

        fn ask_user(&self, _remembered: Option<&str>) -> Result<String, Diagnostic> {
            unreachable!("nobody can answer on a pipe")
        }

        fn read(&self, _prompt: &str) -> Result<String, Diagnostic> {
            Ok("piped".into())
        }
    }

    // ── recording renderer ────────────────────────────────────────────────────

    struct RecordingRenderer {
        login_outcome: Option<AuthLoginOutcome>,
        login_auth_state: Option<String>,
    }

    impl RecordingRenderer {
        fn new() -> Self {
            Self { login_outcome: None, login_auth_state: None }
        }
    }

    impl Renderer for RecordingRenderer {
        fn diagnostic(&mut self, _diag: &Diagnostic, _meta: &MetaContext) -> Result<(), Diagnostic> {
            Ok(())
        }

        fn auth_login(&mut self, outcome: &AuthLoginOutcome, meta: &MetaContext) -> Result<(), Diagnostic> {
            self.login_outcome = Some(AuthLoginOutcome {
                server: outcome.server.clone(),
                user: outcome.user.clone(),
                expires_at: outcome.expires_at,
            });
            self.login_auth_state = Some(meta.auth_state.clone());
            Ok(())
        }

        fn auth_status(&mut self, _outcome: &AuthStatusOutcome, _meta: &MetaContext) -> Result<(), Diagnostic> {
            Ok(())
        }

        fn auth_logout(&mut self, _outcome: &AuthLogoutOutcome, _meta: &MetaContext) -> Result<(), Diagnostic> {
            Ok(())
        }

        fn auth_set_token(&mut self, _outcome: &AuthSetTokenOutcome, _meta: &MetaContext) -> Result<(), Diagnostic> {
            Ok(())
        }

        fn project_dump(
            &mut self,
            _outcome: &crate::render::DumpOutcome,
            _meta: &MetaContext,
        ) -> Result<(), Diagnostic> {
            Ok(())
        }

        fn project_dump_deleted(
            &mut self,
            _outcome: &crate::render::DumpDeleteOutcome,
            _meta: &MetaContext,
        ) -> Result<(), Diagnostic> {
            Ok(())
        }

        fn projects(&mut self, _view: &crate::render::ProjectListView, _meta: &MetaContext) -> Result<(), Diagnostic> {
            Ok(())
        }

        fn project_describe(
            &mut self,
            _project: &crate::model::ProjectDetail,
            _meta: &MetaContext,
        ) -> Result<(), Diagnostic> {
            Ok(())
        }

        fn data_models(
            &mut self,
            _view: &crate::render::DataModelListView,
            _meta: &MetaContext,
        ) -> Result<(), Diagnostic> {
            Ok(())
        }

        fn data_model_describe(
            &mut self,
            _detail: &crate::model::DataModelDetail,
            _meta: &MetaContext,
        ) -> Result<(), Diagnostic> {
            Ok(())
        }

        fn resource_types(
            &mut self,
            _view: &crate::render::ResourceTypeListView,
            _meta: &MetaContext,
        ) -> Result<(), Diagnostic> {
            Ok(())
        }

        fn resource_type_describe(
            &mut self,
            _detail: &crate::model::ResourceTypeDetail,
            _meta: &MetaContext,
        ) -> Result<(), Diagnostic> {
            unimplemented!("resource_type_describe not used in login tests")
        }

        fn data_model_structure(
            &mut self,
            _structure: &crate::model::DataModelStructure,
            _meta: &MetaContext,
        ) -> Result<(), Diagnostic> {
            unimplemented!("data_model_structure not used in login tests")
        }

        fn resources(
            &mut self,
            _view: &crate::render::ResourceListView,
            _meta: &MetaContext,
        ) -> Result<(), Diagnostic> {
            Ok(())
        }

        fn resource_describe(
            &mut self,
            _detail: &crate::model::ResourceDetail,
            _meta: &MetaContext,
        ) -> Result<(), Diagnostic> {
            Ok(())
        }

        fn vocabularies(
            &mut self,
            _view: &crate::render::VocabularyListView,
            _meta: &MetaContext,
        ) -> Result<(), Diagnostic> {
            unimplemented!("not exercised by this file's tests")
        }

        fn vocabulary_describe(
            &mut self,
            _detail: &crate::model::VocabularyDetail,
            _meta: &MetaContext,
        ) -> Result<(), Diagnostic> {
            unimplemented!("not exercised by this file's tests")
        }
    }

    // ── helpers ───────────────────────────────────────────────────────────────

    fn fixed_expires() -> Timestamp {
        "2026-06-25T12:34:56Z".parse().unwrap()
    }

    fn make_args(server: &str) -> (LoginArgs, Config) {
        let args = LoginArgs {
            server: Some(server.to_string()),
            user: Some("u@x.test".to_string()),
            interactive: false,
            format: FormatArgs {
                format: Format::Prose,
                json: false,
                lines: false,
                columns: None,
                no_header: false,
                header_only: false,
            },
        };
        let cfg = Config { server: server.to_string() };
        (args, cfg)
    }

    // ── tests ─────────────────────────────────────────────────────────────────

    #[test]
    fn happy_path_stores_entry_in_cache() {
        let dir = TempDir::new().unwrap();
        let cache_path = dir.path().join("auth.toml");
        let (args, cfg) = make_args("https://api.test.dasch.swiss");
        let client = MockDspClient::ok("tok-abc", "u@x.test", Some(fixed_expires()));
        let mut renderer = RecordingRenderer::new();
        let pw = StaticPasswordSource("hunter2".to_string());

        run_impl(&args, &cfg, &client, &mut renderer, &pw, None, Some(&cache_path)).unwrap();

        let loaded = AuthCache::load_from(&cache_path).unwrap();
        assert_eq!(loaded.token("https://api.test.dasch.swiss"), Some("tok-abc"));
        assert_eq!(loaded.user("https://api.test.dasch.swiss"), Some("u@x.test"));
        assert_eq!(loaded.expires_at("https://api.test.dasch.swiss"), Some(fixed_expires()));
        assert!(
            loaded.acquired_at("https://api.test.dasch.swiss").is_some(),
            "acquired_at should be set to Some(Timestamp::now()) after login"
        );
    }

    #[test]
    fn happy_path_renderer_receives_correct_outcome() {
        let dir = TempDir::new().unwrap();
        let cache_path = dir.path().join("auth.toml");
        let (args, cfg) = make_args("https://api.test.dasch.swiss");
        let client = MockDspClient::ok("tok-abc", "u@x.test", Some(fixed_expires()));
        let mut renderer = RecordingRenderer::new();
        let pw = StaticPasswordSource("hunter2".to_string());

        run_impl(&args, &cfg, &client, &mut renderer, &pw, None, Some(&cache_path)).unwrap();

        let outcome = renderer.login_outcome.unwrap();
        assert_eq!(outcome.server, "https://api.test.dasch.swiss");
        assert_eq!(outcome.user, "u@x.test");
        assert_eq!(outcome.expires_at, Some(fixed_expires()));
        // _meta.auth must reflect the post-login state using dsp-cli/ADR-0007 vocabulary.
        assert_eq!(renderer.login_auth_state.as_deref(), Some("authenticated as u@x.test"));
    }

    #[test]
    fn error_auth_required_propagates_unchanged() {
        let dir = TempDir::new().unwrap();
        let cache_path = dir.path().join("auth.toml");
        let (args, cfg) = make_args("https://api.test.dasch.swiss");
        let client = MockDspClient::err(Diagnostic::AuthRequired(
            "Authentication failed on https://api.test.dasch.swiss".into(),
        ));
        let mut renderer = RecordingRenderer::new();
        let pw = StaticPasswordSource("bad-pw".to_string());

        let err = run_impl(&args, &cfg, &client, &mut renderer, &pw, None, Some(&cache_path)).unwrap_err();
        assert!(matches!(err, Diagnostic::AuthRequired(_)), "expected AuthRequired, got {err:?}");
        // Must not include the username (dsp-cli/ADR-0007 / PRD acceptance criterion 7).
        assert!(
            !err.to_string().contains("u@x.test"),
            "error message must not contain the username; got: {err}"
        );
    }

    #[test]
    fn error_network_propagates_unchanged() {
        let dir = TempDir::new().unwrap();
        let cache_path = dir.path().join("auth.toml");
        let (args, cfg) = make_args("https://api.test.dasch.swiss");
        let client = MockDspClient::err(Diagnostic::Network("connection refused".into()));
        let mut renderer = RecordingRenderer::new();
        let pw = StaticPasswordSource("pw".to_string());

        let err = run_impl(&args, &cfg, &client, &mut renderer, &pw, None, Some(&cache_path)).unwrap_err();
        assert!(matches!(err, Diagnostic::Network(_)), "expected Network, got {err:?}");
    }

    #[test]
    fn error_server_error_propagates_unchanged() {
        let dir = TempDir::new().unwrap();
        let cache_path = dir.path().join("auth.toml");
        let (args, cfg) = make_args("https://api.test.dasch.swiss");
        let client = MockDspClient::err(Diagnostic::ServerError("server returned 500".into()));
        let mut renderer = RecordingRenderer::new();
        let pw = StaticPasswordSource("pw".to_string());

        let err = run_impl(&args, &cfg, &client, &mut renderer, &pw, None, Some(&cache_path)).unwrap_err();
        assert!(matches!(err, Diagnostic::ServerError(_)), "expected ServerError, got {err:?}");
    }

    #[test]
    fn static_password_source_reaches_client() {
        // Verifies that the PasswordSource indirection works end-to-end:
        // a mock client that always succeeds combined with a static password
        // source must complete without error and store the expected entry.
        let dir = TempDir::new().unwrap();
        let cache_path = dir.path().join("auth.toml");
        let (args, cfg) = make_args("https://api.test.dasch.swiss");
        let client = MockDspClient::ok("tok-xyz", "u@x.test", None);
        let mut renderer = RecordingRenderer::new();
        let pw = StaticPasswordSource("hunter2".to_string());

        // Should complete without touching the real TTY.
        run_impl(&args, &cfg, &client, &mut renderer, &pw, None, Some(&cache_path)).unwrap();

        let loaded = AuthCache::load_from(&cache_path).unwrap();
        assert_eq!(loaded.token("https://api.test.dasch.swiss"), Some("tok-xyz"));
    }

    #[test]
    fn resolve_password_prefers_nonempty_env_value() {
        let src = StaticPasswordSource("from-prompt".to_string());
        let pw = resolve_password(Some("from-env".to_string()), &src, "me", "https://api.test.dasch.swiss").unwrap();
        assert_eq!(pw, "from-env", "non-empty DSP_PASSWORD must win over the prompt");
    }

    #[test]
    fn resolve_password_ignores_empty_env_value() {
        let src = StaticPasswordSource("from-prompt".to_string());
        let pw = resolve_password(Some(String::new()), &src, "me", "https://api.test.dasch.swiss").unwrap();
        assert_eq!(pw, "from-prompt", "an empty DSP_PASSWORD must fall through to the prompt");
    }

    #[test]
    fn resolve_password_falls_through_when_env_absent() {
        let src = StaticPasswordSource("from-prompt".to_string());
        let pw = resolve_password(None, &src, "me", "https://api.test.dasch.swiss").unwrap();
        assert_eq!(pw, "from-prompt");
    }

    fn login_after_earlier_login(
        given_user: Option<&str>,
        earlier_server: &str,
        pw: &dyn PasswordSource,
        env_password: Option<&str>,
    ) -> (Result<(), Diagnostic>, Option<String>) {
        let dir = TempDir::new().unwrap();
        let cache_path = dir.path().join("auth.toml");
        let mut cache = AuthCache::default();
        cache.set_entry(
            earlier_server,
            ServerEntry {
                token: "old".into(),
                user: Some("remembered@x.test".into()),
                acquired_at: None,
                expires_at: Some("2020-01-01T00:00:00Z".parse().unwrap()),
            },
        );
        cache.save_to(&cache_path).unwrap();
        let (mut args, cfg) = make_args("https://api.dev.dasch.swiss");
        args.user = given_user.map(str::to_string);
        let client = MockDspClient::ok("tok", "u", None);

        let result = run_impl(
            &args,
            &cfg,
            &client,
            &mut RecordingRenderer::new(),
            pw,
            env_password.map(str::to_string),
            Some(&cache_path),
        );
        (result, client.user_sent.into_inner())
    }

    #[test]
    fn user_of_an_expired_login_is_reused() {
        let (result, user) =
            login_after_earlier_login(None, "https://api.dev.dasch.swiss", &StaticPasswordSource("pw".into()), None);
        result.unwrap();
        assert_eq!(user.as_deref(), Some("remembered@x.test"));
    }

    #[test]
    fn given_user_wins_over_the_remembered_one() {
        let (result, user) = login_after_earlier_login(
            Some("given@x.test"),
            "https://api.dev.dasch.swiss",
            &StaticPasswordSource("pw".into()),
            None,
        );
        result.unwrap();
        assert_eq!(user.as_deref(), Some("given@x.test"));
    }

    #[test]
    fn user_of_another_server_is_never_reused() {
        let (result, user) =
            login_after_earlier_login(None, "https://api.dasch.swiss", &StaticPasswordSource("pw".into()), None);
        assert!(matches!(result, Err(Diagnostic::Usage(_))), "{result:?}");
        assert_eq!(user, None);
    }

    #[test]
    fn empty_password_is_refused_before_any_request() {
        let (result, user) = login_after_earlier_login(
            Some("given@x.test"),
            "https://api.dev.dasch.swiss",
            &StaticPasswordSource("".into()),
            None,
        );
        let err = result.unwrap_err();
        assert!(matches!(err, Diagnostic::Usage(_)), "{err:?}");
        assert!(err.to_string().contains("`dsp auth login -i -s dev`"), "{err}");
        assert_eq!(user, None);
    }

    #[test]
    fn blank_user_counts_as_missing() {
        let pw = StaticPasswordSource("pw".into());
        let (result, user) = login_after_earlier_login(Some(""), "https://api.dev.dasch.swiss", &pw, None);
        result.unwrap();
        assert_eq!(user.as_deref(), Some("remembered@x.test"));
    }

    #[test]
    fn remembered_user_is_not_used_when_login_could_wait_on_a_pipe() {
        let (result, user) = login_after_earlier_login(None, "https://api.dev.dasch.swiss", &PipedPasswordSource, None);
        assert!(matches!(result, Err(Diagnostic::Usage(_))), "{result:?}");
        assert_eq!(user, None);
    }

    #[test]
    fn remembered_user_is_used_without_a_terminal_when_the_password_is_in_the_environment() {
        let (result, user) =
            login_after_earlier_login(None, "https://api.dev.dasch.swiss", &PipedPasswordSource, Some("pw"));
        result.unwrap();
        assert_eq!(user.as_deref(), Some("remembered@x.test"));
    }

    #[test]
    fn password_may_be_piped_for_a_given_user() {
        let (result, user) =
            login_after_earlier_login(Some("given@x.test"), "https://api.dev.dasch.swiss", &PipedPasswordSource, None);
        result.unwrap();
        assert_eq!(user.as_deref(), Some("given@x.test"));
    }

    fn server_after(server: Option<&str>, interactive: bool, in_terminal: bool) -> Result<Option<String>, Diagnostic> {
        let (mut args, _) = make_args("");
        args.server = server.map(str::to_string);
        args.interactive = interactive;
        ensure_server_with(&mut args, in_terminal, &mut "dev\n".as_bytes(), &mut Vec::new())?;
        Ok(args.server)
    }

    #[test]
    fn server_is_asked_for_only_with_interactive() {
        for missing in [None, Some("")] {
            assert_eq!(server_after(missing, true, true).unwrap().as_deref(), Some("dev"));
            for in_terminal in [true, false] {
                let err = server_after(missing, false, in_terminal).unwrap_err();
                assert!(err.to_string().contains("`dsp auth login -i`"), "{err}");
            }
        }
        assert_eq!(server_after(Some("stage"), true, true).unwrap().as_deref(), Some("stage"));
    }

    #[test]
    fn interactive_without_a_terminal_names_the_command_to_run_in_one() {
        let err = server_after(Some("stage"), true, false).unwrap_err();
        assert!(matches!(err, Diagnostic::Usage(_)), "{err:?}");
        assert!(err.to_string().contains("`dsp auth login -i -s stage`"), "{err}");
    }

    #[test]
    fn interactive_asks_for_the_user_and_offers_the_remembered_one() {
        let dir = TempDir::new().unwrap();
        let cache_path = dir.path().join("auth.toml");
        let (mut args, cfg) = make_args("https://api.dev.dasch.swiss");
        args.interactive = true;
        args.user = None;
        let client = MockDspClient::ok("tok", "me", None);
        let pw = StaticPasswordSource("pw".into());
        for offered in ["None", "Some(\"me\")"] {
            run_impl(
                &args,
                &cfg,
                &client,
                &mut RecordingRenderer::new(),
                &pw,
                None,
                Some(&cache_path),
            )
            .unwrap();
            assert_eq!(client.user_sent.take(), Some(format!("asked, offering {offered}")));
        }
    }
}
