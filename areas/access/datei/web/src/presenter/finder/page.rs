//! The finder's panel: the view's units beside the text of a reading page.

use maud::{html, Markup};

use super::request::DATE_PATTERN;
use super::{ChipNotice, ChipOutcome, ChipRefusal, Finder, FinderNotice, FinderRequest, Query};
use crate::ir::fields::FieldType;
use crate::ir::fields_index::{year_of_day, FinderField};
use crate::ir::ui_labels::{fill, UiLabels};
use crate::ir::view_config::Unavailable;
use crate::presenter::project_root::ProjectRoot;
use crate::presenter::reading_state::ReadingState;
use crate::presenter::search::help::{chip_help_popover, help_frame, FINDER_TEXT_HELP_ID};
use crate::presenter::search::results::{page_of, paging_at, resolved_notice};
use crate::presenter::search::{
    filter_focus, filter_option, notice_texts, option_id, option_prefix, thousands, Place, COMPACT_LABEL_CHARS,
};
use crate::presenter::search_page::{query_notice, NoticeModel, OptionModel, PageLinks, COMPACT_OPTIONS};
use crate::presenter::search_service::{ChipHits, HelpFacts};
use crate::viewer::focus::{href_with, Focus, FOCUS_PARAM};

/// The id of the panel, the element that scrolls on its own.
const PANEL: &str = "finder-panel-root";
/// The id prefix of the results' paging links.
const RESULTS_PAGE: &str = "finder-panel-page-";
/// The id of the panel's form, which the filters' inputs join by `form=`.
const FORM: &str = "finder-panel-form";
/// The prefix of the ids of the panel's options.
const FINDER_OPTION: &str = "finder-panel-opt";
/// The id of the form's hidden default button, the focus of the page
/// Enter in a filter's input leads to.
const APPLY: &str = "finder-panel-apply";
/// The ids of the sort selects, each submitting the form when changed.
const SORT: &str = "finder-panel-sort";
const DIR: &str = "finder-panel-dir";
/// The id of the free-text input and of its "+" button's focus, where a
/// chip's removal ends when it was the last.
const ADD: &str = "finder-panel-add";
/// The prefix of the ids of the chips' remove links.
const CHIP_REMOVE: &str = "finder-panel-chip";
/// The prefix of the ids of the range filters' `from` inputs, where a range
/// chip's removal ends.
const RANGE_FROM: &str = "finder-panel-from-";
/// The id of the notices of the panel, which the free-text input is described by.
const NOTICES: &str = "finder-panel-notices";
/// The id of the link that hides or shows the filters region.
const TOGGLE_ID: &str = "finder-panel-filters-toggle";

/// The texts of the notices a finder request raised.
pub fn panel_notices(notices: &[FinderNotice], finder: &Finder, chips: &ChipOutcome) -> Vec<String> {
    let models: Vec<NoticeModel> = notices.iter().map(|n| notice_model(n, finder)).collect();
    let mut texts = notice_texts(&models);
    texts.extend(chips.notice.map(|notice| {
        match notice {
            ChipNotice::NoSearch => "The full-text search is not available for this edition.",
            ChipNotice::Busy => "Search is busy, please try again in a moment.",
            ChipNotice::Failed => "The search could not be carried out.",
        }
        .to_string()
    }));
    texts
}

/// The notice of the search page that tells what a finder notice tells.
fn notice_model(notice: &FinderNotice, finder: &Finder) -> NoticeModel {
    match notice {
        FinderNotice::InvalidValue { param, value } => NoticeModel::InvalidValue { param, value: value.clone() },
        FinderNotice::QueryTruncated => NoticeModel::QueryTruncated,
        FinderNotice::ChipRefused(refusal) => match refusal {
            ChipRefusal::Engine(notice) => query_notice(notice),
            ChipRefusal::Duplicate => NoticeModel::ChipDuplicate,
            ChipRefusal::TooManyWords => NoticeModel::ChipsTooManyWords,
        },
        FinderNotice::FilterUnknown(id) => NoticeModel::FilterUnknown { id: id.clone() },
        FinderNotice::FilterValueUnknown { filter, value } => NoticeModel::FilterValueUnknown {
            id: filter.clone(),
            name: finder
                .fields()
                .find(|f| f.id == *filter)
                .map(|f| f.name.clone())
                .unwrap_or_else(|| filter.clone()),
            value: value.clone(),
        },
    }
}

/// A field id as it is written in an element id.
fn enc(id: &str) -> String {
    crate::presenter::search_url::encode(id)
}

/// The finder's panel: a disclosure closed on narrow screens, holding the
/// label as heading, the filters region (form, notices, filters, each filter
/// closed unless its narrowing term is set) and the results region (count
/// and paging in a sticky header, then the units). A unit's link and every
/// other link of the panel keep the reading state with the finder state they stand for; the form
/// restarts the list and every field's value pages.
#[allow(clippy::too_many_arguments)]
pub fn finder_panel(
    root: &ProjectRoot,
    view: &str,
    finder: &Finder,
    state: &ReadingState,
    notices: &[String],
    chips: &ChipOutcome,
    facts: Option<&HelpFacts<'_>>,
    labels: &UiLabels,
) -> Markup {
    let label = finder.settings().label.as_str();
    let size = finder.settings().page_size as usize;
    let request = &state.find;
    let focus = &state.focus;
    let href = |r: &FinderRequest| state.with_find(r.clone()).href(root, view, state.n, state.window_id.as_deref());
    let mut query = request.query();
    query.text = chips.units.clone();
    let found = finder.find(&query);
    // Without a page asked for, the list opens where the displayed unit is.
    let oriented = match request.page {
        Some(page) => page.get() as usize,
        None => found
            .iter()
            .position(|&unit| finder.units()[unit].n == state.n)
            .map_or(1, |at| at / size + 1),
    };
    let (number, count, resolved_from) = resolve_page(Some(&oriented.to_string()), found.len(), size);
    let page_link = |n: usize| href(&request.on_page(n as u32));
    let links = PageLinks {
        number,
        count,
        resolved_from,
        prev_href: (number > 1).then(|| page_link(number - 1)),
        next_href: (number < count).then(|| page_link(number + 1)),
    };
    let filters: Vec<Markup> = finder
        .fields()
        .filter(|f| f.filterable)
        .filter_map(|f| match f.kind {
            FieldType::Text => text_filter(finder, request, &query, focus, f, &href, labels),
            FieldType::Date | FieldType::Number => range_filter(finder, request, focus, f, &href, labels),
        })
        .collect();
    let shown: Vec<&FinderField> = finder.fields().filter(|f| f.shown).collect();
    let panel_open = focus.is(ADD)
        || focus.is(APPLY)
        || focus.is(TOGGLE_ID)
        || focus.within(&format!("{CHIP_REMOVE}-"))
        || focus.within(RANGE_FROM)
        || focus.within(RESULTS_PAGE)
        || focus.within("finder-panel-filter-");
    let has_filters_region = has_form(finder) || !filters.is_empty();
    let filters_shown = has_filters_region && !request.filters_hidden;
    let notice_list = (!notices.is_empty()).then(|| {
        html! {
            div #(NOTICES).notices role="status" {
                @for notice in notices {
                    p.notice { (notice) }
                }
            }
        }
    });
    let (filter_notices, result_notices) = if filters_shown {
        (notice_list, None)
    } else {
        (None, notice_list)
    };
    let form = (has_form(finder) && !request.filters_hidden).then(|| {
        finder_form(
            root,
            view,
            finder,
            state,
            filter_notices.is_some(),
            &chip_list(request, focus, chips, &href),
            facts,
            labels,
        )
    });
    let filters_markup = if request.filters_hidden {
        None
    } else {
        filters_region(form, filter_notices.as_ref(), &filters)
    };
    let toggle = has_filters_region.then(|| {
        let target = href(&request.with_filters_hidden(filters_shown));
        let text = if filters_shown {
            html! {
                (labels.hide_filters())
            }
        } else {
            match request.narrowing_count() {
                0 => html! {
                    (labels.show_filters())
                },
                n => html! {
                    (labels.show_filters())
                    " ("
                    (n)
                    span.sr-only { " " (labels.filters_set()) }
                    ")"
                },
            }
        };
        let link = href_with(&target, TOGGLE_ID);
        html! {
            a #(TOGGLE_ID).filters-toggle href=(link) autofocus[focus.is(TOGGLE_ID)] { (text) }
        }
    });
    let count = match &finder.settings().count_label {
        Some(count_label) => format!("{} {count_label}", thousands(found.len())),
        None => thousands(found.len()),
    };
    let head = results_head(&count, chips.any_unanswered(), &links, label, focus, labels);
    let list = if found.is_empty() {
        html! {
            p.no-results { "Nothing found." }
        }
    } else {
        unit_list(finder, state, root, view, &shown, &found[(number - 1) * size..], size)
    };
    html! {
        details #(PANEL).finder-panel open[panel_open] {
            summary { (label) }
            aside
                .finder-panel-body
                aria-labelledby="finder-panel-heading"
                data-layout=(finder.settings().layout.as_str())
            {
                div.finder-head {
                    h2 #finder-panel-heading { (label) }
                    @if let Some(toggle) = toggle { (toggle) }
                }
                @if let Some(filters_markup) = filters_markup { (filters_markup) }
                section #finder-panel-results.finder-results aria-label="Results" {
                    (head)
                    @if let Some(notices) = result_notices { (notices) }
                    (list)
                }
            }
        }
    }
}

/// The page's cards: each a link to its unit with the fields marked shown.
fn unit_list(
    finder: &Finder,
    state: &ReadingState,
    root: &ProjectRoot,
    view: &str,
    shown: &[&FinderField],
    page_units: &[usize],
    size: usize,
) -> Markup {
    html! {
        ol.units {
            @for &unit in page_units.iter().take(size) {
                @let n = finder.units()[unit].n;
                li {
                    a   .entity-label
                        href=(state.href(root, view, n, None))
                        aria-current=[(n == state.n).then_some("page")]
                    { (finder.units()[unit].label) }
                    @let fields: Vec<_> = shown
                        .iter()
                        .map(|field| finder.values(&field.id, unit))
                        .filter(|values| !values.is_empty())
                        .collect();
                    // The label link's ::after covers the card: the fields must hold
                    // no link or control, or it cannot be reached by a click.
                    @if !fields.is_empty() {
                        div.unit-fields {
                            @for values in fields {
                                span.unit-field {
                                    @for value in values {
                                        span.unit-value { (value) }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// The region of what narrows and orders the list: the form with its chips,
/// the panel's notices, the filters. `None` when the finder has neither a
/// form nor a filter.
fn filters_region(form: Option<Markup>, notices: Option<&Markup>, filters: &[Markup]) -> Option<Markup> {
    if form.is_none() && filters.is_empty() {
        return None;
    }
    let region = html! {
        section #finder-panel-filter-region.finder-filters aria-label="Filters" {
            @if let Some(form) = form { (form) }
            @if let Some(notices) = notices { (notices) }
            @if !filters.is_empty() {
                div #finder-panel-filters.filters {
                    h3 #finder-panel-filters-heading { "Filters" }
                    @for filter in filters { (filter) }
                }
            }
        }
    };
    Some(region)
}

/// The sticky header of the results: the count and the chips notice in one
/// live region; then the page notice and the paging.
fn results_head(
    count: &str,
    chips_unanswered: bool,
    links: &PageLinks,
    label: &str,
    focus: &Focus,
    labels: &UiLabels,
) -> Markup {
    html! {
        header.results-head {
            div.results-status role="status" {
                p { (count) }
                @if chips_unanswered {
                    p.notice { "Some chips found nothing." }
                }
            }
            (resolved_notice(links))
            @if links.count > 1 {
                ({
                    paging_at(
                        links,
                        label,
                        &page_of(links, labels),
                        Some((RESULTS_PAGE, focus)),
                        labels,
                    )
                })
            }
        }
    }
}

/// Whether the form has something to apply: an order to choose, or a
/// narrowing or range input of a filter that joins it.
fn has_form(finder: &Finder) -> bool {
    finder.settings().free_text.is_some() || finder.fields().any(|f| f.sortable || f.filterable)
}

/// The id of the remove link of the chip `chip`, keyed by its case-folded text.
fn chip_remove_id(chip: &str) -> String {
    option_id(CHIP_REMOVE, "remove", &chip.to_lowercase())
}

/// The chips as a list, in the order added: each with its mark when it was
/// not answered and a remove link. Removing a chip leads to the focus of the
/// next chip's remove link, or of the free-text input after the last.
fn chip_list(
    request: &FinderRequest,
    focus: &Focus,
    chips: &ChipOutcome,
    href: &impl Fn(&FinderRequest) -> String,
) -> Markup {
    if request.chips.is_empty() {
        return html! {};
    }
    html! {
        ul.finder-chips role="list" {
            @for (i, chip) in request.chips.iter().enumerate() {
                @let id = chip_remove_id(chip);
                @let next = request
                    .chips
                    .get(i + 1)
                    .map_or_else(|| ADD.to_string(), |c| chip_remove_id(c));
                li {
                    span.chip-text { (chip) }
                    @let note = match chips.answers.get(i) {
                        Some(ChipHits::TooBroad) => " — too broad",
                        Some(ChipHits::NotInTime) => " — not answered in time",
                        Some(ChipHits::Units(_)) | None => "",
                    };
                    (note)
                    " "
                    a   .chip-remove
                        id=(id)
                        href=(href_with(&href(&request.without_chip(chip)), &next))
                        aria-label=(format!("Remove {chip}"))
                        autofocus[focus.is(&id)]
                    { "×" }
                }
            }
        }
    }
}

/// The panel's form: the order first, its selects submitting the form when
/// changed, then the free-text input; the selected values travel as hidden
/// inputs, the filters' narrowing and range inputs join it by `form` and
/// Enter in them submits by the hidden default button. It submits where the
/// toggles do, with the reading state, and carries neither a page of units
/// nor of values, so a submission starts the list again. The applied ranges
/// travel as hidden inputs too, since their filters show a chip in place of
/// the range inputs.
#[allow(clippy::too_many_arguments)]
fn finder_form(
    root: &ProjectRoot,
    view: &str,
    finder: &Finder,
    state: &ReadingState,
    notices: bool,
    chips: &Markup,
    facts: Option<&HelpFacts<'_>>,
    labels: &UiLabels,
) -> Markup {
    let label = finder.settings().label.as_str();
    let request = &state.find;
    let sortable: Vec<&FinderField> = finder.fields().filter(|f| f.sortable).collect();
    let sorted = request.sort.as_ref();
    let descending = sorted.is_some_and(|s| s.descending);
    let (action, position) = state.form_target(root, view);
    // The form renders only while the filters are shown, so its fresh request
    // needs no `filters_hidden`.
    let kept = state.with_find(FinderRequest {
        values: request.values.clone(),
        ranges: request.ranges.clone(),
        chips: request.chips.clone(),
        ..FinderRequest::default()
    });
    let text_help = finder
        .settings()
        .free_text
        .as_deref()
        .zip(facts)
        .map(|(label, facts)| chip_help_popover(label, facts, &root.search()));
    html! {
        form #(FORM).finder-form role="search" aria-label=(label) method="get" action=(action) {
            @for (name, value) in &kept.hidden_inputs(position, None) {
                input type="hidden" name=(name) value=(value);
            }
            // Enter in a filter's input submits by this default button.
            button type="submit" id=(APPLY) name=(FOCUS_PARAM) value=(APPLY) hidden { "Apply" }
            input type="hidden" name=(FOCUS_PARAM) disabled autocomplete="off";
            @if !sortable.is_empty() {
                div.finder-row.finder-sort {
                    label #finder-panel-sort-label for=(SORT) { (labels.sort_by()) }
                    select
                        id=(SORT)
                        name="find.sort"
                        autofocus[
                            state.focus.is(SORT)
                                || (state.focus.is(APPLY)
                                    && finder.settings().free_text.is_none())
                        ]
                        data-on:change=(shared_datastar::submit_naming_focus())
                    {
                        option value="" selected[sorted.is_none()] {
                            (finder.settings().view_order_label)
                        }
                        @for field in &sortable {
                            option
                                value=(field.id)
                                selected[sorted.is_some_and(|s| s.field == field.id)]
                            { (field.name) }
                        }
                    }
                    select
                        id=(DIR)
                        name="find.dir"
                        aria-labelledby={ "finder-panel-sort-label " (DIR) }
                        autofocus[state.focus.is(DIR)]
                        data-on:change=(shared_datastar::submit_naming_focus())
                    {
                        option value="asc" selected[!descending] { (labels.ascending()) }
                        option value="desc" selected[descending] { (labels.descending()) }
                    }
                }
            }
            @if let Some(free_text) = &finder.settings().free_text {
                div.finder-row.finder-add {
                    label for=(ADD) { (free_text) }
                    input
                        #(ADD)
                        name="find.add"
                        type="search"
                        aria-describedby=[notices.then_some(NOTICES)]
                        autofocus[state.focus.is(ADD) || state.focus.is(APPLY)];
                    button
                        type="submit"
                        name=(FOCUS_PARAM)
                        value=(ADD)
                        aria-label=(format!("Add {free_text}"))
                    { "+" }
                    @if let Some(popover) = &text_help {
                        button
                            .help-button
                            type="button"
                            popovertarget=(FINDER_TEXT_HELP_ID)
                            aria-label=(format!("Help on {free_text}"))
                        { "?" }
                        (popover)
                    }
                }
                (chips)
            }
        }
    }
}

/// A text field's filter: its values as links, the selected ones first, the
/// others narrowed by the field's term and paged. Each value has an id, its
/// link names that id as the focus of the page it leads to and the value
/// the request names as its focus is autofocused. The filter is open when it
/// has a narrowing term, a selected value or the focused value. The hide
/// mode and the "no values" / "no match" lines are described in
/// `docs/src/datei/finder.md`. `None` when the field has no values.
fn text_filter(
    finder: &Finder,
    request: &FinderRequest,
    query: &Query,
    focus: &Focus,
    field: &FinderField,
    href: &impl Fn(&FinderRequest) -> String,
    labels: &UiLabels,
) -> Option<Markup> {
    let list = finder.value_list(&field.id);
    if list.is_empty() {
        return None;
    }
    let id = &field.id;
    let chosen = request.values.get(id);
    let narrow = request.narrow.get(id).map_or("", String::as_str);
    let available = finder.availability(id, query);
    let is_selected = |i: usize| chosen.is_some_and(|c| c.contains(&list[i].value));
    let selected: Vec<usize> = (0..list.len()).filter(|&i| is_selected(i)).collect();
    let shown: Vec<usize> = (0..list.len())
        .filter(|&i| !is_selected(i) && (finder.settings().unavailable == Unavailable::Disable || available[i]))
        .collect();
    let none_to_show = selected.is_empty() && shown.is_empty();
    let others: Vec<usize> = finder
        .narrow_values(id, narrow)
        .into_iter()
        .filter(|i| shown.contains(i))
        .collect();
    let no_match = selected.is_empty() && others.is_empty();
    let size = finder.settings().page_size as usize;
    let (number, count, resolved_from) =
        resolve_page(request.value_page.get(id).map(|p| p.to_string()).as_deref(), others.len(), size);
    let value_page = |n: usize| href(&request.on_value_page(id, n as u32));
    let links = PageLinks {
        number,
        count,
        resolved_from,
        prev_href: (number > 1).then(|| value_page(number - 1)),
        next_href: (number < count).then(|| value_page(number + 1)),
    };
    let selected_any = !selected.is_empty();
    let options: Vec<OptionModel> = selected
        .iter()
        .copied()
        .chain(others.iter().copied().skip((number - 1) * size).take(size))
        .map(|i| {
            let value = &list[i].value;
            let selected = is_selected(i);
            OptionModel {
                value: value.clone(),
                label: value.clone(),
                selected,
                available: available[i],
                toggle_href: (available[i] || selected).then(|| href(&request.toggle_value(id, value))),
            }
        })
        .collect();
    let summary_id = format!("finder-panel-filter-{}-summary", enc(id));
    let held = filter_focus(
        focus,
        &summary_id,
        &option_prefix(FINDER_OPTION, id),
        options
            .iter()
            .filter(|o| o.toggle_href.is_some())
            .map(|o| option_id(FINDER_OPTION, id, &o.value)),
    );
    // The value list's paging links name themselves as the focus of the
    // page they lead to, which keeps the filter open there.
    let paging_prefix = format!("finder-panel-filter-{}-page-", enc(id));
    let open = request.narrow.contains_key(id) || selected_any || held.open || focus.within(&paging_prefix);
    let compact =
        options.len() > COMPACT_OPTIONS && options.iter().all(|o| o.label.chars().count() <= COMPACT_LABEL_CHARS);
    let narrow_id = format!("finder-panel-narrow-{}", enc(id));
    let notice_id = format!("{narrow_id}-notice");
    let notice = if none_to_show {
        Some("no values")
    } else if no_match {
        Some("no match")
    } else {
        None
    };
    let filter = html! {
        details.filter id=(format!("finder-panel-filter-{}", enc(id))) open[open] {
            summary id=(summary_id) autofocus[held.summary] {
                span.filter-name { (field.name) }
            }
            div.filter-body {
                label.sr-only for=(narrow_id) { (field.name) }
                input
                    id=(narrow_id)
                    name=(format!("find.q.{id}"))
                    type="search"
                    form=(FORM)
                    value=(narrow)
                    aria-describedby=[notice.map(|_| notice_id.as_str())];
                (resolved_notice(&links))
                @if let Some(text) = notice {
                    p.notice id=(notice_id) { (text) }
                }
                @if !options.is_empty() {
                    ul.options.compact[compact] role="group" aria-label=(field.name) {
                        @for option in &options {
                            li {
                                @let option_id = option_id(FINDER_OPTION, id, &option.value);
                                ({
                                    filter_option(
                                        option,
                                        Some(Place { id: &option_id, focus }),
                                        None,
                                    )
                                })
                            }
                        }
                    }
                }
                @if count > 1 {
                    ({
                        paging_at(
                            &links,
                            &field.name,
                            &page_of(&links, labels),
                            Some((&paging_prefix, focus)),
                            labels,
                        )
                    })
                }
                @if !selected.is_empty() {
                    a.clear href=(href_with(&href(&request.clear_values(id)), &summary_id)) {
                        "Clear "
                        (field.name)
                    }
                }
            }
        }
    };
    Some(filter)
}

/// A date or number field's filter: a range, open when it has a bound or
/// its `from` input is the focus. With a bound applied, the filter holds the
/// range as a chip, whose remove link clears both bounds and leads to the
/// focus of the `from` input, in place of the range inputs. `None` when no
/// unit has a value of the field.
fn range_filter(
    finder: &Finder,
    request: &FinderRequest,
    focus: &Focus,
    field: &FinderField,
    href: &impl Fn(&FinderRequest) -> String,
    labels: &UiLabels,
) -> Option<Markup> {
    let id = &field.id;
    if (0..finder.units().len()).all(|unit| finder.values(id, unit).is_empty()) {
        return None;
    }
    let applied = request.ranges.get(id).filter(|r| r.from.is_some() || r.to.is_some());
    let date = field.kind == FieldType::Date;
    let span = finder.span(id).map(|(low, high)| {
        if date {
            (year_of_day(low as i64).to_string(), year_of_day(high as i64).to_string())
        } else {
            (low.to_string(), high.to_string())
        }
    });
    let help = format!("finder-panel-range-help-{}", enc(id));
    let span_id = format!("finder-panel-range-span-{}", enc(id));
    let from_id = format!("{RANGE_FROM}{}", enc(id));
    let input = |which: &str, param: &str| {
        let input_id = format!("finder-panel-{which}-{}", enc(id));
        html! {
            input
                id=(input_id)
                name=(format!("{param}.{id}"))
                type="text"
                form=(FORM)
                placeholder=[date.then_some(DATE_PLACEHOLDER)]
                pattern=[date.then_some(DATE_PATTERN)]
                title=[date.then_some(DATE_TITLE)]
                aria-describedby=[span.is_some().then_some(span_id.as_str())]
                autofocus[focus.is(&input_id)];
        }
    };
    let body = match applied {
        Some(range) => {
            let text = range_chip_text(&field.name, range);
            html! {
                ul.finder-chips role="list" {
                    li {
                        span.chip-text { (text) }
                        " "
                        a   .chip-remove
                            id=(format!("finder-panel-range-remove-{}", enc(id)))
                            href=(href_with(&href(&request.clear_range(id)), &from_id))
                            aria-label=(format!("Remove {text}"))
                        { "×" }
                    }
                }
            }
        }
        None => html! {
            fieldset.range {
                legend.sr-only { (field.name) }
                label for=(from_id) { (labels.range_from()) }
                (input("from", "find.from"))
                label for=(format!("finder-panel-to-{}", enc(id))) { (labels.range_to()) }
                (input("to", "find.to"))
            }
            @if span.is_some() || date {
                div.range-foot {
                    @if let Some((low, high)) = &span {
                        p.range-span id=(span_id) {
                            (fill(labels.range_span(), &[("low", low), ("high", high)]))
                        }
                    }
                    @if date {
                        button
                            .help-button
                            type="button"
                            popovertarget=(help)
                            aria-label=(format!("Help on {}", field.name))
                        { "?" }
                    }
                }
            }
            @if date { (date_help(&help, &field.name, span.as_ref())) }
        },
    };
    let filter = html! {
        details
            .filter
            id=(format!("finder-panel-filter-{}", enc(id)))
            open[applied.is_some() || focus.is(&from_id)]
        {
            summary {
                span.filter-name { (field.name) }
            }
            div.filter-body { (body) }
        }
    };
    Some(filter)
}

/// The text of an applied range's chip: the field's name, then both bounds
/// as typed (`Born: 1850 – 1860`), or the one set (`Born: from 1850`,
/// `Born: up to 1860`).
fn range_chip_text(name: &str, range: &super::request::Range) -> String {
    match (&range.from, &range.to) {
        (Some(from), Some(to)) => format!("{name}: {} – {}", from.text, to.text),
        (Some(from), None) => format!("{name}: from {}", from.text),
        (None, Some(to)) => format!("{name}: up to {}", to.text),
        (None, None) => name.to_string(),
    }
}

/// What a date range input shows while empty.
const DATE_PLACEHOLDER: &str = "1854 or 21.10.1854";
/// The browser's message on a date the range input does not accept.
const DATE_TITLE: &str = "A year, month or day: 1854, 536, 1854-10, 1854-10-21, 10.1854, 21.10.1854 or 185X";

/// The help popover of a date range filter: the forms accepted, how a
/// bound and an entry's date are compared, and the edition's span.
fn date_help(id: &str, name: &str, span: Option<&(String, String)>) -> Markup {
    let help_body = html! {
        ul {
            li {
                "Type a year, a month or a day: "
                code.example { "1854" }
                ", "
                code.example { "1854-10" }
                " or "
                code.example { "10.1854" }
                ", "
                code.example { "1854-10-21" }
                " or "
                code.example { "21.10.1854" }
                "."
            }
            li {
                "A year may have fewer digits: "
                code.example { "536" }
                " is the year 536."
            }
            li {
                "“from” starts on the first day of what you type, “to” ends on the last: "
                code.example { "1854" }
                " to "
                code.example { "1855" }
                " covers 1 January 1854 to 31 December 1855. Either may stay empty."
            }
            li {
                "X stands for any digit: "
                code.example { "185X" }
                " is 1850 to 1859, "
                code.example { "18XX" }
                " is 1800 to 1899."
            }
            li {
                "An entry is found when its date lies within the range; one dated only \
                 to a month or a year is found when that month or year overlaps it."
            }
            @if let Some((low, high)) = span {
                li { "In this edition the dates run from " (low) " to " (high) "." }
            }
            li { "Press Enter in either field to apply." }
        }
    };
    help_frame(id, &format!("{name}: from – to"), help_body)
}

/// The page asked for, among the pages of `total` items by `size`: its
/// number (the last past the last, the first when not a number), the count
/// of pages (at least 1), and the page asked for past the last.
fn resolve_page(asked: Option<&str>, total: usize, size: usize) -> (usize, usize, Option<u32>) {
    let count = total.div_ceil(size).max(1);
    let asked: u32 = asked.and_then(|p| p.parse().ok()).filter(|&p| p >= 1).unwrap_or(1);
    if asked as usize > count {
        (count, count, Some(asked))
    } else {
        (asked as usize, count, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_range_chip_reads_both_bounds_or_the_one_set() {
        let bound = |text: &str| Some(super::super::request::Bound { text: text.into(), value: 0.0 });
        let range = |from, to| super::super::request::Range { from, to };
        assert_eq!(
            range_chip_text("Born", &range(bound("1850"), bound("1860"))),
            "Born: 1850 – 1860"
        );
        assert_eq!(range_chip_text("Born", &range(bound("185X"), None)), "Born: from 185X");
        assert_eq!(
            range_chip_text("Born", &range(None, bound("21.10.1860"))),
            "Born: up to 21.10.1860"
        );
    }

    #[test]
    fn a_marked_chip_shows_its_mark() {
        let request = FinderRequest {
            chips: vec!["a".into(), "b".into(), "c".into()],
            ..FinderRequest::default()
        };
        let chips = ChipOutcome {
            answers: vec![
                ChipHits::Units(Default::default()),
                ChipHits::TooBroad,
                ChipHits::NotInTime,
            ],
            ..ChipOutcome::default()
        };
        let html = chip_list(&request, &Focus::default(), &chips, &|_| String::new()).into_string();
        let texts: Vec<&str> = html
            .split("<li>")
            .skip(1)
            .map(|li| li.split(r#"<a class="chip-remove""#).next().unwrap())
            .collect();
        assert_eq!(
            texts,
            [
                r#"<span class="chip-text">a</span> "#,
                r#"<span class="chip-text">b</span> — too broad "#,
                r#"<span class="chip-text">c</span> — not answered in time "#,
            ]
        );
    }
}
