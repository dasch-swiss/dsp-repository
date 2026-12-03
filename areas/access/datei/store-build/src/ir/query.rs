//! The writes of `ir/query`; its reads are `datei_store`'s.

pub use datei_store::ir::query::*;
use rusqlite::{params, Connection};

use super::error::IrError;
use super::types::ViewId;

/// Recompute `element_section_membership` for one view: wipe the view's
/// rows and rewrite them from [`compute_element_section_membership`].
/// Called by the derived-rebuild, so the table always matches the
/// bound files + `nodes`.
pub fn rebuild_element_section_membership_in_conn(conn: &Connection, view_id: ViewId) -> Result<(), IrError> {
    let map = compute_element_section_membership(conn, view_id)?;
    conn.execute("DELETE FROM element_section_membership WHERE view_id = ?1", params![view_id.0])?;
    let mut stmt = conn.prepare(
        "INSERT INTO element_section_membership \
             (view_id, element_name, in_text, in_header) \
         VALUES (?1, ?2, ?3, ?4)",
    )?;
    for (name, m) in &map {
        stmt.execute(params![view_id.0, name, m.in_text as i64, m.in_header as i64])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use tempfile::NamedTempFile;

    use super::*;
    use crate::ir::db::IrDb;

    /// Each query of the narrowed range read seeks its pinned index; none
    /// scans `nodes`.
    #[test]
    fn render_queries_seek_an_index() {
        let tmp = NamedTempFile::new().unwrap();
        let db = IrDb::open(tmp.path()).unwrap();
        let cases = [
            (LAST_LEAF_SQL.to_string(), "idx_nodes_source_doc_order"),
            (NODE_AT_SQL.clone(), "idx_nodes_source_doc_order"),
            (children_in_range_sql(3), "idx_nodes_parent_ord"),
            (COUNT_ELEMENTS_SQL.to_string(), "idx_nodes_source_doc_order"),
            (elements_with_xml_ids_sql(2, 3, 1), "idx_nodes_xmlid_per_file"),
            (nodes_in_doc_range_sql(3), "INTEGER PRIMARY KEY"),
            (highlight_matches_sql(3), "INTEGER PRIMARY KEY"),
        ];
        for (sql, index) in cases {
            let mut stmt = db.conn().prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
            let zeros = std::iter::repeat_n(0i64, stmt.parameter_count());
            let plan: Vec<String> = stmt
                .query_map(rusqlite::params_from_iter(zeros), |r| r.get::<_, String>(3))
                .unwrap()
                .map(Result::unwrap)
                .collect();
            assert!(
                plan.iter().any(|l| l.starts_with("SEARCH n") && l.contains(index)),
                "{sql}: {plan:?}"
            );
            assert!(!plan.iter().any(|l| l.starts_with("SCAN n")), "{sql}: {plan:?}");
            if index == "INTEGER PRIMARY KEY" {
                assert!(
                    !plan.iter().any(|l| l.contains("idx_nodes_source_doc_order")),
                    "{sql}: {plan:?}"
                );
            }
        }
    }
}
