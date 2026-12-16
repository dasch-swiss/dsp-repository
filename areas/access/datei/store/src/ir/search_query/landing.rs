//! The marks a landing page draws: every occurrence of the query's words
//! in the unit, as ranges of text nodes. See
//! `docs/src/datei/search-index.md` ("Landing").

use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;
use std::time::Instant;

use rusqlite::Connection;

use super::error::{settle, Clock, Stop};
use super::results::{chunk_places, Routes};
use super::search::Interrupt;
use super::snippets::{load_rows, read_attributes, read_children, Extent, Scope, ROWS_PER_BATCH};
use super::{
    occurrences, search, Filter, MatchKind, OccurrenceId, SearchError, SearchOutcome, Switches, Vocabulary, WordMatch,
};
use crate::ir::search_profile::SearchProfile;
use crate::ir::search_strings::Sequence;
use crate::ir::view_config::{self, UnitModel};
use crate::ir::ViewId;
use crate::processing::substitution::{is_kept, Hosted, OwnedAbove, RealisationRender, KEPT_ELEMENTS};

/// The most occurrences one landing marks.
pub const MAX_MARKED_OCCURRENCES: usize = 1000;

/// The most ranges one landing carries over all its occurrences. A host that shows many text
/// nodes counts all of them for each occurrence it lies in; occurrences after the cap are left
/// out and the marks are `capped`.
pub const MAX_MARKED_RANGES: usize = 20_000;

/// A range of a text node's stored `text_value`, in Unicode scalar values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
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
    /// A cap ([`MAX_MARKED_OCCURRENCES`], [`MAX_MARKED_RANGES`]) was reached: later rows or
    /// occurrences were left out.
    pub capped: bool,
}

/// What a landing asks for: the query, the unit and the hit.
#[derive(Debug, Clone, Copy)]
pub struct LandingQuery<'a> {
    pub input: &'a str,
    pub switches: Switches,
    pub view: ViewId,
    /// The unit's display position in `view`.
    pub position: usize,
    /// The occurrence the landing is for.
    pub hit: Option<OccurrenceId>,
    /// Only the occurrences it keeps are marked.
    pub filter: Option<&'a Filter>,
}

/// The marks of the unit `query` names for the query `query.input`, under `deadline`; the hit
/// selects one occurrence of them (see `docs/src/datei/search-index.md`, "Landing"). `None`
/// when the query is blocked or too broad, finds nothing in the unit, the position is no unit of
/// the view or the deadline passed. Only the occurrences the filter keeps are marked, on what the
/// page shows at the levels `render` selects. The caller holds no other [`Interrupt`] on `conn`.
pub fn landing_marks(
    conn: &Connection,
    vocab: &Vocabulary,
    profile: &SearchProfile,
    render: &RealisationRender,
    query: &LandingQuery<'_>,
    deadline: Instant,
) -> Result<Option<LandingMarks>, SearchError> {
    // The unit first: a position that is no unit costs no search.
    let Some(Some((unit, routes))) = settle(unit_at(conn, query.view, query.position))? else {
        return Ok(None);
    };
    let found = search(
        conn,
        vocab,
        profile,
        query.input,
        query.switches,
        Some(&[query.view]),
        query.filter,
        deadline,
    )?;
    let words = match found {
        SearchOutcome::Matched { words, .. } => words,
        SearchOutcome::Blocked(_) | SearchOutcome::TooBroad => return Ok(None),
    };
    let _interrupt = Interrupt::install(conn, deadline);
    let found = settle(mark(conn, render, query, &words, unit, &routes, deadline))?;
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

fn mark(
    conn: &Connection,
    render: &RealisationRender,
    query: &LandingQuery<'_>,
    words: &[WordMatch],
    unit: i64,
    routes: &Routes,
    deadline: Instant,
) -> Result<Option<LandingMarks>, Stop> {
    let (switches, hit) = (query.switches, query.hit);
    let mut hosts = Hosts::new(conn, render);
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

    let mut capped = found.capped;
    let requested = found.requested.is_some();
    let mut occurrences = Vec::new();
    let mut total = 0;
    'occurrences: for (occurrence, approximate) in found.ordered() {
        let mut ranges: Vec<MarkRange> = Vec::new();
        let mut seen: HashSet<MarkRange> = HashSet::new();
        let mut hosts_seen: HashSet<HostKey> = HashSet::new();
        let row = &rows[&occurrence.row_id];
        for at in occurrence.first..=occurrence.last {
            let sequence = row.token_sequence(switches.form, at);
            for s in &row.tokens[at] {
                clock.tick()?;
                let host = hosts.ranges(s.node, sequence, &mut clock)?;
                // A host already marked for this occurrence adds nothing.
                if host.as_ref().is_some_and(|(key, _)| !hosts_seen.insert(*key)) {
                    continue;
                }
                let own;
                let marked: &[MarkRange] = match &host {
                    Some((_, host)) => host,
                    None => {
                        own = [MarkRange { node: s.node, start: s.start, end: s.end }];
                        &own
                    }
                };
                for &range in marked {
                    clock.tick()?;
                    if range.start < range.end && seen.insert(range) {
                        if total == MAX_MARKED_RANGES {
                            capped = true;
                            break 'occurrences;
                        }
                        total += 1;
                        ranges.push(range);
                    }
                }
            }
        }
        occurrences.push(MarkedOccurrence { occurrence, ranges, approximate });
    }
    Ok(Some(LandingMarks { occurrences, requested, capped }))
}

/// An element with where its subtree lies in its file.
#[derive(Debug, Clone, Copy)]
struct Site {
    id: i64,
    file: i64,
    doc_order: i64,
    subtree_end: i64,
}

/// An element above a text node.
struct Link {
    site: Site,
    shape: Rc<OwnedAbove>,
}

/// The element hosting a text node's form; `replaced` is the length of the value it shows in
/// place of its text.
#[derive(Debug, Clone, Copy)]
struct LandingHost {
    site: Site,
    replaced: Option<usize>,
}

/// A host's identity: its element id and the replaced length.
type HostKey = (i64, Option<usize>);

/// A host's identity and its marks, shared by every token it hosts.
type HostMarks = (HostKey, Rc<[MarkRange]>);

/// What the IR says of the places the page does not show as text, each read once per landing.
struct Hosts<'c> {
    conn: &'c Connection,
    render: &'c RealisationRender,
    /// [`KEPT_ELEMENTS`] as a JSON array.
    kept: String,
    /// The shape of each element read, by node id.
    shapes: HashMap<i64, Rc<OwnedAbove>>,
    /// The host of each text node read in a sequence.
    placed: HashMap<(i64, Sequence), Option<LandingHost>>,
    /// The marks of each host, by element id and replaced length.
    marks: HashMap<HostKey, Rc<[MarkRange]>>,
}

impl<'c> Hosts<'c> {
    fn new(conn: &'c Connection, render: &'c RealisationRender) -> Self {
        Self {
            conn,
            render,
            kept: serde_json::to_string(&KEPT_ELEMENTS).expect("names serialize"),
            shapes: HashMap::new(),
            placed: HashMap::new(),
            marks: HashMap::new(),
        }
    }

    /// The ranges that mark what the page shows for text node `text` when it does not show the
    /// node's own text there: the host element's whole text, or the value that replaces it (see
    /// [`RealisationRender::host_of`]); `None` when the page displays the node's text. `sequence`
    /// is the token sequence the hit lies in.
    fn ranges(&mut self, text: i64, sequence: Sequence, clock: &mut Clock) -> Result<Option<HostMarks>, Stop> {
        let placed = match self.placed.get(&(text, sequence)) {
            Some(placed) => *placed,
            None => {
                let placed = self.place(text, sequence, clock)?;
                self.placed.insert((text, sequence), placed);
                placed
            }
        };
        let Some(host) = placed else {
            return Ok(None);
        };
        let key = (host.site.id, host.replaced);
        if !self.marks.contains_key(&key) {
            let texts = self.text_nodes(&host, host.replaced.is_some(), clock)?;
            self.marks.insert(key, marks_of(host.site.id, host.replaced, &texts).into());
        }
        Ok(Some((key, Rc::clone(&self.marks[&key]))))
    }

    fn place(&mut self, text: i64, sequence: Sequence, clock: &mut Clock) -> Result<Option<LandingHost>, Stop> {
        let chain = self.elements_above(text, clock)?;
        let above: Vec<_> = chain.iter().map(|l| l.shape.above()).collect();
        Ok(self.render.host_of(&above, sequence).map(|hosted| LandingHost {
            site: chain[hosted.at()].site,
            replaced: match hosted {
                Hosted::Replaced { chars, .. } => Some(chars),
                Hosted::Whole(_) => None,
            },
        }))
    }

    /// The elements above text node `text`, nearest first, up to and including the first one
    /// substitution keeps ([`KEPT_ELEMENTS`]): the walk past it would not reach the text's host.
    /// The attributes and children are read only for an element a place names.
    fn elements_above(&mut self, text: i64, clock: &mut Clock) -> Result<Vec<Link>, Stop> {
        let mut stmt = self.conn.prepare_cached(
            "WITH RECURSIVE up(id, depth) AS ( \
               SELECT parent_id, 1 FROM nodes WHERE id = ?1 \
               UNION ALL \
               SELECT n.parent_id, up.depth + 1 FROM nodes n JOIN up ON n.id = up.id \
               WHERE n.parent_id IS NOT NULL \
                 AND (n.element_name IS NULL OR n.element_name NOT IN (SELECT value FROM json_each(?2)))) \
             SELECT n.id, n.source_file_id, n.doc_order, n.subtree_end, n.element_name \
             FROM up JOIN nodes n ON n.id = up.id \
             WHERE n.element_name IS NOT NULL ORDER BY up.depth",
        )?;
        let mut named: Vec<(i64, i64, i64, i64, String)> = Vec::new();
        let mut rows = stmt.query(rusqlite::params![text, self.kept])?;
        while let Some(r) = rows.next()? {
            clock.tick()?;
            named.push((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?));
        }
        let unread: Vec<i64> = named
            .iter()
            .filter(|(id, _, _, _, name)| !self.shapes.contains_key(id) && self.render.names_place(name))
            .map(|(id, ..)| *id)
            .collect();
        let mut attributes = read_attributes(self.conn, &unread, clock)?;
        let mut children = read_children(self.conn, &unread, clock)?;
        let mut chain = Vec::with_capacity(named.len());
        for (id, file, doc_order, subtree_end, name) in named {
            let shape = self
                .shapes
                .entry(id)
                .or_insert_with(|| {
                    Rc::new(OwnedAbove {
                        element: name,
                        attributes: attributes.remove(&id).unwrap_or_default(),
                        children: children.remove(&id).unwrap_or_default(),
                    })
                })
                .clone();
            chain.push(Link { site: Site { id, file, doc_order, subtree_end }, shape });
        }
        Ok(chain)
    }

    /// The text nodes inside `host` in document order, with their lengths in Unicode scalar
    /// values; the text of what substitution keeps ([`is_kept`]), a note's among them, is not
    /// the host's. With `first_only`, the first.
    fn text_nodes(&self, host: &LandingHost, first_only: bool, clock: &mut Clock) -> Result<Vec<(i64, usize)>, Stop> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, doc_order, subtree_end, kind, element_name, length(text_value) \
             FROM nodes INDEXED BY idx_nodes_source_doc_order \
             WHERE source_file_id = ?1 AND doc_order > ?2 AND doc_order <= ?3 ORDER BY doc_order",
        )?;
        let mut rows = stmt.query(rusqlite::params![host.site.file, host.site.doc_order, host.site.subtree_end])?;
        let mut found = Vec::new();
        // The nodes up to this `subtree_end` are inside a kept element.
        let mut inside = i64::MIN;
        while let Some(r) = rows.next()? {
            clock.tick()?;
            if r.get::<_, i64>(1)? <= inside {
                continue;
            }
            if let Some(name) = r.get::<_, Option<String>>(4)? {
                if is_kept(&name) {
                    inside = r.get(2)?;
                }
            } else if r.get::<_, String>(3)? == "text" {
                found.push((r.get(0)?, r.get::<_, Option<i64>>(5)?.unwrap_or(0) as usize));
                if first_only {
                    break;
                }
            }
        }
        Ok(found)
    }
}

/// The ranges that mark a host: the value it shows, keyed to its first text node (`texts`) or to
/// the element when it has none, where the host `replaced` its text; else its text nodes, or the
/// element itself when it has none.
fn marks_of(host: i64, replaced: Option<usize>, texts: &[(i64, usize)]) -> Vec<MarkRange> {
    match (replaced, texts.first()) {
        (Some(chars), first) => vec![MarkRange {
            node: first.map_or(host, |&(node, _)| node),
            start: 0,
            end: chars,
        }],
        (None, None) => vec![MarkRange { node: host, start: 0, end: 1 }],
        (None, Some(_)) => texts
            .iter()
            .map(|&(node, chars)| MarkRange { node, start: 0, end: chars })
            .collect(),
    }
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

    fn range(node: i64, start: usize, end: usize) -> MarkRange {
        MarkRange { node, start, end }
    }

    #[test]
    fn a_whole_host_is_marked_by_each_text_node_or_by_its_id_when_it_has_none() {
        assert_eq!(marks_of(7, None, &[(8, 2), (9, 3)]), [range(8, 0, 2), range(9, 0, 3)]);
        assert_eq!(marks_of(7, None, &[]), [range(7, 0, 1)]);
    }

    #[test]
    fn a_replaced_host_is_marked_by_its_value_on_the_first_text_node_or_its_id() {
        assert_eq!(marks_of(7, Some(4), &[(8, 2), (9, 3)]), [range(8, 0, 4)]);
        assert_eq!(marks_of(7, Some(4), &[]), [range(7, 0, 4)]);
    }
}
