//! Rows shared by the tabular renderers of `dsp vre holdings report`.

use chrono::SecondsFormat;

use crate::model::HoldingsReport;

/// One row per year and kind, in the order of `HOLDINGS_REPORT_COLUMNS`.
pub(crate) fn build_holdings_rows(report: &HoldingsReport) -> Vec<Vec<String>> {
    let triples = report.triples.to_string();
    let counted_at = format_counted_at(report);
    report
        .years
        .iter()
        .flat_map(|entry| entry.iter().map(|(kind, holdings)| (entry.year, kind, holdings)))
        .map(|(year, kind, holdings)| {
            vec![
                year.to_string(),
                kind.key().to_string(),
                holdings.new.to_string(),
                holdings.total.to_string(),
                triples.clone(),
                counted_at.clone(),
            ]
        })
        .collect()
}

pub(crate) fn format_counted_at(report: &HoldingsReport) -> String {
    report.counted_at.to_rfc3339_opts(SecondsFormat::Secs, true)
}
