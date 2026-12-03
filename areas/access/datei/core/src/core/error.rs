//! Error types for the TEI prototype

use thiserror::Error;

use crate::ir::CoreError;

/// Top-level error type
#[derive(Error, Debug)]
pub enum TeiProtoError {
    #[error(transparent)]
    Odd(#[from] OddParseError),

    #[error(transparent)]
    Tei(#[from] TeiParseError),

    #[error(transparent)]
    Config(#[from] ConfigError),

    #[error(transparent)]
    Edition(#[from] EditionError),

    #[error(transparent)]
    View(#[from] ViewError),

    #[error(transparent)]
    Ir(#[from] CoreError),

    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// Errors from edition discovery
#[derive(Error, Debug)]
pub enum EditionError {
    #[error("no TEI-XML files found in project-data directory")]
    NoTeiFiles,

    #[error("project-data directory not found: {0}")]
    ProjectDataNotFound(String),

    #[error("I/O error accessing {0}: {1}")]
    Io(String, #[source] std::io::Error),
}

/// Errors from ODD parsing
#[derive(Error, Debug)]
pub enum OddParseError {
    #[error("XML parse error: {0}")]
    XmlParse(#[from] roxmltree::Error),

    #[error("missing <schemaSpec> element in ODD")]
    MissingSchemaSpec,

    #[error("missing @ident attribute on <schemaSpec>")]
    MissingIdent,

    #[error(transparent)]
    Files(#[from] crate::files::ProjectFilesError),
}

/// Errors from TEI-XML parsing
#[derive(Error, Debug)]
pub enum TeiParseError {
    #[error("XML parse error at position {position}: {message}")]
    XmlParse { position: usize, message: String },

    #[error("malformed UTF-8 at position {position}")]
    Utf8Error { position: usize },

    #[error("unsupported encoding: {encoding}")]
    UnsupportedEncoding { encoding: String },
}

/// Errors from configuration loading
#[derive(Error, Debug)]
pub enum ConfigError {
    #[error("failed to read config file: {0}")]
    Io(#[from] std::io::Error),

    #[error("invalid TOML: {0}")]
    Parse(#[from] toml::de::Error),
}

/// Errors from storage operations
#[derive(Error, Debug)]
pub enum StorageError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("failed to serialize config: {0}")]
    Serialize(#[from] toml::ser::Error),

    #[error("failed to deserialize config: {0}")]
    Deserialize(#[from] toml::de::Error),

    /// The supplied relative path violates one of the rules enforced
    /// by `FilesystemStorage::validate_relative_path` (empty, leading
    /// `/`, `..`/`.` segment, NUL byte, backslash, hidden-prefix
    /// segment, drive letter, oversized path/segment).
    #[error("invalid relative path '{path}': {reason}")]
    InvalidRelativePath { path: String, reason: String },
}

/// Errors from publication unit discovery and operations
#[derive(Error, Debug)]
pub enum PubUnitError {
    #[error("publication unit not found: {0}")]
    NotFound(String),

    #[error("configuration error: {0}")]
    ConfigError(String),

    #[error("file not found: {0}")]
    FileNotFound(String),
}

/// Errors from view discovery and operations.
///
/// An empty view is legitimate; view-not-found is covered by `NotFound`.
#[derive(Error, Debug)]
pub enum ViewError {
    #[error("view not found: {0}")]
    NotFound(String),

    #[error("configuration error: {0}")]
    ConfigError(String),

    #[error("I/O error accessing {0}: {1}")]
    Io(String, #[source] std::io::Error),

    #[error("failed to parse config at {0}: {1}")]
    ConfigParse(String, #[source] toml::de::Error),

    #[error("view config not found: {0}")]
    ConfigMissing(String),

    #[error("failed to serialize config: {0}")]
    ConfigSerialize(String),

    #[error("referenced file not found: {0}")]
    ReferencedFileNotFound(String),

    #[error("invalid file reference format: {0}")]
    InvalidReference(String),
}
