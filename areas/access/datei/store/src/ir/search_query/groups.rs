//! Grouping a listing's entries by the values of a dimension: where the
//! counted occurrences of a unit lie, and the groups a listing's entries
//! fall into. The semantics are in `docs/architecture/search-index.md`
//! ("Listings and groups").
//!
//! Reading occurrences reads row text and spans: keep it to the rows a
//! value boundary splits ([`DimensionValues::splits`]); any other row lies
//! in the values of its first point.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use rusqlite::Connection;

use super::dimensions::DimensionValues;
use super::error::{Clock, Stop};
use super::results::Routes;
use super::sets::{add_value_splits, occurrence_positions, view_rows, Positions, Row};
use super::{Form, WordMatch};
use crate::ir::ViewId;

/// Per unit of `found`, the groups it lies in ([`groups_of`]): those where
/// its counted occurrences include one of every query word. A row counts
/// in the units of its `unit` (`routes`); a row whose last token crosses
/// into the next unit counts in those of its `last_unit` too, but only
/// through the occurrences ending at that token.
#[allow(clippy::too_many_arguments)]
pub(super) fn unit_values(
    conn: &Connection,
    form: Form,
    words: &[WordMatch],
    view: ViewId,
    found: &[i64],
    dimension: &DimensionValues,
    routes: &Routes,
    clock: &mut Clock,
) -> Result<Vec<Vec<Option<usize>>>, Stop> {
    let rows = view_rows(words, view, clock)?;
    let wanted: HashMap<i64, usize> = found.iter().enumerate().map(|(i, &u)| (u, i)).collect();
    let slots = |r: &Row| {
        let of = |stored: &i64| -> Vec<usize> {
            routes.units(stored).iter().filter_map(|u| wanted.get(u).copied()).collect()
        };
        Slots {
            starts: of(&r.row.unit),
            ends: if r.row.last_unit != r.row.unit {
                of(&r.row.last_unit)
            } else {
                Vec::new()
            },
        }
    };
    // The rows read occurrence by occurrence: a value boundary splits
    // them, or their last token crosses into a unit of `found`, which only
    // a match ending the row counts in.
    let wanted_in = |stored: &i64| routes.units(stored).iter().any(|u| wanted.contains_key(u));
    let ends_in = |r: &Row| r.row.last_unit != r.row.unit && wanted_in(&r.row.last_unit);
    let mut read = BTreeSet::new();
    add_value_splits(&mut read, &rows, dimension, |r| wanted_in(&r.row.unit) || ends_in(r), clock)?;
    read.extend(rows.iter().filter(|r| ends_in(r)).map(|r| r.row.row_id));
    let positions = occurrence_positions(conn, form, words, &read, clock)?;
    let mut values = vec![ValueWords::new(); found.len()];
    let mut buf = Vec::new();
    for r in &rows {
        clock.tick()?;
        let slots = slots(r);
        if !slots.any() {
            continue;
        }
        let places = read.contains(&r.row.row_id).then_some(&positions);
        add_row(r, &slots, places, dimension, &mut values, &mut buf, clock)?;
    }
    let every_word = (1u32 << words.len()) - 1;
    Ok(values.iter().map(|v| groups_of(v, every_word)).collect())
}

/// Per group an entry's counted occurrences lie in — a value's position,
/// `None` for no value — the words they are occurrences of.
pub type ValueWords = BTreeMap<Option<usize>, u32>;

/// Adds `words`, whose occurrence lies in `values` (none: in no value), to
/// `into`.
pub fn add_values(into: &mut ValueWords, values: &[usize], words: u32) {
    if values.is_empty() {
        *into.entry(None).or_default() |= words;
    }
    for &v in values {
        *into.entry(Some(v)).or_default() |= words;
    }
}

/// The groups an entry lies in: those where an occurrence of every query
/// word lies, as the search found the entry itself. An entry whose words
/// meet only across groups lies in none.
pub fn groups_of(placed: &ValueWords, every_word: u32) -> Vec<Option<usize>> {
    placed
        .iter()
        .filter(|&(_, &words)| words == every_word)
        .map(|(&group, _)| group)
        .collect()
}

/// The positions in `found` of the units a row counts in: those it starts
/// in and those its last token crosses into.
struct Slots {
    starts: Vec<usize>,
    ends: Vec<usize>,
}

impl Slots {
    fn any(&self) -> bool {
        !self.starts.is_empty() || !self.ends.is_empty()
    }
}

/// Adds the values of one row, with the words found there, to its units'
/// `values`: those of its first point to the unit it starts in when
/// `positions` is `None`; else, per occurrence, those of the text nodes it
/// lies in to the unit it starts in, and to the unit it crosses into when
/// it ends the row.
fn add_row(
    r: &Row,
    slots: &Slots,
    positions: Option<&Positions>,
    dimension: &DimensionValues,
    values: &mut [ValueWords],
    buf: &mut Vec<usize>,
    clock: &mut Clock,
) -> Result<(), Stop> {
    let (row, file) = (r.row, r.row.file_id.0);
    let Some(positions) = positions else {
        if !slots.starts.is_empty() {
            dimension.values_at(file, row.doc_first, buf);
            for &unit in &slots.starts {
                add_values(&mut values[unit], buf, r.words);
            }
        }
        return Ok(());
    };
    for word in (0..u32::BITS as usize).filter(|i| r.words & (1 << i) != 0) {
        for place in positions.get(&(word, row.row_id)).into_iter().flatten() {
            clock.tick()?;
            dimension.values_over(file, &place.at, buf);
            let ends: &[usize] = if place.ends_row { &slots.ends } else { &[] };
            for &unit in slots.starts.iter().chain(ends) {
                add_values(&mut values[unit], buf, 1 << word);
            }
        }
    }
    Ok(())
}

/// The entries of a listing in one value of its grouping dimension.
pub(super) struct ValueGroup {
    /// The value's position in the dimension's values; `None`: the group
    /// of no value.
    pub value: Option<usize>,
    /// The entries' indices, in entry order.
    pub entries: Vec<usize>,
}

/// The groups of a listing's entries: `placed` holds per entry (in entry
/// order) the groups it lies in ([`groups_of`]). The groups follow the
/// entry order of their first entry; groups with the same first entry, the
/// order of their values; the group of no value is last.
pub(super) fn group_entries(placed: &[Vec<Option<usize>>], clock: &mut Clock) -> Result<Vec<ValueGroup>, Stop> {
    let mut by_value: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    let mut none = Vec::new();
    for (entry, groups) in placed.iter().enumerate() {
        clock.tick()?;
        for &group in groups {
            match group {
                Some(v) => by_value.entry(v).or_default().push(entry),
                None => none.push(entry),
            }
        }
    }
    let mut groups: Vec<ValueGroup> = by_value
        .into_iter()
        .map(|(v, entries)| ValueGroup { value: Some(v), entries })
        .collect();
    groups.sort_by_key(|g| (g.entries[0], g.value));
    if !none.is_empty() {
        groups.push(ValueGroup { value: None, entries: none });
    }
    Ok(groups)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_follow_their_first_entry_then_their_value_and_the_empty_one_last() {
        let placed = vec![
            vec![None],
            vec![Some(2)],
            vec![Some(1), Some(2)],
            vec![Some(0)],
            vec![None],
            vec![],
        ];
        let shape = |g: Vec<ValueGroup>| -> Vec<(Option<usize>, Vec<usize>)> {
            g.into_iter().map(|g| (g.value, g.entries)).collect()
        };
        let g = group_entries(&placed, &mut Clock::new(None)).unwrap();
        assert_eq!(
            shape(g),
            [
                (Some(2), vec![1, 2]),
                (Some(1), vec![2]),
                (Some(0), vec![3]),
                (None, vec![0, 4]),
            ]
        );
        let tied = vec![vec![Some(1), Some(3)]];
        let g = group_entries(&tied, &mut Clock::new(None)).unwrap();
        assert_eq!(shape(g), [(Some(1), vec![0]), (Some(3), vec![0])]);
    }
}
