//! The finder: a view's units narrowed by selected values and
//! ranges and free-text chips, and ordered by a field. Everything is read
//! once when the presenter starts (`datei-server` loads it); a request is
//! set operations over that model, except that its chips are answered by
//! the reader search.

use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use icu_collator::options::CollatorOptions;
use icu_collator::Collator;
use icu_locale_core::Locale;

use crate::ir::fields::FieldType;
use crate::ir::fields_index::{FieldRow, FinderField, ViewRows};
use crate::ir::indexes::NameFolder;
use crate::ir::search_profile::SearchProfile;
use crate::ir::view_config::FinderSettings;
use crate::ir::IrError;

pub mod chips;
pub mod page;
pub mod request;
#[cfg(test)]
mod tests;

pub use chips::{ChipNotice, ChipOutcome};
pub use page::{finder_panel, panel_notices};
pub use request::{ChipRefusal, FinderNotice, FinderRequest};

/// A project's finders, by view name, loaded once when the presenter starts.
pub struct ProjectFinders {
    pub views: HashMap<String, Finder>,
}

impl ProjectFinders {
    /// The finders by view name; `None` when there is none.
    pub fn new(views: HashMap<String, Finder>) -> Option<Self> {
        (!views.is_empty()).then_some(ProjectFinders { views })
    }

    pub fn view(&self, name: &str) -> Option<&Finder> {
        self.views.get(name)
    }
}

/// A unit as the finder lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unit {
    /// The unit's position in display order, as `/chunk/{n}` names it.
    pub n: usize,
    pub label: String,
}

/// A set of units, by position.
#[derive(Clone)]
struct UnitSet {
    words: Vec<u64>,
}

impl UnitSet {
    fn empty(len: usize) -> Self {
        UnitSet { words: vec![0; len.div_ceil(64)] }
    }

    fn full(len: usize) -> Self {
        let mut set = UnitSet { words: vec![u64::MAX; len.div_ceil(64)] };
        if !len.is_multiple_of(64) {
            *set.words.last_mut().expect("a partial word") = (1u64 << (len % 64)) - 1;
        }
        set
    }

    fn insert(&mut self, unit: usize) {
        self.words[unit / 64] |= 1 << (unit % 64);
    }

    fn contains(&self, unit: usize) -> bool {
        self.words[unit / 64] & (1 << (unit % 64)) != 0
    }

    fn and(&mut self, other: &UnitSet) {
        for (a, b) in self.words.iter_mut().zip(&other.words) {
            *a &= b;
        }
    }

    fn or(&mut self, other: &UnitSet) {
        for (a, b) in self.words.iter_mut().zip(&other.words) {
            *a |= b;
        }
    }

    fn intersects(&self, other: &UnitSet) -> bool {
        self.words.iter().zip(&other.words).any(|(a, b)| a & b != 0)
    }
}

/// One distinct value of a text field; its tokens and units are kept only
/// when the field is filterable.
pub struct TextValue {
    pub value: String,
    tokens: Vec<String>,
    units: UnitSet,
}

/// What a field holds, by unit.
enum Held {
    /// A text field: its distinct values in collation order (empty without
    /// a collation).
    Text { list: Vec<TextValue> },
    /// A date or number field: each unit's `(lo, hi)` ranges, an open bound
    /// read as −∞ or +∞.
    Range { ranges: Vec<Vec<(f64, f64)>> },
}

/// Units by a sortable field, both ways; units without a value last.
struct Order {
    asc: Vec<usize>,
    desc: Vec<usize>,
}

struct FieldModel {
    def: FinderField,
    /// Per unit, the values as stored, in `seq` order.
    values: Vec<Vec<String>>,
    held: Held,
    order: Option<Order>,
}

/// A view's finder.
pub struct Finder {
    settings: FinderSettings,
    folder: Arc<NameFolder>,
    pub profile: Arc<SearchProfile>,
    units: Vec<Unit>,
    fields: Vec<FieldModel>,
}

/// A range of a date or number field, as day numbers or numbers; an absent
/// bound is open.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Bounds {
    pub from: Option<f64>,
    pub to: Option<f64>,
}

/// How a request orders the units.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SortBy {
    pub field: String,
    pub descending: bool,
}

/// What a request narrows and orders by. Unknown fields and values are
/// ignored.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Query {
    /// Selected values, by text field id.
    pub values: HashMap<String, Vec<String>>,
    /// Ranges, by date or number field id.
    pub ranges: HashMap<String, Bounds>,
    /// `None` is display order.
    pub sort: Option<SortBy>,
    /// The positions (`Unit::n`) of the units the chips find; `None` when
    /// they narrow nothing. Set from the chips' answer, not parsed.
    pub text: Option<BTreeSet<usize>>,
}

impl Finder {
    /// Build the model. A view whose fields were never built
    /// (`rows.fields_missing`) keeps its labels only.
    pub fn new(
        rows: ViewRows,
        fields: Vec<FinderField>,
        settings: FinderSettings,
        folder: Arc<NameFolder>,
        profile: Arc<SearchProfile>,
    ) -> Result<Self, IrError> {
        let fields = if rows.fields_missing { Vec::new() } else { fields };
        let units: Vec<Unit> = rows.units.iter().map(|u| Unit { n: u.n, label: u.label.clone() }).collect();
        let mut models = Vec::new();
        for def in fields {
            let per_unit: Vec<Vec<&FieldRow>> = rows
                .units
                .iter()
                .map(|u| {
                    let mut own: Vec<&FieldRow> = u.values.iter().filter(|r| r.field_id == def.id).collect();
                    own.sort_by_key(|r| r.seq);
                    own
                })
                .collect();
            models.push(field_model(def, &per_unit, &folder)?);
        }
        Ok(Finder { settings, folder, profile, units, fields: models })
    }

    pub fn settings(&self) -> &FinderSettings {
        &self.settings
    }

    /// The project's search profile, which free-text chips are read with.
    pub fn profile(&self) -> &SearchProfile {
        &self.profile
    }

    /// The units in display order.
    pub fn units(&self) -> &[Unit] {
        &self.units
    }

    /// The fields, in the order declared.
    pub fn fields(&self) -> impl Iterator<Item = &FinderField> {
        self.fields.iter().map(|f| &f.def)
    }

    /// The values `unit` (a position in [`Finder::units`]) holds of the
    /// field `id`, in document order.
    pub fn values(&self, id: &str, unit: usize) -> &[String] {
        self.field(id).map_or(&[], |f| &f.values[unit])
    }

    /// The lowest and highest finite bound the units hold of the date or
    /// number field `id`; `None` without one.
    pub fn span(&self, id: &str) -> Option<(f64, f64)> {
        let Some(FieldModel { held: Held::Range { ranges }, .. }) = self.field(id) else {
            return None;
        };
        let bounds = ranges.iter().flatten().flat_map(|&(lo, hi)| [lo, hi]);
        let finite: Vec<f64> = bounds.filter(|b| b.is_finite()).collect();
        let low = finite.iter().copied().reduce(f64::min)?;
        let high = finite.iter().copied().reduce(f64::max)?;
        Some((low, high))
    }

    /// The distinct values of a filterable text field, in its collation.
    pub fn value_list(&self, id: &str) -> &[TextValue] {
        match self.field(id) {
            Some(FieldModel { def, held: Held::Text { list, .. }, .. }) if def.filterable => list,
            _ => &[],
        }
    }

    /// The indexes into [`Finder::value_list`] of the values each word of
    /// `term` prefixes a token of, in collation order; every value when the
    /// term folds to no tokens.
    pub fn narrow_values(&self, id: &str, term: &str) -> Vec<usize> {
        let words = self.folder.fold(term);
        self.value_list(id)
            .iter()
            .enumerate()
            .filter(|(_, v)| prefixes_all(&words, &v.tokens))
            .map(|(i, _)| i)
            .collect()
    }

    /// The positions of the units the query finds, in the order it asks.
    pub fn find(&self, query: &Query) -> Vec<usize> {
        let len = self.units.len();
        let mut found = UnitSet::full(len);
        if let Some(text) = self.text_units(query) {
            found.and(&text);
        }
        for field in &self.fields {
            if let Some(selected) = field.selected(query) {
                found.and(&selected);
            }
            field.ranged(query, &mut found);
        }
        let order = query
            .sort
            .as_ref()
            .and_then(|s| Some((self.field(&s.field)?.order.as_ref()?, s.descending)));
        match order {
            Some((order, false)) => keep(&order.asc, &found),
            Some((order, true)) => keep(&order.desc, &found),
            None => (0..len).filter(|u| found.contains(*u)).collect(),
        }
    }

    /// For each value of [`Finder::value_list`] of the field `id`, whether
    /// choosing it can combine with what the query selects in the other
    /// fields, with the units its ranges find and with the units its chips
    /// find (OR within a field, AND across fields, ranges and chips). A
    /// field's own selection does not restrict its own values; a value the
    /// query selects is always available.
    pub fn availability(&self, id: &str, query: &Query) -> Vec<bool> {
        let list = self.value_list(id);
        let mut others = UnitSet::full(self.units.len());
        if let Some(text) = self.text_units(query) {
            others.and(&text);
        }
        for field in &self.fields {
            if field.def.id != id {
                if let Some(selected) = field.selected(query) {
                    others.and(&selected);
                }
            }
            field.ranged(query, &mut others);
        }
        let chosen = query.values.get(id);
        list.iter()
            .map(|v| chosen.is_some_and(|c| c.contains(&v.value)) || v.units.intersects(&others))
            .collect()
    }

    /// The units the query's chips find; `None` when they narrow nothing.
    fn text_units(&self, query: &Query) -> Option<UnitSet> {
        let text = query.text.as_ref()?;
        let mut set = UnitSet::empty(self.units.len());
        for (at, unit) in self.units.iter().enumerate() {
            if text.contains(&unit.n) {
                set.insert(at);
            }
        }
        Some(set)
    }

    fn field(&self, id: &str) -> Option<&FieldModel> {
        self.fields.iter().find(|f| f.def.id == id)
    }
}

/// The units of `order` that are in `found`.
fn keep(order: &[usize], found: &UnitSet) -> Vec<usize> {
    order.iter().copied().filter(|u| found.contains(*u)).collect()
}

/// Every word prefixes some token.
fn prefixes_all(words: &[String], tokens: &[String]) -> bool {
    words.iter().all(|w| tokens.iter().any(|t| t.starts_with(w.as_str())))
}

impl FieldModel {
    /// Leaves in `found` the units with a range of a date or number field
    /// that overlaps the query's bounds on it; nothing changes when the
    /// query sets no bound.
    fn ranged(&self, query: &Query, found: &mut UnitSet) {
        let (Held::Range { ranges }, Some(bounds)) = (&self.held, query.ranges.get(&self.def.id)) else {
            return;
        };
        if bounds.from.is_none() && bounds.to.is_none() {
            return;
        }
        let from = bounds.from.unwrap_or(f64::NEG_INFINITY);
        let to = bounds.to.unwrap_or(f64::INFINITY);
        for (unit, own) in ranges.iter().enumerate() {
            if !own.iter().any(|(lo, hi)| *lo <= to && *hi >= from) {
                found.words[unit / 64] &= !(1 << (unit % 64));
            }
        }
    }

    /// The units holding any selected value of a filterable text field; `None`
    /// when the query selects no value of it.
    pub fn selected(&self, query: &Query) -> Option<UnitSet> {
        let Held::Text { list, .. } = &self.held else {
            return None;
        };
        if !self.def.filterable {
            return None;
        }
        let chosen = query.values.get(&self.def.id)?;
        let mut union: Option<UnitSet> = None;
        for value in list.iter().filter(|v| chosen.contains(&v.value)) {
            match &mut union {
                Some(set) => set.or(&value.units),
                None => union = Some(value.units.clone()),
            }
        }
        union
    }
}

fn field_model(def: FinderField, per_unit: &[Vec<&FieldRow>], folder: &NameFolder) -> Result<FieldModel, IrError> {
    let values: Vec<Vec<String>> = per_unit
        .iter()
        .map(|own| own.iter().map(|r| r.value.clone()).collect())
        .collect();
    let (held, order) = match def.kind {
        FieldType::Text => {
            let (list, held, ranks) = text_values(&def, &values, folder)?;
            let order = def.sortable.then(|| {
                let keys: Vec<Option<usize>> = held.iter().map(|own| own.first().map(|i| ranks[*i])).collect();
                order_units(&keys, |a, b| a.cmp(b))
            });
            (Held::Text { list }, order)
        }
        FieldType::Date | FieldType::Number => {
            let ranges: Vec<Vec<(f64, f64)>> = per_unit
                .iter()
                .map(|own| {
                    own.iter()
                        .map(|r| (r.num_lo.unwrap_or(f64::NEG_INFINITY), r.num_hi.unwrap_or(f64::INFINITY)))
                        .collect()
                })
                .collect();
            let order = def.sortable.then(|| {
                let keys: Vec<Option<(f64, f64)>> = ranges
                    .iter()
                    .map(|own| own.iter().copied().min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1))))
                    .collect();
                if def.kind == FieldType::Date {
                    order_units(&keys, |a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)))
                } else {
                    order_units(&keys, |a, b| a.0.total_cmp(&b.0))
                }
            });
            (Held::Range { ranges }, order)
        }
    };
    Ok(FieldModel { def, values, held, order })
}

/// A text field's distinct values in collation order, each unit's indexes
/// into them, and each value's collation rank (equal under the collation,
/// equal rank). Empty without a collation.
#[allow(clippy::type_complexity)]
fn text_values(
    def: &FinderField,
    values: &[Vec<String>],
    folder: &NameFolder,
) -> Result<(Vec<TextValue>, Vec<Vec<usize>>, Vec<usize>), IrError> {
    let Some(collation) = &def.collation else {
        return Ok((Vec::new(), vec![Vec::new(); values.len()], Vec::new()));
    };
    let locale: Locale = collation.parse().map_err(|_| {
        IrError::InvalidConfig(format!("finder field {:?}: the collation {collation:?} is no locale", def.id))
    })?;
    let collator = Collator::try_new((&locale).into(), CollatorOptions::default())
        .map_err(|e| IrError::InvalidConfig(format!("finder field {:?}: no collation: {e}", def.id)))?;
    let mut distinct: Vec<&String> = values.iter().flatten().collect();
    distinct.sort();
    distinct.dedup();
    distinct.sort_by(|a, b| collator.compare(a, b).then_with(|| a.cmp(b)));
    let mut ranks = Vec::with_capacity(distinct.len());
    for (i, value) in distinct.iter().enumerate() {
        let rank = match i.checked_sub(1) {
            Some(prev) if collator.compare(distinct[prev], value) == Ordering::Equal => ranks[prev],
            _ => i,
        };
        ranks.push(rank);
    }
    let at: HashMap<&String, usize> = distinct.iter().enumerate().map(|(i, v)| (*v, i)).collect();
    let held: Vec<Vec<usize>> = values.iter().map(|own| own.iter().map(|v| at[v]).collect()).collect();
    let mut list: Vec<TextValue> = distinct
        .iter()
        .map(|v| TextValue {
            value: (*v).clone(),
            tokens: if def.filterable { folder.fold(v) } else { Vec::new() },
            units: UnitSet::empty(if def.filterable { values.len() } else { 0 }),
        })
        .collect();
    if def.filterable {
        for (unit, own) in held.iter().enumerate() {
            for i in own {
                list[*i].units.insert(unit);
            }
        }
    }
    Ok((list, held, ranks))
}

/// The units ascending and descending by their key; equal keys keep
/// display order both ways, units without a key come last both ways.
fn order_units<K>(keys: &[Option<K>], cmp: impl Fn(&K, &K) -> Ordering) -> Order {
    let present = |keys: &[Option<K>]| -> Vec<usize> { (0..keys.len()).filter(|u| keys[*u].is_some()).collect() };
    let key = |u: usize| keys[u].as_ref().expect("a unit with a key");
    let mut asc = present(keys);
    asc.sort_by(|a, b| cmp(key(*a), key(*b)));
    let mut desc = present(keys);
    desc.sort_by(|a, b| cmp(key(*b), key(*a)));
    let missing: Vec<usize> = (0..keys.len()).filter(|u| keys[*u].is_none()).collect();
    asc.extend(&missing);
    desc.extend(&missing);
    Order { asc, desc }
}
