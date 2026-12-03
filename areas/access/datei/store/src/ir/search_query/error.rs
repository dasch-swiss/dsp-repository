//! Failures of a reader search, and the deadline that stops one. What the
//! reader is told about a query is a [`super::Notice`], never an error.

use std::time::Instant;

use crate::ir::IrError;

/// A failure of the matcher.
#[derive(Debug, thiserror::Error)]
pub enum SearchError {
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error(transparent)]
    Ir(#[from] IrError),
    /// The `search_fst` blob is not a valid finite-state set.
    #[error("the search index's term set is corrupt; rebuild the search index: {0}")]
    CorruptTermSet(#[source] fst::Error),
    /// The index is missing, or was built by another engine version.
    #[error("the search index was built by another engine version (or is missing); rebuild it")]
    EngineVersionMismatch,
}

/// Why a step of a search stopped: its deadline passed, or it failed.
/// Internal to the module; [`settle`] is the one place a passed deadline
/// becomes a public "too broad" result.
#[derive(Debug)]
pub enum Stop {
    Deadline,
    Failed(SearchError),
}

impl From<SearchError> for Stop {
    fn from(e: SearchError) -> Self {
        Self::Failed(e)
    }
}

impl From<rusqlite::Error> for Stop {
    fn from(e: rusqlite::Error) -> Self {
        Self::Failed(e.into())
    }
}

impl From<IrError> for Stop {
    fn from(e: IrError) -> Self {
        Self::Failed(e.into())
    }
}

/// `Ok(None)` when `result` stopped at its deadline: by a deadline check in
/// a Rust loop, or by SQLite interrupting a statement for the search's
/// interrupt guard.
pub(super) fn settle<T>(result: Result<T, Stop>) -> Result<Option<T>, SearchError> {
    match result {
        Ok(v) => Ok(Some(v)),
        Err(Stop::Deadline) => Ok(None),
        Err(Stop::Failed(e)) if interrupted(&e) => Ok(None),
        Err(Stop::Failed(e)) => Err(e),
    }
}

fn interrupted(e: &SearchError) -> bool {
    let sqlite = match e {
        SearchError::Sqlite(e) | SearchError::Ir(IrError::Sqlite(e)) => e,
        _ => return false,
    };
    matches!(sqlite, rusqlite::Error::SqliteFailure(f, _)
        if f.code == rusqlite::ErrorCode::OperationInterrupted)
}

/// Rows read between two deadline checks of a loop.
const ROWS_PER_CHECK: usize = 256;

/// Checks a deadline every [`ROWS_PER_CHECK`] rows of a loop, from its
/// first row on; no deadline is never passed.
pub struct Clock {
    deadline: Option<Instant>,
    rows: usize,
}

impl Clock {
    pub fn new(deadline: Option<Instant>) -> Self {
        Self { deadline, rows: 0 }
    }

    /// Fails with [`Stop::Deadline`] once the deadline has passed.
    pub(super) fn check(&self) -> Result<(), Stop> {
        match self.deadline {
            Some(d) if Instant::now() >= d => Err(Stop::Deadline),
            _ => Ok(()),
        }
    }

    /// Counts one row; fails with [`Stop::Deadline`] on a checked row past
    /// the deadline.
    pub(super) fn tick(&mut self) -> Result<(), Stop> {
        let check = self.rows.is_multiple_of(ROWS_PER_CHECK);
        self.rows += 1;
        match self.deadline {
            Some(d) if check && Instant::now() >= d => Err(Stop::Deadline),
            _ => Ok(()),
        }
    }
}
