//! Snapshot tests for `dsp vre holdings report`, one per format.

use chrono::{TimeZone, Utc};
use dsp_cli::model::{HoldingsReport, HoldingsYear, KindHoldings};
use dsp_cli::render::csv::CsvRenderer;
use dsp_cli::render::json::JsonRenderer;
use dsp_cli::render::lines::LinesRenderer;
use dsp_cli::render::prose::ProseRenderer;
use dsp_cli::render::tsv::TsvRenderer;
use dsp_cli::render::{MetaContext, Renderer};

mod support;
use support::{buf_to_string, shared_buf};

fn meta() -> MetaContext {
    MetaContext {
        server_label: "https://api.dasch.swiss".to_string(),
        auth_state: "authenticated as admin@example.org".to_string(),
        filter_warning: None,
        count_caveat: None,
        count_cost: None,
    }
}

/// Numbers of different widths; 2024 has no arrivals.
fn report() -> HoldingsReport {
    let year = |year, kinds: [(u64, u64); 5]| HoldingsYear {
        year,
        kinds: kinds.map(|(new, total)| KindHoldings { new, total }),
    };
    HoldingsReport {
        triples: 12_345_678,
        counted_at: Utc.with_ymd_and_hms(2026, 12, 31, 13, 48, 5).unwrap(),
        years: vec![
            year(2023, [(1500, 1500), (3, 3), (0, 0), (20, 20), (0, 0)]),
            year(2024, [(0, 1498), (0, 3), (0, 0), (0, 20), (0, 0)]),
            year(2025, [(123_456, 124_954), (1, 4), (7, 7), (5, 24), (1_234_567, 1_234_567)]),
        ],
    }
}

fn empty_report() -> HoldingsReport {
    HoldingsReport { years: vec![], ..report() }
}

fn render_with<R: Renderer>(new: impl FnOnce(support::SharedBuf) -> R, report: &HoldingsReport) -> String {
    let (buf, writer) = shared_buf();
    new(writer).holdings_report(report, &meta()).expect("render");
    buf_to_string(&buf)
}

#[test]
fn prose() {
    insta::assert_snapshot!("holdings_report_prose", render_with(ProseRenderer::with_writer, &report()));
}

#[test]
fn prose_empty() {
    insta::assert_snapshot!(
        "holdings_report_prose_empty",
        render_with(ProseRenderer::with_writer, &empty_report())
    );
}

#[test]
fn json() {
    insta::assert_snapshot!("holdings_report_json", render_with(JsonRenderer::with_writer, &report()));
}

#[test]
fn json_empty() {
    insta::assert_snapshot!(
        "holdings_report_json_empty",
        render_with(JsonRenderer::with_writer, &empty_report())
    );
}

#[test]
fn csv() {
    insta::assert_snapshot!("holdings_report_csv", render_with(CsvRenderer::with_writer, &report()));
}

#[test]
fn tsv() {
    insta::assert_snapshot!("holdings_report_tsv", render_with(TsvRenderer::with_writer, &report()));
}

#[test]
fn lines() {
    insta::assert_snapshot!("holdings_report_lines", render_with(LinesRenderer::with_writer, &report()));
}
