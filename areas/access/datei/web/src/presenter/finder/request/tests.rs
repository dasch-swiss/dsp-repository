//! Reading and writing the finder's URL against a small view.

use std::sync::Arc;

use super::*;
use crate::ir::fields_index::{FieldRow, FinderField, UnitRows, ViewRows};
use crate::ir::search_profile::SearchProfile;
use crate::ir::search_query::{parse, Notice, ParseOutcome, Wildcard};
use crate::ir::search_strings::TextFolder;
use crate::ir::view_config::{FinderLayout, FinderSettings, Unavailable};
use crate::presenter::search_service::{chip_phrase, chip_switches};
use crate::presenter::search_url::MAX_PAIRS;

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

fn row(field_id: &str, value: &str, lo: Option<f64>, hi: Option<f64>) -> FieldRow {
    FieldRow {
        field_id: field_id.into(),
        seq: 0,
        value: value.into(),
        num_lo: lo,
        num_hi: hi,
    }
}

/// `who` and `place` filter, `note` is text that is not filterable, `date`
/// and `num` filter by range, `cost` is a number that is not filterable.
fn finder() -> Finder {
    let fields = vec![
        field("who", FieldType::Text, true, true),
        field("place", FieldType::Text, true, false),
        field("note", FieldType::Text, false, false),
        field("date", FieldType::Date, true, true),
        field("num", FieldType::Number, true, false),
        field("cost", FieldType::Number, false, false),
    ];
    let units = ["Anna", "Bernhard", "Zeller"]
        .iter()
        .enumerate()
        .map(|(n, who)| UnitRows {
            n,
            label: format!("Brief {n}"),
            values: vec![row("who", who, None, None), row("place", "Basel", None, None)],
        })
        .collect();
    let folder = Arc::new(TextFolder::new(&SearchProfile::default_profile()));
    let settings = FinderSettings {
        label: "Briefe".into(),
        page_size: 25,
        unavailable: Unavailable::Disable,
        layout: FinderLayout::Columns,
        free_text: Some("Text".into()),
        view_order_label: "View order".into(),
        count_label: None,
    };
    let rows = ViewRows { units, fields_missing: false };
    let profile = Arc::new(SearchProfile::default_profile());
    Finder::new(rows, fields, settings, folder, profile).unwrap()
}

fn read(raw: &str) -> (FinderRequest, Vec<FinderNotice>) {
    FinderRequest::parse(raw, &finder())
}

fn clean(raw: &str) -> FinderRequest {
    let (request, notices) = read(raw);
    assert!(notices.is_empty(), "{raw}: {notices:?}");
    request
}

fn invalid(param: &'static str, value: &str) -> FinderNotice {
    FinderNotice::InvalidValue { param, value: value.into() }
}

#[test]
fn a_state_round_trips_through_its_canonical_query() {
    let raw = "find.from.date=1849-03&find.to.date=1855&find.from.num=2.5&find.sort=who&find.dir=desc\
               &find.page=3&find.q.who=ber&find.p.place=2&find.f.who=Anna&find.f.who=Zeller&find.f.place=Basel";
    let request = clean(raw);
    assert_eq!(request.page.map(|p| p.get()), Some(3));
    assert_eq!(request.value_page["place"].get(), 2);
    assert_eq!(request.narrow["who"], "ber");
    assert_eq!(request.values["who"].len(), 2);
    let query = request.to_query();
    assert_eq!(clean(&query), request);
    assert_eq!(clean(&query).to_query(), query);
}

#[test]
fn hidden_filters_round_trip_before_the_selections() {
    let request = clean("find.f.who=Anna&find.filters=hide&find.page=2");
    assert!(request.filters_hidden);
    assert_eq!(request.to_query(), "find.page=2&find.filters=hide&find.f.who=Anna");
    assert_eq!(clean(&request.to_query()), request);
    assert_eq!(request.with_filters_hidden(false).to_query(), "find.page=2&find.f.who=Anna");
}

#[test]
fn another_filters_value_is_ignored_with_a_notice() {
    let (request, notices) = read("find.filters=bogus");
    assert_eq!(notices, [invalid("find.filters", "bogus")]);
    assert_eq!(request.to_query(), "");
}

#[test]
fn the_narrowing_count_adds_chips_values_and_range_bounds() {
    let request = clean(
        "find.text=Basel&find.text=Bern&find.f.who=Anna&find.f.who=Zeller&find.f.place=Basel\
         &find.from.num=1&find.to.num=9&find.from.date=1850&find.sort=who&find.page=2&find.q.who=ber",
    );
    assert_eq!(request.narrowing_count(), 2 + 3 + 3);
    assert_eq!(FinderRequest::default().narrowing_count(), 0);
}

#[test]
fn the_default_state_has_an_empty_query() {
    assert_eq!(clean("").to_query(), "");
    assert_eq!(clean("").query(), Query::default());
}

#[test]
fn selections_are_written_last_in_a_fixed_order() {
    let request = clean("find.f.place=Basel&find.f.who=Zeller&find.sort=who&find.f.who=Anna&find.page=2&find.to.num=9");
    assert_eq!(
        request.to_query(),
        "find.to.num=9&find.sort=who&find.page=2&find.f.place=Basel&find.f.who=Anna&find.f.who=Zeller"
    );
}

#[test]
fn empty_values_are_absent_without_a_notice() {
    let request = clean(
        "find.sort=&find.dir=&find.page=&find.from.date=&find.to.date=&find.from.num=&find.to.num=&find.q.who=&find.p.who=&find.f.who=&find.f.place=&find.filters=",
    );
    assert_eq!(request, FinderRequest::default());
}

#[test]
fn the_first_value_of_a_single_parameter_decides() {
    let request = clean("find.sort=who&find.sort=&find.from.num=1&find.from.num=&find.page=2&find.page=3");
    assert_eq!(request.ranges["num"].from.as_ref().unwrap().value, 1.0);
    assert_eq!(request.page.map(|p| p.get()), Some(2));
    let (request, notices) = read("find.sort=&find.sort=who");
    assert!(request.sort.is_none() && notices.is_empty());
}

#[test]
fn the_first_value_page_is_the_default() {
    let request = clean("find.p.who=1");
    assert_eq!(request, FinderRequest::default());
}

#[test]
fn the_first_page_of_units_is_kept_when_asked_for() {
    let request = clean("find.page=1");
    assert_eq!(request.to_query(), "find.page=1");
    assert_eq!(request.on_page(3).on_page(1), request);
}

#[test]
fn unknown_fields_are_reported_once_each() {
    let (request, notices) = read("find.f.nobody=x&find.f.nobody=y&find.from.nobody=1&find.q.nobody=a&find.p.nobody=2");
    assert_eq!(request, FinderRequest::default());
    assert_eq!(notices, [FinderNotice::FilterUnknown("nobody".into())]);
}

#[test]
fn a_field_of_the_wrong_kind_or_not_filterable_is_unknown() {
    for raw in [
        "find.f.date=x",
        "find.f.note=x",
        "find.from.who=1",
        "find.to.place=1",
        "find.from.cost=1",
        "find.q.date=x",
        "find.p.num=2",
        "find.q.note=x",
    ] {
        let (request, notices) = read(raw);
        assert_eq!(request, FinderRequest::default(), "{raw}");
        assert_eq!(notices.len(), 1, "{raw}");
        assert!(matches!(notices[0], FinderNotice::FilterUnknown(_)), "{raw}");
    }
}

#[test]
fn an_unknown_value_is_reported_and_dropped() {
    let (request, notices) = read("find.f.who=Anna&find.f.who=Nobody");
    assert_eq!(request.values["who"].len(), 1);
    assert_eq!(
        notices,
        [FinderNotice::FilterValueUnknown { filter: "who".into(), value: "Nobody".into() }]
    );
}

#[test]
fn what_cannot_be_read_is_an_invalid_value() {
    let (request, notices) = read(
        "find.sort=nobody&find.dir=up&find.page=0&find.p.who=x&find.from.date=soon&find.to.date=1849-13&find.from.num=abc&find.to.num=inf",
    );
    assert_eq!(request, FinderRequest::default());
    assert_eq!(
        notices,
        [
            invalid("find.dir", "up"),
            invalid("find.sort", "nobody"),
            invalid("find.page", "0"),
            invalid("find.p", "x"),
            invalid("find.from", "soon"),
            invalid("find.to", "1849-13"),
            invalid("find.from", "abc"),
            invalid("find.to", "inf"),
        ]
    );
}

#[test]
fn a_field_that_cannot_sort_is_an_invalid_sort() {
    let (request, notices) = read("find.sort=place");
    assert!(request.sort.is_none());
    assert_eq!(notices, [invalid("find.sort", "place")]);
}

#[test]
fn dir_orders_the_sort() {
    let sort = clean("find.sort=date&find.dir=desc").sort.unwrap();
    assert_eq!((sort.field.as_str(), sort.descending), ("date", true));
    let sort = clean("find.sort=date&find.dir=asc").sort.unwrap();
    assert!(!sort.descending);
    assert_eq!(clean("find.dir=desc").to_query(), "");
}

#[test]
fn a_date_bound_is_the_first_or_last_day_of_its_literal() {
    let to_1855 = clean("find.to.date=1855").query().ranges["date"];
    let last_day = parse_date("1855-12-31").unwrap().1 as f64;
    assert_eq!(to_1855, Bounds { from: None, to: Some(last_day) });
    let from_1849 = clean("find.from.date=1849").query().ranges["date"];
    assert_eq!(from_1849.from, Some(parse_date("1849-01-01").unwrap().0 as f64));
    let march = clean("find.from.date=1849-03&find.to.date=1849-03").query().ranges["date"];
    assert_eq!(march.from, Some(parse_date("1849-03-01").unwrap().0 as f64));
    assert_eq!(march.to, Some(parse_date("1849-03-31").unwrap().1 as f64));
}

#[test]
fn a_range_with_from_after_to_is_swapped_silently() {
    let request = clean("find.from.date=1855&find.to.date=1849");
    assert_eq!(request.to_query(), "find.from.date=1849&find.to.date=1855");
    let bounds = request.query().ranges["date"];
    assert_eq!(bounds.from, Some(parse_date("1849-01-01").unwrap().0 as f64));
    assert_eq!(bounds.to, Some(parse_date("1855-12-31").unwrap().1 as f64));
    assert_eq!(
        clean("find.from.num=9&find.to.num=2").to_query(),
        "find.from.num=2&find.to.num=9"
    );
}

#[test]
fn a_year_range_is_not_a_swapped_range() {
    let request = clean("find.from.date=1849&find.to.date=1849");
    assert_eq!(request.to_query(), "find.from.date=1849&find.to.date=1849");
}

#[test]
fn one_bad_bound_keeps_the_other() {
    let (request, notices) = read("find.from.num=abc&find.to.num=4");
    assert_eq!(request.query().ranges["num"], Bounds { from: None, to: Some(4.0) });
    assert_eq!(notices, [invalid("find.from", "abc")]);
}

#[test]
fn the_query_is_the_models() {
    let query = clean("find.f.who=Anna&find.f.who=Zeller&find.sort=who&find.dir=desc&find.to.num=3").query();
    let mut who = query.values["who"].clone();
    who.sort();
    assert_eq!(who, ["Anna", "Zeller"]);
    assert_eq!(query.sort, Some(SortBy { field: "who".into(), descending: true }));
    assert_eq!(query.ranges["num"], Bounds { from: None, to: Some(3.0) });
}

#[test]
fn a_pair_past_the_cap_truncates_but_keeps_the_order() {
    let finder = finder();
    let mut request = clean("find.sort=who&find.dir=desc&find.from.num=1");
    // Selections of one field with every value of the cap.
    for i in 0..MAX_PAIRS + 8 {
        request.values.entry("who".into()).or_default().insert(format!("v{i:04}"));
    }
    let raw = request.to_query();
    assert!(raw.starts_with("find.from.num=1&find.sort=who&find.dir=desc&find.f.who="));
    let (read, notices) = FinderRequest::parse(&raw, &finder);
    assert!(notices.contains(&FinderNotice::QueryTruncated));
    assert_eq!(read.query().sort, Some(SortBy { field: "who".into(), descending: true }));
    assert_eq!(read.ranges["num"].from.as_ref().unwrap().value, 1.0);
}

#[test]
fn toggling_a_value_drops_the_page_and_keeps_the_rest() {
    let request = clean("find.sort=who&find.page=4&find.q.who=b&find.p.who=2&find.f.who=Anna");
    let added = request.toggle_value("who", "Zeller");
    assert_eq!(
        added.to_query(),
        "find.sort=who&find.q.who=b&find.p.who=2&find.f.who=Anna&find.f.who=Zeller"
    );
    let removed = request.toggle_value("who", "Anna");
    assert_eq!(removed.to_query(), "find.sort=who&find.q.who=b&find.p.who=2");
    assert_eq!(removed.toggle_value("who", "Anna"), FinderRequest { page: None, ..request });
}

#[test]
fn paging_links_change_only_their_page() {
    let request = clean("find.page=2&find.p.who=3&find.p.place=2&find.f.who=Anna");
    assert_eq!(
        request.on_value_page("who", 4).to_query(),
        "find.page=2&find.p.place=2&find.p.who=4&find.f.who=Anna"
    );
    assert_eq!(
        request.on_value_page("who", 1).to_query(),
        "find.page=2&find.p.place=2&find.f.who=Anna"
    );
    assert_eq!(
        request.on_page(5).to_query(),
        "find.page=5&find.p.place=2&find.p.who=3&find.f.who=Anna"
    );
    assert_eq!(
        request.on_page(1).to_query(),
        "find.page=1&find.p.place=2&find.p.who=3&find.f.who=Anna"
    );
}

#[test]
fn clearing_a_field_drops_its_selections_and_the_page() {
    let request = clean("find.page=2&find.q.who=b&find.f.who=Anna&find.f.place=Basel");
    assert_eq!(request.clear_values("who").to_query(), "find.q.who=b&find.f.place=Basel");
}

#[test]
fn clearing_a_range_drops_both_bounds_and_the_page_and_keeps_the_rest() {
    let request =
        clean("find.page=2&find.from.date=1850&find.to.date=1860&find.from.num=3&find.text=a&find.f.who=Anna");
    assert_eq!(
        request.clear_range("date").to_query(),
        "find.from.num=3&find.text=a&find.f.who=Anna"
    );
}

#[test]
fn names_without_the_prefix_are_not_read_and_raise_no_notice() {
    let request = clean("q=a&sort=nobody&dir=up&page=0&f.who=Anna&from.num=x&hide=w1&panel=toc&w=W1");
    assert_eq!(request, FinderRequest::default());
}

fn refused(r: ChipRefusal) -> FinderNotice {
    FinderNotice::ChipRefused(r)
}

#[test]
fn chips_keep_the_order_they_were_added_in() {
    let request = clean("find.text=zeta&find.text=Alpha&find.add=mid");
    assert_eq!(request.chips, ["zeta", "Alpha", "mid"]);
}

#[test]
fn a_chip_is_trimmed_collapsed_and_loses_its_quotes() {
    assert_eq!(clean("find.add=%20%20%22a%20%20%20b%22%20").chips, ["a b"]);
}

#[test]
fn a_blank_add_is_ignored_without_a_notice() {
    let request = clean("find.text=a&find.add=%20%22%22%20&find.page=3");
    assert_eq!(request.chips, ["a"]);
    assert_eq!(request.page.map(|p| p.get()), Some(3));
}

#[test]
fn a_refused_add_leaves_the_chips_and_reports_why() {
    let long = "x".repeat(201);
    let cases = [
        ("*", ChipRefusal::Engine(Notice::NoTokenCharacter)),
        (long.as_str(), ChipRefusal::Engine(Notice::TooLong)),
        (
            "a*",
            ChipRefusal::Engine(Notice::WildcardTooShort { kind: Wildcard::Prefix, min: 2 }),
        ),
        ("ONE", ChipRefusal::Duplicate),
        ("two three four five six seven eight nine", ChipRefusal::TooManyWords),
    ];
    for (add, why) in cases {
        let (request, notices) = read(&format!("find.text=one&find.text=two+three&find.add={add}"));
        assert_eq!(request.chips, ["one", "two three"], "{add}");
        assert_eq!(notices, [refused(why)], "{add}");
    }
}

#[test]
fn ten_words_in_all_are_allowed_and_eleven_are_not() {
    let ten = "find.text=a+b+c+d+e&find.add=f+g+h+i+j";
    assert_eq!(clean(ten).chips.len(), 2);
    let (request, notices) = read("find.text=a+b+c+d+e&find.add=f+g+h+i+j+k");
    assert_eq!(request.chips, ["a b c d e"]);
    assert_eq!(notices, [refused(ChipRefusal::TooManyWords)]);
}

#[test]
fn carried_chips_are_checked_like_an_add() {
    let (request, notices) = read(
        "find.text=a&find.text=A&find.text=*&find.text=b+c+d+e+f+g+h+i+j+k&find.text=z&find.text=Same&find.text=same",
    );
    assert_eq!(request.chips, ["a", "z", "Same"]);
    assert_eq!(
        notices,
        [
            refused(ChipRefusal::Engine(Notice::NoTokenCharacter)),
            refused(ChipRefusal::TooManyWords),
        ]
    );
}

#[test]
fn an_add_is_written_as_a_chip_and_never_as_an_add() {
    let request = clean("find.text=a&find.f.who=Anna&find.add=b&find.sort=who");
    assert_eq!(
        request.pairs(),
        [
            ("find.sort", "who"),
            ("find.text", "a"),
            ("find.text", "b"),
            ("find.f.who", "Anna"),
        ]
        .map(|(n, v)| (n.to_string(), v.to_string()))
    );
}

#[test]
fn an_add_restarts_the_units_and_every_value_list() {
    for add in ["b", "*"] {
        let request = read(&format!("find.page=3&find.p.place=2&find.add={add}")).0;
        assert_eq!(request.page, FinderRequest::default().page, "{add}");
        assert_eq!(request.value_page, FinderRequest::default().value_page);
    }
}

#[test]
fn removing_a_chip_keeps_the_rest_and_restarts_the_lists() {
    let request = clean("find.text=a&find.text=b&find.f.who=Anna");
    let mut state = request.clone();
    state.page = NonZeroU32::new(2);
    let next = state.without_chip("a");
    assert_eq!(next.chips, ["b"]);
    assert_eq!(next.values, request.values);
    assert_eq!(next.page, None);
}

#[test]
fn the_other_links_keep_the_chips() {
    let request = clean("find.text=a&find.f.who=Anna");
    assert_eq!(request.toggle_value("who", "Zeller").chips, ["a"]);
    assert_eq!(request.on_value_page("who", 2).chips, ["a"]);
    assert_eq!(request.on_page(2).chips, ["a"]);
    assert_eq!(request.clear_values("who").chips, ["a"]);
}

#[test]
fn a_chip_with_a_backslash_is_searched_as_typed() {
    let phrase = chip_phrase("a\\");
    let sources = match parse(&phrase, chip_switches(), &SearchProfile::default_profile()) {
        ParseOutcome::Query(query) => query.words,
        ParseOutcome::Blocked(notice) => panic!("blocked: {notice:?}"),
    };
    // The backslash does not escape the closing quote: one phrase of one token.
    assert_eq!(sources.len(), 1);
    assert!(sources[0].phrase);
    assert_eq!(sources[0].tokens.len(), 1);
    assert_eq!(sources[0].tokens[0].source, "a");
    assert_eq!(clean("find.add=a%5C").chips, ["a\\"]);
}

#[test]
fn a_range_input_reads_dotted_dates_and_x_for_digits() {
    let same = |a: &str, b: &str| assert_eq!(query_date(a), parse_date(b), "{a}");
    same("21.10.1854", "1854-10-21");
    same("1.2.1854", "1854-02-01");
    same("10.1854", "1854-10");
    same("1854", "1854");
    let span = |text: &str, first: &str, last: &str| {
        assert_eq!(
            query_date(text),
            Some((parse_date(first).unwrap().0, parse_date(last).unwrap().1)),
            "{text}"
        );
    };
    span("185X", "1850", "1859");
    span("18xx", "1800", "1899");
    span("1XXX", "1000", "1999");
    for refused in ["XXXX", "18X5", "32.1.1854", "1854.10", "", "-"] {
        assert_eq!(query_date(refused), None, "{refused}");
    }
}

#[test]
fn a_range_input_reads_a_year_of_fewer_than_four_digits() {
    let same = |a: &str, b: &str| assert_eq!(query_date(a), parse_date(b), "{a}");
    same("536", "0536");
    same("18", "0018");
    same("7", "0007");
    same("-44", "-0044");
    same("536-03", "0536-03");
    same("536-03-15", "0536-03-15");
    same("3.536", "0536-03");
    same("15.3.536", "0536-03-15");
}
