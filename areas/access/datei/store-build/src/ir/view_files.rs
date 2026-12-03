//! The writes of `ir/view_files`; its reads are `datei_store`'s.

pub use datei_store::ir::view_files::*;
use rusqlite::params;

use super::error::IrError;
use super::types::{SourceFileId, ViewId};
use super::LifecycleTx;

// ---------------------------------------------------------------
// Mutators (require a LifecycleTx)
// ---------------------------------------------------------------

/// Bind a source file to a view under the given `kind`.
///
/// Upsert: a re-bind of the same `(view_id, source_file_id, kind)`
/// triple updates the `sort_index`. New row inserts default to the
/// supplied `sort_index`.
///
/// FK errors (e.g. `view_id` does not exist, `source_file_id` does
/// not exist) surface as [`IrError::Sqlite`] from the underlying
/// constraint violation; callers should not normally hit these
/// because the lifecycle handler creates the view and registers the
/// file in the same outer transaction.
pub fn bind_file(
    tx: &mut LifecycleTx<'_>,
    view_id: ViewId,
    source_file_id: SourceFileId,
    kind: ViewFileKind,
    sort_index: i32,
) -> Result<(), IrError> {
    tx.conn_mut().execute(
        "INSERT INTO view_files (view_id, source_file_id, kind, sort_index) \
         VALUES (?1, ?2, ?3, ?4) \
         ON CONFLICT (view_id, source_file_id, kind) \
         DO UPDATE SET sort_index = excluded.sort_index",
        params![view_id.0, source_file_id.0, kind.as_sql(), sort_index],
    )?;
    Ok(())
}

/// Unbind a source file from a view.
///
/// Returns `Ok(true)` if a row was removed, `Ok(false)` if no row
/// matched (i.e. the binding did not exist). Idempotent — re-calling
/// after the row is gone is a successful no-op.
pub fn unbind_file(
    tx: &mut LifecycleTx<'_>,
    view_id: ViewId,
    source_file_id: SourceFileId,
    kind: ViewFileKind,
) -> Result<bool, IrError> {
    let n = tx.conn_mut().execute(
        "DELETE FROM view_files \
         WHERE view_id = ?1 AND source_file_id = ?2 AND kind = ?3",
        params![view_id.0, source_file_id.0, kind.as_sql()],
    )?;
    Ok(n > 0)
}

// ---------------------------------------------------------------
// Tests
// ---------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn view_file_kind_round_trip_via_sql() {
        for k in [ViewFileKind::Tei, ViewFileKind::Odd, ViewFileKind::Css] {
            let s = k.as_sql();
            assert_eq!(ViewFileKind::from_sql(s).unwrap(), k);
        }
    }

    #[test]
    fn view_file_kind_unknown_string_is_error() {
        let err = ViewFileKind::from_sql("xml").unwrap_err();
        assert!(matches!(err, crate::ir::CoreError::InvalidConfig(_)));
    }
}
