//! The reader search page's model: what a results page shows of the query,
//! the filters, the state, the notices and the incomplete words, every
//! search link built here, canonical, for a renderer to lay out without
//! deriving anything. Built from a [`SearchPage`]; the contract
//! is in `docs/architecture/search-index.md` ("Presenter search", "Page
//! model").

use std::collections::{BTreeMap, BTreeSet};

use crate::ir::search_dimensions::VIEW_DIMENSION_ID;
use crate::ir::search_query::{
    Case, Content, Entries, Entry, Form, LandingMarks, ListingResults, MarkRange, Notice, OccurrenceId, Page, Snippet,
    ViewResults, Wildcard, OVERVIEW_ENTRIES,
};
use crate::ir::types::NodeId;
use crate::presenter::project_root::ProjectRoot;
use crate::presenter::search_service::{PageNotice, ProjectSearch, SearchPage, SearchState};
use crate::presenter::search_url::{
    encode, landing_href, search_href, Hit, Landing, SearchRequest, UrlNotice, FILTER_PREFIX,
};
use crate::presenter::Base;
use crate::processing::dom_generator_ir::{MarkMap, MarkSegment};

/// A search page as a renderer shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageModel {
    pub query: QueryModel,
    /// The View filter first (only in the project search with more than
    /// one searched view), then the offered filters with an offered value
    /// ([`ProjectSearch::offered_filters`]).
    pub filters: Vec<FilterModel>,
    pub state: PageState,
    /// What the request and the query raised, each once.
    pub notices: Vec<NoticeModel>,
    /// The query words whose term cap dropped terms.
    pub incomplete: Vec<IncompleteWord>,
    /// With [`PageState::Found`], the views with an entry, in view order;
    /// none found is an empty list.
    pub results: Vec<ViewModel>,
}

/// One view's listings, shown as a disclosure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewModel {
    pub slug: String,
    pub label: String,
    /// The number of entries of the view's one listing; `None` with
    /// several.
    pub entries_total: Option<usize>,
    pub listings: Vec<ListingModel>,
}

/// One listing of a view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListingModel {
    pub id: String,
    /// The configured name; the view's label for the unit listing.
    pub name: String,
    /// The view's own units, listed with their labels.
    pub unit_listing: bool,
    /// Its distinct entries.
    pub entries_total: usize,
    /// A term cap dropped terms: every number of the page reads "at least".
    pub at_least: bool,
    pub content: ContentModel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContentModel {
    Entries(EntriesModel),
    Groups(GroupsModel),
}

/// A grouped listing: a page of groups, or the one group shown on its
/// own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupsModel {
    /// The listing's number of groups.
    pub total: usize,
    pub items: Vec<GroupModel>,
    /// The page of groups; `None` when one group is shown on its own.
    pub page: Option<PageLinks>,
    /// Back from the listing shown on its own, a page of its groups: the
    /// overview.
    pub overview_href: Option<String>,
}

/// One group, shown as a disclosure headed by its value's label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupModel {
    pub dimension_id: String,
    pub dimension_name: String,
    /// `None`: the group of no value, last.
    pub value: Option<GroupValueModel>,
    pub entries: EntriesModel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupValueModel {
    pub value: String,
    pub label: String,
}

/// The entries of a plain listing or of a group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntriesModel {
    /// Its entries (an entry in two groups counts in each).
    pub total: usize,
    /// The first ten, or one page shown on its own.
    pub items: Vec<EntryModel>,
    /// "Show all": present in a listing or group of more than ten entries
    /// that is not shown on its own.
    pub show_all_href: Option<String>,
    /// The page of entries shown on its own, with the way back.
    pub page: Option<EntriesPage>,
}

/// A page of entries shown on its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntriesPage {
    pub links: PageLinks,
    /// Back from "show all": the page of groups the group is on past the
    /// first, else the overview.
    pub overview_href: String,
}

/// A page of entries or groups: its number among `count`, and the
/// previous and next pages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageLinks {
    pub number: usize,
    pub count: usize,
    /// The page asked for, past the last.
    pub resolved_from: Option<u32>,
    pub prev_href: Option<String>,
    pub next_href: Option<String>,
}

/// One entry: the whole of it is one link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryModel {
    /// The entity's label; in the unit listing and for "Other passages",
    /// the unit's label; `None` for a unit in no reading route.
    pub label: Option<String>,
    /// A segment of the listing's "Other passages", after its entities.
    pub other_passage: bool,
    /// The landing URL of the unit of the entry's link target, its hit
    /// requested; `None` when the hit lies in no unit.
    pub link: Option<String>,
    /// The label of the unit the link opens; `None` in the unit listing
    /// and without a link.
    pub unit_label: Option<String>,
    /// The readings of the snippet's places: a reading's `@wit` as given,
    /// else (without one, or an empty one) its element's name.
    pub readings: Vec<String>,
    /// `None` when the listing's snippets are off.
    pub snippet: Option<Snippet>,
}

/// What a reading page opened from a result draws of the search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LandingModel {
    /// The results page the reader came from.
    pub back_to_results_href: String,
    /// The occurrences to mark: the requested one first.
    pub marks: Vec<MarkModel>,
    /// The landing's hit is among the marks, first.
    pub requested: bool,
}

/// One marked occurrence: its ranges, drawn with `id` on the first part a
/// page draws.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkModel {
    /// `hit-{row}-{first}-{last}`.
    pub id: String,
    pub ranges: Vec<MarkRange>,
    pub approximate: bool,
}

/// The query and its switches as the request states them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryModel {
    /// As typed.
    pub q: String,
    pub form: Form,
    pub case: Case,
    pub fuzzy: FuzzyModel,
}

/// The typo-tolerance switch: its value is kept whether or not it applies.
/// It applies only to normalized, case-insensitive search.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FuzzyModel {
    pub value: bool,
    pub effective: bool,
}

/// One filter: the View filter or a filter dimension.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilterModel {
    /// [`VIEW_DIMENSION_ID`] for the View filter, else the dimension id.
    pub id: String,
    pub name: String,
    /// Every value in the searched views, in view order, then the view's
    /// file display order, then document order.
    pub options: Vec<OptionModel>,
    /// Clears this filter; present when a value is selected.
    pub clear_href: Option<String>,
    /// The request's state of the group: `Some(true)` open, `Some(false)`
    /// closed, `None` unset.
    pub open: Option<bool>,
    /// The results page with this group shown in the state other than the
    /// one it is shown in without a focus ([`FilterModel::shown_open`]).
    pub toggle_href: String,
}

/// A filter with more options than this, all with short labels, is laid out
/// as a compact grid; a group with more than this many options is closed
/// unless it holds a selection or the focus.
pub const COMPACT_OPTIONS: usize = 8;

impl FilterModel {
    /// Whether the group is shown open: as the request says, else when it
    /// has few options, a selection or the focus (`held`).
    pub fn shown_open(&self, held: bool) -> bool {
        self.open
            .unwrap_or_else(|| self.options.len() <= COMPACT_OPTIONS || self.options.iter().any(|o| o.selected) || held)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptionModel {
    pub value: String,
    pub label: String,
    pub selected: bool,
    /// It co-occurs with the other filters' selections.
    pub available: bool,
    /// Switches exactly this value; absent when it is neither available
    /// nor selected.
    pub toggle_href: Option<String>,
}

/// What the page shows below the form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageState {
    /// The query is empty: the form with its defaults and the filters.
    NoQuery,
    /// The query cannot run; the reason is among the notices.
    Blocked,
    /// The budget passed before the search finished.
    TooBroad,
    /// The search ran.
    Found,
}

/// A notice as the page shows it. Values are attacker text, cut as a URL
/// notice cuts them; a renderer escapes them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoticeModel {
    /// The search ran; these characters are separators, not indexed.
    SeparatorsNotIndexed {
        chars: Vec<char>,
    },
    TooLong,
    TooManyWords,
    WildcardTooShort {
        kind: Wildcard,
        min: usize,
    },
    NoTokenCharacters,
    /// A finder's free-text chip that is already added.
    ChipDuplicate,
    /// A finder's free-text chips that would have more words than may be
    /// searched.
    ChipsTooManyWords,
    UnknownVersion {
        value: String,
    },
    UnknownSyntax {
        value: String,
    },
    InvalidValue {
        param: &'static str,
        value: String,
    },
    /// `in`, `group`, `page` or `gpage` without `set`, once.
    PageWithoutTarget,
    QueryTruncated,
    ViewNotSearched {
        value: String,
    },
    ListingNotFound {
        value: String,
    },
    /// A filter that names no filter dimension of the project: an id of
    /// another dimension or none, or a name after `f.` that is no
    /// dimension id.
    FilterUnknown {
        id: String,
    },
    /// A value that is no value of the filter `id`, named `name`, in the
    /// searched views.
    FilterValueUnknown {
        id: String,
        name: String,
        value: String,
    },
    /// `value` is empty for the group of no value asked of a listing that
    /// is not grouped.
    GroupNotFound {
        value: String,
    },
}

/// A query word whose expansion kept `used` of its `matched` terms.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncompleteWord {
    /// As typed: the word's tokens joined by spaces, a prefix with its `*`.
    pub word: String,
    pub matched: usize,
    pub used: usize,
}

/// The model of `page`, a search of `project` (its slug) in `search`.
pub fn page_model(base: &Base, project: &str, search: &ProjectSearch, page: &SearchPage) -> PageModel {
    let root = ProjectRoot::new(base, project);
    let links = Links { root: &root, search };
    let request = &page.request;
    let query = query_model(request);

    let mut notices = Vec::new();
    for notice in &page.notices {
        let model = page_notice(notice, search);
        if !notices.contains(&model) {
            notices.push(model);
        }
    }
    let mut views = Vec::new();
    let (state, incomplete) = match &page.state {
        SearchState::NoQuery => (PageState::NoQuery, Vec::new()),
        SearchState::Blocked(notice) => {
            notices.push(query_notice(notice));
            (PageState::Blocked, Vec::new())
        }
        SearchState::TooBroad => (PageState::TooBroad, Vec::new()),
        SearchState::Found { notices: found, results } => {
            notices.extend(found.iter().map(query_notice));
            views = found_views(&links, request, &results.views);
            let words = search.query_words(request);
            let incomplete = results
                .capped
                .iter()
                .map(|c| IncompleteWord {
                    word: words.get(c.word).cloned().expect("the search ran the words of this parse"),
                    matched: c.matched,
                    used: c.used,
                })
                .collect();
            (PageState::Found, incomplete)
        }
    };

    PageModel {
        query,
        filters: filters(&links, page),
        state,
        notices,
        incomplete,
        results: views,
    }
}

/// The query and switches of `request`, as its page's form shows them.
pub fn query_model(request: &SearchRequest) -> QueryModel {
    QueryModel {
        q: request.q.clone(),
        form: request.form,
        case: request.case,
        fuzzy: FuzzyModel {
            value: request.fuzzy,
            effective: request.switches().fuzzy_effective(),
        },
    }
}

/// The page's links: every one is the canonical URL of a request derived
/// from the page's own ([`ProjectSearch::canonical`]), so no link differs
/// from the URL the same search has elsewhere.
struct Links<'a> {
    root: &'a ProjectRoot,
    search: &'a ProjectSearch,
}

impl Links<'_> {
    /// The link to `request`.
    fn to(&self, request: SearchRequest) -> String {
        search_href(self.root, &self.search.canonical(request))
    }

    /// The landing link of `entry`, a result of `request` in the view
    /// `view`: the presenter's unit route for its target's unit — a window
    /// by its declared id (`?w=`), a chunk by its position — the search,
    /// the build and the hit, and the hit's mark as its fragment.
    fn landing(&self, request: &SearchRequest, view: &str, entry: &Entry) -> Option<String> {
        let target = entry.target.as_ref()?;
        let unit = match &target.route.window_id {
            Some(window) => format!("{}?w={}", self.root.view(view), encode(window)),
            None => self.root.chunk(view, target.route.position),
        };
        let o = target.occurrence;
        let hit = Hit {
            row: o.row_id,
            first: u32::try_from(o.first).expect("token positions fit u32"),
            last: u32::try_from(o.last).expect("token positions fit u32"),
        };
        let request = self.search.canonical(request.clone());
        Some(format!(
            "{}#{}",
            landing_href(&unit, &request, &self.search.build, hit),
            mark_id(&o)
        ))
    }
}

/// The id of the mark of occurrence `o` on a reading page.
fn mark_id(o: &OccurrenceId) -> String {
    format!("hit-{}-{}-{}", o.row_id, o.first, o.last)
}

/// The model of every view of the results of `request`.
fn found_views(links: &Links<'_>, request: &SearchRequest, views: &[ViewResults]) -> Vec<ViewModel> {
    views
        .iter()
        .map(|view| ViewModel {
            slug: view.slug.clone(),
            label: view.label.clone(),
            entries_total: view.entries_total,
            listings: view
                .listings
                .iter()
                .map(|listing| listing_model(links, request, &view.slug, listing))
                .collect(),
        })
        .collect()
}

fn listing_model(links: &Links<'_>, request: &SearchRequest, view: &str, listing: &ListingResults) -> ListingModel {
    let id = listing.id.as_str();
    // The listing is shown on its own when the request targets it in this
    // view (without `in`, the first view where it has an entry: the one
    // the results show).
    let own = request
        .target
        .as_ref()
        .is_some_and(|t| t.listing == id && t.view.as_deref().is_none_or(|v| v == view));
    let on_own = |n: usize| -> SearchRequest {
        let n = u32::try_from(n).expect("page numbers fit u32");
        if own {
            request.on_groups_page(n)
        } else {
            request.show_all(view, id).on_groups_page(n)
        }
    };
    let content = match &listing.content {
        Content::Entries(entries) => {
            ContentModel::Entries(entries_model(links, request, view, listing, entries, || {
                request.show_all(view, id)
            }))
        }
        Content::Groups(groups) => ContentModel::Groups(GroupsModel {
            total: groups.total,
            items: groups
                .items
                .iter()
                .map(|g| {
                    let value = g
                        .value
                        .as_ref()
                        .map(|v| GroupValueModel { value: v.value.clone(), label: v.label.clone() });
                    let group = g.value.as_ref().map_or("", |v| v.value.as_str());
                    GroupModel {
                        dimension_id: g.dimension.as_str().to_string(),
                        dimension_name: links
                            .search
                            .dimensions
                            .iter()
                            .find(|d| d.id == g.dimension)
                            .map(|d| d.name.clone())
                            .expect("a grouping names a dimension of the project"),
                        value,
                        entries: entries_model(links, request, view, listing, &g.entries, || {
                            request.show_group(view, id, group)
                        }),
                    }
                })
                .collect(),
            page: groups.page.as_ref().map(|p| page_links(links, p, on_own)),
            overview_href: (own && groups.page.is_some()).then(|| links.to(request.overview())),
        }),
    };
    ListingModel {
        id: listing.id.clone(),
        name: listing.name.clone(),
        unit_listing: listing.unit_listing,
        entries_total: listing.total,
        at_least: listing.at_least,
        content,
    }
}

/// The model of `entries` of `listing` in the view `view`; `show_all` is
/// the request that shows them on their own.
fn entries_model(
    links: &Links<'_>,
    request: &SearchRequest,
    view: &str,
    listing: &ListingResults,
    entries: &Entries,
    show_all: impl Fn() -> SearchRequest,
) -> EntriesModel {
    let page = entries.page.as_ref().map(|p| EntriesPage {
        links: page_links(links, p, |n| request.on_page(u32::try_from(n).expect("page numbers fit u32"))),
        overview_href: links.to(request.overview()),
    });
    EntriesModel {
        total: entries.total,
        items: entries
            .items
            .iter()
            .map(|e| EntryModel {
                label: e.entity_label.clone().or_else(|| e.route.as_ref().map(|r| r.label.clone())),
                other_passage: !listing.unit_listing && e.entity_label.is_none(),
                link: links.landing(request, view, e),
                unit_label: e.unit_label.clone(),
                readings: e
                    .readings
                    .iter()
                    .map(|r| match r.wit.as_deref() {
                        Some(wit) if !wit.trim().is_empty() => wit.to_string(),
                        _ => r.element.clone(),
                    })
                    .collect(),
                snippet: e.snippet.clone(),
            })
            .collect(),
        show_all_href: (page.is_none() && entries.total > OVERVIEW_ENTRIES).then(|| links.to(show_all())),
        page,
    }
}

/// The links of `page`; `at` is the request of page `n`.
fn page_links(links: &Links<'_>, page: &Page, at: impl Fn(usize) -> SearchRequest) -> PageLinks {
    PageLinks {
        number: page.number,
        count: page.count,
        resolved_from: page.resolved_from,
        prev_href: (page.number > 1).then(|| links.to(at(page.number - 1))),
        next_href: (page.number < page.count).then(|| links.to(at(page.number + 1))),
    }
}

/// The model of a reading page opened from a result of `search`, a
/// project published as `project`: the search `landing` carries and the
/// `marks` the service resolved (`None`: the page draws none).
pub fn landing_model(
    base: &Base,
    project: &str,
    search: &ProjectSearch,
    landing: &Landing,
    marks: Option<&LandingMarks>,
) -> LandingModel {
    let root = ProjectRoot::new(base, project);
    let links = Links { root: &root, search };
    let requested = marks.is_some_and(|m| m.requested);
    let marks: Vec<MarkModel> = marks
        .map(|m| {
            m.occurrences
                .iter()
                .map(|o| MarkModel {
                    id: mark_id(&o.occurrence),
                    ranges: o.ranges.clone(),
                    approximate: o.approximate,
                })
                .collect()
        })
        .unwrap_or_default();
    LandingModel {
        back_to_results_href: links.to(search.validated(landing.request.clone(), &mut Vec::new())),
        requested,
        marks,
    }
}

/// The marks `landing` draws, per text node. Where occurrences overlap (a
/// phrase and one of its words), each part is drawn once, for the
/// earliest-listed occurrence covering it, so the requested one is drawn
/// whole; parts of one occurrence that meet are one mark. Every part
/// carries its occurrence's id, which a page emits on the first it draws.
pub fn mark_map(landing: &LandingModel) -> MarkMap {
    // Per node, every range with the index of its occurrence.
    let mut ranges: BTreeMap<i64, Vec<(usize, usize, usize)>> = BTreeMap::new();
    for (i, mark) in landing.marks.iter().enumerate() {
        for r in &mark.ranges {
            ranges.entry(r.node).or_default().push((r.start, r.end, i));
        }
    }
    // Per node, its drawn parts with the occurrence each is drawn for.
    let mut owned: BTreeMap<i64, Vec<(usize, usize, usize)>> = BTreeMap::new();
    for (node, ranges) in &ranges {
        let mut bounds: Vec<usize> = ranges.iter().flat_map(|&(s, e, _)| [s, e]).collect();
        bounds.sort_unstable();
        bounds.dedup();
        let parts = owned.entry(*node).or_default();
        for pair in bounds.windows(2) {
            let (start, end) = (pair[0], pair[1]);
            let Some(owner) = ranges
                .iter()
                .filter(|&&(s, e, _)| s <= start && end <= e)
                .map(|&(_, _, i)| i)
                .min()
            else {
                continue;
            };
            match parts.last_mut() {
                Some(last) if last.1 == start && last.2 == owner => last.1 = end,
                _ => parts.push((start, end, owner)),
            }
        }
    }
    owned
        .into_iter()
        .map(|(node, parts)| {
            let segments = parts
                .into_iter()
                .map(|(start, end, owner)| {
                    let mark = &landing.marks[owner];
                    MarkSegment {
                        start,
                        end,
                        id: mark.id.clone(),
                        approximate: mark.approximate,
                        requested: owner == 0 && landing.requested,
                    }
                })
                .collect();
            (NodeId(node), segments)
        })
        .collect()
}

fn filters(links: &Links<'_>, page: &SearchPage) -> Vec<FilterModel> {
    let request = &page.request;
    let search = links.search;
    let mut out = Vec::new();
    if request.scope.is_none() && search.views.len() > 1 {
        debug_assert_eq!(search.values.views.len(), search.views.len());
        debug_assert_eq!(page.availability.views.len(), search.views.len());
        let options = search
            .values
            .views
            .iter()
            .zip(&page.availability.views)
            .zip(&search.views)
            .map(|((value, &available), view)| (view.slug.clone(), value.label.clone(), available));
        out.push(filter(
            links,
            request,
            VIEW_DIMENSION_ID,
            &search.view_filter_label,
            &request.views,
            options,
        ));
    }
    let none = BTreeSet::new();
    for offered in search.offered_filters(request) {
        let (dimension, values) = (offered.dimension, offered.values);
        let shown = offered.offered_values();
        if shown.is_empty() {
            continue;
        }
        let id = dimension.id.as_str();
        let available = page
            .availability
            .dimensions
            .iter()
            .find(|o| o.dimension == dimension.id)
            .map(|o| o.available.as_slice())
            .expect("every filter's options are computed");
        debug_assert_eq!(available.len(), values.values.len());
        let options = shown.into_iter().map(|(i, v)| (v.value.clone(), v.label.clone(), available[i]));
        let selected = request.filters.get(id).unwrap_or(&none);
        out.push(filter(links, request, id, &dimension.name, selected, options));
    }
    out
}

/// The filter `id` named `name` with `options` (value, label, available),
/// `selected` in `request`. A selected value is shown selected whether or
/// not it is available.
fn filter(
    links: &Links<'_>,
    request: &SearchRequest,
    id: &str,
    name: &str,
    selected: &BTreeSet<String>,
    options: impl Iterator<Item = (String, String, bool)>,
) -> FilterModel {
    let options = options
        .map(|(value, label, available)| {
            let is_selected = selected.contains(&value);
            let toggle_href = (available || is_selected).then(|| links.to(request.toggle_filter(id, &value)));
            OptionModel { value, label, selected: is_selected, available, toggle_href }
        })
        .collect();
    let mut model = FilterModel {
        id: id.to_string(),
        name: name.to_string(),
        options,
        clear_href: (!selected.is_empty()).then(|| links.to(request.clear_filter(id))),
        open: request.group_state(id),
        toggle_href: String::new(),
    };
    model.toggle_href = links.to(request.with_group_open(id, !model.shown_open(false)));
    model
}

fn page_notice(notice: &PageNotice, search: &ProjectSearch) -> NoticeModel {
    match notice {
        PageNotice::Url(url) => match url {
            UrlNotice::UnknownVersion(value) => NoticeModel::UnknownVersion { value: value.clone() },
            UrlNotice::UnknownSyntax(value) => NoticeModel::UnknownSyntax { value: value.clone() },
            UrlNotice::InvalidValue { param, value } => NoticeModel::InvalidValue { param, value: value.clone() },
            UrlNotice::InvalidFilter(name) => NoticeModel::FilterUnknown {
                id: name.strip_prefix(FILTER_PREFIX).unwrap_or(name).to_string(),
            },
            UrlNotice::WithoutTarget(_) => NoticeModel::PageWithoutTarget,
            UrlNotice::QueryTruncated => NoticeModel::QueryTruncated,
        },
        PageNotice::ViewNotSearched(value) => NoticeModel::ViewNotSearched { value: value.clone() },
        PageNotice::ListingNotFound(value) => NoticeModel::ListingNotFound { value: value.clone() },
        PageNotice::GroupNotFound(value) => NoticeModel::GroupNotFound { value: value.clone() },
        PageNotice::FilterUnknown(id) => NoticeModel::FilterUnknown { id: id.clone() },
        PageNotice::FilterValueUnknown { filter, value } => NoticeModel::FilterValueUnknown {
            id: filter.clone(),
            name: search
                .dimensions
                .iter()
                .find(|d| d.id.as_str() == filter)
                .map(|d| d.name.clone())
                .expect("a value is checked only for a filter dimension"),
            value: value.clone(),
        },
    }
}

pub fn query_notice(notice: &Notice) -> NoticeModel {
    match notice {
        Notice::TooLong => NoticeModel::TooLong,
        Notice::TooManyWords => NoticeModel::TooManyWords,
        Notice::WildcardTooShort { kind, min } => NoticeModel::WildcardTooShort { kind: *kind, min: *min },
        Notice::NoTokenCharacter => NoticeModel::NoTokenCharacters,
        Notice::SeparatorsNotIndexed(chars) => NoticeModel::SeparatorsNotIndexed { chars: chars.clone() },
    }
}
