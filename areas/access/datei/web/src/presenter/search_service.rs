//! The presenter's search service: what one project's searches share, the
//! limit on searches running at once, and a search's answer.
//! The contract is in `docs/architecture/search-index.md` ("Presenter
//! search").

use std::collections::BTreeSet;
use std::time::Instant;

use crate::ir::search_dimensions::{Dimension, DimensionId, VIEW_DIMENSION_ID};
use crate::ir::search_profile::{RuleKind, SearchProfile};
use crate::ir::search_query::{
    self, Availability, Case, DimensionValues, Form, Notice, ParseOutcome, ProjectValues, Results, Selected, Selection,
    Switches, Vocabulary, WordMatch, UNITS,
};
use crate::ir::ViewId;
use crate::presenter::search_url::{clip, Build, SearchRequest, UrlNotice};

/// A view the project's reader search covers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchedView {
    pub id: ViewId,
    pub slug: String,
    /// The ids of the view's configured result sets.
    pub set_ids: Vec<String>,
    /// The view's view-scoped search, when it has one.
    pub scoped: Option<ScopedSearch>,
}

/// A view's view-scoped search: the project search restricted to the view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopedSearch {
    /// The configured label.
    pub label: String,
    /// What one of its results is, for its help (`search.scoped_result_name`).
    pub result_name: Option<String>,
    /// The filters it offers, in the configured order: each dimension with
    /// the positions, in its values, of the values present in the view's
    /// files.
    pub filters: Vec<(DimensionId, Vec<usize>)>,
}

/// One filter a search offers.
#[derive(Debug, Clone, Copy)]
pub struct OfferedFilter<'a> {
    pub dimension: &'a Dimension,
    pub values: &'a DimensionValues,
    /// The positions in [`DimensionValues::values`] of the values offered;
    /// `None` offers every value.
    offered: Option<&'a [usize]>,
}

impl<'a> OfferedFilter<'a> {
    /// The values offered, each with its position in
    /// [`DimensionValues::values`], in value order.
    pub fn offered_values(self) -> Vec<(usize, &'a search_query::Value)> {
        match self.offered {
            Some(positions) => positions.iter().map(|&i| (i, &self.values.values[i])).collect(),
            None => self.values.values.iter().enumerate().collect(),
        }
    }

    fn offers(self, value: &str) -> bool {
        match self.offered {
            Some(positions) => positions.iter().any(|&i| self.values.values[i].value == value),
            None => self.values.values.iter().any(|v| v.value == value),
        }
    }
}

impl SearchedView {
    /// The view has the listing `id`: a configured set, or the unit
    /// listing when it has none.
    fn lists(&self, id: &str) -> bool {
        if id == UNITS {
            self.set_ids.is_empty()
        } else {
            self.set_ids.iter().any(|s| s == id)
        }
    }
}

/// What every search of a project shares, loaded once when the presenter
/// starts.
#[derive(Debug)]
pub struct ProjectSearch {
    pub vocab: Vocabulary,
    pub profile: SearchProfile,
    /// The heading of the built-in view filter, as the project configures it.
    pub view_filter_label: String,
    /// The build of the stored index fingerprint.
    pub build: Build,
    /// The searched views in view order.
    pub views: Vec<SearchedView>,
    /// The project's dimensions, in configured order.
    pub dimensions: Vec<Dimension>,
    /// The values of the View dimension (the searched views) and of
    /// [`Self::dimensions`], in the same orders, in the searched views.
    pub values: ProjectValues,
}

/// What the search helps say about the project's search profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelpFacts<'a> {
    /// The spelling substitutions as (from, to), in the order the
    /// normalized form applies them.
    pub substitutions: Vec<(&'a str, &'a str)>,
    /// The query syntax characters (`*`, `"`, `\`) the profile indexes, in
    /// that order: only these can be searched for with a backslash.
    pub escapable: Vec<char>,
    /// How the profile indexes `<note>`.
    pub notes: NotesIndexed,
}

/// How a search profile indexes `<note>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotesIndexed {
    /// No rule omits a note.
    All,
    /// A rule for every note omits it.
    None,
    /// A rule with a condition omits some notes.
    Some,
}

impl ProjectSearch {
    /// What the search helps say about the project's search profile.
    pub fn help_facts(&self) -> HelpFacts<'_> {
        let chars = &self.profile.chars;
        let indexed = |c: char| {
            chars
                .extra_word_chars
                .iter()
                .chain(&chars.standalone_chars)
                .any(|s| s.chars().eq([c]))
        };
        let omits: Vec<bool> = self
            .profile
            .rule
            .iter()
            .filter(|r| r.element == "note" && r.kind == RuleKind::Omit)
            .map(|r| r.attr.is_none() && r.ancestor.is_none())
            .collect();
        let notes = if omits.iter().any(|&every| every) {
            NotesIndexed::None
        } else if omits.is_empty() {
            NotesIndexed::All
        } else {
            NotesIndexed::Some
        };
        HelpFacts {
            substitutions: self
                .profile
                .substitution
                .iter()
                .map(|s| (s.from.as_str(), s.to.as_str()))
                .collect(),
            escapable: ['*', '"', '\\'].into_iter().filter(|&c| indexed(c)).collect(),
            notes,
        }
    }

    /// Whether the view `slug` lists configured result sets.
    pub fn has_result_sets(&self, slug: &str) -> bool {
        self.views.iter().any(|v| v.slug == slug && !v.set_ids.is_empty())
    }

    /// The view-scoped search of the view `slug`.
    pub fn scope(&self, slug: &str) -> Option<&ScopedSearch> {
        self.views.iter().find(|v| v.slug == slug)?.scoped.as_ref()
    }

    /// The filters the search `request` states offers: its scope's, in the
    /// scope's order, with the values present in the view; the project
    /// search's, every filter dimension in configured order with every
    /// value in the searched views. A scope that names no view-scoped
    /// search offers the project search's.
    pub fn offered_filters(&self, request: &SearchRequest) -> Vec<OfferedFilter<'_>> {
        let values = |id: &DimensionId| {
            self.values
                .dimensions
                .iter()
                .find(|v| v.id == *id)
                .expect("values are loaded for every dimension")
        };
        let dimension = |id: &DimensionId| {
            self.dimensions
                .iter()
                .find(|d| d.id == *id)
                .expect("a scoped filter is a dimension")
        };
        match request.scope.as_deref().and_then(|s| self.scope(s)) {
            Some(scoped) => scoped
                .filters
                .iter()
                .map(|(id, present)| OfferedFilter {
                    dimension: dimension(id),
                    values: values(id),
                    offered: Some(present),
                })
                .collect(),
            None => self
                .dimensions
                .iter()
                .filter(|d| d.filter)
                .map(|d| OfferedFilter { dimension: d, values: values(&d.id), offered: None })
                .collect(),
        }
    }

    /// The ids of the views `request` searches: its scope's view; else the
    /// selected views, every searched view when none is selected.
    pub fn searched_ids(&self, request: &SearchRequest) -> Vec<ViewId> {
        self.views
            .iter()
            .filter(|v| match &request.scope {
                Some(scope) => &v.slug == scope,
                None => request.views.is_empty() || request.views.contains(&v.slug),
            })
            .map(|v| v.id)
            .collect()
    }

    /// `request` with its View filter as one search has it: none selected
    /// in a view-scoped search, when the project has one searched view, or
    /// when every searched view is selected. Every request and every href
    /// of a results page goes through it.
    pub fn canonical(&self, mut request: SearchRequest) -> SearchRequest {
        if request.scope.is_some()
            || self.views.len() <= 1
            || self.views.iter().all(|v| request.views.contains(&v.slug))
        {
            request.views.clear();
        }
        request
    }

    /// The words of `request`'s query as typed, in query order: each
    /// word's tokens joined by spaces, a wildcard with its `*`s; none for a
    /// query that cannot run.
    pub fn query_words(&self, request: &SearchRequest) -> Vec<String> {
        match search_query::parse(&request.q, request.switches(), &self.profile) {
            ParseOutcome::Query(query) => query
                .words
                .iter()
                .map(|w| {
                    let text: Vec<&str> = w.tokens.iter().map(|t| t.source.as_str()).collect();
                    let text = text.join(" ");
                    let lead = if w.lead { "*" } else { "" };
                    let trail = if w.trail { "*" } else { "" };
                    format!("{lead}{text}{trail}")
                })
                .collect(),
            ParseOutcome::Blocked(_) => Vec::new(),
        }
    }

    /// The selections of `request`'s filters; an id that is no dimension
    /// id selects nothing.
    pub fn selections(request: &SearchRequest) -> Vec<Selection> {
        request
            .filters
            .iter()
            .filter_map(|(id, values)| {
                Some(Selection {
                    dimension: DimensionId::try_from(id.clone()).ok()?,
                    values: values.iter().cloned().collect(),
                })
            })
            .collect()
    }

    /// The selections of `request`, compiled, and the options of the View
    /// filter and the offered filters ([`offered_filters`](Self::offered_filters))
    /// they leave available; `None` past `deadline`.
    pub fn selected(&self, request: &SearchRequest, deadline: Instant) -> Option<(Selected, Availability)> {
        let views: Vec<ViewId> = match &request.scope {
            Some(_) => self.searched_ids(request),
            None => self
                .views
                .iter()
                .filter(|v| request.views.contains(&v.slug))
                .map(|v| v.id)
                .collect(),
        };
        let selected = Selected::new(&self.values, &views, &Self::selections(request), Some(deadline))?;
        let filters: Vec<DimensionId> = self.offered_filters(request).iter().map(|f| f.dimension.id.clone()).collect();
        let availability = selected.availability(&self.values, &filters, Some(deadline))?;
        Some((selected, availability))
    }

    /// `request` without a `scope` that names no view-scoped search, then
    /// without a `view`, a filter or a filter value, or a target whose `in`
    /// or `set`, that names nothing searched — in a view-scoped search,
    /// nothing its scope offers — then [`canonical`](Self::canonical); each
    /// dropped one but the scope is reported in `notices`, a dropped
    /// target with its group and pages.
    pub fn validated(&self, mut request: SearchRequest, notices: &mut Vec<PageNotice>) -> SearchRequest {
        if let Some(scope) = &request.scope {
            // A view without a view-scoped search, or none, is no scope:
            // the request is the project search's.
            if self.scope(scope).is_none() {
                request.scope = None;
                request.carried.clear();
            }
        }
        let offered = self.offered_filters(&request);
        request.filters.retain(|id, values| {
            let Some(filter) = offered.iter().find(|f| f.dimension.id.as_str() == id) else {
                notices.push(PageNotice::FilterUnknown(clip(id)));
                return false;
            };
            values.retain(|value| {
                let kept = filter.offers(value);
                if !kept {
                    notices.push(PageNotice::FilterValueUnknown { filter: clip(id), value: clip(value) });
                }
                kept
            });
            !values.is_empty()
        });
        // A state of a group that is not offered is dropped, unreported.
        let view_offered = request.scope.is_none() && self.views.len() > 1;
        let shown = |id: &String| {
            (view_offered && id == VIEW_DIMENSION_ID) || offered.iter().any(|f| f.dimension.id.as_str() == id)
        };
        request.open.retain(shown);
        request.closed.retain(shown);
        // A view-scoped search has no View filter.
        if request.scope.is_some() {
            request.views.clear();
        }
        let scope = request.scope.clone();
        let searched = |slug: &str| match &scope {
            Some(scope) => slug == scope,
            None => self.views.iter().any(|v| v.slug == slug),
        };
        request.views.retain(|view| {
            let kept = searched(view);
            if !kept {
                notices.push(PageNotice::ViewNotSearched(clip(view)));
            }
            kept
        });
        if let Some(t) = &request.target {
            if let Some(view) = t.view.as_deref().filter(|v| !searched(v)) {
                let notice = PageNotice::ViewNotSearched(clip(view));
                if !notices.contains(&notice) {
                    notices.push(notice);
                }
                request.target = None;
            }
        }
        if let Some(t) = &request.target {
            // `units` names the unit listing, which only a view without
            // configured sets has.
            let searched = self.searched_ids(&request);
            let listed = self
                .views
                .iter()
                .filter(|v| match &t.view {
                    Some(slug) => &v.slug == slug,
                    None => searched.contains(&v.id),
                })
                .any(|v| v.lists(&t.listing));
            if !listed {
                notices.push(PageNotice::ListingNotFound(clip(&t.listing)));
                request.target = None;
            }
        }
        self.canonical(request)
    }
}

/// A search's answer, ready to render.
#[derive(Debug, PartialEq, Eq)]
pub struct SearchPage {
    /// The request that ran, canonical: without a `view`, filter, filter
    /// value, target or group that was ignored.
    pub request: SearchRequest,
    pub notices: Vec<PageNotice>,
    /// Which options of the View filter and of the filter dimensions (in
    /// configured order) the request can select, under its selections.
    pub availability: Availability,
    pub state: SearchState,
}

/// What the reader is told about the request itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageNotice {
    Url(UrlNotice),
    /// A `view` or the target's `in` is not a searched view; ignored, the
    /// target with its group and pages. Carries the slug as a URL notice
    /// carries a value ([`clip`]).
    ViewNotSearched(String),
    /// The target's `set` names no listing of its view (of the searched
    /// views without `in`); ignored with its group and pages. Carries the
    /// id as [`Self::ViewNotSearched`] does.
    ListingNotFound(String),
    /// The target's `group` is no group its listing can have (`""`: the
    /// group of no value, asked of a listing that is not grouped); ignored
    /// with its page of entries.
    GroupNotFound(String),
    /// A filter that names no filter dimension of the project: an id of
    /// another dimension or none; ignored.
    FilterUnknown(String),
    /// A filter value is no value of its dimension in the searched views;
    /// ignored.
    FilterValueUnknown {
        filter: String,
        value: String,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub enum SearchState {
    /// The query is empty; nothing ran.
    NoQuery,
    /// The query cannot run.
    Blocked(Notice),
    /// The budget passed before the search finished.
    TooBroad,
    /// `notices` are the query's informational ones.
    Found { notices: Vec<Notice>, results: Results },
}

/// What one free-text chip found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChipHits {
    /// The display positions of the units holding it.
    Units(BTreeSet<usize>),
    /// Its words match too many terms to answer.
    TooBroad,
    /// The deadline passed before it was answered.
    NotInTime,
}

/// A free-text chip as the reader search is asked for it: one quoted
/// phrase, with a backslash written as `\\` so it never escapes the closing
/// quote.
pub fn chip_phrase(chip: &str) -> String {
    format!("\"{}\"", chip.replace('\\', "\\\\"))
}

/// How a free-text chip is searched: normalized, case-insensitive, exact.
pub fn chip_switches() -> Switches {
    Switches {
        form: Form::Normalized,
        case: Case::Insensitive,
        fuzzy: false,
    }
}

/// Whether the cap on terms cut any of `words`.
pub fn any_incomplete(words: &[WordMatch]) -> bool {
    words.iter().any(|w| w.terms.incomplete())
}

/// Why no page could be answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchFailure {
    /// No slot or connection within the budget; the route answers 503 with
    /// `Retry-After: `[`RETRY_AFTER_SECS`].
    Busy,
    /// The search failed; the page reveals nothing of why.
    Internal,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::search_query::WordTerms;

    fn word(matched: usize, used: usize) -> WordMatch {
        WordMatch {
            terms: WordTerms { tokens: Vec::new(), matched, used, case_sensitive: false },
            rows: Vec::new(),
        }
    }

    #[test]
    fn a_chip_is_too_broad_when_any_word_is_cut_at_the_term_cap() {
        assert!(!any_incomplete(&[word(3, 3), word(0, 0)]));
        assert!(any_incomplete(&[word(3, 3), word(1_001, 1_000)]));
    }
}
