//! The marks a landing page draws: every occurrence of the query's words
//! in the unit, as ranges of text nodes. See
//! `docs/src/datei/search-index.md` ("Landing").

use std::collections::{BTreeMap, HashMap};
use std::time::Instant;

use rusqlite::Connection;

use super::error::{settle, Clock, Stop};
use super::results::{chunk_places, Routes};
use super::search::Interrupt;
use super::snippets::{load_rows, Extent, Scope, ROWS_PER_BATCH};
use super::{
    occurrences, search, Filter, MatchKind, OccurrenceId, SearchError, SearchOutcome, Switches, Vocabulary, WordMatch,
};
use crate::ir::search_profile::SearchProfile;
use crate::ir::view_config::{self, UnitModel};
use crate::ir::ViewId;
use crate::processing::substitution::KEPT_ELEMENTS;

/// The most occurrences one landing marks.
pub const MAX_MARKED_OCCURRENCES: usize = 1000;

/// A range of a text node's stored `text_value`, in Unicode scalar values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MarkRange {
    /// The text node's `nodes.id`.
    pub node: i64,
    pub start: usize,
    pub end: usize,
}

/// One occurrence of a query word in the unit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkedOccurrence {
    pub occurrence: OccurrenceId,
    /// The ranges of every span of every token, in document order.
    pub ranges: Vec<MarkRange>,
    /// Every word that found it did so by typo tolerance.
    pub approximate: bool,
}

/// What a landing marks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LandingMarks {
    /// Every occurrence of every query word in the unit, at most
    /// [`MAX_MARKED_OCCURRENCES`]: the requested one first, the rest by row
    /// id, then token positions. Ranges of different occurrences can
    /// overlap on one node (a phrase and one of its words); the renderer
    /// draws their union.
    pub occurrences: Vec<MarkedOccurrence>,
    /// The hit selected one of `occurrences`.
    pub requested: bool,
    /// The cap was reached: later rows or occurrences were left out.
    pub capped: bool,
}

/// The marks of the unit at display `position` of `view` for the query
/// `input`, under `deadline`; `hit` selects one occurrence of them (see
/// `docs/src/datei/search-index.md`, "Landing"). `None` when the query
/// is blocked or too broad, finds nothing in the unit, `position` is no
/// unit of the view or the deadline passed. Only the occurrences `filter`
/// keeps are marked. The caller holds no other [`Interrupt`] on `conn`.
#[allow(clippy::too_many_arguments)]
pub fn landing_marks(
    conn: &Connection,
    vocab: &Vocabulary,
    profile: &SearchProfile,
    input: &str,
    switches: Switches,
    view: ViewId,
    position: usize,
    hit: Option<OccurrenceId>,
    filter: Option<&Filter>,
    deadline: Instant,
) -> Result<Option<LandingMarks>, SearchError> {
    // The unit first: a position that is no unit costs no search.
    let Some(Some((unit, routes))) = settle(unit_at(conn, view, position))? else {
        return Ok(None);
    };
    let words = match search(conn, vocab, profile, input, switches, Some(&[view]), filter, deadline)? {
        SearchOutcome::Matched { words, .. } => words,
        SearchOutcome::Blocked(_) | SearchOutcome::TooBroad => return Ok(None),
    };
    let _interrupt = Interrupt::install(conn, deadline);
    let found = settle(mark(conn, switches, &words, view, unit, &routes, hit, deadline))?;
    Ok(found.flatten())
}

/// The occurrences found so far: the requested one apart, the others the
/// lowest `limit - 1` or `limit` of them (`limit` with no requested one).
struct Found {
    limit: usize,
    hit: Option<OccurrenceId>,
    /// `true` while every word that found the occurrence found it
    /// approximately.
    requested: Option<bool>,
    others: BTreeMap<OccurrenceId, bool>,
    capped: bool,
}

impl Found {
    fn new(limit: usize, hit: Option<OccurrenceId>) -> Self {
        Self {
            limit,
            hit,
            requested: None,
            others: BTreeMap::new(),
            capped: false,
        }
    }

    fn add(&mut self, id: OccurrenceId, approximate: bool) {
        if Some(id) == self.hit {
            match &mut self.requested {
                Some(a) => *a &= approximate,
                None => self.requested = Some(approximate),
            }
        } else {
            self.others.entry(id).and_modify(|a| *a &= approximate).or_insert(approximate);
        }
        if self.len() > self.limit {
            self.others.pop_last();
            self.capped = true;
        }
    }

    fn len(&self) -> usize {
        self.others.len() + usize::from(self.requested.is_some())
    }

    /// Whether the occurrences of rows after `row` can add nothing but the
    /// requested one.
    fn full_through(&self, row: i64) -> bool {
        self.len() >= self.limit && self.others.last_key_value().is_some_and(|(id, _)| id.row_id < row)
    }

    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The requested occurrence, then the others in order.
    fn ordered(self) -> Vec<(OccurrenceId, bool)> {
        self.hit.zip(self.requested).into_iter().chain(self.others).collect()
    }
}

/// The unit at display `position` of `view`, with the view's routes
/// (unlabelled); `None` when there is none.
fn unit_at(conn: &Connection, view: ViewId, position: usize) -> Result<Option<(i64, Routes)>, Stop> {
    Ok(match view_config::resolve_unit_model(conn, view)? {
        UnitModel::Whole => (position == 0).then(|| (0, Routes::Whole(String::new()))),
        UnitModel::Chunks => {
            let places = chunk_places(conn, view)?;
            let unit = places.iter().find_map(|(&unit, &(at, _))| (at == position).then_some(unit));
            unit.map(|unit| {
                let labels = HashMap::new();
                (unit, Routes::Chunks { places, labels })
            })
        }
        UnitModel::DrivenWindows => {
            let unit = position as i64;
            let unlabelled = "";
            let routes = Routes::of_view(conn, view, unlabelled)?;
            routes.route(unit).map(|_| (unit, routes))
        }
    })
}

#[allow(clippy::too_many_arguments)]
fn mark(
    conn: &Connection,
    switches: Switches,
    words: &[WordMatch],
    view: ViewId,
    unit: i64,
    routes: &Routes,
    hit: Option<OccurrenceId>,
    deadline: Instant,
) -> Result<Option<LandingMarks>, Stop> {
    let rules = serde_json::to_string(&view_config::resolve_substituting_places(conn, view)?).expect("rules serialize");
    let mut substituted: HashMap<i64, Option<Substituted>> = HashMap::new();
    let mut clock = Clock::new(Some(deadline));
    let mut rows = HashMap::new();
    let scope = Scope { extent: Extent::Unit(unit), in_value: None };
    let mut found = Found::new(MAX_MARKED_OCCURRENCES, hit);
    for w in words {
        let mut ids = Vec::new();
        for r in &w.rows {
            clock.tick()?;
            if r.counts_in(unit, routes) {
                ids.push(r.row_id);
            }
        }
        for batch in ids.chunks(ROWS_PER_BATCH) {
            clock.check()?;
            let batch: Vec<i64> = if found.full_through(batch[0]) {
                found.capped = true;
                batch.iter().copied().filter(|&id| Some(id) == hit.map(|h| h.row_id)).collect()
            } else {
                batch.to_vec()
            };
            if batch.is_empty() {
                continue;
            }
            load_rows(conn, switches.form, &batch, &mut rows, &mut clock)?;
            for o in occurrences(conn, switches.form, &w.terms, &batch)? {
                clock.tick()?;
                if w.keeps(&o) && scope.keeps(&rows[&o.row_id], &o, routes) {
                    found.add(o.id(), o.kind == MatchKind::Approximate);
                }
            }
        }
    }
    if found.is_empty() {
        return Ok(None);
    }

    let capped = found.capped;
    let requested = found.requested.is_some();
    let mut occurrences = Vec::new();
    for (occurrence, approximate) in found.ordered() {
        let mut ranges: Vec<MarkRange> = Vec::new();
        let spans = rows[&occurrence.row_id].tokens[occurrence.first..=occurrence.last]
            .iter()
            .flatten();
        for s in spans {
            clock.tick()?;
            let range = match substituted_text(conn, &rules, s.node, &mut substituted)? {
                Some(t) => MarkRange { node: t.node, start: 0, end: t.chars },
                None => MarkRange { node: s.node, start: s.start, end: s.end },
            };
            if range.start < range.end && !ranges.contains(&range) {
                ranges.push(range);
            }
        }
        occurrences.push(MarkedOccurrence { occurrence, ranges, approximate });
    }
    Ok(Some(LandingMarks { occurrences, requested, capped }))
}

/// The text a view's substituting place renders in place of an
/// element's content: the render pass gives it the id of the first text node
/// of the content.
#[derive(Clone, Copy)]
struct Substituted {
    node: i64,
    /// The value's length in Unicode scalar values.
    chars: usize,
}

/// What the view renders in place of text node `text`: the value of the
/// outermost element above it that a place in `rules` (a JSON list of
/// `{element, attribute}`) names and that carries the place's attribute, the
/// first place in the list where an element carries several; `None` when no such element holds it.
/// The walk up ends at an element the substitution keeps ([`KEPT_ELEMENTS`]): its text is not the
/// outer element's.
/// `cache` keeps the answers by text node.
fn substituted_text(
    conn: &Connection,
    rules: &str,
    text: i64,
    cache: &mut HashMap<i64, Option<Substituted>>,
) -> Result<Option<Substituted>, Stop> {
    if let Some(found) = cache.get(&text) {
        return Ok(*found);
    }
    let kept = serde_json::to_string(&KEPT_ELEMENTS).expect("names serialize");
    let mut stmt = conn.prepare_cached(
        "WITH RECURSIVE up(id, depth) AS ( \
           SELECT parent_id, 1 FROM nodes WHERE id = ?1 \
           UNION ALL \
           SELECT n.parent_id, up.depth + 1 FROM nodes n JOIN up ON n.id = up.id \
           WHERE n.parent_id IS NOT NULL \
             AND n.element_name NOT IN (SELECT value FROM json_each(?3))) \
         SELECT n.source_file_id, n.doc_order, n.subtree_end, a.value \
         FROM up JOIN nodes n ON n.id = up.id \
           JOIN attributes a ON a.node_id = n.id \
           JOIN json_each(?2) r ON n.element_name = json_extract(r.value, '$.element') \
             AND a.name = json_extract(r.value, '$.attribute') \
         ORDER BY up.depth DESC, r.key LIMIT 1",
    )?;
    let element: Option<(i64, i64, i64, String)> = stmt
        .query_row(rusqlite::params![text, rules, kept], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })
        .map(Some)
        .or_else(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => Ok(None),
            e => Err(e),
        })?;
    let found = match element {
        None => None,
        Some((file, start, end, value)) => {
            let mut stmt = conn.prepare_cached(
                "SELECT id FROM nodes INDEXED BY idx_nodes_source_doc_order \
                 WHERE source_file_id = ?1 AND doc_order > ?2 AND doc_order <= ?3 \
                   AND kind = 'text' ORDER BY doc_order LIMIT 1",
            )?;
            let first: i64 = stmt.query_row([file, start, end], |r| r.get(0))?;
            Some(Substituted { node: first, chars: value.chars().count() })
        }
    };
    cache.insert(text, found);
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(row_id: i64, first: usize) -> OccurrenceId {
        OccurrenceId { row_id, first, last: first }
    }

    fn ids(found: Found) -> Vec<OccurrenceId> {
        found.ordered().into_iter().map(|(id, _)| id).collect()
    }

    #[test]
    fn the_lowest_occurrences_are_kept_in_order_and_the_requested_one_leads() {
        let mut found = Found::new(3, Some(id(9, 0)));
        for (row, first) in [(5, 0), (2, 0), (2, 1), (1, 0), (9, 0)] {
            found.add(id(row, first), false);
        }
        assert!(found.capped);
        assert_eq!(ids(found), [id(9, 0), id(1, 0), id(2, 0)]);
    }

    #[test]
    fn nothing_is_capped_below_the_limit() {
        let mut found = Found::new(3, None);
        for first in [2, 0, 1] {
            found.add(id(1, first), false);
        }
        assert!(!found.capped);
        assert_eq!(ids(found), [id(1, 0), id(1, 1), id(1, 2)]);
    }

    #[test]
    fn an_occurrence_is_approximate_only_when_every_word_found_it_so() {
        let mut found = Found::new(9, Some(id(1, 0)));
        for (at, approximate) in [(0, true), (0, false), (1, true), (1, true)] {
            found.add(id(1, at), approximate);
        }
        assert_eq!(found.ordered(), [(id(1, 0), false), (id(1, 1), true)]);
    }

    #[test]
    fn later_rows_add_nothing_once_the_limit_is_reached() {
        let mut found = Found::new(2, None);
        found.add(id(1, 0), false);
        assert!(!found.full_through(5));
        found.add(id(2, 0), false);
        assert!(found.full_through(3));
        assert!(!found.full_through(2));
    }
}
