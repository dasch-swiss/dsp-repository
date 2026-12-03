//! The search index build: every searched view, file by file, into the
//! `search_*` tables, in one transaction.

use std::fmt;

use crate::ir::search_strings::READINGS_CAP;
use crate::ir::types::{SourceFileId, ViewId};

/// How often, in files, the build reports progress within a view.
pub const PROGRESS_EVERY: usize = 500;

/// Progress of a running build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BuildProgress {
    /// The build started indexing the view `name`.
    ViewStarted { name: String },
    /// `done` of the `total` files of the view `view` are indexed;
    /// reported every [`PROGRESS_EVERY`] files and after the last.
    FilesDone { view: String, done: usize, total: usize },
}

/// One `search_diagnostics` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Diagnostic {
    /// A segment with more combinations than [`READINGS_CAP`].
    Cap {
        view_id: ViewId,
        view: String,
        file_id: SourceFileId,
        /// The file's `original_path`.
        file: String,
        segment_seq: u32,
        combinations: u64,
    },
    /// The text nodes of a searched `file_driven` view's files that lie
    /// in scope but in no window, and are not indexed
    /// ([`WindowSets::outside`]).
    OutsideWindows { view_id: ViewId, view: String, nodes: u64 },
}

impl Diagnostic {
    /// The `search_diagnostics.kind` value.
    pub fn kind(&self) -> &'static str {
        match self {
            Diagnostic::Cap { .. } => "cap",
            Diagnostic::OutsideWindows { .. } => "outside_windows",
        }
    }

    /// The `search_diagnostics.message` value.
    pub fn message(&self) -> String {
        match self {
            Diagnostic::Cap { combinations, .. } => {
                format!("{READINGS_CAP} of {combinations} combinations indexed")
            }
            Diagnostic::OutsideWindows { nodes, .. } => {
                format!("{nodes} text nodes lie in no window")
            }
        }
    }

    /// The row as [`super::status`] reads it back.
    pub fn stored(&self) -> StoredDiagnostic {
        let (view, at) = match self {
            Diagnostic::Cap { view, file, segment_seq, .. } => (view, Some((file.clone(), *segment_seq))),
            Diagnostic::OutsideWindows { view, .. } => (view, None),
        };
        StoredDiagnostic { view: view.clone(), at, message: self.message() }
    }
}

/// A `search_diagnostics` row as stored, with its view's name and its
/// file's `original_path` (each the id when the view or file is gone).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredDiagnostic {
    pub view: String,
    /// The file and segment of a `cap` row; `None` for `outside_windows`.
    pub at: Option<(String, u32)>,
    pub message: String,
}

/// One line per diagnostic, as the CLI prints it.
impl fmt::Display for StoredDiagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (view, message) = (&self.view, &self.message);
        match &self.at {
            Some((file, segment_seq)) => {
                write!(f, "cap: view '{view}' / file '{file}' / segment {segment_seq}: {message}")
            }
            None => write!(f, "outside windows: view '{view}': {message}"),
        }
    }
}

/// What a build wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildReport {
    /// Indexed views and (view, file) pairs.
    pub views: usize,
    pub files: usize,
    /// Segments, and search strings (`search_segments` rows).
    pub segment_count: u64,
    pub row_count: u64,
    /// Distinct normalized terms.
    pub term_count: u64,
    pub diagnostics: Vec<Diagnostic>,
}
