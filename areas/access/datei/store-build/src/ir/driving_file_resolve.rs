//! The writes of `ir/driving_file_resolve`; its reads are `datei_store`'s.

use std::collections::HashMap;

pub use datei_store::ir::driving_file_resolve::*;
use rusqlite::{params, Connection};

use super::error::IrError;
use super::types::ViewId;

/// Re-resolve every `driven_cell.pointer_text` of `view_id`'s driving
/// file against the current `nodes` snapshot, writing `node_id` and
/// `unresolved_reason` for each cell.
///
/// Idempotent and order-independent (see the module doc): every call
/// re-derives both columns from `pointer_text` alone, so it converges
/// on the same result no matter how many times it runs or in what
/// order relative to load. A view with no driving file loaded is a
/// no-op — `driven_cell` has no rows to update.
///
/// Runs as a single `UPDATE` per cell inside one implicit transaction
/// (SQLite's autocommit per-statement semantics; callers that need
/// this atomic with other writes run it inside their own
/// `with_lifecycle_tx`/savepoint, same as
/// [`crate::ir::driving_file::load`]).
#[allow(clippy::type_complexity)]
pub fn resolve(conn: &Connection, view_id: ViewId) -> Result<ResolveReport, IrError> {
    // Every cell this view's driving file declared, grouped by nothing
    // yet — file resolution below groups them by their pointer's file
    // part so each file's maps are built once.
    let cells: Vec<(String, String, i64, String)> = {
        let mut stmt = conn.prepare(
            "SELECT window_id, alignment_id, col_idx, pointer_text \
             FROM driven_cell WHERE view_id = ?1",
        )?;
        let rows = stmt.query_map(params![view_id.0], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
        rows.collect::<Result<Vec<_>, _>>()?
    };

    let mut report = ResolveReport::default();
    let mut file_cache: HashMap<String, Option<FileIndex>> = HashMap::new();

    // (window_id, alignment_id, col_idx) -> (node_id, unresolved_reason).
    // Collected before writing so the read (above) and the write
    // (below) don't interleave through the same borrowed statement.
    let mut updates: Vec<(String, String, i64, Option<i64>, Option<&'static str>)> = Vec::with_capacity(cells.len());

    for (window_id, alignment_id, col_idx, pointer_text) in cells {
        let outcome = resolve_one(conn, &pointer_text, &mut file_cache)?;
        match outcome {
            Outcome::Absent => {
                report.absent += 1;
                updates.push((window_id, alignment_id, col_idx, None, None));
            }
            Outcome::Resolved(node_id) => {
                report.resolved += 1;
                updates.push((window_id, alignment_id, col_idx, Some(node_id), None));
            }
            Outcome::Unresolved(reason) => {
                *report.unresolved_by_reason.entry(reason.as_str()).or_insert(0) += 1;
                updates.push((window_id, alignment_id, col_idx, None, Some(reason.as_str())));
            }
        }
    }

    // `AND (node_id IS NOT ?1 OR unresolved_reason IS NOT ?2)` makes an
    // unchanged cell a true no-op at the SQL layer (SQLite's `IS NOT`
    // is NULL-safe, unlike `<>`) — `execute`'s return value then tells
    // us whether this cell's resolution actually moved, without a
    // separate before/after read per cell.
    let mut update_stmt = conn.prepare(
        "UPDATE driven_cell SET node_id = ?1, unresolved_reason = ?2 \
         WHERE view_id = ?3 AND window_id = ?4 AND alignment_id = ?5 AND col_idx = ?6 \
         AND (node_id IS NOT ?1 OR unresolved_reason IS NOT ?2)",
    )?;
    for (window_id, alignment_id, col_idx, node_id, reason) in updates {
        let n = update_stmt.execute(params![node_id, reason, view_id.0, window_id, alignment_id, col_idx])?;
        if n > 0 {
            report.changed = true;
        }
    }

    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positional_xpath_parses() {
        assert_eq!(parse_positional_xpath("//l[20]"), Some(20));
        assert_eq!(parse_positional_xpath("//seg[1]"), Some(1));
    }

    #[test]
    fn non_positional_forms_are_rejected() {
        assert_eq!(parse_positional_xpath("//l[@n='20']"), None);
        assert_eq!(parse_positional_xpath("//l[last()]"), None);
        assert_eq!(parse_positional_xpath("/l[1]"), None);
        assert_eq!(parse_positional_xpath("//a/b[1]"), None);
        assert_eq!(parse_positional_xpath("//l[0]"), None);
        assert_eq!(parse_positional_xpath("//l[]"), None);
        assert_eq!(parse_positional_xpath("//l"), None);
    }
}
