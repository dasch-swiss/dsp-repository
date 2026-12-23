# Editor Persistence

How the editor stores its working state: two SQLite databases, one per capability, behind the repository ports `identity-core` and `editor-core` declare. The decision that nothing in them is irreplaceable is `areas/deposit/ADR-0001`; the decision to keep one database file per capability is `areas/deposit/ADR-0004`, "Two databases".

Two SQLite databases, `identity.sqlite` and `editor.sqlite`, `rusqlite` with the `bundled` feature: the amalgamation is compiled by `cc` into the binary, which is what keeps the static musl image self-contained. `identity-core` and `editor-core` own the records and one repository trait per aggregate; `identity-store` implements identity's four against `identity.sqlite` and `editor-store` the editor's five against `editor.sqlite`, so handlers depend on the ports and not on the driver. Each store crate has its own copy of the pool module, its own migration module and its own baseline, and neither depends on the other.

`rusqlite` is pinned to **0.38, not 0.40**, because `deadpool-sqlite` 0.13 (the latest) requires `rusqlite ^0.38` and the two cannot coexist: `libsqlite3-sys` 0.36 and 0.38 both declare `links = "sqlite3"`, so Cargo and Bazel's crate universe refuse to link both. Bump the pair together once `deadpool-sqlite` tracks 0.40.

## Two pools, and what that buys

Each store's `Database` holds a **writer** pool of exactly one connection and a **reader** pool of several. The split makes two rules structural instead of conventional:

- Reader connections carry `query_only=ON`, set in the pool's per-connection init hook, so a write cannot go through `Database::read`. The only way to write is `Database::write`, and that always opens `BEGIN IMMEDIATE` — after which SQLite guarantees nothing up to the matching `COMMIT` returns `SQLITE_BUSY`. A deferred `BEGIN` takes a read lock and can fail to upgrade it at the first write, which surfaces only under concurrency, as `database is locked`, and looks like something `busy_timeout` should fix.
- SQLite allows one writer at a time regardless, so a second writer connection would move the queue out of the pool (a bounded, observable wait) and into SQLite. One writer connection means writes serialise in the pool.

`rusqlite::Connection` is `!Sync`. `deadpool-sqlite` keeps each connection on a thread of its own and only lends it inside an `interact` closure, so the connection cannot escape, no `.await` can happen while it is held, and there is no `Mutex` guard to hold across one. `pool.get()` is async, so nothing blocks a Tokio worker either. The same shape is why no read transaction outlives a call, which would otherwise starve WAL checkpointing and let `-wal` grow without bound.

## PRAGMAs

All of them are applied in each pool's `post_create` hook, not once after the pool is built: everything except `journal_mode` is per-connection state, so central setup would leave every connection after the first at `busy_timeout=0` and `foreign_keys=OFF` while the code read as though they were configured. `foreign_keys` is set only by `identity-store`, whose four internal foreign keys need it; the editor schema has no foreign keys. It is a documented **silent no-op inside a transaction**, so it must never be set from a migration — `ON DELETE CASCADE` would never fire, orphaned `sessions` would accumulate against deleted `users`, and an integrity check would pass because the constraint was never enforced.

File databases get `journal_mode=WAL` and `synchronous=NORMAL`; in-memory databases get neither, WAL being a file-database mode.

## Schema

Each store has a forward-only list of statement batches guarded by its own `PRAGMA user_version`, applied at startup — no migration framework and no added dependency. Everything runs in one `BEGIN IMMEDIATE` transaction including the version bump, so a crash part-way leaves the database at the version it started from. A database reporting a *higher* version than the build knows stops startup, naming the database: that is a rollback to an older image, and running anyway would query columns that do not exist.

`identity.sqlite` holds `users`, `user_groups`, `user_shortcodes`, `sessions`, `login_codes` and `mail_sends`, with five internal foreign keys (four `ON DELETE CASCADE`, and `mail_sends.user_id` `ON DELETE SET NULL`). `editor.sqlite` holds `drafts`, `submissions`, `review_rounds`, `approved_records`, `entity_proposals` and `created_projects`. All tables are `STRICT`, each file created by its store's baseline migration, `areas/deposit/identity/store/src/migrations/0001_initial.sql` and `areas/deposit/editor/store/src/migrations/0001_initial.sql`. Their comments carry the reason for each column and index.

The editor's schema has no foreign keys, because it cannot reference a table in another file (`areas/deposit/ADR-0004`, "Two databases"). The eight account columns, `drafts.updated_by`, `submissions.submitted_by` and `reviewed_by`, `review_rounds.actor`, `approved_records.approved_by`, `entity_proposals.proposed_by` and `decided_by`, and `created_projects.created_by`, are plain `TEXT`, the first seven with their indexes. Deleting an account leaves its id behind, naming no account; pages resolve names through identity and render a miss as unknown.

**Every schema change is a forward migration** (`0002_*`, …) under the same mechanism, **and a merged migration is never edited**, both `0001` files included. Deployed databases have run every merged migration and the `user_version` guard never re-runs one, so an edit would leave them on the old shape without an error, and the new code would fail at its first query that touches the change. Each store's `schema.rs` pins the sha256 of every merged migration in a test that fails on such an edit; a new migration appends its hash in the same change. Resetting the database on each schema change instead was considered and rejected: the database holds nothing irreplaceable (see [Operations](./operations.md#backups)), but production keeps it on a volume, and a reset would log everyone out, discard unsubmitted drafts and in-flight reviews, and make RDU re-create every depositor account.

Every instant column holds one text, `2026-08-21T10:00:00.123Z`: UTC, cut to the millisecond, always 24 characters, written with `shared_instant::utc_millis`. SQL compares and sorts these columns as text, so two formats in one column would sort wrongly. The comments in the `0001` files describe the text before `identity.sqlite`'s `0003_instants_in_utc_millis.sql` and `editor.sqlite`'s `0002_instants_in_utc_millis.sql`, `2026-08-21 10:00:00.123456+00:00`. Those two migrations rewrite every instant column, cutting the digits after the millisecond first because SQLite's `strftime` rounds. A text that is not a time stops the migration, and the server with it, and the database stays as it was. A test in each `schema.rs` compares the list of instant columns with the schema.

`drafts`, `submissions` and `approved_records` carry their body as an opaque JSON `payload` string. It holds a serialized `editor_core::draft::ProjectDraft`, which is `#[serde(transparent)]` over the project's members, so the column already contains the project object and needs no migration to become typed; the persistence layer never interprets it.

### Changing a table that others reference

`identity.sqlite`'s `0002_user_groups.sql` replaces `users.role` with `user_groups`, one row per group an account holds (`'depositor'`, `'staff'` or `'rdu'`, a `CHECK`, primary key `(user_id, "group")`, `ON DELETE CASCADE`). It creates the table, copies each account's role into it, and removes the column with `ALTER TABLE users DROP COLUMN role`, which rewrites `users` in place.

Four tables reference `users`, so the obvious alternative, the textbook rebuild, loses data here without an error:

- **Create `users_new`, copy, drop `users`, rename.** The migration runs on a connection with `foreign_keys` on, so `DROP TABLE users` is an implicit `DELETE FROM users`: it cascades away every session, login code and assigned project and nulls `mail_sends.user_id`. `PRAGMA foreign_keys = OFF` would be the textbook fix, and is a silent no-op inside the runner's transaction (see PRAGMAs above).
- **Rename `users` to `users_old` first.** SQLite rewrites the children's `REFERENCES` to `users_old`, so they point at the table about to be dropped.

`DROP COLUMN` drops nothing and fires no `ON DELETE` action. It refuses a column that is indexed, unique, a key or named by another constraint; `role` is none of these, its own `CHECK` going with it. It also removes the comment that followed the column in 0001's DDL, so `sqlite_schema` no longer carries it. A table change that `DROP COLUMN` or `ADD COLUMN` cannot make needs the children set aside first: copied into `TEMP` tables, dropped, and recreated after the rebuild.

`schema.rs`'s tests hold 0002 to that: every row, session, code, assignment and mail send survives the upgrade, each role becomes its group, every constraint and delete action holds, and the upgraded schema equals 0001's without the column, plus `user_groups`. An image older than 0002 refuses a database that has run it (the `user_version` guard above), so a rollback across it needs a copy taken before the deploy, or a fix forward ([Operations](./operations.md#backups)).

## In-memory variant

Selected by leaving `EDITOR_DB_DIR` unset, which is the default, and it gives two named databases, `identity` and `editor` (see [Operations](./operations.md#database) for why that is also the preview-safety default). Each is a **named shared-cache URI** (`file:<name>?mode=memory&cache=shared`), never bare `:memory:`: every `:memory:` database is distinct and visible only to the connection that opened it, so each pooled connection would get its own empty copy, and with a writer/reader split readers could never see anything the writer wrote. The symptom is `no such table` that comes and goes with pool timing and test order, which reads exactly like a migration bug. Tests use a distinct name per store each, because a shared-cache in-memory database is scoped to the process and parallel test threads share one.

## The draft's storage key folds case

`drafts.shortcode` is an exact-match column, while `PublishedProjects::get` and `Actor::may_reach` both fold ASCII case — the published set mixes `080C` with `0801a`, so a link typed either way reaches the same project. Keying a draft on the path segment as typed would therefore give `/editor/projects/080c` and `/editor/projects/080C` a **row each** for one project, and two people editing it would each keep half the edits with nothing to say so. The section handler folds, in one named place, and `is_valid_shortcode` admits only ASCII alphanumerics so the fold is total and agrees with the other two by construction.
