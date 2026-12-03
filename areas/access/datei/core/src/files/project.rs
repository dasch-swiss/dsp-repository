//! [`ProjectFiles`]: a project's files by logical path, read through a
//! [`FileSource`].

use std::fmt;

use super::{ContentHash, FileLayout, FileRole, FileSource, LayoutEntry, LayoutError, LogicalPath, PortError};

/// The layout's file name in a project.
pub const LAYOUT_FILE_NAME: &str = "file-layout.xml";

/// A project's files: its layout, and each listed file by logical path.
pub struct ProjectFiles {
    source: Box<dyn FileSource>,
    layout: FileLayout,
}

/// Why [`ProjectFiles`] opened no project, or served no file. A failure
/// to read a listed file names its logical path.
#[derive(Debug, thiserror::Error)]
pub enum ProjectFilesError {
    #[error("{LAYOUT_FILE_NAME} could not be read")]
    LayoutUnreadable(#[source] PortError),
    #[error("{LAYOUT_FILE_NAME} is not UTF-8")]
    LayoutNotUtf8,
    #[error("{LAYOUT_FILE_NAME} does not parse")]
    LayoutUnparseable(#[source] LayoutError),
    #[error("{:?} is not in the file layout", .path.as_str())]
    NotInLayout { path: LogicalPath },
    #[error("{:?} could not be read", .path.as_str())]
    Read {
        path: LogicalPath,
        #[source]
        source: PortError,
    },
    #[error("{:?} is not UTF-8", .path.as_str())]
    NotUtf8 { path: LogicalPath },
}

impl ProjectFiles {
    /// Reads and parses the layout from `source`.
    pub fn open(source: Box<dyn FileSource>) -> Result<Self, ProjectFilesError> {
        let bytes = source.layout().map_err(ProjectFilesError::LayoutUnreadable)?;
        let xml = String::from_utf8(bytes).map_err(|_| ProjectFilesError::LayoutNotUtf8)?;
        let layout = FileLayout::parse(&xml).map_err(ProjectFilesError::LayoutUnparseable)?;
        Ok(Self { source, layout })
    }

    /// The bytes of the file the layout lists at `path`.
    ///
    /// A hash the layout records is checked: bytes that differ from it
    /// are still returned, and a warning names the path and both hashes.
    pub fn read(&self, path: &LogicalPath) -> Result<Vec<u8>, ProjectFilesError> {
        let entry = self
            .layout
            .by_path(path)
            .ok_or_else(|| ProjectFilesError::NotInLayout { path: path.clone() })?;
        let bytes = self
            .source
            .file(path)
            .map_err(|source| ProjectFilesError::Read { path: path.clone(), source })?;
        if let Some(expected) = entry.hash {
            let actual = ContentHash::of(&bytes);
            if actual != expected {
                tracing::warn!(
                    path = ?path.as_str(),
                    expected = %expected,
                    actual = %actual,
                    "file differs from the hash in {LAYOUT_FILE_NAME}; read as it is"
                );
            }
        }
        Ok(bytes)
    }

    /// The text of the file the layout lists at `path`, which is UTF-8.
    pub fn read_text(&self, path: &LogicalPath) -> Result<String, ProjectFilesError> {
        String::from_utf8(self.read(path)?).map_err(|_| ProjectFilesError::NotUtf8 { path: path.clone() })
    }

    /// The layout's entries of `role`, in path order.
    pub fn entries(&self, role: FileRole) -> impl Iterator<Item = &LayoutEntry> + '_ {
        self.layout.entries(role)
    }

    /// Whether the layout lists `path`.
    pub fn contains(&self, path: &LogicalPath) -> bool {
        self.layout.by_path(path).is_some()
    }

    pub fn layout(&self) -> &FileLayout {
        &self.layout
    }
}

impl fmt::Debug for ProjectFiles {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProjectFiles")
            .field("layout", &self.layout)
            .finish_non_exhaustive()
    }
}
