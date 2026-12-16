//! Error type for the IR (intermediate representation) layer.
//!
//! `IrError` consolidates failure modes that arise across the IR module
//! tree: SQLite I/O, schema migration, load, resolve, routing, render,
//! and configuration-document (de)serialisation. `crate::ir` re-exports
//! it beside `datei-core`'s `CoreError`, whose variants it repeats.

use std::path::PathBuf;

pub use datei_core::ir::error::*;
use thiserror::Error;

use crate::core::TeiParseError;

/// A group of configuration documents the converter can bring current.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConvertibleConfig {
    pub formats: std::ops::RangeInclusive<u32>,
    pub schemas: &'static [u32],
    /// The group predates the renamed selectors and tables.
    pub renames: bool,
    /// The group predates logical paths.
    pub rewrites_paths: bool,
}

/// Every (format, schema) pair the converter accepts. The converter reads
/// this table and the refusal message is derived from it, so a version bump
/// edits one place.
pub fn convertible_configs() -> [ConvertibleConfig; 6] {
    let group =
        |formats, schemas, renames, rewrites_paths| ConvertibleConfig { formats, schemas, renames, rewrites_paths };
    [
        group(6..=7, &[63, 64], true, true),
        group(8..=8, &[65], false, true),
        group(9..=11, &[66], false, false),
        group(11..=12, &[67], false, false),
        group(12..=12, &[68, 69], false, false),
        group(13..=14, &[70], false, false),
    ]
}

/// The group convertible from `format` at `schema`, if any.
pub fn convertible_config(format: u32, schema: u32) -> Option<ConvertibleConfig> {
    convertible_configs()
        .into_iter()
        .find(|g| g.formats.contains(&format) && g.schemas.contains(&schema))
}

fn convertible_summary() -> String {
    let join = |numbers: Vec<u32>| numbers.iter().map(u32::to_string).collect::<Vec<_>>().join(" and ");
    convertible_configs()
        .iter()
        .map(|g| {
            let formats = join(g.formats.clone().collect());
            format!("formats {formats} at schemas {}", join(g.schemas.to_vec()))
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Errors raised by the IR layer.
#[derive(Error, Debug)]
pub enum IrError {
    /// Wrapper around a `rusqlite` error (connection, prepare, exec, txn).
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),

    /// Wrapper around regex compilation/execution (used for `<prefixDef>`
    /// `match_pattern` evaluation during resolve).
    #[error("regex error: {0}")]
    Regex(#[from] regex::Error),

    /// Wrapper around JSON (de)serialisation for `pointer_config_json`,
    /// `split_rule_json`, and `label_data_json`.
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),

    /// Wrapper around TEI XML parser errors raised by
    /// `parse_tei_for_load` during load.
    #[error(transparent)]
    Tei(#[from] TeiParseError),

    /// I/O error (file system access, sha256 over `xml.as_bytes()`,
    /// reading the source XML during load).
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),

    /// `journal_mode = WAL` was requested but SQLite silently fell back
    /// to another mode. Indicates the underlying filesystem does not
    /// support WAL (typically a networked FS). The IR DB must live on a
    /// local POSIX filesystem.
    #[error(
        "journal_mode = WAL did not apply (got {actual:?}). \
         IR DB must live on a local POSIX filesystem; networked filesystems \
         (NFS, SMB) are unsupported."
    )]
    WalNotApplied { actual: String },

    /// Project IR DB file is corrupt (`SQLITE_CORRUPT`). Recovery is
    /// "delete and reload"; source TEI files on disk are the source
    /// of truth.
    #[error(
        "project IR DB is corrupt: {source}. \
         Delete the project DB and reload; source TEI files on disk are the \
         source of truth."
    )]
    Corrupt { source: rusqlite::Error },

    /// A token of structurally valid `pointer_config_json`/`split_rule_json`
    /// referenced an unknown variant or violated a documented invariant.
    #[error("invalid IR config: {0}")]
    InvalidConfig(String),

    /// Generic catch-all for invariant violations the type system cannot
    /// express (e.g., stack underflow in the load walker, which would
    /// indicate a bug in `quick_xml` or our reader). Should never fire in
    /// production.
    #[error("ir invariant violated: {0}")]
    Invariant(&'static str),

    /// A row or chunk lookup returned no result. Used by render/route
    /// helpers when a caller requests, e.g. a chunk index out of range.
    #[error("not found: {0}")]
    NotFound(String),

    /// The post-COMMIT `pragma_foreign_key_check` returned a row,
    /// meaning some FK value (e.g. `route_map.root_node_id` or
    /// `view_files.source_file_id`) points at a row that does not
    /// exist. Fields mirror the columns of the table-valued pragma.
    #[error(
        "foreign-key violation: table={table} rowid={rowid} \
         parent={parent} fkid={fkid}. Delete the project DB and rebuild from sources."
    )]
    ForeignKeyViolation { table: String, rowid: i64, parent: String, fkid: i64 },

    /// An attempt to insert a view whose slug (`views.name`) is
    /// already taken. The `views_name_uniq` UNIQUE index surfaces this
    /// as a constraint violation at the SQLite layer; the lifecycle
    /// helpers translate it into this variant so callers can render a
    /// clean 409.
    #[error("slug collision: `{slug}` already used by {existing_kind}")]
    SlugCollision { slug: String, existing_kind: String },

    /// A view was named with a reserved name: `search` and `index` name
    /// the presenter's search and index routes.
    #[error("view name `{name}` is reserved")]
    ReservedViewName { name: String },

    /// A file-delete handler attempted to remove a `source_files`
    /// row that is still bound to at least one view via
    /// `view_files`. Surfaced by
    /// [`crate::ir::view_files::assert_unbound`] so the lifecycle
    /// handler can refuse the delete with a 409. The
    /// SQLite FK on `view_files.source_file_id` is RESTRICT, so a
    /// raw `DELETE` would surface this as a generic constraint
    /// error; the typed variant lets handlers branch cleanly.
    #[error(
        "source file {source_file_id} is bound by {binding_count} view(s); \
         unbind from all views before deleting"
    )]
    SourceFileBound { source_file_id: i64, binding_count: i64 },

    /// A SQLite constraint failure (UNIQUE, FK, CHECK) that the
    /// lifecycle helpers want to surface verbatim rather than
    /// collapse into the generic `Sqlite` variant. Carrying the
    /// underlying `rusqlite::Error` keeps the SQLite extended code
    /// and message available to callers (e.g. for matching
    /// `SQLITE_CONSTRAINT_FOREIGNKEY` separately from
    /// `SQLITE_CONSTRAINT_UNIQUE`).
    #[error("sqlite constraint violation: {0}")]
    SqliteConstraint(rusqlite::Error),

    /// The read-only deadpool pool failed to build or could not hand out a
    /// connection within the checkout wait. Carries the underlying message;
    /// a read that panics or is cancelled is `ReadPanicked` or
    /// `ReadCancelled`.
    #[error("read-only pool error: {0}")]
    Pool(String),

    /// A read panicked on the pool's thread; the connection is dropped. Not worth retrying.
    #[error("a read of the read model panicked: {0}")]
    ReadPanicked(String),

    /// The pool cancelled a read. Not worth retrying.
    #[error("a read of the read model was cancelled")]
    ReadCancelled,

    /// A build's cancellation check answered `true` between two units of its work. The
    /// transaction the build was writing in is rolled back.
    #[error("the build was cancelled")]
    BuildCancelled,

    /// A read model's `PRAGMA user_version` does not equal the current
    /// [`crate::ir::schema::SCHEMA_VERSION`]; `path` is the offending
    /// file. Raised by [`crate::ir::db::IrDb::open`] and
    /// [`crate::ir::readonly::ReadModel::open`]. The recovery is to rebuild the read model.
    #[error(
        "read model {} is schema v{found}; this build reads v{expected}. \
         Rebuild it from its files and configuration.",
        path.display()
    )]
    SchemaVersionMismatch { path: PathBuf, found: i64, expected: u32 },

    /// A re-upload tried to register the same `original_path` under a
    /// category different from the one already recorded in
    /// `source_files.category`. The upload-reconcile path rejects the
    /// entire batch on this signal; the lower-level
    /// `register_source_file_in_conn` surfaces it so any caller (not
    /// just reconcile) gets the same atomic guarantee.
    #[error(
        "category conflict for '{original_path}': already registered as \
         '{existing_category}', re-upload requested '{requested_category}'"
    )]
    SourceFileCategoryConflict {
        original_path: String,
        existing_category: String,
        requested_category: String,
    },

    /// A path that is not a logical path.
    #[error(transparent)]
    Layout(#[from] crate::files::LayoutError),

    /// A project's files could not be opened, or a file the layout lists
    /// could not be read. Names the entry.
    #[error(transparent)]
    Files(#[from] crate::files::ProjectFilesError),

    /// An image map or one of its tables breaks the format; every problem
    /// is listed with its file and line.
    #[error(transparent)]
    ImageMap(#[from] crate::ir::image_map::ImageMapErrors),

    /// A configuration document (TOML) failed to deserialise.
    #[error("config toml parse error: {0}")]
    TomlParse(#[from] toml::de::Error),

    /// A configuration document (TOML) failed to serialise.
    #[error("config toml serialise error: {0}")]
    TomlSerialize(#[from] toml::ser::Error),

    /// A search profile failed validation; every problem is listed.
    #[error("invalid search profile: {}", .0.iter().map(|p| p.to_string()).collect::<Vec<_>>().join("; "))]
    SearchProfileInvalid(Vec<crate::ir::search_profile::ProfileProblem>),

    /// The realisation declaration failed validation; every problem is listed.
    #[error("invalid realisations: {}", .0.iter().map(|p| p.to_string()).collect::<Vec<_>>().join("; "))]
    RealisationInvalid(Vec<datei_core::processing::realisation::RealisationProblem>),

    /// An applied configuration references something the current state
    /// cannot resolve: a source-file `original_path` absent from the
    /// loaded snapshot, a page-setup slot name with no matching slot,
    /// an unknown split field, or a malformed `view_config` key. Restore
    /// is snapshot-scoped: a config only applies against the loaded
    /// snapshot it was captured with.
    #[error("unresolved config reference: {0}")]
    UnresolvedConfigRef(String),

    /// An applied configuration document's `schema_version` /
    /// `config_format_version` does not match this build. There is no
    /// migration (CLAUDE.md "no backwards compatibility"); re-export the
    /// configuration from a matching build.
    #[error(
        "config version mismatch: document schema v{found_schema} / format \
         v{found_format}, this build expects schema v{expected_schema} / \
         format v{expected_format}"
    )]
    ConfigVersionMismatch {
        found_schema: u32,
        expected_schema: u32,
        found_format: u32,
        expected_format: u32,
    },

    /// The configuration converter could not read its input as a
    /// configuration document.
    #[error("cannot convert configuration: {0}")]
    ConfigConvertParse(String),

    /// The converter refuses a document of a newer format than this build.
    #[error(
        "cannot convert configuration: document is format v{found_format}, \
         newer than this build's format v{current_format}"
    )]
    ConfigConvertTooNew { found_format: u32, current_format: u32 },

    /// The converter refuses a document whose format and schema it cannot
    /// bring current.
    #[error(
        "cannot convert configuration: document is format v{found_format} \
         at schema v{found_schema}; only {} convert",
        convertible_summary()
    )]
    ConfigConvertUnsupported { found_format: u32, found_schema: u32 },

    /// The paths of a document do not share one directory name to drop:
    /// some have one segment and some more, or they start with more than
    /// one name.
    #[error(
        "cannot convert configuration: the paths do not share one directory name \
         to drop: {paths:?}"
    )]
    ConfigConvertMixedPaths { paths: Vec<String> },

    /// Paths that do not start with the directory name given to drop.
    #[error("cannot convert configuration: these paths do not start with '{prefix}/': {paths:?}")]
    ConfigConvertPrefixMissing { prefix: String, paths: Vec<String> },

    /// A path field that is not a logical path after conversion.
    #[error("cannot convert configuration: {location}: {source}")]
    ConfigConvertPath { location: String, source: crate::files::LayoutError },

    /// A chunk's `durable_id` has no `~` separating its file token.
    #[error(
        "cannot convert configuration: view {view:?}, chunk {chunk:?}: \
         the durable id has no '~'"
    )]
    ConfigConvertChunkId { view: String, chunk: String },

    /// A JSON-valued configuration entry the converter rewrites is not
    /// valid JSON of its shape.
    #[error("cannot convert configuration: view {view:?}, key {key}: {message}")]
    ConfigConvertJson { view: String, key: String, message: String },

    /// A table name in the document breaks the table name rule, e.g. it
    /// is reserved for the classes of a table's own markup.
    #[error("cannot convert configuration: view {view:?}, table {table:?}: {message}")]
    ConfigConvertTableName { view: String, table: String, message: String },

    /// The converted document does not read back as a configuration
    /// document.
    #[error("converted configuration does not read back: {0}")]
    ConfigConvertOutput(String),

    /// An applied configuration document was exported from a different
    /// project than the one it is being applied to.
    #[error("config project mismatch: document is for '{found}', target is '{expected}'")]
    ConfigProjectMismatch { found: String, expected: String },

    /// A TEI file bound to a view the search index covers has no
    /// `content_hash`, so the index cannot record which content it holds.
    #[error("source file '{path}' is bound to a searched view but has no content hash; load it")]
    SearchSourceNotLoaded { path: String },

    /// The search index build failed on one file of one view; nothing of
    /// the build was kept.
    #[error("search index build failed in view '{view}', file '{file}': {source}")]
    SearchIndexBuild { view: String, file: String, source: Box<IrError> },

    /// The full-text index the build wrote failed its integrity check;
    /// nothing of the build was kept.
    #[error("search index build failed: the full-text index failed its integrity check: {source}")]
    SearchIndexCorrupt { source: rusqlite::Error },

    /// The search index build could not take the project's write lock.
    #[error("another write to this project is in progress, most likely a running search-index build")]
    SearchIndexBusy,

    /// The search index was built from inputs that differ from the
    /// current ones; publishing it would ship stale results.
    #[error("the search index is out of date: {}", join_causes(causes))]
    SearchIndexOutOfDate { causes: Vec<crate::ir::search_index::Cause> },

    /// A TEI file bound to a view with fields has no `content_hash`, so the
    /// build cannot record which content the values were read from.
    #[error("source file '{path}' is bound to a view with fields but has no content hash; load it")]
    FieldsSourceNotLoaded { path: String },

    /// The field build could not take the project's write lock.
    #[error("another write to this project is in progress, most likely a running build-fields")]
    FieldsBusy,

    /// The field values were built from inputs that differ from the
    /// current ones; publishing them would ship stale values.
    #[error("the field values are out of date: {}", join_field_causes(causes))]
    FieldsOutOfDate { causes: Vec<crate::ir::fields_index::Cause> },

    /// The prepared navigation was built from inputs that differ from the
    /// current ones; publishing it would ship rows that disagree with the
    /// text.
    #[error("the prepared navigation is out of date: {}", join_nav_causes(causes))]
    NavigationOutOfDate { causes: Vec<crate::ir::nav_prepared::Cause> },

    /// A published view has tables, and the navigation was never prepared.
    #[error("the navigation is not prepared")]
    NavigationNotPrepared,

    /// The project's search dimensions break a limit on their values in
    /// the searched views.
    #[error("{0}")]
    DimensionProblem(#[from] crate::ir::search_query::DimensionProblem),
}

fn join_causes(causes: &[crate::ir::search_index::Cause]) -> String {
    causes.iter().map(ToString::to_string).collect::<Vec<_>>().join("; ")
}

fn join_nav_causes(causes: &[crate::ir::nav_prepared::Cause]) -> String {
    causes.iter().map(ToString::to_string).collect::<Vec<_>>().join("; ")
}

fn join_field_causes(causes: &[crate::ir::fields_index::Cause]) -> String {
    causes.iter().map(ToString::to_string).collect::<Vec<_>>().join("; ")
}

impl IrError {
    /// Constructor helper for [`IrError::NotFound`]. Avoids `String`
    /// allocation at call sites that already have a formatted message.
    pub fn not_found(msg: impl Into<String>) -> Self {
        Self::NotFound(msg.into())
    }
}

/// A core failure is the store variant of the same name, so a match on `IrError` sees it whether
/// the core or the store raised it.
impl From<CoreError> for IrError {
    fn from(error: CoreError) -> Self {
        match error {
            CoreError::InvalidConfig(message) => IrError::InvalidConfig(message),
            CoreError::Invariant(message) => IrError::Invariant(message),
            CoreError::NotFound(message) => IrError::NotFound(message),
            CoreError::SearchProfileInvalid(problems) => IrError::SearchProfileInvalid(problems),
            CoreError::TomlParse(error) => IrError::TomlParse(error),
            CoreError::TomlSerialize(error) => IrError::TomlSerialize(error),
        }
    }
}

impl From<datei_ports::LogicalPathError> for IrError {
    fn from(error: datei_ports::LogicalPathError) -> Self {
        IrError::Layout(crate::files::LayoutError::from(error))
    }
}

impl From<crate::processing::css_root_url::RootRelativeUrl> for IrError {
    fn from(error: crate::processing::css_root_url::RootRelativeUrl) -> Self {
        IrError::InvalidConfig(error.to_string())
    }
}
