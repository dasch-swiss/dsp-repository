//! The history's schema: a forward-only list of migrations guarded by `PRAGMA user_version`, as
//! identity's store keeps its own. A merged migration is never edited
//! (`test_merged_migrations_are_never_edited`); a change is a new entry. All outstanding ones
//! run in one `BEGIN IMMEDIATE` transaction with the version bump, so two processes opening the
//! file at once migrate it once.

use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, OpenFlags, TransactionBehavior};

use super::HistoryError;

/// Ordered: index `i` is migration `i + 1`.
pub(super) const MIGRATIONS: &[&str] = &[
    include_str!("migrations/0001_history.sql"),
    include_str!("migrations/0002_trigger_start.sql"),
    include_str!("migrations/0003_left_out.sql"),
];

/// How long a connection waits for another's lock before it gives up with `SQLITE_BUSY`.
pub(super) const BUSY_TIMEOUT: Duration = Duration::from_secs(2);

/// The write connection: created if missing, `busy_timeout` before `journal_mode`, since the
/// switch to WAL takes a lock another process may hold, then migrated.
pub(super) fn open_writer(path: &Path) -> Result<Connection, HistoryError> {
    let mut conn = Connection::open(path)?;
    conn.busy_timeout(BUSY_TIMEOUT)?;
    let mode: String = conn.pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get(0))?;
    if !mode.eq_ignore_ascii_case("wal") {
        return Err(HistoryError::NotWal(mode));
    }
    migrate(&mut conn, MIGRATIONS)?;
    Ok(conn)
}

/// A short-lived read-only connection, for a file the writer has opened.
pub(super) fn open_reader(path: &Path) -> Result<Connection, HistoryError> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
    conn.busy_timeout(BUSY_TIMEOUT)?;
    Ok(conn)
}

/// Applies the entries of `migrations` past `user_version` and returns how many ran. A database
/// at a newer version than `migrations` knows is refused, never migrated back.
pub(super) fn migrate(conn: &mut Connection, migrations: &[&str]) -> Result<u32, HistoryError> {
    let known = u32::try_from(migrations.len()).unwrap_or(u32::MAX);
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let current: i64 = tx.pragma_query_value(None, "user_version", |row| row.get(0))?;
    let current = u32::try_from(current.max(0)).unwrap_or(u32::MAX);
    if current > known {
        return Err(HistoryError::NewerSchema { found: current, known });
    }
    let mut applied = 0;
    for (version, statements) in (1..).zip(migrations).skip(current as usize) {
        tx.execute_batch(statements)?;
        // PRAGMA values cannot be bound; `version` counts the list.
        tx.pragma_update(None, "user_version", version)?;
        applied += 1;
    }
    tx.commit()?;
    Ok(applied)
}
