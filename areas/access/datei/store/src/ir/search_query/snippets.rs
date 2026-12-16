//! Snippets: plain text around the places of a displayed entry, built from
//! each place's own search string, with its source characters marked. See
//! `docs/src/datei/search-index.md` ("Snippets").
//!
//! Reads row text and the IR around each place: only for the entries a
//! listing shows.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet, VecDeque};

use datei_core::ir::search_strings::Target;
use datei_core::processing::realisation::{self, ValueShows};
use rusqlite::Connection;

use super::dimensions::DimensionValues;
use super::error::{Clock, Stop};
use super::matching::ends_row;
use super::results::{Routes, UnitRoute};
use super::sets::{file_order, sequence_of, Ranges, ROWS_PER_READ};
use super::text::{Host, NodeRole, TextRules, ValueHost};
use super::{occurrences, Form, MatchKind, MatchedRow, Occurrence, OccurrenceId, WordMatch};
use crate::ir::search_profile::RuleKind;
use crate::ir::search_strings::{ReadingLabel, ReadingRole};
use crate::ir::text_collapse::Collapsed;
use crate::ir::{IrDb, ViewId};
use crate::processing::substitution::TokenSequence;

/// The most places a snippet shows.
pub const PLACES_PER_SNIPPET: usize = 3;
/// What a context snippet shows where it cuts its string, and between its
/// windows.
pub const ELLIPSIS: &str = "…";
/// The most characters (`…` included, in Unicode scalar values) a context
/// snippet of several places shows.
const SNIPPET_CHARS: usize = 300;
/// Two places of one row at most this many tokens apart, windows
/// included, share a window.
const MERGE_TOKENS: usize = 3;

const LANG: &str = "xml:lang";
const WIT: &str = "wit";
/// The rows whose occurrences are read at once.
pub(super) const ROWS_PER_BATCH: usize = 16;

/// An entry's places shown in the text of their readings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snippet {
    /// The text of the shown tokens in the sequence that matched, whitespace
    /// collapsed; windows that do not merge are joined by `…`.
    pub text: String,
    /// One per token of every shown place, ascending.
    pub marks: Vec<Mark>,
    /// The nearest `xml:lang` around the display-first place's first text
    /// node.
    pub lang: Option<String>,
}

/// A range of a snippet's text in Unicode scalar values: exactly the text
/// shown for one token of a shown place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mark {
    pub start: usize,
    pub end: usize,
    /// Every place covering the token was found by typo tolerance.
    pub approximate: bool,
}

/// The unit an entry's link opens, with the hit requested there. See
/// `docs/src/datei/search-index.md` ("Snippets", "Link target").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkTarget {
    pub occurrence: OccurrenceId,
    pub route: UnitRoute,
}

/// What an entry shows of its hits.
pub(super) struct Hits {
    /// `None` when snippets are off.
    pub snippet: Option<Snippet>,
    /// The readings of the shown places; empty without a snippet.
    pub readings: Vec<ReadingLabel>,
    /// `None` when the entry's hit lies in no unit.
    pub target: Option<LinkTarget>,
}

/// How a snippet cuts its string.
#[derive(Debug, Clone, Copy)]
pub(super) enum Cut {
    /// This many tokens before and after the occurrence.
    Context(usize),
    /// The entity `[start, end]` (in `doc_order`) when it holds every
    /// character of the display-first place, lies in one search string and
    /// has at most `max_chars` characters; otherwise context with the
    /// default tokens.
    Element { start: i64, end: i64, max_chars: usize },
}

/// Which occurrences of an entry's rows belong to the entry: those within
/// its `extent` that lie in `in_value`, the value of the group it is shown
/// under (`None`: any).
#[derive(Clone, Copy)]
pub(super) struct Scope<'a> {
    pub(super) extent: Extent<'a>,
    pub(super) in_value: Option<InValue<'a>>,
}

/// The part of the text an entry covers.
#[derive(Clone, Copy)]
pub(super) enum Extent<'a> {
    /// A unit: all of a row starting in it; of a row whose last token
    /// crosses into it, the occurrences ending at that token.
    Unit(i64),
    /// An entity's `[start, end]`: an occurrence covering one of its
    /// characters; with a `window`, also lying in that window of a
    /// `file_driven` view, as in its `Unit` scope.
    Entity { start: i64, end: i64, window: Option<i64> },
    /// A segment of "Other passages": an occurrence touching no entity of
    /// the set; with a `window`, as for an entity.
    Outside { entities: Option<&'a Ranges>, window: Option<i64> },
}

/// The group of a dimension an entry is shown under, in a grouped listing.
#[derive(Clone, Copy)]
pub(super) struct InValue<'a> {
    pub(super) dimension: &'a DimensionValues,
    /// The position of the value in `dimension.values`; `None`: no value.
    pub(super) value: Option<usize>,
}

impl InValue<'_> {
    /// `o`, an occurrence of `row`, lies in the value — placement's rule:
    /// one of the text nodes of its tokens, of those inside `range` when the
    /// entry is an entity `[start, end]`, lies in an entity with the value;
    /// for no value, none of them lies in an entity with any.
    fn holds(&self, row: &Row, o: &Occurrence, range: Option<(i64, i64)>) -> bool {
        let at: Vec<i64> = row.tokens[o.first..=o.last]
            .iter()
            .flatten()
            .map(|s| s.doc_order)
            .filter(|d| range.is_none_or(|(start, end)| (start..=end).contains(d)))
            .collect();
        let mut values = Vec::new();
        self.dimension.values_over(row.file, &at, &mut values);
        match self.value {
            Some(value) => values.contains(&value),
            None => values.is_empty(),
        }
    }
}

/// One span of a token: a range of a text node's stored `text_value`, in
/// Unicode scalar values.
#[derive(Debug, Clone, Copy)]
pub(super) struct Span {
    pub(super) node: i64,
    doc_order: i64,
    pub(super) start: usize,
    pub(super) end: usize,
}

/// A `search_segments` row as snippets read it.
pub(super) struct Row {
    view: i64,
    file: i64,
    segment_seq: i64,
    /// The stored unit of the row's last character.
    last_unit: i64,
    readings: Vec<ReadingLabel>,
    /// Per token of the sequence of the form searched, its spans; the
    /// positions of an occurrence index it. Normalized search reads the
    /// normalized sequence followed, where the two differ, by the source
    /// sequence (`split` is where it starts).
    pub(super) tokens: Vec<Vec<Span>>,
    split: Option<usize>,
}

impl Row {
    /// The token sequence the token at `at` belongs to: a normalized search
    /// reads the normalized sequence first.
    pub(super) fn token_sequence(&self, form: Form, at: usize) -> TokenSequence {
        if form == Form::Normalized && self.split.is_none_or(|split| at < split) {
            TokenSequence::Normalised
        } else {
            TokenSequence::Source
        }
    }

    /// The positions of the sequence the token at `at` belongs to, as a
    /// range.
    fn sequence(&self, at: usize) -> std::ops::Range<usize> {
        sequence_of(self.split, self.tokens.len(), at)
    }
}

impl Scope<'_> {
    /// The scope keeps `o`, an occurrence of `row` in a view whose units
    /// `routes` show.
    pub(super) fn keeps(&self, row: &Row, o: &Occurrence, routes: &Routes) -> bool {
        let at = || row.tokens[o.first..=o.last].iter().flatten().map(|s| s.doc_order);
        let in_unit = |unit: i64| {
            routes.holds(o.unit, unit)
                || (routes.holds(row.last_unit, unit) && ends_row(o.last, row.sequence(o.last).end))
        };
        let in_window = |window: Option<i64>| window.is_none_or(in_unit);
        let within = match self.extent {
            Extent::Unit(unit) => in_unit(unit),
            Extent::Entity { start, end, window } => at().any(|d| (start..=end).contains(&d)) && in_window(window),
            Extent::Outside { entities, window } => {
                !entities.is_some_and(|r| at().any(|d| r.covers(d))) && in_window(window)
            }
        };
        let range = match self.extent {
            Extent::Entity { start, end, .. } => Some((start, end)),
            Extent::Unit(_) | Extent::Outside { .. } => None,
        };
        within && self.in_value.is_none_or(|v| v.holds(row, o, range))
    }

    /// The link to the first of `places` (in display order) that lies in a
    /// unit. A unit's entry, and an entry listed for a window, links into
    /// that unit, whichever unit the place's row starts in; any other entry
    /// into the (first) unit of the row's first token.
    fn target<'o>(&self, routes: &Routes, places: impl IntoIterator<Item = &'o Occurrence>) -> Option<LinkTarget> {
        places.into_iter().find_map(|o| {
            let unit = match self.extent {
                Extent::Unit(unit)
                | Extent::Entity { window: Some(unit), .. }
                | Extent::Outside { window: Some(unit), .. } => unit,
                Extent::Entity { window: None, .. } | Extent::Outside { window: None, .. } => {
                    *routes.units(&o.unit).first()?
                }
            };
            routes.route(unit).map(|route| LinkTarget { occurrence: o.id(), route })
        })
    }
}

/// A matched row with the index of the query word it matches.
type WordRow<'r> = (usize, &'r MatchedRow);

/// The rows of one entry, per query word in row order. Each row ticks
/// `clock`: an entry can hold most of a view's rows.
fn per_word<'r>(
    words: usize,
    found: impl Iterator<Item = WordRow<'r>>,
    clock: &mut Clock,
) -> Result<Vec<Vec<&'r MatchedRow>>, Stop> {
    let mut rows: Vec<WordRow<'r>> = Vec::new();
    for row in found {
        clock.tick()?;
        rows.push(row);
    }
    rows.sort_unstable_by_key(|&(word, r)| (word, r.row_id));
    let mut matched = vec![Vec::new(); words];
    for (word, r) in rows {
        matched[word].push(r);
    }
    Ok(matched)
}

/// A view's matched rows by the unit they count in, so that the rows of an
/// entry of the unit listing are found without scanning the view's rows.
pub(super) struct UnitRows<'r> {
    words: usize,
    by_unit: HashMap<i64, Vec<WordRow<'r>>>,
}

impl<'r> UnitRows<'r> {
    pub(super) fn new(words: &'r [WordMatch], view: ViewId, routes: &Routes, clock: &mut Clock) -> Result<Self, Stop> {
        let mut by_unit: HashMap<i64, Vec<WordRow<'r>>> = HashMap::new();
        for (i, w) in words.iter().enumerate() {
            for r in w.rows.iter().filter(|r| r.view_id == view) {
                clock.tick()?;
                let first = routes.units(&r.unit);
                for &u in first {
                    by_unit.entry(u).or_default().push((i, r));
                }
                if r.crosses() {
                    for &u in routes.units(&r.last_unit) {
                        if first.binary_search(&u).is_err() {
                            by_unit.entry(u).or_default().push((i, r));
                        }
                    }
                }
            }
        }
        Ok(Self { words: words.len(), by_unit })
    }

    /// Per query word, the rows counted in `unit`, in row order.
    pub(super) fn of(&self, unit: i64, clock: &mut Clock) -> Result<Vec<Vec<&'r MatchedRow>>, Stop> {
        per_word(self.words, self.by_unit.get(&unit).into_iter().flatten().copied(), clock)
    }
}

/// One file's matched rows by `doc_first`, with the running maximum of
/// their `doc_last`.
#[derive(Default)]
struct FileRows<'r> {
    rows: Vec<WordRow<'r>>,
    reach: Vec<i64>,
}

/// A view's matched rows by segment and by the `doc_order` range they cover,
/// so that the rows of an entry of a configured set are found without
/// scanning the view's rows.
pub(super) struct SetRows<'r> {
    words: usize,
    by_segment: HashMap<(i64, i64), Vec<WordRow<'r>>>,
    by_file: HashMap<i64, FileRows<'r>>,
}

impl<'r> SetRows<'r> {
    pub(super) fn new(words: &'r [WordMatch], view: ViewId, clock: &mut Clock) -> Result<Self, Stop> {
        let mut by_segment: HashMap<(i64, i64), Vec<WordRow<'r>>> = HashMap::new();
        let mut by_file: HashMap<i64, FileRows<'r>> = HashMap::new();
        for (i, w) in words.iter().enumerate() {
            for r in w.rows.iter().filter(|r| r.view_id == view) {
                clock.tick()?;
                by_segment.entry((r.file_id.0, r.segment_seq)).or_default().push((i, r));
                by_file.entry(r.file_id.0).or_default().rows.push((i, r));
            }
        }
        for file in by_file.values_mut() {
            file.rows.sort_unstable_by_key(|&(word, r)| (r.doc_first, r.row_id, word));
            let mut reach = i64::MIN;
            file.reach = file
                .rows
                .iter()
                .map(|(_, r)| {
                    reach = reach.max(r.doc_last);
                    reach
                })
                .collect();
        }
        Ok(Self { words: words.len(), by_segment, by_file })
    }

    /// Per query word, the rows of the segment `(file, segment_seq)`, in row
    /// order.
    pub(super) fn of_segment(&self, segment: (i64, i64), clock: &mut Clock) -> Result<Vec<Vec<&'r MatchedRow>>, Stop> {
        per_word(self.words, self.by_segment.get(&segment).into_iter().flatten().copied(), clock)
    }

    /// Per query word, the rows of `file` whose text nodes reach into
    /// `[start, end]` (in `doc_order`), in row order.
    pub(super) fn of_entity(
        &self,
        file: i64,
        start: i64,
        end: i64,
        clock: &mut Clock,
    ) -> Result<Vec<Vec<&'r MatchedRow>>, Stop> {
        let Some(f) = self.by_file.get(&file) else {
            return per_word(self.words, std::iter::empty(), clock);
        };
        let upto = f.rows.partition_point(|(_, r)| r.doc_first <= end);
        // `reach` never decreases: no row before `from` ends at `start`.
        let from = f.reach[..upto].partition_point(|&last| last < start);
        // A row reaching far forward keeps `from` low: every row between
        // is visited, so each visit ticks.
        let mut inside = Vec::new();
        for &(word, r) in &f.rows[from..upto] {
            clock.tick()?;
            if r.doc_last >= start {
                inside.push((word, r));
            }
        }
        per_word(self.words, inside.into_iter(), clock)
    }
}

/// Builds the snippets of the entries a listing shows for the matched
/// `words`; caches the rows it read and loads the text rules on first use.
pub(super) struct Snippets<'c> {
    conn: &'c Connection,
    form: Form,
    words: &'c [WordMatch],
    text: Option<TextRules>,
    rows: HashMap<i64, Row>,
    /// Per view id, each file's `sort_index`.
    file_orders: HashMap<i64, HashMap<i64, i64>>,
}

/// A window of one row and the places marked in it, in display order.
struct Part<'a> {
    row: &'a Row,
    window: Window,
    places: Vec<Occurrence>,
}

/// A place of a snippet: its rank (0 is the best) and its position in
/// display order.
struct Ranked {
    rank: usize,
    key: DisplayKey,
    place: Occurrence,
}

impl<'c> Snippets<'c> {
    pub(super) fn new(conn: &'c Connection, form: Form, words: &'c [WordMatch]) -> Self {
        Self {
            conn,
            form,
            words,
            text: None,
            rows: HashMap::new(),
            file_orders: HashMap::new(),
        }
    }

    /// The snippet of an entry whose rows are `matched`, its readings and
    /// its link target, of the occurrences `scope` keeps.
    /// Which places it shows and how: `docs/src/datei/search-index.md`
    /// ("Snippets"). `line_break` is shown at a non-joining line break.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn snippet_entry(
        &mut self,
        matched: &[Vec<&MatchedRow>],
        scope: &Scope<'_>,
        cut: Cut,
        line_break: &str,
        routes: &Routes,
        clock: &mut Clock,
    ) -> Result<Hits, Stop> {
        if self.text.is_none() {
            self.text = Some(IrDb::get_text_rules_in_conn(self.conn)?);
        }
        let words = self.words;
        let mut found = Vec::with_capacity(words.len());
        for (w, rows) in words.iter().zip(matched) {
            let ids: Vec<i64> = rows.iter().map(|r| r.row_id).collect();
            found.push(self.found(w, &ids, scope, routes, clock)?);
        }
        let ranked = choose(found);
        if ranked.is_empty() {
            return Ok(Hits { snippet: None, readings: Vec::new(), target: None });
        }
        self.snippet(ranked, cut, scope, line_break, routes, clock)
    }

    /// The link of an entry whose rows are `matched` and whose snippets are
    /// off: its first hit in display order, of those `scope` keeps.
    pub(super) fn first_hit(
        &mut self,
        matched: &[Vec<&MatchedRow>],
        scope: &Scope<'_>,
        routes: &Routes,
        clock: &mut Clock,
    ) -> Result<Option<LinkTarget>, Stop> {
        let words = self.words;
        let mut first: Option<(DisplayKey, Occurrence)> = None;
        for (w, rows) in words.iter().zip(matched) {
            let mut ordered = Vec::with_capacity(rows.len());
            for r in rows {
                clock.tick()?;
                ordered.push((self.file_position(r.view_id.0, r.file_id.0)?, r.row_id));
            }
            ordered.sort_unstable();
            let ids: Vec<i64> = ordered.into_iter().map(|(_, id)| id).collect();
            for o in self.found(w, &ids, scope, routes, clock)? {
                let key = self.display_key(&o)?;
                if first.as_ref().is_none_or(|(k, _)| key < *k) {
                    first = Some((key, o));
                }
            }
        }
        Ok(first.and_then(|(_, o)| scope.target(routes, [&o])))
    }

    /// The occurrences of `w` in the rows `ids` that `scope` keeps, in the
    /// order of the rows and then of the tokens, read batch by batch until
    /// [`PLACES_PER_SNIPPET`] of them are not approximate.
    fn found(
        &mut self,
        w: &WordMatch,
        ids: &[i64],
        scope: &Scope<'_>,
        routes: &Routes,
        clock: &mut Clock,
    ) -> Result<Vec<Occurrence>, Stop> {
        let mut out = Vec::new();
        let mut not_approximate = 0;
        for batch in ids.chunks(ROWS_PER_BATCH) {
            if not_approximate >= PLACES_PER_SNIPPET {
                break;
            }
            clock.check()?;
            self.load(batch, clock)?;
            for o in occurrences(self.conn, self.form, &w.terms, batch)? {
                clock.tick()?;
                let row = &self.rows[&o.row_id];
                if w.keeps(&o) && scope.keeps(row, &o, routes) {
                    not_approximate += usize::from(o.kind != MatchKind::Approximate);
                    out.push(o);
                }
            }
        }
        Ok(out)
    }

    /// Reads the rows of the first batch of each entry's rows per word (the
    /// ones [`Self::snippet_entry`] reads first) in a few statements.
    pub(super) fn preload<'a, 'b: 'a>(
        &mut self,
        entries: impl IntoIterator<Item = &'a Vec<Vec<&'b MatchedRow>>>,
        clock: &mut Clock,
    ) -> Result<(), Stop> {
        let ids: Vec<i64> = entries
            .into_iter()
            .flatten()
            .flat_map(|rows| rows.iter().take(ROWS_PER_BATCH))
            .map(|r| r.row_id)
            .collect();
        for chunk in ids.chunks(ROWS_PER_READ) {
            clock.check()?;
            self.load(chunk, clock)?;
        }
        Ok(())
    }

    /// Reads the rows of `ids` not read yet.
    fn load(&mut self, ids: &[i64], clock: &mut Clock) -> Result<(), Stop> {
        load_rows(self.conn, self.form, ids, &mut self.rows, clock)
    }

    /// `file`'s `sort_index` in `view`; a file bound to no `tei` file comes
    /// last.
    fn file_position(&mut self, view: i64, file: i64) -> Result<i64, Stop> {
        let order = match self.file_orders.entry(view) {
            Entry::Occupied(e) => e.into_mut(),
            Entry::Vacant(e) => e.insert(file_order(self.conn, ViewId(view))?),
        };
        Ok(order.get(&file).copied().unwrap_or(i64::MAX))
    }

    /// Where `o` stands in display order.
    fn display_key(&mut self, o: &Occurrence) -> Result<DisplayKey, Stop> {
        let file = self.file_position(o.view_id.0, o.file_id.0)?;
        Ok((file, o.row_id, o.first, o.last))
    }

    /// The snippet of the `ranked` places (best first), the readings they
    /// lie in and the link. A context snippet that shows more than
    /// [`SNIPPET_CHARS`] characters drops its lowest-ranked place and is
    /// built again, until one place is left, which stays whole.
    fn snippet(
        &mut self,
        ranked: Vec<Occurrence>,
        cut: Cut,
        scope: &Scope<'_>,
        line_break: &str,
        routes: &Routes,
        clock: &mut Clock,
    ) -> Result<Hits, Stop> {
        let mut places = Vec::with_capacity(ranked.len());
        for (rank, place) in ranked.into_iter().enumerate() {
            places.push(Ranked { rank, key: self.display_key(&place)?, place });
        }
        places.sort_by_key(|p| p.key);
        let hits = |(snippet, readings): (Snippet, Vec<ReadingLabel>), parts: &[Part<'_>]| Hits {
            snippet: Some(snippet),
            readings,
            target: scope.target(routes, parts.iter().flat_map(|p| &p.places)),
        };
        let context = match cut {
            Cut::Context(n) => n,
            Cut::Element { start, end, max_chars } => {
                if let Some(part) = self.element_part(&places[0].place, start, end, scope.in_value, clock)? {
                    let parts = [part];
                    let shown = self.render(&parts, line_break, clock)?;
                    if shown.0.text.chars().count() <= max_chars {
                        return Ok(hits(shown, &parts));
                    }
                }
                crate::ir::search_result_sets::DEFAULT_CONTEXT_TOKENS as usize
            }
        };
        loop {
            let shown_places: Vec<&Occurrence> = places.iter().map(|p| &p.place).collect();
            let parts = self.context_parts(&shown_places, context);
            let shown = self.render(&parts, line_break, clock)?;
            if places.len() == 1 || shown.0.text.chars().count() <= SNIPPET_CHARS {
                return Ok(hits(shown, &parts));
            }
            let worst = (0..places.len()).max_by_key(|&i| places[i].rank).expect("a place");
            places.remove(worst);
        }
    }

    /// The windows of `places` (in display order) with `context` tokens
    /// around each: places of one row whose windows overlap, touch or are
    /// at most [`MERGE_TOKENS`] tokens apart share one.
    fn context_parts(&self, places: &[&Occurrence], context: usize) -> Vec<Part<'_>> {
        struct Reach<'a> {
            row: &'a Row,
            first: usize,
            last: usize,
            places: Vec<Occurrence>,
            sequence: std::ops::Range<usize>,
        }
        let mut reaches: Vec<Reach<'_>> = Vec::new();
        for &o in places {
            let row = &self.rows[&o.row_id];
            let sequence = row.sequence(o.first);
            let first = o.first.saturating_sub(context).max(sequence.start);
            let last = (o.last + context).min(sequence.end - 1);
            // Display order keeps a row's places together: only the last
            // reach can share a window.
            match reaches.last_mut() {
                Some(r)
                    if r.places[0].row_id == o.row_id
                        && r.sequence == sequence
                        && first <= r.last + 1 + MERGE_TOKENS =>
                {
                    r.last = r.last.max(last);
                    r.places.push(o.clone());
                }
                _ => reaches.push(Reach { row, first, last, places: vec![o.clone()], sequence }),
            }
        }
        reaches
            .into_iter()
            .map(|r| Part {
                row: r.row,
                window: Window {
                    tokens: (r.first..=r.last).map(|k| (k, r.row.tokens[k].clone())).collect(),
                    cut_before: r.first > r.sequence.start,
                    cut_after: r.last + 1 < r.sequence.end,
                },
                places: r.places,
            })
            .collect()
    }

    /// The entity `[start, end]` as one window of the row of `first`, the
    /// display-first place, with every hit of every word inside it that
    /// lies in `in_value`, `first` before the others; `None` unless the
    /// entity holds every character of `first` and lies in the row's string
    /// alone.
    fn element_part(
        &self,
        first: &Occurrence,
        start: i64,
        end: i64,
        in_value: Option<InValue<'_>>,
        clock: &mut Clock,
    ) -> Result<Option<Part<'_>>, Stop> {
        let row = &self.rows[&first.row_id];
        if !lies_in(row, first, start, end) || !self.in_one_segment(row, start, end)? {
            return Ok(None);
        }
        let inside = |s: &Span| (start..=end).contains(&s.doc_order);
        let sequence = row.sequence(first.first);
        let tokens = row
            .tokens
            .iter()
            .enumerate()
            .filter(|(k, _)| sequence.contains(k))
            .filter_map(|(k, spans)| {
                let kept: Vec<Span> = spans.iter().copied().filter(inside).collect();
                (!kept.is_empty()).then_some((k, kept))
            })
            .collect();
        let mut hits = Vec::new();
        for w in self.words {
            clock.check()?;
            for o in occurrences(self.conn, self.form, &w.terms, &[first.row_id])? {
                clock.tick()?;
                if w.keeps(&o)
                    && sequence.contains(&o.first)
                    && lies_in(row, &o, start, end)
                    && in_value.is_none_or(|v| v.holds(row, &o, Some((start, end))))
                {
                    hits.push(o);
                }
            }
        }
        hits.sort_by_key(|o| (o.id() != first.id(), o.first, o.last));
        Ok(Some(Part {
            row,
            window: Window { tokens, cut_before: false, cut_after: false },
            places: hits,
        }))
    }

    /// No other segment of `row`'s file has text in `[start, end]`.
    /// Segments follow document order, so only the neighbours can.
    fn in_one_segment(&self, row: &Row, start: i64, end: i64) -> Result<bool, Stop> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT s.segment_seq, MIN(r.doc_first), MAX(r.doc_last) \
             FROM search_segments s JOIN search_rows r ON r.id = s.id \
             WHERE s.view_id = ?1 AND s.file_id = ?2 AND s.segment_seq IN (?3 - 1, ?3 + 1) \
             GROUP BY s.segment_seq",
        )?;
        let mut found = stmt.query(rusqlite::params![row.view, row.file, row.segment_seq])?;
        while let Some(r) = found.next()? {
            let (seq, first, last): (i64, i64, i64) = (r.get(0)?, r.get(1)?, r.get(2)?);
            let reaches = if seq < row.segment_seq {
                last >= start
            } else {
                first <= end
            };
            if reaches {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Writes `parts` as text, joined by `…`, marks the tokens of their
    /// places and reads the places' readings and the language of the first
    /// part's first place.
    fn render(
        &self,
        parts: &[Part<'_>],
        line_break: &str,
        clock: &mut Clock,
    ) -> Result<(Snippet, Vec<ReadingLabel>), Stop> {
        let text_rules = self.text.as_ref().expect("loaded by snippet_entry");
        let mut text = Collapsed::new(usize::MAX);
        let mut marks = Vec::new();
        let mut readings: Vec<ReadingLabel> = Vec::new();
        let mut lang = None;
        for (i, part) in parts.iter().enumerate() {
            let (row, window) = (part.row, &part.window);
            // A window lies in one sequence: the text it shows is that sequence's.
            let sequence = row.token_sequence(self.form, window.tokens[0].0);
            let tree = Tree::load(self.conn, text_rules, &row.readings, sequence, row.file, window, clock)?;
            // The separator before the part: between two parts, and at the
            // start where the window cuts the string.
            if i > 0 || window.cut_before {
                text.space();
                text.push(ELLIPSIS);
                text.space();
            }
            write_window(&tree, row, window, &part.places, line_break, &mut text, &mut marks);
            for o in &part.places {
                for label in tree.readings(row, o) {
                    if !readings.contains(&label) {
                        readings.push(label);
                    }
                }
            }
            if i == 0 {
                lang = tree.lang(row, &part.places[0]);
            }
        }
        if parts.last().is_some_and(|p| p.window.cut_after) {
            text.space();
            text.push(ELLIPSIS);
        }
        marks.sort_by_key(|m| (m.start, m.end));
        Ok((Snippet { text: text.into_text(), marks, lang }, readings))
    }
}

/// Writes the tokens of `window` into `text`, with the punctuation before
/// its first and after its last token where it does not cut the string, and
/// marks each token a place of `places` covers: approximate when every
/// place covering it is. The whole window is the text of the sequence it
/// lies in: an element's attribute value stands where the sequence holds the
/// value in place of the content ([`Tree::shown`]), written once, and a
/// covered token inside the element marks the word of the value it is, or
/// the whole value where the words cannot be told; any other text is the
/// source characters. A span of a text node already written in the
/// window is not written again; a token over it marks the text written.
fn write_window(
    tree: &Tree<'_>,
    row: &Row,
    window: &Window,
    places: &[Occurrence],
    line_break: &str,
    text: &mut Collapsed,
    marks: &mut Vec<Mark>,
) {
    if !window.cut_before {
        let first = window.tokens[0].1[0];
        if tree.is_content(first.node) {
            text.push(&slice(&tree.texts[&first.node].1, 0, first.start));
        }
    }
    // The characters each written value took, by the element it stands in for.
    let mut values: HashMap<i64, (usize, usize)> = HashMap::new();
    // The characters each span of source text took, by text node.
    let mut written = Written::new();
    // Where `s` was written: inside the characters of a span written before, at its place there
    // when the characters were written as they are, else as the whole of that span.
    let written_before = |written: &Written, s: &Span| {
        written
            .get(&s.node)
            .and_then(|w| w.iter().find(|(w, _)| w.start <= s.start && s.end <= w.end))
            .map(|&(w, (start, end))| {
                if end - start == w.end - w.start {
                    (start + s.start - w.start, start + s.end - w.start)
                } else {
                    (start, end)
                }
            })
    };
    let mut previous: Option<Span> = None;
    for (k, spans) in &window.tokens {
        let covers = |o: &&Occurrence| (o.first..=o.last).contains(k);
        let covered = places.iter().any(|o| covers(&o));
        let shown_as: Vec<Shown<'_>> = spans.iter().map(|s| tree.shown(s.node)).collect();
        let writes = spans.iter().zip(&shown_as).any(|(s, shown)| match shown {
            Shown::Source => written_before(&written, s).is_none(),
            Shown::Value(element, value) => !values.contains_key(element) && !value.is_empty(),
        });
        if let (Some(a), true) = (previous, writes) {
            text.push(&tree.gap(a, spans[0], line_break));
        }
        let mut shown: Vec<(usize, usize)> = Vec::new();
        for (s, shown_as) in spans.iter().zip(&shown_as) {
            match *shown_as {
                Shown::Source => {
                    let range = written_before(&written, s).unwrap_or_else(|| {
                        let at = text.at();
                        text.push(&slice(&tree.texts[&s.node].1, s.start, s.end));
                        let range = (at, text.chars());
                        written.entry(s.node).or_default().push((*s, range));
                        range
                    });
                    shown.push(range);
                }
                Shown::Value(element, value) => {
                    let range = *values.entry(element).or_insert_with(|| {
                        let at = text.at();
                        text.push(value);
                        (at, text.chars())
                    });
                    shown.push(range);
                }
            }
        }
        if covered {
            let whole = shown
                .iter()
                .filter(|(start, end)| start < end)
                .copied()
                .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)));
            // A token of a value is one of its words.
            let word = match (shown_as.first(), whole) {
                (Some(&Shown::Value(_, value)), Some(written)) => word_of(row, *k, spans, value, written),
                _ => None,
            };
            let range = word.or(whole);
            let approximate = places.iter().filter(covers).all(|o| o.kind == MatchKind::Approximate);
            if let Some((start, end)) = range {
                match marks.iter_mut().find(|m| (m.start, m.end) == (start, end)) {
                    Some(m) => m.approximate &= approximate,
                    None => marks.push(Mark { start, end, approximate }),
                }
            }
        }
        previous = spans.last().copied();
    }
    if !window.cut_after {
        if let Some(a) = previous {
            if tree.is_content(a.node) {
                text.push(&slice(&tree.texts[&a.node].1, a.end, usize::MAX));
            }
        }
    }
}

/// The characters of the word of `value` that token `k` of `row`, over `spans`, stands for, given
/// `value` was written at `written`. The tokens of a value share its spans; the word is told only
/// where `value` was written as it is and has as many words as the value has tokens.
fn word_of(row: &Row, k: usize, spans: &[Span], value: &str, written: (usize, usize)) -> Option<(usize, usize)> {
    if written.1 - written.0 != value.chars().count() {
        return None;
    }
    let sequence = row.sequence(k);
    let same = |p: usize| {
        let other = &row.tokens[p];
        other.len() == spans.len()
            && other
                .iter()
                .zip(spans)
                .all(|(a, b)| (a.node, a.start, a.end) == (b.node, b.start, b.end))
    };
    let first = (sequence.start..k).rev().take_while(|&p| same(p)).last().unwrap_or(k);
    let last = (k + 1..sequence.end).take_while(|&p| same(p)).last().unwrap_or(k);
    let mut words: Vec<(usize, usize)> = Vec::new();
    let mut start = None;
    let mut chars = 0;
    for (at, c) in value.chars().enumerate() {
        chars = at + 1;
        match (c.is_whitespace(), start) {
            (false, None) => start = Some(at),
            (true, Some(from)) => {
                words.push((from, at));
                start = None;
            }
            _ => {}
        }
    }
    words.extend(start.map(|from| (from, chars)));
    if words.len() != last - first + 1 {
        return None;
    }
    let (from, to) = words[k - first];
    Some((written.0 + from, written.0 + to))
}

/// The spans of source text written into a snippet, by text node, with the characters each took.
type Written = HashMap<i64, Vec<(Span, (usize, usize))>>;

/// What a span of a token shows.
enum Shown<'t> {
    /// The source characters of the span.
    Source,
    /// A value in place of the characters of the element with this id.
    Value(i64, &'t str),
}

/// Every character of `o` lies in the entity `[start, end]`.
fn lies_in(row: &Row, o: &Occurrence, start: i64, end: i64) -> bool {
    row.tokens[o.first..=o.last]
        .iter()
        .flatten()
        .all(|s| (start..=end).contains(&s.doc_order))
}

/// A place's position in display order: its file's `sort_index`, its row,
/// its first and last token.
type DisplayKey = (i64, i64, usize, usize);

/// Reads the rows of `ids` that `rows` lacks into it, with the spans of the
/// token sequence `form` compares.
pub(super) fn load_rows(
    conn: &Connection,
    form: Form,
    ids: &[i64],
    rows: &mut HashMap<i64, Row>,
    clock: &mut Clock,
) -> Result<(), Stop> {
    let missing: Vec<i64> = ids.iter().copied().filter(|id| !rows.contains_key(id)).collect();
    if missing.is_empty() {
        return Ok(());
    }
    let norm_spans = match form {
        Form::Diplomatic => "NULL",
        Form::Normalized => "s.norm_spans",
    };
    let mut stmt = conn.prepare_cached(&format!(
        "SELECT s.id, s.view_id, s.file_id, s.segment_seq, r.last_unit, s.readings, s.spans, {norm_spans} \
         FROM search_segments s JOIN search_rows r ON r.id = s.id \
         WHERE s.id IN (SELECT value FROM json_each(?1))"
    ))?;
    let ids = serde_json::to_string(&missing).expect("integers serialize");
    let mut found = stmt.query([ids])?;
    while let Some(r) = found.next()? {
        clock.tick()?;
        let mut tokens = Vec::new();
        let mut split = None;
        if let Some(norm_spans) = r.get::<_, Option<Vec<u8>>>(7)? {
            tokens = decode_spans(&norm_spans);
            split = Some(tokens.len());
        }
        tokens.extend(decode_spans(&r.get::<_, Vec<u8>>(6)?));
        rows.insert(
            r.get(0)?,
            Row {
                view: r.get(1)?,
                file: r.get(2)?,
                segment_seq: r.get(3)?,
                last_unit: r.get(4)?,
                readings: parse_readings(&r.get::<_, String>(5)?),
                tokens,
                split,
            },
        );
    }
    Ok(())
}

/// Each word's first occurrence before any word's second, and so on; within
/// one round those not approximate first, then in document order: the
/// places of a snippet, best first. An occurrence shown for one word is not
/// shown again.
fn choose(found: Vec<Vec<Occurrence>>) -> Vec<Occurrence> {
    let order = |o: &Occurrence| (o.kind == MatchKind::Approximate, o.row_id, o.first, o.last);
    let mut queues: Vec<VecDeque<Occurrence>> = found
        .into_iter()
        .map(|mut f| {
            f.sort_by_key(|o| o.kind == MatchKind::Approximate);
            f.into()
        })
        .collect();
    let mut shown = HashSet::new();
    let mut out = Vec::new();
    while out.len() < PLACES_PER_SNIPPET {
        let mut round = Vec::new();
        for q in &mut queues {
            while let Some(o) = q.pop_front() {
                if shown.insert((o.row_id, o.first, o.last)) {
                    round.push(o);
                    break;
                }
            }
        }
        if round.is_empty() {
            break;
        }
        round.sort_by_key(order);
        let room = PLACES_PER_SNIPPET - out.len();
        out.extend(round.into_iter().take(room));
    }
    out
}

/// The tokens a snippet shows, each with the spans it shows.
struct Window {
    tokens: Vec<(usize, Vec<Span>)>,
    /// `…` before the first token: the string goes on before it.
    cut_before: bool,
    /// `…` after the last token.
    cut_after: bool,
}

/// An element of [`Tree`].
struct Element<'p> {
    parent: Option<i64>,
    name: String,
    doc_order: i64,
    subtree_end: i64,
    /// The gap before its start tag is a word boundary.
    ws_before: bool,
    /// The gap before its end tag is a word boundary.
    ws_trailing: bool,
    attrs: Vec<(String, String)>,
    /// The names of its element children; read only for an element that hosts or names a place.
    children: Vec<String>,
    role: NodeRole<'p>,
}

/// A node between a snippet's first and last text node.
enum Between {
    Element(i64),
    /// `gap`: the gap before it is a word boundary.
    Text {
        parent: i64,
        text: String,
        gap: bool,
    },
}

/// The attributes of the elements `ids`, by element id, in the order stored; an element without
/// one is absent.
pub(super) fn read_attributes(
    conn: &Connection,
    ids: &[i64],
    clock: &mut Clock,
) -> Result<HashMap<i64, Vec<(String, String)>>, Stop> {
    let mut found: HashMap<i64, Vec<(String, String)>> = HashMap::new();
    let mut stmt = conn.prepare_cached(
        "SELECT node_id, name, value FROM attributes \
         WHERE node_id IN (SELECT value FROM json_each(?1))",
    )?;
    let ids = serde_json::to_string(ids).expect("integers serialize");
    let mut rows = stmt.query([ids])?;
    while let Some(r) = rows.next()? {
        clock.tick()?;
        found.entry(r.get(0)?).or_default().push((r.get(1)?, r.get(2)?));
    }
    Ok(found)
}

/// The names of the element children of the elements `ids`, by element id; an element without
/// one is absent.
pub(super) fn read_children(
    conn: &Connection,
    ids: &[i64],
    clock: &mut Clock,
) -> Result<HashMap<i64, Vec<String>>, Stop> {
    let mut found: HashMap<i64, Vec<String>> = HashMap::new();
    let mut stmt = conn.prepare_cached(
        "SELECT parent_id, element_name FROM nodes \
         WHERE parent_id IN (SELECT value FROM json_each(?1)) AND element_name IS NOT NULL",
    )?;
    let ids = serde_json::to_string(ids).expect("integers serialize");
    let mut rows = stmt.query([ids])?;
    while let Some(r) = rows.next()? {
        clock.tick()?;
        found.entry(r.get(0)?).or_default().push(r.get(1)?);
    }
    Ok(found)
}

/// The IR around a snippet: its text nodes (parent, `text_value`), the
/// elements above its first text node and the nodes between its first and
/// last text node, with every ancestor of each of them; read in the string
/// whose `readings` are given.
struct Tree<'a> {
    text: &'a TextRules,
    /// The token sequence the string is read in.
    sequence: TokenSequence,
    readings: &'a [ReadingLabel],
    texts: HashMap<i64, (i64, String, bool)>,
    elements: HashMap<i64, Element<'a>>,
    /// Per element, what the sequence holds of the text inside it.
    reads: HashMap<i64, Reads>,
    /// The nodes between the first and the last text node, by `doc_order`.
    between: Vec<(i64, Between)>,
}

impl<'a> Tree<'a> {
    #[allow(clippy::too_many_arguments)]
    fn load(
        conn: &Connection,
        text: &'a TextRules,
        readings: &'a [ReadingLabel],
        sequence: TokenSequence,
        file: i64,
        window: &Window,
        clock: &mut Clock,
    ) -> Result<Self, Stop> {
        let spans = || window.tokens.iter().flat_map(|(_, s)| s);
        let mut nodes: Vec<i64> = spans().map(|s| s.node).collect();
        nodes.sort_unstable();
        nodes.dedup();
        let first = spans().min_by_key(|s| s.doc_order).expect("a token has a span");
        let last = spans().max_by_key(|s| s.doc_order).expect("a token has a span");

        let mut texts = HashMap::with_capacity(nodes.len());
        let mut stmt = conn.prepare_cached(
            "SELECT id, parent_id, text_value, ws_before FROM nodes \
             WHERE id IN (SELECT value FROM json_each(?1))",
        )?;
        let ids = serde_json::to_string(&nodes).expect("integers serialize");
        let mut rows = stmt.query([ids])?;
        while let Some(r) = rows.next()? {
            clock.tick()?;
            let text: Option<String> = r.get(2)?;
            let gap = crate::ir::types::get_gap(r, 3)?.is_boundary();
            texts.insert(r.get(0)?, (r.get(1)?, text.unwrap_or_default(), gap));
        }

        let mut elements = HashMap::new();
        let element = |r: &rusqlite::Row<'_>| -> rusqlite::Result<Element<'a>> {
            Ok(Element {
                parent: r.get(1)?,
                doc_order: r.get(2)?,
                subtree_end: r.get(3)?,
                name: r.get(4)?,
                ws_before: crate::ir::types::get_gap(r, 6)?.is_boundary(),
                ws_trailing: crate::ir::types::get_gap(r, 7)?.is_boundary(),
                attrs: Vec::new(),
                children: Vec::new(),
                role: NodeRole::PLAIN,
            })
        };
        let mut stmt = conn.prepare_cached(
            "WITH RECURSIVE up(id) AS ( \
               SELECT ?1 UNION ALL \
               SELECT n.parent_id FROM nodes n JOIN up ON n.id = up.id \
               WHERE n.parent_id IS NOT NULL) \
             SELECT n.id, n.parent_id, n.doc_order, n.subtree_end, n.element_name, \
               NULL, n.ws_before, n.ws_trailing \
             FROM up JOIN nodes n ON n.id = up.id WHERE n.element_name IS NOT NULL",
        )?;
        let mut rows = stmt.query([first.node])?;
        while let Some(r) = rows.next()? {
            clock.tick()?;
            elements.insert(r.get(0)?, element(r)?);
        }
        let mut between = Vec::new();
        if nodes.len() > 1 {
            let mut stmt = conn.prepare_cached(
                "SELECT id, parent_id, doc_order, subtree_end, element_name, text_value, \
                   ws_before, ws_trailing \
                 FROM nodes INDEXED BY idx_nodes_source_doc_order \
                 WHERE source_file_id = ?1 AND doc_order > ?2 AND doc_order < ?3 \
                 ORDER BY doc_order",
            )?;
            let mut rows = stmt.query([file, first.doc_order, last.doc_order])?;
            while let Some(r) = rows.next()? {
                clock.tick()?;
                let (id, doc_order): (i64, i64) = (r.get(0)?, r.get(2)?);
                let node = if r.get::<_, Option<String>>(4)?.is_some() {
                    elements.insert(id, element(r)?);
                    Between::Element(id)
                } else {
                    Between::Text {
                        parent: r.get(1)?,
                        text: r.get::<_, Option<String>>(5)?.unwrap_or_default(),
                        gap: crate::ir::types::get_gap(r, 6)?.is_boundary(),
                    }
                };
                between.push((doc_order, node));
            }
        }

        let ids: Vec<i64> = elements.keys().copied().collect();
        for (id, attrs) in read_attributes(conn, &ids, clock)? {
            elements.get_mut(&id).expect("queried").attrs = attrs;
        }

        let hosting: Vec<i64> = elements
            .iter()
            .filter(|(_, e)| text.hosts(&e.name))
            .map(|(&id, _)| id)
            .collect();
        for (id, children) in read_children(conn, &hosting, clock)? {
            elements.get_mut(&id).expect("queried").children = children;
        }

        // A parent comes before its children in document order.
        let mut order: Vec<(i64, i64)> = elements.iter().map(|(&id, e)| (e.doc_order, id)).collect();
        order.sort_unstable();
        for (_, id) in order {
            let e = &elements[&id];
            let role = text.role(
                &e.name,
                e.parent.map(|p| elements[&p].role),
                &e.children.iter().map(String::as_str).collect::<Vec<_>>(),
                |a| find_attr(e, a),
                |anc| std::iter::successors(e.parent, |x| elements[x].parent).any(|x| elements[&x].name == anc),
            );
            elements.get_mut(&id).expect("listed").role = role;
        }

        let reads = elements.keys().map(|&id| (id, reads_inside(&elements, id, sequence))).collect();
        Ok(Self { text, sequence, readings, texts, elements, reads, between })
    }

    /// What the sequence holds of the text of node `node`.
    fn reads(&self, node: i64) -> &Reads {
        self.reads_above(self.texts[&node].0)
    }

    /// [`Self::reads`] for a text node whose parent is `parent`.
    fn reads_above(&self, parent: i64) -> &Reads {
        &self.reads[&parent]
    }

    /// The sequence holds the source characters of text node `node`.
    fn is_content(&self, node: i64) -> bool {
        matches!(self.reads(node), Reads::Content)
    }

    /// [`Self::is_content`] for a text node whose parent is `parent`.
    fn is_content_above(&self, parent: i64) -> bool {
        matches!(self.reads_above(parent), Reads::Content)
    }

    /// What a span of text node `node` shows: the source characters, or the
    /// value the sequence holds in place of them.
    fn shown(&self, node: i64) -> Shown<'_> {
        match self.reads(node) {
            Reads::Value(element, value) => Shown::Value(*element, value),
            Reads::Content | Reads::Nothing => Shown::Source,
        }
    }

    /// `id` and its ancestors, the innermost first.
    fn chain(&self, id: i64) -> impl Iterator<Item = i64> + '_ {
        std::iter::successors(Some(id), |x| self.elements[x].parent)
    }

    /// The elements around the first text node of `o`, innermost first.
    fn around(&self, row: &Row, o: &Occurrence) -> impl Iterator<Item = i64> + '_ {
        self.chain(self.texts[&row.tokens[o.first][0].node].0)
    }

    /// The readings of the string that `o` lies in, the outer first.
    fn readings(&self, row: &Row, o: &Occurrence) -> Vec<ReadingLabel> {
        let mut chain: Vec<i64> = self.around(row, o).collect();
        chain.reverse();
        chain
            .into_iter()
            .filter_map(|x| self.label(x))
            .filter(|l| row.readings.contains(l))
            .collect()
    }

    /// The nearest `xml:lang` around `o`; an empty one names no language.
    fn lang(&self, row: &Row, o: &Occurrence) -> Option<String> {
        self.around(row, o)
            .find_map(|x| self.attr(x, LANG))
            .filter(|l| !l.is_empty())
            .map(str::to_string)
    }

    fn attr(&self, id: i64, name: &str) -> Option<&str> {
        find_attr(&self.elements[&id], name)
    }

    /// The reading label element `id` would carry: a form of a pair place,
    /// or an optional element (its content present).
    fn label(&self, id: i64) -> Option<ReadingLabel> {
        let element = &self.elements[&id];
        let (role, wit) = match element.role {
            NodeRole::Child { form: Some(_) } => (ReadingRole::Reading, self.attr(id, WIT).map(str::to_string)),
            NodeRole::Ruled { host: Host::Optional { .. }, .. } => (ReadingRole::Present, None),
            _ => return None,
        };
        Some(ReadingLabel { element: element.name.clone(), role, wit })
    }

    /// What a snippet shows between the tokens ending with span `a` and
    /// starting with span `b`: the source characters between them in the
    /// string — in one text node the characters between the spans, else the
    /// end of `a`'s node, the text nodes between them that belong to the
    /// string's own content (punctuation), one space for each gap between
    /// them that is a word boundary in that content, the start of `b`'s node
    /// (the text of an element shown as its value is none of these), with
    /// `line_break` at the first line break between them, placed between
    /// the text before it and the text after it, and else a space after
    /// the punctuation where no whitespace separates the words. Not
    /// collapsed.
    fn gap(&self, a: Span, b: Span, line_break: &str) -> String {
        if a.node == b.node {
            if !self.is_content(a.node) {
                return String::new();
            }
            return slice(&self.texts[&a.node].1, a.end, b.start);
        }
        let (after, before) = (a.doc_order, b.doc_order);
        let mut gap = String::new();
        if self.is_content(a.node) {
            gap = slice(&self.texts[&a.node].1, a.end, usize::MAX);
        }
        let mut broke = false;
        // The elements whose end tag lies between the spans and whose gap
        // before it is a word boundary, by the position of that gap: after
        // the last node of the element.
        let mut ends: Vec<i64> = self
            .elements
            .iter()
            .filter(|(&x, e)| {
                e.ws_trailing
                    && (after..before).contains(&e.subtree_end)
                    && self.is_content_above(x)
                    && self.in_content(x, after, before)
            })
            .map(|(_, e)| e.subtree_end)
            .collect();
        ends.sort_unstable();
        let mut ends = ends.into_iter().peekable();
        let from = self.between.partition_point(|(d, _)| *d <= after);
        for (d, node) in self.between[from..].iter().take_while(|(d, _)| *d < before) {
            while ends.next_if(|end| end < d).is_some() {
                gap.push(' ');
            }
            match node {
                Between::Text { parent, text, gap: boundary } => {
                    if self.is_content_above(*parent) && self.in_content(*parent, after, before) {
                        if *boundary {
                            gap.push(' ');
                        }
                        gap.push_str(text);
                    }
                }
                Between::Element(id) => {
                    let parent = self.elements[id].parent.expect("a node between has a parent");
                    if self.elements[id].ws_before
                        && self.is_content_above(parent)
                        && self.in_content(parent, after, before)
                    {
                        gap.push(' ');
                    }
                    if !broke && self.is_content_above(*id) && self.line_break(*id, after, before) {
                        gap.push_str(line_break);
                        broke = true;
                    }
                }
            }
        }
        gap.extend(ends.map(|_| ' '));
        let (parent, _, boundary) = &self.texts[&b.node];
        if *boundary && self.is_content_above(*parent) {
            gap.push(' ');
        }
        if self.is_content(b.node) {
            gap.push_str(&slice(&self.texts[&b.node].1, 0, b.start));
        }
        // Text of a word shown as its value can follow the break; it must
        // not run into the next token.
        let runs_on = broke && gap.chars().last().is_some_and(char::is_alphanumeric);
        if runs_on || (!broke && !gap.contains(char::is_whitespace)) {
            gap.push(' ');
        }
        gap
    }

    /// Element `id`, between the text nodes at `after` and `before`, is a
    /// line break: an empty element whose rule splits, of a name some rule
    /// of the profile joins (an element the edition breaks lines with,
    /// joining or not), in the string's content.
    fn line_break(&self, id: i64, after: i64, before: i64) -> bool {
        let e = &self.elements[&id];
        e.subtree_end == e.doc_order
            && e.role.kind() == Some(RuleKind::Split)
            && self
                .text
                .profile()
                .rule
                .iter()
                .any(|r| r.element == e.name && r.kind == RuleKind::Join)
            && self.in_content(id, after, before)
    }

    /// Element `id`, or the parent of a text node, lying between the text
    /// nodes at `after` and `before`, is part of the string holding both:
    /// every element around it that lies between them too is in the
    /// string — not omitted, not an optional element the string leaves
    /// absent, not a form the string does not take, nor one of the other
    /// token sequence — and a text node's parent hosts no pair place.
    fn in_content(&self, id: i64, after: i64, before: i64) -> bool {
        let mut x = id;
        loop {
            let e = &self.elements[&x];
            if e.doc_order <= after || e.subtree_end >= before {
                return true;
            }
            let shown = match e.role {
                NodeRole::Child { form } => {
                    form.is_some_and(|f| self.enters(f.target) && (!f.point || self.taken(x, after, before)))
                }
                NodeRole::Ruled { kind: RuleKind::Omit, .. } => false,
                NodeRole::Ruled { host: Host::Pair { .. }, .. } => x != id,
                NodeRole::Ruled { host: Host::Optional { found }, .. } => {
                    (found || self.sequence == TokenSequence::Normalised) && self.present(&e.name)
                }
                NodeRole::Ruled { .. } => true,
            };
            if !shown {
                return false;
            }
            let Some(p) = e.parent else {
                return true;
            };
            x = p;
        }
    }

    /// A form that enters the sequences `target` is in the sequence the
    /// string is read in.
    fn enters(&self, target: Target) -> bool {
        realisation::enters(target, self.sequence)
    }

    /// Reading `id`, between the text nodes at `after` and `before`, is
    /// the one the string takes at its variant point: the point lies
    /// between them too (else a token of the string lies in another of its
    /// readings) and of its readings only `id` is named by the string's
    /// readings.
    fn taken(&self, id: i64, after: i64, before: i64) -> bool {
        let point = self.elements[&id].parent.expect("a reading has a parent");
        let p = &self.elements[&point];
        if p.doc_order <= after || p.subtree_end >= before {
            return false;
        }
        let mut named = self.between.iter().filter_map(|(_, n)| match *n {
            Between::Element(x)
                if self.elements[&x].parent == Some(point)
                    && self.label(x).is_some_and(|l| self.readings.contains(&l)) =>
            {
                Some(x)
            }
            _ => None,
        });
        named.next() == Some(id) && named.next().is_none()
    }

    /// An `optional` element `name` is present in the string: every one of
    /// the string's readings of that name says so.
    fn present(&self, name: &str) -> bool {
        let mut roles = self
            .readings
            .iter()
            .filter(|l| l.element == name && l.role != ReadingRole::Reading)
            .map(|l| l.role)
            .peekable();
        roles.peek().is_some() && roles.all(|r| r == ReadingRole::Present)
    }
}

/// What a token sequence holds of the text inside an element.
enum Reads {
    /// The source characters.
    Content,
    /// The value of the attribute of the element with this id, in place of
    /// the characters of the content.
    Value(i64, String),
    /// Nothing: the sequence does not read the text.
    Nothing,
}

/// What `sequence` holds of the text inside element `id`, by the routing the
/// search walker applies down the elements around it: a form or an optional
/// element narrows the sequences read, and the outermost value place read
/// by both of them gives its value or its content to the sequence.
fn reads_inside(elements: &HashMap<i64, Element<'_>>, id: i64, sequence: TokenSequence) -> Reads {
    let mut around: Vec<i64> = std::iter::successors(Some(id), |x| elements[x].parent).collect();
    around.reverse();
    let mut mode = Target::Both;
    for x in around {
        let e = &elements[&x];
        let entered = match e.role {
            NodeRole::Child { form: Some(f) } => Some(f.target),
            NodeRole::Ruled { host: Host::Optional { found }, .. } => Some(realisation::optional_target(found)),
            _ => None,
        };
        if let Some(target) = entered {
            match realisation::meet(mode, target) {
                Some(met) => mode = met,
                None => return Reads::Nothing,
            }
        }
        let NodeRole::Ruled { value: Some(ValueHost { attribute, route }), .. } = e.role else {
            continue;
        };
        let Some(value) = find_attr(e, attribute).filter(|_| realisation::value_applies(mode)) else {
            continue;
        };
        match route.shows(sequence) {
            ValueShows::Value => return Reads::Value(x, value.to_string()),
            ValueShows::Content => mode = route.content,
            ValueShows::Nothing => return Reads::Nothing,
        }
    }
    if realisation::enters(mode, sequence) {
        Reads::Content
    } else {
        Reads::Nothing
    }
}

fn find_attr<'e>(e: &'e Element<'_>, name: &str) -> Option<&'e str> {
    e.attrs.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
}

/// The characters `from..to` of `s`.
fn slice(s: &str, from: usize, to: usize) -> String {
    s.chars().skip(from).take(to.saturating_sub(from)).collect()
}

/// The reading labels of a `search_segments.readings` value: one per
/// line, element, role and `@wit` (empty when absent) separated by tabs.
fn parse_readings(text: &str) -> Vec<ReadingLabel> {
    text.lines()
        .filter_map(|line| {
            let mut parts = line.split('\t');
            let element = parts.next()?.to_string();
            let role = match parts.next()? {
                "reading" => ReadingRole::Reading,
                "present" => ReadingRole::Present,
                _ => ReadingRole::Absent,
            };
            let wit = parts.next().filter(|w| !w.is_empty()).map(str::to_string);
            Some(ReadingLabel { element, role, wit })
        })
        .collect()
}

/// The spans of each token of a `search_segments.spans` blob (see
/// `search_index/build.rs`): u32 token count; per token u32 span count; per
/// span i64 text node id, i64 `doc_order`, u32 start, u32 end, u32 ancestor
/// set id; little-endian.
fn decode_spans(blob: &[u8]) -> Vec<Vec<Span>> {
    let u32_at = |at: usize| u32::from_le_bytes(blob[at..at + 4].try_into().expect("4 bytes"));
    let i64_at = |at: usize| i64::from_le_bytes(blob[at..at + 8].try_into().expect("8 bytes"));
    let tokens = u32_at(0) as usize;
    let mut at = 4;
    let mut out = Vec::with_capacity(tokens);
    for _ in 0..tokens {
        let count = u32_at(at) as usize;
        at += 4;
        let mut spans = Vec::with_capacity(count);
        for _ in 0..count {
            spans.push(Span {
                node: i64_at(at),
                doc_order: i64_at(at + 8),
                start: u32_at(at + 16) as usize,
                end: u32_at(at + 20) as usize,
            });
            at += 28;
        }
        out.push(spans);
    }
    debug_assert_eq!(at, blob.len(), "the spans blob holds exactly its tokens");
    out
}
