//! A project's files as the engine sees them: logical paths, relative
//! to the edition's root, read through a [`ProjectFiles`] from a
//! [`FileSource`] that serves the layout and each file by its logical
//! path. This module has no filesystem access.

mod layout;
mod project;

pub use datei_ports::{FileSource, LogicalPath, PortError};
pub use layout::{ContentHash, FileLayout, FileRole, HashError, LayoutEntry};
pub use project::{ProjectFiles, ProjectFilesError, LAYOUT_FILE_NAME};

/// A path or layout the engine refuses. Each variant names the entry.
///
/// An `entry` is a layout entry's `@target` as written, or `#n` (its
/// 1-based position) when it has none.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LayoutError {
    #[error("`{path}` is not a logical path: {reason}")]
    BadPath { path: String, reason: String },
    #[error("`{path}` leaves the edition's root")]
    PathEscapesRoot { path: String },
    #[error("`{path}` is listed twice in the file layout")]
    DuplicatePath { path: String },
    #[error("`{path}` and `{existing}` differ only by ASCII case, so they are one file on a case-insensitive disk")]
    CaseCollision { path: String, existing: String },
    #[error("file-layout entry `{entry}`: {reason}")]
    BadEntry { entry: String, reason: String },
    #[error("the document has no `listBibl type=\"file-layout\"` in the TEI namespace")]
    NoFileLayout,
    #[error("the document has more than one `listBibl type=\"file-layout\"`")]
    SecondFileLayout,
    #[error("the file layout is not well-formed XML: {reason}")]
    IllFormed { reason: String },
}

impl From<datei_ports::LogicalPathError> for LayoutError {
    fn from(error: datei_ports::LogicalPathError) -> Self {
        match error {
            datei_ports::LogicalPathError::BadPath { path, reason } => {
                LayoutError::BadPath { path, reason: reason.to_string() }
            }
            datei_ports::LogicalPathError::PathEscapesRoot { path } => LayoutError::PathEscapesRoot { path },
        }
    }
}

/// Serde for a [`LogicalPath`] field (`#[serde(with = "…")]`), as a string the constructor checks:
/// `datei_ports` is std only, so the type carries no serde of its own.
pub mod logical_path_serde {
    use serde::{Deserialize, Deserializer, Serializer};

    use super::{LayoutError, LogicalPath};

    pub fn serialize<S: Serializer>(path: &LogicalPath, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(path.as_str())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<LogicalPath, D::Error> {
        let s = String::deserialize(deserializer)?;
        LogicalPath::new(&s).map_err(|e| serde::de::Error::custom(LayoutError::from(e)))
    }

    /// The same for an `Option<LogicalPath>` field.
    pub mod option {
        use serde::{Deserialize, Deserializer, Serializer};

        use super::{LayoutError, LogicalPath};

        pub fn serialize<S: Serializer>(path: &Option<LogicalPath>, serializer: S) -> Result<S::Ok, S::Error> {
            match path {
                Some(path) => serializer.serialize_some(path.as_str()),
                None => serializer.serialize_none(),
            }
        }

        pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<LogicalPath>, D::Error> {
            Option::<String>::deserialize(deserializer)?
                .map(|s| LogicalPath::new(&s).map_err(|e| serde::de::Error::custom(LayoutError::from(e))))
                .transpose()
        }
    }
}
