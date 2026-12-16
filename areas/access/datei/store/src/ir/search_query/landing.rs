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
use crate::processing::substitution::{Above, Hosted, Hosting, RealisationRender, KEPT_ELEMENTS};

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
/// keeps are marked, on what the page shows at the levels `render` selects. The caller holds no
/// other [`Interrupt`] on `conn`.
#[allow(clippy::too_many_arguments)]
pub fn landing_marks(
    conn: &Connection,
    vocab: &Vocabulary,
    profile: &SearchProfile,
    input: &str,
    switches: Switches,
    view: ViewId,
    render: &RealisationRender,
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
    let found = settle(mark(conn, render, switches, &words, unit, &routes, hit, deadline))?;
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
    render: &RealisationRender,
    switches: Switches,
    words: &[WordMatch],
    unit: i64,
    routes: &Routes,
    hit: Option<OccurrenceId>,
    deadline: Instant,
) -> Result<Option<LandingMarks>, Stop> {
    let mut hosted: HashMap<(i64, bool), Option<Vec<MarkRange>>> = HashMap::new();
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
        let row = &rows[&occurrence.row_id];
        for at in occurrence.first..=occurrence.last {
            let attribute_form = row.in_normalized_sequence(switches.form, at);
            for s in &row.tokens[at] {
                clock.tick()?;
                let marked = match hosted_ranges(conn, render, s.node, attribute_form, &mut hosted)? {
                    Some(host) => host,
                    None => vec![MarkRange { node: s.node, start: s.start, end: s.end }],
                };
                for range in marked {
                    if range.start < range.end && !ranges.contains(&range) {
                        ranges.push(range);
                    }
                }
            }
        }
        occurrences.push(MarkedOccurrence { occurrence, ranges, approximate });
    }
    Ok(Some(LandingMarks { occurrences, requested, capped }))
}

/// The ranges that mark what the page shows for text node `text` when it does not show the
/// node's own text there: the host element's whole text, or the value that replaces it (see
/// [`RealisationRender::host_of`]); `None` when the page displays the node's text.
/// `attribute_form` says the token stands for an attribute's value. `cache` keeps the answers by
/// text node.
fn hosted_ranges(
    conn: &Connection,
    render: &RealisationRender,
    text: i64,
    attribute_form: bool,
    cache: &mut HashMap<(i64, bool), Option<Vec<MarkRange>>>,
) -> Result<Option<Vec<MarkRange>>, Stop> {
    if let Some(found) = cache.get(&(text, attribute_form)) {
        return Ok(found.clone());
    }
    let chain = elements_above(conn, render, text)?;
    let above: Vec<Above<'_>> = chain
        .iter()
        .map(|e| Above {
            element: &e.name,
            attributes: &e.attributes,
            children: &e.children,
        })
        .collect();
    let found = match render.host_of(&above, attribute_form) {
        None => None,
        Some(Hosted { at, hosting }) => {
            let texts = text_nodes_of(conn, chain[at].id)?;
            Some(match hosting {
                Hosting::Replaced { chars } => {
                    // The render pass gives the value the id of the element's first text node, or
                    // the element's own when it has none.
                    let first = texts.first().map_or(chain[at].id, |&(node, _)| node);
                    vec![MarkRange { node: first, start: 0, end: chars }]
                }
                Hosting::Hidden | Hosting::Attribute => texts
                    .into_iter()
                    .map(|(node, chars)| MarkRange { node, start: 0, end: chars })
                    .collect(),
            })
        }
    };
    cache.insert((text, attribute_form), found.clone());
    Ok(found)
}

/// An element above a text node, as [`Above`] holds it; the attributes and children are read only
/// for an element a place names.
struct Element {
    id: i64,
    name: String,
    attributes: Vec<(String, String)>,
    children: Vec<String>,
}

/// The elements above text node `text`, nearest first.
fn elements_above(conn: &Connection, render: &RealisationRender, text: i64) -> Result<Vec<Element>, Stop> {
    let mut stmt = conn.prepare_cached(
        "WITH RECURSIVE up(id, depth) AS ( \
           SELECT parent_id, 1 FROM nodes WHERE id = ?1 \
           UNION ALL \
           SELECT n.parent_id, up.depth + 1 FROM nodes n JOIN up ON n.id = up.id \
           WHERE n.parent_id IS NOT NULL) \
         SELECT n.id, n.element_name FROM up JOIN nodes n ON n.id = up.id \
         WHERE n.element_name IS NOT NULL ORDER BY up.depth",
    )?;
    let named: Vec<(i64, String)> = stmt
        .query_map([text], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    let mut attributes = conn.prepare_cached("SELECT name, value FROM attributes WHERE node_id = ?1")?;
    let mut children =
        conn.prepare_cached("SELECT element_name FROM nodes WHERE parent_id = ?1 AND element_name IS NOT NULL")?;
    let mut chain = Vec::with_capacity(named.len());
    for (id, name) in named {
        let (attributes, children) = if render.names_place(&name) {
            (
                attributes
                    .query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?
                    .collect::<Result<_, _>>()?,
                children.query_map([id], |r| r.get(0))?.collect::<Result<_, _>>()?,
            )
        } else {
            (Vec::new(), Vec::new())
        };
        chain.push(Element { id, name, attributes, children });
    }
    Ok(chain)
}

/// The text nodes inside element `element` in document order, with their lengths in Unicode
/// scalar values; the text of what substitution keeps ([`KEPT_ELEMENTS`]), a note's among them,
/// is not the element's.
fn text_nodes_of(conn: &Connection, element: i64) -> Result<Vec<(i64, usize)>, Stop> {
    let kept = serde_json::to_string(&KEPT_ELEMENTS).expect("names serialize");
    let mut stmt = conn.prepare_cached(
        "SELECT t.id, length(t.text_value) FROM nodes e \
         JOIN nodes t INDEXED BY idx_nodes_source_doc_order \
           ON t.source_file_id = e.source_file_id AND t.doc_order > e.doc_order \
          AND t.doc_order <= e.subtree_end AND t.kind = 'text' \
         WHERE e.id = ?1 \
           AND NOT EXISTS (SELECT 1 FROM nodes k INDEXED BY idx_nodes_source_doc_order \
                           WHERE k.source_file_id = e.source_file_id AND k.doc_order > e.doc_order \
                             AND k.doc_order < t.doc_order AND k.subtree_end >= t.doc_order \
                             AND k.element_name IN (SELECT value FROM json_each(?2))) \
         ORDER BY t.doc_order",
    )?;
    let found = stmt
        .query_map(rusqlite::params![element, kept], |r| {
            Ok((r.get(0)?, r.get::<_, i64>(1)? as usize))
        })?
        .collect::<Result<_, _>>()?;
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
