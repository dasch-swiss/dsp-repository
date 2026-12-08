//! The finder's URL: a request read from a query string against a view's
//! fields, written back canonically, and the links that change one part of
//! it.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::num::NonZeroU32;

use super::{Bounds, Finder, Query, SortBy};
use crate::ir::fields::FieldType;
use crate::ir::fields_index::parse_date;
use crate::ir::search_query::{parse as parse_search, Notice, ParseOutcome, MAX_QUERY_WORDS};
use crate::presenter::search_service::{chip_phrase, chip_switches};
use crate::presenter::search_url::{clip, encode, parse_page, Params, UrlNotice};

/// What every name of a finder request opens with, so the state rides in
/// the query of a reading page beside its other parameters.
const FINDER_PREFIX: &str = "find.";
const VALUE_PREFIX: &str = "f.";
const FROM_PREFIX: &str = "from.";
const TO_PREFIX: &str = "to.";
const NARROW_PREFIX: &str = "q.";
const VALUE_PAGE_PREFIX: &str = "p.";

/// One bound of a range: the literal as written, and the number it stands
/// for (a date's earliest day for `from`, its latest for `to`).
#[derive(Debug, Clone, PartialEq)]
pub struct Bound {
    pub text: String,
    pub value: f64,
}

/// The bounds of one date or number field; an absent bound is open.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Range {
    pub from: Option<Bound>,
    pub to: Option<Bound>,
}

/// What the reader is told about a finder request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FinderNotice {
    /// A parameter's value could not be read; ignored.
    InvalidValue { param: &'static str, value: String },
    /// The query had more pairs than are read.
    QueryTruncated,
    /// A filter names no field of the view; ignored.
    FilterUnknown(String),
    /// A filter value is no value of its field; ignored.
    FilterValueUnknown { filter: String, value: String },
    /// A free-text chip was refused and left out.
    ChipRefused(ChipRefusal),
}

/// Why a finder refused a free-text chip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChipRefusal {
    /// The reader search would block the chip's phrase.
    Engine(Notice),
    /// The chip is already added, ignoring case.
    Duplicate,
    /// Adding the chip would bring the chips above the word limit.
    TooManyWords,
}

/// A finder URL, read against a view's fields. Every part names a field the
/// view offers; the rest was ignored and reported.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FinderRequest {
    /// Selected values, by text field id.
    pub values: BTreeMap<String, BTreeSet<String>>,
    pub ranges: BTreeMap<String, Range>,
    /// `None` is display order.
    pub sort: Option<SortBy>,
    /// The page of units asked for; `None` leaves the choice to the page
    /// that lists them.
    pub page: Option<NonZeroU32>,
    /// The narrowing term of a field's value list.
    pub narrow: BTreeMap<String, String>,
    /// The page of a field's value list asked for; absent is the first.
    pub value_page: BTreeMap<String, NonZeroU32>,
    /// Free-text chips, normalised, in the order added; only when the
    /// finder has the free-text setting.
    pub chips: Vec<String>,
    /// The filters region is hidden, leaving the results.
    pub filters_hidden: bool,
}

/// A chip's text: trimmed, inner whitespace collapsed to single spaces,
/// `"` dropped.
fn normalise_chip(text: &str) -> String {
    text.replace('"', "").split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Why `text`, a normalised non-blank chip, cannot join `chips`: a
/// phrase the reader search blocks, a duplicate after case folding, or too
/// many words in all.
fn refuse_chip(finder: &Finder, chips: &[String], text: &str) -> Option<ChipRefusal> {
    if let ParseOutcome::Blocked(notice) = parse_search(&chip_phrase(text), chip_switches(), finder.profile()) {
        return Some(ChipRefusal::Engine(notice));
    }
    let folded = text.to_lowercase();
    if chips.iter().any(|c| c.to_lowercase() == folded) {
        return Some(ChipRefusal::Duplicate);
    }
    let words: usize = chips
        .iter()
        .map(String::as_str)
        .chain([text])
        .map(|c| c.split_whitespace().count())
        .sum();
    (words > MAX_QUERY_WORDS).then_some(ChipRefusal::TooManyWords)
}

/// A value list's page number as the address carries it: `None` for the
/// first.
fn later(n: u32) -> Option<NonZeroU32> {
    NonZeroU32::new(n).filter(|p| p.get() > 1)
}

impl FinderRequest {
    /// Read a raw query string (without `?`) against `finder`'s fields;
    /// only the names opening with [`FINDER_PREFIX`] are read.
    ///
    /// Never fails. A single-valued parameter keeps its first value; an
    /// empty value counts as absent; what the view does not offer is
    /// ignored and reported.
    pub fn parse(raw_query: &str, finder: &Finder) -> (Self, Vec<FinderNotice>) {
        let mut urls = Vec::new();
        let params = Params::read(raw_query, &mut urls);
        // Reading the pairs reports only a truncated query.
        let mut notices: Vec<FinderNotice> = urls
            .contains(&UrlNotice::QueryTruncated)
            .then_some(FinderNotice::QueryTruncated)
            .into_iter()
            .collect();
        let get = |name: &str| params.first(&format!("{FINDER_PREFIX}{name}")).filter(|v| !v.is_empty());
        let mut request = FinderRequest::default();

        let descending = match get("dir") {
            None | Some("asc") => false,
            Some("desc") => true,
            Some(other) => {
                invalid(&mut notices, "find.dir", other);
                false
            }
        };
        if let Some(id) = get("sort") {
            match finder.fields().find(|f| f.id == id && f.sortable) {
                Some(field) => request.sort = Some(SortBy { field: field.id.clone(), descending }),
                None => invalid(&mut notices, "find.sort", id),
            }
        }
        if let Some(raw) = get("page") {
            match parse_page(raw) {
                Some(n) => request.page = Some(n),
                None => invalid(&mut notices, "find.page", raw),
            }
        }

        match get("filters") {
            None => {}
            Some("hide") => request.filters_hidden = true,
            Some(other) => invalid(&mut notices, "find.filters", other),
        }

        let mut unknown = HashSet::new();
        let mut seen = HashSet::new();
        let mut literals: BTreeMap<&str, (Option<&str>, Option<&str>)> = BTreeMap::new();
        for (name, value) in params.pairs() {
            let Some(name) = name.strip_prefix(FINDER_PREFIX) else {
                continue;
            };
            let (prefix, id) = [VALUE_PREFIX, FROM_PREFIX, TO_PREFIX, NARROW_PREFIX, VALUE_PAGE_PREFIX]
                .into_iter()
                .find_map(|p| name.strip_prefix(p).map(|id| (p, id)))
                .unzip();
            let (Some(prefix), Some(id)) = (prefix, id) else {
                continue;
            };
            let field = finder.fields().find(|f| f.id == id && f.filterable);
            let fits = field.is_some_and(|f| match prefix {
                FROM_PREFIX | TO_PREFIX => f.kind != FieldType::Text,
                _ => f.kind == FieldType::Text,
            });
            if !fits {
                if unknown.insert(id) {
                    notices.push(FinderNotice::FilterUnknown(clip(id)));
                }
                continue;
            }
            // The first of a single-valued parameter decides, empty or not.
            if prefix != VALUE_PREFIX && !seen.insert(name) {
                continue;
            }
            match prefix {
                VALUE_PREFIX => {
                    if value.is_empty() {
                        continue;
                    }
                    if finder.value_list(id).iter().any(|v| v.value == value) {
                        request.values.entry(id.to_string()).or_default().insert(value.to_string());
                    } else {
                        notices.push(FinderNotice::FilterValueUnknown { filter: clip(id), value: clip(value) });
                    }
                }
                FROM_PREFIX | TO_PREFIX => {
                    let value = value.trim();
                    if value.is_empty() {
                        continue;
                    }
                    let entry = literals.entry(id).or_default();
                    if prefix == FROM_PREFIX {
                        entry.0 = Some(value);
                    } else {
                        entry.1 = Some(value);
                    }
                }
                NARROW_PREFIX => {
                    if !value.is_empty() {
                        request.narrow.insert(id.to_string(), value.to_string());
                    }
                }
                _ => {
                    if value.is_empty() {
                        continue;
                    }
                    match parse_page(value) {
                        Some(n) => {
                            if let Some(n) = later(n.get()) {
                                request.value_page.insert(id.to_string(), n);
                            }
                        }
                        None => invalid(&mut notices, "find.p", value),
                    }
                }
            }
        }

        for (id, (from, to)) in literals {
            let kind = finder.fields().find(|f| f.id == id).map_or(FieldType::Number, |f| f.kind);
            let mut read = |text: Option<&str>, upper: bool, param: &'static str| match text {
                None => None,
                Some(text) => {
                    let bound = bound(kind, text, upper);
                    if bound.is_none() {
                        invalid(&mut notices, param, text);
                    }
                    bound
                }
            };
            let mut range = Range {
                from: read(from, false, "find.from"),
                to: read(to, true, "find.to"),
            };
            if let (Some(low), Some(high)) = (&range.from, &range.to) {
                if low.value > high.value {
                    // Swapped: each literal now plays the other's part.
                    let (low, high) = (low.text.clone(), high.text.clone());
                    range = Range { from: bound(kind, &high, false), to: bound(kind, &low, true) };
                }
            }
            if range.from.is_some() || range.to.is_some() {
                request.ranges.insert(id.to_string(), range);
            }
        }

        if finder.settings().free_text.is_some() {
            for text in params.all(&format!("{FINDER_PREFIX}text")) {
                let text = normalise_chip(text);
                if text.is_empty() {
                    continue;
                }
                match refuse_chip(finder, &request.chips, &text) {
                    None => request.chips.push(text),
                    Some(ChipRefusal::Duplicate) => {}
                    Some(refusal) => notices.push(FinderNotice::ChipRefused(refusal)),
                }
            }
            if let Some(add) = get("add") {
                let add = normalise_chip(add);
                if !add.is_empty() {
                    match refuse_chip(finder, &request.chips, &add) {
                        None => request.chips.push(add),
                        Some(refusal) => notices.push(FinderNotice::ChipRefused(refusal)),
                    }
                    request.page = None;
                    request.value_page.clear();
                }
            }
        }
        (request, notices)
    }

    /// The model's query for this request.
    pub fn query(&self) -> Query {
        Query {
            values: self
                .values
                .iter()
                .map(|(id, values)| (id.clone(), values.iter().cloned().collect()))
                .collect::<HashMap<_, _>>(),
            ranges: self
                .ranges
                .iter()
                .map(|(id, r)| {
                    (
                        id.clone(),
                        Bounds {
                            from: r.from.as_ref().map(|b| b.value),
                            to: r.to.as_ref().map(|b| b.value),
                        },
                    )
                })
                .collect(),
            sort: self.sort.clone(),
            text: None,
        }
    }

    /// What narrows the list: the chips, the selected values of every field
    /// and the set range bounds (each `from` and `to` counts one). Order,
    /// page and narrowing terms are not counted.
    pub fn narrowing_count(&self) -> usize {
        self.chips.len()
            + self.values.values().map(|v| v.len()).sum::<usize>()
            + self
                .ranges
                .values()
                .map(|r| usize::from(r.from.is_some()) + usize::from(r.to.is_some()))
                .sum::<usize>()
    }

    /// The canonical names and values, undecoded: ranges (by field id),
    /// order, page, the hidden filters, narrowing and value pages, then the
    /// selections (ids, then values, by code point), so the rest survives
    /// the pair cap. Only what differs from its default is written.
    pub fn pairs(&self) -> Vec<(String, String)> {
        let mut pairs: Vec<(String, String)> = Vec::new();
        let mut push = |name: String, value: &str| pairs.push((name, value.to_string()));
        for (id, range) in &self.ranges {
            if let Some(b) = &range.from {
                push(format!("{FINDER_PREFIX}{FROM_PREFIX}{id}"), &b.text);
            }
            if let Some(b) = &range.to {
                push(format!("{FINDER_PREFIX}{TO_PREFIX}{id}"), &b.text);
            }
        }
        if let Some(sort) = &self.sort {
            push(format!("{FINDER_PREFIX}sort"), &sort.field);
            if sort.descending {
                push(format!("{FINDER_PREFIX}dir"), "desc");
            }
        }
        if let Some(page) = self.page {
            push(format!("{FINDER_PREFIX}page"), &page.to_string());
        }
        if self.filters_hidden {
            push(format!("{FINDER_PREFIX}filters"), "hide");
        }
        for (id, term) in &self.narrow {
            push(format!("{FINDER_PREFIX}{NARROW_PREFIX}{id}"), term);
        }
        for (id, page) in &self.value_page {
            push(format!("{FINDER_PREFIX}{VALUE_PAGE_PREFIX}{id}"), &page.to_string());
        }
        for chip in &self.chips {
            push(format!("{FINDER_PREFIX}text"), chip);
        }
        for (id, values) in &self.values {
            for value in values {
                push(format!("{FINDER_PREFIX}{VALUE_PREFIX}{id}"), value);
            }
        }
        pairs
    }

    /// The canonical query string, without `?`: [`pairs`](Self::pairs),
    /// encoded.
    pub fn to_query(&self) -> String {
        self.pairs()
            .iter()
            .map(|(name, value)| format!("{}={}", encode(name), encode(value)))
            .collect::<Vec<_>>()
            .join("&")
    }

    /// Select `value` of field `id`, or deselect it when selected; the
    /// first page.
    pub fn toggle_value(&self, id: &str, value: &str) -> Self {
        let mut next = self.clone();
        next.page = None;
        let values = next.values.entry(id.to_string()).or_default();
        if !values.remove(value) {
            values.insert(value.to_string());
        }
        if values.is_empty() {
            next.values.remove(id);
        }
        next
    }

    /// The same state with page `n` of field `id`'s value list.
    pub fn on_value_page(&self, id: &str, n: u32) -> Self {
        let mut next = self.clone();
        match later(n) {
            Some(page) => next.value_page.insert(id.to_string(), page),
            None => next.value_page.remove(id),
        };
        next
    }

    /// The same state with the filters region hidden or shown.
    pub fn with_filters_hidden(&self, hidden: bool) -> Self {
        Self { filters_hidden: hidden, ..self.clone() }
    }

    /// The same state on page `n` of the units.
    pub fn on_page(&self, n: u32) -> Self {
        Self { page: NonZeroU32::new(n), ..self.clone() }
    }

    /// The same state without the chip `text`; the first page and the first
    /// page of every value list.
    pub fn without_chip(&self, text: &str) -> Self {
        let mut next = self.clone();
        next.chips.retain(|c| c != text);
        next.page = None;
        next.value_page.clear();
        next
    }

    /// The same state without the selections of field `id`; the first
    /// page.
    pub fn clear_values(&self, id: &str) -> Self {
        let mut next = self.clone();
        next.values.remove(id);
        next.page = None;
        next
    }

    /// The same state without the range of field `id`, both bounds; the
    /// first page.
    pub fn clear_range(&self, id: &str) -> Self {
        let mut next = self.clone();
        next.ranges.remove(id);
        next.page = None;
        next
    }
}

fn invalid(notices: &mut Vec<FinderNotice>, param: &'static str, value: &str) {
    notices.push(FinderNotice::InvalidValue { param, value: clip(value) });
}

/// The forms a date range input accepts, as an HTML `pattern`: the field's
/// own date forms ([`parse_date`] without a time) with a year of any number
/// of digits, `D.M.Y` and `M.Y`, and a year whose last one to three digits
/// are `X`.
pub const DATE_PATTERN: &str =
    r"-?\d{1,9}(-\d{2}(-\d{2})?)?|\d{1,2}\.\d{1,2}\.\d{1,4}|\d{1,2}\.\d{1,4}|\d{3}[Xx]|\d{2}[Xx]{2}|\d[Xx]{3}";

/// The first and last day of a date as a reader types it into a range
/// input: the field's own forms ([`parse_date`]), `D.M.Y` and `M.Y` (day and
/// month of one or two digits), and a year whose last one to three digits
/// are `X` (`185X` the 1850s, `18XX` the 1800s, `X` or `x`). A year may have
/// fewer than four digits: `536` is the year 536, as `0536` is.
pub fn query_date(text: &str) -> Option<(i64, i64)> {
    let text = text.trim();
    let digits = |s: &str, lengths: std::ops::RangeInclusive<usize>| {
        lengths.contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())
    };
    let pieces: Vec<&str> = text.split('.').collect();
    match pieces.as_slice() {
        [d, m, y] if digits(d, 1..=2) && digits(m, 1..=2) && digits(y, 1..=4) => {
            parse_date(&format!("{y:0>4}-{m:0>2}-{d:0>2}"))
        }
        [m, y] if digits(m, 1..=2) && digits(y, 1..=4) => parse_date(&format!("{y:0>4}-{m:0>2}")),
        _ => {
            let xs = text.len() - text.trim_end_matches(['X', 'x']).len();
            if text.len() == 4 && (1..=3).contains(&xs) && digits(&text[..4 - xs], 1..=3) {
                let (first, _) = parse_date(&text.replace(['X', 'x'], "0"))?;
                let (_, last) = parse_date(&text.replace(['X', 'x'], "9"))?;
                Some((first, last))
            } else {
                parse_date(&four_digit_year(text))
            }
        }
    }
}

/// `text` with a year of one to three digits padded to four, the form
/// [`parse_date`] reads: `536` → `0536`, `-44-03` → `-0044-03`.
fn four_digit_year(text: &str) -> String {
    let (sign, rest) = text.strip_prefix('-').map_or(("", text), |rest| ("-", rest));
    let (year, tail) = rest.find('-').map_or((rest, ""), |at| rest.split_at(at));
    if (1..=3).contains(&year.len()) && year.bytes().all(|b| b.is_ascii_digit()) {
        format!("{sign}{year:0>4}{tail}")
    } else {
        text.to_string()
    }
}

/// `text` as a bound of a field of `kind`: a date's earliest day (`upper`
/// false) or latest day ([`query_date`]), or a finite decimal.
fn bound(kind: FieldType, text: &str, upper: bool) -> Option<Bound> {
    let value = match kind {
        FieldType::Date => {
            let (first, last) = query_date(text)?;
            (if upper { last } else { first }) as f64
        }
        _ => text.parse::<f64>().ok().filter(|n| n.is_finite())?,
    };
    Some(Bound { text: text.to_string(), value })
}

#[cfg(test)]
mod tests;
