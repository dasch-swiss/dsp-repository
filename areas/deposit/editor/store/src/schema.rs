//! The schema, as a forward-only ordered statement list guarded by
//! `PRAGMA user_version`.
//!
//! The rules that keep it honest:
//!
//! - A schema change is a new entry, never an edit to a merged one: deployed databases have run it
//!   and the guard never re-runs it. `test_merged_migrations_are_never_edited` pins each merged
//!   entry's hash. See `docs/src/editor/persistence.md#schema`.
//! - Everything runs inside one `BEGIN IMMEDIATE` transaction, the `user_version` bump included, so
//!   a crash part-way leaves the database at the version it started from rather than half-migrated.
//!   `BEGIN IMMEDIATE` also makes two processes starting at once safe: the second waits and then
//!   finds nothing to do.

use super::{Database, DbError};

/// Ordered: index `i` is migration `i + 1`, and how many have been applied is
/// `PRAGMA user_version`.
const MIGRATIONS: &[&str] = &[
    include_str!("migrations/0001_initial.sql"),
    include_str!("migrations/0002_review_round_submitted_payload.sql"),
];

impl Database {
    /// Apply every migration this database has not run, and return how many ran.
    ///
    /// Zero means the schema was already current, which is the normal case on
    /// every restart after the first.
    pub(super) async fn migrate(&self) -> Result<u32, DbError> {
        self.write(|tx| apply_outstanding(tx, MIGRATIONS)).await
    }

    /// The schema version this database reports.
    pub(crate) async fn schema_version(&self) -> Result<u32, DbError> {
        let version: i64 = self
            .read(|conn| conn.pragma_query_value(None, "user_version", |row| row.get(0)))
            .await?;
        Ok(version.max(0) as u32)
    }
}

/// Apply the entries of `migrations` past `user_version`, and return how many ran.
/// Takes the list so the upgrade path is testable from any earlier version.
fn apply_outstanding(tx: &rusqlite::Transaction<'_>, migrations: &[&str]) -> rusqlite::Result<u32> {
    let known = migrations.len() as u32;
    let current: u32 = tx.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))?.max(0) as u32;

    // Written by a newer release, i.e. a rollback to an older image: stop, and
    // name both versions, since no SQLite error would say why.
    if current > known {
        return Err(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_MISUSE),
            Some(format!(
                "the editor database is at schema version {current}, but this build only knows {known}: it was \
                 written by a newer release"
            )),
        ));
    }

    let mut applied = 0;
    for (index, statements) in migrations.iter().enumerate().skip(current as usize) {
        let version = index as u32 + 1;
        tx.execute_batch(statements)?;
        // PRAGMA values cannot be bound; `version` comes from a slice index.
        tx.pragma_update(None, "user_version", version)?;
        applied += 1;
    }
    Ok(applied)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use sha2::{Digest, Sha256};

    use super::super::tests::test_db;
    use super::*;
    use crate::Source;

    /// The version a fully migrated database reports.
    const SCHEMA_VERSION: u32 = MIGRATIONS.len() as u32;

    /// Every table the persistence layer is responsible for.
    const EXPECTED_TABLES: &[&str] = &[
        "approved_records",
        "created_projects",
        "drafts",
        "entity_proposals",
        "review_rounds",
        "submissions",
    ];

    #[tokio::test]
    async fn test_migrations_apply_to_an_empty_database() {
        let db = test_db("migrate-empty").await;
        assert_eq!(db.schema_version().await.unwrap(), SCHEMA_VERSION);

        let mut tables: Vec<String> = db
            .read(|conn| {
                let mut stmt = conn.prepare(
                    "SELECT name FROM sqlite_schema WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
                )?;
                let rows = stmt.query_map([], |row| row.get(0))?;
                rows.collect()
            })
            .await
            .expect("reading the schema should succeed");
        tables.sort();
        assert_eq!(tables, EXPECTED_TABLES);
    }

    #[tokio::test]
    async fn test_migrations_are_idempotent_on_re_run() {
        // The property `user_version` exists to give: a second run finds nothing
        // to do. Without the guard the CREATE TABLEs would fail on every restart
        // after the first.
        let db = test_db("migrate-idempotent").await;
        assert_eq!(db.migrate().await.unwrap(), 0, "a re-run must apply nothing");
        assert_eq!(db.migrate().await.unwrap(), 0);
        assert_eq!(db.schema_version().await.unwrap(), SCHEMA_VERSION);
    }

    #[tokio::test]
    async fn test_open_applies_exactly_the_outstanding_migrations() {
        let db = test_db("migrate-count").await;
        // `open` already migrated, so the fresh count is observable only through
        // the version it left behind.
        assert_eq!(db.schema_version().await.unwrap(), SCHEMA_VERSION);
    }

    #[tokio::test]
    async fn test_reopening_a_file_database_keeps_its_data_and_does_not_re_migrate() {
        // The restart path. Reopening must find the schema current and leave the
        // rows alone — a migration that re-ran would drop or duplicate them.
        let dir = std::env::temp_dir().join(format!("editor-store-reopen-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();

        let first = Database::open(Source::Directory(dir.clone()), 2, Duration::from_secs(5))
            .await
            .expect("first open should succeed");
        first
            .write(|tx| {
                tx.execute(
                    "INSERT INTO drafts (shortcode, payload, created_at, updated_at) \
                     VALUES ('0801', '{}', '2026-08-21 10:00:00+00:00', '2026-08-21 10:00:00+00:00')",
                    [],
                )
            })
            .await
            .expect("write should succeed");
        drop(first);

        let second = Database::open(Source::Directory(dir.clone()), 2, Duration::from_secs(5))
            .await
            .expect("reopen should succeed");
        assert_eq!(second.migrate().await.unwrap(), 0, "a reopened database must not re-migrate");
        let count: i64 = second
            .read(|conn| conn.query_row("SELECT count(*) FROM drafts", [], |row| row.get(0)))
            .await
            .expect("read should succeed");
        assert_eq!(count, 1);

        drop(second);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn test_merged_migrations_are_never_edited() {
        const MERGED: &[&str] = &[
            "54b5dc1a890a99ae33642ca4dcf9f2731c3c868b8331ea6dd89304ff2dd09644",
            "45a77cd66f868bf6c553e73a3cf4f921f0e620e9c3a2802015260f393cf347c6",
        ];

        for (i, (sql, pinned)) in MIGRATIONS.iter().zip(MERGED).enumerate() {
            assert_eq!(
                format!("{:x}", Sha256::digest(sql.as_bytes())),
                *pinned,
                "migration {:04} changed after it merged: revert it and make the change a new numbered \
                 migration (docs/src/editor/persistence.md#schema)",
                i + 1
            );
        }
        assert_eq!(
            MIGRATIONS.len(),
            MERGED.len(),
            "a new migration appends its `shasum -a 256` to MERGED"
        );
    }

    #[test]
    fn test_migration_0002_keeps_every_round_and_reads_its_submitted_payload_as_null() {
        // A round recorded before the column existed has no payload to give, and has to read as
        // "unknown" rather than fail: carry-over treats NULL as "carries nothing".
        let mut conn = rusqlite::Connection::open_in_memory().expect("an in-memory connection should open");

        let tx = conn.transaction().unwrap();
        assert_eq!(apply_outstanding(&tx, &MIGRATIONS[..1]).unwrap(), 1);
        tx.execute(
            "INSERT INTO review_rounds (id, shortcode, submission_id, outcome, at) \
             VALUES ('r1', '0801', 's1', 'changes_requested', '2026-08-21 10:00:00+00:00')",
            [],
        )
        .expect("the version 1 round should insert");
        tx.commit().unwrap();

        let tx = conn.transaction().unwrap();
        assert_eq!(
            apply_outstanding(&tx, MIGRATIONS).unwrap(),
            1,
            "only the outstanding migration runs"
        );
        assert_eq!(apply_outstanding(&tx, MIGRATIONS).unwrap(), 0, "the upgrade must not run twice");
        tx.commit().unwrap();

        let version: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0)).unwrap();
        let (rounds, unset): (i64, i64) = conn
            .query_row(
                "SELECT count(*), sum(submitted_payload IS NULL) FROM review_rounds",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .expect("reading the upgraded table should succeed");
        assert_eq!((version, rounds, unset), (2, 1, 1));
    }

    #[tokio::test]
    async fn test_a_database_from_a_newer_release_is_refused() {
        // The rollback case: an older image against a newer schema. Running the
        // application anyway would query columns that do not exist yet, one
        // handler at a time; failing at startup makes it one clear error.
        let db = test_db("migrate-future").await;
        db.write(|tx| tx.pragma_update(None, "user_version", SCHEMA_VERSION + 5))
            .await
            .expect("bumping the version should succeed");

        let error = db
            .migrate()
            .await
            .expect_err("a future schema version must be refused")
            .to_string();
        assert!(error.contains("newer release"), "{error}");
    }
}
