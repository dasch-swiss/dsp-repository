//! The writes of `ir/output`; its reads are `datei_store`'s.

pub use datei_store::ir::output::*;
use rusqlite::{params, Connection};

use super::error::IrError;

/// Upsert an asset row keyed on `name`.
///
/// Uses the explicit `ON CONFLICT … DO UPDATE` form; `INSERT OR
/// REPLACE` is forbidden because it silently bypasses CHECK
/// constraints and re-fires `BEFORE INSERT` triggers (there are none
/// on this table today, but the table-shape rule still holds —
/// `INSERT OR REPLACE` semantics differ from `UPSERT`).
///
/// `updated_at` is **never bound** from Rust: the SQL clause uses
/// `datetime('now')` so every writable handle and every reader agree on the wall clock
/// (SQLite UTC), with no risk of per-process drift.
///
/// `view_id` is `Option<i64>` rather than `Option<ViewId>` so this
/// helper can be called from lifecycle code that already has the
/// raw rowid in hand (`ensure_view_in_conn` returns
/// `ViewId(rowid)`).
pub fn upsert_output_asset_in_conn(
    conn: &Connection,
    name: &str,
    view_id: Option<i64>,
    bytes: &[u8],
    content_type: &str,
) -> Result<(), IrError> {
    let etag = compute_etag(bytes);
    conn.execute(
        "INSERT INTO output_assets(name, view_id, bytes, content_type, etag, updated_at) \
         VALUES(?1, ?2, ?3, ?4, ?5, datetime('now')) \
         ON CONFLICT(name) DO UPDATE SET \
             view_id      = excluded.view_id, \
             bytes        = excluded.bytes, \
             content_type = excluded.content_type, \
             etag         = excluded.etag, \
             updated_at   = datetime('now')",
        params![name, view_id, bytes, content_type, etag],
    )?;
    Ok(())
}
