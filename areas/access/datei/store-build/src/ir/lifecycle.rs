//! Lifecycle-hook transaction discipline.
//!
//! Every lifecycle hook (view-create, file-upload, file-delete,
//! pointer-config change, project-delete) runs under one outer
//! `BEGIN IMMEDIATE` transaction with one `SAVEPOINT` per file.
//! Per-file failure rolls back the savepoint; the outer transaction
//! commits on success or rolls back on per-hook policy violation.
//!
//! `IrDb::with_lifecycle_tx` is the canonical entry point. Callers pass
//! a closure that drives the per-hook work via the supplied
//! [`LifecycleTx`] handle. The handle is the only legal way to take a
//! per-file savepoint inside this transaction, so the savepoint /
//! release / rollback discipline is structural rather than convention.
//!
//! # Why `BEGIN IMMEDIATE` and not `BEGIN DEFERRED`
//!
//! In WAL mode with concurrent readers, `BEGIN DEFERRED` upgrades to a
//! write transaction lazily — the first write statement attempts the
//! upgrade, and if another connection has the write lock the upgrade
//! fails with `SQLITE_BUSY` mid-transaction. `BEGIN IMMEDIATE` takes
//! the write lock at the start, so the busy condition surfaces before
//! any work is done and the per-project [`tokio::sync::Mutex`] in
//! `crate::web::lifecycle` can serialise hooks correctly.

use rusqlite::{params, Connection};

use super::db::IrDb;
use super::error::IrError;
use super::types::ViewId;

/// Handle passed to the closure inside [`IrDb::with_lifecycle_tx`].
///
/// Wraps a `&mut Connection` that has an open `BEGIN IMMEDIATE`
/// transaction. Use [`LifecycleTx::with_savepoint`] to scope per-file
/// work; the savepoint is released on `Ok(_)` and rolled back on
/// `Err(_)` automatically.
///
/// Direct access to the underlying connection is via
/// [`LifecycleTx::conn`] / [`LifecycleTx::conn_mut`] for callers that
/// need to issue statements outside a savepoint (e.g. bumping
/// `views.cache_generation` once per invocation).
pub struct LifecycleTx<'conn> {
    conn: &'conn mut Connection,
    /// Monotonic counter used to generate distinct savepoint names
    /// (`SAVEPOINT file_<n>`) within a single transaction. The
    /// counter is bumped on every `with_savepoint` call regardless
    /// of outcome so a rolled-back savepoint name is never reused
    /// (SQLite allows reuse, but distinct names make logs and traces
    /// readable).
    next_savepoint_id: u32,
}

impl<'conn> LifecycleTx<'conn> {
    /// Borrow the connection for read-only or non-savepoint statements.
    /// Statements run inside the outer `BEGIN IMMEDIATE` transaction.
    pub fn conn(&self) -> &Connection {
        self.conn
    }

    /// Mutable borrow of the connection.
    pub fn conn_mut(&mut self) -> &mut Connection {
        self.conn
    }

    /// Increment `views.cache_generation` for `view_id` inside the
    /// current outer transaction. Atomic with whichever route-map
    /// mutation just committed in the same transaction — readers
    /// re-read this counter per request and rebuild their cached
    /// `(view_id, RouteChunk)` map on mismatch.
    ///
    /// Returns `IrError::Invariant` if the view does not exist (the
    /// outer transaction will roll back, since the caller's hook
    /// closure should propagate this error). Bumping a non-existent
    /// view is a programming error, not a recoverable condition.
    pub fn bump_view_cache_generation(&mut self, view_id: ViewId) -> Result<(), IrError> {
        let updated = self.conn.execute(
            "UPDATE views SET cache_generation = cache_generation + 1 WHERE id = ?1",
            params![view_id.0],
        )?;
        if updated == 0 {
            return Err(IrError::Invariant("bump_view_cache_generation: view id not found"));
        }
        Ok(())
    }

    /// Bump the counter for many views at once.
    ///
    /// Used by pointer-config-change (project-scoped) and any future
    /// hook that fans out across all views in the project. Empty input
    /// is a no-op (does not error). Issues a single SQL statement with
    /// an `IN (...)` list bound as parameters.
    pub fn bump_view_cache_generations(&mut self, view_ids: &[ViewId]) -> Result<(), IrError> {
        if view_ids.is_empty() {
            return Ok(());
        }
        let placeholders = std::iter::repeat_n("?", view_ids.len()).collect::<Vec<_>>().join(",");
        let sql = format!(
            "UPDATE views SET cache_generation = cache_generation + 1 WHERE id IN ({})",
            placeholders
        );
        let raw_ids: Vec<i64> = view_ids.iter().map(|v| v.0).collect();
        let updated = self.conn.execute(&sql, rusqlite::params_from_iter(raw_ids.iter()))?;
        // Mismatch means at least one id was unknown — same invariant
        // violation as the single-view variant, all-or-nothing.
        if updated != view_ids.len() {
            return Err(IrError::Invariant(
                "bump_view_cache_generations: at least one view id not found",
            ));
        }
        Ok(())
    }

    /// Run `f` inside a `SAVEPOINT`. If `f` returns `Ok(_)`, the
    /// savepoint is released; on `Err(_)`, it is rolled back to and
    /// released. The outer transaction is unaffected — callers can
    /// continue with the next file.
    ///
    /// `label` is used to generate the savepoint name (`sp_{n}_{label}`,
    /// sanitised). The numeric counter guarantees uniqueness within
    /// the transaction; the label is for human readability.
    ///
    /// Errors from SQLite during savepoint creation/release/rollback
    /// surface as `IrError::Sqlite`. A rollback failure after `f`
    /// already errored produces the original `f` error (rollback
    /// failures are logged via `tracing::error!`).
    pub fn with_savepoint<F, R>(&mut self, label: &str, f: F) -> Result<R, IrError>
    where
        F: FnOnce(&mut Connection) -> Result<R, IrError>,
    {
        let id = self.next_savepoint_id;
        self.next_savepoint_id = self.next_savepoint_id.wrapping_add(1);
        let name = sanitise_savepoint_name(id, label);

        // SAVEPOINT statement uses a bare identifier — no parameter
        // binding for SQL keywords/identifiers. `sanitise_savepoint_name`
        // restricts to `[A-Za-z0-9_]` so this is safe.
        self.conn.execute(&format!("SAVEPOINT {name}"), []).map_err(IrError::Sqlite)?;

        match f(self.conn) {
            Ok(value) => {
                self.conn
                    .execute(&format!("RELEASE SAVEPOINT {name}"), [])
                    .map_err(IrError::Sqlite)?;
                Ok(value)
            }
            Err(work_err) => {
                if let Err(rollback_err) = self.conn.execute(&format!("ROLLBACK TO SAVEPOINT {name}"), []) {
                    tracing::error!(
                        savepoint = %name,
                        error = %rollback_err,
                        "ROLLBACK TO SAVEPOINT failed; outer transaction will be rolled back"
                    );
                    return Err(work_err);
                }
                if let Err(release_err) = self.conn.execute(&format!("RELEASE SAVEPOINT {name}"), []) {
                    tracing::error!(
                        savepoint = %name,
                        error = %release_err,
                        "RELEASE after rollback failed; outer transaction will be rolled back"
                    );
                }
                Err(work_err)
            }
        }
    }
}

/// Build a savepoint name from an id + label.
///
/// SQLite identifiers in `SAVEPOINT` statements are not bind-able as
/// parameters, so the name is interpolated. To keep this safe, restrict
/// the character set to `[A-Za-z0-9_]`: any other byte is replaced with
/// `_`. Length is capped at 32 chars after the numeric prefix.
fn sanitise_savepoint_name(id: u32, label: &str) -> String {
    let mut out = String::with_capacity(label.len() + 8);
    out.push_str(&format!("sp_{id}_"));
    let mut written = 0;
    for ch in label.chars() {
        if written >= 32 {
            break;
        }
        if ch.is_ascii_alphanumeric() || ch == '_' {
            out.push(ch);
        } else {
            out.push('_');
        }
        written += 1;
    }
    if written == 0 {
        out.push_str("anon");
    }
    out
}

/// The writes of this module over [`IrDb`].
pub trait IrDbLifecycle {
    /// Run `f` inside an outer `BEGIN IMMEDIATE` transaction.
    ///
    /// On `Ok(_)`, the transaction commits; on `Err(_)`, it rolls back.
    /// `f` receives a [`LifecycleTx`] handle scoped to the transaction;
    /// per-file work goes through [`LifecycleTx::with_savepoint`].
    ///
    /// The caller is responsible for serialising hooks against the
    /// same project — typically by holding the per-project
    /// `tokio::sync::Mutex` from `AppState::lifecycle_lock_for`. With
    /// the lock in hand, `BEGIN IMMEDIATE` succeeds immediately because
    /// no other writer competes for the SQLite write lock.
    ///
    /// # Failure modes
    ///
    /// - `BEGIN IMMEDIATE` can fail with `SQLITE_BUSY` if another connection holds the write lock
    ///   without going through the project mutex. The canonical PRAGMA `busy_timeout = 5000` from
    ///   `IrDb::open` retries for 5 seconds before surfacing the error; this is a defence-in-depth
    ///   against concurrency regressions, not a substitute for the project mutex.
    /// - On commit failure, the transaction is left rolled back; the error is returned.
    /// - On rollback failure after a closure error, the closure error is returned and the rollback
    ///   failure is logged via `tracing::error!`.
    fn with_lifecycle_tx<F, R>(&mut self, f: F) -> Result<R, IrError>
    where
        F: FnOnce(&mut LifecycleTx<'_>) -> Result<R, IrError>;
}

impl IrDbLifecycle for IrDb {
    /// Run `f` inside an outer `BEGIN IMMEDIATE` transaction.
    ///
    /// On `Ok(_)`, the transaction commits; on `Err(_)`, it rolls back.
    /// `f` receives a [`LifecycleTx`] handle scoped to the transaction;
    /// per-file work goes through [`LifecycleTx::with_savepoint`].
    ///
    /// The caller is responsible for serialising hooks against the
    /// same project — typically by holding the per-project
    /// `tokio::sync::Mutex` from `AppState::lifecycle_lock_for`. With
    /// the lock in hand, `BEGIN IMMEDIATE` succeeds immediately because
    /// no other writer competes for the SQLite write lock.
    ///
    /// # Failure modes
    ///
    /// - `BEGIN IMMEDIATE` can fail with `SQLITE_BUSY` if another connection holds the write lock
    ///   without going through the project mutex. The canonical PRAGMA `busy_timeout = 5000` from
    ///   `IrDb::open` retries for 5 seconds before surfacing the error; this is a defence-in-depth
    ///   against concurrency regressions, not a substitute for the project mutex.
    /// - On commit failure, the transaction is left rolled back; the error is returned.
    /// - On rollback failure after a closure error, the closure error is returned and the rollback
    ///   failure is logged via `tracing::error!`.
    fn with_lifecycle_tx<F, R>(&mut self, f: F) -> Result<R, IrError>
    where
        F: FnOnce(&mut LifecycleTx<'_>) -> Result<R, IrError>,
    {
        let conn = self.conn_mut();

        // BEGIN IMMEDIATE — see module doc for rationale. Using
        // `execute` here (not `conn.transaction()`) because rusqlite's
        // default `transaction()` issues BEGIN DEFERRED.
        conn.execute("BEGIN IMMEDIATE", []).map_err(IrError::Sqlite)?;

        let mut tx = LifecycleTx { conn, next_savepoint_id: 0 };

        match f(&mut tx) {
            Ok(value) => {
                tx.conn.execute("COMMIT", []).map_err(IrError::Sqlite)?;
                Ok(value)
            }
            Err(work_err) => {
                if let Err(rollback_err) = tx.conn.execute("ROLLBACK", []) {
                    tracing::error!(
                        error = %rollback_err,
                        "ROLLBACK after lifecycle work error failed"
                    );
                }
                Err(work_err)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::db::IrDbWrites;

    /// Smoke test: `with_lifecycle_tx` commits on Ok and the writes
    /// land. Uses an in-memory IR DB; the commit/rollback semantics
    /// are identical between in-memory and on-disk connections.
    #[test]
    fn commits_on_ok() {
        let mut db = IrDb::open_in_memory().expect("open");
        let result: Result<i64, IrError> = db.with_lifecycle_tx(|tx| {
            tx.conn_mut()
                .execute("INSERT INTO project_meta(key, value) VALUES('test_key', 'test_val')", [])?;
            Ok(42)
        });
        assert_eq!(result.unwrap(), 42);
        let stored: String = db
            .conn()
            .query_row("SELECT value FROM project_meta WHERE key='test_key'", [], |r| r.get(0))
            .expect("read back");
        assert_eq!(stored, "test_val");
    }

    /// `with_lifecycle_tx` rolls back on Err — writes inside the
    /// closure are not visible after return.
    #[test]
    fn rolls_back_on_err() {
        let mut db = IrDb::open_in_memory().expect("open");
        let result: Result<(), IrError> = db.with_lifecycle_tx(|tx| {
            tx.conn_mut().execute(
                "INSERT INTO project_meta(key, value) VALUES('rollback_key', 'rollback_val')",
                [],
            )?;
            Err(IrError::Sqlite(rusqlite::Error::QueryReturnedNoRows))
        });
        assert!(result.is_err());
        let row: Result<String, _> =
            db.conn()
                .query_row("SELECT value FROM project_meta WHERE key='rollback_key'", [], |r| r.get(0));
        assert!(row.is_err(), "row should have been rolled back, got {row:?}");
    }

    /// Per-file savepoint failure rolls back only that file; the
    /// outer transaction continues and earlier-savepoint writes
    /// survive.
    #[test]
    fn savepoint_rollback_isolates_failure() {
        let mut db = IrDb::open_in_memory().expect("open");
        let result: Result<(), IrError> = db.with_lifecycle_tx(|tx| {
            // First file: succeeds.
            tx.with_savepoint("file_one", |conn| {
                conn.execute("INSERT INTO project_meta(key, value) VALUES('first', 'kept')", [])?;
                Ok(())
            })?;
            // Second file: fails. Savepoint rolls back, outer tx
            // continues.
            let second: Result<(), IrError> = tx.with_savepoint("file_two", |conn| {
                conn.execute("INSERT INTO project_meta(key, value) VALUES('second', 'rolled_back')", [])?;
                Err(IrError::Sqlite(rusqlite::Error::QueryReturnedNoRows))
            });
            assert!(second.is_err());
            // Third file: succeeds.
            tx.with_savepoint("file_three", |conn| {
                conn.execute("INSERT INTO project_meta(key, value) VALUES('third', 'kept')", [])?;
                Ok(())
            })?;
            Ok(())
        });
        assert!(result.is_ok(), "outer tx should commit: {result:?}");

        let first: String = db
            .conn()
            .query_row("SELECT value FROM project_meta WHERE key='first'", [], |r| r.get(0))
            .expect("first present");
        assert_eq!(first, "kept");

        let third: String = db
            .conn()
            .query_row("SELECT value FROM project_meta WHERE key='third'", [], |r| r.get(0))
            .expect("third present");
        assert_eq!(third, "kept");

        let second: Result<String, _> =
            db.conn()
                .query_row("SELECT value FROM project_meta WHERE key='second'", [], |r| r.get(0));
        assert!(second.is_err(), "second should be rolled back");
    }

    /// Bumping `cache_generation` for a single view inside a
    /// lifecycle transaction commits atomically with the caller's
    /// other writes.
    #[test]
    fn bump_view_cache_generation_increments_atomically() {
        let mut db = IrDb::open_in_memory().expect("open");

        // Views are id-only addressable; the bump-cache tests just
        // need a `views` row to exist.
        let view_id = db.ensure_view("v1").unwrap();

        // Initial value should be 0 (the column default).
        assert_eq!(db.view_cache_generation(view_id).unwrap(), 0);

        // Bump inside a lifecycle tx; commits atomically.
        db.with_lifecycle_tx(|tx| {
            tx.bump_view_cache_generation(view_id)?;
            Ok(())
        })
        .expect("bump");
        assert_eq!(db.view_cache_generation(view_id).unwrap(), 1);

        // Bump again; monotonic.
        db.with_lifecycle_tx(|tx| {
            tx.bump_view_cache_generation(view_id)?;
            Ok(())
        })
        .expect("bump");
        assert_eq!(db.view_cache_generation(view_id).unwrap(), 2);
    }

    /// The bump is rolled back with the rest of the outer tx when
    /// the closure returns Err. Counter is not visible after.
    #[test]
    fn bump_view_cache_generation_rolls_back_with_outer_tx() {
        let mut db = IrDb::open_in_memory().expect("open");

        let view_id = db.ensure_view("v1").unwrap();
        assert_eq!(db.view_cache_generation(view_id).unwrap(), 0);

        let result: Result<(), IrError> = db.with_lifecycle_tx(|tx| {
            tx.bump_view_cache_generation(view_id)?;
            Err(IrError::Sqlite(rusqlite::Error::QueryReturnedNoRows))
        });
        assert!(result.is_err());
        // Rolled back: still 0.
        assert_eq!(db.view_cache_generation(view_id).unwrap(), 0);
    }

    /// Bumping a non-existent view fails the invocation.
    #[test]
    fn bump_view_cache_generation_unknown_view_errors() {
        let mut db = IrDb::open_in_memory().expect("open");
        let bogus = ViewId(999_999);
        let result: Result<(), IrError> = db.with_lifecycle_tx(|tx| {
            tx.bump_view_cache_generation(bogus)?;
            Ok(())
        });
        assert!(matches!(result, Err(IrError::Invariant(_))));
    }

    /// Bulk bump increments every listed view by exactly one. Used
    /// by pointer-config-change which fans across all views in a
    /// project.
    #[test]
    fn bump_view_cache_generations_bulk() {
        let mut db = IrDb::open_in_memory().expect("open");
        let v_a = db.ensure_view("a").unwrap();
        let v_b = db.ensure_view("b").unwrap();
        let v_c = db.ensure_view("c").unwrap();

        db.with_lifecycle_tx(|tx| tx.bump_view_cache_generations(&[v_a, v_b, v_c]))
            .expect("bulk bump");

        assert_eq!(db.view_cache_generation(v_a).unwrap(), 1);
        assert_eq!(db.view_cache_generation(v_b).unwrap(), 1);
        assert_eq!(db.view_cache_generation(v_c).unwrap(), 1);
    }

    /// Bulk bump with empty input is a no-op (no error).
    #[test]
    fn bump_view_cache_generations_empty_is_noop() {
        let mut db = IrDb::open_in_memory().expect("open");
        db.with_lifecycle_tx(|tx| tx.bump_view_cache_generations(&[]))
            .expect("noop bump");
    }

    /// Bulk bump fails atomically if any id is unknown. The outer
    /// tx rolls back, so even the valid ids do not increment.
    #[test]
    fn bump_view_cache_generations_partial_unknown_rolls_back() {
        let mut db = IrDb::open_in_memory().expect("open");
        let valid = db.ensure_view("v_valid").unwrap();
        let bogus = ViewId(999_999);

        let result: Result<(), IrError> = db.with_lifecycle_tx(|tx| tx.bump_view_cache_generations(&[valid, bogus]));
        assert!(matches!(result, Err(IrError::Invariant(_))));
        // The valid id was NOT bumped because the outer tx rolled back.
        assert_eq!(db.view_cache_generation(valid).unwrap(), 0);
    }

    /// Savepoint name sanitisation strips disallowed characters and
    /// preserves alphanumerics + underscores.
    #[test]
    fn savepoint_name_sanitisation() {
        assert_eq!(sanitise_savepoint_name(0, "file_one"), "sp_0_file_one");
        assert_eq!(sanitise_savepoint_name(7, "a/b c.d"), "sp_7_a_b_c_d");
        assert_eq!(sanitise_savepoint_name(1, ""), "sp_1_anon");
        // Long labels truncated to 32 chars.
        let long = "x".repeat(64);
        let out = sanitise_savepoint_name(2, &long);
        assert!(out.starts_with("sp_2_"));
        // Total length: "sp_2_" (5) + 32 sanitised chars = 37.
        assert_eq!(out.len(), 5 + 32);
    }
}
