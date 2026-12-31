//! Action for `dsp vre holdings report`.

use std::path::Path;

use chrono::{DateTime, Datelike, Utc};

use crate::actions::auth_state::read_auth_state;
use crate::cli::HoldingsReportArgs;
use crate::client::DspClient;
use crate::config::{AuthCache, Config, resolve_token};
use crate::diagnostic::Diagnostic;
use crate::model::{HoldingsReport, HoldingsYear};
use crate::render::{MetaContext, Renderer};

/// Run `dsp vre holdings report`.
pub fn report(
    args: &HoldingsReportArgs,
    cfg: &Config,
    client: &dyn DspClient,
    renderer: &mut dyn Renderer,
) -> Result<(), Diagnostic> {
    let env_token = std::env::var("DSP_TOKEN").ok();
    run_impl(args, cfg, client, renderer, Utc::now(), env_token, None)
}

/// `now`, `env_token` and `cache_path` are injected so that tests touch neither the
/// clock nor the environment nor the user's cache.
fn run_impl(
    args: &HoldingsReportArgs,
    cfg: &Config,
    client: &dyn DspClient,
    renderer: &mut dyn Renderer,
    now: DateTime<Utc>,
    env_token: Option<String>,
    cache_path: Option<&Path>,
) -> Result<(), Diagnostic> {
    let current_year = now.year();
    if let Some(year) = args.year
        && year > current_year
    {
        return Err(Diagnostic::Usage(format!("--year {year} is in the future")));
    }

    let env_token_would_win = env_token.as_deref().is_some_and(|s| !s.trim().is_empty());
    let cache_result = match cache_path {
        Some(p) => AuthCache::load_from(p),
        None => AuthCache::load(),
    };
    let cache = match cache_result {
        Ok(c) => c,
        Err(e) if env_token_would_win => {
            crate::util::warn_auth_cache_load_failed(&e, "DSP_TOKEN is set, falling through to env token");
            AuthCache::default()
        }
        Err(e) => return Err(e),
    };
    let resolved = resolve_token(env_token, &cache, &cfg.server).ok_or_else(|| {
        Diagnostic::AuthRequired(
            "dsp vre holdings report requires a system-administrator token; run `dsp auth login` or set DSP_TOKEN"
                .into(),
        )
    })?;

    let counts = client.holdings(&cfg.server, &resolved.token)?;
    let mut years = counts.by_year(current_year)?;
    if let Some(year) = args.year {
        years.retain(|entry| entry.year == year);
        if years.is_empty() {
            years.push(HoldingsYear::empty(year));
        }
    }

    let meta = MetaContext {
        server_label: cfg.server.clone(),
        auth_state: read_auth_state(Some(&resolved), &cache, &cfg.server),
        filter_warning: None,
        count_caveat: None,
        count_cost: None,
    };
    let report = HoldingsReport { triples: counts.triples, counted_at: now, years };
    renderer.holdings_report(&report, &meta)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use chrono::TimeZone;

    use super::*;
    use crate::cli::FormatArgs;
    use crate::model::{HoldingsCounts, HoldingsKind};
    use crate::render::Format;

    struct MockDspClient {
        result: Result<HoldingsCounts, Diagnostic>,
        calls: Cell<u32>,
    }

    impl MockDspClient {
        fn new(result: Result<HoldingsCounts, Diagnostic>) -> Self {
            Self { result, calls: Cell::new(0) }
        }
    }

    impl DspClient for MockDspClient {
        fn login(
            &self,
            _server: &str,
            _user: &str,
            _password: &str,
        ) -> Result<crate::model::LoginResponse, Diagnostic> {
            unimplemented!("not exercised by this file's tests")
        }

        fn resolve_project(&self, _server: &str, _project: &str) -> Result<crate::model::ProjectRef, Diagnostic> {
            unimplemented!("not exercised by this file's tests")
        }

        fn create_project_dump(
            &self,
            _server: &str,
            _project_iri: &str,
            _skip_assets: bool,
            _token: &str,
        ) -> Result<crate::model::CreateDumpOutcome, Diagnostic> {
            unimplemented!("not exercised by this file's tests")
        }

        fn get_project_dump_status(
            &self,
            _server: &str,
            _project_iri: &str,
            _dump_id: &str,
            _token: &str,
        ) -> Result<crate::model::DumpTask, Diagnostic> {
            unimplemented!("not exercised by this file's tests")
        }

        fn download_project_dump(
            &self,
            _server: &str,
            _project_iri: &str,
            _dump_id: &str,
            _token: &str,
            _dest: &mut dyn std::io::Write,
        ) -> Result<u64, Diagnostic> {
            unimplemented!("not exercised by this file's tests")
        }

        fn delete_project_dump(
            &self,
            _server: &str,
            _project_iri: &str,
            _dump_id: &str,
            _token: &str,
        ) -> Result<(), Diagnostic> {
            unimplemented!("not exercised by this file's tests")
        }

        fn list_projects(&self, _server: &str, _token: Option<&str>) -> Result<Vec<crate::model::Project>, Diagnostic> {
            unimplemented!("not exercised by this file's tests")
        }

        fn describe_project(
            &self,
            _server: &str,
            _project: &str,
            _token: Option<&str>,
        ) -> Result<crate::model::ProjectDetail, Diagnostic> {
            unimplemented!("not exercised by this file's tests")
        }

        fn list_data_models(
            &self,
            _server: &str,
            _project_iri: &str,
            _token: Option<&str>,
        ) -> Result<Vec<crate::model::DataModel>, Diagnostic> {
            unimplemented!("not exercised by this file's tests")
        }

        fn describe_data_model(
            &self,
            _server: &str,
            _data_model_iri: &str,
            _token: Option<&str>,
        ) -> Result<crate::model::DataModelDetail, Diagnostic> {
            unimplemented!("not exercised by this file's tests")
        }

        fn describe_resource_type(
            &self,
            _server: &str,
            _data_model_iri: &str,
            _resource_type: &str,
            _token: Option<&str>,
        ) -> Result<crate::model::ResourceTypeDetail, Diagnostic> {
            unimplemented!("not exercised by this file's tests")
        }

        fn resource_counts(
            &self,
            _server: &str,
            _project_iri: &str,
            _token: Option<&str>,
        ) -> Result<std::collections::HashMap<String, u64>, Diagnostic> {
            unimplemented!("not exercised by this file's tests")
        }

        fn data_model_structure(
            &self,
            _server: &str,
            _data_model_iri: &str,
            _token: Option<&str>,
        ) -> Result<crate::model::DataModelStructure, Diagnostic> {
            unimplemented!("not exercised by this file's tests")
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
            unimplemented!("not exercised by this file's tests")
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
            unimplemented!("not exercised by this file's tests")
        }

        fn describe_resource(
            &self,
            _server: &str,
            _resource_iri: &str,
            _token: Option<&str>,
            _with_values: bool,
        ) -> Result<crate::model::ResourceDetail, Diagnostic> {
            unimplemented!("not exercised by this file's tests")
        }

        fn verify_token(&self, _server: &str, _token: &str) -> Result<(), Diagnostic> {
            unimplemented!("not exercised by this file's tests")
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
            unimplemented!("not exercised by this file's tests")
        }

        fn holdings(&self, _server: &str, _token: &str) -> Result<HoldingsCounts, Diagnostic> {
            self.calls.set(self.calls.get() + 1);
            self.result.clone()
        }
    }

    struct RecordingRenderer {
        report: Option<(HoldingsReport, MetaContext)>,
    }

    impl Renderer for RecordingRenderer {
        fn diagnostic(&mut self, _diag: &Diagnostic, _meta: &MetaContext) -> Result<(), Diagnostic> {
            unimplemented!("not exercised by this file's tests")
        }

        fn auth_login(
            &mut self,
            _outcome: &crate::render::auth::AuthLoginOutcome,
            _meta: &MetaContext,
        ) -> Result<(), Diagnostic> {
            unimplemented!("not exercised by this file's tests")
        }

        fn auth_status(
            &mut self,
            _outcome: &crate::render::auth::AuthStatusOutcome,
            _meta: &MetaContext,
        ) -> Result<(), Diagnostic> {
            unimplemented!("not exercised by this file's tests")
        }

        fn auth_logout(
            &mut self,
            _outcome: &crate::render::auth::AuthLogoutOutcome,
            _meta: &MetaContext,
        ) -> Result<(), Diagnostic> {
            unimplemented!("not exercised by this file's tests")
        }

        fn auth_set_token(
            &mut self,
            _outcome: &crate::render::auth::AuthSetTokenOutcome,
            _meta: &MetaContext,
        ) -> Result<(), Diagnostic> {
            unimplemented!("not exercised by this file's tests")
        }

        fn project_dump(
            &mut self,
            _outcome: &crate::render::DumpOutcome,
            _meta: &MetaContext,
        ) -> Result<(), Diagnostic> {
            unimplemented!("not exercised by this file's tests")
        }

        fn project_dump_deleted(
            &mut self,
            _outcome: &crate::render::DumpDeleteOutcome,
            _meta: &MetaContext,
        ) -> Result<(), Diagnostic> {
            unimplemented!("not exercised by this file's tests")
        }

        fn projects(&mut self, _view: &crate::render::ProjectListView, _meta: &MetaContext) -> Result<(), Diagnostic> {
            unimplemented!("not exercised by this file's tests")
        }

        fn project_describe(
            &mut self,
            _project: &crate::model::ProjectDetail,
            _meta: &MetaContext,
        ) -> Result<(), Diagnostic> {
            unimplemented!("not exercised by this file's tests")
        }

        fn data_models(
            &mut self,
            _view: &crate::render::DataModelListView,
            _meta: &MetaContext,
        ) -> Result<(), Diagnostic> {
            unimplemented!("not exercised by this file's tests")
        }

        fn data_model_describe(
            &mut self,
            _detail: &crate::model::DataModelDetail,
            _meta: &MetaContext,
        ) -> Result<(), Diagnostic> {
            unimplemented!("not exercised by this file's tests")
        }

        fn resource_types(
            &mut self,
            _view: &crate::render::ResourceTypeListView,
            _meta: &MetaContext,
        ) -> Result<(), Diagnostic> {
            unimplemented!("not exercised by this file's tests")
        }

        fn resource_type_describe(
            &mut self,
            _detail: &crate::model::ResourceTypeDetail,
            _meta: &MetaContext,
        ) -> Result<(), Diagnostic> {
            unimplemented!("not exercised by this file's tests")
        }

        fn data_model_structure(
            &mut self,
            _structure: &crate::model::DataModelStructure,
            _meta: &MetaContext,
        ) -> Result<(), Diagnostic> {
            unimplemented!("not exercised by this file's tests")
        }

        fn resources(
            &mut self,
            _view: &crate::render::ResourceListView,
            _meta: &MetaContext,
        ) -> Result<(), Diagnostic> {
            unimplemented!("not exercised by this file's tests")
        }

        fn resource_describe(
            &mut self,
            _detail: &crate::model::ResourceDetail,
            _meta: &MetaContext,
        ) -> Result<(), Diagnostic> {
            unimplemented!("not exercised by this file's tests")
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

        fn holdings_report(&mut self, report: &HoldingsReport, meta: &MetaContext) -> Result<(), Diagnostic> {
            self.report = Some((report.clone(), meta.clone()));
            Ok(())
        }
    }

    fn counts() -> HoldingsCounts {
        HoldingsCounts {
            triples: 42,
            arrived: [
                ((HoldingsKind::Images, Some(2024)), 10),
                ((HoldingsKind::Images, Some(2026)), 5),
            ]
            .into(),
            deleted: [((HoldingsKind::Images, Some(2025)), 1)].into(),
        }
    }

    fn run(
        client: &MockDspClient,
        year: Option<i32>,
        token: Option<&str>,
    ) -> (Result<(), Diagnostic>, Option<(HoldingsReport, MetaContext)>) {
        let dir = tempfile::tempdir().expect("tempdir");
        let format = FormatArgs {
            format: Format::Prose,
            json: false,
            lines: false,
            columns: None,
            no_header: false,
            header_only: false,
        };
        let args = HoldingsReportArgs { server: None, year, format };
        let cfg = Config { server: "https://example.org".to_string() };
        let mut renderer = RecordingRenderer { report: None };
        let now = Utc.with_ymd_and_hms(2026, 12, 31, 12, 0, 0).unwrap();
        let cache_path = dir.path().join("auth.toml");
        let result = run_impl(
            &args,
            &cfg,
            client,
            &mut renderer,
            now,
            token.map(str::to_string),
            Some(&cache_path),
        );
        (result, renderer.report)
    }

    #[test]
    fn without_a_year_every_year_up_to_now_is_reported() {
        let client = MockDspClient::new(Ok(counts()));
        let (result, rendered) = run(&client, None, Some("a-token"));
        result.unwrap();
        let (report, meta) = rendered.expect("report is rendered");

        let images: Vec<_> = report
            .years
            .iter()
            .map(|y| (y.year, y.kinds[0].new, y.kinds[0].total))
            .collect();
        assert_eq!(images, [(2024, 10, 10), (2025, 0, 9), (2026, 5, 14)]);
        assert_eq!(report.triples, 42);
        assert_eq!(report.counted_at.to_rfc3339(), "2026-12-31T12:00:00+00:00");
        assert_eq!(meta.auth_state, "authenticated via DSP_TOKEN");
    }

    #[test]
    fn year_narrows_the_report_without_changing_its_totals() {
        let client = MockDspClient::new(Ok(counts()));
        let (result, rendered) = run(&client, Some(2025), Some("a-token"));
        result.unwrap();
        let years = rendered.expect("report is rendered").0.years;
        assert_eq!(years.len(), 1);
        assert_eq!((years[0].year, years[0].kinds[0].total), (2025, 9));
    }

    #[test]
    fn a_year_before_the_first_arrival_is_zeros() {
        let client = MockDspClient::new(Ok(counts()));
        let (result, rendered) = run(&client, Some(2000), Some("a-token"));
        result.unwrap();
        assert_eq!(rendered.expect("report is rendered").0.years, [HoldingsYear::empty(2000)]);
    }

    #[test]
    fn a_future_year_is_a_usage_error_even_without_a_token() {
        let client = MockDspClient::new(Ok(counts()));
        for token in [None, Some("a-token")] {
            let (result, rendered) = run(&client, Some(2027), token);
            assert!(matches!(result, Err(Diagnostic::Usage(_))));
            assert!(rendered.is_none());
        }
        assert_eq!(client.calls.get(), 0);
    }

    #[test]
    fn without_a_token_the_client_is_not_called() {
        let client = MockDspClient::new(Ok(counts()));
        let (result, rendered) = run(&client, None, None);
        assert!(matches!(result, Err(Diagnostic::AuthRequired(_))));
        assert!(rendered.is_none());
        assert_eq!(client.calls.get(), 0);
    }

    #[test]
    fn a_failed_count_renders_nothing() {
        let failed = MockDspClient::new(Err(Diagnostic::ServerError("HTTP 503".into())));
        let inconsistent = MockDspClient::new(Ok(HoldingsCounts {
            deleted: [((HoldingsKind::Images, Some(2025)), 11)].into(),
            ..counts()
        }));
        for client in [failed, inconsistent] {
            let (result, rendered) = run(&client, None, Some("a-token"));
            assert!(matches!(result, Err(Diagnostic::ServerError(_))));
            assert!(rendered.is_none());
            assert_eq!(client.calls.get(), 1);
        }
    }
}
