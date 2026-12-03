//! The writes of `ir/unit_transfer`; its reads are `datei_store`'s.

use std::collections::HashSet;

pub use datei_store::ir::unit_transfer::*;
use rusqlite::{params, Connection, OptionalExtension};

use super::view_config::{resolve_display_unit_kind, DisplayUnitKind};
use super::{IrError, ViewId};

/// Write `lines` onto `view_id`'s unit store, resolving each identity
/// to the row that currently holds it.
///
/// Dispatches on the view's kind, like [`dump`]. A row whose identity
/// resolves to nothing is counted in
/// [`ImportReport::unresolved`] and skipped — the expected outcome for
/// a chunk whose durable id the last reload dropped.
pub fn import(conn: &Connection, view_id: ViewId, lines: &[UnitLine]) -> Result<ImportReport, IrError> {
    let mut report = ImportReport::default();
    match resolve_display_unit_kind(conn, view_id)? {
        DisplayUnitKind::FileDriven => {
            // Writing here would put label and order into `driven_window`,
            // which the next `load` overwrites from the artefact — the
            // operator's edit would report success and then vanish. The
            // driving file is where these belong.
            return Err(IrError::InvalidConfig(
                "this view's units come from its driving file, which declares \
                 their order and labels; regenerate the driving file to change them"
                    .to_string(),
            ));
        }
        DisplayUnitKind::FileBased => {
            // The chunk roots this view currently has, so an identity
            // resolving to a node that is not a chunk root here counts
            // as unresolved rather than writing an orphan row the
            // materialiser would prune.
            let roots: HashSet<i64> = {
                let mut stmt = conn.prepare("SELECT root_node_id FROM route_map WHERE view_id = ?1")?;
                let rows = stmt.query_map(params![view_id.0], |r| r.get::<_, i64>(0))?;
                rows.collect::<Result<_, _>>()?
            };
            let mut by_durable_id = conn.prepare_cached("SELECT id FROM nodes WHERE durable_id = ?1")?;
            for l in lines {
                let node: Option<i64> = by_durable_id.query_row(params![l.identity], |r| r.get(0)).optional()?;
                let Some(node_id) = node.filter(|id| roots.contains(id)) else {
                    report.unresolved += 1;
                    continue;
                };
                let node_id = super::NodeId(node_id);
                super::chunk_labels::upsert_label(conn, view_id, node_id, &l.label)?;
                super::chunk_orders::upsert_order(conn, view_id, node_id, l.order_index)?;
                report.applied += 1;
            }
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(identity: &str, order_index: i64, label: &str) -> UnitLine {
        UnitLine { identity: identity.into(), order_index, label: label.into() }
    }

    #[test]
    fn round_trips_through_the_format() {
        let lines = vec![line("GEN.1", 0, "Genesis, chapter 1"), line("GEN.2", 1, "")];
        let text = to_tsv(&lines);
        assert_eq!(from_tsv(&text).expect("parse"), lines);
    }

    #[test]
    fn the_header_names_the_identity_the_file_carries() {
        let l = vec![line("x", 0, "y")];
        assert!(to_tsv(&l).starts_with("# durable_id\t"));
    }

    #[test]
    fn comments_blank_lines_and_crlf_are_skipped_or_trimmed() {
        let text = "# a header\n\n  \nk\t3\tlabel here\r\n# trailing note\n";
        assert_eq!(from_tsv(text).expect("parse"), vec![line("k", 3, "label here")]);
    }

    /// The label takes the rest of the line, so an interior tab is part
    /// of it rather than starting a fourth column.
    #[test]
    fn a_label_may_contain_tabs_and_spaces() {
        let parsed = from_tsv("k\t0\ttwo\twords\n").expect("parse");
        assert_eq!(parsed, vec![line("k", 0, "two\twords")]);
    }

    /// Negative and large values pass through: `order_index` is written
    /// as given, and nothing here renumbers.
    #[test]
    fn order_index_is_taken_verbatim() {
        let parsed = from_tsv("a\t-5\tone\nb\t9001\ttwo\n").expect("parse");
        assert_eq!(parsed, vec![line("a", -5, "one"), line("b", 9001, "two")]);
    }

    #[test]
    fn a_malformed_line_refuses_the_whole_file() {
        for bad in ["only-two\tcolumns\n", "k\tnot-a-number\tlabel\n", "\t0\tlabel\n"] {
            let err = from_tsv(bad).expect_err("must refuse");
            assert!(err.to_string().contains("line 1"), "the error names the offending line: {err}");
        }
    }

    /// The line number counts input lines, so it points at the row the
    /// operator has to fix — not at the row's index among parsed ones.
    #[test]
    fn the_reported_line_number_counts_skipped_lines_too() {
        let err = from_tsv("# header\ngood\t0\tlabel\nbad\tx\tlabel\n").expect_err("must refuse");
        assert!(err.to_string().contains("line 3"), "got: {err}");
    }
}
