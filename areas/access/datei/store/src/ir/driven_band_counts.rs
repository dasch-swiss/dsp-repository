//! How many alignments each band definition's guard matches.
//!
//! A count is a **reading of the currently loaded driving file**, not a
//! property of the band. Re-loading a regenerated file changes every
//! number without any band changing, which is why this is computed on
//! demand and returned with the `content_hash` it was read against —
//! never stored on the definition, never cached across a load.
//!
//! # Why on demand rather than on tab load
//!
//! Counting is per-alignment evaluation of every guard: no index can
//! serve it, because a guard is an arbitrary expression. Measured on
//! the Bibles corpus (930 windows, 23,168 alignments, 139,008 cells):
//!
//! ```text
//! five type-only guards            101 ms   (was 221)
//! five guards, one calling colName 343 ms   (was 466)
//! ```
//!
//! Most of the original cost was not the query work (3.7 ms for the
//! alignments, 102.6 ms for the column join) but setting up each
//! evaluation. Two changes in
//! [`dt_condition`](crate::processing::dt_condition) removed it: the
//! six context-free functions moved to a process-wide root context
//! instead of being registered per firing, and `DtGridBindings` now
//! caches its bound `alignment` and `window` maps, so the N guards of
//! one alignment share one conversion rather than doing N.
//!
//! ~100 ms is affordable when an operator asks for a reading and still
//! not affordable on every tab load, so the surface renders an em dash
//! until asked. The floor is the evaluation itself: ~12 ms per 100,000
//! `Program::execute` calls, against ~120 ms for everything around
//! them before this work.
//!
//! # The two data shapes
//!
//! Most guards select on `alignment.type` (or the routing ids), which
//! needs only the alignment rows — **3.7 ms** for the whole corpus. A
//! guard calling `colName(…)` / `colId(…)` additionally needs what each
//! column of each alignment *holds*, which is a join across every cell:
//! **102.6 ms**. So the expensive half is loaded only when some guard
//! actually asks for it, and a view whose guards are all type-based
//! never pays for it.

use std::collections::HashMap;

use rusqlite::{params, Connection};

use super::{IrError, ViewId};
use crate::processing::dt_condition::{compile, DtConditionEnv, DtGridBindings, DtNodeBindings};

/// One band's reading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BandCount {
    /// Position of the band in the view's definition, which is how the
    /// authoring surface addresses it.
    pub band_index: usize,
    /// Alignments whose guard matched.
    pub matched: i64,
}

/// What [`count_matches`] read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchReading {
    pub counts: Vec<BandCount>,
    /// Alignments the file declares — the denominator every count is
    /// out of.
    pub alignments: i64,
    /// Alignments no guard matched. These paint nothing at all, which
    /// is the failure most likely to reach publication unnoticed.
    pub unmatched: i64,
    /// Alignments more than one guard matched. Legitimate — a label
    /// band above a text band — but worth seeing, because it is also
    /// what a too-broad guard looks like.
    pub multiply_matched: i64,
    /// The driving file generation these numbers describe.
    pub content_hash: String,
}

/// Whether any guard needs the per-column data.
///
/// A source-text test rather than an AST walk: `colName` and `colId`
/// are the only names they can be — the condition language has no
/// user-defined functions and no string interpolation, so the
/// substring cannot appear in a guard that does not call them. A false
/// positive costs one extra query; a false negative is impossible,
/// which is the direction that matters.
fn needs_column_data(guards: &[String]) -> bool {
    guards.iter().any(|g| g.contains("colName") || g.contains("colId"))
}

/// Evaluate every band's guard against every declared alignment.
///
/// `None` when no driving file is loaded — there is nothing to count
/// against, which is a different state from "counted zero".
#[allow(clippy::type_complexity)]
pub fn count_matches(conn: &Connection, view_id: ViewId) -> Result<Option<MatchReading>, IrError> {
    let Some(registry) = super::driving_file::get_registry(conn, view_id)? else {
        return Ok(None);
    };
    let def = super::driven_grid::definition_or_default(conn, view_id)?;

    let guards: Vec<String> = def.bands.iter().map(|b| b.guard.clone()).collect();
    let compiled: Vec<_> = guards.iter().map(|g| compile(g)).collect();

    // The cheap half: one row per alignment.
    let mut stmt = conn.prepare(
        "SELECT window_id, alignment_idx, alignment_id, kind, type \
         FROM driven_alignment WHERE view_id = ?1 \
         ORDER BY window_id, alignment_idx",
    )?;
    let alignments: Vec<(String, i64, String, String, Option<String>)> = stmt
        .query_map(params![view_id.0], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;

    // The expensive half, only if some guard asks for it: what each
    // column of each alignment holds, keyed by (window, alignment).
    let columns_by_alignment = if needs_column_data(&guards) {
        column_data(conn, view_id)?
    } else {
        HashMap::new()
    };

    let columns_by_alignment: HashMap<(&str, i64), &Vec<(String, Option<DtNodeBindings>)>> =
        columns_by_alignment.iter().map(|((w, a), v)| ((w.as_str(), *a), v)).collect();

    let env = DtConditionEnv {
        chunk_index: None,
        file_name: None,
        params: std::sync::Arc::new(HashMap::new()),
    };

    let mut counts = vec![0i64; def.bands.len()];
    let mut unmatched = 0i64;
    let mut multiply_matched = 0i64;
    let empty: Vec<(String, Option<DtNodeBindings>)> = Vec::new();

    for (window_id, alignment_idx, alignment_id, alignment_kind, alignment_type) in &alignments {
        // Borrowed lookup: cloning the window id per alignment just to
        // build a key allocated 23,168 strings for nothing.
        let columns = columns_by_alignment
            .get(&(window_id.as_str(), *alignment_idx))
            .copied()
            .unwrap_or(&empty);
        // Constructed per alignment, never mutated in place.
        //
        // `DtGridBindings` caches the bound `alignment` and `window`
        // maps on first evaluation — that is what makes the N guards
        // below share one conversion instead of N. Reusing one struct
        // and overwriting its fields would leave that cache describing
        // the *previous* alignment, and every guard after the first
        // would be evaluated against the wrong values. The cache is
        // exactly what makes construction cheap, so there is nothing
        // left to win by reusing the struct.
        let grid = DtGridBindings {
            // A guard spans every column, so there is no one column to
            // name — the same reason the printer leaves it unbound.
            column: None,
            alignment_id: Some(alignment_id.clone()),
            alignment_index: *alignment_idx,
            window_id: window_id.clone(),
            alignment_type: alignment_type.clone(),
            alignment_kind: alignment_kind.clone(),
            columns: columns.clone(),
            ..Default::default()
        };

        let mut fired = 0;
        for (i, guard) in compiled.iter().enumerate() {
            if guard.eval_in_grid(&env, None, Some(&grid)) {
                counts[i] += 1;
                fired += 1;
            }
        }
        if fired == 0 {
            unmatched += 1;
        } else if fired > 1 {
            multiply_matched += 1;
        }
    }

    Ok(Some(MatchReading {
        counts: counts
            .into_iter()
            .enumerate()
            .map(|(band_index, matched)| BandCount { band_index, matched })
            .collect(),
        alignments: alignments.len() as i64,
        unmatched,
        multiply_matched,
        content_hash: registry.content_hash,
    }))
}

/// What each column of each alignment holds — the `colName(…)` /
/// `colId(…)` source.
///
/// Only `name` and `id` are read: those are the two things the
/// functions answer. The attribute map `attr(…)` would need is
/// deliberately not loaded, because `attr(…)` is unbound in a band
/// guard anyway (there is no single node to read attributes from).
#[allow(clippy::type_complexity)]
fn column_data(
    conn: &Connection,
    view_id: ViewId,
) -> Result<HashMap<(String, i64), Vec<(String, Option<DtNodeBindings>)>>, IrError> {
    let mut stmt = conn.prepare(
        "SELECT c.window_id, c.alignment_idx, col.col_id, \
                n.element_name, n.xml_id, n.durable_id \
         FROM driven_cell c \
         JOIN driven_column col \
           ON col.view_id = c.view_id \
          AND col.window_id = c.window_id \
          AND col.sort_index = c.col_idx \
         LEFT JOIN nodes n ON n.id = c.node_id \
         WHERE c.view_id = ?1 \
         ORDER BY c.window_id, c.alignment_idx, c.col_idx",
    )?;
    let rows = stmt.query_map(params![view_id.0], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, Option<String>>(3)?,
            r.get::<_, Option<String>>(4)?,
            r.get::<_, Option<String>>(5)?,
        ))
    })?;

    let mut out: HashMap<(String, i64), Vec<(String, Option<DtNodeBindings>)>> = HashMap::new();
    for row in rows {
        let (window_id, alignment_idx, col_id, element_name, xml_id, durable_id) = row?;
        // An unresolved pointer has no node. Bound as `None` rather
        // than as an empty name: `colName("w")` then answers `""`,
        // which is what "this witness has nothing here" means.
        let bindings = element_name.map(|name| DtNodeBindings {
            name,
            id: xml_id.unwrap_or_default(),
            durable_id,
            relations: Default::default(),
            attrs: std::sync::Arc::new(HashMap::new()),
            milestones: std::sync::Arc::new(HashMap::new()),
            images: Default::default(),
        });
        out.entry((window_id, alignment_idx)).or_default().push((col_id, bindings));
    }
    Ok(out)
}
