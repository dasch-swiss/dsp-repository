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
//! - `PRAGMA foreign_keys` is **not** touched here. It is a documented silent no-op inside a
//!   transaction, so a migration that set it would appear to work and leave every `ON DELETE
//!   CASCADE` unenforced. It belongs to the per-connection init hook in [`super::init_connection`].

use super::{Database, DbError};

/// Ordered: index `i` is migration `i + 1`, and how many have been applied is
/// `PRAGMA user_version`.
const MIGRATIONS: &[&str] = &[
    include_str!("migrations/0001_initial.sql"),
    include_str!("migrations/0002_user_groups.sql"),
    include_str!("migrations/0003_instants_in_utc_millis.sql"),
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
                "the identity database is at schema version {current}, but this build only knows {known}: it was \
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
        "login_codes",
        "mail_sends",
        "sessions",
        "user_groups",
        "user_shortcodes",
        "users",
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
        let dir = std::env::temp_dir().join(format!("identity-store-reopen-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();

        let first = Database::open(Source::Directory(dir.clone()), 2, Duration::from_secs(5))
            .await
            .expect("first open should succeed");
        first
            .write(|tx| {
                tx.execute(
                    "INSERT INTO users (id, email, email_normalized, name, created_at) \
                     VALUES ('u1', 'a@x.test', 'a@x.test', 'A', '2026-08-21T10:00:00.000Z')",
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
            .read(|conn| conn.query_row("SELECT count(*) FROM users", [], |row| row.get(0)))
            .await
            .expect("read should succeed");
        assert_eq!(count, 1);

        drop(second);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn test_merged_migrations_are_never_edited() {
        const MERGED: &[&str] = &[
            "a372d3f028fe233eb4beb065615005107a9fb67a8b78517fe7d9741f25cf0a09",
            "b8e230521c2b495f6289adb30ea5516c30977901a2b7be20fc72208553a49c58",
            "83834c7329f291cfe42e388f801a456455973db5248a927de342d222f3e4bd69",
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

    /// What `DROP COLUMN role` takes out of 0001's `users`, as [`schema_of`] spells it: the
    /// definition and the comment up to the next column, which SQLite removes with it.
    const USERS_ROLE_COLUMN: &str = "role TEXT NOT NULL CHECK (role IN ('depositor', 'rdu')), -- Account-level \
                                     consecutive failures. NIST SP 800-63B-4: a new secret SHALL -- NOT reset the \
                                     count, so it lives here and not on the code. ";

    /// `user_groups` as 0002 creates it, as [`schema_of`] spells it.
    const USER_GROUPS_TABLE: &str = "CREATE TABLE user_groups ( user_id TEXT NOT NULL REFERENCES users (id) ON \
                                     DELETE CASCADE, \"group\" TEXT NOT NULL CHECK (\"group\" IN ('depositor', \
                                     'staff', 'rdu')), PRIMARY KEY (user_id, \"group\") ) STRICT";

    type Contents = Vec<(&'static str, Vec<String>)>;

    fn rows(conn: &rusqlite::Connection, sql: &str) -> rusqlite::Result<Vec<String>> {
        let mut stmt = conn.prepare(sql)?;
        let width = stmt.column_count();
        let mut rows: Vec<String> = stmt
            .query_map([], |row| {
                (0..width)
                    .map(|i| row.get::<_, rusqlite::types::Value>(i).map(|v| format!("{v:?}")))
                    .collect::<rusqlite::Result<Vec<_>>>()
                    .map(|values| values.join(" | "))
            })?
            .collect::<rusqlite::Result<_>>()?;
        rows.sort();
        Ok(rows)
    }

    fn contents(conn: &rusqlite::Connection) -> rusqlite::Result<Contents> {
        EXPECTED_TABLES
            .iter()
            .map(|&table| Ok((table, rows(conn, &format!("SELECT * FROM {table}"))?)))
            .collect()
    }

    /// A version 1 database's rows as migration 0002 must leave them: each role a group row, and
    /// `users` without its `role` column.
    fn contents_as_migrated(conn: &rusqlite::Connection) -> rusqlite::Result<Contents> {
        EXPECTED_TABLES
            .iter()
            .map(|&table| {
                let sql = match table {
                    "users" => "SELECT id, email, email_normalized, name, failed_logins, last_code_at, created_at, \
                                failed_login_at FROM users"
                        .to_string(),
                    "user_groups" => "SELECT id, role FROM users".to_string(),
                    _ => format!("SELECT * FROM {table}"),
                };
                Ok((table, rows(conn, &sql)?))
            })
            .collect()
    }

    type Indexes = Vec<(String, String)>;

    fn indexes(conn: &rusqlite::Connection) -> rusqlite::Result<Indexes> {
        let mut stmt = conn.prepare("SELECT name, tbl_name FROM sqlite_schema WHERE type = 'index' ORDER BY name")?;
        let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        rows.collect()
    }

    type Schema = Vec<(String, String, String)>;

    fn schema_of(conn: &rusqlite::Connection) -> rusqlite::Result<Schema> {
        let mut stmt = conn.prepare("SELECT type, name, coalesce(sql, '') FROM sqlite_schema ORDER BY name")?;
        let rows = stmt.query_map([], |row| {
            let sql: String = row.get(2)?;
            let sql = sql
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .replace("CREATE TABLE \"users\"", "CREATE TABLE users");
            Ok((row.get(0)?, row.get(1)?, sql))
        })?;
        rows.collect()
    }

    fn a_version_1_database(dir: &std::path::Path) -> (Contents, Indexes, Schema) {
        let mut conn = rusqlite::Connection::open(dir.join(crate::DATABASE_FILE_NAME)).unwrap();
        conn.pragma_update(None, "foreign_keys", "ON").unwrap();
        let tx = conn.transaction().unwrap();
        assert_eq!(apply_outstanding(&tx, &MIGRATIONS[..1]).unwrap(), 1);
        tx.execute_batch(
            "INSERT INTO users (id, email, email_normalized, name, role, failed_logins, last_code_at, created_at, \
                                failed_login_at) VALUES \
                 ('u1', 'A@x.test', 'a@x.test', 'A', 'depositor', 2, '2026-08-21T10:00:00.000Z', \
                  '2026-08-20T10:00:00.000Z', '2026-08-21T09:00:00.000Z'), \
                 ('u2', 'b@x.test', 'b@x.test', 'B', 'rdu', 0, NULL, '2026-08-20T11:00:00.000Z', NULL); \
             INSERT INTO user_shortcodes (user_id, shortcode) VALUES ('u1', '0801'), ('u1', '0812'); \
             INSERT INTO sessions (id, user_id, created_at, last_seen_at, expires_at) VALUES \
                 ('s1', 'u1', '2026-08-21T10:00:00.000Z', '2026-08-21T10:05:00.000Z', '2026-08-21T18:00:00.000Z'), \
                 ('s2', 'u2', '2026-08-21T10:00:00.000Z', '2026-08-21T10:00:00.000Z', '2026-08-21T18:00:00.000Z'); \
             INSERT INTO login_codes (id, user_id, code, attempts, created_at, expires_at, consumed_at, \
                                      browser_token) VALUES \
                 ('c1', 'u1', '123456', 1, '2026-08-21T10:00:00.000Z', '2026-08-21T10:10:00.000Z', NULL, 'b1'), \
                 ('c2', 'u1', '654321', 0, '2026-08-21T09:00:00.000Z', '2026-08-21T09:10:00.000Z', \
                  '2026-08-21T09:01:00.000Z', NULL); \
             INSERT INTO mail_sends (user_id, sent_at) VALUES \
                 ('u1', '2026-08-21T10:00:00.000Z'), (NULL, '2026-08-21T08:00:00.000Z');",
        )
        .expect("the version 1 rows should insert");
        tx.commit().unwrap();
        (
            contents_as_migrated(&conn).unwrap(),
            indexes(&conn).unwrap(),
            schema_of(&conn).unwrap(),
        )
    }

    async fn opened(dir: &std::path::Path) -> Database {
        Database::open(Source::Directory(dir.to_path_buf()), 2, Duration::from_secs(5))
            .await
            .expect("opening the database should migrate it")
    }

    #[tokio::test]
    async fn test_migration_0002_on_a_version_1_database_keeps_every_row() {
        let dir = tempfile::tempdir().unwrap();
        let (before, _, _) = a_version_1_database(dir.path());
        let db = opened(dir.path()).await;

        assert_eq!(db.schema_version().await.unwrap(), SCHEMA_VERSION);
        let after = db.read(contents).await.unwrap();
        assert_eq!(after, before, "every row survives, and each role becomes its group");
        assert_eq!(db.migrate().await.unwrap(), 0, "the outstanding migrations run once");

        let (violations, strict) = db
            .write(|tx| {
                let violations: i64 =
                    tx.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |row| row.get(0))?;
                let strict: Vec<(String, i64)> = tx
                    .prepare(
                        "SELECT name, strict FROM pragma_table_list WHERE schema = 'main' AND type = 'table' \
                              AND name NOT LIKE 'sqlite_%' ORDER BY name",
                    )?
                    .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
                    .collect::<rusqlite::Result<_>>()?;
                Ok((violations, strict))
            })
            .await
            .unwrap();
        assert_eq!(violations, 0);
        let expected: Vec<(String, i64)> = EXPECTED_TABLES.iter().map(|t| ((*t).to_string(), 1)).collect();
        assert_eq!(strict, expected, "every table stays STRICT");
    }

    #[tokio::test]
    async fn test_migration_0002_on_a_version_1_database_keeps_every_index() {
        let dir = tempfile::tempdir().unwrap();
        let (_, before, _) = a_version_1_database(dir.path());
        let db = opened(dir.path()).await;

        let after = db.read(indexes).await.unwrap();
        let named: Vec<&str> = after
            .iter()
            .map(|(name, _)| name.as_str())
            .filter(|name| !name.starts_with("sqlite_autoindex_"))
            .collect();
        assert_eq!(
            named,
            [
                "login_codes_browser_token",
                "login_codes_user_id",
                "mail_sends_sent_at",
                "mail_sends_user_id_sent_at",
                "sessions_expires_at",
                "sessions_user_id",
                "user_shortcodes_shortcode",
            ]
        );
        let mut expected = before;
        expected.push(("sqlite_autoindex_user_groups_1".to_string(), "user_groups".to_string()));
        expected.sort();
        assert_eq!(after, expected, "the one new index is user_groups' primary key");
    }

    #[tokio::test]
    async fn test_migration_0002_on_a_version_1_database_keeps_its_constraints_and_delete_actions() {
        let dir = tempfile::tempdir().unwrap();
        a_version_1_database(dir.path());
        let db = opened(dir.path()).await;

        db.write(|tx| {
            let refused = |result: rusqlite::Result<usize>| {
                matches!(result, Err(rusqlite::Error::SqliteFailure(e, _)) if e.code == rusqlite::ErrorCode::ConstraintViolation)
            };
            let insert = |id: &str, normalized: &str| {
                tx.execute(
                    "INSERT INTO users (id, email, email_normalized, name, created_at) \
                     VALUES (?1, ?2, ?2, 'N', '2026-08-21T10:00:00.000Z')",
                    rusqlite::params![id, normalized],
                )
            };
            let join = |user_id: &str, group: &str| {
                tx.execute(
                    r#"INSERT INTO user_groups (user_id, "group") VALUES (?1, ?2)"#,
                    rusqlite::params![user_id, group],
                )
            };
            assert!(insert("u3", "c@x.test").is_ok());
            assert!(refused(insert("u5", "a@x.test")), "email_normalized stays UNIQUE");
            for group in ["depositor", "staff", "rdu"] {
                assert!(join("u3", group).is_ok(), "the group CHECK admits {group}");
            }
            assert!(refused(join("u3", "bogus")), "the group CHECK refuses an unknown group");
            assert!(refused(join("u3", "staff")), "a group is held once");
            assert!(refused(join("nobody", "staff")), "a group row needs its account");
            assert!(
                refused(tx.execute(
                    "INSERT INTO login_codes (id, user_id, code, created_at, expires_at, browser_token) \
                     VALUES ('c3', 'u2', '111111', '2026-08-21T10:00:00.000Z', '2026-08-21T10:10:00.000Z', 'b1')",
                    [],
                )),
                "login_codes_browser_token stays UNIQUE"
            );

            tx.execute("DELETE FROM users WHERE id = 'u1'", [])?;
            let count = |sql: &str| tx.query_row(sql, [], |row| row.get::<_, i64>(0));
            for child in ["sessions", "login_codes", "user_shortcodes", "user_groups"] {
                let left = count(&format!("SELECT count(*) FROM {child} WHERE user_id = 'u1'"))?;
                assert_eq!(left, 0, "deleting a user cascades to {child}");
            }
            let unlinked = count("SELECT count(*) FROM mail_sends WHERE user_id IS NULL")?;
            assert_eq!(unlinked, 2, "deleting a user nulls its mail sends and keeps them");
            Ok(())
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn test_migration_0002_upgraded_schema_is_0001_without_the_role_and_with_user_groups() {
        let dir = tempfile::tempdir().unwrap();
        let (_, _, version_1) = a_version_1_database(dir.path());
        let upgraded = opened(dir.path()).await.read(schema_of).await.unwrap();
        let fresh = test_db("migrate-fresh-schema").await.read(schema_of).await.unwrap();

        assert_eq!(fresh, upgraded);
        let mut expected: Vec<_> = version_1
            .into_iter()
            .map(|(kind, name, sql)| (kind, name, sql.replace(USERS_ROLE_COLUMN, "")))
            .collect();
        expected.extend([
            ("index".to_string(), "sqlite_autoindex_user_groups_1".to_string(), String::new()),
            ("table".to_string(), "user_groups".to_string(), USER_GROUPS_TABLE.to_string()),
        ]);
        expected.sort_by(|a, b| a.1.cmp(&b.1));
        assert_eq!(upgraded, expected);
    }

    const INSTANT_COLUMNS: &[(&str, &str)] = &[
        ("login_codes", "created_at"),
        ("login_codes", "expires_at"),
        ("login_codes", "consumed_at"),
        ("mail_sends", "sent_at"),
        ("sessions", "created_at"),
        ("sessions", "last_seen_at"),
        ("sessions", "expires_at"),
        ("users", "last_code_at"),
        ("users", "created_at"),
        ("users", "failed_login_at"),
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
        apply_outstanding(&tx, &MIGRATIONS[..2]).unwrap();
        tx.execute_batch(
            "INSERT INTO users (id, email, email_normalized, name, created_at) VALUES ('a', 'a', 'a', 'A', '2026-08-21 09:00:00+00:00'), ('b', 'b', 'b', 'B', '2026-08-21 09:00:00+00:00'); \
             INSERT INTO sessions (id, user_id, created_at, last_seen_at, expires_at) VALUES ('a', 'a', '2026-08-21 09:00:00+00:00', '2026-08-21 09:00:00+00:00', '2026-08-21 09:00:00+00:00'), ('b', 'b', '2026-08-21 09:00:00+00:00', '2026-08-21 09:00:00+00:00', '2026-08-21 09:00:00+00:00'); \
             INSERT INTO login_codes (id, user_id, code, created_at, expires_at) VALUES ('a', 'a', '1', '2026-08-21 09:00:00+00:00', '2026-08-21 09:00:00+00:00'), ('b', 'b', '2', '2026-08-21 09:00:00+00:00', '2026-08-21 09:00:00+00:00'); \
             INSERT INTO mail_sends (user_id, sent_at) VALUES ('a', '2026-08-21 09:00:00+00:00'), ('b', '2026-08-21 09:00:00+00:00');",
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
    fn test_migration_0003_rewrites_every_instant_column() {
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
            assert_eq!(apply_outstanding(&tx, &MIGRATIONS[..3]).unwrap(), 1);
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
    fn test_migration_0003_fails_and_changes_nothing_on_an_unreadable_instant() {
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
                assert_eq!(version, 2);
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

    #[tokio::test]
    async fn test_timestamp_columns_order_chronologically_as_text() {
        use jiff::Timestamp;
        use shared_instant::utc_millis;

        let db = test_db("timestamp-order").await;
        let base: Timestamp = "2026-08-21T10:00:00Z".parse().unwrap();
        let later: Timestamp = "2026-08-21T11:00:00Z".parse().unwrap();
        let much_later: Timestamp = "2026-12-01T09:00:00Z".parse().unwrap();

        db.write(move |tx| {
            tx.execute(
                "INSERT INTO users (id, email, email_normalized, name, created_at) \
                 VALUES ('u1', 'a@x.test', 'a@x.test', 'A', ?1)",
                rusqlite::params![utc_millis(base)],
            )?;
            for (id, expires) in [("s1", base), ("s2", later), ("s3", much_later)] {
                tx.execute(
                    "INSERT INTO sessions (id, user_id, created_at, last_seen_at, expires_at) \
                     VALUES (?1, 'u1', ?2, ?2, ?3)",
                    rusqlite::params![id, utc_millis(base), utc_millis(expires)],
                )?;
            }
            Ok(())
        })
        .await
        .expect("write should succeed");

        let live: Vec<String> = db
            .read(move |conn| {
                let mut stmt = conn.prepare("SELECT id FROM sessions WHERE expires_at > ?1 ORDER BY expires_at")?;
                let rows = stmt.query_map(rusqlite::params![utc_millis(later)], |row| row.get(0))?;
                rows.collect()
            })
            .await
            .expect("read should succeed");
        assert_eq!(live, vec!["s3".to_string()], "only the session past `later` is live");
    }
}
