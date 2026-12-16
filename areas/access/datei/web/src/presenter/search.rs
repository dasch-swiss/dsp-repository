//! The reader search page: `/{project}/search`, rendered from the page
//! model ([`crate::presenter::search_page`]).

pub mod help;
pub mod results;

use maud::{html, Markup};

use super::project_root::ProjectRoot;
use super::{edition_header, page_shell, Edition, Here, PageHeading};
use crate::ir::search_query::{Case, Form, Wildcard};
use crate::ir::ui_labels::UiLabels;
use crate::presenter::search_page::{
    FilterModel, NoticeModel, OptionModel, PageModel, PageState, QueryModel, COMPACT_OPTIONS,
};
use crate::presenter::search_service::HelpFacts;
use crate::presenter::search_url::{encode, SearchRequest, FILTER_PREFIX};
use crate::viewer::focus::{href_with, Focus, FOCUS_PARAM};

/// What a search the service answered says: its notices, and its results
/// or the message of its state (`None` for no query and a blocked one,
/// whose reason is among the notices). The results page and the popover
/// both show it.
pub fn answer_content(model: &PageModel, labels: &UiLabels) -> (Vec<String>, Option<Markup>) {
    let content = match model.state {
        PageState::NoQuery | PageState::Blocked => None,
        PageState::TooBroad => Some(message_box("Search too broad, please narrow it.", None)),
        PageState::Found if model.results.is_empty() => Some(message_box(
            &format!("Nothing found for “{}”.", model.query.q),
            Some(&settings_line(&model.query, &model.filters)),
        )),
        PageState::Found => Some(results::results(&model.results, labels)),
    };
    let mut notices = notice_texts(&model.notices);
    notices.extend(model.incomplete.iter().map(|word| {
        format!(
            "Incomplete result: “{}” matches {} words; the {} most frequent were \
             searched. Narrow the search for a complete result.",
            word.word,
            thousands(word.matched),
            thousands(word.used)
        )
    }));
    (notices, content)
}

/// The page of a search the service answered: its notices, the filters,
/// and its results or the message of its state.
pub fn answer_page(
    edition: &Edition<'_>,
    label: Option<&str>,
    model: &PageModel,
    request: &SearchRequest,
    focus: &Focus,
    facts: &HelpFacts<'_>,
) -> Markup {
    let (notices, content) = answer_content(model, edition.labels);
    let shown = Shown {
        label,
        query: &model.query,
        request,
        notices: &notices,
        filters: &model.filters,
        focus,
        results: content,
        facts,
    };
    search_page(edition, shown)
}

/// The popover's fragment, in the results page's order: the notices, the
/// filters, the results or the message.
pub fn popover_fragment(notices: &[String], filters: &[FilterModel], results: Option<Markup>) -> Markup {
    html! {
        div.popover-results data-init="el.closest('[popover]').focus()" {
            @if !notices.is_empty() {
                div.notices {
                    @for notice in notices {
                        p.notice { (notice) }
                    }
                }
            }
            @if !filters.is_empty() { (filters_section(filters, FiltersAt::Popover)) }
            div.search-results {
                @if let Some(results) = results { (results) }
            }
        }
    }
}

/// What a search page shows below its heading.
pub struct Shown<'a> {
    /// The label of the view-scoped search the page is; `None` for the
    /// project search.
    pub label: Option<&'a str>,
    pub query: &'a QueryModel,
    /// The request whose scope, View selection and filters the form
    /// carries.
    pub request: &'a SearchRequest,
    pub notices: &'a [String],
    pub filters: &'a [FilterModel],
    /// The element the request asks to focus.
    pub focus: &'a Focus,
    /// The results, or what the page says in their place.
    pub results: Option<Markup>,
    /// What the help says about the project's search profile.
    pub facts: &'a HelpFacts<'a>,
}

/// A search page: the edition header with Search current, carrying the
/// heading (a view-scoped search's label, else "Search"), then the notices,
/// the form, the filters and the results.
pub fn search_page(edition: &Edition<'_>, shown: Shown<'_>) -> Markup {
    let title = shown.label.unwrap_or(edition.labels.search());
    let heading = html! {
        (title)
    };
    let heading = PageHeading::InHeader(heading);
    let page_body = html! {
        (edition_header(edition, Here::Search, heading, None))
        main.search {
            @if !shown.notices.is_empty() {
                div.notices {
                    @for notice in shown.notices {
                        p.notice { (notice) }
                    }
                }
            }
            ({
                search_form(
                    edition.root,
                    shown.query,
                    shown.request,
                    shown.focus,
                    edition.labels,
                )
            })
            (help::help_popover(shown.facts))
            div.search-body {
                @if !shown.filters.is_empty() {
                    (filters_section(shown.filters, FiltersAt::Page(shown.focus)))
                }
                div.search-results {
                    @if let Some(results) = shown.results { (results) }
                }
            }
        }
    };
    page_shell(edition.root, edition.theme, title, page_body)
}

/// The search form. It carries the View selection and the filters of
/// `request`, never its target: a new search starts at the overview.
/// Changing an enabled search option re-runs the search when `q` holds at
/// least 2 characters, naming the option as the `focus` of the page it leads
/// to; the option the request's `focus` names is autofocused.
fn search_form(
    root: &ProjectRoot,
    query: &QueryModel,
    request: &SearchRequest,
    focus: &Focus,
    labels: &UiLabels,
) -> Markup {
    let option = |kind: &'static str, name: &str, value: &str, checked: bool, described_by: Option<&str>| {
        let id = option_id(SEARCH_SWITCH, name, value);
        html! {
            input
                id=(id)
                type=(kind)
                name=(name)
                value=(value)
                checked[checked]
                aria-describedby=[described_by]
                autofocus[focus.is(&id)]
                data-on:change=({
                    shared_datastar::submit_naming_focus()
                        .when(
                            "Array.from(el.form.querySelector('#q').value.trim()).length >= 2",
                        )
                });
        }
    };
    let fuzzy = query.fuzzy;
    html! {
        form
            .search-form
            role="search"
            aria-label="Search the edition"
            method="get"
            action=(root.search())
        {
            div.search-field {
                label.sr-only for="q" { "Search words" }
                div.search-row {
                    input #q name="q" type="search" value=(query.q);
                    button type="submit" { (labels.search()) }
                    button
                        .search-help-button
                        type="button"
                        popovertarget=(help::HELP_POPOVER_ID)
                        aria-label="Search help"
                    { "?" }
                }
            }
            fieldset.search-options {
                legend.sr-only { "Search options" }
                div.option-row {
                    fieldset.option {
                        legend { "Form" }
                        div.choices {
                            label {
                                ({
                                    option(
                                        "radio",
                                        "form",
                                        "dipl",
                                        query.form == Form::Diplomatic,
                                        None,
                                    )
                                })
                                "Diplomatic"
                            }
                            label {
                                ({
                                    option(
                                        "radio",
                                        "form",
                                        "norm",
                                        query.form == Form::Normalized,
                                        None,
                                    )
                                })
                                "Normalized"
                            }
                        }
                    }
                    fieldset.option {
                        legend { "Case" }
                        div.choices {
                            label {
                                ({
                                    option(
                                        "radio",
                                        "case",
                                        "0",
                                        query.case == Case::Insensitive,
                                        None,
                                    )
                                })
                                "Insensitive"
                            }
                            label {
                                ({
                                    option(
                                        "radio",
                                        "case",
                                        "1",
                                        query.case == Case::Sensitive,
                                        Some("case-note"),
                                    )
                                })
                                "Sensitive"
                            }
                        }
                        p #case-note.option-note { "Case-sensitive search has no typo tolerance." }
                    }
                    // Shown only while Normalized and Insensitive are
                    // selected (chrome.css), so it follows the radios
                    // without a request. The reader URL keeps the first
                    // `fuzzy`: a checked box sends `1` before the `0`
                    // after it; while hidden, its value is kept.
                    div.option.fuzzy-option {
                        span.option-name { "Typo tolerance (fuzzy)" }
                        label { (option("checkbox", "fuzzy", "1", fuzzy.value, None)) "On" }
                        input type="hidden" name="fuzzy" value="0";
                    }
                }
            }
            @if let Some(scope) = &request.scope {
                input type="hidden" name="scope" value=(scope);
                @for (name, value) in &request.carried {
                    input type="hidden" name=(name) value=(value);
                }
            }
            @for view in &request.views {
                input type="hidden" name="view" value=(view);
            }
            input type="hidden" name=(FOCUS_PARAM) disabled autocomplete="off";
            @for id in &request.closed {
                input type="hidden" name="closed" value=(id);
            }
            @for id in &request.open {
                input type="hidden" name="open" value=(id);
            }
            @for (id, values) in &request.filters {
                @for value in values {
                    input type="hidden" name=(format!("{FILTER_PREFIX}{id}")) value=(value);
                }
            }
        }
    }
}

/// Where the filters are shown.
enum FiltersAt<'a> {
    /// The search page, with the `focus` its request names.
    Page(&'a Focus),
    /// The popover.
    Popover,
}

/// The popover route of the search `href` leads to: the same query.
fn popover_href(href: &str) -> String {
    match href.split_once('?') {
        Some((path, query)) => format!("{path}/popover?{query}"),
        None => format!("{href}/popover"),
    }
}

/// The filters. On the page, several groups are each a heading holding a
/// link that opens or closes the group (a search URL with the group's state
/// flipped), the options rendered only when it is open; a single group is
/// shown open under its name as a heading. In the popover, several groups
/// are plain disclosures. A closed group with selected options shows their
/// number beside its name. On the page, each option and group link has an
/// id, the links name their id as the focus of the page they lead to, and
/// the element the request names as its focus is autofocused; the group
/// holding it is open. In the popover the links carry no focus, and each
/// option's link runs its own search in the popover.
fn filters_section(filters: &[FilterModel], at: FiltersAt<'_>) -> Markup {
    let focus = match at {
        FiltersAt::Page(focus) => Some(focus),
        FiltersAt::Popover => None,
    };

    let single = filters.len() == 1;
    html! {
        section #filters.filters aria-labelledby="filters-heading" {
            h2 #filters-heading { "Filters" }
            @for filter in filters {
                @let group_id = format!("filter-{}", filter.id);
                @let summary_id = format!("{group_id}-summary");
                @let held = focus
                    .map(|f| filter_focus(
                        f,
                        &summary_id,
                        &option_prefix(SEARCH_OPTION, &filter.id),
                        filter
                            .options
                            .iter()
                            .filter(|o| o.toggle_href.is_some())
                            .map(|o| option_id(SEARCH_OPTION, &filter.id, &o.value)),
                    ));
                @let open = filter.shown_open(held.as_ref().is_some_and(|h| h.open));
                @let selected = filter.options.iter().filter(|o| o.selected).count();
                @let body = filter_body(filter, &at, &summary_id);
                @if single {
                    div.filter id=(group_id) {
                        h3 id=[focus.map(|_| &summary_id)] {
                            span.filter-name { (filter.name) }
                        }
                        (body)
                    }
                } @else if focus.is_some() {
                    @let body_id = format!("{group_id}-body");
                    div.filter id=(group_id) {
                        h3 {
                            a   id=(summary_id)
                                href=(format!("{}#{group_id}", filter.toggle_href))
                                aria-expanded=(open)
                                aria-controls=[open.then_some(&body_id)]
                                autofocus[held.as_ref().is_some_and(|h| h.summary)]
                            {
                                span.filter-name { (filter.name) }
                                @if !open && selected > 0 {
                                    " "
                                    span.filter-selected {
                                        (selected)
                                        span.sr-only { " selected" }
                                    }
                                }
                            }
                        }
                        @if open {
                            div id=(body_id) { (body) }
                        }
                    }
                } @else {
                    details.filter id=(group_id) open[open] {
                        summary {
                            span.filter-name { (filter.name) }
                            @if !open && selected > 0 {
                                " "
                                span.filter-selected { (selected) }
                            }
                        }
                        (body)
                    }
                }
            }
        }
    }
}

/// The options of `filter` and its Clear link, where the filters are shown
/// `at`; the Clear link names `summary_id` as the focus on the page.
fn filter_body(filter: &FilterModel, at: &FiltersAt<'_>, summary_id: &str) -> Markup {
    let compact = filter.options.len() > COMPACT_OPTIONS
        && filter.options.iter().all(|o| o.label.chars().count() <= COMPACT_LABEL_CHARS);
    html! {
        div.filter-body {
            ul.options.compact[compact] role="group" aria-label=(filter.name) {
                @for option in &filter.options {
                    @let id = option_id(SEARCH_OPTION, &filter.id, &option.value);
                    li {
                        @let (place, action) = match at {
                            FiltersAt::Page(focus) => (Some(Place { id: &id, focus }), None),
                            FiltersAt::Popover => {
                                (
                                    None,
                                    option
                                        .toggle_href
                                        .as_deref()
                                        .map(|href| {
                                            shared_datastar::get(popover_href(href))
                                                .retry_never()
                                                .to_string()
                                        }),
                                )
                            }
                        };
                        (filter_option(option, place, action))
                    }
                }
            }
            @if let Some(href) = &filter.clear_href {
                a   .clear
                    href=({
                        match at {
                            FiltersAt::Page(_) => href_with(href, summary_id),
                            FiltersAt::Popover => href.clone(),
                        }
                    })
                { "Clear " (filter.name) }
            }
        }
    }
}

/// The prefix of the ids of the options `prefix` of the group `group`.
pub fn option_prefix(prefix: &str, group: &str) -> String {
    format!("{prefix}-{}-", escape(group))
}

/// The id of the option `value` of the group `group`: its parts are
/// percent-encoded with `-` too, so the `-` joining them is unambiguous.
pub fn option_id(prefix: &str, group: &str, value: &str) -> String {
    format!("{}{}", option_prefix(prefix, group), escape(value))
}

fn escape(part: &str) -> String {
    encode(part).replace('-', "%2D")
}

/// Where an option stands on a page with a focus: its `id`, and the `focus`
/// the request names.
pub struct Place<'a> {
    pub id: &'a str,
    pub focus: &'a Focus,
}

/// What a request's focus makes of one filter.
pub struct FilterFocus {
    /// The request names the filter's summary or one of its options.
    pub open: bool,
    /// The summary is autofocused: the request names it, or names an option
    /// of the filter that is not one of its `linked` option ids.
    pub summary: bool,
}

/// What `focus` makes of the filter with the summary id `summary_id`, its
/// options' ids starting with `option_prefix` and `linked` its options
/// rendered as links.
pub fn filter_focus(
    focus: &Focus,
    summary_id: &str,
    option_prefix: &str,
    linked: impl IntoIterator<Item = String>,
) -> FilterFocus {
    let open = focus.is(summary_id) || focus.within(option_prefix);
    FilterFocus {
        open,
        summary: open && !linked.into_iter().any(|id| focus.is(&id)),
    }
}

/// One option: a link switching it, or plain text when it can be neither
/// selected nor cleared. A selected value shows selected whether or not it
/// is available. With a `place`, the element has its id, the link names it
/// as the focus of the page it leads to and is autofocused when the request
/// names it.
pub fn filter_option(option: &OptionModel, place: Option<Place<'_>>, action: Option<String>) -> Markup {
    let id = place.as_ref().map(|p| p.id);
    let autofocus = place.as_ref().is_some_and(|p| p.focus.is(p.id));
    let href = option
        .toggle_href
        .as_ref()
        .map(|href| id.map_or_else(|| href.clone(), |id| href_with(href, id)));
    match (&href, option.selected) {
        (Some(href), true) => html! {
            a   .opt
                .selected
                id=[id]
                href=(href)
                autofocus[autofocus]
                data-on:click__prevent=[&action]
                data-indicator:_busy[action.is_some()]
            {
                span.box aria-hidden="true" { "✓" }
                span {
                    (option.label)
                    span.sr-only { " (selected)" }
                }
            }
        },
        (Some(href), false) => html! {
            a   .opt
                id=[id]
                href=(href)
                autofocus[autofocus]
                data-on:click__prevent=[&action]
                data-indicator:_busy[action.is_some()]
            {
                span.box aria-hidden="true" {}
                span { (option.label) }
            }
        },
        (None, _) => html! {
            span.opt.unavailable id=[id] aria-disabled="true" {
                span.box aria-hidden="true" {}
                span {
                    (option.label)
                    span.sr-only { " (not available)" }
                }
            }
        },
    }
}

/// The labels of a filter's selected values, joined by ", ".
fn selected_labels(filter: &FilterModel) -> String {
    filter
        .options
        .iter()
        .filter(|o| o.selected)
        .map(|o| o.label.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

/// The search's settings as an empty result states them: the form, the
/// case, typo tolerance where it applies, and each filter's selection.
fn settings_line(query: &QueryModel, filters: &[FilterModel]) -> String {
    let mut line = String::from(match query.form {
        Form::Normalized => "Normalized form",
        Form::Diplomatic => "Diplomatic form",
    });
    line.push_str(match query.case {
        Case::Insensitive => " · case-insensitive",
        Case::Sensitive => " · case-sensitive",
    });
    if query.form == Form::Normalized && query.case == Case::Insensitive {
        line.push_str(if query.fuzzy.value {
            " · typo tolerance on"
        } else {
            " · typo tolerance off"
        });
    }
    for filter in filters {
        let selected = selected_labels(filter);
        if !selected.is_empty() {
            line.push_str(&format!(" · {}: {selected}", filter.name));
        }
    }
    line
}

pub fn message_box(message: &str, settings: Option<&str>) -> Markup {
    html! {
        div.message {
            p.message-text { (message) }
            @if let Some(settings) = settings {
                p.message-settings { (settings) }
            }
        }
    }
}

/// The text of each notice, in order, each once: the notices about the
/// address that could not be read are one.
pub fn notice_texts(notices: &[NoticeModel]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for notice in notices {
        let text = match notice {
            NoticeModel::SeparatorsNotIndexed { chars } => {
                let chars: Vec<String> = chars.iter().map(char::to_string).collect();
                format!("These characters are not searched: {}.", chars.join(" "))
            }
            NoticeModel::TooLong => "The search is too long; please shorten it.".to_string(),
            NoticeModel::TooManyWords => "The search has too many words; please use at most 10.".to_string(),
            NoticeModel::WildcardTooShort { kind, min } => {
                let (shape, place) = match kind {
                    Wildcard::Prefix => ("ending in *", "before the *"),
                    Wildcard::Suffix => ("starting with *", "after the *"),
                    Wildcard::Infix => ("starting and ending with *", "between the two *"),
                };
                format!("Please narrow your search: a word {shape} needs at least {min} characters {place}.")
            }
            NoticeModel::NoTokenCharacters => "The search contains nothing that can be searched.".to_string(),
            NoticeModel::ChipDuplicate => "This term is already added.".to_string(),
            NoticeModel::ChipsTooManyWords => "The terms may have at most 10 words in all.".to_string(),
            NoticeModel::UnknownVersion { .. }
            | NoticeModel::UnknownSyntax { .. }
            | NoticeModel::InvalidValue { .. }
            | NoticeModel::PageWithoutTarget
            | NoticeModel::QueryTruncated => "Part of the address could not be read and was ignored.".to_string(),
            NoticeModel::ViewNotSearched { value } => {
                format!("The view “{value}” is not searched; it was ignored.")
            }
            NoticeModel::ListingNotFound { value } => {
                format!("The listing “{value}” was not found; it was ignored.")
            }
            NoticeModel::GroupNotFound { value } => {
                let group = if value.is_empty() { "Other" } else { value };
                format!("The group “{group}” was not found; it was ignored.")
            }
            NoticeModel::FilterUnknown { id } => {
                format!("There is no filter “{id}”; it was ignored.")
            }
            NoticeModel::FilterValueUnknown { name, value, .. } => {
                format!("{name} has no value “{value}”; it was ignored.")
            }
        };
        if !out.contains(&text) {
            out.push(text);
        }
    }
    out
}

/// `n` with a comma between each group of three digits.
pub fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, d) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(d);
    }
    out
}

/// The longest label, in characters, of a filter laid out as a grid.
pub const COMPACT_LABEL_CHARS: usize = 12;

/// The element each popover answer replaces.
pub const POPOVER_TARGET: &str = "#scoped-search-results > .popover-results";

/// The prefix of the ids of the search options.
const SEARCH_SWITCH: &str = "search-switch";

/// The prefix of the ids of the search page's options.
const SEARCH_OPTION: &str = "search-opt";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presenter::search_page::query_model;

    #[test]
    fn a_wildcard_notice_names_its_kind_and_minimum() {
        let text = |kind, min| notice_texts(&[NoticeModel::WildcardTooShort { kind, min }]);
        assert_eq!(
            text(Wildcard::Prefix, 2),
            ["Please narrow your search: a word ending in * needs at least 2 characters before the *."]
        );
        assert_eq!(
            text(Wildcard::Suffix, 3),
            ["Please narrow your search: a word starting with * needs at least 3 characters after the *."]
        );
        assert_eq!(
            text(Wildcard::Infix, 4),
            ["Please narrow your search: a word starting and ending with * needs at least 4 characters between the two *."]
        );
    }

    #[test]
    fn option_ids_keep_their_parts_apart() {
        assert_eq!(option_id("p", "a-b", "c-d"), "p-a%2Db-c%2Dd");
        assert_ne!(option_id("p", "a", "b-c"), option_id("p", "a-b", "c"));
        assert!(option_id("p", "a", "b").starts_with(&option_prefix("p", "a")));
    }

    static ROOT: std::sync::LazyLock<ProjectRoot> =
        std::sync::LazyLock::new(|| ProjectRoot::new(&crate::presenter::Base::default(), "bibles"));

    static DEFAULT_LABELS: UiLabels = UiLabels::DEFAULT;

    fn edition() -> Edition<'static> {
        Edition {
            root: &ROOT,
            title: "Bibles",
            links: Vec::new(),
            theme: None,
            labels: &DEFAULT_LABELS,
        }
    }

    fn model(state: PageState) -> PageModel {
        PageModel {
            query: query_model(&SearchRequest::new("luz")),
            filters: Vec::new(),
            state,
            notices: Vec::new(),
            incomplete: Vec::new(),
            results: Vec::new(),
        }
    }

    #[test]
    fn a_search_too_broad_says_so() {
        let html = answer_page(
            &edition(),
            None,
            &model(PageState::TooBroad),
            &SearchRequest::new("luz"),
            &Focus::default(),
            &facts(&[], &[]),
        )
        .into_string();
        assert!(html.contains(r#"<p class="message-text">Search too broad, please narrow it.</p>"#));
    }

    #[test]
    fn incomplete_words_carry_their_numbers_with_separators() {
        let mut page = model(PageState::Found);
        page.incomplete.push(crate::presenter::search_page::IncompleteWord {
            word: "ge*".into(),
            matched: 12_345,
            used: 1_000,
        });
        let html = answer_page(
            &edition(),
            None,
            &page,
            &SearchRequest::new("ge*"),
            &Focus::default(),
            &facts(&[], &[]),
        )
        .into_string();
        assert!(html.contains(
            "Incomplete result: “ge*” matches 12,345 words; the 1,000 most frequent were \
             searched. Narrow the search for a complete result."
        ));
    }

    #[test]
    fn numbers_group_their_digits_by_three() {
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(1000), "1,000");
        assert_eq!(thousands(1_234_567), "1,234,567");
    }

    use crate::presenter::search_service::NotesIndexed;

    fn facts<'a>(substitutions: &[(&'a str, &'a str)], escapable: &[char]) -> HelpFacts<'a> {
        HelpFacts {
            substitutions: substitutions.to_vec(),
            escapable: escapable.to_vec(),
            notes: NotesIndexed::None,
        }
    }

    #[test]
    fn the_help_lists_the_projects_substitutions_in_order() {
        let html = help::help_popover(&facts(&[("ß", "ss"), ("th", "t"), ("ae", "ä")], &[])).into_string();
        assert!(html.contains(
            "Normalization widens the search: accents and other marks are ignored; in \
             case-insensitive search, ſ also counts as s and ß as ss."
        ));
        assert!(html.contains("In this edition these spellings also count as the same:"));
        let at = |needle: &str| html.find(needle).expect(needle);
        assert!(at("ß → ss") < at("th → t"));
        assert!(at("th → t") < at("ae → ä"));
    }

    #[test]
    fn the_help_offers_escaping_for_the_indexed_syntax_characters_only() {
        let html = help::help_popover(&facts(&[], &['*'])).into_string();
        assert!(html.contains(r#"<dt><code class="example">\*</code></dt>"#));
        assert!(html.contains("Search for the character itself (escaping)."));
    }

    #[test]
    fn the_help_says_how_the_edition_indexes_notes() {
        let mut f = facts(&[], &[]);
        f.notes = NotesIndexed::All;
        let html = help::help_popover(&f).into_string();
        assert!(html.contains("In this edition, notes are searched."));
    }

    #[test]
    fn the_chip_help_explains_chips_wildcards_and_limits() {
        use crate::ir::search_query::{BUDGET, MAX_QUERY_WORDS, MAX_TERMS};
        let html = help::chip_help_popover("Text", &facts(&[], &[]), "/s").into_string();
        assert!(html.contains(&format!(r#"id="{}""#, help::FINDER_TEXT_HELP_ID)));
        assert!(html.contains("Help on Text"));
        assert!(html.contains("<h2>Chips</h2>"));
        assert!(html.contains(r#"<code class="example">*geld</code>"#));
        assert!(html.contains(r#"<code class="example">Cicero Att*</code>"#));
        assert!(html.contains(&format!("At most {MAX_QUERY_WORDS} words across all chips.")));
        assert!(html.contains(&format!(
            "A chip whose * matches more than {} words is marked “too broad” and finds nothing.",
            thousands(MAX_TERMS)
        )));
        assert!(html.contains(&format!(
            "Chips not searched within {} seconds are marked “not answered in time” and find nothing.",
            BUDGET.as_secs()
        )));
    }
}
