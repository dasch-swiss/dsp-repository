//! Matching: each query word's terms become an FTS `MATCH` over the
//! selected column, or under case-sensitive search over the terms' case
//! forms, and the matching rows of `search_rows` are the word's rows. See
//! `docs/src/datei/search-index.md` ("Reader queries").
//!
//! Row text is read only where FTS cannot decide, and only for candidate
//! rows: keep it that way, since reading text is what makes a broad query
//! slow.

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::time::Instant;

use rusqlite::Connection;

use super::error::{settle, Clock, Stop};
use super::filter::{self, Filter};
use super::results::Routes;
use super::sets::{spans, RowSpans, ROWS_PER_READ};
use super::{Form, MatchKind, OccurrenceId, SearchError, Term, WordTerms};
use crate::ir::search_index::case_term;
use crate::ir::view_config::{self, UnitModel};
use crate::ir::{SourceFileId, ViewId};

/// The index of the first text column in the row query of [`fts_rows`],
/// after the row's columns.
const ROW_TEXT: usize = 9;

/// The index of the first text column in the segment query of
/// [`occurrences`], after the segment's identifying columns.
const SEGMENT_TEXT: usize = 6;

/// The occurrences a filter keeps in a row it splits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptOccurrences {
    /// The token positions (first, last) of the kept occurrences, in token
    /// order.
    pub at: Vec<(usize, usize)>,
    /// A kept occurrence ends at the row's last token.
    pub ends_row: bool,
}

/// An occurrence whose last token is `last` ends a row of `tokens` tokens.
/// A row's last token is the one that can cross into the next unit.
pub(super) fn ends_row(last: usize, tokens: usize) -> bool {
    last + 1 == tokens
}

/// A `search_rows` row a query word matches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchedRow {
    /// The `search_rows` (and `search_segments`) id.
    pub row_id: i64,
    pub view_id: ViewId,
    pub file_id: SourceFileId,
    pub segment_seq: i64,
    /// The stored unit: a chunk index, 0 in a `Whole` view, a window set
    /// in a `file_driven` view (`search_rows.unit`).
    pub unit: i64,
    /// The stored unit of the row's last character; differs from `unit`
    /// when the row's last token crosses into the next unit.
    pub last_unit: i64,
    pub ancestor_mask: i64,
    /// The `doc_order` of the row's first and last text node.
    pub doc_first: i64,
    pub doc_last: i64,
    /// `None`: every occurrence in the row counts. `Some`: a filter splits
    /// the row, and only these occurrences count; the row is kept only when
    /// there is at least one.
    pub kept: Option<KeptOccurrences>,
    /// A match of the word ends the row; read for a row whose last token
    /// crosses into another unit, `true` for any other.
    pub match_ends_row: bool,
}

impl MatchedRow {
    /// The row counts the occurrence `o`.
    pub fn keeps(&self, o: &Occurrence) -> bool {
        self.kept.as_ref().is_none_or(|k| k.at.contains(&(o.first, o.last)))
    }

    /// The row counts in `last_unit`, which is not its `unit`: its last
    /// token crosses into it, and a match of the word ends there (under a
    /// filter, a kept one).
    pub fn crosses(&self) -> bool {
        self.last_unit != self.unit && self.kept.as_ref().map_or(self.match_ends_row, |k| k.ends_row)
    }

    /// The row counts in the unit `unit` of the view whose units `routes`
    /// show.
    pub(super) fn counts_in(&self, unit: i64, routes: &Routes) -> bool {
        routes.holds(self.unit, unit) || (self.crosses() && routes.holds(self.last_unit, unit))
    }
}

/// One match of one query word: a token, or the adjacent token run of a
/// phrase, within one reading (a `search_segments` row).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Occurrence {
    /// The `search_segments` row.
    pub row_id: i64,
    pub view_id: ViewId,
    pub file_id: SourceFileId,
    pub segment_seq: i64,
    pub reading_index: i64,
    pub unit: i64,
    /// Token positions in the row's columns, inclusive.
    pub first: usize,
    pub last: usize,
    /// The weakest kind of its tokens, in the order exact, prefix, suffix,
    /// infix, approximate.
    pub kind: MatchKind,
}

impl Occurrence {
    pub fn id(&self) -> OccurrenceId {
        OccurrenceId { row_id: self.row_id, first: self.first, last: self.last }
    }
}

/// A query word's terms and rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WordMatch {
    pub terms: WordTerms,
    /// In row order.
    pub rows: Vec<MatchedRow>,
}

impl WordMatch {
    /// The row of `o`, an occurrence of this word, counts it.
    pub fn keeps(&self, o: &Occurrence) -> bool {
        let at = self
            .rows
            .binary_search_by_key(&o.row_id, |r| r.row_id)
            .expect("an occurrence of a matched row");
        self.rows[at].keeps(o)
    }
}

/// The matching's result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MatchOutcome {
    /// One per query word, in query order. When a word has no row in a
    /// scope every word reaches, every word's rows are empty.
    Matched(Vec<WordMatch>),
    /// The deadline passed.
    TooBroad,
}

/// Finds each word's rows in the `form` column, or under case-sensitive
/// search in the case forms, of the searched views
/// ([`searched_views`]), or of those among them that `views` lists. A word
/// of several tokens is a phrase: one term of each token, adjacent and in
/// order within the row. With a `filter`, each word keeps the rows and
/// occurrences it keeps (see `docs/src/datei/search-index.md`,
/// "Filters").
///
/// [`MatchOutcome::TooBroad`] once `deadline` has passed: the Rust loops
/// check it, and SQLite statements stop at it while the caller holds the
/// search's interrupt guard, as [`super::search`] does.
pub fn match_words(
    conn: &Connection,
    form: Form,
    words: Vec<WordTerms>,
    views: Option<&[ViewId]>,
    filter: Option<&Filter>,
    deadline: Instant,
) -> Result<MatchOutcome, SearchError> {
    let found = collect(conn, form, &words, views, filter, deadline)
        .and_then(|found| match filter {
            Some(filter) => filter::keep(conn, form, &words, found, filter, deadline),
            None => Ok(found),
        })
        .and_then(|found| note_crossing_ends(conn, form, &words, found, deadline));
    Ok(match settle(found)? {
        Some(found) => MatchOutcome::Matched(
            words
                .into_iter()
                .zip(found)
                .map(|(terms, rows)| WordMatch { terms, rows })
                .collect(),
        ),
        None => MatchOutcome::TooBroad,
    })
}

/// Sets `match_ends_row` on each word's rows whose last token crosses into
/// another unit and that no filter narrowed: whether one of the word's
/// matches ends the row. Reads those rows' occurrences only.
fn note_crossing_ends(
    conn: &Connection,
    form: Form,
    words: &[WordTerms],
    mut found: Vec<Vec<MatchedRow>>,
    deadline: Instant,
) -> Result<Vec<Vec<MatchedRow>>, Stop> {
    let mut clock = Clock::new(Some(deadline));
    let read = |r: &MatchedRow| r.last_unit != r.unit && r.kept.is_none();
    for (word, rows) in words.iter().zip(&mut found) {
        let crossing: Vec<i64> = rows.iter().filter(|r| read(r)).map(|r| r.row_id).collect();
        let mut ends = BTreeSet::new();
        for chunk in crossing.chunks(ROWS_PER_READ) {
            clock.check()?;
            let ids: BTreeSet<i64> = chunk.iter().copied().collect();
            let blobs = spans(conn, &ids, &mut clock)?;
            for o in occurrences(conn, form, word, chunk)? {
                clock.tick()?;
                if blobs[&o.row_id].spans_for(form).ends_row(o.last) {
                    ends.insert(o.row_id);
                }
            }
        }
        for r in rows.iter_mut().filter(|r| read(r)) {
            r.match_ends_row = ends.contains(&r.row_id);
        }
    }
    Ok(found)
}

/// Where an entry can still arise.
struct Scopes<'f> {
    /// Views searched as a whole: the searched views at the start, then the
    /// `Whole` and `file_driven` views reached.
    views: BTreeSet<i64>,
    /// The (view, file) pairs reached in chunked views.
    files: BTreeSet<(i64, i64)>,
    /// Only rows of files the filter keeps something in.
    filter: Option<&'f Filter>,
}

impl Scopes<'_> {
    fn contains(&self, r: &MatchedRow) -> bool {
        self.filter.is_none_or(|f| f.keeps_file(r.file_id.0))
            && (self.views.contains(&r.view_id.0) || self.files.contains(&(r.view_id.0, r.file_id.0)))
    }
}

/// Each word's rows, in word order.
///
/// Words are collected independently: a row needs only its own word. The
/// word with the smallest estimate runs first; each later word keeps only
/// the rows in scopes where every earlier word has a row — a (view, file)
/// in a chunked view, the view in a `Whole` view, whose one unit spans
/// every file, and in a `file_driven` view, whose windows span files. An
/// entry needs every word inside one such scope, so rows are
/// kept only in the scopes every word reaches; the order of the words never
/// changes them. With a `filter`, rows of files it keeps nothing in are
/// never read.
fn collect(
    conn: &Connection,
    form: Form,
    words: &[WordTerms],
    views: Option<&[ViewId]>,
    filter: Option<&Filter>,
    deadline: Instant,
) -> Result<Vec<Vec<MatchedRow>>, Stop> {
    let none_found = Ok(vec![Vec::new(); words.len()]);
    let mut scoped = view_scopes(conn)?;
    if let Some(views) = views {
        scoped.retain(|id, _| views.contains(&ViewId(*id)));
    }
    let matches_nothing = |w: &WordTerms| w.tokens.is_empty() || w.tokens.iter().any(Vec::is_empty);
    if scoped.is_empty() || words.iter().any(matches_nothing) {
        return none_found;
    }
    let mut order: Vec<usize> = (0..words.len()).collect();
    order.sort_by_key(|&i| estimate(&words[i]));

    let mut scopes = Scopes {
        views: scoped.keys().copied().collect(),
        files: BTreeSet::new(),
        filter,
    };
    let mut found = vec![Vec::new(); words.len()];
    for i in order {
        let rows = rows(conn, form, &words[i], &scopes, deadline)?;
        if rows.is_empty() {
            return none_found;
        }
        let mut reached = Scopes { views: BTreeSet::new(), files: BTreeSet::new(), filter };
        for r in &rows {
            match scoped[&r.view_id.0] {
                UnitModel::Chunks => {
                    reached.files.insert((r.view_id.0, r.file_id.0));
                }
                UnitModel::Whole | UnitModel::DrivenWindows => {
                    reached.views.insert(r.view_id.0);
                }
            }
        }
        scopes = reached;
        found[i] = rows;
    }
    for rows in &mut found {
        rows.retain(|r| scopes.contains(r));
    }
    Ok(found)
}

/// The views a reader search covers, in id order: those not
/// `search.exclude`.
pub fn searched_views(conn: &Connection) -> Result<Vec<ViewId>, SearchError> {
    Ok(view_scopes(conn)?.into_keys().map(ViewId).collect())
}

/// The searched views, each with its units.
fn view_scopes(conn: &Connection) -> Result<BTreeMap<i64, UnitModel>, SearchError> {
    let ids: Vec<i64> = conn
        .prepare("SELECT id FROM views ORDER BY id")?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    let mut out = BTreeMap::new();
    for id in ids {
        if view_config::resolve_search_excluded(conn, ViewId(id))? {
            continue;
        }
        out.insert(id, view_config::resolve_unit_model(conn, ViewId(id))?);
    }
    Ok(out)
}

/// The most rows a word can match: its rarest token's tokens.
fn estimate(word: &WordTerms) -> i64 {
    word.tokens
        .iter()
        .map(|terms| terms.iter().map(|t| t.freq).sum())
        .min()
        .unwrap_or(0)
}

/// A word's tokens, each with the terms a query compares.
type Pattern<'w> = Vec<Vec<&'w Term>>;

fn pattern(word: &WordTerms) -> Pattern<'_> {
    word.tokens.iter().map(|ts| ts.iter().collect()).collect()
}

/// A pattern read against a row's columns: per token, the values that match
/// it with their kind. `case` selects the case-kept columns and the terms'
/// case forms. The normalized form also reads the source sequence's
/// normalized forms (`source_column`); a match there has its position in
/// that column plus the token count of the form's own column, the positions
/// of [`RowSpans`].
struct Positions<'w> {
    column: &'static str,
    /// The column of the source sequence's normalized forms; `None` for the
    /// diplomatic form, whose own column is the source sequence.
    source_column: Option<&'static str>,
    form: Form,
    case: bool,
    sets: Vec<HashMap<&'w str, MatchKind>>,
}

impl<'w> Positions<'w> {
    fn new(form: Form, tokens: &[Vec<&'w Term>], case: bool) -> Self {
        let values = |t: &'w Term| -> Vec<&'w str> {
            if case {
                t.case_forms.iter().map(String::as_str).collect()
            } else {
                vec![t.term.as_str()]
            }
        };
        let source_column = match (form, case) {
            (Form::Diplomatic, _) => None,
            (Form::Normalized, false) => Some("src_norm"),
            (Form::Normalized, true) => Some("src_norm_case"),
        };
        Self {
            column: if case { form.case_column() } else { form.column() },
            source_column,
            form,
            case,
            sets: tokens
                .iter()
                .map(|terms| {
                    terms
                        .iter()
                        .flat_map(|&t| values(t).into_iter().map(move |v| (v, t.kind)))
                        .collect()
                })
                .collect(),
        }
    }

    /// The columns a row is matched in: `column`, then the source column.
    fn columns(&self) -> impl Iterator<Item = &'static str> {
        std::iter::once(self.column).chain(self.source_column)
    }

    /// The token count of the `column` text, and each start position of a
    /// match in the two columns' texts with its weakest kind.
    fn runs_in(&self, text: &str, source: &str) -> (usize, Vec<(usize, MatchKind)>) {
        let own = words(text);
        let mut out = runs(&own, &self.sets);
        out.extend(
            runs(&words(source), &self.sets)
                .into_iter()
                .map(|(at, kind)| (own.len() + at, kind)),
        );
        (own.len(), out)
    }

    /// The columns of `search_segments` to read, each prefixed by `alias`.
    fn read_columns(&self, alias: &str) -> String {
        self.columns().map(|c| format!("{alias}{c}")).collect::<Vec<_>>().join(", ")
    }

    /// The texts of the columns read at `at` in `row`: the `column` text and
    /// the source column's, empty for a form without one.
    fn texts(&self, row: &rusqlite::Row<'_>, at: usize) -> rusqlite::Result<(String, String)> {
        let source = match self.source_column {
            Some(_) => row.get(at + 1)?,
            None => String::new(),
        };
        Ok((row.get(at)?, source))
    }

    /// The FTS table indexing `column`.
    fn table(&self) -> &'static str {
        match (self.case, self.form) {
            (false, _) => "search_fts",
            (true, Form::Diplomatic) => "search_case_fts",
            (true, Form::Normalized) => "search_norm_case_fts",
        }
    }

    /// Every token has one value, so an FTS phrase decides adjacency.
    fn single_values(&self) -> bool {
        self.sets.iter().all(|set| set.len() == 1)
    }

    /// The FTS query: the values double-quoted (`"` doubled; a case form as
    /// [`case_term`] writes it), filtered to the columns. One token ORs its
    /// values. A phrase whose tokens each have one value is an FTS phrase;
    /// otherwise every token must have a value in the row (FTS phrases take
    /// no alternatives per token) and the row text is verified.
    fn expression(&self) -> String {
        let quote = |value: &str| {
            let value = if self.case { case_term(value) } else { value.to_string() };
            format!("\"{}\"", value.replace('"', "\"\""))
        };
        let values = |set: &HashMap<&'w str, MatchKind>| -> Vec<&'w str> {
            let mut values: Vec<&str> = set.keys().copied().collect();
            values.sort_unstable();
            values
        };
        let any =
            |set: &HashMap<&'w str, MatchKind>| values(set).into_iter().map(quote).collect::<Vec<_>>().join(" OR ");
        let body = if self.sets.len() == 1 {
            any(&self.sets[0])
        } else if self.single_values() {
            self.sets
                .iter()
                .map(|set| quote(values(set)[0]))
                .collect::<Vec<_>>()
                .join(" + ")
        } else {
            self.sets
                .iter()
                .map(|set| format!("({})", any(set)))
                .collect::<Vec<_>>()
                .join(" AND ")
        };
        format!("{{{}}} : ({body})", self.columns().collect::<Vec<_>>().join(" "))
    }
}

/// The word's rows inside `scopes`, in row order. Under case-sensitive
/// search FTS matches the case forms, otherwise the form, in the form's own
/// column and, for the normalized form, the source sequence's normalized
/// forms. A row FTS returns is verified on its text only for a phrase with
/// alternative values at a position.
fn rows(
    conn: &Connection,
    form: Form,
    word: &WordTerms,
    scopes: &Scopes,
    deadline: Instant,
) -> Result<Vec<MatchedRow>, Stop> {
    let positions = Positions::new(form, &pattern(word), word.case_sensitive);
    let verify = positions.sets.len() > 1 && !positions.single_values();
    fts_rows(conn, &positions, verify, scopes, deadline)
}

/// The rows FTS matches for `positions` inside `scopes`, in row order; with
/// `verify`, only those whose column texts have a run.
fn fts_rows(
    conn: &Connection,
    positions: &Positions,
    verify: bool,
    scopes: &Scopes,
    deadline: Instant,
) -> Result<Vec<MatchedRow>, Stop> {
    let (text, join) = if verify {
        (
            format!(", {}", positions.read_columns("s.")),
            "JOIN search_segments s ON s.id = r.id",
        )
    } else {
        (String::new(), "")
    };
    let table = positions.table();
    let mut stmt = conn.prepare_cached(&format!(
        "SELECT r.id, r.view_id, r.file_id, r.segment_seq, r.unit, r.last_unit, \
         r.ancestor_mask, r.doc_first, r.doc_last{text} \
         FROM {table} JOIN search_rows r ON r.id = {table}.rowid {join} \
         WHERE {table} MATCH ?1 ORDER BY {table}.rowid"
    ))?;
    let mut found = stmt.query([positions.expression()])?;
    let mut clock = Clock::new(Some(deadline));
    let mut out = Vec::new();
    while let Some(r) = found.next()? {
        clock.tick()?;
        let row = MatchedRow {
            row_id: r.get(0)?,
            view_id: ViewId(r.get(1)?),
            file_id: SourceFileId(r.get(2)?),
            segment_seq: r.get(3)?,
            unit: r.get(4)?,
            last_unit: r.get(5)?,
            ancestor_mask: r.get(6)?,
            doc_first: r.get(7)?,
            doc_last: r.get(8)?,
            kept: None,
            match_ends_row: true,
        };
        if !scopes.contains(&row) {
            continue;
        }
        if verify {
            let (own, source) = positions.texts(r, ROW_TEXT)?;
            if positions.runs_in(&own, &source).1.is_empty() {
                continue;
            }
        }
        out.push(row);
    }
    Ok(out)
}

/// The occurrences of `word` in the `search_segments` rows `row_ids`, in
/// row order, then token order: each run of consecutive tokens matching
/// the word's tokens in order, a token through its term, or under
/// case-sensitive search through its case form. The normalized form also
/// matches the source sequence's normalized forms, at positions after the
/// normalized sequence's. A source-column match is dropped when it covers
/// the same source text as a normalized-column match, whitespace between
/// ranges aside: a value token (`<w norm="so wol">so wol</w>`) and per-word
/// source tokens cover different ranges of one text, and count once. Reads the rows' text, so it is
/// for the few rows a display needs. A word without tokens has none.
pub fn occurrences(
    conn: &Connection,
    form: Form,
    word: &WordTerms,
    row_ids: &[i64],
) -> Result<Vec<Occurrence>, SearchError> {
    if word.tokens.is_empty() {
        return Ok(Vec::new());
    }
    let tokens = pattern(word);
    let positions = Positions::new(form, &tokens, word.case_sensitive);
    // The spans, for the rows with a source column text only.
    let span_columns = match positions.source_column {
        Some(source) => {
            format!(", CASE WHEN {source} <> '' THEN spans END, CASE WHEN {source} <> '' THEN norm_spans END")
        }
        None => String::new(),
    };
    let mut stmt = conn.prepare_cached(&format!(
        "SELECT id, view_id, file_id, segment_seq, reading_index, unit, {}{span_columns} \
         FROM search_segments WHERE id IN (SELECT value FROM json_each(?1)) ORDER BY id",
        positions.read_columns("")
    ))?;
    let ids = serde_json::to_string(row_ids).expect("integers serialize");
    let mut rows = stmt.query([ids])?;
    let mut out = Vec::new();
    let mut blanks = HashMap::new();
    while let Some(r) = rows.next()? {
        let (own, source) = positions.texts(r, SEGMENT_TEXT)?;
        let (own_tokens, found) = positions.runs_in(&own, &source);
        let row_id: i64 = r.get(0)?;
        let spans = if source.is_empty() {
            None
        } else {
            let at = SEGMENT_TEXT + 2;
            Some(RowSpans::new(r.get(at)?, r.get(at + 1)?))
        };
        let mut counted = HashSet::new();
        for (first, kind) in found {
            let last = first + positions.sets.len() - 1;
            if let Some(spans) = &spans {
                let ranges = spans.spans_for(Form::Normalized).ranges(first, last);
                let covered = covered_text(conn, &mut blanks, &ranges)?;
                if is_source_duplicate(&mut counted, covered, first >= own_tokens) {
                    continue;
                }
            }
            out.push(Occurrence {
                row_id,
                view_id: ViewId(r.get(1)?),
                file_id: SourceFileId(r.get(2)?),
                segment_seq: r.get(3)?,
                reading_index: r.get(4)?,
                unit: r.get(5)?,
                first,
                last,
                kind,
            });
        }
    }
    Ok(out)
}

/// The characters of the text nodes `ranges` cover that are not whitespace, as (text node id,
/// character position), ascending. `blanks` keeps per text node which characters are whitespace.
fn covered_text(
    conn: &Connection,
    blanks: &mut HashMap<i64, Vec<bool>>,
    ranges: &[(i64, u32, u32)],
) -> Result<Vec<(i64, u32)>, SearchError> {
    let mut covered = Vec::new();
    for &(node, start, end) in ranges {
        let blank = match blanks.entry(node) {
            Entry::Occupied(known) => known.into_mut(),
            Entry::Vacant(unknown) => {
                let text: Option<String> = conn
                    .prepare_cached("SELECT text_value FROM nodes WHERE id = ?1")?
                    .query_row([node], |r| r.get(0))?;
                unknown.insert(text.unwrap_or_default().chars().map(char::is_whitespace).collect())
            }
        };
        covered.extend(
            (start..end)
                .filter(|&at| !blank.get(at as usize).copied().unwrap_or(false))
                .map(|at| (node, at)),
        );
    }
    covered.sort_unstable();
    covered.dedup();
    Ok(covered)
}

/// Whether a match covering the text `covered` (see [`covered_text`]) repeats one already
/// `counted`, and is a match of the source column (`in_source`). A match covering no text never
/// repeats another.
fn is_source_duplicate(counted: &mut HashSet<Vec<(i64, u32)>>, covered: Vec<(i64, u32)>, in_source: bool) -> bool {
    if covered.is_empty() {
        return false;
    }
    !counted.insert(covered) && in_source
}

/// A column text's tokens.
fn words(text: &str) -> Vec<&str> {
    if text.is_empty() {
        Vec::new()
    } else {
        text.split(' ').collect()
    }
}

/// Each start position where `sets` match consecutive `terms`, with the
/// weakest kind of the run.
fn runs(terms: &[&str], sets: &[HashMap<&str, MatchKind>]) -> Vec<(usize, MatchKind)> {
    if terms.len() < sets.len() {
        return Vec::new();
    }
    (0..=terms.len() - sets.len())
        .filter_map(|start| {
            sets.iter()
                .zip(&terms[start..])
                .try_fold(MatchKind::Exact, |kind, (set, term)| set.get(term).map(|&k| kind.max(k)))
                .map(|kind| (start, kind))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(tokens: &[&[(&str, MatchKind)]]) -> WordTerms {
        WordTerms {
            tokens: tokens
                .iter()
                .map(|ts| {
                    ts.iter()
                        .map(|&(term, kind)| Term { term: term.to_owned(), kind, freq: 1, case_forms: Vec::new() })
                        .collect()
                })
                .collect(),
            matched: 0,
            used: 0,
            case_sensitive: false,
        }
    }

    fn expression(form: Form, w: &WordTerms) -> String {
        Positions::new(form, &pattern(w), false).expression()
    }

    use MatchKind::{Approximate, Exact, Prefix};

    #[test]
    fn terms_are_quoted_and_column_scoped() {
        assert_eq!(
            expression(Form::Normalized, &word(&[&[("a\"b", Exact), ("or", Prefix)]])),
            r#"{norm src_norm} : ("a""b" OR "or")"#
        );
        assert_eq!(
            expression(Form::Diplomatic, &word(&[&[("near", Exact)], &[("-x*", Exact)]])),
            r#"{dipl} : ("near" + "-x*")"#
        );
        assert_eq!(
            expression(Form::Normalized, &word(&[&[("a", Exact)], &[("b", Exact), ("bc", Prefix)]])),
            r#"{norm src_norm} : (("a") AND ("b" OR "bc"))"#
        );
    }

    #[test]
    fn case_forms_are_quoted_in_order_as_the_case_index_holds_them() {
        let term = |term: &str, case_forms: &[&str]| Term {
            term: term.to_owned(),
            kind: Exact,
            freq: 1,
            case_forms: case_forms.iter().map(|&c| c.to_owned()).collect(),
        };
        let w = WordTerms {
            tokens: vec![vec![term("rot", &["ROT", "Rot"])], vec![term("wein", &["Wein"])]],
            matched: 0,
            used: 0,
            case_sensitive: true,
        };
        let p = Positions::new(Form::Normalized, &pattern(&w), true);
        let (r, o, t, w_) = ('\u{E0052}', '\u{E004F}', '\u{E0054}', '\u{E0057}');
        assert_eq!(
            p.expression(),
            format!(r#"{{norm_case src_norm_case}} : (("{r}{o}{t}" OR "{r}ot") AND ("{w_}ein"))"#)
        );
        assert_eq!(p.table(), "search_norm_case_fts");
    }

    #[test]
    fn runs_are_adjacent_and_take_the_weakest_kind() {
        let w = word(&[&[("a", Exact)], &[("b", Prefix), ("c", Approximate)]]);
        let sets = Positions::new(Form::Normalized, &pattern(&w), false).sets;
        assert_eq!(runs(&["a", "b", "x", "a", "c", "a"], &sets), [(0, Prefix), (3, Approximate)]);
        assert!(runs(&["a"], &sets).is_empty());
        assert!(runs(&["b", "a"], &sets).is_empty());
    }

    #[test]
    fn a_word_without_tokens_has_no_occurrences_and_no_rows() {
        // No tables: neither reads the index.
        let conn = Connection::open_in_memory().expect("open");
        let w = word(&[]);
        assert!(occurrences(&conn, Form::Normalized, &w, &[1, 2])
            .expect("occurrences")
            .is_empty());
        let sets = Positions::new(Form::Normalized, &pattern(&w), false).sets;
        assert!(sets.is_empty());
    }
}
