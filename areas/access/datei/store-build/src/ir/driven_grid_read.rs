//! The writes of `ir/driven_grid_read`; its reads are `datei_store`'s.

pub use datei_store::ir::driven_grid_read::*;
use rusqlite::{params, Connection};

use super::{IrError, ViewId};

/// Recompute `driven_axis` from the view's `driven_column` rows.
///
/// The axis is the ordered union across every window: each window's
/// `@domains` in declaration order, with a column appended the first
/// time any window names it. Window order is `window_idx` — *not*
/// `window_id`, which is a free-form `@xml:id` whose text order need
/// not match declaration order (in the Bibles corpus `AMO.1` sorts
/// first but is window 518, so ordering by id would take a column's
/// "first appearance" from the wrong window).
///
/// **Call this after any write to `driven_column`.** That is the one
/// invariant this table has: `driven_axis` is derived state and nothing
/// recomputes it lazily — a reader finding it empty reports an empty
/// axis rather than rebuilding, because an unbuilt axis and a view
/// with no columns would otherwise be indistinguishable.
///
/// Deriving the axis per read
/// meant joining across every window — 5,580 rows to answer a
/// six-value question on the Bibles corpus, measured at 2.86 ms, once
/// per window painted.
pub fn rebuild_axis(conn: &Connection, view_id: ViewId) -> Result<(), IrError> {
    conn.execute("DELETE FROM driven_axis WHERE view_id = ?1", params![view_id.0])?;
    // One composite key, not two `MIN`s.
    //
    // `MIN(window_idx), MIN(sort_index)` looks equivalent and is not:
    // the two can come from *different* windows. Given window 0
    // `#wB #wA` and window 1 `#wA`, wA takes `MIN(window_idx) = 0` from
    // window 0 and `MIN(sort_index) = 0` from window 1, tying with wB
    // at `(0, 0)` — when wB plainly appears first. Ordering on a single
    // `MIN(window_idx, sort_index)` pair keeps both halves from the one
    // row that actually is the first sighting.
    //
    // `sort_index` is a position within one window's `@domains`, so
    // 1e6 is far above any real value and the product cannot collide
    // across windows.
    conn.execute(
        "INSERT INTO driven_axis (view_id, col_id, axis_index) \
         SELECT ?1, col_id, ROW_NUMBER() OVER (ORDER BY first_seen) - 1 \
         FROM ( \
             SELECT c.col_id AS col_id, \
                    MIN(w.window_idx * 1000000 + c.sort_index) AS first_seen \
             FROM driven_column c \
             JOIN driven_window w \
               ON w.view_id = c.view_id AND w.window_id = c.window_id \
             WHERE c.view_id = ?1 \
             GROUP BY c.col_id \
         )",
        params![view_id.0],
    )?;
    Ok(())
}
