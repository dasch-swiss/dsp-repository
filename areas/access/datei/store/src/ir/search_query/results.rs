//! The results of a search: per searched view, in the project's view
//! order, its listings: the view's configured result sets, or, in a view
//! without one, its units; each plain or grouped by a dimension. See
//! `docs/src/datei/search-index.md` ("Results", "Listings and groups").

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::num::NonZeroU32;
use std::time::Instant;

use rusqlite::Connection;

use super::dimensions::{DimensionValues, ProjectValues};
use super::error::{settle, Clock, Stop};
use super::search::Interrupt;
use super::snippets::{Cut, Extent, Hits, InValue, LinkTarget, Scope, SetRows, Snippet, Snippets, UnitRows};
use super::{groups, sets, Form, MatchedRow, SearchError, WordMatch, MAX_QUERY_WORDS};
use crate::ir::driven_grid_read::{self, DrivenWindowEntry};
use crate::ir::search_dimensions::DimensionId;
use crate::ir::search_result_sets::{self as result_sets, ResultSet};
use crate::ir::search_strings::ReadingLabel;
use crate::ir::view_config::{self, UnitModel};
use crate::ir::{chunk_labels, db, search_index, ViewId};
use crate::processing::substitution::RealisationRender;

/// The id of the listing of a view's units.
pub const UNITS: &str = "units";
/// The entries a plain listing or a group shows in the overview.
pub const OVERVIEW_ENTRIES: usize = 10;
/// The groups per page of a grouped listing; the overview shows the first.
pub const GROUPS_PER_PAGE: usize = 10;
/// The entries per page of a plain listing or a group shown on its own.
pub const PAGE_ENTRIES: usize = 50;

/// Which entries the results show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Listing<'a> {
    /// Each listing's first page of groups and each plain listing's and
    /// each group's first [`OVERVIEW_ENTRIES`].
    Overview,
    /// One listing of one view shown on its own, the results holding that
    /// view with that listing alone; the overview when the listing has no
    /// entry in this search or the target names no listing.
    Target(Target<'a>),
}

/// A listing of a view shown on its own: a plain listing's entries by
/// pages of [`PAGE_ENTRIES`], a grouped listing's groups by pages of
/// [`GROUPS_PER_PAGE`], or one group's entries by pages of
/// [`PAGE_ENTRIES`]. Pages are 1-based; one past the last resolves to the
/// last.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Target<'a> {
    /// The view's slug; `None`: the first view, in view order, whose
    /// listing `listing` has an entry.
    pub view: Option<&'a str>,
    /// The listing's id; [`UNITS`] for the unit listing.
    pub listing: &'a str,
    /// One group of a grouped listing; `None` for the listing.
    pub group: Option<GroupKey<'a>>,
    /// The page of entries of a plain listing or of the group; `None` is
    /// the first.
    pub page: Option<NonZeroU32>,
    /// The page of groups of a grouped listing shown without a group;
    /// `None` is the first.
    pub groups_page: Option<NonZeroU32>,
}

/// The group a target names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupKey<'a> {
    /// The group of a value of the listing's grouping dimension. `""` is
    /// the value of no group: an empty value is no value.
    Value(&'a str),
    /// The group of no value.
    NoValue,
}

/// What a target names that its view does not have. The target falls back
/// as far as it is known: an unknown listing to the overview, an unknown
/// group with its entry page to the listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnknownTarget {
    /// No listing of the view has this id.
    Listing(String),
    /// The listing is plain (not grouped, or its grouping's values were not
    /// given), or its grouping dimension has no such value; `""` for the
    /// group of no value asked of a plain listing.
    Group(String),
}

/// What a search lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Results {
    /// The views with at least one entry, in the project's view order.
    pub views: Vec<ViewResults>,
    /// The query words whose term cap dropped terms.
    pub capped: Vec<CappedWord>,
    /// What the target names that its view does not have. A group of a
    /// value the grouping has, without an entry in this search, is known:
    /// its listing is shown.
    pub unknown_target: Option<UnknownTarget>,
}

impl Results {
    /// A term cap dropped terms, so every total is a lower bound.
    pub fn incomplete(&self) -> bool {
        !self.capped.is_empty()
    }
}

/// A query word whose expansion kept `used` of its `matched` terms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CappedWord {
    /// The word's index in the query.
    pub word: usize,
    pub matched: usize,
    pub used: usize,
}

/// One view's listings; none is empty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewResults {
    pub view_id: ViewId,
    pub slug: String,
    pub label: String,
    /// The number of entries of the view's one listing; `None` when the
    /// view is configured with several, even if only one found entries.
    pub entries_total: Option<usize>,
    /// The configured sets in order, or the one listing of the view's
    /// units.
    pub listings: Vec<ListingResults>,
}

/// One listing of a view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListingResults {
    /// [`UNITS`] for the listing of the view's units, else the configured
    /// set's id.
    pub id: String,
    /// The configured set's name; the view's label for its units.
    pub name: String,
    /// The listing is the view's own units.
    pub unit_listing: bool,
    /// The listing's distinct entries.
    pub total: usize,
    /// A term cap dropped terms: every number is a lower bound.
    pub at_least: bool,
    pub content: Content,
}

/// What a listing shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Content {
    /// A plain listing's entries.
    Entries(Entries),
    /// A grouped listing's groups.
    Groups(Groups),
}

/// The groups of a grouped listing, in the listing's order of their first
/// entry (a configured listing's entities before its "Other passages"),
/// the group of no value last: one page of [`GROUPS_PER_PAGE`] groups, or
/// the one group a target names. An entry in a group shows that group its
/// hits lying in the group's value, or in no value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Groups {
    /// The number of groups of the listing.
    pub total: usize,
    /// The page of groups shown (page 1 in the overview); `None` when one
    /// group is shown on its own.
    pub page: Option<Page>,
    /// The groups shown.
    pub items: Vec<Group>,
}

/// The entries of a plain listing or of one group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entries {
    /// The number of entries.
    pub total: usize,
    /// The page shown; `None` in the overview.
    pub page: Option<Page>,
    /// The entries shown, in entry order.
    pub items: Vec<Entry>,
}

/// The entries of a grouped listing that lie in one group of its grouping
/// dimension — a value, or no value: those with an occurrence of every
/// query word lying in it. An entry is in each such group. The group's
/// total counts like the listing's: a lower bound when the listing's
/// `at_least` is set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub dimension: DimensionId,
    /// `None`: the group of no value.
    pub value: Option<GroupValue>,
    pub entries: Entries,
}

/// A value of a grouping dimension.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupValue {
    pub value: String,
    pub label: String,
}

/// A page of entries of a plain listing or a group shown on its own, or a
/// page of groups.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    /// 1-based.
    pub number: usize,
    /// At least 1.
    pub count: usize,
    /// The page the reader asked for, when it was past the last and
    /// `number` is the last.
    pub resolved_from: Option<u32>,
}

/// An entry: a unit of a view's unit listing, an entity of a configured
/// set or a segment of its "Other passages", in which every query word has
/// a match. It carries no count.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The entry's unit: the `route_map` chunk index (in a configured set,
    /// that of its first matching row in document order), 0 in a `Whole`
    /// view, a window's display position in a `file_driven` view.
    pub unit: i64,
    /// Where the reader route finds the unit; `None` when the unit has no
    /// display position (unroutable).
    pub route: Option<UnitRoute>,
    /// The label of a configured set's entity; `None` in the unit listing
    /// and for a segment of "Other passages", which a configured set lists
    /// after its entities.
    pub entity_label: Option<String>,
    /// The entry's places in one snippet; `None` when the set's snippets
    /// are off.
    pub snippet: Option<Snippet>,
    /// The readings of the snippet's places, the outer first within a
    /// place; empty without a snippet.
    pub readings: Vec<ReadingLabel>,
    /// What the entry's link opens; `None` when its hit lies in no unit.
    pub target: Option<LinkTarget>,
    /// The label of the target's route; `None` in the unit listing, whose
    /// entries are the units, and for an entry without a link.
    pub unit_label: Option<String>,
}

impl ListingResults {
    /// An entry of this listing as plain text: an entity's label, a unit's
    /// label in the unit listing, `other: <unit label>` for a segment of
    /// "Other passages"; `(in no unit)` for an unroutable unit.
    pub fn entry_text(&self, entry: &Entry) -> String {
        if let Some(label) = &entry.entity_label {
            return label.clone();
        }
        let unit = entry.route.as_ref().map_or("(in no unit)", |r| r.label.as_str());
        if self.unit_listing {
            unit.to_string()
        } else {
            format!("other: {unit}")
        }
    }
}

/// A unit's display position (the `n` of the reader route) and label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnitRoute {
    pub position: usize,
    pub label: String,
    /// A window's declared id, by which a link addresses it; `None` for a
    /// chunk or a `Whole` view's unit.
    pub window_id: Option<String>,
}

/// Lists what `words` (a search's matched words, in query order, in the
/// `form` searched) found, under `deadline`: `None` when it passed, the
/// same "too broad" as a search. The Rust loops check the deadline and an
/// [`Interrupt`] stops the SQL; the caller holds no other [`Interrupt`] on
/// `conn`.
///
/// A view with configured sets lists each set, evaluated on its own: its
/// entities in which every word has a match, then its "Other passages",
/// the segments in which every word has a match outside the set's
/// entities. A view without one lists its units, named with the view's
/// label: a unit when every word has a row counted in it, a row counting in
/// its `unit` and in its `last_unit`. A `Whole` view is one unit at
/// position 0. A chunk's position is its place in the view's
/// `chunk_orders` order and its label the stored chunk label, else
/// `Chunk {position + 1}`; a chunk without a `chunk_orders` row is
/// unroutable. Entries follow the display order, unroutable ones last by
/// unit. A `file_driven` view's units are its windows, in declared order,
/// each labelled with its `@n`, else its id; a row counts in every window
/// of its window sets, and a configured set lists an entry once per window
/// holding one of its hits. An entry's route is its unit's; a configured
/// set's entry carries that unit's label. Routes, labels and snippets are
/// resolved for the entries shown only; a listing without entries is left
/// out. `listing` shows the overview or one listing on its own (see
/// [`Listing`],
/// `docs/src/datei/search-index.md`, "Paging").
///
/// A listing whose grouping dimension is among `values` is grouped by it
/// (`docs/src/datei/search-index.md`, "Listings and groups"); `values`
/// holds the dimensions' values in the searched views, loaded for the
/// request.
///
/// `renders` holds what the views it names render at the levels a request selects, for the
/// snippets' text; a view it lacks renders at the levels it shows with no toggle held.
///
/// Snippets: context with [`DEFAULT_CONTEXT_TOKENS`](result_sets::DEFAULT_CONTEXT_TOKENS)
/// tokens in the unit listing (a space at a line break) and in "Other
/// passages"; a configured set's entities as the set's `snippets` say; none
/// in a set whose snippets are off, whose entries still name their first
/// hit as link target.
pub fn results(
    conn: &Connection,
    form: Form,
    words: &[WordMatch],
    listing: Listing<'_>,
    values: Option<&ProjectValues>,
    renders: &HashMap<ViewId, RealisationRender>,
    deadline: Instant,
) -> Result<Option<Results>, SearchError> {
    super::search::check_engine_version(conn)?;
    let _interrupt = Interrupt::install(conn, deadline);
    settle(list(conn, form, words, listing, values, renders, deadline))
}

/// The display positions of the units of `view`, labelled `label`, in which
/// every word of `words` has a row counted (a row counting in its `unit`
/// and in its `last_unit`).
///
/// A chunked view's position is the chunk's place in `chunk_orders`, the
/// `n` of `/chunk/{n}`; a `Whole` view is position 0; a `file_driven`
/// view's window has its declared place, and a row counts in every window
/// of its window set. A unit without a position is left out. `None` when
/// `deadline` passed.
pub fn unit_hits(
    conn: &Connection,
    view: ViewId,
    label: &str,
    words: &[WordMatch],
    deadline: Instant,
) -> Result<Option<BTreeSet<usize>>, SearchError> {
    super::search::check_engine_version(conn)?;
    let _interrupt = Interrupt::install(conn, deadline);
    settle(positions_of(conn, view, label, words, deadline))
}

fn positions_of(
    conn: &Connection,
    view: ViewId,
    label: &str,
    words: &[WordMatch],
    deadline: Instant,
) -> Result<BTreeSet<usize>, Stop> {
    let mut clock = Clock::new(Some(deadline));
    let hits = word_hits(words, &mut clock)?;
    let Some(stored) = hits.get(&view.0) else {
        return Ok(BTreeSet::new());
    };
    let routes = Routes::of_view(conn, view, label)?;
    let every_word = (1u32 << words.len()) - 1;
    Ok(routes
        .spread(stored)
        .into_iter()
        .filter(|&(_, seen)| seen == every_word)
        .filter_map(|(unit, _)| routes.position(unit))
        .collect())
}

/// Per view, per stored unit, the query words with a row counted in it.
fn word_hits(words: &[WordMatch], clock: &mut Clock) -> Result<HashMap<i64, BTreeMap<i64, u32>>, Stop> {
    debug_assert!(words.len() <= MAX_QUERY_WORDS, "the word mask is a u32");
    let mut hits: HashMap<i64, BTreeMap<i64, u32>> = HashMap::new();
    for (i, w) in words.iter().enumerate() {
        for r in &w.rows {
            clock.tick()?;
            let units = hits.entry(r.view_id.0).or_default();
            *units.entry(r.unit).or_default() |= 1 << i;
            if r.crosses() {
                *units.entry(r.last_unit).or_default() |= 1 << i;
            }
        }
    }
    Ok(hits)
}

fn list(
    conn: &Connection,
    form: Form,
    words: &[WordMatch],
    listing: Listing<'_>,
    values: Option<&ProjectValues>,
    renders: &HashMap<ViewId, RealisationRender>,
    deadline: Instant,
) -> Result<Results, Stop> {
    let capped: Vec<CappedWord> = words
        .iter()
        .enumerate()
        .filter(|(_, w)| w.terms.incomplete())
        .map(|(word, w)| CappedWord { word, matched: w.terms.matched, used: w.terms.used })
        .collect();
    let at_least = !capped.is_empty();

    let mut clock = Clock::new(Some(deadline));
    let hits = word_hits(words, &mut clock)?;

    let mut snippets = Snippets::new(conn, form, words, renders);
    let views = db::list_views_with_slug_and_label_in_conn(conn)?;
    let mut lister = Lister {
        conn,
        form,
        words,
        values,
        at_least,
        hits,
        snippets: &mut snippets,
        clock: &mut clock,
    };
    let Listing::Target(target) = listing else {
        return Ok(Results {
            views: lister.overview(&views)?,
            capped,
            unknown_target: None,
        });
    };
    // The first view the target may name whose listing has an entry shows
    // that listing alone.
    let mut first_lack: Option<Option<UnknownTarget>> = None;
    for (view_id, slug, label) in &views {
        if target.view.is_some_and(|v| v != slug) {
            continue;
        }
        lister.clock.tick()?;
        let lack = lacks(conn, *view_id, &target, values)?;
        if matches!(lack, Some(UnknownTarget::Listing(_))) {
            continue;
        }
        let shown = match lack {
            // An unknown group goes with its page of entries.
            Some(_) => Target { group: None, page: None, ..target },
            None => target,
        };
        if let Some(view) = lister.view(*view_id, slug, label, Some(shown))? {
            return Ok(Results { views: vec![view], capped, unknown_target: lack });
        }
        first_lack.get_or_insert(lack);
    }
    // The listing has no entry in any view it may be in: the overview.
    let unknown_target = match first_lack {
        Some(lack) => lack,
        None => Some(UnknownTarget::Listing(target.listing.to_string())),
    };
    Ok(Results { views: lister.overview(&views)?, capped, unknown_target })
}

/// What `target` names that the view `view` does not have: a listing id
/// that is no listing of the view (the unit listing is one only without a
/// configured set), else a group of a listing that is not grouped by a
/// dimension among `values`, or a value its grouping dimension does not
/// have. `GroupKey::Value("")` is no value of any dimension.
fn lacks(
    conn: &Connection,
    view: ViewId,
    target: &Target<'_>,
    values: Option<&ProjectValues>,
) -> Result<Option<UnknownTarget>, Stop> {
    let configured = view_config::resolve_search_result_sets(conn, view)?;
    let grouping = if configured.is_empty() && target.listing == UNITS {
        view_config::resolve_search_unit_listing(conn, view)?.grouping
    } else if let Some(set) = configured.iter().find(|set| set.id == target.listing) {
        set.grouping.clone()
    } else {
        return Ok(Some(UnknownTarget::Listing(target.listing.to_string())));
    };
    let Some(key) = target.group else {
        return Ok(None);
    };
    let dimension = grouping.and_then(|g| values?.dimensions.iter().find(|d| d.id == g));
    let known = match (dimension, key) {
        (None, _) => false,
        (Some(_), GroupKey::NoValue) => true,
        (Some(d), GroupKey::Value(value)) => d.values.iter().any(|v| v.value == value),
    };
    Ok((!known).then(|| UnknownTarget::Group(key.value().to_string())))
}

/// What every view's listings of one search share.
struct Lister<'a, 's> {
    conn: &'a Connection,
    form: Form,
    words: &'a [WordMatch],
    values: Option<&'a ProjectValues>,
    at_least: bool,
    /// Per view, per stored unit, the query words with a row counted in it.
    hits: HashMap<i64, BTreeMap<i64, u32>>,
    snippets: &'a mut Snippets<'s>,
    clock: &'a mut Clock,
}

impl Lister<'_, '_> {
    /// Every view with an entry, each listing as in the overview.
    fn overview(&mut self, views: &[(ViewId, String, String)]) -> Result<Vec<ViewResults>, Stop> {
        let mut out = Vec::new();
        for (view_id, slug, label) in views {
            self.clock.tick()?;
            out.extend(self.view(*view_id, slug, label, None)?);
        }
        Ok(out)
    }

    /// The view's listings with an entry, or with `target` that listing
    /// alone; `None` when none has an entry.
    fn view(
        &mut self,
        view_id: ViewId,
        slug: &str,
        label: &str,
        target: Option<Target<'_>>,
    ) -> Result<Option<ViewResults>, Stop> {
        let Some(stored) = self.hits.get(&view_id.0) else {
            return Ok(None);
        };
        let routes = Routes::of_view(self.conn, view_id, label)?;
        let units = routes.spread(stored);
        let view = ViewList {
            conn: self.conn,
            form: self.form,
            words: self.words,
            view: view_id,
            label,
            routes,
            target,
            at_least: self.at_least,
            values: self.values,
        };
        let configured = view_config::resolve_search_result_sets(self.conn, view_id)?;
        // The view's number belongs to its one listing: a view configured
        // with several has none, whichever of them found entries.
        let one_listing = configured.len() <= 1;
        let listings = if configured.is_empty() {
            let every_word = (1u32 << self.words.len()) - 1;
            unit_listing(&view, units, every_word, self.snippets, self.clock)?
                .into_iter()
                .collect()
        } else {
            let shown: Vec<ResultSet> = configured
                .into_iter()
                .filter(|set| target.is_none_or(|t| t.listing == set.id))
                .collect();
            configured_listings(&view, &shown, self.snippets, self.clock)?
        };
        if listings.is_empty() {
            return Ok(None);
        }
        Ok(Some(ViewResults {
            view_id,
            slug: slug.to_string(),
            label: label.to_string(),
            entries_total: one_listing.then_some(listings[0].total),
            listings,
        }))
    }
}

/// What the listings of one searched view are made of.
struct ViewList<'a> {
    conn: &'a Connection,
    form: Form,
    words: &'a [WordMatch],
    view: ViewId,
    label: &'a str,
    routes: Routes,
    /// The target, when it names this view.
    target: Option<Target<'a>>,
    at_least: bool,
    values: Option<&'a ProjectValues>,
}

impl<'a> ViewList<'a> {
    /// The target when it names the listing `id`.
    fn target_of(&self, id: &str) -> Option<Target<'a>> {
        self.target.filter(|t| t.listing == id)
    }

    /// The values of the grouping dimension `grouping`, if the request
    /// loaded them.
    fn dimension(&self, grouping: Option<&DimensionId>) -> Option<&'a DimensionValues> {
        let grouping = grouping?;
        self.values?.dimensions.iter().find(|d| d.id == *grouping)
    }
}

/// The listing of a view's units: `units` maps each unit with a row counted
/// in it to the query words of those rows; `every_word` is the mask of all
/// the query words. `None` when no unit has a row of every word.
fn unit_listing(
    view: &ViewList<'_>,
    units: BTreeMap<i64, u32>,
    every_word: u32,
    snippets: &mut Snippets<'_>,
    clock: &mut Clock,
) -> Result<Option<ListingResults>, Stop> {
    let mut found: Vec<i64> = units
        .into_iter()
        .filter(|&(_, seen)| seen == every_word)
        .map(|(unit, _)| unit)
        .collect();
    if found.is_empty() {
        return Ok(None);
    }
    found.sort_by_key(|&unit| (view.routes.position(unit).unwrap_or(usize::MAX), unit));
    let grouping = view_config::resolve_search_unit_listing(view.conn, view.view)?.grouping;
    let grouping = match view.dimension(grouping.as_ref()) {
        Some(dimension) => Some(Grouping {
            dimension,
            placed: groups::unit_values(
                view.conn,
                view.form,
                view.words,
                view.view,
                &found,
                dimension,
                &view.routes,
                clock,
            )?,
        }),
        None => None,
    };
    let rows = UnitRows::new(view.words, view.view, &view.routes, clock)?;
    let context = Cut::Context(result_sets::DEFAULT_CONTEXT_TOKENS as usize);
    let meta = Meta { id: UNITS, name: view.label, unit_listing: true };
    listing_results(
        meta,
        found,
        grouping,
        view.target_of(UNITS),
        view.at_least,
        clock,
        |kept, clock| {
            let matched = kept
                .iter()
                .map(|&(unit, in_value)| {
                    let mut matched = rows.of(unit, clock)?;
                    narrow(&mut matched, in_value);
                    Ok(matched)
                })
                .collect::<Result<Vec<_>, Stop>>()?;
            snippets.preload(&matched, clock)?;
            let mut entries = Vec::with_capacity(kept.len());
            for (&(unit, in_value), matched) in kept.iter().zip(&matched) {
                let hits = entry_hits(
                    snippets,
                    matched,
                    &Scope { extent: Extent::Unit(unit), in_value },
                    Some(context),
                    result_sets::DEFAULT_LINE_BREAK,
                    &view.routes,
                    clock,
                )?;
                entries.push(Entry {
                    unit,
                    route: view.routes.route(unit),
                    entity_label: None,
                    snippet: hits.snippet,
                    readings: hits.readings,
                    target: hits.target,
                    unit_label: None,
                });
            }
            Ok(entries)
        },
    )
    .map(Some)
}

/// The listings of a view's configured `sets` that have an entry, in order.
fn configured_listings(
    view: &ViewList<'_>,
    sets: &[ResultSet],
    snippets: &mut Snippets<'_>,
    clock: &mut Clock,
) -> Result<Vec<ListingResults>, Stop> {
    let dimensions: Vec<Option<&DimensionValues>> =
        sets.iter().map(|set| view.dimension(set.grouping.as_ref())).collect();
    let members = sets::members(
        view.conn,
        view.form,
        view.words,
        view.view,
        sets,
        &dimensions,
        &view.routes,
        clock,
    )?;
    let rows = SetRows::new(view.words, view.view, clock)?;
    let context = Cut::Context(result_sets::DEFAULT_CONTEXT_TOKENS as usize);
    let mut listings = Vec::new();
    for ((set, mut found), dimension) in sets.iter().zip(members).zip(dimensions) {
        if found.members.is_empty() {
            continue;
        }
        let entities = &found.entities;
        let grouping = dimension.map(|dimension| Grouping {
            dimension,
            placed: found.members.iter_mut().map(|m| std::mem::take(&mut m.values)).collect(),
        });
        let meta = Meta { id: &set.id, name: &set.name, unit_listing: false };
        listings.push(listing_results(
            meta,
            found.members,
            grouping,
            view.target_of(&set.id),
            view.at_least,
            clock,
            |kept, clock| {
                let shown: Vec<_> = kept.iter().filter_map(|(m, _)| m.entity).collect();
                let mut labels = sets::labels(view.conn, set, &shown, clock)?.into_iter();
                let mut parts = Vec::with_capacity(kept.len());
                for (m, in_value) in &kept {
                    let cut = match (m.entity, &set.snippets) {
                        (_, result_sets::Snippets::Off {}) => None,
                        (None, _) => Some(context),
                        (Some(_), &result_sets::Snippets::Context { tokens }) => Some(Cut::Context(tokens as usize)),
                        (Some(e), &result_sets::Snippets::Element { max_chars }) => Some(Cut::Element {
                            start: e.doc_order,
                            end: e.subtree_end,
                            max_chars: max_chars as usize,
                        }),
                    };
                    let window = matches!(view.routes, Routes::Windows { .. }).then_some(m.unit);
                    let (matched, extent) = match m.entity {
                        Some(e) => (
                            rows.of_entity(e.file, e.doc_order, e.subtree_end, clock)?,
                            Extent::Entity { start: e.doc_order, end: e.subtree_end, window },
                        ),
                        None => (
                            rows.of_segment(m.segment, clock)?,
                            Extent::Outside { entities: entities.get(&m.segment.0), window },
                        ),
                    };
                    let mut matched = matched;
                    if let Some(w) = window {
                        // The snippet scope keeps the window's occurrences;
                        // this keeps the other windows' rows from being read.
                        for rows in &mut matched {
                            rows.retain(|r| r.counts_in(w, &view.routes));
                        }
                    }
                    narrow(&mut matched, *in_value);
                    let scope = Scope { extent, in_value: *in_value };
                    parts.push((cut, scope, matched));
                }
                snippets.preload(
                    parts.iter().filter(|(cut, ..)| cut.is_some()).map(|(.., matched)| matched),
                    clock,
                )?;
                let mut entries = Vec::with_capacity(kept.len());
                for ((m, _), (cut, scope, matched)) in kept.iter().zip(&parts) {
                    let hits = entry_hits(snippets, matched, scope, *cut, &set.line_break, &view.routes, clock)?;
                    entries.push(Entry {
                        unit: m.unit,
                        route: view.routes.route(m.unit),
                        entity_label: m.entity.map(|_| labels.next().expect("a label per entity")),
                        unit_label: hits.target.as_ref().map(|t| t.route.label.clone()),
                        snippet: hits.snippet,
                        readings: hits.readings,
                        target: hits.target,
                    });
                }
                Ok(entries)
            },
        )?);
    }
    Ok(listings)
}

/// What an entry shows of its hits in `scope`: a snippet cut as `cut`
/// says, else, with snippets off, only its link.
fn entry_hits(
    snippets: &mut Snippets<'_>,
    matched: &[Vec<&MatchedRow>],
    scope: &Scope<'_>,
    cut: Option<Cut>,
    line_break: &str,
    routes: &Routes,
    clock: &mut Clock,
) -> Result<Hits, Stop> {
    match cut {
        Some(cut) => snippets.snippet_entry(matched, scope, cut, line_break, routes, clock),
        None => Ok(Hits {
            snippet: None,
            readings: Vec::new(),
            target: snippets.first_hit(matched, scope, routes, clock)?,
        }),
    }
}

/// Keeps of `matched` the rows that can hold an occurrence lying in
/// `in_value`, so the rows of other values are not read: those meeting one
/// of the value's entities in their file. Any row can hold one lying in no
/// value.
fn narrow(matched: &mut [Vec<&MatchedRow>], in_value: Option<InValue<'_>>) {
    let Some(InValue { dimension, value: Some(value) }) = in_value else {
        return;
    };
    let regions = &dimension.values[value].regions;
    for rows in matched {
        rows.retain(|r| {
            regions
                .get(&r.file_id.0)
                .is_some_and(|region| region.meets(r.doc_first, r.doc_last))
        });
    }
}

/// Where a view's units are shown, and which units a row's stored `unit`
/// and `last_unit` stand for.
pub enum Routes {
    /// One unit, shown under the view's label.
    Whole(String),
    Chunks {
        /// Each routable chunk's display position and root node, by chunk
        /// index.
        places: HashMap<i64, (usize, i64)>,
        /// The stored chunk labels, by root node.
        labels: HashMap<i64, String>,
    },
    /// A `file_driven` view: a unit is a window's display position.
    Windows {
        /// The windows in declared order.
        windows: Vec<DrivenWindowEntry>,
        /// The windows of each stored window set, by display position,
        /// ascending.
        sets: HashMap<i64, Vec<i64>>,
    },
}

impl Routes {
    /// The routes of `view`, labelled `label`.
    pub(super) fn of_view(conn: &Connection, view: ViewId, label: &str) -> Result<Self, Stop> {
        Ok(match view_config::resolve_unit_model(conn, view)? {
            UnitModel::Whole => Routes::Whole(label.to_string()),
            UnitModel::Chunks => Routes::Chunks {
                places: chunk_places(conn, view)?,
                labels: chunk_labels::read_for_view(conn, view)?,
            },
            UnitModel::DrivenWindows => {
                let windows = driven_grid_read::list_driven_windows_ordered(conn, view)?;
                let positions: HashMap<&str, i64> = windows
                    .iter()
                    .enumerate()
                    .map(|(at, w)| (w.window_id.as_str(), at as i64))
                    .collect();
                let sets = search_index::window_sets(conn, view)?
                    .into_iter()
                    .map(|(set, ids)| {
                        let mut units: Vec<i64> =
                            ids.iter().filter_map(|id| positions.get(id.as_str()).copied()).collect();
                        units.sort_unstable();
                        (set, units)
                    })
                    .collect();
                Routes::Windows { windows, sets }
            }
        })
    }

    /// The units a row's stored `unit` or `last_unit` stands for: itself,
    /// or the windows of a window set.
    pub(super) fn units<'s>(&'s self, stored: &'s i64) -> &'s [i64] {
        match self {
            Routes::Windows { sets, .. } => sets.get(stored).map_or(&[], Vec::as_slice),
            Routes::Whole(_) | Routes::Chunks { .. } => std::slice::from_ref(stored),
        }
    }

    /// The stored unit `stored` stands for `unit`.
    pub(super) fn holds(&self, stored: i64, unit: i64) -> bool {
        self.units(&stored).binary_search(&unit).is_ok()
    }

    /// `stored` (per stored unit, the words of the rows counted in it) per
    /// unit.
    fn spread(&self, stored: &BTreeMap<i64, u32>) -> BTreeMap<i64, u32> {
        let mut out: BTreeMap<i64, u32> = BTreeMap::new();
        for (unit, &words) in stored {
            for &u in self.units(unit) {
                *out.entry(u).or_default() |= words;
            }
        }
        out
    }

    /// The unit's display position; `None` when it is unroutable.
    fn position(&self, unit: i64) -> Option<usize> {
        match self {
            Routes::Whole(_) => Some(0),
            Routes::Chunks { places, .. } => places.get(&unit).map(|&(position, _)| position),
            Routes::Windows { windows, .. } => usize::try_from(unit).ok().filter(|&p| p < windows.len()),
        }
    }

    pub(super) fn route(&self, unit: i64) -> Option<UnitRoute> {
        match self {
            Routes::Whole(label) => Some(UnitRoute { position: 0, label: label.clone(), window_id: None }),
            Routes::Chunks { places, labels } => places.get(&unit).map(|&(position, root)| UnitRoute {
                position,
                label: labels.get(&root).cloned().unwrap_or_else(|| format!("Chunk {}", position + 1)),
                window_id: None,
            }),
            Routes::Windows { windows, .. } => {
                let position = usize::try_from(unit).ok()?;
                windows.get(position).map(|w| UnitRoute {
                    position,
                    label: w.label.clone(),
                    window_id: Some(w.window_id.clone()),
                })
            }
        }
    }
}

/// Each chunk's display position and root node, by chunk index.
pub(super) fn chunk_places(conn: &Connection, view: ViewId) -> Result<HashMap<i64, (usize, i64)>, Stop> {
    let mut ordered: Vec<(i64, i64, i64)> = conn
        .prepare_cached(
            "SELECT co.order_index, rm.chunk_idx, rm.root_node_id \
             FROM route_map rm JOIN chunk_orders co \
               ON co.view_id = rm.view_id AND co.root_node_id = rm.root_node_id \
             WHERE rm.view_id = ?1",
        )?
        .query_map([view.0], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Result<_, _>>()?;
    ordered.sort_unstable();
    Ok(ordered
        .into_iter()
        .enumerate()
        .map(|(position, (_, unit, root))| (unit, (position, root)))
        .collect())
}

/// A listing's identity.
struct Meta<'a> {
    id: &'a str,
    name: &'a str,
    unit_listing: bool,
}

/// The values a listing is grouped by and where its items lie in them.
struct Grouping<'d> {
    dimension: &'d DimensionValues,
    /// Per item, in item order, the groups it lies in
    /// ([`groups::groups_of`]).
    placed: Vec<Vec<Option<usize>>>,
}

/// The listing `meta` of `items` (in entry order), shown on its own when
/// `target` names it, else as in the overview; `build` makes the entries
/// of the items shown, each with the value it is shown under. A `grouping`
/// groups the items: a page of [`GROUPS_PER_PAGE`] groups, each showing its
/// first [`OVERVIEW_ENTRIES`], or the one group the target names, by pages
/// of [`PAGE_ENTRIES`]. Only the items shown are built, an item shown in
/// two groups once per group, under its group's value. The target's group
/// is one the listing can have ([`lacks`]); one without an entry in this
/// search shows the listing's page of groups.
fn listing_results<'d, T: Clone>(
    meta: Meta<'_>,
    items: Vec<T>,
    grouping: Option<Grouping<'d>>,
    target: Option<Target<'_>>,
    at_least: bool,
    clock: &mut Clock,
    build: impl FnOnce(Vec<(T, Option<InValue<'d>>)>, &mut Clock) -> Result<Vec<Entry>, Stop>,
) -> Result<ListingResults, Stop> {
    let total = items.len();
    let content = match grouping {
        None => {
            let (page, skip, take) = match target {
                Some(t) => {
                    let page = resolve_page(t.page, total.div_ceil(PAGE_ENTRIES).max(1));
                    let skip = (page.number - 1) * PAGE_ENTRIES;
                    (Some(page), skip, PAGE_ENTRIES)
                }
                None => (None, 0, OVERVIEW_ENTRIES),
            };
            Content::Entries(Entries {
                total,
                page,
                items: build(
                    items.into_iter().skip(skip).take(take).map(|item| (item, None)).collect(),
                    clock,
                )?,
            })
        }
        Some(Grouping { dimension, placed }) => {
            let mut grouped = groups::group_entries(&placed, clock)?;
            let groups_total = grouped.len();
            // The group asked for; one without an entry in this search
            // shows its listing.
            let asked = target.and_then(|t| t.group).and_then(|key| {
                let value = match key {
                    GroupKey::Value(value) => Some(dimension.values.iter().position(|d| d.value == value)?),
                    GroupKey::NoValue => None,
                };
                grouped.iter().position(|g| g.value == value)
            });
            // Per group shown: the group, its page of entries when shown on
            // its own, and the indices of its entries shown.
            let (page, shown): (Option<Page>, Vec<_>) = match asked {
                Some(i) => {
                    let g = grouped.swap_remove(i);
                    let count = g.entries.len().div_ceil(PAGE_ENTRIES).max(1);
                    let page = resolve_page(target.and_then(|t| t.page), count);
                    let skip = (page.number - 1) * PAGE_ENTRIES;
                    let ids: Vec<usize> = g.entries.iter().skip(skip).take(PAGE_ENTRIES).copied().collect();
                    (None, vec![(g, Some(page), ids)])
                }
                None => {
                    let count = groups_total.div_ceil(GROUPS_PER_PAGE).max(1);
                    let page = resolve_page(target.and_then(|t| t.groups_page), count);
                    let skip = (page.number - 1) * GROUPS_PER_PAGE;
                    let shown = grouped
                        .into_iter()
                        .skip(skip)
                        .take(GROUPS_PER_PAGE)
                        .map(|g| {
                            let ids = g.entries.iter().take(OVERVIEW_ENTRIES).copied().collect();
                            (g, None, ids)
                        })
                        .collect();
                    (Some(page), shown)
                }
            };
            let mut pairs = Vec::new();
            for (g, _, ids) in &shown {
                let in_value = Some(InValue { dimension, value: g.value });
                pairs.extend(ids.iter().map(|&i| (items[i].clone(), in_value)));
            }
            let mut built = build(pairs, clock)?.into_iter();
            let mut out = Vec::with_capacity(shown.len());
            for (g, entries_page, ids) in shown {
                clock.tick()?;
                out.push(Group {
                    dimension: dimension.id.clone(),
                    value: g.value.map(|v| GroupValue {
                        value: dimension.values[v].value.clone(),
                        label: dimension.values[v].label.clone(),
                    }),
                    entries: Entries {
                        total: g.entries.len(),
                        page: entries_page,
                        items: built.by_ref().take(ids.len()).collect(),
                    },
                });
            }
            Content::Groups(Groups { total: groups_total, page, items: out })
        }
    };
    Ok(ListingResults {
        id: meta.id.to_string(),
        name: meta.name.to_string(),
        unit_listing: meta.unit_listing,
        total,
        at_least,
        content,
    })
}

impl GroupKey<'_> {
    /// The value as a URL carries it: `""` for the group of no value.
    pub fn value(&self) -> &str {
        match self {
            GroupKey::Value(value) => value,
            GroupKey::NoValue => "",
        }
    }
}

/// The page `requested` (absent: the first) among `count` pages; one
/// past the last resolves to the last.
fn resolve_page(requested: Option<NonZeroU32>, count: usize) -> Page {
    let asked = requested.map_or(1, NonZeroU32::get);
    let number = (asked as usize).min(count);
    Page {
        number,
        count,
        resolved_from: (number != asked as usize).then_some(asked),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolved(requested: u32, count: usize) -> (usize, Option<u32>) {
        let p = resolve_page(NonZeroU32::new(requested), count);
        (p.number, p.resolved_from)
    }

    #[test]
    fn a_page_past_the_last_resolves_to_the_last() {
        assert_eq!(resolved(2, 3), (2, None));
        assert_eq!(resolved(3, 3), (3, None));
        assert_eq!(resolved(4, 3), (3, Some(4)));
        assert_eq!(resolved(u32::MAX, 3), (3, Some(u32::MAX)));
        assert_eq!(resolved(0, 3), (1, None), "absent");
    }
}
