//! Typed accessor over the `view_files` join table.
//!
//! # Wire format
//!
//! `view_files` is a join table between `views` and `source_files`,
//! keyed by `(view_id, source_file_id, kind)`. `kind` is one of
//! `'tei' | 'odd' | 'css'` (CHECK-constrained at the SQL layer);
//! `sort_index` controls the ordering of files of the same `kind`
//! within a single view (used by the `ViewSpec` materializer to
//! preserve operator-specified order).
//!
//! Foreign-key policy:
//!
//! - `view_id → views.id` is `ON DELETE CASCADE`. Bindings are owned by the view; deleting the view
//!   removes the bindings.
//! - `source_file_id → source_files.id` is `ON DELETE RESTRICT`. A bound source file cannot be
//!   removed out from under a live view — the file-delete handler must `unbind_file` (or
//!   [`assert_unbound`]) first.
//!
//! See `src/ir/schema.rs` for the DDL.

pub use datei_core::ir::view_files::*;
use rusqlite::{params, Connection, OptionalExtension};

use super::error::IrError;
use super::types::{SourceFileId, ViewId};

// ---------------------------------------------------------------
// Reads (plain `&Connection`)
// ---------------------------------------------------------------

/// List every binding for a view, sorted by `(kind, sort_index)`.
///
/// The materializer ([`crate::ir::view_spec::materialize`]) consumes
/// this list and partitions it into the per-kind vectors in
/// `ViewSpec`. Ordering is stable across runs: same `(kind, sort_index)`
/// always returns the same row order, with `source_file_id` breaking
/// ties for deterministic test output.
pub fn list_bindings(conn: &impl crate::Reads, view_id: ViewId) -> Result<Vec<ViewFileBinding>, IrError> {
    let conn = crate::handle::conn(conn);
    let mut stmt = conn.prepare(
        "SELECT source_file_id, kind, sort_index FROM view_files \
         WHERE view_id = ?1 \
         ORDER BY kind, sort_index, source_file_id",
    )?;
    let rows = stmt.query_map(params![view_id.0], |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, i32>(2)?))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (sf_id, kind_str, sort_index) = row?;
        let kind = ViewFileKind::from_sql(&kind_str)?;
        out.push(ViewFileBinding { source_file_id: SourceFileId(sf_id), kind, sort_index });
    }
    Ok(out)
}

/// Cascade-check helper for the file-delete handler.
///
/// Returns `Err(IrError::SourceFileBound)` if at least one view binds
/// the given `source_file_id`. Otherwise returns `Ok(())`. The
/// handler can then issue the actual `DELETE FROM source_files`
/// inside the same transaction.
///
/// Why not rely on the SQL `RESTRICT` alone? The bare FK error from
/// `rusqlite` is a generic constraint failure; surfacing this typed
/// variant lets the HTTP layer render a clean 409 with the
/// binding-count for the operator log instead of an opaque "FOREIGN
/// KEY constraint failed".
pub fn assert_unbound(conn: &Connection, source_file_id: SourceFileId) -> Result<(), IrError> {
    let n: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM view_files WHERE source_file_id = ?1",
            params![source_file_id.0],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(0);
    if n > 0 {
        Err(IrError::SourceFileBound { source_file_id: source_file_id.0, binding_count: n })
    } else {
        Ok(())
    }
}

/// Return the `view_id`s of every view that binds `filename` (via a
/// row in `view_files` whose `source_file` has the given
/// `original_path`).
///
/// Used by the file-upload and file-delete lifecycle hooks to
/// determine which views' `cache_generation` must be bumped after a
/// source file changes. `view_files` is the single source of truth for
/// view↔file bindings.
///
/// Returns an empty Vec if no view binds the file (e.g. the file is
/// uploaded but not yet wired into any view, or no `source_files`
/// row exists). The result is sorted by `view_id` for determinism.
pub fn view_ids_bound_to_filename(conn: &Connection, filename: &str) -> Result<Vec<i64>, IrError> {
    let mut stmt = conn.prepare(
        "SELECT DISTINCT vf.view_id \
         FROM view_files vf \
         INNER JOIN source_files sf ON vf.source_file_id = sf.id \
         WHERE sf.original_path = ?1 \
         ORDER BY vf.view_id",
    )?;
    let rows = stmt.query_map(params![filename], |r| r.get::<_, i64>(0))?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

/// Every view binding any of `files` as TEI, by view id.
pub fn views_bound_to_files(conn: &impl crate::Reads, files: &[SourceFileId]) -> Result<Vec<BoundView>, IrError> {
    let conn = crate::handle::conn(conn);
    let mut out: std::collections::BTreeMap<i64, BoundView> = Default::default();
    for batch in files.chunks(super::query::IN_CLAUSE_CHUNK) {
        let sql = format!(
            "SELECT DISTINCT v.id, v.name, v.label FROM views v \
             JOIN view_files vf ON vf.view_id = v.id \
             WHERE vf.kind = 'tei' AND vf.source_file_id IN ({})",
            super::query::name_placeholders(batch.len())
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(batch.iter().map(|f| f.0)), |r| {
            Ok(BoundView {
                view_id: ViewId(r.get(0)?),
                slug: r.get(1)?,
                label: r.get(2)?,
            })
        })?;
        for row in rows {
            let view = row?;
            out.insert(view.view_id.0, view);
        }
    }
    Ok(out.into_values().collect())
}
