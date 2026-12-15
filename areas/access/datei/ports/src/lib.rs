//! DaTEI's two ports onto the Access Area (ADR-0003, ADR-0009, ADR-0012).
//!
//! [`DateiFiles`] is what the Rebuild reads a project from: the projects that have DaTEI pages, and
//! for one of them a [`FileSource`] pinned to the generation current when it was created. Through
//! [`DateiFiles::subscribe`] it tells a [`ChangeListener`] of a project whose files changed.
//! `media` implements it; DaTEI's tests use the fake in `datei_ports_fake`, and every adapter must
//! pass that crate's contract check.
//!
//! [`ProjectNames`] is what DaTEI asks for the name it shows for a project; DPE answers it.
//!
//! The crate depends on `std` and `shared-names` alone: a consumer's `ports` crate may reach only
//! `std` and `shared-*` (ADR-0003). The traits are synchronous, `Send + Sync` and dyn-compatible,
//! so the composition root hands them over as trait objects; DaTEI calls them off the async
//! workers.

use std::error::Error;
use std::fmt;
use std::sync::Arc;

mod logical_path;
mod shortcode;

pub use logical_path::{LogicalPath, LogicalPathError};
pub use shortcode::{Shortcode, ShortcodeError};

/// What DaTEI reads from `media`: the projects that have DaTEI pages, and one project's files.
pub trait DateiFiles: Send + Sync {
    /// The projects whose current generation holds DaTEI's configuration (`datei.toml`), sorted.
    /// A project gets DaTEI pages when its configuration arrives; nothing else lists it. It lists
    /// no files.
    fn projects(&self) -> Result<Vec<Shortcode>, PortError>;

    /// One project's files, pinned to the generation current now: every file the source serves
    /// comes from that generation, whatever refresh follows. A project with no current generation
    /// is [`PortError::UnknownProject`]. `projects()` and `project()` may see different
    /// generations; a source whose generation lacks the configuration answers
    /// `configuration()` with [`PortError::NotFound`].
    fn project(&self, shortcode: &Shortcode) -> Result<Box<dyn FileSource>, PortError>;

    /// Calls `listener` for every project whose current generation appeared, changed or went, from
    /// now on: a change made before `subscribe` returns is not announced, and `subscribe` blocks
    /// while the adapter reads the state it compares later changes with. An announced project may
    /// be one `projects()` does not list, or `project()` no longer knows. The default announces
    /// nothing.
    fn subscribe(&self, _listener: Arc<dyn ChangeListener>) {}
}

/// Told the shortcode of a project whose files changed. Called on the announcing adapter's thread,
/// so it hands the shortcode off and returns, reading the port on its own thread. It holds no
/// handle on the adapter it subscribed to: the adapter owns its listeners, so such a handle keeps
/// the adapter, and its poll, alive for good.
pub trait ChangeListener: Send + Sync {
    fn changed(&self, shortcode: &Shortcode);
}

/// One project's files, from the one generation the source pinned, each whole or refused.
///
/// The project's own documents have their own methods, so no logical path is reserved for them:
/// an edition file may be called `file-layout.xml` or `datei.toml`.
pub trait FileSource: Send + Sync {
    /// The bytes of the project's file layout (`file-layout.xml`). Missing:
    /// [`PortError::NotFound`] with no path.
    fn layout(&self) -> Result<Vec<u8>, PortError>;

    /// The bytes of the project's configuration (`datei.toml`). Missing: [`PortError::NotFound`]
    /// with no path.
    fn configuration(&self) -> Result<Vec<u8>, PortError>;

    /// The bytes of the edition's file at `path`, whole.
    fn file(&self, path: &LogicalPath) -> Result<Vec<u8>, PortError>;
}

/// The name DaTEI shows for a project. DPE's project metadata answers it; DaTEI shows the
/// shortcode when there is none.
pub trait ProjectNames: Send + Sync {
    /// The project's name, or `None` when the answering side has none.
    fn name(&self, shortcode: &Shortcode) -> Option<String>;
}

/// Why a port served nothing. A path is quoted with `{:?}`, so one holding a line break cannot
/// forge a log line. `Display` does not repeat what [`Error::source`] returns.
#[derive(Debug)]
pub enum PortError {
    /// The port holds no project under this shortcode (no current generation).
    UnknownProject { shortcode: Shortcode },
    /// The pinned generation holds no such file. `None`: the project's own document the call names
    /// (the layout or the configuration).
    NotFound { path: Option<LogicalPath> },
    /// The file may exist, but could not be served. `None`: the listing of projects, or the
    /// project's own document the call names. The source is the adapter's own error; it may carry
    /// a filesystem path, so it is logged, never rendered.
    Unavailable {
        path: Option<LogicalPath>,
        source: Box<dyn Error + Send + Sync>,
    },
}

impl PortError {
    /// Wrap an adapter's error.
    #[must_use]
    pub fn unavailable(path: Option<LogicalPath>, source: impl Error + Send + Sync + 'static) -> Self {
        Self::Unavailable { path, source: Box::new(source) }
    }
}

impl fmt::Display for PortError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownProject { shortcode } => write!(f, "no project {shortcode}"),
            Self::NotFound { path: Some(path) } => write!(f, "no file at {:?}", path.as_str()),
            Self::NotFound { path: None } => f.write_str("the project's document is missing"),
            Self::Unavailable { path: Some(path), .. } => {
                write!(f, "the file at {:?} could not be read", path.as_str())
            }
            Self::Unavailable { path: None, .. } => f.write_str("the project's files could not be read"),
        }
    }
}

impl Error for PortError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::UnknownProject { .. } | Self::NotFound { .. } => None,
            Self::Unavailable { source, .. } => Some(source.as_ref()),
        }
    }
}

/// The traits stay dyn-compatible: a generic method would fail this.
const _: fn(&dyn DateiFiles, &dyn FileSource, &dyn ProjectNames, &dyn ChangeListener) = |_, _, _, _| {};

#[cfg(test)]
mod tests {
    use std::io;

    use super::*;

    fn path(s: &str) -> LogicalPath {
        LogicalPath::new(s).unwrap()
    }

    #[test]
    fn test_display_quotes_a_path_holding_a_line_break() {
        let error = PortError::NotFound { path: Some(path("a\nforged line.xml")) };

        assert!(!error.to_string().contains('\n'), "{error}");
    }

    #[test]
    fn test_unavailable_chains_its_source_without_repeating_it() {
        let error = PortError::unavailable(Some(path("tei/a.xml")), io::Error::other("permission denied"));

        assert!(!error.to_string().contains("permission denied"), "{error}");
        assert_eq!(error.source().unwrap().to_string(), "permission denied");
    }

    #[test]
    fn test_unknown_project_names_the_shortcode() {
        let error = PortError::UnknownProject { shortcode: "083C".parse().unwrap() };

        assert!(error.to_string().contains("083C"), "{error}");
        assert!(error.source().is_none());
    }
}
