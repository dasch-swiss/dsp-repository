//! Result-set membership and entity labels. The semantics are in
//! `docs/src/datei/search-index.md` ("Results").
//!
//! Reading occurrences reads row text: keep it to the rows an entity
//! boundary splits (`Placed::split`).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use rusqlite::{Connection, ToSql};

use super::dimensions::{first_children, DimensionValues};
use super::error::{Clock, Stop};
use super::groups::{add_values, groups_of, ValueWords};
use super::results::Routes;
use super::text::{NodeRole, TextRules};
use super::{occurrences, Form, MatchedRow, WordMatch};
use crate::ir::search_profile::{AttrPredicate, RuleKind, SearchProfile};
use crate::ir::search_result_sets::{attr_clause, source_xml_id, EntityCondition, Label, ResultSet};
use crate::ir::text_collapse::Collapsed;
use crate::ir::{IrDb, ViewId};

/// An entry of a configured result set before its route and label are
/// resolved.
#[derive(Clone)]
pub(super) struct Member {
    /// `None` for a segment of "Other passages".
    pub entity: Option<Entity>,
    /// The unit of the entry's first matching row in document order; in a
    /// `file_driven` view, the window the entry is listed for.
    pub unit: i64,
    /// The segment of `first_row`: (file, `segment_seq`).
    pub segment: (i64, i64),
    /// The groups of the set's grouping dimension it lies in
    /// ([`groups::groups_of`]): a value's position, `None` for no value.
    /// Empty without a grouping.
    pub values: Vec<Option<usize>>,
}

/// An entity's element node.
#[derive(Clone, Copy)]
pub(super) struct Entity {
    node: i64,
    pub file: i64,
    pub doc_order: i64,
    pub subtree_end: i64,
}

/// One file's elements as `doc_order` ranges, in `doc_order`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ranges {
    starts: Vec<i64>,
    /// Each range's `subtree_end`.
    ends: Vec<i64>,
    nodes: Vec<i64>,
    /// The innermost range containing each range.
    parents: Vec<Option<usize>>,
}

impl Ranges {
    /// Appends a range starting at or after every range held.
    pub fn push(&mut self, node: i64, start: i64, end: i64) {
        let mut parent = self.starts.len().checked_sub(1);
        while let Some(p) = parent {
            if self.ends[p] >= start {
                break;
            }
            parent = self.parents[p];
        }
        self.starts.push(start);
        self.ends.push(end);
        self.nodes.push(node);
        self.parents.push(parent);
    }

    /// The ranges containing `at`, innermost first.
    pub(super) fn containing(&self, at: i64) -> impl Iterator<Item = usize> + '_ {
        let mut at_or_above = self.starts.partition_point(|&s| s <= at).checked_sub(1);
        while let Some(i) = at_or_above {
            if self.ends[i] >= at {
                break;
            }
            at_or_above = self.parents[i];
        }
        std::iter::successors(at_or_above, |&i| self.parents[i])
    }

    /// Forgets the nodes of the ranges held, for ranges that are only
    /// located in; [`Self::iter`] is not to be used afterwards.
    pub(super) fn shed_nodes(&mut self) {
        self.nodes = Vec::new();
    }

    /// The ranges as (node, start, end), in `doc_order`.
    pub(super) fn iter(&self) -> impl Iterator<Item = (i64, i64, i64)> + '_ {
        (0..self.starts.len()).map(|i| (self.nodes[i], self.starts[i], self.ends[i]))
    }

    /// A range contains `at`.
    pub(super) fn covers(&self, at: i64) -> bool {
        self.containing(at).next().is_some()
    }

    /// The ranges containing all of `[first, last]`, innermost first.
    fn holding(&self, first: i64, last: i64) -> impl Iterator<Item = usize> + '_ {
        self.containing(first).filter(move |&i| self.ends[i] >= last)
    }

    /// A range overlaps `[first, last]` without containing it: it starts in
    /// `(first, last]`, or contains `first` and ends before `last`.
    pub fn splits(&self, first: i64, last: i64) -> bool {
        let next = self.starts.partition_point(|&s| s <= first);
        self.starts.get(next).is_some_and(|&s| s <= last) || self.containing(first).any(|i| self.ends[i] < last)
    }
}

/// A view's matched row, with the query words matching it.
pub struct Row<'w> {
    pub row: &'w MatchedRow,
    pub words: u32,
}

/// A configured set's entities around a view's rows.
pub struct Placed {
    /// Per file, the set's entities overlapping the `doc_order` span of
    /// the file's rows whose ancestor mask holds the set's element.
    pub entities: HashMap<i64, Ranges>,
    /// Per row, in row order: an entity boundary lies inside the row's
    /// range, so its occurrences are placed one by one.
    pub split: Vec<bool>,
}

/// A kept occurrence: the `doc_order`s of the text nodes carrying its
/// characters, ascending and distinct, and whether it ends its row.
pub struct Place {
    pub at: Vec<i64>,
    pub ends_row: bool,
}

/// The kept occurrences of the rows read, by (query word, row).
pub(super) type Positions = HashMap<(usize, i64), Vec<Place>>;

/// Where an entry's words were found.
struct Hits {
    seen: u32,
    /// Per group the entry's counted occurrences lie in, their words.
    values: ValueWords,
    first_row: i64,
    /// The unit and the segment of `first_row`.
    unit: i64,
    segment: (i64, i64),
    /// With `Tally::per_unit`, per stored unit its counted matches lie in
    /// (their row's `unit`, and the `last_unit` of a crossing row when a
    /// match ends it), per group those matches lie in, their words.
    units: BTreeMap<i64, ValueWords>,
}

/// The entries of one set under construction: entities by (file, range),
/// segments of "Other passages" by (file, `segment_seq`).
#[derive(Default)]
struct Tally {
    inside: HashMap<(i64, usize), Hits>,
    outside: HashMap<(i64, i64), Hits>,
    /// Record the stored units of the matches (`Hits::units`).
    per_unit: bool,
}

impl Tally {
    /// Counts `words` of `row`, whose characters lie in `values` (`None`:
    /// the set is not grouped), in every entity of `ranges` holding
    /// `[first, last]`, else in the row's segment.
    fn add(
        &mut self,
        ranges: Option<&Ranges>,
        first: i64,
        last: i64,
        words: u32,
        row: &MatchedRow,
        values: Option<&[usize]>,
    ) {
        let file = row.file_id.0;
        let mut held = false;
        for e in ranges.into_iter().flat_map(|f| f.holding(first, last)) {
            held = true;
            count(&mut self.inside, (file, e), words, row, true, values, self.per_unit);
        }
        if !held {
            count(
                &mut self.outside,
                (file, row.segment_seq),
                words,
                row,
                true,
                values,
                self.per_unit,
            );
        }
    }

    /// Counts the word `words` of an occurrence in `row` in every entity of
    /// `ranges` containing one of its text nodes `at`, else in the row's
    /// segment. In an entity the occurrence lies in the values of
    /// `dimension` over the text nodes the entity contains, taken together
    /// (in no value when none of them lies in one); in the segment, over all
    /// of them. `ends_row`: the occurrence ends the row. `buf` is scratch.
    #[allow(clippy::too_many_arguments)]
    fn add_occurrence(
        &mut self,
        ranges: Option<&Ranges>,
        at: &[i64],
        ends_row: bool,
        words: u32,
        row: &MatchedRow,
        dimension: Option<&DimensionValues>,
        buf: &mut Vec<usize>,
    ) {
        let file = row.file_id.0;
        // Per entity holding one of the nodes, the nodes it holds.
        let mut held: Vec<(usize, Vec<i64>)> = Vec::new();
        for &d in at {
            for e in ranges.into_iter().flat_map(|f| f.containing(d)) {
                match held.iter_mut().find(|(entity, _)| *entity == e) {
                    Some((_, nodes)) => nodes.push(d),
                    None => held.push((e, vec![d])),
                }
            }
        }
        let values_over = |nodes: &[i64], buf: &mut Vec<usize>| {
            if let Some(dimension) = dimension {
                dimension.values_over(file, nodes, buf);
            }
        };
        if held.is_empty() {
            values_over(at, buf);
            count(
                &mut self.outside,
                (file, row.segment_seq),
                words,
                row,
                ends_row,
                dimension.map(|_| &buf[..]),
                self.per_unit,
            );
        }
        for (e, nodes) in held {
            values_over(&nodes, buf);
            count(
                &mut self.inside,
                (file, e),
                words,
                row,
                ends_row,
                dimension.map(|_| &buf[..]),
                self.per_unit,
            );
        }
    }
}

/// Counts `words` of `row` for the entry `key`, in the groups of `values`
/// when the set is grouped; with `per_unit`, also per stored unit the
/// match lies in: the row's `unit`, and, when the match may end the row
/// (`ends_row`) and its last token crosses, its `last_unit`.
#[allow(clippy::too_many_arguments)]
fn count<K: std::hash::Hash + Eq>(
    hits: &mut HashMap<K, Hits>,
    key: K,
    words: u32,
    row: &MatchedRow,
    ends_row: bool,
    values: Option<&[usize]>,
    per_unit: bool,
) {
    let segment = (row.file_id.0, row.segment_seq);
    let h = hits.entry(key).or_insert(Hits {
        seen: 0,
        values: ValueWords::new(),
        first_row: row.row_id,
        unit: row.unit,
        segment,
        units: BTreeMap::new(),
    });
    h.seen |= words;
    let record = |groups: &mut ValueWords| {
        if let Some(values) = values {
            add_values(groups, values, words);
        }
    };
    record(&mut h.values);
    if per_unit {
        record(h.units.entry(row.unit).or_default());
        if ends_row && row.last_unit != row.unit {
            record(h.units.entry(row.last_unit).or_default());
        }
    }
    if row.row_id < h.first_row {
        h.first_row = row.row_id;
        h.unit = row.unit;
        h.segment = segment;
    }
}

/// The members of one configured set, with the set's entities around the
/// view's matched rows.
#[derive(Default)]
pub(super) struct SetMembers {
    pub members: Vec<Member>,
    /// Per file, the set's entities overlapping the `doc_order` span of
    /// the file's matched rows whose ancestor mask holds the set's element:
    /// every entity a match can touch.
    pub entities: HashMap<i64, Ranges>,
}

/// The members of each of `sets` (the view's configured sets, in order)
/// for the matched `words` in `view`: its entities holding every word, in
/// (file display order, entity `doc_order`), then its "Other passages"
/// segments holding every word in matches touching none of the set's
/// entities, in (file display order, `segment_seq`). An entity nested in another of the same
/// set is a member on its own. `groupings` holds per set the values of its
/// grouping dimension, which each member's `values` are placed in. In a
/// `file_driven` view (`routes`) a member is listed once per window one of
/// its counted matches lies in, in window order, with the values of those
/// matches.
#[allow(clippy::too_many_arguments)]
pub(super) fn members(
    conn: &Connection,
    form: Form,
    words: &[WordMatch],
    view: ViewId,
    sets: &[ResultSet],
    groupings: &[Option<&DimensionValues>],
    routes: &Routes,
    clock: &mut Clock,
) -> Result<Vec<SetMembers>, Stop> {
    let rows = view_rows(words, view, clock)?;
    if sets.is_empty() || rows.is_empty() {
        return Ok(sets.iter().map(|_| SetMembers::default()).collect());
    }
    let mut placed = Vec::with_capacity(sets.len());
    for set in sets {
        placed.push(place(conn, set, &rows, clock)?);
    }
    let mut split: BTreeSet<i64> = placed
        .iter()
        .flat_map(|p| rows.iter().zip(&p.split).filter(|(_, &s)| s))
        .map(|(r, _)| r.row.row_id)
        .chain(rows.iter().filter(|r| r.row.kept.is_some()).map(|r| r.row.row_id))
        .collect();
    let per_window = matches!(routes, Routes::Windows { .. });
    // An entry per window its matches lie in: a crossing row's matches are
    // placed one by one when it crosses into a window its first token is
    // not in, so that only those ending it count there.
    if per_window {
        split.extend(
            rows.iter()
                .filter(|r| routes.units(&r.row.last_unit).iter().any(|&w| !routes.holds(r.row.unit, w)))
                .map(|r| r.row.row_id),
        );
    }
    for dimension in groupings.iter().flatten() {
        add_value_splits(&mut split, &rows, dimension, |_| true, clock)?;
    }
    let positions = occurrence_positions(conn, form, words, &split, clock)?;
    let read = Read { rows: &rows, split: &split, positions: &positions };
    let file_order = file_order(conn, view)?;
    let every_word = (1u32 << words.len()) - 1;
    placed
        .into_iter()
        .zip(groupings)
        .map(|(p, &dimension)| {
            let members = listing(&p, &read, &file_order, every_word, dimension, per_window, clock)?;
            Ok(SetMembers {
                members: if per_window {
                    by_window(members, every_word, routes)
                } else {
                    members.into_iter().map(|(m, _)| m).collect()
                },
                entities: p.entities,
            })
        })
        .collect()
}

/// Each member once per window its counted matches lie in (`units`: per
/// stored unit, per group the words of the matches in it), in window
/// order, in the groups where the matches in that window hold every word.
fn by_window(members: Vec<(Member, BTreeMap<i64, ValueWords>)>, every_word: u32, routes: &Routes) -> Vec<Member> {
    let mut out = Vec::with_capacity(members.len());
    for (m, units) in members {
        let mut windows: BTreeMap<i64, ValueWords> = BTreeMap::new();
        for (stored, groups) in &units {
            for &w in routes.units(stored) {
                let into = windows.entry(w).or_default();
                for (&group, &words) in groups {
                    *into.entry(group).or_default() |= words;
                }
            }
        }
        for (w, groups) in windows {
            out.push(Member {
                entity: m.entity,
                unit: w,
                segment: m.segment,
                values: groups_of(&groups, every_word),
            });
        }
    }
    out
}

/// Adds to `split` the ids of the `rows` that `wanted` keeps and a value
/// boundary of `dimension` splits: their occurrences can lie in different
/// values, so they are read one by one.
pub(super) fn add_value_splits(
    split: &mut BTreeSet<i64>,
    rows: &[Row],
    dimension: &DimensionValues,
    wanted: impl Fn(&Row) -> bool,
    clock: &mut Clock,
) -> Result<(), Stop> {
    for r in rows.iter().filter(|r| wanted(r)) {
        clock.tick()?;
        let row = r.row;
        if dimension.splits(row.file_id.0, row.doc_first, row.doc_last) {
            split.insert(row.row_id);
        }
    }
    Ok(())
}

/// The matched rows of `view`, in row order, each with its words.
pub fn view_rows<'w>(words: &'w [WordMatch], view: ViewId, clock: &mut Clock) -> Result<Vec<Row<'w>>, Stop> {
    let mut rows: Vec<Row> = Vec::new();
    for (i, w) in words.iter().enumerate() {
        for r in w.rows.iter().filter(|r| r.view_id == view) {
            clock.tick()?;
            rows.push(Row { row: r, words: 1 << i });
        }
    }
    // Each word's rows are in row order: the stable sort merges those runs
    // and keeps a row's first word first.
    rows.sort_by_key(|r| r.row.row_id);
    rows.dedup_by(|later, kept| {
        let same = later.row.row_id == kept.row.row_id;
        if same {
            kept.words |= later.words;
        }
        same
    });
    Ok(rows)
}

/// Loads `set`'s entities around `rows` and marks the rows they split.
pub fn place(conn: &Connection, set: &ResultSet, rows: &[Row], clock: &mut Clock) -> Result<Placed, Stop> {
    let atom: Option<i64> = conn
        .prepare_cached("SELECT id FROM search_ancestor_atoms WHERE atom = ?1")?
        .query([&set.condition.element])?
        .next()?
        .map(|r| r.get(0))
        .transpose()?;
    let held = |r: &Row| mask_holds(r.row.ancestor_mask, atom);
    let mut spans: BTreeMap<i64, (i64, i64)> = BTreeMap::new();
    for r in rows.iter().filter(|r| held(r)) {
        let (first, last) = (r.row.doc_first, r.row.doc_last);
        let span = spans.entry(r.row.file_id.0).or_insert((first, last));
        *span = (span.0.min(first), span.1.max(last));
    }
    let entities = set_entities(conn, &set.condition, &spans, clock)?;
    let split = rows
        .iter()
        .map(|r| {
            held(r)
                && entities
                    .get(&r.row.file_id.0)
                    .is_some_and(|f| f.splits(r.row.doc_first, r.row.doc_last))
        })
        .collect();
    Ok(Placed { entities, split })
}

/// The view's matched rows and where their occurrences are read: those of
/// the `split` rows are in `positions`; any other row lies in the entities
/// and values of its first point.
struct Read<'a, 'w> {
    rows: &'a [Row<'w>],
    split: &'a BTreeSet<i64>,
    positions: &'a Positions,
}

/// The entries of `p`'s set: its entities holding every word, then its
/// "Other passages" segments, each in entry order; with `per_unit`, each
/// with the values of its matches per stored unit (`Hits::units`).
#[allow(clippy::too_many_arguments)]
#[allow(clippy::type_complexity)]
fn listing(
    p: &Placed,
    read: &Read,
    file_order: &HashMap<i64, i64>,
    every_word: u32,
    dimension: Option<&DimensionValues>,
    per_unit: bool,
    clock: &mut Clock,
) -> Result<Vec<(Member, BTreeMap<i64, ValueWords>)>, Stop> {
    let mut tally = Tally { per_unit, ..Tally::default() };
    let mut buf = Vec::new();
    for row in read.rows {
        clock.tick()?;
        let r = row.row;
        let ranges = p.entities.get(&r.file_id.0);
        if !read.split.contains(&r.row_id) {
            let values = dimension.map(|d| {
                d.values_at(r.file_id.0, r.doc_first, &mut buf);
                &buf[..]
            });
            tally.add(ranges, r.doc_first, r.doc_last, row.words, r, values);
            continue;
        }
        for i in (0..u32::BITS as usize).filter(|i| row.words & (1 << i) != 0) {
            // A row a word matched has an occurrence of it, and a filter
            // drops a row without a kept one. Without one the word counts
            // in the row's segment, in debug builds after failing here.
            let found = read.positions.get(&(i, r.row_id)).filter(|f| !f.is_empty());
            debug_assert!(found.is_some(), "word {i} matched row {} without an occurrence", r.row_id);
            let Some(found) = found else {
                tally.add_occurrence(ranges, &[], true, 1 << i, r, dimension, &mut buf);
                continue;
            };
            for place in found {
                clock.tick()?;
                tally.add_occurrence(ranges, &place.at, place.ends_row, 1 << i, r, dimension, &mut buf);
            }
        }
    }

    let order = |file: i64| file_order.get(&file).copied().unwrap_or(i64::MAX);
    let mut listed: Vec<_> = tally
        .inside
        .into_iter()
        .filter(|(_, h)| h.seen == every_word)
        .map(|((file, e), h)| {
            let f = &p.entities[&file];
            let entity = Entity {
                node: f.nodes[e],
                file,
                doc_order: f.starts[e],
                subtree_end: f.ends[e],
            };
            ((order(file), file, entity.doc_order), Some(entity), h)
        })
        .collect();
    listed.sort_by_key(|(key, _, _)| *key);
    let mut others: Vec<_> = tally
        .outside
        .into_iter()
        .filter(|(_, h)| h.seen == every_word)
        .map(|((file, seq), h)| ((order(file), file, seq), None, h))
        .collect();
    others.sort_by_key(|(key, _, _)| *key);
    listed.extend(others);
    Ok(listed
        .into_iter()
        .map(|(_, entity, h)| {
            let member = Member {
                entity,
                unit: h.unit,
                segment: h.segment,
                values: groups_of(&h.values, every_word),
            };
            (member, h.units)
        })
        .collect())
}

/// The rows read per statement where a statement reads row text or
/// spans; the deadline is checked between statements.
pub(super) const ROWS_PER_READ: usize = 500;

/// The positions of each word's kept occurrences in the `split` rows.
pub fn occurrence_positions(
    conn: &Connection,
    form: Form,
    words: &[WordMatch],
    split: &BTreeSet<i64>,
    clock: &mut Clock,
) -> Result<Positions, Stop> {
    let mut out = Positions::new();
    let split: Vec<i64> = split.iter().copied().collect();
    // Chunk by chunk, so that only one chunk's spans are held at a time.
    for chunk in split.chunks(ROWS_PER_READ) {
        clock.check()?;
        let ids: BTreeSet<i64> = chunk.iter().copied().collect();
        let spans = spans(conn, &ids, clock)?;
        for (i, w) in words.iter().enumerate() {
            let rows: Vec<i64> = w.rows.iter().map(|r| r.row_id).filter(|id| ids.contains(id)).collect();
            if rows.is_empty() {
                continue;
            }
            clock.check()?;
            for o in occurrences(conn, form, &w.terms, &rows)? {
                clock.tick()?;
                if !w.keeps(&o) {
                    continue;
                }
                let blob = spans[&o.row_id].spans_for(form);
                out.entry((i, o.row_id)).or_default().push(Place {
                    at: blob.text_nodes(o.first, o.last),
                    ends_row: blob.ends_row(o.last),
                });
            }
        }
    }
    Ok(out)
}

/// The spans of each row of `ids`.
pub(super) fn spans(conn: &Connection, ids: &BTreeSet<i64>, clock: &mut Clock) -> Result<HashMap<i64, RowSpans>, Stop> {
    let mut out = HashMap::with_capacity(ids.len());
    let ids: Vec<i64> = ids.iter().copied().collect();
    let mut stmt = conn.prepare_cached(
        "SELECT id, spans, norm_spans FROM search_segments WHERE id IN (SELECT value FROM json_each(?1))",
    )?;
    for chunk in ids.chunks(ROWS_PER_READ) {
        clock.check()?;
        let ids = serde_json::to_string(chunk).expect("integers serialize");
        let mut rows = stmt.query([ids])?;
        while let Some(r) = rows.next()? {
            clock.tick()?;
            out.insert(r.get(0)?, RowSpans::new(r.get(1)?, r.get(2)?));
        }
    }
    Ok(out)
}

/// A row's spans of its two token sequences. A reader takes the sequence of
/// the form it compares through [`RowSpans::spans_for`], never a column.
pub(super) struct RowSpans {
    source: Spans,
    /// `None` where the normalized sequence is the source sequence;
    /// otherwise the normalized sequence's tokens followed by the source
    /// sequence's, the positions normalized search matches in.
    normalized: Option<Spans>,
}

impl RowSpans {
    pub(super) fn new(source: Vec<u8>, normalized: Option<Vec<u8>>) -> Self {
        Self {
            normalized: normalized.map(|n| Spans::concat(&n, &source)),
            source: Spans::new(source),
        }
    }

    /// The spans of the token positions `form` compares: the source
    /// sequence for the diplomatic form; for the normalized, the normalized
    /// sequence, followed by the source sequence where the two differ.
    pub(super) fn spans_for(&self, form: Form) -> &Spans {
        match form {
            Form::Diplomatic => &self.source,
            Form::Normalized => self.normalized.as_ref().unwrap_or(&self.source),
        }
    }
}

/// The positions of the sequence the token at `at` belongs to, of `tokens`
/// positions in all where a second sequence starts at `split`.
pub(super) fn sequence_of(split: Option<usize>, tokens: usize, at: usize) -> std::ops::Range<usize> {
    match split {
        Some(split) if at < split => 0..split,
        Some(split) => split..tokens,
        None => 0..tokens,
    }
}

/// The bytes of one span in a spans blob.
const SPAN_BYTES: usize = 28;

/// A row's spans blob (see `search_index/build.rs`): u32 token count; per
/// token u32 span count; per span i64 text node id, i64 `doc_order`, u32
/// start, u32 end, u32 ancestor set id; little-endian. Where each token's
/// spans start is found once, so that a row with many occurrences is not
/// rescanned from its first token for each.
pub(super) struct Spans {
    blob: Vec<u8>,
    /// Per token, the offset of its span count.
    tokens: Vec<usize>,
    /// Where two sequences were joined, the first one's token count.
    split: Option<usize>,
}

impl Spans {
    pub(super) fn new(blob: Vec<u8>) -> Self {
        let count = u32_at(&blob, 0) as usize;
        let mut tokens = Vec::with_capacity(count);
        let mut at = 4;
        for _ in 0..count {
            tokens.push(at);
            at += 4 + u32_at(&blob, at) as usize * SPAN_BYTES;
        }
        Self { blob, tokens, split: None }
    }

    /// The tokens of `first` followed by those of `second`.
    pub(super) fn concat(first: &[u8], second: &[u8]) -> Self {
        let split = u32_at(first, 0) as usize;
        let mut blob = Vec::with_capacity(first.len() + second.len() - 4);
        blob.extend(((split + u32_at(second, 0) as usize) as u32).to_le_bytes());
        blob.extend(&first[4..]);
        blob.extend(&second[4..]);
        Self { split: Some(split), ..Self::new(blob) }
    }

    /// The number of tokens.
    pub(super) fn tokens(&self) -> usize {
        self.tokens.len()
    }

    /// An occurrence whose last token is `last` ends its sequence, which is
    /// the row's last token of it.
    pub(super) fn ends_row(&self, last: usize) -> bool {
        super::matching::ends_row(last, sequence_of(self.split, self.tokens(), last).end)
    }

    /// The text ranges (text node id, start, end) of tokens `first..=last`,
    /// ascending and distinct.
    pub(super) fn ranges(&self, first: usize, last: usize) -> Vec<(i64, u32, u32)> {
        let mut out = Vec::new();
        for &at in &self.tokens[first..=last] {
            for span in 0..u32_at(&self.blob, at) as usize {
                let field = at + 4 + span * SPAN_BYTES;
                out.push((
                    i64::from_le_bytes(self.blob[field..field + 8].try_into().expect("8 bytes")),
                    u32_at(&self.blob, field + 16),
                    u32_at(&self.blob, field + 20),
                ));
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    /// The `doc_order`s of the text nodes of tokens `first..=last`,
    /// ascending and distinct.
    pub(super) fn text_nodes(&self, first: usize, last: usize) -> Vec<i64> {
        let mut out = Vec::new();
        for &at in &self.tokens[first..=last] {
            let count = u32_at(&self.blob, at) as usize;
            for span in 0..count {
                let field = at + 4 + span * SPAN_BYTES + 8;
                out.push(i64::from_le_bytes(self.blob[field..field + 8].try_into().expect("8 bytes")));
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }
}

fn u32_at(blob: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(blob[at..at + 4].try_into().expect("4 bytes"))
}

/// The entities of `condition` overlapping each file's `[first, last]` of
/// `spans`: those inside it and those containing part of it.
pub(super) fn set_entities(
    conn: &Connection,
    condition: &EntityCondition,
    spans: &BTreeMap<i64, (i64, i64)>,
    clock: &mut Clock,
) -> Result<HashMap<i64, Ranges>, Stop> {
    let mut out: HashMap<i64, Ranges> = HashMap::with_capacity(spans.len());
    if spans.is_empty() {
        return Ok(out);
    }
    let spans = serde_json::to_string(
        &spans
            .iter()
            .map(|(&file, &(first, last))| [file, first, last])
            .collect::<Vec<_>>(),
    )
    .expect("integers serialize");
    let ancestors = match &condition.ancestor {
        Some(name) => {
            let mut by_file: HashMap<i64, Ranges> = HashMap::new();
            for e in overlapping(conn, &spans, name, None, clock)? {
                by_file.entry(e.file).or_default().push(e.node, e.start, e.end);
            }
            Some(by_file)
        }
        None => None,
    };
    for e in overlapping(conn, &spans, &condition.element, condition.attr.as_ref(), clock)? {
        if let Some(ancestors) = &ancestors {
            let below = ancestors
                .get(&e.file)
                .is_some_and(|f| f.containing(e.start).any(|i| f.starts[i] < e.start));
            if !below {
                continue;
            }
        }
        out.entry(e.file).or_default().push(e.node, e.start, e.end);
    }
    Ok(out)
}

/// An element read by [`overlapping`].
struct Element {
    file: i64,
    node: i64,
    start: i64,
    end: i64,
}

/// The elements `name` overlapping `[first, last]` in each `file` of
/// `spans` (a JSON list of `[file, first, last]`) that satisfy `attr`, in
/// (file, `doc_order`). `attr` holds when the attribute is present and, if
/// the predicate has `equals`, has that value; an `xml:id` is compared as
/// [`source_xml_id`] reads it. One statement for all files, not one per
/// file: a view can hold thousands.
fn overlapping(
    conn: &Connection,
    spans: &str,
    name: &str,
    attr: Option<&AttrPredicate>,
    clock: &mut Clock,
) -> Result<Vec<Element>, Stop> {
    let (condition, bound) = attr_clause(attr, 3);
    let mut stmt = conn.prepare_cached(&format!(
        "SELECT n.source_file_id, n.id, n.doc_order, n.subtree_end \
         FROM json_each(?1) s \
         JOIN nodes n INDEXED BY idx_nodes_source_element_doc_order \
           ON n.source_file_id = s.value ->> 0 AND n.element_name = ?2 \
          AND n.doc_order <= s.value ->> 2 AND n.subtree_end >= s.value ->> 1{condition} \
         ORDER BY n.source_file_id, n.doc_order"
    ))?;
    let mut params: Vec<&dyn ToSql> = vec![&spans, &name];
    params.extend(bound.iter().map(|b| b as &dyn ToSql));
    let mut rows = stmt.query(params.as_slice())?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        clock.tick()?;
        out.push(Element {
            file: r.get(0)?,
            node: r.get(1)?,
            start: r.get(2)?,
            end: r.get(3)?,
        });
    }
    Ok(out)
}

/// The mask holds the atom: its bit below 63, else the overflow bit 63
/// (the sign bit of the stored `i64`).
fn mask_holds(mask: i64, atom: Option<i64>) -> bool {
    match atom {
        Some(a) if a < 63 => mask & (1 << a) != 0,
        Some(_) => mask < 0,
        None => false,
    }
}

/// Each TEI file's `sort_index` in the view.
pub(super) fn file_order(conn: &Connection, view: ViewId) -> Result<HashMap<i64, i64>, Stop> {
    Ok(conn
        .prepare_cached(
            "SELECT source_file_id, sort_index FROM view_files \
             WHERE view_id = ?1 AND kind = 'tei'",
        )?
        .query_map([view.0], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?)
}

/// The labels of `set`'s `entities`, in order: each one's label attribute,
/// else its first label child's text, else the element name and the
/// entity's 1-based ordinal among the set's entities of its file, in
/// document order (`persName #3`: the file's third person; the reader
/// sees the unit beside it).
pub(super) fn labels(
    conn: &Connection,
    set: &ResultSet,
    entities: &[Entity],
    clock: &mut Clock,
) -> Result<Vec<String>, Stop> {
    let nodes: Vec<i64> = entities.iter().map(|e| e.node).collect();
    let read: Vec<Option<String>> = match &set.condition.label {
        Some(Label::Attribute(name)) => {
            let found = attributes(conn, &nodes, name, clock)?;
            nodes.iter().map(|n| found.get(n).cloned()).collect()
        }
        Some(Label::Child(name)) if !nodes.is_empty() => child_texts(conn, &nodes, name, LABEL_CHARS, clock)?,
        _ => vec![None; nodes.len()],
    };
    let read: Vec<Option<String>> = read.into_iter().map(|l| l.filter(|l| !l.is_empty())).collect();
    let mut upto: BTreeMap<i64, i64> = BTreeMap::new();
    for (e, _) in entities.iter().zip(&read).filter(|(_, l)| l.is_none()) {
        let last = upto.entry(e.file).or_insert(e.doc_order);
        *last = (*last).max(e.doc_order);
    }
    let upto = upto.into_iter().map(|(file, last)| (file, (i64::MIN, last))).collect();
    let starts: HashMap<i64, Vec<i64>> = set_entities(conn, &set.condition, &upto, clock)?
        .into_iter()
        .map(|(file, ranges)| (file, ranges.starts))
        .collect();
    Ok(entities
        .iter()
        .zip(read)
        .map(|(e, label)| {
            label.unwrap_or_else(|| {
                let ordinal = starts[&e.file].partition_point(|&s| s <= e.doc_order);
                format!("{} #{ordinal}", set.condition.element)
            })
        })
        .collect())
}

/// The value of attribute `name` on each of `nodes`, in one statement: a
/// node without it is left out. `(node_id, name)` is the primary key of
/// `attributes`, so a node has at most one row.
fn attributes(conn: &Connection, nodes: &[i64], name: &str, clock: &mut Clock) -> Result<HashMap<i64, String>, Stop> {
    let ids = serde_json::to_string(nodes).expect("integers serialize");
    let mut out = HashMap::with_capacity(nodes.len());
    if name == "xml:id" {
        let mut stmt = conn.prepare_cached(
            "SELECT n.id, n.xml_id, n.xml_id_collision \
             FROM json_each(?1) j JOIN nodes n ON n.id = j.value",
        )?;
        let mut rows = stmt.query([ids])?;
        while let Some(r) = rows.next()? {
            clock.tick()?;
            if let Some(id) = source_xml_id(r.get(1)?, r.get(2)?) {
                out.insert(r.get(0)?, id);
            }
        }
        return Ok(out);
    }
    let mut stmt = conn.prepare_cached(
        "SELECT a.node_id, a.value \
         FROM json_each(?1) j JOIN attributes a ON a.node_id = j.value AND a.name = ?2",
    )?;
    let mut rows = stmt.query(rusqlite::params![ids, name])?;
    while let Some(r) = rows.next()? {
        clock.tick()?;
        out.insert(r.get(0)?, r.get(1)?);
    }
    Ok(out)
}

/// The most characters a child label keeps.
const LABEL_CHARS: usize = 200;

/// An element open while [`read_child`] reads a child.
struct Open<'p> {
    end: i64,
    name: String,
    role: NodeRole<'p>,
    /// A space follows its end tag.
    trailing: bool,
    /// For an element that hosts a pair place: a form was taken.
    taken: bool,
}

/// The `doc_order` range of a child element, in its file.
pub struct ChildRange {
    pub file: i64,
    pub start: i64,
    pub end: i64,
}

/// The text of each of `nodes`' first child element `name`, read like the
/// search strings read it (see [`read_child`]), up to `limit` characters;
/// `None` for a node without such a child.
fn child_texts(
    conn: &Connection,
    nodes: &[i64],
    name: &str,
    limit: usize,
    clock: &mut Clock,
) -> Result<Vec<Option<String>>, Stop> {
    let rules = IrDb::get_text_rules_in_conn(conn)?;
    let ids = serde_json::to_string(nodes).expect("integers serialize");
    let children = first_children(conn, &ids, name, clock)?;
    let ancestors = has_ancestor_rule(rules.profile());
    // The names open above an entity, by its parent: siblings share them.
    let mut open: HashMap<Option<i64>, Vec<String>> = HashMap::new();
    let mut texts = Vec::with_capacity(nodes.len());
    for &node in nodes {
        clock.tick()?;
        let Some((parent, child)) = children.get(&node) else {
            texts.push(None);
            continue;
        };
        let names: &[String] = if ancestors {
            if !open.contains_key(parent) {
                open.insert(*parent, open_above(conn, node)?);
            }
            &open[parent]
        } else {
            &[]
        };
        texts.push(Some(read_child(conn, &rules, names, child, limit)?.0));
    }
    Ok(texts)
}

/// A rule of the profile depends on an ancestor element.
pub(super) fn has_ancestor_rule(profile: &SearchProfile) -> bool {
    profile.rule.iter().any(|r| r.ancestor.is_some())
}

/// The names of the elements from `node` up to the root: open above a child
/// of `node`.
pub(super) fn open_above(conn: &Connection, node: i64) -> Result<Vec<String>, Stop> {
    Ok(conn
        .prepare_cached(
            "WITH RECURSIVE up(id) AS ( \
               SELECT ?1 UNION ALL \
               SELECT n.parent_id FROM nodes n JOIN up ON n.id = up.id \
               WHERE n.parent_id IS NOT NULL) \
             SELECT n.element_name FROM up JOIN nodes n ON n.id = up.id \
             WHERE n.element_name IS NOT NULL",
        )?
        .query_map([node], |r| r.get(0))?
        .collect::<Result<_, _>>()?)
}

/// A row's text, borrowed from the row.
fn text_at<'r>(r: &'r rusqlite::Row<'_>, i: usize) -> rusqlite::Result<Option<&'r str>> {
    Ok(r.get_ref(i)?.as_str_or_null()?)
}

/// The text of the `child` element, read like the search strings read it:
/// an element the profile omits is left out, an element that hosts a pair
/// place gives its first form in document order (an optional element its
/// content), and whitespace comes from
/// the gaps load records (`ws_before`, `ws_trailing`) or a `split` element
/// unless it is formatting; collapsed, up to `limit` characters. The child itself
/// takes no rule. `outer` names the elements open above the child (empty
/// when no rule depends on an ancestor). The flag is set when the text
/// filled `limit`.
pub(super) fn read_child(
    conn: &Connection,
    rules: &TextRules,
    outer: &[String],
    child: &ChildRange,
    limit: usize,
) -> Result<(String, bool), Stop> {
    let ChildRange { file, start, end } = *child;
    let profile = rules.profile();
    let mut stmt = conn.prepare_cached(
        "SELECT id, doc_order, subtree_end, kind, element_name, text_value, ws_before, \
                ws_trailing, \
                CASE WHEN element_name IN (SELECT value FROM json_each(?4)) THEN \
                  (SELECT COALESCE(group_concat(c.element_name, char(31)), '') FROM nodes c \
                   WHERE c.parent_id = nodes.id AND c.element_name IS NOT NULL) END \
         FROM nodes INDEXED BY idx_nodes_source_doc_order \
         WHERE source_file_id = ?1 AND doc_order BETWEEN ?2 AND ?3 ORDER BY doc_order",
    )?;
    let hosts = serde_json::to_string(&rules.hosts_names().collect::<Vec<_>>()).expect("names serialize");
    let mut rows = stmt.query(rusqlite::params![file, start, end, hosts])?;
    let mut text = Collapsed::new(limit);
    let mut open: Vec<Open> = Vec::new();
    // Nodes up to this `doc_order` are left out.
    let mut skip_to = i64::MIN;
    while let Some(r) = rows.next()? {
        if text.full() {
            break;
        }
        let at: i64 = r.get(1)?;
        while open.last().is_some_and(|o| o.end < at) {
            if open.pop().is_some_and(|o| o.trailing) {
                text.space();
            }
        }
        if at <= skip_to {
            continue;
        }
        let id: i64 = r.get(0)?;
        let subtree_end: i64 = r.get(2)?;
        let kind = text_at(r, 3)?.unwrap_or_default();
        let ws_before = crate::ir::types::get_gap(r, 6)?.is_boundary();
        let ws_trailing = crate::ir::types::get_gap(r, 7)?.is_boundary();
        let parent = open.last().map(|o| o.role);
        let formatting = parent.is_some_and(NodeRole::formatting);
        match kind {
            "text" => {
                if parent.is_some_and(NodeRole::hosts_pair) {
                    continue;
                }
                let value = text_at(r, 5)?.unwrap_or_default();
                if formatting && value.chars().all(char::is_whitespace) {
                    continue;
                }
                if ws_before && !formatting {
                    text.space();
                }
                text.push(value);
            }
            "element" => {
                let element = text_at(r, 4)?.unwrap_or_default();
                if at == start {
                    open.push(Open {
                        end: subtree_end,
                        name: element.to_string(),
                        role: NodeRole::PLAIN,
                        trailing: false,
                        taken: false,
                    });
                    continue;
                }
                let attrs: Vec<(String, String)> =
                    if profile.rule.iter().any(|r| r.element == element && r.attr.is_some()) {
                        conn.prepare_cached("SELECT name, value FROM attributes WHERE node_id = ?1")?
                            .query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?
                            .collect::<Result<_, _>>()?
                    } else {
                        Vec::new()
                    };
                // Names of the children, set only for an element that hosts a place.
                let children: Vec<&str> = text_at(r, 8)?
                    .map(|c| c.split('\u{1f}').filter(|n| !n.is_empty()).collect())
                    .unwrap_or_default();
                let role = rules.role(
                    element,
                    parent,
                    &children,
                    |a| attrs.iter().find(|(n, _)| n == a).map(|(_, v)| v.as_str()),
                    |anc| outer.iter().any(|n| n == anc) || open.iter().any(|o| o.name == anc),
                );
                if let NodeRole::Child { form } = role {
                    let host = open.last_mut().expect("a child has a parent");
                    if form.is_none() || host.taken {
                        skip_to = subtree_end;
                        continue;
                    }
                    host.taken = true;
                }
                if ws_before && !formatting {
                    text.space();
                }
                if role.kind() == Some(RuleKind::Omit) {
                    skip_to = subtree_end;
                    continue;
                }
                let split = role.kind() == Some(RuleKind::Split);
                if split {
                    text.space();
                }
                open.push(Open {
                    end: subtree_end,
                    name: element.to_string(),
                    role,
                    trailing: split || (ws_trailing && !role.formatting()),
                    taken: false,
                });
            }
            _ => {}
        }
    }
    let capped = text.full();
    Ok((text.into_text(), capped))
}
