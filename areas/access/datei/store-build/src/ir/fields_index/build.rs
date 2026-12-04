//! The writes of `ir/fields_index/build`; its reads are `datei_store`'s.

pub use datei_store::ir::fields_index::build::*;
use rusqlite::{params, Connection, ErrorCode};

use super::extract::{cap_problems, extract_view};
use super::{clear, field_views, fingerprint};
use crate::ir::cancel::Cancel;
use crate::ir::db::IrDb;
use crate::ir::error::IrError;
use crate::ir::lifecycle::IrDbLifecycle;

/// Build the project's field values, replacing the previous ones, in one
/// `BEGIN IMMEDIATE` transaction: a failure keeps the previous values.
/// `progress` is told the name of each view as its build starts.
///
/// Refused before anything is written: a bound file without a
/// `content_hash` ([`IrError::FieldsSourceNotLoaded`]); another writer
/// holding the project is [`IrError::FieldsBusy`]. Values that do not parse
/// are left out and reported, never an error.
pub fn build(db: &mut IrDb, progress: impl FnMut(&str)) -> Result<BuildReport, IrError> {
    build_with(db, progress, Cancel::NEVER)
}

/// [`build`], asking `cancel` before each view and between its rows; a cancel is
/// [`IrError::BuildCancelled`].
pub fn build_with(db: &mut IrDb, mut progress: impl FnMut(&str), cancel: Cancel<'_>) -> Result<BuildReport, IrError> {
    // Set once `BEGIN IMMEDIATE` succeeded: only a busy error before it is the lock.
    let mut began = false;
    let result = db.with_lifecycle_tx(|tx| {
        began = true;
        build_in_tx(tx.conn(), &mut progress, cancel)
    });
    match result {
        Err(IrError::Sqlite(rusqlite::Error::SqliteFailure(e, _))) if !began && e.code == ErrorCode::DatabaseBusy => {
            Err(IrError::FieldsBusy)
        }
        other => other,
    }
}

fn build_in_tx(conn: &Connection, progress: &mut impl FnMut(&str), cancel: Cancel<'_>) -> Result<BuildReport, IrError> {
    let views = field_views(conn)?;
    let fingerprint = fingerprint(conn)?;
    clear(conn)?;

    let mut insert = conn.prepare(
        "INSERT INTO field_values (view_id, root_node_id, field_id, seq, value, num_lo, num_hi) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )?;
    let mut rows = 0;
    let mut problems = Vec::new();
    for view in &views {
        cancel.check()?;
        progress(&view.name);
        let (view_rows, view_problems) = extract_view(conn, view.id, &view.fields)?;
        for (n, row) in view_rows.iter().enumerate() {
            cancel.check_row(n)?;
            insert.execute(params![
                row.view_id.0,
                row.root_node_id.0,
                row.field_id,
                row.seq,
                row.value,
                row.num_lo,
                row.num_hi,
            ])?;
        }
        rows += view_rows.len() as u64;
        problems.extend(view_problems);
    }

    conn.execute(
        "INSERT INTO field_meta (id, fingerprint, built_at) \
         VALUES (1, ?1, strftime('%Y-%m-%dT%H:%M:%fZ','now'))",
        params![fingerprint.overall],
    )?;
    let mut insert_input = conn.prepare("INSERT INTO field_inputs (part, digest) VALUES (?1, ?2)")?;
    for (part, digest) in &fingerprint.parts {
        insert_input.execute(params![part.name(), digest])?;
    }

    let (problems, more_problems) = cap_problems(problems);
    Ok(BuildReport { views: views.len(), rows, problems, more_problems })
}
