//! The writes of `ir/search_index`; its reads are `datei_store`'s.

pub use datei_store::ir::search_index::*;

use crate::ir::lifecycle::IrDbLifecycle;

pub mod build;
pub mod status;

use rusqlite::Connection;

use super::db::IrDb;
use super::error::IrError;

/// Empty the index: every content table and the case indexes, then the FTS
/// index. `search_fts` is an external-content table and `search_case_fts`
/// and `search_norm_case_fts` contentless ones, so all are emptied with
/// their `delete-all` command and never with `DELETE FROM`.
pub fn clear(conn: &Connection) -> Result<(), IrError> {
    clear_content(conn)?;
    conn.execute_batch("INSERT INTO search_fts(search_fts) VALUES('delete-all');")?;
    Ok(())
}

/// [`clear`] in one lifecycle transaction.
pub fn discard(db: &mut IrDb) -> Result<(), IrError> {
    db.with_lifecycle_tx(|tx| clear(tx.conn()))
}

/// Empty every content table, `search_case_fts` and `search_norm_case_fts`,
/// leaving `search_fts` to its `rebuild` or `delete-all` command.
fn clear_content(conn: &Connection) -> Result<(), IrError> {
    conn.execute_batch(
        "INSERT INTO search_case_fts(search_case_fts) VALUES('delete-all');
         INSERT INTO search_norm_case_fts(search_norm_case_fts) VALUES('delete-all');
         DELETE FROM search_segments;
         DELETE FROM search_rows;
         DELETE FROM search_vocab;
         DELETE FROM search_norm_vocab;
         DELETE FROM search_ancestor_atoms;
         DELETE FROM search_ancestor_sets;
         DELETE FROM search_window_sets;
         DELETE FROM search_fst;
         DELETE FROM search_diagnostics;
         DELETE FROM search_index_meta;
         DELETE FROM search_index_inputs;",
    )?;
    Ok(())
}

pub use build::{build, build_with};
pub use status::{publish_dimension_problems, report};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn case_term_writes_ascii_capitals_as_tag_capitals() {
        assert_eq!(case_term("Ña Zz"), "Ña \u{E005A}z");
        assert!("AZ"
            .chars()
            .map(|c| case_term(&c.to_string()))
            .all(|t| { t.chars().all(is_tag_capital) }));
        assert!(!is_tag_capital('A'));
        assert!(!is_tag_capital('\u{E0061}'));
    }
}
