//! `IrDb` — connection wrapper around `rusqlite::Connection`.
//!
//! Owns the SQLite connection, applies PRAGMAs on open, initialises
//! the schema, and is the entry point for everything in `crate::ir`.

use std::path::Path;

use datei_ports::Shortcode;
use rusqlite::{params, Connection, OptionalExtension};

use super::error::IrError;
use super::schema::{ensure_schema_version, init_schema, CONNECTION_PRAGMAS, SCHEMA_VERSION};
use super::types::{PointerConfig, SourceFileId, SourceFileRow, ViewId, WhitespaceConfig};
use super::view_files::ViewFileKind;

/// SQLite-backed IR database.
///
/// Holds an open connection. Use `IrDb::open` to open or create (SQLite
/// creates the file if missing). A new file is initialised with the
/// schema and a file of another schema version is refused, so consumers
/// never see a half-initialised or foreign DB.
///
/// # Canonical open path
///
/// Every `Connection` to a project IR DB must go through `IrDb::open`.
/// The function:
///
/// 1. opens the connection,
/// 2. refuses a file stamped with another schema version, before any PRAGMA,
/// 3. applies `CONNECTION_PRAGMAS` (incl. `busy_timeout = 5000`),
/// 4. asserts `journal_mode = WAL` actually applied,
/// 5. runs `init_schema` for a new file (`user_version` 0),
/// 6. maps `SQLITE_CORRUPT*` to `IrError::Corrupt` with remediation.
///
/// Ad-hoc `rusqlite::Connection::open` against an IR DB file is
/// forbidden outside test code; `.github/scripts/check-datei-no-fs.sh`
/// enforces it.
pub struct IrDb {
    conn: Connection,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChunkTabRow {
    /// `chunk_orders.root_node_id` — stable identity of the chunk.
    pub root_node_id: i64,
    /// `chunk_orders.order_index` — 0-based user-visible position.
    pub order_index: i64,
    /// `chunk_labels.label` — user-editable text.
    pub label: String,
    /// `route_map.chunk_idx` — permalink key (read-only in the UI).
    pub chunk_idx: i64,
    /// `nodes.element_name` on the root — e.g. `TEI` for preambles,
    /// `pb` for milestone chunks. Falls back to an empty string when
    /// the row is a text node (never expected here, but the schema
    /// allows `element_name NULL`).
    pub root_element: String,
    /// `source_files.original_path` — the source file the chunk
    /// comes from. UI renders the basename.
    pub source_file_path: String,
    /// The root node's `@n` attribute value, if any. `None` for
    /// preamble chunks and for milestones without an `@n`.
    pub root_n_attr: Option<String>,
}

impl IrDb {
    /// Open or create the IR database at `db_path`. SQLite creates the
    /// file if it does not exist; PRAGMAs are set, the WAL mode is
    /// asserted, then a new file (`user_version` 0) is initialised.
    ///
    /// Errors:
    /// - `IrError::SchemaVersionMismatch` if the file is stamped with a `user_version` other than 0
    ///   and [`SCHEMA_VERSION`].
    /// - `IrError::Corrupt` if SQLite reports `SQLITE_CORRUPT*` on open or bootstrap.
    /// - `IrError::WalNotApplied` if `journal_mode=WAL` did not actually take effect.
    pub fn open(db_path: &Path) -> Result<Self, IrError> {
        // `check-datei-no-fs.sh` refuses `Connection::open` outside this file, so every IR DB
        // connection routes through this function.
        let mut conn = Connection::open(db_path).map_err(map_open_error)?;
        Self::bootstrap(&mut conn, db_path).map_err(map_bootstrap_error)?;
        Ok(Self { conn })
    }

    /// Open the DB at `path` (creating and initialising a new file) and
    /// immediately drop the connection. Used by `ProjectState`
    /// first-creation to make sure the file exists with the current
    /// schema before any request-time connection is opened.
    ///
    /// Returns the same errors as `IrDb::open`.
    pub fn ensure_initialized(db_path: &Path) -> Result<(), IrError> {
        let db = Self::open(db_path)?;
        db.close()
    }

    /// In-memory database — used by `tests/ir_schema.rs` and any future
    /// unit tests that don't want a temp file. In-memory DBs use
    /// `journal_mode=MEMORY` by SQLite design, so the WAL assertion is
    /// skipped here.
    pub fn open_in_memory() -> Result<Self, IrError> {
        let mut conn = Connection::open_in_memory()?;
        conn.execute_batch(CONNECTION_PRAGMAS)?;
        init_schema(&mut conn)?;
        Ok(Self { conn })
    }

    fn bootstrap(conn: &mut Connection, db_path: &Path) -> Result<(), IrError> {
        // The version is read before any PRAGMA so that refusing a file
        // of another version leaves its journal mode and sidecars as
        // they were.
        let on_disk: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if on_disk != 0 {
            ensure_schema_version(db_path, on_disk)?;
        }
        conn.execute_batch(CONNECTION_PRAGMAS)?;
        assert_wal_mode(conn)?;
        // `init_schema` is skipped for a DB already at the current
        // schema version. It opens an internal transaction and runs
        // `CREATE TABLE IF NOT EXISTS` DDL, which SQLite serialises
        // behind a write lock even when every statement is a no-op.
        // Re-acquiring that write lock on every open races against
        // in-flight lifecycle transactions and surfaces as
        // `SQLITE_BUSY` ("database is locked") on the public CSS read
        // path immediately after a view-create. The version probe is a
        // pure `PRAGMA user_version` read which never takes a write
        // lock.
        //
        // `ProjectState::new` runs `IrDb::ensure_initialized` once at
        // boot / project-create, so every subsequent open sees a fully
        // initialised DB at the current `SCHEMA_VERSION` and can
        // short-circuit safely.
        if on_disk == 0 {
            init_schema(conn)?;
        }
        Ok(())
    }

    /// Close the connection. Returns the underlying `rusqlite::Error` if
    /// SQLite reports an error during close (rare; typically only fires
    /// if a statement is still active).
    pub fn close(self) -> Result<(), IrError> {
        match self.conn.close() {
            Ok(()) => Ok(()),
            Err((_conn, err)) => Err(IrError::Sqlite(err)),
        }
    }

    /// Read the schema version stamped into the IR DB via
    /// `PRAGMA user_version`. A DB opened by [`IrDb::open`] is at
    /// [`crate::ir::schema::SCHEMA_VERSION`], since `open` refuses any
    /// other version; an in-memory DB is stamped by `init_schema`.
    pub fn schema_version(&self) -> Result<u32, IrError> {
        // `pragma_query_value` with `PRAGMA user_version` returns an
        // i64 in rusqlite; downcast to u32 since the value is bounded
        // by `SCHEMA_VERSION`'s type (rusqlite's PRAGMA writer in
        // `init_schema` stamps a literal that fits in u32).
        let v: i64 = self.conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        Ok(v as u32)
    }

    /// Expected schema version constant, re-exported on the IrDb type
    /// so callers don't have to reach into `crate::ir::schema`.
    pub const SCHEMA_VERSION: u32 = SCHEMA_VERSION;

    /// Borrow the underlying connection, for prepared statements and
    /// transactions. Crate-internal: external callers must go through the
    /// typed query API in `query.rs`.
    pub fn conn(&self) -> &Connection {
        &self.conn
    }

    /// Runs `PRAGMA wal_checkpoint(TRUNCATE)` and returns what SQLite
    /// reports: whether a lock blocked it (`busy`, 0 or 1) and the frames
    /// left in the log (`log`, 0 once the log is truncated).
    pub fn checkpoint_truncate(&self) -> Result<WalCheckpoint, IrError> {
        Ok(self.conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| {
            Ok(WalCheckpoint { busy: r.get(0)?, log: r.get(1)? })
        })?)
    }

    /// Finishes a built model for read-only readers and closes it: the log is checkpointed into
    /// the file and truncated, the file leaves WAL mode, and once closed no `-wal` or `-shm` file
    /// remains. A checkpoint that a lock blocked, or that left frames in the log, is an error, and
    /// the file must then not be published.
    pub fn finish(self) -> Result<(), IrError> {
        let checkpoint = self.checkpoint_truncate()?;
        if checkpoint != (WalCheckpoint { busy: 0, log: 0 }) {
            return Err(IrError::Invariant("the WAL checkpoint did not empty the log"));
        }
        let mode: String = self.conn.query_row("PRAGMA journal_mode = DELETE", [], |r| r.get(0))?;
        if !mode.eq_ignore_ascii_case("delete") {
            return Err(IrError::WalNotApplied { actual: mode });
        }
        self.close()
    }

    /// Mutable borrow for transactions (load, resolve, route rebuild).
    pub fn conn_mut(&mut self) -> &mut Connection {
        &mut self.conn
    }

    // ----- Project meta -------------------------------------------------

    /// Read the active pointer-attribute capture configuration from
    /// `project_meta.pointer_config_json`.
    pub fn get_pointer_config(&self) -> Result<PointerConfig, IrError> {
        Self::get_pointer_config_in_conn(&self.conn)
    }

    /// Materialise a single `ViewSpec` from this IR DB.
    ///
    /// Public wrapper around [`super::view_spec::materialize`] for
    /// callers outside the lib crate (the binary's boot path uses this
    /// to build a `ViewState` from IR).
    pub fn materialize_view(&self, view_id: ViewId) -> Result<super::view_spec::ViewSpec, IrError> {
        super::view_spec::materialize(&self.conn, view_id)
    }

    /// Post-v8: list every `(view_id, label)` pair in this project's IR,
    /// ordered by `label`. See [`list_views_in_conn`].
    pub fn list_views(&self) -> Result<Vec<(ViewId, String)>, IrError> {
        list_views_in_conn(&self.conn)
    }

    /// List every `(view_id, name)` pair, ordered by id. See
    /// [`list_views_with_names_in_conn`].
    pub fn list_views_with_names(&self) -> Result<Vec<(ViewId, String)>, IrError> {
        list_views_with_names_in_conn(&self.conn)
    }

    /// Read a generated asset row by its canonical `name` (e.g.
    /// `views/{slug}/css/processed`). Returns `Ok(None)` if no row
    /// exists yet; the caller (HTTP handler) maps that to a `404
    /// Not Found` so the admin UI can prompt a regeneration. See
    /// [`output::read_output_asset_in_conn`](super::output::read_output_asset_in_conn).
    pub fn read_output_asset(&self, name: &str) -> Result<Option<super::output::OutputAsset>, IrError> {
        super::output::read_output_asset_in_conn(&self.conn, name)
    }

    /// In-conn variant of [`Self::get_pointer_config`] for use
    /// inside an open lifecycle transaction.
    pub fn get_pointer_config_in_conn(conn: &Connection) -> Result<PointerConfig, IrError> {
        let s: String = conn.query_row("SELECT value FROM project_meta WHERE key='pointer_config_json'", [], |r| {
            r.get(0)
        })?;
        let cfg = serde_json::from_str::<PointerConfig>(&s)?;
        Ok(cfg)
    }

    /// The project's adopted web-font family names (e.g. `["Junicode"]`),
    /// read from `project_meta.adopted_fonts_json`.
    ///
    /// The render path splices one `<link>` per family into the `<head>` of
    /// the Configurator preview and of the presenter's reading pages
    /// (`render_font_head`). Fonts are
    /// progressive enhancement, so an absent row defaults to the empty
    /// list. Stored as a JSON `Vec<String>` (same shape as the other
    /// `project_meta` JSON values).
    pub fn get_adopted_fonts_in_conn(conn: &Connection) -> Result<Vec<String>, IrError> {
        let row: Option<String> = conn
            .query_row("SELECT value FROM project_meta WHERE key='adopted_fonts_json'", [], |r| {
                r.get(0)
            })
            .optional()?;
        match row {
            Some(s) => Ok(serde_json::from_str::<Vec<String>>(&s)?),
            None => Ok(Vec::new()),
        }
    }

    /// Read the adopted-fonts list on this handle. See
    /// [`Self::get_adopted_fonts_in_conn`].
    pub fn get_adopted_fonts(&self) -> Result<Vec<String>, IrError> {
        Self::get_adopted_fonts_in_conn(&self.conn)
    }

    /// The project's chrome theme as stored in `project_meta.theme_toml`:
    /// its configuration's `[project.theme]` table as TOML text, not
    /// validated; `None` when the project has none.
    pub fn get_theme_toml_in_conn(conn: &Connection) -> Result<Option<String>, IrError> {
        Ok(conn
            .query_row("SELECT value FROM project_meta WHERE key='theme_toml'", [], |r| r.get(0))
            .optional()?)
    }

    /// The search profile stored in `project_meta.search_profile_toml`,
    /// or `None` when no row is stored.
    pub fn get_stored_search_profile_in_conn(
        conn: &Connection,
    ) -> Result<Option<crate::ir::search_profile::SearchProfile>, IrError> {
        use crate::ir::search_profile::SearchProfile;
        let row: Option<String> = conn
            .query_row("SELECT value FROM project_meta WHERE key='search_profile_toml'", [], |r| {
                r.get(0)
            })
            .optional()?;
        row.map(|s| SearchProfile::from_toml(&s).map(|v| v.profile))
            .transpose()
            .map_err(IrError::from)
    }

    /// The realisations stored in `project_meta.realisations_json`, in
    /// declaration order; empty when none are stored. For configuration and
    /// view code; anything that indexes or queries search reads
    /// [`Self::get_search_realisations_in_conn`].
    pub fn get_realisations_in_conn(
        conn: &Connection,
    ) -> Result<Vec<datei_core::config::realisation::Realisation>, IrError> {
        let row: Option<String> = conn
            .query_row("SELECT value FROM project_meta WHERE key='realisations_json'", [], |r| r.get(0))
            .optional()?;
        match row {
            Some(s) => {
                serde_json::from_str(&s).map_err(|e| IrError::InvalidConfig(format!("stored realisations: {e}")))
            }
            None => Ok(Vec::new()),
        }
    }

    /// The declaration everything that indexes or queries search reads: the
    /// stored realisations, or the TEI default when the project declares none.
    pub fn get_search_realisations_in_conn(
        conn: &Connection,
    ) -> Result<Vec<datei_core::config::realisation::Realisation>, IrError> {
        let stored = Self::get_realisations_in_conn(conn)?;
        Ok(if stored.is_empty() {
            datei_core::processing::realisation::tei_default_declaration().to_vec()
        } else {
            stored
        })
    }

    /// The profile and the declaration the search strings are read under.
    pub fn get_text_rules_in_conn(conn: &Connection) -> Result<datei_core::ir::search_query::text::TextRules, IrError> {
        Ok(datei_core::ir::search_query::text::TextRules::new(
            Self::get_search_profile_in_conn(conn)?,
            &Self::get_search_realisations_in_conn(conn)?,
        ))
    }

    /// The project's search profile; the shipped default when none is stored.
    pub fn get_search_profile_in_conn(conn: &Connection) -> Result<crate::ir::search_profile::SearchProfile, IrError> {
        Ok(Self::get_stored_search_profile_in_conn(conn)?
            .unwrap_or_else(crate::ir::search_profile::SearchProfile::default_profile))
    }

    /// Read the search profile on this handle. See
    /// [`Self::get_search_profile_in_conn`].
    pub fn get_search_profile(&self) -> Result<crate::ir::search_profile::SearchProfile, IrError> {
        Self::get_search_profile_in_conn(&self.conn)
    }

    /// The project's search dimensions from
    /// `project_meta.search_dimensions_json`; none when no row is stored. A
    /// stored value that fails validation is an error.
    pub fn get_search_dimensions_in_conn(
        conn: &Connection,
    ) -> Result<Vec<crate::ir::search_dimensions::Dimension>, IrError> {
        let row: Option<String> = conn
            .query_row("SELECT value FROM project_meta WHERE key='search_dimensions_json'", [], |r| {
                r.get(0)
            })
            .optional()?;
        match row {
            Some(json) => Ok(crate::ir::search_dimensions::parse(&json)?),
            None => Ok(Vec::new()),
        }
    }

    /// The checks that do not read the values.
    pub fn check_search_dimensions(
        conn: &Connection,
        dimensions: &[crate::ir::search_dimensions::Dimension],
    ) -> Result<(), IrError> {
        crate::ir::search_dimensions::validate(dimensions)?;
        crate::ir::search_dimensions::refuse_orphaned_dimension_uses(conn, dimensions)
    }

    /// Read the whitespace configuration from
    /// `project_meta.whitespace_config_json`.
    ///
    /// Falls back to [`WhitespaceConfig::default()`] if the row is absent.
    /// The fallback covers DBs that pre-date the seed insert; the
    /// seed insert in `schema.rs` covers fresh DBs.
    pub fn get_whitespace_config(&self) -> Result<WhitespaceConfig, IrError> {
        Self::get_whitespace_config_in_conn(&self.conn)
    }

    /// Whether a loaded file was loaded under a whitespace configuration
    /// other than the saved one (`source_files.whitespace_config_json`
    /// against `project_meta`): the loaded data is out of date until the
    /// files are loaded again.
    pub fn whitespace_out_of_date(&self) -> Result<bool, IrError> {
        let saved = self.get_whitespace_config()?;
        let mut stmt = self.conn.prepare(
            "SELECT DISTINCT whitespace_config_json FROM source_files \
             WHERE whitespace_config_json IS NOT NULL",
        )?;
        let loaded = stmt.query_map([], |r| r.get::<_, String>(0))?;
        for json in loaded {
            if serde_json::from_str::<WhitespaceConfig>(&json?)? != saved {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// In-conn variant of [`Self::get_whitespace_config`] for use
    /// inside an open lifecycle transaction. Reads once per load
    /// transaction. Uses `.optional()` to fall back to
    /// [`WhitespaceConfig::default()`] when the row is absent
    /// .
    pub fn get_whitespace_config_in_conn(conn: &Connection) -> Result<WhitespaceConfig, IrError> {
        let row: Option<String> = conn
            .query_row("SELECT value FROM project_meta WHERE key='whitespace_config_json'", [], |r| {
                r.get(0)
            })
            .optional()?;
        match row {
            Some(s) => Ok(serde_json::from_str::<WhitespaceConfig>(&s)?),
            None => Ok(WhitespaceConfig::default()),
        }
    }

    /// Whether the Publisher heading-level markers (`datei-level-{n}`) are
    /// stamped at load for this project. Reads
    /// `project_meta.publisher_levels_enabled`.
    ///
    /// This flag gates ONLY the Publisher-specific level implementation.
    /// The `datei-behaviour-{name}` marker is TEI P5 spec metadata and is
    /// **always** stamped regardless of this flag — that is a hard,
    /// non-negotiable rule.
    ///
    /// **Defaults to `true`** when the row is absent, so projects loaded
    /// before this flag existed keep their previous behaviour without a
    /// migration (CLAUDE.md "No backwards compatibility"). The flag is consulted only at load,
    /// so flipping it has no effect until the project is reloaded.
    ///
    /// The markers only gather information (→ a Layer-1 CSS preset); they
    /// have no rendering authority (CLAUDE.md guiding principles).
    /// Disabling levels just means the project starts with no publisher
    /// heading-level presets.
    pub fn get_publisher_levels_enabled_in_conn(conn: &Connection) -> Result<bool, IrError> {
        let row: Option<String> = conn
            .query_row("SELECT value FROM project_meta WHERE key='publisher_levels_enabled'", [], |r| {
                r.get(0)
            })
            .optional()?;
        // Stored as the strings "true"/"false" (a plain scalar, not
        // JSON) to keep the `project_meta` row human-readable and
        // trivially editable from the CLI. Any unrecognised value
        // falls back to the enabled default.
        Ok(row.as_deref() != Some("false"))
    }

    /// Read the publisher-levels flag on this handle. See
    /// [`Self::get_publisher_levels_enabled_in_conn`].
    pub fn get_publisher_levels_enabled(&self) -> Result<bool, IrError> {
        Self::get_publisher_levels_enabled_in_conn(&self.conn)
    }

    /// The heading of the search's built-in view filter, `None` when no row
    /// is stored. Reads `project_meta.view_filter_label`.
    pub fn get_view_filter_label_in_conn(conn: &Connection) -> Result<Option<String>, IrError> {
        Ok(conn
            .query_row("SELECT value FROM project_meta WHERE key='view_filter_label'", [], |r| r.get(0))
            .optional()?)
    }

    /// The project's DSP Shortcode, `None` when no row is stored. Reads
    /// `project_meta.shortcode`.
    pub fn get_shortcode_in_conn(conn: &Connection) -> Result<Option<Shortcode>, IrError> {
        let row: Option<String> = conn
            .query_row("SELECT value FROM project_meta WHERE key='shortcode'", [], |r| r.get(0))
            .optional()?;
        row.map(|s| s.parse::<Shortcode>().map_err(|e| IrError::InvalidConfig(e.to_string())))
            .transpose()
    }

    /// Whether this project was restored, on this handle. See
    /// [`Self::is_restored_in_conn`].
    ///
    /// The GUI affordance gates read this with `unwrap_or(false)` — a
    /// read error there falls *open* (affordance shown) on purpose: the
    /// button is decoration, and the Configurator's (dsp-incubator) reset
    /// and reseed saves re-check and refuse inside their
    /// transaction, so enforcement never depends on this read succeeding.
    pub fn is_restored(&self) -> Result<bool, IrError> {
        Self::is_restored_in_conn(&self.conn)
    }

    /// Whether this project was restored (see
    /// [`Self::set_provenance_restored_in_conn`]). Absent row → loaded.
    pub fn is_restored_in_conn(conn: &Connection) -> Result<bool, IrError> {
        let row: Option<String> = conn
            .query_row("SELECT value FROM project_meta WHERE key='provenance'", [], |r| r.get(0))
            .optional()?;
        Ok(row.as_deref() == Some("restored"))
    }

    /// Defense-in-depth passthrough: look up a source file
    /// by `original_path` and return both its id and stored
    /// category. Used by callers (e.g. integration tests) that need
    /// to verify the category boundary without reaching into the
    /// crate-private connection.
    pub fn lookup_source_file_with_category(
        &self,
        original_path: &str,
    ) -> Result<Option<(SourceFileId, ViewFileKind)>, IrError> {
        lookup_source_file_with_category(&self.conn, original_path)
    }

    /// Look up a view's `id` by its opaque internal `name`.
    ///
    /// Returns `Ok(None)` when no row with that name exists. Used by
    /// hot-path handlers that resolve a view's slug to its `ViewId`.
    pub fn find_view_id_by_name(&self, name: &str) -> Result<Option<ViewId>, IrError> {
        find_view_id_by_name_in_conn(&self.conn, name)
    }

    /// Read the current `cache_generation` for a view.
    ///
    /// Read-only; safe to call against a long-lived `IrDb` without
    /// taking the per-project lifecycle lock. The in-memory
    /// `ViewState` uses this on every request to compare against its
    /// cached value; mismatch triggers a rebuild of the in-memory
    /// route map.
    ///
    /// Returns `IrError::Invariant` if the view does not exist —
    /// readers should never query a non-existent view. The default
    /// value for any extant view is `0`.
    pub fn view_cache_generation(&self, view_id: ViewId) -> Result<i64, IrError> {
        view_cache_generation_in_conn(&self.conn, view_id)
    }

    /// List `(element_name, count)` pairs for the source files
    /// bound to `view_id` via the route map. Public wrapper
    /// for [`crate::ir::query::list_element_names_for_view`]
    /// so the web layer (bin crate) doesn't need access to the
    /// `pub(crate) conn()` accessor.
    pub fn list_element_names_for_view(&self, view_id: ViewId) -> Result<Vec<(String, usize)>, IrError> {
        super::query::list_element_names_for_view(&self.conn, view_id)
    }

    /// List the distinct element names in the source files bound to
    /// `view_id`, without per-name file counts. Public wrapper for
    /// [`crate::ir::query::list_distinct_element_names_for_view`].
    pub fn list_distinct_element_names_for_view(&self, view_id: ViewId) -> Result<Vec<String>, IrError> {
        super::query::list_distinct_element_names_for_view(&self.conn, view_id)
    }

    /// Per-element-name `<text>` / `<teiHeader>` section membership for
    /// `view_id`, keyed by lowercased name. Public wrapper for
    /// [`crate::ir::query::element_section_membership_for_view`].
    pub fn element_section_membership_for_view(
        &self,
        view_id: ViewId,
    ) -> Result<std::collections::HashMap<String, super::query::SectionMembership>, IrError> {
        super::query::element_section_membership_for_view(&self.conn, view_id)
    }

    /// Structural (division allow-list) element nodes in `view_id` with
    /// their parent link and `@type`, for building the split picker's
    /// containment-path tree. Public wrapper for
    /// [`crate::ir::query::list_structural_nodes_for_view`].
    pub fn list_structural_nodes_for_view(
        &self,
        view_id: ViewId,
        allow: &[&str],
    ) -> Result<Vec<super::query::StructuralNode>, IrError> {
        super::query::list_structural_nodes_for_view(&self.conn, view_id, allow)
    }

    /// The distinct element names inside the subtrees a containment
    /// path selects. Public wrapper for
    /// [`crate::ir::query::subtree_element_names_for_path`].
    pub fn subtree_element_names_for_path(
        &self,
        view_id: ViewId,
        path: &[super::types::SplitPathSegment],
    ) -> Result<Vec<String>, IrError> {
        super::query::subtree_element_names_for_path(&self.conn, view_id, path)
    }

    /// Distinct `(attribute_name, attribute_value)` pairs observed on
    /// `element_name` in the view's bound TEI source files. Public
    /// wrapper for
    /// [`crate::ir::query::list_attributes_for_element_in_view`] so
    /// the web layer doesn't need access to `pub(crate) conn()`.
    pub fn list_attributes_for_element_in_view(
        &self,
        view_id: ViewId,
        element_name: &str,
    ) -> Result<Vec<(String, String)>, IrError> {
        super::query::list_attributes_for_element_in_view(&self.conn, view_id, element_name)
    }

    /// Thin `&self` wrapper for
    /// [`crate::ir::query::observed_descendant_elements`] so the web layer
    /// doesn't need access to `pub(crate) conn()`.
    pub fn observed_descendant_elements(&self, view_id: ViewId, element_name: &str) -> Result<Vec<String>, IrError> {
        super::query::observed_descendant_elements(&self.conn, view_id, element_name)
    }

    /// Per-kind rows for the Milestone handling tab. Public wrapper for
    /// [`crate::ir::query::milestone_tab_rows`] so the web layer doesn't
    /// need `pub(crate) conn()`.
    pub fn milestone_tab_rows(&self, view_id: ViewId) -> Result<Vec<super::query::MilestoneKindRow>, IrError> {
        super::query::milestone_tab_rows(&self.conn, view_id)
    }

    /// Public passthrough to
    /// [`view_edited_styles::list_for_view`]. Used by the Elements-tab
    /// list endpoint to compute per-element variant counts and by the
    /// reseed endpoint to verify post-condition state.
    pub fn list_edited_styles_for_view(
        &self,
        view_id: ViewId,
    ) -> Result<Vec<super::view_edited_styles::EditedStyle>, IrError> {
        super::view_edited_styles::list_for_view(&self.conn, view_id)
    }

    /// Public passthrough to
    /// [`view_edited_styles::scoped_rule_counts`]. Used by the two
    /// surfaces that render the slot list, to decide whether deleting a
    /// slot has to ask the operator about its scoped Layer-2 rules.
    ///
    /// The `Result` is deliberately not swallowed here: a zero count
    /// silently means "ask nothing and keep the rules", so the caller
    /// has to choose what an unreadable count means.
    pub fn scoped_rule_counts_for_view(
        &self,
        view_id: ViewId,
        tokens: &[String],
    ) -> Result<Vec<(usize, usize)>, IrError> {
        super::view_edited_styles::scoped_rule_counts(&self.conn, view_id, tokens)
    }

    /// Public passthrough to
    /// [`view_edited_styles::list_for_element`]: the per-element variant
    /// card list.
    pub fn list_edited_styles_for_element(
        &self,
        view_id: ViewId,
        element: &str,
    ) -> Result<Vec<super::view_edited_styles::EditedStyle>, IrError> {
        super::view_edited_styles::list_for_element(&self.conn, view_id, element)
    }

    /// Every DaTEI Table definition of a view, in creation order —
    /// each with its rows and cells, the shape
    /// [`dt_tables::save_definition`](super::dt_tables::save_definition)
    /// persists.
    ///
    /// Paired with its storage id, because a `DtTableDef` carries only
    /// the name and a caller holding something keyed on the id — a
    /// page-setup slot's `dt_table_id` — has no other way to name it.
    /// Returned together rather than from a second query so the two
    /// cannot describe different sets of tables.
    pub fn list_dt_table_definitions(
        &self,
        view_id: ViewId,
    ) -> Result<Vec<(super::types::DtTableId, super::dt_tables::DtTableDef)>, IrError> {
        let mut out = Vec::new();
        for table in super::dt_tables::list_tables(&self.conn, view_id)? {
            if let Some(def) = super::dt_tables::get_definition(&self.conn, table.id)? {
                out.push((table.id, def));
            }
        }
        Ok(out)
    }

    /// How many alignments each band's guard matches, with the
    /// `content_hash` the reading was taken against. `None` when no
    /// driving file is loaded.
    ///
    /// Computed on demand — see
    /// [`driven_band_counts`](super::driven_band_counts) for why it is not
    /// part of the tab's initial render.
    pub fn driven_band_match_counts(
        &self,
        view_id: ViewId,
    ) -> Result<Option<super::driven_band_counts::MatchReading>, IrError> {
        super::driven_band_counts::count_matches(&self.conn, view_id)
    }

    /// The band designer's slice of a loaded driving file: the axis,
    /// the declared alignment types, and the hash they are a reading
    /// of. `None` when no driving file is loaded.
    ///
    /// Separate from [`Self::driving_file_report`] because the designer
    /// needs neither the ledger nor the per-cell counts, and building
    /// those walks every cell of the view.
    pub fn band_designer_context(
        &self,
        view_id: ViewId,
    ) -> Result<Option<super::driving_file_report::BandDesignerContext>, IrError> {
        super::driving_file_report::read_band_designer_context(&self.conn, view_id)
    }

    /// The view's file-driven band definition, or the default one
    /// when none is stored.
    ///
    /// "No stored bands" and "one band, guard `true`, every column
    /// painting its node" are the same state — see
    /// [`driven_grid::default_grid`](super::driven_grid::default_grid). This is
    /// a thin wrapper over
    /// [`driven_grid::definition_or_default`](super::driven_grid::definition_or_default),
    /// which is where the fallback actually lives: the printer and the
    /// match counter hold a `&Connection` rather than an `IrDb` and call
    /// it directly, so putting the rule in the storage module is what
    /// keeps all three readers on one copy of it.
    pub fn driven_band_definition(&self, view_id: ViewId) -> Result<super::driven_grid::DrivenGridDef, IrError> {
        super::driven_grid::definition_or_default(&self.conn, view_id)
    }

    /// The view's display-unit kind — which pipeline produces its
    /// units. Absent reads as `FileBased`; see
    /// [`view_config::resolve_display_unit_kind`](super::view_config::resolve_display_unit_kind).
    pub fn display_unit_kind(&self, view_id: ViewId) -> Result<super::view_config::DisplayUnitKind, IrError> {
        super::view_config::resolve_display_unit_kind(&self.conn, view_id)
    }

    /// The view's [`Chunking`](super::view_config::Chunking).
    pub fn chunking(&self, view_id: ViewId) -> Result<super::view_config::Chunking, IrError> {
        super::view_config::resolve_chunking(&self.conn, view_id)
    }

    /// The view's [`UnitModel`](super::view_config::UnitModel): how its
    /// units are made and where they are read from.
    pub fn unit_model(&self, view_id: ViewId) -> Result<super::view_config::UnitModel, IrError> {
        super::view_config::resolve_unit_model(&self.conn, view_id)
    }

    /// What a view's loaded driving file declared and how it
    /// resolved, or `None` when no driving file is loaded.
    pub fn driving_file_report(
        &self,
        view_id: ViewId,
    ) -> Result<Option<super::driving_file_report::DrivingFileReport>, IrError> {
        super::driving_file_report::read(&self.conn, view_id)
    }

    /// The heading generator the view's columns are labelled by, and
    /// the elements its declarations offer a generator to target.
    pub fn column_heading_config(
        &self,
        view_id: ViewId,
    ) -> Result<(crate::config::LabelGenerator, Vec<super::driven_grid_read::DeclarationElement>), IrError> {
        Ok((
            super::driven_grid_read::heading_generator(&self.conn, view_id)?,
            super::driven_grid_read::declaration_elements(&self.conn, view_id)?,
        ))
    }

    /// Which columns the view's windows show.
    pub fn column_axis(&self, view_id: ViewId) -> Result<super::view_config::ColumnAxis, IrError> {
        super::view_config::resolve_column_axis(&self.conn, view_id)
    }

    /// The column-control button label, `None` when unset.
    pub fn column_control_label(&self, view_id: ViewId) -> Result<Option<String>, IrError> {
        super::view_config::resolve_column_control_label(&self.conn, view_id)
    }

    /// The column control's CSS, `None` when unset.
    pub fn column_control_css(&self, view_id: ViewId) -> Result<Option<String>, IrError> {
        super::view_config::resolve_column_control_css(&self.conn, view_id)
    }

    /// How the view's columns sit, read from its layout rule; `None`
    /// when that rule is neither of the two choices.
    pub fn column_flow(&self, view_id: ViewId) -> Result<Option<super::edited_css_seed::ColumnFlow>, IrError> {
        super::edited_css_seed::column_flow(&self.conn, view_id)
    }

    /// How many TEI files the view binds — what a driving file's
    /// pointers will be resolved against.
    pub fn count_bound_tei_files(&self, view_id: ViewId) -> Result<usize, IrError> {
        Ok(super::view_files::list_bindings(&self.conn, view_id)?
            .into_iter()
            .filter(|b| b.kind == super::view_files::ViewFileKind::Tei)
            .count())
    }

    /// Every window of a `file_driven` view, in declared order.
    pub fn list_driven_windows(
        &self,
        view_id: ViewId,
    ) -> Result<Vec<super::driven_grid_read::DrivenWindowEntry>, IrError> {
        super::driven_grid_read::list_driven_windows_ordered(&self.conn, view_id)
    }

    /// Public passthrough to
    /// [`view_edited_styles::element_is_hidden`]. Used by the
    /// Elements-tab list endpoints to compute the derived
    /// `display_hidden` per row from Layer 2 CSS rows.
    pub fn element_is_hidden(&self, view_id: ViewId, element: &str) -> Result<bool, IrError> {
        super::view_edited_styles::element_is_hidden(&self.conn, view_id, element)
    }

    /// Public passthrough to [`view_config::resolve_granularity`] so
    /// the binary's web layer can resolve the effective per-source-file
    /// granularity (view-level keys with per-file overrides applied)
    /// without reaching into the `pub(crate)` connection accessor.
    pub fn resolve_granularity(
        &self,
        view_id: ViewId,
        source_file_id: SourceFileId,
    ) -> Result<crate::config::GranularityConfig, IrError> {
        super::view_config::resolve_granularity(&self.conn, view_id, source_file_id)
    }

    /// Public passthrough to
    /// [`view_config::list_granularities_for_view`]. Returns the
    /// per-file granularity map (one entry per source file that has
    /// `split_config.*` rows), in one SQL round trip, in place of a
    /// `resolve_granularity` loop over N bound TEI files. Files absent from the map use
    /// [`crate::config::GranularityConfig::default`].
    pub fn list_granularities_for_view(
        &self,
        view_id: ViewId,
    ) -> Result<std::collections::HashMap<SourceFileId, crate::config::GranularityConfig>, IrError> {
        super::view_config::list_granularities_for_view(&self.conn, view_id)
    }

    /// Public passthrough to
    /// [`view_edited_styles::element_summary_for_view`]. Returns one
    /// `(element, variant_count, display_hidden)` tuple per element
    /// that has at least one variant card in the view, in a single
    /// SQL round trip, in place of a
    /// `list_edited_styles_for_element` + `element_is_hidden` pair
    /// per element.
    pub fn element_summary_for_view(&self, view_id: ViewId) -> Result<Vec<(String, usize, bool)>, IrError> {
        super::view_edited_styles::element_summary_for_view(&self.conn, view_id)
    }

    /// Public passthrough to
    /// [`query::list_milestone_attrs_for_view`]. Returns the sorted
    /// union of attribute names observed on any milestone element in
    /// the view's bound TEI files, in one batched query pair, in place of a
    /// `list_attributes_for_element_in_view` loop over M milestone
    /// element names.
    pub fn list_milestone_attrs_for_view(&self, view_id: ViewId) -> Result<Vec<String>, IrError> {
        super::query::list_milestone_attrs_for_view(&self.conn, view_id)
    }

    /// Read the view-wide `granularity.preamble_as_separate_chunk`
    /// flag. Returns `false` when the row is absent (the default —
    /// pre-boundary content merges into the first chunk). Surfaced as a
    /// typed accessor so the web layer doesn't need access to the
    /// `pub(crate)` connection.
    pub fn get_preamble_as_separate_chunk(&self, view_id: ViewId) -> Result<bool, IrError> {
        let v: Option<bool> = super::view_config::get(
            &self.conn,
            view_id,
            &super::view_config::ViewConfigKey::GranularityPreambleAsSeparateChunk,
        )?;
        Ok(v.unwrap_or(false))
    }

    /// Whether `slot_relocation_membership` is out of date for this view
    /// — a page-setup slot change marked it stale and no recompute has
    /// run since. Drives the Page-Setup "Recompute layout" affordance.
    /// Returns `false` when the row is absent (the default).
    pub fn get_slot_relocation_stale(&self, view_id: ViewId) -> Result<bool, IrError> {
        let v: Option<bool> =
            super::view_config::get(&self.conn, view_id, &super::view_config::ViewConfigKey::SlotRelocationStale)?;
        Ok(v.unwrap_or(false))
    }

    /// Read the view-wide `view.label_generator`. Returns `None` when
    /// the config row is absent — the Display Unit tab UI treats this as
    /// "no chunk label configured" and shows the seed / restore
    /// affordances.
    pub fn get_view_label_generator(&self, view_id: ViewId) -> Result<Option<crate::config::LabelGenerator>, IrError> {
        super::view_config::get(&self.conn, view_id, &super::view_config::ViewConfigKey::ViewLabelGenerator)
    }

    /// The view's stored `whitespace.rules` as authored (not compiled);
    /// absent reads as an empty list.
    pub fn get_view_whitespace_rules(&self, view_id: ViewId) -> Result<Vec<crate::config::WhitespaceRule>, IrError> {
        super::view_config::get_whitespace_rules(&self.conn, view_id)
    }

    /// The view's stored `links.references` as authored (not compiled);
    /// absent reads as an empty list.
    pub fn get_view_reference_rows(&self, view_id: ViewId) -> Result<Vec<crate::config::ReferenceRow>, IrError> {
        super::view_config::get_reference_rows(&self.conn, view_id)
    }

    /// Read the view-wide `view.chunk_sort_preset` (chunks two-stage
    /// design). Returns `None` when the config row is absent — the
    /// Display Unit tab UI treats this as "no preset authored" and
    /// renders an empty chip list.
    ///
    /// This is a **Layer A read** — safe to call from the Display Unit
    /// tab's config-render path because that path is NOT the render
    /// layer. The preset invariant test (`tests/preset_no_read_at_render.rs`)
    /// gates the actual render layer.
    pub fn get_view_chunk_sort_preset(
        &self,
        view_id: ViewId,
    ) -> Result<Option<crate::config::ChunkSortPreset>, IrError> {
        super::view_config::get(&self.conn, view_id, &super::view_config::ViewConfigKey::ViewChunkSortPreset)
    }

    /// Fetch chunk rows for the Chunks tab as
    /// One [`ChunkTabRow`] per chunk in user-visible
    /// (`chunk_orders.order_index`) order.
    ///
    /// Joins:
    /// - `chunk_labels` for the label (INNER JOIN — Layer B completeness invariant).
    /// - `route_map` for `chunk_idx` (the stable permalink key).
    /// - `nodes` for the root's `element_name` and `source_file_id`.
    /// - `source_files` for the source file's original path (used as the file column; UI displays
    ///   the basename).
    /// - `attributes` (LEFT JOIN) for `@n` on the root — empty for preamble chunks (`<TEI>` /
    ///   `<text>` roots) and for milestones without an `@n`.
    pub fn list_chunks_for_tab(&self, view_id: ViewId) -> Result<Vec<ChunkTabRow>, IrError> {
        let mut stmt = self.conn.prepare(
            "SELECT co.root_node_id, co.order_index, cl.label, \
                    rm.chunk_idx, n.element_name, sf.original_path, a.value \
             FROM chunk_orders co \
             INNER JOIN chunk_labels cl \
               ON co.view_id = cl.view_id AND co.root_node_id = cl.root_node_id \
             INNER JOIN route_map rm \
               ON rm.view_id = co.view_id AND rm.root_node_id = co.root_node_id \
             INNER JOIN nodes n ON n.id = co.root_node_id \
             INNER JOIN source_files sf ON sf.id = n.source_file_id \
             LEFT JOIN attributes a \
               ON a.node_id = co.root_node_id AND a.name = 'n' \
             WHERE co.view_id = ?1 \
             ORDER BY co.order_index",
        )?;
        let rows = stmt
            .query_map([view_id.0], |r| {
                Ok(ChunkTabRow {
                    root_node_id: r.get::<_, i64>(0)?,
                    order_index: r.get::<_, i64>(1)?,
                    label: r.get::<_, String>(2)?,
                    chunk_idx: r.get::<_, i64>(3)?,
                    root_element: r.get::<_, Option<String>>(4)?.unwrap_or_default(),
                    source_file_path: r.get::<_, String>(5)?,
                    root_n_attr: r.get::<_, Option<String>>(6)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Typed accessor for the per-view page-setup grid. Returns `None`
    /// when no grid has been created for this view yet.
    pub fn get_page_setup_grid(&self, view_id: ViewId) -> Result<Option<crate::ir::types::PageSetupGrid>, IrError> {
        super::page_setup::get_grid(&self.conn, view_id)
    }

    /// List all `page_setup_grid_items` for a view in `(row_index,
    /// col_start)` order (v19 list-of-rows subgrid model).
    pub fn list_page_setup_grid_items(
        &self,
        view_id: ViewId,
    ) -> Result<Vec<crate::ir::types::PageSetupGridItem>, IrError> {
        super::page_setup::list_grid_items(&self.conn, view_id)
    }

    /// List all `page_setup_slots` for a view in `name` order.
    pub fn list_page_setup_slots(&self, view_id: ViewId) -> Result<Vec<crate::ir::types::PageSetupSlot>, IrError> {
        super::page_setup::list_slots(&self.conn, view_id)
    }

    /// public passthrough so the binary's web layer (a
    /// separate crate) can list the `view_files` bindings for a view
    /// without reaching into the `pub(crate)` connection accessor.
    pub fn list_view_file_bindings(&self, view_id: ViewId) -> Result<Vec<super::view_files::ViewFileBinding>, IrError> {
        super::view_files::list_bindings(&self.conn, view_id)
    }

    /// diagnostic listing for the cross-ref panel on the
    /// view config page.
    ///
    /// Returns every ref-edge whose **source** node lives in a source
    /// file bound to `view_id`, sits under `<text>` rather than
    /// `<teiHeader>`, AND that is either:
    ///   * unresolved (`target_unresolved = 1`), or
    ///   * resolved with an `alternate_target_node_id` set (i.e. both stages matched different
    ///     files — the panel renders this as a "did you mean…?" hint).
    ///
    /// Header pointers are scoped out: `teiHeader` carries
    /// classification and correspondence metadata (`catRef/@scheme`,
    /// `catRef/@target`, `correspDesc` `persName/@ref`) whose targets
    /// are declarations — `<taxonomy>`, `<category>`, `<person>` —
    /// often held in an edition-wide header file rather than the
    /// per-document files bound to a view. Such a pointer dangling
    /// says nothing about the document's own cross-references, which
    /// is what this panel reports. The edges stay in `ref_edges`
    /// either way; only this listing narrows.
    ///
    /// Containment uses the same load interval model as
    /// [`super::query::element_section_membership_for_view`]: a node N
    /// is under a section root A iff they share a `source_file_id` and
    /// `N.doc_order BETWEEN A.doc_order AND A.subtree_end`. A file may
    /// carry several `<teiHeader>` roots (teiCorpus, multiple `<TEI>`),
    /// hence `EXISTS` rather than a join.
    ///
    /// Results are ordered by `source_path`, then by
    /// `source_node_id`/`attr_name`/`position` for deterministic
    /// rendering.
    ///
    /// Returns an empty vec if the view has no bound files or no
    /// diagnostic-worthy edges. The CLI's link report reads the unresolved
    /// edges of a view's reference rows through
    /// [`super::query::unresolved_tokens_in_files`].
    ///
    /// The `INDEXED BY` on the `teiHeader` probe is load-bearing. Left
    /// to itself the planner reads `idx_nodes_source_doc_order` as a
    /// range scan on `doc_order`, and since the probe is correlated it
    /// re-walks that range per candidate row: on a ~1M-node corpus the
    /// query stops returning at all (measured: >600 s, versus 0.7 s
    /// hinted). Ordering `source_file_id` before `element_name` in the
    /// WHERE clause matches the hinted index's own column order.
    pub fn list_unresolved_refs_for_view(
        &self,
        view_id: ViewId,
    ) -> Result<Vec<super::types::UnresolvedRefDiagnostic>, IrError> {
        let mut stmt = self.conn.prepare(
            "SELECT sf_src.original_path, \
                    re.attr_name, \
                    re.position, \
                    re.raw_target, \
                    re.target_external_path, \
                    re.unresolved_reason, \
                    re.resolved_by, \
                    sf_alt.original_path \
             FROM ref_edges re \
             JOIN nodes n_src              ON re.source_node_id = n_src.id \
             JOIN source_files sf_src      ON n_src.source_file_id = sf_src.id \
             LEFT JOIN nodes n_alt         ON re.alternate_target_node_id = n_alt.id \
             LEFT JOIN source_files sf_alt ON n_alt.source_file_id = sf_alt.id \
             WHERE sf_src.id IN ( \
                 SELECT source_file_id FROM view_files WHERE view_id = ?1 \
             ) \
             AND (re.target_unresolved = 1 OR re.alternate_target_node_id IS NOT NULL) \
             AND NOT EXISTS ( \
                 SELECT 1 FROM nodes h INDEXED BY idx_nodes_source_element_name \
                 WHERE h.source_file_id = n_src.source_file_id \
                   AND h.element_name = 'teiHeader' \
                   AND n_src.doc_order BETWEEN h.doc_order AND h.subtree_end \
             ) \
             ORDER BY sf_src.original_path, re.source_node_id, re.attr_name, re.position",
        )?;
        let rows = stmt
            .query_map(params![view_id.0], |r| {
                Ok(super::types::UnresolvedRefDiagnostic {
                    source_path: r.get(0)?,
                    attr_name: r.get(1)?,
                    position: r.get(2)?,
                    raw_target: r.get(3)?,
                    target_external_path: r.get(4)?,
                    unresolved_reason: r.get(5)?,
                    resolved_by: r.get(6)?,
                    alternate_path: r.get(7)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// List all source files in `id` order.
    pub fn list_source_files(&self) -> Result<Vec<SourceFileRow>, IrError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, original_path, storage_path, registered, loaded_at, content_hash, \
             category \
             FROM source_files ORDER BY id",
        )?;
        let rows = stmt
            .query_map([], |r| {
                let cat_str: String = r.get(6)?;
                let category = crate::ir::view_files::ViewFileKind::from_sql(&cat_str).map_err(|e| {
                    rusqlite::Error::FromSqlConversionFailure(
                        6,
                        rusqlite::types::Type::Text,
                        Box::new(std::io::Error::other(e.to_string())),
                    )
                })?;
                Ok(SourceFileRow {
                    id: SourceFileId(r.get::<_, i64>(0)?),
                    original_path: r.get(1)?,
                    storage_path: r.get(2)?,
                    registered: r.get::<_, i64>(3)? != 0,
                    loaded_at: r.get(4)?,
                    content_hash: r.get(5)?,
                    category,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }
}

// ===== Open-path helpers =================================================

/// Assert that `journal_mode = WAL` actually took effect after the
/// PRAGMA batch. SQLite silently falls back to
/// other modes (typically `DELETE`) on filesystems that do not support
/// WAL — networked filesystems being the main offender.
fn assert_wal_mode(conn: &Connection) -> Result<(), IrError> {
    let mode: String = conn.pragma_query_value(None, "journal_mode", |r| r.get(0))?;
    if mode.eq_ignore_ascii_case("wal") {
        Ok(())
    } else {
        Err(IrError::WalNotApplied { actual: mode })
    }
}

/// Map `Connection::open` failures to user-facing error variants.
/// `SQLITE_CORRUPT*` becomes `IrError::Corrupt`; all
/// other rusqlite errors pass through unchanged.
fn map_open_error(err: rusqlite::Error) -> IrError {
    if is_corrupt_error(&err) {
        IrError::Corrupt { source: err }
    } else {
        IrError::Sqlite(err)
    }
}

/// Map errors raised by `bootstrap` (PRAGMAs, WAL assertion, schema
/// init). Specifically, lift `SQLITE_CORRUPT*` from inside a wrapped
/// `IrError::Sqlite` into `IrError::Corrupt`. Other
/// variants (`WalNotApplied`, ...) pass through unchanged.
fn map_bootstrap_error(err: IrError) -> IrError {
    match err {
        IrError::Sqlite(e) if is_corrupt_error(&e) => IrError::Corrupt { source: e },
        other => other,
    }
}

/// Explicitly-created index names on `conn`. SQLite's implicit
/// `sqlite_autoindex_*` entries carry a NULL `sql`, belong to
/// UNIQUE/PRIMARY KEY constraints, and cannot be dropped — excluded.
pub fn on_disk_index_names(conn: &Connection) -> Result<Vec<String>, IrError> {
    let mut stmt = conn.prepare(
        "SELECT name FROM sqlite_master \
          WHERE type = 'index' AND sql IS NOT NULL \
          ORDER BY name",
    )?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
    rows.collect::<Result<_, _>>().map_err(IrError::from)
}

// ===== Backup / restore (binary snapshot) ==============================

/// Drain the WAL into the main database file so a subsequent
/// file-level copy or move captures all committed data.
///
/// Opens through [`IrDb::open`] (which asserts WAL mode) rather than a
/// bare `Connection::open`, which only `IrDb` may call
/// (`check-datei-no-fs.sh`). `wal_checkpoint(TRUNCATE)` blocks on
/// nothing it can't take — frames held by another connection's open
/// write transaction are left in the WAL, so a checkpoint only
/// guarantees *committed* state is folded into the main file.
pub fn checkpoint_wal(db_path: &Path) -> Result<(), IrError> {
    let db = IrDb::open(db_path)?;
    db.checkpoint_truncate()?;
    db.close()
}

/// What `PRAGMA wal_checkpoint(TRUNCATE)` reported.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WalCheckpoint {
    pub busy: i64,
    pub log: i64,
}

/// Look up the `SourceFileId` for an `original_path` without
/// registering. Returns `None` if no such row exists.
///
/// Used by the file-delete hook to decide whether the cascade-deleting
/// `DELETE FROM source_files` has anything to delete (an unprocessed
/// file may be on disk but absent from the IR).
pub fn lookup_source_file_id_by_path(conn: &Connection, original_path: &str) -> Result<Option<SourceFileId>, IrError> {
    let id: Option<i64> = conn
        .query_row(
            "SELECT id FROM source_files WHERE original_path = ?1",
            params![original_path],
            |r| r.get(0),
        )
        .optional()?;
    Ok(id.map(SourceFileId))
}

/// Defense-in-depth: look up a source file by its
/// `original_path` and return both the id and the stored category.
///
/// Callers binding files to a view must verify that the requested
/// `ViewFileKind` matches the stored category before issuing the
/// bind. The UI already filters by category, but a hand-crafted
/// payload could otherwise sneak a CSS file into the TEI slot.
pub fn lookup_source_file_with_category(
    conn: &Connection,
    original_path: &str,
) -> Result<Option<(SourceFileId, super::view_files::ViewFileKind)>, IrError> {
    let row: Option<(i64, String)> = conn
        .query_row(
            "SELECT id, category FROM source_files WHERE original_path = ?1",
            params![original_path],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)),
        )
        .optional()?;
    match row {
        None => Ok(None),
        Some((id, cat)) => {
            let kind = super::view_files::ViewFileKind::from_sql(&cat)?;
            Ok(Some((SourceFileId(id), kind)))
        }
    }
}

/// Content-hash short-circuit: read the stored `content_hash` for a
/// source file row.
///
/// Returns `Ok(None)` if the row exists but has not yet been loaded
/// (NULL `content_hash`). Returns `Err(IrError::Invariant)` if the row
/// does not exist — callers should already have a `SourceFileId` from
/// `register_source_file_in_conn` / `lookup_source_file_id_by_path`.
pub fn source_file_content_hash(conn: &Connection, sf_id: SourceFileId) -> Result<Option<String>, IrError> {
    let hash: Option<Option<String>> = conn
        .query_row("SELECT content_hash FROM source_files WHERE id = ?1", params![sf_id.0], |r| {
            r.get::<_, Option<String>>(0)
        })
        .optional()?;
    match hash {
        None => Err(IrError::Invariant("source_file_content_hash: source_file id not found")),
        Some(maybe) => Ok(maybe),
    }
}

/// In-transaction read of a view's `cache_generation`.
///
/// The view row's `cache_generation` defaults to `0`; the caller's
/// lifecycle hook bumps it after the route map is mutated.
/// Free-function form of [`IrDb::view_cache_generation`] for callers
/// that only have `&Connection` (e.g. inside a `LifecycleTx`).
///
/// The view-create hook reads the cache generation of the view it
/// just created so the resulting `ViewState::new_unprocessed`
/// matches the on-disk value.
pub fn view_cache_generation_in_conn(conn: &Connection, view_id: ViewId) -> Result<i64, IrError> {
    let value: Option<i64> = conn
        .query_row("SELECT cache_generation FROM views WHERE id = ?1", params![view_id.0], |r| {
            r.get(0)
        })
        .optional()?;
    value.ok_or(IrError::Invariant("view_cache_generation: view id not found"))
}
/// Lowercase-kebab view slug: ASCII lowercase letters, digits and `-`,
/// starting and ending with a letter or digit. A view's `views.name`, its
/// on-disk directory and its URL segment all use it.
pub fn is_valid_view_slug(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.is_empty() {
        return false;
    }
    let is_lower_alnum = |b: u8| b.is_ascii_digit() || b.is_ascii_lowercase();
    if !is_lower_alnum(bytes[0]) || !is_lower_alnum(bytes[bytes.len() - 1]) {
        return false;
    }
    bytes.iter().all(|&b| is_lower_alnum(b) || b == b'-')
}

/// View names a view may not take: the presenter's own routes
/// (`/{project}/search`, `/{project}/theme.css`, `/{project}/logo.svg`), and the path dot-segments
/// `.` and `..`, which a browser collapses, so a view under either would be addressed outside
/// its project.
const RESERVED_VIEW_NAMES: [&str; 5] = ["search", "theme.css", "logo.svg", ".", ".."];

/// Whether `name` is a reserved view name, in any ASCII case.
pub fn is_reserved_view_name(name: &str) -> bool {
    RESERVED_VIEW_NAMES.iter().any(|reserved| name.eq_ignore_ascii_case(reserved))
}

/// Look up a view's `id` by its opaque internal `name` column.
///
/// Returns `Ok(None)` if no row matches. Used by hot-path handlers that
/// need to resolve a view id from its slug (the IR `views.name` column).
pub fn find_view_id_by_name_in_conn(conn: &Connection, name: &str) -> Result<Option<ViewId>, IrError> {
    let row: Option<i64> = conn
        .query_row("SELECT id FROM views WHERE name = ?1", params![name], |r| r.get(0))
        .optional()?;
    Ok(row.map(ViewId))
}

/// The label of the view `view_id`.
pub fn view_label_in_conn(conn: &impl crate::Reads, view_id: ViewId) -> Result<String, IrError> {
    let conn = crate::handle::conn(conn);
    Ok(conn.query_row("SELECT label FROM views WHERE id = ?1", params![view_id.0], |r| r.get(0))?)
}

/// Per-source-file existence probe: does this file contain any node
/// whose `element_name` equals the given name?
///
/// Used by `seed_per_file_split_defaults` at view / file bind time to
/// decide whether the file's per-file split rule should default to
/// splitting at `<pb>` or to whole-file. Backed by
/// `idx_nodes_source_element_name`.
pub fn source_file_has_element_in_conn(
    conn: &Connection,
    source_file_id: SourceFileId,
    element_name: &str,
) -> Result<bool, IrError> {
    let exists: i64 = conn.query_row(
        "SELECT EXISTS (\
            SELECT 1 FROM nodes \
             WHERE source_file_id = ?1 \
               AND element_name = ?2\
         )",
        params![source_file_id.0, element_name],
        |r| r.get(0),
    )?;
    Ok(exists != 0)
}

/// List every `(view_id, label)` pair that binds the given source file.
///
/// When the file-delete handler encounters
/// [`IrError::SourceFileBound`] from
/// [`crate::ir::view_files::assert_unbound`], it uses this helper to
/// surface a clean operator-readable 409 body listing which views block
/// the delete. Ordered by label (then id) for stable display.
pub fn list_views_bound_to_source_file_in_conn(
    conn: &Connection,
    sf_id: SourceFileId,
) -> Result<Vec<(ViewId, String)>, IrError> {
    let mut stmt = conn.prepare(
        "SELECT DISTINCT v.id, v.label \
           FROM views v \
     INNER JOIN view_files vf ON v.id = vf.view_id \
          WHERE vf.source_file_id = ?1 \
          ORDER BY v.label, v.id",
    )?;
    let rows = stmt.query_map(params![sf_id.0], |r| {
        let id: i64 = r.get(0)?;
        let label: String = r.get(1)?;
        Ok((ViewId(id), label))
    })?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

/// List every `ViewId` in the project.
///
/// Used by the pointer-config change hook to bump `cache_generation`
/// for every view (pointer config is project-scoped: a change
/// invalidates the route map of every view in the project).
pub fn list_all_view_ids_in_conn(conn: &Connection) -> Result<Vec<ViewId>, IrError> {
    let mut stmt = conn.prepare("SELECT id FROM views")?;
    let rows = stmt.query_map([], |r| r.get::<_, i64>(0))?;
    let mut out = Vec::new();
    for row in rows {
        out.push(ViewId(row?));
    }
    Ok(out)
}

/// Post-v8: list every `(view_id, label)` pair for the admin tree page.
/// Ordered by `label` for stable display, with `id` as a deterministic
/// tiebreaker.
pub fn list_views_in_conn(conn: &Connection) -> Result<Vec<(ViewId, String)>, IrError> {
    let mut stmt = conn.prepare("SELECT id, label FROM views ORDER BY label, id")?;
    let rows = stmt.query_map([], |r| {
        let id: i64 = r.get(0)?;
        let label: String = r.get(1)?;
        Ok((ViewId(id), label))
    })?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

/// List every `(view_id, name)` pair, ordered by id. `name` is the slug
/// that `view_spec::materialize` and `recompose_view_css` key by — used
/// by the derived-rebuild orchestrator and by boot to enumerate a
/// project's views.
pub fn list_views_with_names_in_conn(conn: &Connection) -> Result<Vec<(ViewId, String)>, IrError> {
    let mut stmt = conn.prepare("SELECT id, name FROM views ORDER BY id")?;
    let rows = stmt.query_map([], |r| {
        let id: i64 = r.get(0)?;
        let name: String = r.get(1)?;
        Ok((ViewId(id), name))
    })?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

/// List every `(view_id, name, label)` triple, ordered by id — the slug
/// (URL segment) and its display label in one read.
pub fn list_views_with_slug_and_label_in_conn(conn: &Connection) -> Result<Vec<(ViewId, String, String)>, IrError> {
    let mut stmt = conn.prepare("SELECT id, name, label FROM views ORDER BY id")?;
    let rows = stmt.query_map([], |r| {
        let id: i64 = r.get(0)?;
        let name: String = r.get(1)?;
        let label: String = r.get(2)?;
        Ok((ViewId(id), name, label))
    })?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

/// List every published view (`view.published` = `true`) as
/// `(view_id, name, label)`, ordered by id — the same shape as
/// [`list_views_with_slug_and_label_in_conn`].
pub fn published_views_in_conn(conn: &Connection) -> Result<Vec<(ViewId, String, String)>, IrError> {
    let mut out = Vec::new();
    for (id, name, label) in list_views_with_slug_and_label_in_conn(conn)? {
        if super::view_config::resolve_published(conn, id)? {
            out.push((id, name, label));
        }
    }
    Ok(out)
}

/// Returns true if the given `rusqlite::Error` represents a corrupt
/// or unreadable database file.
///
/// Two SQLite primary codes map to "the on-disk file isn't a usable IR
/// DB" from the user's point of view:
///
/// - `SQLITE_CORRUPT` (11) — internal page consistency violation.
/// - `SQLITE_NOTADB` (26) — the file's magic header doesn't match; commonly seen when the header is
///   truncated or overwritten.
///
/// Both surface to the GUI as `IrError::Corrupt` with the same
/// remediation message ("delete and reload"), because the recovery
/// is identical.
fn is_corrupt_error(err: &rusqlite::Error) -> bool {
    use rusqlite::ErrorCode;
    if let rusqlite::Error::SqliteFailure(sqlite_err, _) = err {
        if matches!(sqlite_err.code, ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase) {
            return true;
        }
        let primary = sqlite_err.extended_code & 0xFF;
        return primary == rusqlite::ffi::SQLITE_CORRUPT || primary == rusqlite::ffi::SQLITE_NOTADB;
    }
    false
}
