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
    include_str!("migrations/0002_instants_in_utc_millis.sql"),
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
/// Takes the list so a test can bring a database to an earlier version.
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
                     VALUES ('0801', '{}', '2026-08-21T10:00:00.000Z', '2026-08-21T10:00:00.000Z')",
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
            "00a43459193b19ddc0c2849333e9ecc790cc4d7ac6b629739da4b97349a89c1e",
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

    const INSTANT_COLUMNS: &[(&str, &str)] = &[
        ("approved_records", "approved_at"),
        ("created_projects", "created_at"),
        ("drafts", "created_at"),
        ("drafts", "updated_at"),
        ("entity_proposals", "created_at"),
        ("entity_proposals", "updated_at"),
        ("entity_proposals", "decided_at"),
        ("entity_proposals", "retired_at"),
        ("review_rounds", "at"),
        ("submissions", "submitted_at"),
        ("submissions", "reviewed_at"),
    ];

    fn instant_columns_of(conn: &rusqlite::Connection) -> Vec<(String, String)> {
        conn.prepare(
            "SELECT t.name, c.name FROM sqlite_schema t JOIN pragma_table_info(t.name) c \
             WHERE t.type = 'table' AND (c.name = 'at' OR c.name GLOB '*_at') ORDER BY t.name, c.cid",
        )
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
    }

    fn a_database_before_the_instants_migration() -> rusqlite::Connection {
        let mut conn = rusqlite::Connection::open_in_memory().unwrap();
        let tx = conn.transaction().unwrap();
        apply_outstanding(&tx, &MIGRATIONS[..1]).unwrap();
        tx.execute_batch(
            "INSERT INTO drafts (shortcode, payload, created_at, updated_at) VALUES ('a', '{}', '2026-08-21 09:00:00+00:00', '2026-08-21 09:00:00+00:00'), ('b', '{}', '2026-08-21 09:00:00+00:00', '2026-08-21 09:00:00+00:00'); \
             INSERT INTO submissions (id, shortcode, payload, state, submitted_at) VALUES ('a', 'a', '{}', 'submitted', '2026-08-21 09:00:00+00:00'), ('b', 'b', '{}', 'submitted', '2026-08-21 09:00:00+00:00'); \
             INSERT INTO review_rounds (id, shortcode, submission_id, outcome, at) VALUES ('a', 'a', 'a', 'approved', '2026-08-21 09:00:00+00:00'), ('b', 'b', 'b', 'approved', '2026-08-21 09:00:00+00:00'); \
             INSERT INTO approved_records (id, shortcode, payload, approved_at) VALUES ('a', 'a', '{}', '2026-08-21 09:00:00+00:00'), ('b', 'b', '{}', '2026-08-21 09:00:00+00:00'); \
             INSERT INTO entity_proposals (id, shortcode, entity_id, kind, operation, payload, status, created_at, updated_at) VALUES \
             ('a', 'a', 'p1', 'person', 'new', '{}', 'draft', '2026-08-21 09:00:00+00:00', '2026-08-21 09:00:00+00:00'), \
             ('b', 'b', 'p2', 'person', 'new', '{}', 'draft', '2026-08-21 09:00:00+00:00', '2026-08-21 09:00:00+00:00'); \
             INSERT INTO created_projects (shortcode, name, created_at) VALUES ('a', 'A', '2026-08-21 09:00:00+00:00'), ('b', 'B', '2026-08-21 09:00:00+00:00');",
        )
        .unwrap();
        tx.commit().unwrap();
        conn
    }

    fn texts(conn: &rusqlite::Connection, table: &str, column: &str) -> Vec<Option<String>> {
        conn.prepare(&format!("SELECT {column} FROM {table} ORDER BY rowid"))
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    #[test]
    fn test_migration_0002_rewrites_every_instant_column() {
        for (old, new) in [
            ("2026-08-21 10:00:00+00:00", "2026-08-21T10:00:00.000Z"),
            ("2026-08-21 10:00:00.120+00:00", "2026-08-21T10:00:00.120Z"),
            ("2026-08-21 10:00:59.999999+00:00", "2026-08-21T10:00:59.999Z"),
            ("2026-08-21 10:00:00.123456789+00:00", "2026-08-21T10:00:00.123Z"),
            ("2026-08-21 10:00:00", "2026-08-21T10:00:00.000Z"),
            ("2026-08-21 10:00:00.123987", "2026-08-21T10:00:00.123Z"),
            ("2026-08-21T12:30:00.5+02:30", "2026-08-21T10:00:00.500Z"),
            ("2026-08-21T10:00:00.123Z", "2026-08-21T10:00:00.123Z"),
        ] {
            let mut conn = a_database_before_the_instants_migration();
            assert_eq!(
                instant_columns_of(&conn),
                INSTANT_COLUMNS.iter().map(|&(t, c)| (t.into(), c.into())).collect::<Vec<_>>(),
                "a new instant column is written with `shared_instant::utc_millis` and listed here"
            );
            let on_its_own_day = |text: &str, i: usize| text.replace("08-21", &format!("08-{}", 10 + i));
            for (i, (table, column)) in INSTANT_COLUMNS.iter().enumerate() {
                conn.execute(
                    &format!("UPDATE {table} SET {column} = ?1 WHERE rowid = 1"),
                    [on_its_own_day(old, i)],
                )
                .unwrap();
            }

            let tx = conn.transaction().unwrap();
            assert_eq!(apply_outstanding(&tx, &MIGRATIONS[..2]).unwrap(), 1);
            tx.commit().unwrap();

            for (i, (table, column)) in INSTANT_COLUMNS.iter().enumerate() {
                let after = texts(&conn, table, column);
                assert_eq!(after[0], Some(on_its_own_day(new, i)), "{table}.{column} from {old}");
                let nullable: bool = conn
                    .query_row(
                        "SELECT \"notnull\" = 0 FROM pragma_table_info(?1) WHERE name = ?2",
                        [table, column],
                        |row| row.get(0),
                    )
                    .unwrap();
                assert_eq!(after[1].is_none(), nullable, "{table}.{column}: NULL stays NULL");
            }
        }
    }

    #[test]
    fn test_migration_0002_fails_and_changes_nothing_on_an_unreadable_instant() {
        for (table, column) in INSTANT_COLUMNS {
            for unreadable in [
                "soon",
                "",
                "now",
                "2461000.5",
                "2026-08-21",
                "2026-02-30 10:00:00+00:00",
                "2026-08-21 24:00:00+00:00",
            ] {
                let mut conn = a_database_before_the_instants_migration();
                conn.execute(&format!("UPDATE {table} SET {column} = ?1 WHERE rowid = 1"), [unreadable])
                    .unwrap();
                let before: Vec<_> = INSTANT_COLUMNS.iter().map(|(t, c)| texts(&conn, t, c)).collect();

                let tx = conn.transaction().unwrap();
                assert!(
                    apply_outstanding(&tx, MIGRATIONS).is_err(),
                    "{table}.{column} holds {unreadable:?}"
                );
                drop(tx);

                let after: Vec<_> = INSTANT_COLUMNS.iter().map(|(t, c)| texts(&conn, t, c)).collect();
                assert_eq!(after, before);
                let version: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0)).unwrap();
                assert_eq!(version, 1);
            }
        }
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
