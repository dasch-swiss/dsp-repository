//! [`CoreError`]: the errors of the read model's logic that runs no SQL.
//!
//! `datei-store`'s `IrError` holds every failure of the read model, SQLite's among them, and
//! converts a `CoreError` variant into its own variant of the same name, so a caller matching
//! `CoreError::InvalidConfig` sees one raised here too.

use thiserror::Error;

/// Errors raised by the core's configuration, profile and search-string logic.
#[derive(Error, Debug)]
pub enum CoreError {
    /// A configuration value that does not parse or validate.
    #[error("invalid IR config: {0}")]
    InvalidConfig(String),

    /// An invariant the type system cannot express was violated: a bug.
    #[error("ir invariant violated: {0}")]
    Invariant(&'static str),

    /// A named thing the configuration refers to does not exist.
    #[error("not found: {0}")]
    NotFound(String),

    /// A search profile with one or more problems.
    #[error("invalid search profile: {}", .0.iter().map(|p| p.to_string()).collect::<Vec<_>>().join("; "))]
    SearchProfileInvalid(Vec<crate::ir::search_profile::ProfileProblem>),

    #[error("config toml parse error: {0}")]
    TomlParse(#[from] toml::de::Error),

    #[error("config toml serialise error: {0}")]
    TomlSerialize(#[from] toml::ser::Error),
}
