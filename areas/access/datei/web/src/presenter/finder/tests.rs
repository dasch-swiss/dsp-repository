//! The finder model over a scrambled fixture: twelve units listed in
//! display order, their values stored out of `seq` order.

use std::sync::Arc;

use super::{Bounds, Finder, Query, SortBy};
use crate::ir::fields::FieldType;
use crate::ir::fields_index::{FieldRow, FinderField, UnitRows, ViewRows};
use crate::ir::search_profile::SearchProfile;
use crate::ir::search_strings::TextFolder;
use crate::ir::view_config::{FinderLayout, FinderSettings, Unavailable};

const INF: Option<f64> = None;

fn field(id: &str, kind: FieldType, filterable: bool, sortable: bool) -> FinderField {
    FinderField {
        id: id.into(),
        name: id.to_uppercase(),
        kind,
        collation: (kind == FieldType::Text && (filterable || sortable)).then(|| "de".into()),
        filterable,
        sortable,
        shown: true,
    }
}

fn fields() -> Vec<FinderField> {
    vec![
        field("who", FieldType::Text, true, true),
        field("place", FieldType::Text, true, true),
        field("date", FieldType::Date, false, true),
        field("num", FieldType::Number, false, true),
    ]
}

/// One unit of the fixture: label, `who` and `place` values (their `seq` is
/// the position in the slice), the date range and the number.
struct U {
    label: &'static str,
    who: &'static [&'static str],
    place: &'static [&'static str],
    date: Option<(Option<f64>, Option<f64>)>,
    num: Option<f64>,
}

#[rustfmt::skip]
fn units() -> Vec<U> {
    vec![
        U { label: "Brief an Anna Müller", who: &["Müller", "Zeller"], place: &["Basel"], date: Some((Some(100.0), Some(199.0))), num: Some(5.0) },
        U { label: "Brief an Bernhard", who: &["Bernhard"], place: &["Zürich"], date: Some((Some(500.0), Some(599.0))), num: Some(3.0) },
        U { label: "Anna an Keller", who: &["Müller", "Anna"], place: &["Basel", "Bern"], date: Some((INF, Some(150.0))), num: Some(3.0) },
        U { label: "Notiz", who: &[], place: &[], date: None, num: None },
        U { label: "Brief 5", who: &["Zeller"], place: &["Zürich"], date: Some((Some(160.0), INF)), num: Some(10.0) },
        U { label: "Brief 6", who: &["Bernhard"], place: &["Bern"], date: Some((Some(500.0), Some(599.0))), num: Some(3.0) },
        U { label: "Brief 7", who: &["Anna"], place: &["Basel"], date: Some((Some(100.0), Some(120.0))), num: Some(7.0) },
        U { label: "Brief 8", who: &["Zeller", "Anna"], place: &[], date: Some((Some(100.0), Some(199.0))), num: Some(5.0) },
        U { label: "Brief 9", who: &[], place: &["Zürich"], date: None, num: None },
        U { label: "Brief 10", who: &["Anna"], place: &["Bern"], date: Some((Some(300.0), Some(310.0))), num: Some(1.0) },
        U { label: "Brief 11", who: &["Müller"], place: &["Basel"], date: Some((Some(520.0), Some(530.0))), num: Some(2.0) },
        U { label: "Brief 12", who: &["Bernhard", "Anna"], place: &["Zürich"], date: Some((Some(500.0), Some(599.0))), num: Some(7.0) },
    ]
}

fn text(field: &str, seq: usize, value: &str) -> FieldRow {
    FieldRow {
        field_id: field.into(),
        seq: seq as i64,
        value: value.into(),
        num_lo: None,
        num_hi: None,
    }
}

fn rows(fields_missing: bool) -> ViewRows {
    let units = units()
        .into_iter()
        .enumerate()
        .map(|(n, u)| {
            let mut values = Vec::new();
            for (seq, v) in u.who.iter().enumerate() {
                values.push(text("who", seq, v));
            }
            for (seq, v) in u.place.iter().enumerate() {
                values.push(text("place", seq, v));
            }
            if let Some((lo, hi)) = u.date {
                values.push(FieldRow { num_lo: lo, num_hi: hi, ..text("date", 0, "d") });
            }
            if let Some(num) = u.num {
                values.push(FieldRow {
                    num_lo: Some(num),
                    num_hi: Some(num),
                    ..text("num", 0, &num.to_string())
                });
            }
            values.reverse();
            UnitRows { n, label: u.label.into(), values }
        })
        .collect();
    ViewRows { units, fields_missing }
}

fn finder_with(fields_missing: bool) -> Finder {
    let folder = Arc::new(TextFolder::new(&SearchProfile::default_profile()));
    let settings = FinderSettings {
        label: "Briefe finden".into(),
        page_size: 25,
        unavailable: Unavailable::Disable,
        layout: FinderLayout::Columns,
        free_text: None,
        view_order_label: "View order".into(),
        count_label: None,
    };
    let profile = Arc::new(SearchProfile::default_profile());
    Finder::new(rows(fields_missing), fields(), settings, folder, profile).unwrap()
}

fn finder() -> Finder {
    finder_with(false)
}

fn pick(query: &mut Query, field: &str, values: &[&str]) {
    query
        .values
        .insert(field.into(), values.iter().map(|v| v.to_string()).collect());
}

fn range(query: &mut Query, field: &str, from: Option<f64>, to: Option<f64>) {
    query.ranges.insert(field.into(), Bounds { from, to });
}

fn sort(field: &str, descending: bool) -> Query {
    Query {
        sort: Some(SortBy { field: field.into(), descending }),
        ..Query::default()
    }
}

fn all() -> Vec<usize> {
    (0..12).collect()
}

#[test]
fn an_empty_query_finds_every_unit_in_display_order() {
    let f = finder();
    assert_eq!(f.find(&Query::default()), all());
    assert_eq!(f.units().len(), 12);
    assert_eq!(f.units()[3].label, "Notiz");
    assert_eq!(f.units()[3].n, 3);
}

#[test]
fn values_are_or_within_a_field_and_and_across_fields() {
    let f = finder();
    let mut q = Query::default();
    pick(&mut q, "who", &["Zeller", "Bernhard"]);
    assert_eq!(f.find(&q), [0, 1, 4, 5, 7, 11]);
    pick(&mut q, "place", &["Zürich"]);
    assert_eq!(f.find(&q), [1, 4, 11]);
}

#[test]
fn an_unknown_field_or_value_selects_nothing() {
    let f = finder();
    let mut q = Query::default();
    pick(&mut q, "who", &["Nobody"]);
    pick(&mut q, "nowhere", &["x"]);
    pick(&mut q, "date", &["x"]);
    assert_eq!(f.find(&q), all());
}

#[test]
fn a_range_matches_a_unit_with_a_value_that_overlaps_it() {
    let f = finder();
    let mut q = Query::default();
    range(&mut q, "date", Some(200.0), Some(400.0));
    // (160, open) reaches 200; (300, 310) lies inside.
    assert_eq!(f.find(&q), [4, 9]);
    range(&mut q, "date", Some(600.0), None);
    assert_eq!(f.find(&q), [4]);
    range(&mut q, "date", None, Some(99.0));
    assert_eq!(f.find(&q), [2]);
}

#[test]
fn range_bounds_are_inclusive_and_a_whole_year_is_its_last_day() {
    let f = finder();
    let mut q = Query::default();
    range(&mut q, "date", Some(500.0), Some(599.0));
    assert_eq!(f.find(&q), [1, 4, 5, 10, 11]);
    range(&mut q, "date", Some(599.0), Some(599.0));
    assert_eq!(f.find(&q), [1, 4, 5, 11]);
    range(&mut q, "date", Some(600.0), None);
    assert_eq!(f.find(&q), [4]);
    range(&mut q, "date", None, Some(500.0));
    assert!(f.find(&q).contains(&1));
    range(&mut q, "date", None, Some(499.0));
    assert!(!f.find(&q).contains(&1));
}

#[test]
fn undated_units_are_left_out_only_when_a_bound_is_set() {
    let f = finder();
    let mut q = Query::default();
    range(&mut q, "date", None, None);
    assert_eq!(f.find(&q), all());
    range(&mut q, "date", Some(0.0), None);
    let found = f.find(&q);
    assert!(!found.contains(&3) && !found.contains(&8));
    assert_eq!(found.len(), 10);
}

#[test]
fn a_number_range_is_inclusive() {
    let f = finder();
    let mut q = Query::default();
    range(&mut q, "num", Some(3.0), Some(5.0));
    assert_eq!(f.find(&q), [0, 1, 2, 5, 7]);
    range(&mut q, "num", None, Some(1.0));
    assert_eq!(f.find(&q), [9]);
}

#[test]
fn ranges_combine_with_values() {
    let f = finder();
    let mut q = Query::default();
    pick(&mut q, "who", &["Anna"]);
    range(&mut q, "num", Some(5.0), None);
    pick(&mut q, "place", &["Basel", "Bern"]);
    assert_eq!(f.find(&q), [6]);
}

#[test]
fn values_are_listed_in_collation_order() {
    let f = finder();
    let list = |id: &str| -> Vec<String> { f.value_list(id).iter().map(|v| v.value.clone()).collect() };
    assert_eq!(list("who"), ["Anna", "Bernhard", "Müller", "Zeller"]);
    assert_eq!(list("place"), ["Basel", "Bern", "Zürich"]);
    assert!(f.value_list("date").is_empty());
}

#[test]
fn a_value_is_available_when_the_other_fields_selections_keep_a_unit_holding_it() {
    let f = finder();
    let mut q = Query::default();
    pick(&mut q, "place", &["Zürich"]);
    assert_eq!(f.availability("who", &q), [true, true, false, true]);
    // The field's own selection does not restrict its own values.
    assert_eq!(f.availability("place", &q), [true, true, true]);
}

#[test]
fn availability_counts_the_ranges() {
    let f = finder();
    let mut q = Query::default();
    // Only unit 4 (Zeller, Zürich) reaches past 600.
    range(&mut q, "date", Some(600.0), None);
    assert_eq!(f.availability("who", &q), [false, false, false, true]);
    assert_eq!(f.availability("place", &q), [false, false, true]);
    range(&mut q, "date", Some(100.0), Some(120.0));
    // Units 0, 2, 6, 7 overlap; Bernhard has none of them.
    assert_eq!(f.availability("who", &q), [true, false, true, true]);
}

#[test]
fn a_fields_own_selection_does_not_restrict_its_own_values_under_a_range() {
    let f = finder();
    let mut q = Query::default();
    range(&mut q, "date", Some(600.0), None);
    pick(&mut q, "who", &["Bernhard"]);
    // Bernhard stays a choice; Zeller, found by the range, is not narrowed away by it.
    assert_eq!(f.availability("who", &q), [false, true, false, true]);
}

#[test]
fn availability_is_or_within_the_other_field_and_and_across_fields() {
    let f = finder();
    let mut q = Query::default();
    pick(&mut q, "who", &["Müller", "Zeller"]);
    // Units 0, 2, 4, 7, 10: Basel, Bern, Zürich all remain.
    assert_eq!(f.availability("place", &q), [true, true, true]);
    pick(&mut q, "who", &["Zeller"]);
    // Units 0, 4, 7: Basel, Zürich.
    assert_eq!(f.availability("place", &q), [true, false, true]);
}

#[test]
fn a_selected_value_is_always_available() {
    let f = finder();
    let mut q = Query::default();
    pick(&mut q, "place", &["Basel"]);
    assert_eq!(f.availability("who", &q), [true, false, true, true]);
    pick(&mut q, "who", &["Bernhard"]);
    // No unit holds Bernhard and Basel; each stays a choice.
    assert_eq!(f.availability("who", &q), [true, true, true, true]);
    pick(&mut q, "place", &["Basel"]);
    assert_eq!(f.availability("place", &q), [true, true, true]);
    q.values.remove("place");
    assert_eq!(f.availability("place", &q), [false, true, true]);
    pick(&mut q, "place", &["Basel", "Bern"]);
    assert_eq!(f.availability("place", &q), [true, true, true]);
}

#[test]
fn values_narrow_by_the_words_prefixing_their_tokens() {
    let f = finder();
    assert_eq!(f.narrow_values("who", ""), [0, 1, 2, 3]);
    assert_eq!(f.narrow_values("who", " ,; "), [0, 1, 2, 3]);
    assert_eq!(f.narrow_values("who", "mü"), [2]);
    assert_eq!(f.narrow_values("who", "z"), [3]);
    assert_eq!(f.narrow_values("who", "z m"), Vec::<usize>::new());
    assert_eq!(f.narrow_values("place", "ZÜR"), [2]);
}

#[test]
fn a_number_orders_ascending_and_descending_with_ties_in_display_order() {
    let f = finder();
    assert_eq!(f.find(&sort("num", false)), [9, 10, 1, 2, 5, 0, 7, 6, 11, 4, 3, 8]);
    assert_eq!(f.find(&sort("num", true)), [4, 6, 11, 0, 7, 1, 2, 5, 10, 9, 3, 8]);
}

#[test]
fn a_date_orders_by_earliest_start_then_earliest_end_with_open_ends() {
    let f = finder();
    // An open start is first ascending; an open end sorts as +infinity.
    assert_eq!(f.find(&sort("date", false)), [2, 6, 0, 7, 4, 9, 1, 5, 11, 10, 3, 8]);
    assert_eq!(f.find(&sort("date", true)), [10, 1, 5, 11, 9, 4, 0, 7, 6, 2, 3, 8]);
}

#[test]
fn a_text_field_orders_by_its_first_value_in_its_collation() {
    let f = finder();
    // Unit 2 holds Anna at seq 1, Müller at seq 0: it sorts as Müller.
    assert_eq!(f.find(&sort("who", false)), [6, 9, 1, 5, 11, 0, 2, 10, 4, 7, 3, 8]);
    assert_eq!(f.find(&sort("who", true)), [4, 7, 0, 2, 10, 1, 5, 11, 6, 9, 3, 8]);
}

#[test]
fn the_order_applies_to_the_narrowed_units() {
    let f = finder();
    let mut q = sort("num", false);
    pick(&mut q, "who", &["Anna"]);
    assert_eq!(f.find(&q), [9, 2, 7, 6, 11]);
    q.sort.as_mut().unwrap().descending = true;
    assert_eq!(f.find(&q), [6, 11, 7, 2, 9]);
}

#[test]
fn an_unknown_sort_field_keeps_display_order() {
    let f = finder();
    assert_eq!(f.find(&sort("nothing", true)), all());
}

#[test]
fn a_value_is_read_back_in_document_order() {
    let f = finder();
    assert_eq!(f.values("who", 2), ["Müller", "Anna"]);
    assert!(f.values("who", 3).is_empty());
}

#[test]
fn a_view_without_built_fields_is_labels_only() {
    let f = finder_with(true);
    assert_eq!(f.fields().count(), 0);
    assert_eq!(f.units().len(), 12);
    let mut q = sort("num", true);
    pick(&mut q, "who", &["Anna"]);
    range(&mut q, "num", Some(100.0), None);
    assert_eq!(f.find(&q), all());
    assert!(f.value_list("who").is_empty());
    assert!(f.availability("who", &q).is_empty());
}

#[test]
fn the_settings_are_kept() {
    let f = finder();
    assert_eq!(f.settings().label, "Briefe finden");
    assert_eq!(f.settings().page_size, 25);
}

/// A chip query finding the units at `at`.
fn chips(at: &[usize]) -> Query {
    Query { text: Some(at.iter().copied().collect()), ..Query::default() }
}

#[test]
fn the_chips_units_are_anded_with_values_and_ranges() {
    let f = finder();
    let mut q = chips(&[0, 1, 4, 5, 9]);
    assert_eq!(f.find(&q), [0, 1, 4, 5, 9]);
    pick(&mut q, "who", &["Zeller", "Bernhard"]);
    assert_eq!(f.find(&q), [0, 1, 4, 5]);
    range(&mut q, "date", Some(150.0), Some(520.0));
    // Unit 0 (100-199) and 4 (160-open) overlap; 1 and 5 (500-599) too.
    assert_eq!(f.find(&q), [0, 1, 4, 5]);
    range(&mut q, "date", Some(300.0), Some(400.0));
    assert_eq!(f.find(&q), [4]);
}

#[test]
fn the_chips_units_are_read_by_position_not_by_index() {
    let f = finder();
    assert_eq!(f.find(&chips(&[7, 99])), [7]);
}

#[test]
fn availability_counts_the_chips_units() {
    let f = finder();
    let list: Vec<&str> = f.value_list("place").iter().map(|v| v.value.as_str()).collect();
    assert_eq!(list, ["Basel", "Bern", "Zürich"]);
    // Units 1, 4 and 8 are the ones in Zürich; unit 6 is in Basel only.
    assert_eq!(f.availability("place", &chips(&[6])), [true, false, false]);
    assert_eq!(f.availability("place", &chips(&[8])), [false, false, true]);
}

#[test]
fn chips_that_find_no_unit_leave_only_the_selected_values_available() {
    let f = finder();
    let mut q = chips(&[]);
    assert_eq!(f.find(&q), Vec::<usize>::new());
    assert_eq!(f.availability("who", &q), [false; 4]);
    pick(&mut q, "who", &["Anna"]);
    assert_eq!(f.availability("who", &q), [true, false, false, false]);
}
