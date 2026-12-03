//! The search entry: parse, expand every word and match, all under one
//! deadline.

use std::time::Instant;

use rusqlite::Connection;

use super::{
    expand_word, match_words, parse, Filter, MatchOutcome, Notice, ParseOutcome, SearchError, Switches, Vocabulary,
    WordMatch,
};
use crate::ir::search_index::ENGINE_VERSION;
use crate::ir::search_profile::SearchProfile;
use crate::ir::ViewId;

/// SQLite virtual-machine instructions between deadline checks.
const PROGRESS_OPS: i32 = 1_000;

/// What a search found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SearchOutcome {
    /// The query cannot run; this notice says why.
    Blocked(Notice),
    /// The deadline passed during expansion or matching.
    TooBroad,
    /// One [`WordMatch`] per query word, in query order; a word's terms say
    /// whether its expansion was incomplete. `notices` are the parse's
    /// informational ones.
    Matched { words: Vec<WordMatch>, notices: Vec<Notice> },
}

/// Fails with [`SearchError::EngineVersionMismatch`] unless the index's
/// recorded engine version is this engine's: one row read, before any
/// span or term is read.
pub fn check_engine_version(conn: &Connection) -> Result<(), SearchError> {
    let built: Option<i64> = conn
        .query_row("SELECT engine_version FROM search_index_meta WHERE id = 1", [], |r| r.get(0))
        .map(Some)
        .or_else(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => Ok(None),
            e => Err(e),
        })?;
    if built == Some(i64::from(ENGINE_VERSION)) {
        Ok(())
    } else {
        Err(SearchError::EngineVersionMismatch)
    }
}

/// Searches `input` under `switches`: parse, expand each word, match. One
/// [`Interrupt`] spans expansion and matching, and the Rust loops of both
/// check `deadline`, so it bounds the whole query. `views` limits the
/// matching to those of the searched views it lists; `None` searches them
/// all; `filter` keeps only the rows and occurrences it keeps. A word whose
/// expansion hit the [`super::MAX_TERMS`] cap runs with that word incomplete.
#[allow(clippy::too_many_arguments)]
pub fn search(
    conn: &Connection,
    vocab: &Vocabulary,
    profile: &SearchProfile,
    input: &str,
    switches: Switches,
    views: Option<&[ViewId]>,
    filter: Option<&Filter>,
    deadline: Instant,
) -> Result<SearchOutcome, SearchError> {
    check_engine_version(conn)?;
    let query = match parse(input, switches, profile) {
        ParseOutcome::Blocked(notice) => return Ok(SearchOutcome::Blocked(notice)),
        ParseOutcome::Query(q) => q,
    };
    let _interrupt = Interrupt::install(conn, deadline);
    let mut terms = Vec::with_capacity(query.words.len());
    for word in &query.words {
        match expand_word(conn, vocab, word, switches, Some(deadline))? {
            Some(t) => terms.push(t),
            None => return Ok(SearchOutcome::TooBroad),
        }
    }
    Ok(match match_words(conn, switches.form, terms, views, filter, deadline)? {
        MatchOutcome::Matched(words) => SearchOutcome::Matched { words, notices: query.notices },
        MatchOutcome::TooBroad => SearchOutcome::TooBroad,
    })
}

/// Interrupts the connection's statements past a deadline while it lives:
/// installing it sets the connection's progress handler, dropping it
/// removes that handler. The caller holds no other progress handler on
/// the connection.
pub(super) struct Interrupt<'c>(&'c Connection);

impl<'c> Interrupt<'c> {
    pub(super) fn install(conn: &'c Connection, deadline: Instant) -> Self {
        conn.progress_handler(PROGRESS_OPS, Some(move || Instant::now() >= deadline))
            .expect("a connection opened by this crate owns its handle");
        Self(conn)
    }
}

impl Drop for Interrupt<'_> {
    fn drop(&mut self) {
        let _ = self.0.progress_handler(0, None::<fn() -> bool>);
    }
}

#[cfg(test)]
mod tests {
    use super::super::error::{settle, Stop};
    use super::*;

    #[test]
    fn the_interrupt_stops_statements_past_the_deadline_until_dropped() {
        let conn = Connection::open_in_memory().expect("open");
        let count = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n \
                     WHERE i < 100000) SELECT count(*) FROM n";
        {
            let _interrupt = Interrupt::install(&conn, Instant::now());
            let err = conn.query_row(count, [], |r| r.get::<_, i64>(0)).expect_err("interrupted");
            assert!(settle::<i64>(Err(Stop::from(err))).expect("settled").is_none());
        }
        assert_eq!(conn.query_row(count, [], |r| r.get::<_, i64>(0)).expect("runs"), 100_000);
    }
}
