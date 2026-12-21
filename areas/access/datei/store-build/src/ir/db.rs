//! The writes of `ir/db`; its reads are `datei_store`'s.

use std::path::Path;

use datei_ports::Shortcode;
pub use datei_store::ir::db::*;
use rusqlite::{params, Connection, OptionalExtension};

use super::cancel::Cancel;
use super::error::IrError;
use super::schema::init_schema;
use super::types::{PointerConfig, SourceFileId, ViewId, WhitespaceConfig};
use super::view_files::ViewFileKind;
use crate::files::LogicalPath;

/// Refresh the query planner's statistics for `conn`.
///
/// Without `sqlite_stat1` the planner has no row estimates and misplans
/// the chunk path: `milestones_in_file` (`route.rs`) walks every node of
/// a file through `idx_nodes_source_doc_order` filtering `element_name`
/// per row, rather than seeking `idx_nodes_source_element_name`.
///
/// The `0x10002` mask is `ANALYZE` the tables that need it (`0x00002`) plus
/// "check every table" (`0x10000`). A table needs it when it or one of
/// its indexes has no `sqlite_stat1` row, or its row count changed about
/// tenfold since its last analysis; without `0x10000` only the tables
/// this connection has queried are checked, and the connections this is
/// called on have queried none. The mask leaves out `0x00010`, so no
/// `analysis_limit` bounds the analysis (below).
///
/// ⚠️ Only correct alongside `idx_nodes_file_root` (`schema.rs`).
/// Statistics without that index make `file_root` / `file_root_full`
/// seek `idx_nodes_parent_ord`, which holds one row per file and so
/// scans every file's root per lookup. The index and this call ship
/// together or not at all; `tests/planner_statistics.rs` pins both.
///
/// Analysis is left unbounded. A bounded `analysis_limit` returns in
/// well under a second but samples too shallowly to give
/// `milestones_in_file` a good plan — so the full pass is the only
/// useful one, and on a multi-GB IR it costs tens of seconds.
///
/// That cost is why callers run this **after** their lifecycle
/// transaction has committed, via [`optimize_at`]: it writes
/// `sqlite_stat1`, and holding the project's write lock for the
/// duration would block every other lifecycle operation.
/// `rebuild_project_derived` is the deliberate exception — it rebuilds
/// route maps in the same transaction and so needs current statistics
/// before that loop runs.
pub fn optimize(conn: &Connection) -> Result<(), IrError> {
    optimize_with(conn, Cancel::NEVER)
}

/// [`optimize`], asking `cancel` before each index it analyses.
///
/// The debug bit (`0x00001`) makes `PRAGMA optimize` list the `ANALYZE "main"."<table>"`
/// statements it would run instead of running them; [`analyse_table`] runs each listed table, and
/// a statement of another shape runs as listed.
pub fn optimize_with(conn: &Connection, cancel: Cancel<'_>) -> Result<(), IrError> {
    for statement in planned_analyses(conn)? {
        match analysed_table(&statement) {
            Some(table) => analyse_table(conn, &table, cancel)?,
            None => {
                cancel.check()?;
                conn.execute_batch(&statement)?;
            }
        }
    }
    Ok(())
}

/// The statements `PRAGMA optimize` with the [`optimize`] mask would run.
fn planned_analyses(conn: &Connection) -> Result<Vec<String>, IrError> {
    Ok(conn
        .prepare("PRAGMA optimize(0x10003)")?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?)
}

/// Writes the statistics `ANALYZE "main"."<table>"` writes, one index at a time, asking `cancel`
/// before each.
///
/// Analysing one index replaces only that index's rows, so the table's rows in `sqlite_stat1` and
/// `sqlite_stat4` are deleted first. Analysing the table also writes a row without an index when no
/// index covers every row, which analysing its indexes never does: such a table, without an index
/// or with partial ones only, is analysed whole.
fn analyse_table(conn: &Connection, table: &str, cancel: Cancel<'_>) -> Result<(), IrError> {
    let indexes: Vec<(String, bool)> = conn
        .prepare("SELECT name, partial FROM pragma_index_list(?1)")?
        .query_map([table], |r| r.get(0).and_then(|name| Ok((name, r.get(1)?))))?
        .collect::<Result<_, _>>()?;
    if indexes.iter().all(|(_, partial)| *partial) {
        cancel.check()?;
        conn.execute_batch(&format!("ANALYZE \"main\".{}", quoted(table)))?;
        return Ok(());
    }
    for stat in ["sqlite_stat1", "sqlite_stat4"] {
        let exists: bool = conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM main.sqlite_master WHERE type = 'table' AND name = ?1)",
            [stat],
            |r| r.get(0),
        )?;
        if exists {
            conn.execute(&format!("DELETE FROM \"main\".{stat} WHERE tbl = ?1"), [table])?;
        }
    }
    for (index, _) in indexes {
        cancel.check()?;
        conn.execute_batch(&format!("ANALYZE \"main\".{}", quoted(&index)))?;
    }
    Ok(())
}

/// The table of an `ANALYZE "main"."<table>"` statement.
fn analysed_table(statement: &str) -> Option<String> {
    let quoted = statement.strip_prefix("ANALYZE \"main\".\"")?.strip_suffix('"')?;
    Some(quoted.replace("\"\"", "\""))
}

fn quoted(identifier: &str) -> String {
    format!("\"{}\"", identifier.replace('"', "\"\""))
}

/// Bring an existing IR database's indexes in line with the current
/// schema, then reclaim the freed pages and refresh planner statistics.
/// Returns the names it dropped.
///
/// Reconciliation is two-way. `init_schema` is run unconditionally
/// rather than relying on `IrDb::open`: `bootstrap` skips it when the
/// on-disk `user_version` already matches `SCHEMA_VERSION`, which is
/// the steady state here, so an index the schema declares but the file
/// lacks would otherwise never be restored — and `optimize` below would
/// then write statistics that mis-plan without it (see [`optimize`]).
///
/// The declared set comes from a freshly initialised in-memory
/// database, so it is SQLite's own reading of `SCHEMA_DDL` rather than a
/// second list that could drift from it.
///
/// A maintenance verb, not something `IrDb::open` does: `VACUUM`
/// rewrites the whole file, so it needs room for a second copy of it,
/// and a full re-analysis costs tens of seconds on a large corpus. The
/// caller holds the project's write lock throughout.
pub fn reindex_to_schema(db_path: &Path) -> Result<Vec<String>, IrError> {
    // What a fresh database of the current schema carries.
    let declared: std::collections::BTreeSet<String> = {
        let reference = IrDb::open_in_memory()?;
        let names = on_disk_index_names(reference.conn())?;
        reference.close()?;
        names.into_iter().collect()
    };

    let mut db = IrDb::open(db_path)?;
    init_schema(db.conn_mut())?;

    let mut dropped = Vec::new();
    for name in on_disk_index_names(db.conn())? {
        if declared.contains(&name) {
            continue;
        }
        // Identifier, so it cannot be bound as a parameter. Anything
        // outside the shape this schema uses is left alone rather than
        // interpolated — an unrecognised name fails safe.
        if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            continue;
        }
        db.conn().execute(&format!("DROP INDEX IF EXISTS \"{name}\""), [])?;
        dropped.push(name);
    }

    // VACUUM cannot run inside a transaction; it reclaims the pages the
    // drops freed. The statistics then describe the new index set.
    db.conn_mut().execute_batch("VACUUM;")?;
    optimize(db.conn())?;
    db.close()?;
    Ok(dropped)
}

/// Run [`optimize`] on a connection of its own, opened at `db_path`.
///
/// The statistics write needs no atomicity with the load that
/// preceded it, and running it inside that load's transaction would
/// hold the project's write lock for the duration of a full index
/// analysis. Callers invoke this once the lifecycle transaction has
/// committed and its lock is released.
pub fn optimize_at(db_path: &Path) -> Result<(), IrError> {
    let db = IrDb::open(db_path)?;
    optimize(db.conn())?;
    db.close()
}

// ===== In-conn helpers for lifecycle hooks =============================
//
// These mirror the existing `&mut self` methods on `IrDb` (above) but
// take a `&Connection` that is already inside an open transaction
// (typically `LifecycleTx`'s `BEGIN IMMEDIATE`). Lifecycle hooks call
// these inside `IrDb::with_lifecycle_tx`.
//
// Why not just call `&mut self` methods? Those would conflict with the
// open transaction on the same connection — `rusqlite` would panic or
// surface a nested-transaction error. The in-conn variants share their
// statements with whichever transaction is currently open.

/// In-transaction variant of [`IrDb::register_source_file`].
///
/// Caller must guarantee that `conn` is inside an open transaction
/// (typically `LifecycleTx`'s `BEGIN IMMEDIATE`). Returns the existing
/// row id if the path was already registered; otherwise inserts a new
/// row with `registered = 1`.
///
/// # Source-file columns
///
/// - `original_path` is the file's logical path, relative to the edition's root (e.g.
///   `chapters/ch1/intro.xml`). This is the only writer of the column. The column is `UNIQUE` so
///   re-uploading the same path hits the UPDATE branch.
/// - `storage_path` is where the file's bytes are read from; it may be an absolute filesystem path,
///   so it is not a logical path.
/// - `category` is one of `ViewFileKind::{Tei, Odd, Css}`. A row whose `original_path` is already
///   registered with a different category surfaces as [`IrError::SourceFileCategoryConflict`] —
///   this lets the higher-level reconcile path abort the whole upload batch atomically without
///   first asking the storage layer to move files.
pub fn register_source_file_in_conn(
    conn: &Connection,
    original_path: &LogicalPath,
    storage_path: &str,
    category: ViewFileKind,
) -> Result<SourceFileId, IrError> {
    let original_path = original_path.as_str();
    let cat_sql = category.as_sql();
    let existing: Option<(i64, String)> = conn
        .query_row(
            "SELECT id, category FROM source_files WHERE original_path = ?1",
            params![original_path],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    if let Some((id, existing_category)) = existing {
        if existing_category != cat_sql {
            return Err(IrError::SourceFileCategoryConflict {
                original_path: original_path.to_string(),
                existing_category,
                requested_category: cat_sql.to_string(),
            });
        }
        conn.execute(
            "UPDATE source_files SET storage_path = ?1, registered = 1 WHERE id = ?2",
            params![storage_path, id],
        )?;
        return Ok(SourceFileId(id));
    }
    conn.execute(
        "INSERT INTO source_files(original_path, storage_path, category, registered) \
         VALUES(?1, ?2, ?3, 1)",
        params![original_path, storage_path, cat_sql],
    )?;
    Ok(SourceFileId(conn.last_insert_rowid()))
}

/// Insert a new `views` row with the given label. Post-v8 views are
/// id-only addressable: every call creates a new row. The internal
/// `views.name` column is set to the deterministic id-string
/// `view-{rowid}` so existing downstream joins (output_assets, …) keep working with the same opaque
/// key.
///
/// Two-step insert (`INSERT` then `UPDATE name = 'view-{id}'`) is
/// the cleanest way to derive the id-string without an extra SELECT
/// or a separate "name generator" path; SQLite assigns the rowid on
/// the first INSERT.
///
/// Caller must already hold a transaction on `conn`.
pub fn insert_view_in_conn(conn: &Connection, label: &str) -> Result<ViewId, IrError> {
    // Single-stage insert: SQLite returns the new `id` via the
    // `RETURNING` clause, and we derive a tentative unique `name`
    // (`'placeholder-' || hex(randomblob(8))`) inline so the
    // UNIQUE(name) index in the views table is honoured even if
    // multiple inserts happen in the same transaction.
    let id: i64 = conn.query_row(
        "INSERT INTO views(name, label) \
         VALUES('placeholder-' || lower(hex(randomblob(8))), ?1) \
         RETURNING id",
        params![label],
        |row| row.get(0),
    )?;
    // Backfill `name` with the deterministic id-string. The unique
    // index permits this because the row's previous random name was
    // distinct from every other row's.
    let name = format!("view-{id}");
    conn.execute("UPDATE views SET name = ?1 WHERE id = ?2", params![name, id])?;
    super::view_config::write_new_view_defaults_in_conn(conn, ViewId(id))?;
    Ok(ViewId(id))
}

/// Compatibility shim — keep the older name for callers (importers,
/// tests) that still phrase view creation as "ensure". Post-v8 this is
/// identical to `insert_view_in_conn`: a fresh row each call.
pub fn ensure_view_in_conn(conn: &Connection, label: &str) -> Result<ViewId, IrError> {
    insert_view_in_conn(conn, label)
}

/// Insert a new `views` row with both `name` and `label` set
/// explicitly. Used by the rich view-create lifecycle handler, where the
/// slug (`name`) is derived from the operator's `label` and is
/// independent of it.
///
/// Unlike [`insert_view_in_conn`], the `name` column is supplied by
/// the caller (typically the validated form `name` field) rather
/// than synthesised from the rowid. A reserved name (see
/// [`is_reserved_view_name`]) is refused with
/// [`IrError::ReservedViewName`] before any insert. A `UNIQUE`
/// constraint failure on `views.name` surfaces as
/// [`IrError::SlugCollision { existing_kind: "view", ... }`] so the
/// HTTP layer can render a clean 409.
///
/// Caller must already hold a transaction on `conn`.
pub fn ensure_view_with_name_in_conn(conn: &Connection, name: &str, label: &str) -> Result<ViewId, IrError> {
    use rusqlite::ErrorCode;
    if is_reserved_view_name(name) {
        return Err(IrError::ReservedViewName { name: name.to_string() });
    }
    match conn.execute("INSERT INTO views(name, label) VALUES(?1, ?2)", params![name, label]) {
        Ok(_) => {
            let view_id = ViewId(conn.last_insert_rowid());
            super::view_config::write_new_view_defaults_in_conn(conn, view_id)?;
            Ok(view_id)
        }
        Err(rusqlite::Error::SqliteFailure(err, _)) if err.code == ErrorCode::ConstraintViolation => {
            Err(IrError::SlugCollision { slug: name.to_string(), existing_kind: "view".to_string() })
        }
        Err(other) => Err(IrError::Sqlite(other)),
    }
}

/// Update `views.label` to `new_label` for the row identified by
/// `view_id`. Returns `Ok(true)` iff the row's `label` actually
/// changed (i.e. was different from `new_label`), `Ok(false)` when
/// the value was already current.
///
/// This is the "change-detect" sibling to `view_config::set` for the
/// `views.label` column: a caller reads the returned
/// flag to decide whether to bump `views.cache_generation`. Keeping
/// the predicate inside the SQL (`WHERE label <> ?1`) means the
/// caller never needs an extra read round-trip.
///
/// Caller must already hold a transaction on `conn`. Returns
/// `IrError::Sqlite(QueryReturnedNoRows)` if `view_id` does not
/// exist — same convention as
/// [`super::lifecycle::LifecycleTx::bump_view_cache_generation`].
pub fn set_view_label_in_conn(conn: &Connection, view_id: ViewId, new_label: &str) -> Result<bool, IrError> {
    // First confirm the view row exists. The conditional UPDATE
    // below cannot distinguish "no row matched the id" from "the
    // value was already current", so we probe explicitly.
    let existing: Option<String> = conn
        .query_row("SELECT label FROM views WHERE id = ?1", params![view_id.0], |r| r.get(0))
        .optional()?;
    let existing = existing.ok_or_else(|| IrError::Sqlite(rusqlite::Error::QueryReturnedNoRows))?;
    if existing == new_label {
        return Ok(false);
    }
    let n = conn.execute("UPDATE views SET label = ?1 WHERE id = ?2", params![new_label, view_id.0])?;
    // n must be 1 here because the existence probe above succeeded
    // and `views.id` is the primary key.
    debug_assert_eq!(n, 1, "set_view_label_in_conn: expected exactly 1 row updated, got {n}");
    Ok(true)
}

/// Empty the search index, the field values and the prepared navigation
/// when any is built.
///
/// All are built from the loaded rows, so every writer of loaded rows
/// calls this: the file load, the deletion of a source file, the project
/// wipe, the configuration apply, and the image map load, clear and
/// resolve (`ir::image_map`, `ir::image_resolve`). A change to the loaded rows therefore
/// leaves all missing; for the prepared navigation that also keeps the
/// presenter, which trusts a bundle's preparation, from serving rows of
/// changed content.
pub fn clear_built_indexes(conn: &Connection) -> Result<(), IrError> {
    let built: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM search_index_meta) \
             OR EXISTS (SELECT 1 FROM field_meta) \
             OR EXISTS (SELECT 1 FROM nav_prepared_meta)",
        [],
        |r| r.get(0),
    )?;
    if built {
        super::search_index::clear(conn)?;
        super::fields_index::clear(conn)?;
        super::nav_prepared::clear(conn)?;
    }
    Ok(())
}

/// Hard-delete a `source_files` row.
///
/// FK cascade clears dependent rows in this order: `nodes` (→
/// cascade to `attributes`, `ref_edges`, `image_anchor`), `pending_pointers`,
/// `prefix_defs`; the images no other file's anchors bind are removed
/// after. Cascade only fires when the connection has `foreign_keys = ON`,
/// which `IrDb::open`'s `CONNECTION_PRAGMAS` guarantees.
///
/// It empties the search index and the field values first
/// ([`clear_built_indexes`]), whether or not the row exists. Returns the
/// number of source_files rows deleted (0 or 1) so callers can log.
pub fn delete_source_file(conn: &Connection, sf_id: SourceFileId) -> Result<usize, IrError> {
    clear_built_indexes(conn)?;
    let images = super::image_resolve::images_of_file(conn, sf_id)?;
    let deleted = conn.execute("DELETE FROM source_files WHERE id = ?1", params![sf_id.0])?;
    super::image_resolve::remove_unbound(conn, &images)?;
    Ok(deleted)
}

/// Wipe all derived IR data (reload).
///
/// Deletes every row in the project's derived tables — `nodes`,
/// `attributes`, `route_map`, `element_section_membership`,
/// `slot_relocation_membership`, `output_assets`, `pending_pointers`,
/// `ref_edges`, `prefix_defs`, `image` — and clears the `loaded_at` /
/// `content_hash` columns on `source_files`. The
/// `source_files` rows themselves are PRESERVED so the bindings in
/// `view_files` continue to resolve.
///
/// Tables explicitly preserved: `views`, `view_files`, `view_config`.
/// They are the operator-authored state that survives a reload.
///
/// Most child tables have `ON DELETE CASCADE` from `nodes` or
/// `source_files`, but we issue explicit DELETEs anyway:
///
///  1. The order matters for FK enforcement when CASCADE chains span multiple tables (route_map →
///     nodes → attributes, etc.).
///  2. Explicit DELETEs are observable in row counts, which the reload acceptance test asserts
///     against.
///  3. We do NOT delete `source_files` rows (the view bindings would break), so we must clear the
///     derived data anchored on them manually rather than relying on CASCADE-from-source_files.
///
/// All deletes run inside the caller's transaction; on rollback the
/// project is left untouched.
pub fn wipe_project_derived_data_in_conn(conn: &Connection) -> Result<(), IrError> {
    // Order: deepest-derived first to avoid FK violations.
    //
    // - `route_map` references `nodes(id)` (no CASCADE), so it must go before `nodes`.
    // - `ref_edges` references `nodes(id)` ON DELETE CASCADE/SET NULL; we delete explicitly to
    //   surface the row count.
    // - `pending_pointers` references `nodes(id)` ON DELETE CASCADE (and `source_files` ON DELETE
    //   CASCADE).
    // - `attributes` references `nodes(id)` ON DELETE CASCADE.
    // - `nodes` cascades from `source_files`, but we keep the source rows, so wipe `nodes`
    //   directly.
    // - `output_assets` references `views(id)` ON DELETE CASCADE; we keep the views, so wipe
    //   directly.
    // - `element_section_membership` references `views(id)` ON DELETE CASCADE; keeping the views
    //   means the `DELETE FROM nodes` above does not reach it, so wipe directly — otherwise a view
    //   whose reload fails would keep pre-reload section rows while its `nodes` are gone.
    // - `prefix_defs` cascades from `source_files`; same reason.
    // - the search index and the field values hold node ids.
    // - `image` is derived from `nodes` and the image maps, whose rows stay; its anchors cascade.
    clear_built_indexes(conn)?;
    super::image_resolve::remove_all(conn)?;
    conn.execute("DELETE FROM route_map", [])?;
    conn.execute("DELETE FROM ref_edges", [])?;
    conn.execute("DELETE FROM pending_pointers", [])?;
    conn.execute("DELETE FROM attributes", [])?;
    conn.execute("DELETE FROM nodes", [])?;
    conn.execute("DELETE FROM output_assets", [])?;
    conn.execute("DELETE FROM element_section_membership", [])?;
    conn.execute("DELETE FROM slot_relocation_membership", [])?;
    conn.execute("DELETE FROM prefix_defs", [])?;
    // Clear load markers on source_files; the rows themselves stay.
    conn.execute("UPDATE source_files SET loaded_at = NULL, content_hash = NULL", [])?;
    Ok(())
}

/// In-transaction variant of [`IrDb::set_pointer_config`].
///
/// Upserts the `project_meta.pointer_config_json` row. Does NOT rebuild
/// derived data; the lifecycle hook calls
/// [`crate::ir::resolve::rebuild_after_pointer_config_change_in_conn`]
/// inside the same transaction afterwards.
pub fn set_pointer_config_in_conn(conn: &Connection, cfg: &PointerConfig) -> Result<(), IrError> {
    let s = serde_json::to_string(cfg)?;
    conn.execute(
        "INSERT INTO project_meta(key, value) VALUES('pointer_config_json', ?1) \
         ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        params![s],
    )?;
    Ok(())
}

/// In-transaction variant of [`IrDb::set_whitespace_config`].
///
/// Upserts the `project_meta.whitespace_config_json` row. Touches NO
/// other tables — reloading source files is required to apply the
/// new configuration to the `nodes` rows.
pub fn set_whitespace_config_in_conn(conn: &Connection, cfg: &WhitespaceConfig) -> Result<(), IrError> {
    super::spacing::compile(&cfg.overrides)?;
    let s = serde_json::to_string(cfg)?;
    conn.execute(
        "INSERT INTO project_meta(key, value) VALUES('whitespace_config_json', ?1) \
         ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        params![s],
    )?;
    Ok(())
}

/// The writes of this module over [`IrDb`].
pub trait IrDbWrites {
    /// Persist a new pointer configuration. Does **not** rebuild any
    /// derived data; that is the responsibility of
    /// `rebuild_after_pointer_config_change`.
    fn set_pointer_config(&mut self, cfg: &PointerConfig) -> Result<(), IrError>;

    /// Persist the adopted-fonts list on this handle.
    fn set_adopted_fonts(&mut self, fonts: &[String]) -> Result<(), IrError>;

    /// Persist the adopted-fonts list.
    fn set_adopted_fonts_in_conn(conn: &Connection, fonts: &[String]) -> Result<(), IrError>;

    /// Store the project's chrome theme as TOML text.
    fn set_theme_toml_in_conn(conn: &Connection, theme: &toml::Table) -> Result<(), IrError>;

    /// Validate and persist the search profile as canonical TOML.
    fn set_search_profile_in_conn(
        conn: &Connection,
        profile: &crate::ir::search_profile::SearchProfile,
    ) -> Result<(), IrError>;

    /// Validate and persist the project's realisations as JSON.
    fn set_realisations_in_conn(
        conn: &Connection,
        realisations: &[datei_core::config::realisation::Realisation],
    ) -> Result<(), IrError>;

    /// Validate and persist the project's search dimensions, in list order.
    /// A list that leaves out a dimension a stored grouping still names is
    /// refused, as is one whose values in the searched views break a limit
    /// ([`crate::ir::search_query::dimension_problems`]).
    fn set_search_dimensions_in_conn(
        conn: &Connection,
        dimensions: &[crate::ir::search_dimensions::Dimension],
    ) -> Result<(), IrError>;

    /// [`Self::set_search_dimensions_in_conn`] without the limits on the
    /// values: an applied configuration reports them instead.
    fn set_search_dimensions_unchecked_in_conn(
        conn: &Connection,
        dimensions: &[crate::ir::search_dimensions::Dimension],
    ) -> Result<(), IrError>;

    fn write_search_dimensions(
        conn: &Connection,
        dimensions: &[crate::ir::search_dimensions::Dimension],
    ) -> Result<(), IrError>;

    /// Persist a new whitespace configuration. Does **not** modify any
    /// `nodes` rows; reloading source files is required to apply
    /// the new configuration.
    fn set_whitespace_config(&mut self, cfg: &WhitespaceConfig) -> Result<(), IrError>;

    /// Persist the publisher-levels flag on this handle. Does **not**
    /// reload; the new value takes effect on the project's next
    /// load. Mirrors [`Self::set_whitespace_config`].
    fn set_publisher_levels_enabled(&mut self, enabled: bool) -> Result<(), IrError>;

    /// Persist the publisher-levels flag. Does **not** reload;
    /// the new value takes effect on the next load of the project.
    fn set_publisher_levels_enabled_in_conn(conn: &Connection, enabled: bool) -> Result<(), IrError>;

    /// Persist the view filter's heading.
    fn set_view_filter_label_in_conn(conn: &Connection, label: &str) -> Result<(), IrError>;

    /// Persist the project's DSP Shortcode.
    fn set_shortcode_in_conn(conn: &Connection, shortcode: &Shortcode) -> Result<(), IrError>;

    /// Mark this project as *restored* — its configuration was reloaded
    /// onto a loaded snapshot rather than freshly loaded. Extraction
    /// and the extracted CSS snapshot are products of the loading
    /// workflow; a restored project has no source assets on disk to
    /// re-extract from, so the extracted-reset affordances are withheld
    /// once this flag is set. Set inside `apply_config`, never on the load path.
    fn set_provenance_restored_in_conn(conn: &Connection) -> Result<(), IrError>;

    // ----- Source files -------------------------------------------------

    /// Register (or re-register) a source file by its byte-exact
    /// `original_path`. Returns the existing row id if the path was
    /// already registered.
    ///
    /// Re-registration sets `registered=1` again — useful after a
    /// `deregister_source_file` call. The on-disk source XML is never
    /// modified.
    ///
    /// `original_path` is the file's logical path, relative to the
    /// edition's root; `category` is the typed file class. See
    /// [`register_source_file_in_conn`] for the
    /// full semantics including category-conflict handling.
    fn register_source_file(
        &mut self,
        original_path: &LogicalPath,
        storage_path: &str,
        category: ViewFileKind,
    ) -> Result<SourceFileId, IrError>;

    /// Mark a source file as deregistered. Rows it owns are NOT deleted;
    /// `ref_edges` referencing it become unresolved on the next resolve
    /// pass.
    fn deregister_source_file(&mut self, original_path: &str) -> Result<(), IrError>;

    // ----- Views --------------------------------------------------------

    /// Insert a new `views` row with the given label and return its id.
    ///
    /// Post-v8 views are id-only addressable. The `label` is a free-form
    /// human-visible string with no uniqueness contract. The internal
    /// `views.name` column is preserved as an opaque deterministic
    /// id-string (`view-{rowid}`) so existing downstream joins
    /// (`output_assets`, …) keep working without their own migrations.
    ///
    /// There is no upsert key: every call creates a new view.
    fn ensure_view(&mut self, label: &str) -> Result<ViewId, IrError>;

    /// Convenience helper to bind a single source file to a view
    /// without setting up a `LifecycleTx`. Intended for test scaffolding
    /// and small one-offs on a writable handle; production write paths should go
    /// through the lifecycle so the outer `BEGIN IMMEDIATE` covers the
    /// whole change.
    fn bind_view_file(
        &mut self,
        view_id: ViewId,
        source_file_id: SourceFileId,
        kind: super::view_files::ViewFileKind,
        sort_index: i32,
    ) -> Result<(), IrError>;
}

impl IrDbWrites for IrDb {
    /// Persist a new pointer configuration. Does **not** rebuild any
    /// derived data; that is the responsibility of
    /// `rebuild_after_pointer_config_change`.
    fn set_pointer_config(&mut self, cfg: &PointerConfig) -> Result<(), IrError> {
        let s = serde_json::to_string(cfg)?;
        self.conn().execute(
            "INSERT INTO project_meta(key, value) VALUES('pointer_config_json', ?1) \
             ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![s],
        )?;
        Ok(())
    }

    /// Persist the adopted-fonts list on this handle.
    fn set_adopted_fonts(&mut self, fonts: &[String]) -> Result<(), IrError> {
        Self::set_adopted_fonts_in_conn(self.conn(), fonts)
    }

    /// Persist the adopted-fonts list.
    fn set_adopted_fonts_in_conn(conn: &Connection, fonts: &[String]) -> Result<(), IrError> {
        let s = serde_json::to_string(fonts)?;
        conn.execute(
            "INSERT INTO project_meta(key, value) VALUES('adopted_fonts_json', ?1) \
             ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![s],
        )?;
        Ok(())
    }

    /// Store the project's chrome theme as TOML text.
    fn set_theme_toml_in_conn(conn: &Connection, theme: &toml::Table) -> Result<(), IrError> {
        conn.execute(
            "INSERT INTO project_meta(key, value) VALUES('theme_toml', ?1) \
             ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![toml::to_string(theme)?],
        )?;
        Ok(())
    }

    /// Validate and persist the search profile as canonical TOML.
    fn set_search_profile_in_conn(
        conn: &Connection,
        profile: &crate::ir::search_profile::SearchProfile,
    ) -> Result<(), IrError> {
        profile.validate()?;
        let s = profile.to_toml()?;
        conn.execute(
            "INSERT INTO project_meta(key, value) VALUES('search_profile_toml', ?1) \
             ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![s],
        )?;
        Ok(())
    }

    fn set_realisations_in_conn(
        conn: &Connection,
        realisations: &[datei_core::config::realisation::Realisation],
    ) -> Result<(), IrError> {
        datei_core::processing::realisation::validate(realisations).map_err(IrError::RealisationInvalid)?;
        let s = serde_json::to_string(realisations)
            .map_err(|e| IrError::InvalidConfig(format!("serialise realisations: {e}")))?;
        conn.execute(
            "INSERT INTO project_meta(key, value) VALUES('realisations_json', ?1) \
             ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![s],
        )?;
        Ok(())
    }

    /// Validate and persist the project's search dimensions, in list order.
    /// A list that leaves out a dimension a stored grouping still names is
    /// refused, as is one whose values in the searched views break a limit
    /// ([`crate::ir::search_query::dimension_problems`]).
    fn set_search_dimensions_in_conn(
        conn: &Connection,
        dimensions: &[crate::ir::search_dimensions::Dimension],
    ) -> Result<(), IrError> {
        Self::check_search_dimensions(conn, dimensions)?;
        if let Some(problem) = crate::ir::search_query::dimension_problems(conn, dimensions)?
            .into_iter()
            .next()
        {
            return Err(problem.into());
        }
        Self::write_search_dimensions(conn, dimensions)
    }

    /// [`Self::set_search_dimensions_in_conn`] without the limits on the
    /// values: an applied configuration reports them instead.
    fn set_search_dimensions_unchecked_in_conn(
        conn: &Connection,
        dimensions: &[crate::ir::search_dimensions::Dimension],
    ) -> Result<(), IrError> {
        Self::check_search_dimensions(conn, dimensions)?;
        Self::write_search_dimensions(conn, dimensions)
    }

    fn write_search_dimensions(
        conn: &Connection,
        dimensions: &[crate::ir::search_dimensions::Dimension],
    ) -> Result<(), IrError> {
        let s = serde_json::to_string(dimensions)?;
        conn.execute(
            "INSERT INTO project_meta(key, value) VALUES('search_dimensions_json', ?1) \
             ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![s],
        )?;
        Ok(())
    }

    /// Persist a new whitespace configuration. Does **not** modify any
    /// `nodes` rows; reloading source files is required to apply
    /// the new configuration.
    fn set_whitespace_config(&mut self, cfg: &WhitespaceConfig) -> Result<(), IrError> {
        set_whitespace_config_in_conn(self.conn(), cfg)
    }

    /// Persist the publisher-levels flag on this handle. Does **not**
    /// reload; the new value takes effect on the project's next
    /// load. Mirrors [`Self::set_whitespace_config`].
    fn set_publisher_levels_enabled(&mut self, enabled: bool) -> Result<(), IrError> {
        Self::set_publisher_levels_enabled_in_conn(self.conn(), enabled)
    }

    /// Persist the publisher-levels flag. Does **not** reload;
    /// the new value takes effect on the next load of the project.
    fn set_publisher_levels_enabled_in_conn(conn: &Connection, enabled: bool) -> Result<(), IrError> {
        conn.execute(
            "INSERT INTO project_meta(key, value) \
             VALUES('publisher_levels_enabled', ?1) \
             ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![if enabled { "true" } else { "false" }],
        )?;
        Ok(())
    }

    /// Persist the view filter's heading.
    fn set_view_filter_label_in_conn(conn: &Connection, label: &str) -> Result<(), IrError> {
        conn.execute(
            "INSERT INTO project_meta(key, value) VALUES('view_filter_label', ?1) \
             ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![label],
        )?;
        Ok(())
    }

    /// Persist the project's DSP Shortcode.
    fn set_shortcode_in_conn(conn: &Connection, shortcode: &Shortcode) -> Result<(), IrError> {
        conn.execute(
            "INSERT INTO project_meta(key, value) VALUES('shortcode', ?1) \
             ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![shortcode.as_str()],
        )?;
        Ok(())
    }

    /// Mark this project as *restored* — its configuration was reloaded
    /// onto a loaded snapshot rather than freshly loaded. Extraction
    /// and the extracted CSS snapshot are products of the loading
    /// workflow; a restored project has no source assets on disk to
    /// re-extract from, so the extracted-reset affordances are withheld
    /// once this flag is set. Set inside `apply_config`, never on the load path.
    fn set_provenance_restored_in_conn(conn: &Connection) -> Result<(), IrError> {
        conn.execute(
            "INSERT INTO project_meta(key, value) VALUES('provenance', 'restored') \
             ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            [],
        )?;
        Ok(())
    }

    // ----- Source files -------------------------------------------------

    /// Register (or re-register) a source file by its byte-exact
    /// `original_path`. Returns the existing row id if the path was
    /// already registered.
    ///
    /// Re-registration sets `registered=1` again — useful after a
    /// `deregister_source_file` call. The on-disk source XML is never
    /// modified.
    ///
    /// `original_path` is the file's logical path, relative to the
    /// edition's root; `category` is the typed file class. See
    /// [`register_source_file_in_conn`] for the
    /// full semantics including category-conflict handling.
    fn register_source_file(
        &mut self,
        original_path: &LogicalPath,
        storage_path: &str,
        category: ViewFileKind,
    ) -> Result<SourceFileId, IrError> {
        register_source_file_in_conn(self.conn(), original_path, storage_path, category)
    }

    /// Mark a source file as deregistered. Rows it owns are NOT deleted;
    /// `ref_edges` referencing it become unresolved on the next resolve
    /// pass.
    fn deregister_source_file(&mut self, original_path: &str) -> Result<(), IrError> {
        self.conn().execute(
            "UPDATE source_files SET registered = 0 WHERE original_path = ?1",
            params![original_path],
        )?;
        Ok(())
    }

    // ----- Views --------------------------------------------------------

    /// Insert a new `views` row with the given label and return its id.
    ///
    /// Post-v8 views are id-only addressable. The `label` is a free-form
    /// human-visible string with no uniqueness contract. The internal
    /// `views.name` column is preserved as an opaque deterministic
    /// id-string (`view-{rowid}`) so existing downstream joins
    /// (`output_assets`, …) keep working without their own migrations.
    ///
    /// There is no upsert key: every call creates a new view.
    fn ensure_view(&mut self, label: &str) -> Result<ViewId, IrError> {
        let tx = self.conn_mut().transaction()?;
        let id = insert_view_in_conn(&tx, label)?;
        tx.commit()?;
        Ok(id)
    }

    /// Convenience helper to bind a single source file to a view
    /// without setting up a `LifecycleTx`. Intended for test scaffolding
    /// and small one-offs on a writable handle; production write paths should go
    /// through the lifecycle so the outer `BEGIN IMMEDIATE` covers the
    /// whole change.
    fn bind_view_file(
        &mut self,
        view_id: ViewId,
        source_file_id: SourceFileId,
        kind: super::view_files::ViewFileKind,
        sort_index: i32,
    ) -> Result<(), IrError> {
        self.conn().execute(
            "INSERT INTO view_files (view_id, source_file_id, kind, sort_index) \
             VALUES (?1, ?2, ?3, ?4) \
             ON CONFLICT (view_id, source_file_id, kind) \
             DO UPDATE SET sort_index = excluded.sort_index",
            params![view_id.0, source_file_id.0, kind.as_sql(), sort_index],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    /// Tables of every shape `ANALYZE` treats apart. With `stale`, the database already carries
    /// statistics: `later` was analysed before it had an index, `dropped` before its index was
    /// replaced.
    fn shapes(stale: bool) -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE plain (x, y);
             CREATE INDEX plain_x ON plain (x);
             CREATE INDEX plain_xy ON plain (x, y);
             CREATE TABLE uniq (k TEXT, v, UNIQUE (k));
             CREATE TABLE keyed (k TEXT PRIMARY KEY, v) WITHOUT ROWID;
             CREATE TABLE bare (x);
             CREATE TABLE partial (x);
             CREATE INDEX partial_x ON partial (x) WHERE x > 5;
             CREATE TABLE mixed (x);
             CREATE INDEX mixed_x ON mixed (x);
             CREATE INDEX mixed_part ON mixed (x) WHERE x > 5;
             CREATE TABLE empty (x);
             CREATE INDEX empty_x ON empty (x);
             CREATE TABLE later (x);
             CREATE TABLE dropped (x, y);
             CREATE INDEX dropped_x ON dropped (x);
             WITH RECURSIVE s (value) AS (SELECT 1 UNION ALL SELECT value + 1 FROM s WHERE value < 1000) INSERT INTO plain SELECT value % 7, value FROM s;
             WITH RECURSIVE s (value) AS (SELECT 1 UNION ALL SELECT value + 1 FROM s WHERE value < 500) INSERT INTO uniq SELECT 'k' || value, value FROM s;
             WITH RECURSIVE s (value) AS (SELECT 1 UNION ALL SELECT value + 1 FROM s WHERE value < 300) INSERT INTO keyed SELECT 'k' || value, value FROM s;
             WITH RECURSIVE s (value) AS (SELECT 1 UNION ALL SELECT value + 1 FROM s WHERE value < 200) INSERT INTO bare SELECT value FROM s;
             WITH RECURSIVE s (value) AS (SELECT 1 UNION ALL SELECT value + 1 FROM s WHERE value < 100) INSERT INTO partial SELECT value FROM s;
             WITH RECURSIVE s (value) AS (SELECT 1 UNION ALL SELECT value + 1 FROM s WHERE value < 400) INSERT INTO mixed SELECT value % 13 FROM s;
             WITH RECURSIVE s (value) AS (SELECT 1 UNION ALL SELECT value + 1 FROM s WHERE value < 90) INSERT INTO later SELECT value % 3 FROM s;
             WITH RECURSIVE s (value) AS (SELECT 1 UNION ALL SELECT value + 1 FROM s WHERE value < 80) INSERT INTO dropped SELECT value % 5, value FROM s;",
        )
        .unwrap();
        if stale {
            conn.execute_batch(
                "ANALYZE later;
                 ANALYZE dropped;
                 CREATE INDEX later_x ON later (x);
                 DROP INDEX dropped_x;
                 CREATE INDEX dropped_y ON dropped (y);",
            )
            .unwrap();
        } else {
            conn.execute_batch("CREATE INDEX later_x ON later (x); CREATE INDEX dropped_y ON dropped (y);")
                .unwrap();
        }
        conn
    }

    const TABLES: [&str; 9] = [
        "plain", "uniq", "keyed", "bare", "partial", "mixed", "empty", "later", "dropped",
    ];

    /// Every statistics table's rows, as text.
    fn statistics(conn: &Connection) -> BTreeSet<(String, String)> {
        let mut rows = BTreeSet::new();
        for stat in ["sqlite_stat1", "sqlite_stat4"] {
            let exists: bool = conn
                .query_row("SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE name = ?1)", [stat], |r| {
                    r.get(0)
                })
                .unwrap();
            if !exists {
                continue;
            }
            let columns = if stat == "sqlite_stat1" {
                "quote(tbl) || ',' || quote(idx) || ',' || quote(stat)"
            } else {
                "quote(tbl) || ',' || quote(idx) || ',' || quote(neq) || ',' || quote(nlt) || ',' || \
                 quote(ndlt) || ',' || quote(sample)"
            };
            let mut statement = conn.prepare(&format!("SELECT {columns} FROM {stat}")).unwrap();
            for row in statement.query_map([], |r| r.get::<_, String>(0)).unwrap() {
                rows.insert((stat.to_owned(), row.unwrap()));
            }
        }
        rows
    }

    #[test]
    fn test_analyse_table_writes_what_analysing_the_whole_table_writes() {
        for stale in [false, true] {
            let whole = shapes(stale);
            let by_index = shapes(stale);
            assert_eq!(statistics(&whole), statistics(&by_index), "stale {stale}: the same start");
            for table in TABLES {
                whole.execute_batch(&format!("ANALYZE \"main\".{}", quoted(table))).unwrap();
                analyse_table(&by_index, table, Cancel::NEVER).unwrap();
            }
            let expected = statistics(&whole);
            assert!(
                expected.iter().any(|(_, row)| row.starts_with("'bare',NULL,")),
                "stale {stale}: a table without an index has a row without one: {expected:?}"
            );
            assert!(
                !expected.iter().any(|(_, row)| row.starts_with("'later',NULL,")),
                "stale {stale}: {expected:?}"
            );
            assert_eq!(statistics(&by_index), expected, "stale {stale}");
        }
    }

    #[test]
    fn test_planned_analyses_lists_each_table_needing_statistics_as_analysed_table_reads_it() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE t (x);
             CREATE INDEX t_x ON t (x);
             CREATE TABLE \"we\"\"ird\" (y);
             CREATE INDEX w_y ON \"we\"\"ird\" (y);
             WITH RECURSIVE s (value) AS (SELECT 1 UNION ALL SELECT value + 1 FROM s WHERE value < 50) INSERT INTO t SELECT value FROM s;
             WITH RECURSIVE s (value) AS (SELECT 1 UNION ALL SELECT value + 1 FROM s WHERE value < 50) INSERT INTO \"we\"\"ird\" SELECT value FROM s;",
        )
        .unwrap();
        let planned: BTreeSet<String> = planned_analyses(&conn).unwrap().into_iter().collect();
        assert_eq!(
            planned,
            BTreeSet::from([
                "ANALYZE \"main\".\"t\"".to_owned(),
                "ANALYZE \"main\".\"we\"\"ird\"".to_owned()
            ])
        );
        let tables: BTreeSet<String> = planned.iter().map(|s| analysed_table(s).unwrap()).collect();
        assert_eq!(tables, BTreeSet::from(["t".to_owned(), "we\"ird".to_owned()]));
        assert_eq!(analysed_table("PRAGMA analysis_limit=400"), None);
    }

    #[test]
    fn test_optimize_with_cancelled_stops_before_the_first_index() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE t (x); CREATE INDEX t_x ON t (x); INSERT INTO t VALUES (1), (2);")
            .unwrap();
        let cancelled = || true;
        let result = optimize_with(&conn, Cancel::new(Some(&cancelled)));
        assert!(matches!(result, Err(IrError::BuildCancelled)), "{result:?}");
        let analysed: bool = conn
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE name = 'sqlite_stat1')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(!analysed);
    }
}
