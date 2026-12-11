//! The reader search's URL contract: one request model that every search
//! URL is built from and read back into — the form action, the overview, a
//! listing or a group shown on its own and its pages, every filter link,
//! "back to results" and the landing URL of a result. It checks the syntax
//! of what a URL says; whether it names something searched is for
//! `search_service`. The contract is in `docs/src/datei/search-index.md`
//! ("Search URLs").
//!
//! Parsing reads the raw query string by hand, for the same reason
//! [`crate::viewer::HighlightSpec::from_query_map`] does: one bad value
//! must never reject the request. A value that cannot be read falls back
//! to its default and is reported as a [`UrlNotice`].

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU32;

use crate::ir::search_dimensions::{normalise_value, DimensionId, MAX_FILTER_DIMENSIONS, VIEW_DIMENSION_ID};
use crate::ir::search_query::{Case, Form, GroupKey, Switches, Target, FILTER_VALUE_LIMIT, MAX_QUERY_CHARS};
use crate::prefix::TOGGLE_PARAM_PREFIX;
use crate::presenter::project_root::ProjectRoot;
use crate::viewer::carried_query::{
    GROUP_CLOSED_PARAM, GROUP_FILTER_PARAM, GROUP_OPEN_PARAM, HIDE_PARAM, HIDE_SLOT_PARAM, PANEL_PARAM, PANE_PARAM,
};

/// The contract version every search URL carries as `v`.
pub const CONTRACT_VERSION: u32 = 1;

/// The target's parameters, written only with `set`.
const TARGET_PARAMS: [&str; 5] = ["in", "set", "group", "page", "gpage"];

/// The search parameters, in canonical order: the single ones, the
/// target's, then the repeatable ones: `view`, the filter groups' state
/// (`open`, `closed`), and the filters ([`FILTER_PREFIX`]) last.
pub const SEARCH_PARAMS: [&str; 15] = [
    "v",
    "q",
    "syntax",
    "form",
    "case",
    "fuzzy",
    "scope",
    TARGET_PARAMS[0],
    TARGET_PARAMS[1],
    TARGET_PARAMS[2],
    TARGET_PARAMS[3],
    TARGET_PARAMS[4],
    "view",
    "closed",
    "open",
];

/// The unit parameters a view-scoped search carries besides the toggles
/// (`datei-{name}`): the reading state of the page it started from, in
/// the names `CarriedQuery` writes.
pub const CARRIED_PARAMS: [&str; 7] = [
    HIDE_PARAM,
    HIDE_SLOT_PARAM,
    PANE_PARAM,
    PANEL_PARAM,
    GROUP_CLOSED_PARAM,
    GROUP_OPEN_PARAM,
    GROUP_FILTER_PARAM,
];

/// The most carried pairs read. [`CARRIED_PARAMS`] are read first, so
/// toggles only fill what is left of the budget; a toggle past it is not
/// carried.
pub const MAX_CARRIED: usize = 32;

/// The prefix of a filter parameter: `f.<dimension id>`.
pub const FILTER_PREFIX: &str = "f.";

/// The parameters a landing URL writes before the search parameters.
pub const LANDING_PARAMS: [&str; 2] = ["build", "hit"];

/// The characters of the short build id taken from the index fingerprint.
const BUILD_LEN: usize = 12;

/// The longest raw name or value read; a longer one is read cut. 4 KB
/// holds more than [`MAX_QUERY_CHARS`] characters however they are
/// encoded, so a cut `q` still reads as too long.
pub const MAX_VALUE_BYTES: usize = 4096;

// Even at 12 encoded bytes a character, a cut `q` stays too long.
const _: () = assert!(MAX_VALUE_BYTES / 12 > MAX_QUERY_CHARS);

/// The most `name=value` pairs read from one query string.
pub const MAX_PAIRS: usize = 512;

// The single parameters, a View selection of 50 views, the state of every
// filter group (open and closed are disjoint) and every filter dimension a
// project may have with every value selected fit. Past them,
// only selections are cut: they are written last.
const _: () = assert!(
    MAX_PAIRS
        >= SEARCH_PARAMS.len()
            + LANDING_PARAMS.len()
            + MAX_CARRIED
            + (1 + MAX_FILTER_DIMENSIONS)
            + (1 + MAX_FILTER_DIMENSIONS) * FILTER_VALUE_LIMIT
);

/// The widest hit, `last - first`, in tokens: an occurrence has at most
/// one token per character of the longest query the search runs.
pub const MAX_HIT_SPAN: u32 = MAX_QUERY_CHARS as u32;

/// The most characters of a parameter value a notice carries.
pub const NOTICE_VALUE_CHARS: usize = 32;

/// The query syntax a search is read in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Syntax {
    /// Words, `"…"` phrases, a trailing `*` and `\` escapes.
    #[default]
    Simple,
}

/// A reader search as its URL states it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchRequest {
    /// The query as typed.
    pub q: String,
    pub syntax: Syntax,
    pub form: Form,
    pub case: Case,
    /// The switch as given, effective or not.
    pub fuzzy: bool,
    /// `scope`: the slug of the view whose view-scoped search this is;
    /// `None` is the project search.
    pub scope: Option<String>,
    /// The reading state of the scoped view ([`CARRIED_PARAMS`] and
    /// `datei-{name}`), by name, as the unit route reads it. Empty in the
    /// project search, whatever its URL says.
    pub carried: BTreeMap<String, String>,
    /// The View filter (`view`): the selected view slugs; none selects
    /// every view.
    pub views: BTreeSet<String>,
    /// The other filters (`f.<id>`): per dimension id, the selected values.
    pub filters: BTreeMap<String, BTreeSet<String>>,
    /// `open`: the ids of the filter groups shown open whatever they hold.
    /// Never holds an id of `closed`: a group named in both is closed.
    pub open: BTreeSet<String>,
    /// `closed`: the ids of the filter groups shown closed whatever they
    /// hold.
    pub closed: BTreeSet<String>,
    /// The listing shown on its own; `None` is the overview.
    pub target: Option<TargetRequest>,
}

/// A listing shown on its own, as its URL states it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetRequest {
    /// `in`: the view's slug; `None`: the first view where the listing has
    /// an entry.
    pub view: Option<String>,
    /// `set`: the listing's id.
    pub listing: String,
    /// `group`: a value of the listing's grouping; `""` is the group of no
    /// value.
    pub group: Option<String>,
    /// `page`: the page of entries; `None` is the first.
    pub page: Option<NonZeroU32>,
    /// `gpage`: the page of groups; with a group, the page it is on.
    pub groups_page: Option<NonZeroU32>,
}

impl TargetRequest {
    /// The listing of `view` with id `listing`, on its first page.
    pub fn new(view: Option<&str>, listing: &str) -> Self {
        Self {
            view: view.map(str::to_string),
            listing: listing.to_string(),
            group: None,
            page: None,
            groups_page: None,
        }
    }

    /// The query layer's target: `""` is the group of no value.
    pub fn as_listing(&self) -> Target<'_> {
        Target {
            view: self.view.as_deref(),
            listing: &self.listing,
            group: self.group.as_deref().map(|g| match g {
                "" => GroupKey::NoValue,
                value => GroupKey::Value(value),
            }),
            page: self.page,
            groups_page: self.groups_page,
        }
    }
}

impl Default for SearchRequest {
    fn default() -> Self {
        Self {
            q: String::new(),
            syntax: Syntax::Simple,
            form: Form::Diplomatic,
            case: Case::Insensitive,
            fuzzy: false,
            scope: None,
            carried: BTreeMap::new(),
            views: BTreeSet::new(),
            filters: BTreeMap::new(),
            open: BTreeSet::new(),
            closed: BTreeSet::new(),
            target: None,
        }
    }
}

/// Something a URL said that the request does not carry as said.
///
/// A notice carries the parameter name and at most
/// [`NOTICE_VALUE_CHARS`] characters of the offending value — attacker
/// text, so a renderer shows it HTML-escaped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UrlNotice {
    /// A `v` other than [`CONTRACT_VERSION`]; read as version 1.
    UnknownVersion(String),
    /// A `syntax` other than `simple`; read as `simple`.
    UnknownSyntax(String),
    /// A value the parameter cannot take; the parameter keeps its default.
    InvalidValue { param: &'static str, value: String },
    /// A filter parameter whose name after [`FILTER_PREFIX`] is no
    /// dimension id; ignored. Carries the name.
    InvalidFilter(String),
    /// `in`, `group`, `page` or `gpage` without `set`; ignored.
    WithoutTarget(&'static str),
    /// The query string had more than [`MAX_PAIRS`] pairs; the rest was
    /// not read.
    QueryTruncated,
}

/// `value` as a notice carries it: without control and bidirectional
/// formatting characters, cut to [`NOTICE_VALUE_CHARS`] characters.
pub fn clip(value: &str) -> String {
    let shown = |c: &char| {
        !c.is_control()
            && !matches!(
                c,
                '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
            )
    };
    value.chars().filter(shown).take(NOTICE_VALUE_CHARS).collect()
}

/// `n` as a page: `None` for the first.
fn page(n: u32) -> Option<NonZeroU32> {
    NonZeroU32::new(n).filter(|p| p.get() > 1)
}

impl SearchRequest {
    /// A search for `q` with every other parameter at its default.
    pub fn new(q: impl Into<String>) -> Self {
        Self { q: q.into(), ..Self::default() }
    }

    /// The query layer's switches.
    pub fn switches(&self) -> Switches {
        Switches { form: self.form, case: self.case, fuzzy: self.fuzzy }
    }

    /// The same search with the target's pages at their first: a changed
    /// filter keeps the listing (and group) shown, from its start.
    fn restarted(mut self) -> Self {
        if let Some(t) = &mut self.target {
            t.page = None;
            t.groups_page = None;
        }
        self
    }

    /// The same search with `value` switched in or out of filter `id`:
    /// with [`VIEW_DIMENSION_ID`], a view slug in or out of the View filter,
    /// else a dimension value (normalised; an empty one changes nothing).
    /// A filter left without values is removed.
    pub fn toggle_filter(&self, id: &str, value: &str) -> Self {
        let mut next = self.clone();
        if id == VIEW_DIMENSION_ID {
            debug_assert!(crate::ir::db::is_valid_view_slug(value), "{value:?}");
            if !next.views.remove(value) {
                next.views.insert(value.to_string());
            }
            return next.restarted();
        }
        debug_assert!(DimensionId::try_from(id.to_string()).is_ok(), "{id:?}");
        let value = normalise_value(value);
        if value.is_empty() {
            return next;
        }
        let values = next.filters.entry(id.to_string()).or_default();
        if !values.remove(value.as_ref()) {
            values.insert(value.into_owned());
        }
        if values.is_empty() {
            next.filters.remove(id);
        }
        next.restarted()
    }

    /// The same search without a selection in filter `id` (the View filter
    /// with [`VIEW_DIMENSION_ID`]).
    pub fn clear_filter(&self, id: &str) -> Self {
        let mut next = self.clone();
        if id == VIEW_DIMENSION_ID {
            next.views.clear();
        } else {
            next.filters.remove(id);
        }
        next.restarted()
    }

    /// The same search with the filter group `id` shown open (`open`) or
    /// closed whatever it holds; the target's page stays.
    pub fn with_group_open(&self, id: &str, open: bool) -> Self {
        let mut next = self.clone();
        let (set, other) = if open {
            (&mut next.open, &mut next.closed)
        } else {
            (&mut next.closed, &mut next.open)
        };
        other.remove(id);
        set.insert(id.to_string());
        next
    }

    /// The state the request sets for the filter group `id`: `Some(true)`
    /// open, `Some(false)` closed (which wins), `None` unset.
    pub fn group_state(&self, id: &str) -> Option<bool> {
        if self.closed.contains(id) {
            Some(false)
        } else {
            self.open.contains(id).then_some(true)
        }
    }

    /// "Show all" of the listing `listing` of view `view`: its first page.
    pub fn show_all(&self, view: &str, listing: &str) -> Self {
        debug_assert!(crate::ir::db::is_valid_view_slug(view), "{view:?}");
        debug_assert!(crate::ir::search_result_sets::valid_id(listing), "{listing:?}");
        Self {
            target: Some(TargetRequest::new(Some(view), listing)),
            ..self.clone()
        }
    }

    /// "Show all" of the group `group` (normalised; `""`: of no value) of
    /// the listing `listing` of view `view`: its first page, keeping the
    /// page of groups of that listing it is shown on.
    pub fn show_group(&self, view: &str, listing: &str, group: &str) -> Self {
        let groups_page = self
            .target
            .as_ref()
            .filter(|t| t.view.as_deref() == Some(view) && t.listing == listing)
            .and_then(|t| t.groups_page);
        let shown = self.show_all(view, listing);
        Self {
            target: shown.target.map(|t| TargetRequest {
                group: Some(normalise_value(group).into_owned()),
                groups_page,
                ..t
            }),
            ..shown
        }
    }

    /// The same search on page `n` of the target's entries.
    pub fn on_page(&self, n: u32) -> Self {
        let mut next = self.clone();
        if let Some(t) = &mut next.target {
            t.page = page(n);
        }
        next
    }

    /// The same search on page `n` of the target's groups.
    pub fn on_groups_page(&self, n: u32) -> Self {
        let mut next = self.clone();
        if let Some(t) = &mut next.target {
            t.groups_page = page(n);
        }
        next
    }

    /// Back from a "show all" page: from one group to the page of groups it
    /// is on when that is past the first, else to the overview.
    pub fn overview(&self) -> Self {
        let target = self.target.as_ref().and_then(|t| {
            let groups_page = t.groups_page.filter(|_| t.group.is_some())?;
            Some(TargetRequest {
                groups_page: Some(groups_page),
                ..TargetRequest::new(t.view.as_deref(), &t.listing)
            })
        });
        Self { target, ..self.clone() }
    }

    /// The canonical query string, without `?`: parameters in
    /// [`SEARCH_PARAMS`] order with the filters last (ids, then values, by
    /// code point; the `closed` then the `open` ids by code point before
    /// them), `v` and `q` always, every other parameter only when it
    /// differs from its default; the target's parameters only with its
    /// `set`.
    pub fn to_query(&self) -> String {
        let mut out = format!("v={CONTRACT_VERSION}&q={}", encode(&self.q));
        if self.form == Form::Normalized {
            out.push_str("&form=norm");
        }
        if self.case == Case::Sensitive {
            out.push_str("&case=1");
        }
        if self.fuzzy {
            out.push_str("&fuzzy=1");
        }
        if let Some(scope) = &self.scope {
            out.push_str(&format!("&scope={}", encode(scope)));
            for (name, value) in &self.carried {
                out.push_str(&format!("&{}={}", encode(name), encode(value)));
            }
        }
        if let Some(t) = &self.target {
            if let Some(view) = &t.view {
                out.push_str(&format!("&in={}", encode(view)));
            }
            out.push_str(&format!("&set={}", encode(&t.listing)));
            if let Some(group) = &t.group {
                out.push_str(&format!("&group={}", encode(group)));
            }
            if let Some(page) = t.page.filter(|p| p.get() > 1) {
                out.push_str(&format!("&page={page}"));
            }
            if let Some(page) = t.groups_page.filter(|p| p.get() > 1) {
                out.push_str(&format!("&gpage={page}"));
            }
        }
        for view in &self.views {
            out.push_str(&format!("&view={}", encode(view)));
        }
        for id in &self.closed {
            out.push_str(&format!("&closed={}", encode(id)));
        }
        for id in self.open.difference(&self.closed) {
            out.push_str(&format!("&open={}", encode(id)));
        }
        for (id, values) in &self.filters {
            for value in values {
                out.push_str(&format!("&{FILTER_PREFIX}{}={}", encode(id), encode(value)));
            }
        }
        out
    }

    /// Read a request from a raw query string (without `?`).
    ///
    /// Never fails. Parameters outside the contract are ignored; a
    /// single-valued parameter keeps its first value, a carried name its last, `view` and the
    /// filters keep all theirs (normalised, duplicates once); an empty
    /// value counts as absent, but for `group`, where it is the group of no
    /// value; a value the parameter cannot take leaves its default and is
    /// reported.
    pub fn parse(raw_query: &str) -> (Self, Vec<UrlNotice>) {
        let mut notices = Vec::new();
        let params = Params::read(raw_query, &mut notices);
        let request = Self::from_params(&params, &mut notices);
        (request, notices)
    }

    fn from_params(params: &Params, notices: &mut Vec<UrlNotice>) -> Self {
        let get = |name: &str| params.first(name).filter(|v| !v.is_empty());
        match get("v") {
            None => {}
            Some(v) if v == CONTRACT_VERSION.to_string() => {}
            Some(other) => notices.push(UrlNotice::UnknownVersion(clip(other))),
        }
        match get("syntax") {
            None | Some("simple") => {}
            Some(other) => notices.push(UrlNotice::UnknownSyntax(clip(other))),
        }
        let mut invalid =
            |param: &'static str, value: &str| notices.push(UrlNotice::InvalidValue { param, value: clip(value) });
        let mut request = Self::new(get("q").unwrap_or(""));

        match get("form") {
            None | Some("dipl") => {}
            Some("norm") => request.form = Form::Normalized,
            Some(other) => invalid("form", other),
        }
        match get("case") {
            None | Some("0") => {}
            Some("1") => request.case = Case::Sensitive,
            Some(other) => invalid("case", other),
        }
        match get("fuzzy") {
            None | Some("0") => {}
            Some("1") => request.fuzzy = true,
            Some(other) => invalid("fuzzy", other),
        }
        match get("scope") {
            None => {}
            Some(scope) if crate::ir::db::is_valid_view_slug(scope) => {
                request.scope = Some(scope.to_string());
            }
            Some(other) => invalid("scope", other),
        }
        if request.scope.is_some() {
            for name in CARRIED_PARAMS {
                if let Some(value) = params.last(name).filter(|v| !v.is_empty()) {
                    request.carried.insert(name.to_string(), value.to_string());
                }
            }
            let mut toggle_names: Vec<&str> = Vec::new();
            for (name, _) in params.pairs() {
                if name.starts_with(TOGGLE_PARAM_PREFIX) && !toggle_names.contains(&name) {
                    toggle_names.push(name);
                }
            }
            for name in toggle_names {
                if request.carried.len() >= MAX_CARRIED {
                    break;
                }
                if let Some(value) = params.last(name).filter(|v| !v.is_empty()) {
                    request.carried.insert(name.to_string(), value.to_string());
                }
            }
        }
        let mut bad_views = BTreeSet::new();
        for view in params.all("view").filter(|v| !v.is_empty()) {
            if crate::ir::db::is_valid_view_slug(view) {
                request.views.insert(view.to_string());
            } else if bad_views.insert(clip(view)) {
                invalid("view", view);
            }
        }
        // A filter group's state: an id that is no dimension id is dropped;
        // a group named in both is closed.
        for (param, set) in [("closed", &mut request.closed), ("open", &mut request.open)] {
            for id in params.all(param) {
                let known = id == VIEW_DIMENSION_ID || DimensionId::try_from(id.to_string()).is_ok();
                if known {
                    set.insert(id.to_string());
                }
            }
        }
        request.open = request.open.difference(&request.closed).cloned().collect();
        // The target's parameters count only with its `set`; a malformed
        // `set` or `in` drops the target with them.
        let present = |param: &str| match param {
            "group" => params.first(param).is_some(),
            _ => get(param).is_some(),
        };
        let target = match (get("set"), get("in")) {
            (None, _) => {
                for param in TARGET_PARAMS.into_iter().filter(|p| present(p)) {
                    notices.push(UrlNotice::WithoutTarget(param));
                }
                None
            }
            (Some(set), _) if !crate::ir::search_result_sets::valid_id(set) => {
                invalid("set", set);
                None
            }
            (Some(_), Some(view)) if !crate::ir::db::is_valid_view_slug(view) => {
                invalid("in", view);
                None
            }
            (Some(set), view) => {
                let mut t = TargetRequest::new(view, set);
                t.group = params.first("group").map(|g| normalise_value(g).into_owned());
                for param in ["page", "gpage"] {
                    let Some(raw) = get(param) else {
                        continue;
                    };
                    match parse_page(raw) {
                        Some(n) if param == "page" => t.page = page(n.get()),
                        Some(n) => t.groups_page = page(n.get()),
                        None => invalid(param, raw),
                    }
                }
                Some(t)
            }
        };
        request.target = target;

        let mut bad_filters = BTreeSet::new();
        for (name, value) in params.pairs() {
            let Some(id) = name.strip_prefix(FILTER_PREFIX) else {
                continue;
            };
            if DimensionId::try_from(id.to_string()).is_err() {
                let name = clip(name);
                if bad_filters.insert(name.clone()) {
                    notices.push(UrlNotice::InvalidFilter(name));
                }
                continue;
            }
            let value = normalise_value(value);
            if !value.is_empty() {
                request.filters.entry(id.to_string()).or_default().insert(value.into_owned());
            }
        }
        request
    }
}

/// A page number: ASCII digits, at least 1. One past `u32` saturates, so
/// an out-of-range page is still a page the results can clamp.
pub fn parse_page(value: &str) -> Option<NonZeroU32> {
    if !value.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let page = value.parse::<u32>().unwrap_or(u32::MAX);
    NonZeroU32::new(page)
}

/// A results page: the overview, a listing or group shown on its own, one
/// of its pages, or "back to results" from a landing URL's
/// [`Landing::request`]. Crate-private: the page model builds every search
/// link, canonical.
pub fn search_href(root: &ProjectRoot, request: &SearchRequest) -> String {
    format!("{}?{}", root.search(), request.to_query())
}

/// The index build a hit was found in: the first 12 hex characters of the
/// index fingerprint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Build(String);

impl Build {
    /// `None` unless the overall fingerprint is lowercase hex of at least
    /// [`BUILD_LEN`] characters, which the index guarantees.
    pub fn of(overall: &str) -> Option<Self> {
        if overall.len() < BUILD_LEN || !is_lower_hex(overall) {
            return None;
        }
        Some(Self(overall[..BUILD_LEN].to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    fn parse(value: &str) -> Option<Self> {
        (value.len() == BUILD_LEN && is_lower_hex(value)).then(|| Self(value.to_string()))
    }
}

fn is_lower_hex(value: &str) -> bool {
    value.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// A hit: its `search_segments` row and its token positions there,
/// inclusive, at most [`MAX_HIT_SPAN`] apart. Written
/// `{row}.{first}-{last}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hit {
    pub row: i64,
    pub first: u32,
    pub last: u32,
}

impl Hit {
    fn to_param(self) -> String {
        format!("{}.{}-{}", self.row, self.first, self.last)
    }

    fn parse(value: &str) -> Option<Self> {
        let (row, range) = value.split_once('.')?;
        let (first, last) = range.split_once('-')?;
        let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        if !(digits(row) && digits(first) && digits(last)) {
            return None;
        }
        let hit = Self {
            row: row.parse().ok()?,
            first: first.parse().ok()?,
            last: last.parse().ok()?,
        };
        (hit.first <= hit.last && hit.last - hit.first <= MAX_HIT_SPAN).then_some(hit)
    }
}

/// What a landing URL carries besides the unit's own address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Landing {
    /// The search the reader came from.
    pub request: SearchRequest,
    pub build: Option<Build>,
    pub hit: Option<Hit>,
}

/// A landing URL: `unit_href` (a unit URL from the presenter's own
/// builders, without a fragment) followed by `build` and `hit`, then the
/// search parameters. A trailing `?` or `&` of the unit URL is dropped
/// before the parameters join.
pub fn landing_href(unit_href: &str, request: &SearchRequest, build: &Build, hit: Hit) -> String {
    debug_assert!(!unit_href.contains('#'), "unit href has a fragment");
    let unit_href = unit_href.trim_end_matches(['?', '&']);
    let joiner = if unit_href.contains('?') { '&' } else { '?' };
    format!(
        "{unit_href}{joiner}build={}&hit={}&{}",
        encode(build.as_str()),
        encode(&hit.to_param()),
        request.to_query(),
    )
}

impl Landing {
    /// Read a landing URL's raw query string. `None` when it carries no
    /// `q` — a unit URL reached without a search.
    pub fn parse(raw_query: &str) -> Option<(Self, Vec<UrlNotice>)> {
        let mut notices = Vec::new();
        let params = Params::read(raw_query, &mut notices);
        params.first("q")?;
        let request = SearchRequest::from_params(&params, &mut notices);
        let build = read_param(&params, "build", Build::parse, &mut notices);
        let hit = read_param(&params, "hit", Hit::parse, &mut notices);
        Some((Self { request, build, hit }, notices))
    }
}

/// The parsed value of a landing parameter; a value it cannot take is
/// dropped and reported.
fn read_param<T>(
    params: &Params,
    param: &'static str,
    parse: fn(&str) -> Option<T>,
    notices: &mut Vec<UrlNotice>,
) -> Option<T> {
    let value = params.first(param).filter(|v| !v.is_empty())?;
    let parsed = parse(value);
    if parsed.is_none() {
        notices.push(UrlNotice::InvalidValue { param, value: clip(value) });
    }
    parsed
}

/// The one percent-encoder of search URLs: every byte outside the
/// unreserved set (`A-Z a-z 0-9 - . _ ~`) is encoded, so a space is `%20`
/// and `+` is `%2B`.
pub fn encode(value: &str) -> String {
    urlencoding::encode(value).into_owned()
}

/// Decode one query-string component: `+` is a space (form submissions),
/// `%XX` is a byte, a `%` not followed by two hex digits stays a literal
/// `%`, and bytes that are not UTF-8 become U+FFFD.
pub fn decode(component: &str) -> String {
    let bytes = component.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' => match (hex_value(bytes.get(i + 1)), hex_value(bytes.get(i + 2))) {
                (Some(high), Some(low)) => {
                    out.push(high << 4 | low);
                    i += 2;
                }
                _ => out.push(b'%'),
            },
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_value(byte: Option<&u8>) -> Option<u8> {
    (*byte? as char).to_digit(16).map(|d| d as u8)
}

/// The decoded pairs of a raw query string, in order. A pair without `=`
/// has an empty value. A name or value past [`MAX_VALUE_BYTES`] is read
/// cut; pairs past [`MAX_PAIRS`] are not read and are reported.
pub struct Params(Vec<(String, String)>);

impl Params {
    pub fn read(raw_query: &str, notices: &mut Vec<UrlNotice>) -> Self {
        let mut pairs = raw_query.split('&').filter(|p| !p.is_empty());
        let read = pairs
            .by_ref()
            .take(MAX_PAIRS)
            .map(|pair| {
                let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
                (decode(cut(key)), decode(cut(value)))
            })
            .collect();
        if pairs.next().is_some() {
            notices.push(UrlNotice::QueryTruncated);
        }
        Self(read)
    }

    pub fn pairs(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0.iter().map(|(k, v)| (k.as_str(), v.as_str()))
    }

    /// The first value of `name`.
    pub fn first(&self, name: &str) -> Option<&str> {
        self.0.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    /// The last value of `name`: the one the unit route's query map keeps.
    pub fn last(&self, name: &str) -> Option<&str> {
        self.0.iter().rev().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    /// Every value of `name`, in order.
    pub fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> + 'a {
        self.pairs().filter(move |(k, _)| *k == name).map(|(_, v)| v)
    }
}

/// `raw` cut to at most [`MAX_VALUE_BYTES`], on a character boundary.
fn cut(raw: &str) -> &str {
    let mut end = raw.len().min(MAX_VALUE_BYTES);
    while !raw.is_char_boundary(end) {
        end -= 1;
    }
    &raw[..end]
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn root(code: &str) -> ProjectRoot {
        ProjectRoot::new(&crate::presenter::Base::default(), code)
    }

    fn parse(raw: &str) -> SearchRequest {
        let (request, notices) = SearchRequest::parse(raw);
        assert!(notices.is_empty(), "{raw}: {notices:?}");
        request
    }

    /// Strings that break a careless URL round trip.
    const TRICKY: &[&str] = &[
        "",
        " ",
        "  leading and trailing  ",
        "tierra \"en prinçipio\"",
        r#"a\*b \"c\" \\ d\"#,
        "pre*",
        "a&b=c",
        "a#b",
        "100%",
        "%41",
        "%zz%",
        "a+b",
        "+",
        "?q=x&v=2",
        "Ἐν ἀρχῇ ἦν ὁ λόγος",
        "בְּרֵאשִׁית",
        "在开始",
        "𝔊𝔬𝔱𝔱 𐌰𐌽𐍃𐌿𐍃 😀",
        "e\u{0301}  n\u{0303}",
        "ſ ꝛ ꝑ",
        "\t\n\r",
        "a;b,c/d:e@f$g!h'i(j)k",
        "\u{feff}\u{200b}",
    ];

    /// A deterministic xorshift stream.
    struct Draws(u64);

    impl Draws {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }

        fn pick<T: Copy>(&mut self, from: &[T]) -> T {
            from[(self.next() % from.len() as u64) as usize]
        }
    }

    /// A deterministic stream of strings over the characters that matter.
    fn generated() -> Vec<String> {
        const ALPHABET: &[char] = &[
            'a', 'Z', '0', ' ', '\\', '"', '*', '&', '#', '%', '+', '=', '?', '/', ';', '~', '.', '-', '_', 'ç', 'ſ',
            'λ', 'ש', '字', '𝔊', '😀', '\u{0301}', '\u{0303}', '\u{200d}', '\t',
        ];
        let mut draws = Draws(0x2545_f491_4f6c_dd1d);
        (0..2000)
            .map(|_| {
                let len = (draws.next() % 12) as usize;
                (0..len).map(|_| draws.pick(ALPHABET)).collect()
            })
            .collect()
    }

    /// `values` as a filter selection reads them back: normalised, the
    /// empty ones left out.
    fn read_values(values: &[String]) -> BTreeSet<String> {
        values
            .iter()
            .map(|v| normalise_value(v).into_owned())
            .filter(|v| !v.is_empty())
            .collect()
    }

    #[test]
    fn every_query_string_survives_serialize_then_parse() {
        const VIEWS: [&[&str]; 3] = [&[], &["biblia-1553"], &["b", "a-1", "b"]];
        const IDS: [&str; 3] = ["witness", "book", "a-1"];
        const INS: [Option<&str>; 2] = [None, Some("biblia-1553")];
        const STATES: [&[&str]; 3] = [&[], &["view"], &["book", "witness"]];
        const CLOSED: [&[&str]; 2] = [&[], &["a-1"]];
        const SCOPES: [Option<&str>; 2] = [None, Some("briefe")];
        const CARRIED_SETS: [&[(&str, &str)]; 3] = [
            &[],
            &[("hide", "wB,wC"), ("panel", "toc")],
            &[("datei-mode", "a b&c"), ("hide-slot", "syn")],
        ];
        const SETS: [Option<&str>; 3] = [None, Some("units"), Some("books")];
        const PAGES: [Option<u32>; 4] = [None, Some(1), Some(3), Some(u32::MAX)];
        let hits = [
            None,
            Some(Hit { row: 1, first: 0, last: 0 }),
            Some(Hit {
                row: i64::MAX,
                first: u32::MAX - MAX_HIT_SPAN,
                last: u32::MAX,
            }),
        ];
        let strings: Vec<String> = TRICKY.iter().map(|s| s.to_string()).chain(generated()).collect();
        // Every parameter is drawn on its own, so all combinations occur.
        let mut draws = Draws(0x9e37_79b9_7f4a_7c15);
        for q in &strings {
            let mut filters: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
            for _ in 0..draws.next() % 3 {
                let id = draws.pick(&IDS);
                let values = filters.entry(id.to_string()).or_default();
                for _ in 0..1 + draws.next() % 3 {
                    values.insert(strings[(draws.next() % strings.len() as u64) as usize].clone());
                }
            }
            let expected_filters: BTreeMap<String, BTreeSet<String>> = filters
                .iter()
                .map(|(id, values)| (id.clone(), read_values(&values.iter().cloned().collect::<Vec<_>>())))
                .filter(|(_, values)| !values.is_empty())
                .collect();
            let target = draws.pick(&SETS).map(|set| {
                let group = match draws.next() % 3 {
                    0 => None,
                    1 => Some(String::new()),
                    _ => Some(strings[(draws.next() % strings.len() as u64) as usize].clone()),
                };
                TargetRequest {
                    group,
                    page: draws.pick(&PAGES).and_then(NonZeroU32::new),
                    groups_page: draws.pick(&PAGES).and_then(NonZeroU32::new),
                    ..TargetRequest::new(draws.pick(&INS), set)
                }
            });
            let scope = draws.pick(&SCOPES).map(str::to_string);
            let request = SearchRequest {
                form: draws.pick(&[Form::Normalized, Form::Diplomatic]),
                case: draws.pick(&[Case::Insensitive, Case::Sensitive]),
                fuzzy: draws.pick(&[true, false]),
                scope: scope.clone(),
                carried: if scope.is_some() {
                    draws
                        .pick(&CARRIED_SETS)
                        .iter()
                        .map(|(k, v)| (k.to_string(), v.to_string()))
                        .collect()
                } else {
                    BTreeMap::new()
                },
                views: draws.pick(&VIEWS).iter().map(|v| v.to_string()).collect(),
                filters,
                open: draws.pick(&STATES).iter().map(|v| v.to_string()).collect(),
                closed: draws.pick(&CLOSED).iter().map(|v| v.to_string()).collect(),
                target,
                ..SearchRequest::new(q.clone())
            };
            let query = request.to_query();
            let read = parse(&query);
            // Pages of 1 are the default; values and groups read normalised.
            let expected = SearchRequest {
                filters: expected_filters,
                target: request.target.clone().map(|t| TargetRequest {
                    group: t.group.map(|g| normalise_value(&g).into_owned()),
                    page: t.page.filter(|p| p.get() > 1),
                    groups_page: t.groups_page.filter(|p| p.get() > 1),
                    ..t
                }),
                ..request.clone()
            };
            assert_eq!(read, expected, "{q:?} via {query}");
            assert_eq!(read.to_query(), parse(&read.to_query()).to_query());
            assert_eq!(expected.to_query(), read.to_query(), "{q:?} is not canonical");
            for bad in [' ', '+', '#', '"', '\\'] {
                assert!(!query.contains(bad), "{bad:?} unencoded in {query}");
            }

            let hit = draws.pick(&hits).unwrap_or(Hit { row: 7, first: 2, last: 3 });
            let href = landing_href("/p/v/chunk/1", &read, &build(), hit);
            let (_, landing_query) = href.split_once('?').unwrap();
            let (landing, notices) = Landing::parse(landing_query).unwrap();
            assert!(notices.is_empty(), "{q:?}: {notices:?}");
            assert_eq!(landing.request, read);
            assert_eq!(landing.build, Some(build()));
            assert_eq!(landing.hit, Some(hit));
        }
    }

    #[test]
    fn space_and_plus_are_encoded_distinctly() {
        assert_eq!(SearchRequest::new("a b+c").to_query(), "v=1&q=a%20b%2Bc");
    }

    #[test]
    fn a_form_submission_reads_plus_as_space() {
        assert_eq!(parse("q=a+b%2Bc").q, "a b+c");
    }

    #[test]
    fn defaults_are_omitted_and_v_is_always_written() {
        assert_eq!(SearchRequest::new("x").to_query(), "v=1&q=x");
        assert_eq!(SearchRequest::default().to_query(), "v=1&q=");
        assert_eq!(
            SearchRequest::new("x")
                .show_all("bible", "units")
                .on_page(1)
                .on_groups_page(1)
                .to_query(),
            "v=1&q=x&in=bible&set=units"
        );
    }

    #[test]
    fn a_scoped_request_round_trips_its_reading_state_and_a_project_one_has_none() {
        let raw = "v=1&q=a&scope=b&datei-mode=alt&hide=wB&hide-slot=syn&panel=none";
        let request = parse(raw);
        assert_eq!(request.carried.len(), 4);
        assert_eq!(parse(&request.to_query()), request);
        assert_eq!(
            request.to_query(),
            "v=1&q=a&scope=b&datei-mode=alt&hide=wB&hide-slot=syn&panel=none"
        );
    }

    #[test]
    fn a_project_request_is_the_canonical_project_query_of_its_q() {
        assert_eq!(
            parse("v=1&q=a&hide=wB&datei-mode=alt").to_query(),
            SearchRequest::new("a").to_query()
        );
    }

    #[test]
    fn a_repeated_carried_name_takes_its_last_value() {
        let request = parse("q=a&scope=b&datei-x=a&datei-x=b&hide=w1&hide=w2");
        assert_eq!(request.carried["datei-x"], "b");
        assert_eq!(request.carried["hide"], "w2");
    }

    #[test]
    fn the_carried_pairs_are_bounded() {
        let toggles: String = (0..MAX_CARRIED + 5).map(|n| format!("&{TOGGLE_PARAM_PREFIX}t{n}=x")).collect();
        let request = parse(&format!(
            "q=a&scope=b{toggles}&hide=wB&hide-slot=s&panel=toc&toc-open=2&toc-closed=3&toc-q=x&pane=off"
        ));
        assert_eq!(request.carried.len(), MAX_CARRIED);
        for name in CARRIED_PARAMS {
            assert!(request.carried.contains_key(name), "{name} survives");
        }
    }

    #[test]
    fn the_canonical_order_is_fixed_whatever_the_input_order() {
        let raw = "gpage=4&page=2&group=GEN&set=books&in=b&f.wit=x&f.book=b&f.book=a&\
                   view=c&view=a&fuzzy=1&case=1&form=norm&syntax=simple&q=tierra&v=1";
        let canonical = "v=1&q=tierra&form=norm&case=1&fuzzy=1&in=b&set=books&group=GEN&\
                         page=2&gpage=4&view=a&view=c&f.book=a&f.book=b&f.wit=x";
        assert_eq!(parse(raw).to_query(), canonical);
        assert_eq!(parse(canonical).to_query(), canonical);
        // Explicit defaults collapse to the same URL.
        assert_eq!(
            parse("v=1&q=x&syntax=simple&form=dipl&case=0&fuzzy=0&set=units&page=1&gpage=1").to_query(),
            "v=1&q=x&set=units"
        );
    }

    #[test]
    fn an_ineffective_fuzzy_keeps_its_value() {
        for raw in ["v=1&q=x&fuzzy=1", "v=1&q=x&case=1&fuzzy=1"] {
            let request = parse(raw);
            assert!(!request.switches().fuzzy_effective());
            assert_eq!(request.to_query(), raw);
        }
        let explicit_dipl = parse("q=x&form=dipl&fuzzy=0");
        assert!(!explicit_dipl.fuzzy);
        assert_eq!(explicit_dipl.to_query(), "v=1&q=x");
    }

    #[test]
    fn switches_map_onto_the_query_layer() {
        let switches = parse("q=x&form=dipl&case=1&fuzzy=0").switches();
        assert_eq!(
            switches,
            Switches { form: Form::Diplomatic, case: Case::Sensitive, fuzzy: false }
        );
    }

    #[test]
    fn malformed_percent_sequences_stay_literal() {
        assert_eq!(parse("q=100%").q, "100%");
        assert_eq!(parse("q=%zz%4").q, "%zz%4");
        assert_eq!(parse("q=%2").q, "%2");
        assert_eq!(parse("q=%+1").q, "% 1");
        assert_eq!(parse("q=%41%c3%a7").q, "Aç");
    }

    #[test]
    fn bytes_that_are_not_utf8_become_replacement_characters() {
        assert_eq!(parse("q=a%FFb").q, "a\u{fffd}b");
    }

    #[test]
    fn missing_v_is_version_1_and_unknown_parameters_are_ignored() {
        let (request, notices) = SearchRequest::parse("q=x&type=entity&utm_source=mail");
        assert_eq!(request, SearchRequest::new("x"));
        assert!(notices.is_empty());
    }

    #[test]
    fn an_unknown_version_or_syntax_reads_as_version_1_simple_and_is_reported() {
        let (request, notices) = SearchRequest::parse("v=2&q=x&syntax=regex");
        assert_eq!(request, SearchRequest::new("x"));
        assert_eq!(
            notices,
            [
                UrlNotice::UnknownVersion("2".into()),
                UrlNotice::UnknownSyntax("regex".into())
            ]
        );
    }

    #[test]
    fn an_invalid_switch_value_keeps_its_default_and_is_reported() {
        let (request, notices) = SearchRequest::parse("q=x&form=DIPL&case=yes&fuzzy=true&view=Bad_Slug&set=a.b");
        assert_eq!(request, SearchRequest::new("x"));
        let params: Vec<_> = notices
            .iter()
            .map(|n| match n {
                UrlNotice::InvalidValue { param, .. } => *param,
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(params, ["form", "case", "fuzzy", "view", "set"]);
    }

    #[test]
    fn one_bad_value_does_not_cost_the_others() {
        let (request, notices) = SearchRequest::parse("q=x&form=norm&case=2&fuzzy=1");
        assert_eq!(request.form, Form::Normalized);
        assert!(request.fuzzy);
        assert_eq!(request.case, Case::Insensitive);
        assert_eq!(notices.len(), 1);
    }

    #[test]
    fn the_first_value_of_a_duplicate_wins() {
        let request = parse("q=first&q=second&form=norm&form=dipl");
        assert_eq!(request.q, "first");
        assert_eq!(request.form, Form::Normalized);
    }

    #[test]
    fn an_empty_value_counts_as_absent() {
        assert_eq!(parse("q=x&view=&set=&form=&page="), SearchRequest::new("x"));
    }

    #[test]
    fn a_target_parameter_without_set_is_ignored_and_reported() {
        let (request, notices) = SearchRequest::parse("q=x&page=3&in=b&group=&gpage=2");
        assert_eq!(SearchRequest::new("x").on_page(3).to_query(), "v=1&q=x");
        assert_eq!(request, SearchRequest::new("x"));
        assert_eq!(notices, ["in", "group", "page", "gpage"].map(UrlNotice::WithoutTarget));
    }

    #[test]
    fn filter_group_states_are_read_and_written_between_view_and_filters() {
        let request = parse("q=x&f.a=1&open=b&closed=c&open=view&view=v1&closed=c");
        assert_eq!(
            request.open.iter().collect::<Vec<_>>(),
            ["b", "view"].iter().collect::<Vec<_>>()
        );
        assert_eq!(request.closed.iter().collect::<Vec<_>>(), [&"c".to_string()]);
        assert_eq!(request.to_query(), "v=1&q=x&view=v1&closed=c&open=b&open=view&f.a=1");
    }

    #[test]
    fn a_group_named_open_and_closed_is_closed() {
        let request = parse("q=x&open=a&closed=a");
        assert!(request.open.is_empty());
        assert_eq!(request.to_query(), "v=1&q=x&closed=a");
    }

    #[test]
    fn a_state_id_that_is_no_dimension_id_is_dropped_silently() {
        let (request, notices) = SearchRequest::parse("q=x&open=A%20b&closed=&open=");
        assert!(request.open.is_empty() && request.closed.is_empty());
        assert!(notices.is_empty());
    }

    #[test]
    fn invalid_pages_fall_back_to_the_first_and_are_reported() {
        for page in ["0", "-1", "2.5", "x", "+3", "1e3"] {
            let (request, notices) = SearchRequest::parse(&format!("q=x&set=units&page={page}"));
            assert_eq!(request.target.unwrap().page, None, "page={page}");
            assert_eq!(
                notices,
                [UrlNotice::InvalidValue { param: "page", value: page.replace('+', " ") }]
            );
        }
    }

    #[test]
    fn a_huge_page_saturates_so_the_results_can_clamp_it() {
        let request = parse("q=x&set=units&page=99999999999999999999&gpage=99999999999");
        let t = request.target.unwrap();
        assert_eq!(t.page.map(NonZeroU32::get), Some(u32::MAX));
        assert_eq!(t.groups_page.map(NonZeroU32::get), Some(u32::MAX));
    }

    #[test]
    fn hrefs_for_form_results_show_all_and_paging() {
        let request = SearchRequest::new("a b").show_all("letters", "books");
        assert_eq!(root("keller").search(), "/keller/search");
        assert_eq!(
            search_href(&root("keller"), &request),
            "/keller/search?v=1&q=a%20b&in=letters&set=books"
        );
        assert_eq!(
            search_href(&root("keller"), &request.on_page(2)),
            "/keller/search?v=1&q=a%20b&in=letters&set=books&page=2"
        );
        assert_eq!(request.on_page(2).show_all("letters", "units").target.unwrap().page, None);
    }

    fn build() -> Build {
        Build::parse("0123456789ab").unwrap()
    }

    #[test]
    fn the_build_is_twelve_hex_characters_of_the_fingerprint() {
        assert_eq!(Build::of(&"0123456789abcdef".repeat(4)), Some(build()));
        for overall in ["", "0123456789a", "0123456789ABcdef", "0123456789é£"] {
            assert_eq!(Build::of(overall), None, "{overall:?}");
        }
    }

    /// Every query parameter the unit route reads by name: `UnitAddress`
    /// (`w`, `at`, `n`), `HighlightSpec` (`hi`, `elem`, `attr`, `attr-value`)
    /// `CarriedQuery` ([`CARRIED_PARAMS`] and `datei-{name}` per reader toggle), the
    /// trigger route's `image` and `viewer`, `focus`, and the finder (every name under
    /// [`UNIT_PREFIXES`]).
    /// `RequestParams` hands the WHOLE request map, toggle states resolved,
    /// to `param(…)` conditions, which may name any key — those names are
    /// configuration, so the search names are reserved instead
    /// (`docs/src/datei/search-index.md`, "Search URLs").
    const UNIT_PARAMS: [&str; 15] = [
        "n",
        "at",
        "w",
        "hi",
        "elem",
        "attr",
        "attr-value",
        "hide",
        "hide-slot",
        "panel",
        "toc-open",
        crate::viewer::focus::FOCUS_PARAM,
        crate::viewer::carried_query::PANE_PARAM,
        crate::viewer::iiif_image::IMAGE_PARAM,
        crate::viewer::iiif_image::VIEWER_PARAM,
    ];

    /// The unit route's names read by prefix: the finder's state.
    const UNIT_PREFIXES: [&str; 1] = ["find."];

    #[test]
    fn search_and_landing_names_never_collide_with_unit_parameters() {
        assert_eq!(SEARCH_PARAMS.len() + LANDING_PARAMS.len(), 17);
        for name in SEARCH_PARAMS.iter().chain(&LANDING_PARAMS) {
            assert!(!UNIT_PARAMS.contains(name), "{name} collides");
        }
        for name in UNIT_PARAMS {
            assert!(!name.starts_with(FILTER_PREFIX), "{name} is in the filter namespace");
            assert!(
                !UNIT_PREFIXES.iter().any(|prefix| name.starts_with(prefix)),
                "{name} is in a unit namespace"
            );
        }
        for prefix in UNIT_PREFIXES {
            assert!(!prefix.starts_with(FILTER_PREFIX), "{prefix} overlaps the filters");
            assert!(!FILTER_PREFIX.starts_with(prefix), "{prefix} overlaps the filters");
            for name in SEARCH_PARAMS.iter().chain(&LANDING_PARAMS) {
                assert!(!name.starts_with(prefix), "{name} is in {prefix}");
            }
        }
    }

    /// A reader toggle's parameter is `datei-{name}`: no product parameter
    /// name or prefix may start in that namespace.
    #[test]
    fn no_product_parameter_is_in_the_toggle_namespace() {
        let offenders: Vec<&str> = SEARCH_PARAMS
            .iter()
            .chain(&LANDING_PARAMS)
            .chain(&UNIT_PARAMS)
            .chain(&UNIT_PREFIXES)
            .chain(&[FILTER_PREFIX, "chunk"])
            .copied()
            .filter(|name| name.starts_with("datei-"))
            .collect();
        assert!(offenders.is_empty(), "in the datei- toggle namespace: {offenders:?}");
    }

    fn names(query: &str) -> Vec<&str> {
        query.split('&').map(|p| p.split('=').next().unwrap()).collect()
    }

    #[test]
    fn the_writers_emit_exactly_the_listed_names_in_order() {
        let every = SearchRequest {
            carried: CARRIED_PARAMS.iter().map(|name| (name.to_string(), "x".to_string())).collect(),
            q: "x".into(),
            syntax: Syntax::Simple,
            form: Form::Normalized,
            case: Case::Sensitive,
            fuzzy: true,
            scope: Some("v".into()),
            views: ["v".to_string()].into(),
            filters: [("wit".to_string(), ["a".to_string()].into())].into(),
            open: ["a".to_string()].into(),
            closed: ["b".to_string()].into(),
            target: Some(TargetRequest {
                group: Some("g".into()),
                page: NonZeroU32::new(2),
                groups_page: NonZeroU32::new(2),
                ..TargetRequest::new(Some("v"), "s")
            }),
        };
        let mut search: Vec<&str> = SEARCH_PARAMS.to_vec();
        // `syntax` has one value, its default, so it is never written.
        search.retain(|n| *n != "syntax");
        // The carried names follow the scope.
        let scope_at = search.iter().position(|n| *n == "scope").unwrap();
        for (offset, name) in CARRIED_PARAMS.iter().enumerate() {
            search.insert(scope_at + 1 + offset, name);
        }
        // The filters come last.
        search.push("f.wit");
        assert_eq!(names(&every.to_query()), search);

        let hit = Hit { row: 1, first: 0, last: 0 };
        let href = landing_href("/p/v/chunk/1?w=3", &every, &build(), hit);
        let mut landing = vec!["w"];
        landing.extend(LANDING_PARAMS);
        landing.extend(&search);
        assert_eq!(names(href.split_once('?').unwrap().1), landing);
    }

    #[test]
    fn a_landing_url_appends_build_hit_and_the_search_and_reads_back() {
        let request = SearchRequest {
            views: ["biblia-1553".to_string()].into(),
            ..SearchRequest::new("en \"prinçipio\" & #1")
        }
        .toggle_filter("wit", "a & b")
        .show_group("biblia-1553", "verses", "");
        let hit = Hit { row: 12345, first: 4, last: 5 };
        let unit = "/keller/biblia-1553?w=GEN.1&hide=A,B&elem=persName&hi=true";
        let href = landing_href(unit, &request, &build(), hit);
        let tail = format!("&build=0123456789ab&hit=12345.4-5&{}", request.to_query());
        assert_eq!(href, format!("{unit}{tail}"));
        assert_eq!(href.matches('?').count(), 1);
        assert!(!href.contains('#'));

        let (_, query) = href.split_once('?').unwrap();
        let (landing, notices) = Landing::parse(query).unwrap();
        assert!(notices.is_empty(), "{notices:?}");
        assert_eq!(landing.request, request);
        assert_eq!(landing.build, Some(build()));
        assert_eq!(landing.hit, Some(hit));
        assert_eq!(
            search_href(&root("keller"), &landing.request),
            format!("/keller/search?{}", request.to_query())
        );

        // The unit's own parameters read as before.
        let params: HashMap<String, String> = Params::read(query, &mut Vec::new())
            .pairs()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let highlight = crate::viewer::HighlightSpec::from_query_map(&params);
        assert_eq!(highlight.elem.as_deref(), Some("persName"));
        assert!(highlight.highlight);
        assert_eq!(params.get("w").map(String::as_str), Some("GEN.1"));
        assert_eq!(params.get("hide").map(String::as_str), Some("A,B"));
    }

    #[test]
    fn a_positional_unit_url_gains_a_question_mark() {
        let href = landing_href(
            "/p/v/chunk/3",
            &SearchRequest::new("x"),
            &build(),
            Hit { row: 1, first: 0, last: 0 },
        );
        assert_eq!(href, "/p/v/chunk/3?build=0123456789ab&hit=1.0-0&v=1&q=x");
    }

    #[test]
    fn a_landing_url_without_a_hit_reads_back_without_one() {
        let (landing, notices) = Landing::parse("q=x&build=0123456789ab").unwrap();
        assert!(notices.is_empty(), "{notices:?}");
        assert_eq!(landing.request, SearchRequest::new("x"));
        assert_eq!(landing.build, Some(build()));
        assert_eq!(landing.hit, None);
    }

    #[test]
    fn a_unit_url_without_q_is_no_landing() {
        assert!(Landing::parse("w=GEN.1&hide=A").is_none());
    }

    #[test]
    fn malformed_build_and_hit_are_dropped_and_reported() {
        for (build, hit) in [
            ("0123456789AB", "1.5-4"),
            ("0123", "1.4"),
            ("0123456789abc", "x.1-2"),
            ("g123456789ab", "-1.1-2"),
        ] {
            let (landing, notices) = Landing::parse(&format!("q=x&build={build}&hit={hit}")).unwrap();
            assert_eq!((landing.build, landing.hit), (None, None));
            let params: Vec<_> = notices
                .iter()
                .map(|n| match n {
                    UrlNotice::InvalidValue { param, .. } => *param,
                    other => panic!("{other:?}"),
                })
                .collect();
            assert_eq!(params, ["build", "hit"], "{build} {hit}");
        }
    }

    #[test]
    fn a_landing_href_tolerates_a_trailing_joiner() {
        let hit = Hit { row: 1, first: 0, last: 0 };
        let request = SearchRequest::new("x");
        let tail = "build=0123456789ab&hit=1.0-0&v=1&q=x";
        for (unit, expected) in [
            ("/u?", format!("/u?{tail}")),
            ("/u?w=1&", format!("/u?w=1&{tail}")),
            ("/u?w=1", format!("/u?w=1&{tail}")),
            ("/u", format!("/u?{tail}")),
        ] {
            assert_eq!(landing_href(unit, &request, &build(), hit), expected);
        }
    }

    #[test]
    #[cfg(debug_assertions)]
    #[should_panic(expected = "fragment")]
    fn a_landing_href_refuses_a_fragment() {
        let hit = Hit { row: 1, first: 0, last: 0 };
        landing_href("/u#a", &SearchRequest::new("x"), &build(), hit);
    }

    #[test]
    fn a_hit_row_beyond_i64_is_dropped_and_reported() {
        let (landing, notices) = Landing::parse("q=x&hit=9223372036854775808.0-0").unwrap();
        assert_eq!(landing.hit, None);
        assert!(matches!(notices.as_slice(), [UrlNotice::InvalidValue { param: "hit", .. }]));
    }

    #[test]
    fn a_hit_without_build_reads_back_without_build() {
        // Whether a hit without its build may be marked is the landing
        // page's decision; the URL only reads what is there.
        let (landing, notices) = Landing::parse("q=x&hit=1.0-0").unwrap();
        assert_eq!(landing.build, None);
        assert!(landing.hit.is_some());
        assert!(notices.is_empty(), "{notices:?}");
    }

    #[test]
    fn a_pair_without_equals_reads_as_empty() {
        assert_eq!(parse("q&form"), SearchRequest::default());
        assert_eq!(parse("form&q=x").q, "x");
    }

    #[test]
    fn a_long_value_is_read_cut_and_the_pairs_after_it_still_count() {
        // The longest query the search accepts, in the widest encoding,
        // fits under the cap and round-trips.
        let widest = "😀".repeat(MAX_QUERY_CHARS);
        let request = SearchRequest { form: Form::Normalized, ..SearchRequest::new(widest.clone()) };
        assert_eq!(parse(&request.to_query()), request);

        // A longer `q` is read cut: still too long for the search, and the
        // parameters after it are kept.
        let long = SearchRequest {
            form: Form::Normalized,
            ..SearchRequest::new("😀".repeat(1000))
        };
        let read = parse(&long.to_query());
        assert!(read.q.chars().count() > MAX_QUERY_CHARS, "{}", read.q.len());
        // The cut may end inside an encoded character; what precedes it is kept.
        assert!(read.q.starts_with(&"😀".repeat(MAX_QUERY_CHARS)));
        assert_eq!(read.form, Form::Normalized);

        // A landing URL keeps `build` and `hit` behind a long `q`.
        let hit = Hit { row: 7, first: 2, last: 3 };
        let href = landing_href("/p/v/chunk/1", &long, &build(), hit);
        let (landing, notices) = Landing::parse(href.split_once('?').unwrap().1).unwrap();
        assert!(notices.is_empty(), "{notices:?}");
        assert_eq!(landing.build, Some(build()));
        assert_eq!(landing.hit, Some(hit));

        // Raw multi-byte text at the cut cannot split a character.
        let raw = format!("q=x{}&form=norm", "é".repeat(3000));
        let (request, notices) = SearchRequest::parse(&raw);
        assert!(request.q.ends_with('é'));
        assert_eq!(request.form, Form::Normalized);
        assert!(notices.is_empty(), "{notices:?}");

        // Other values are read as cut: a switch is then invalid and
        // reported; a cut `view` or `set` names nothing searched.
        let (request, notices) = SearchRequest::parse(&format!("q=x&form={}", "d".repeat(5000)));
        assert_eq!(request.form, Form::Diplomatic);
        assert!(matches!(notices.as_slice(), [UrlNotice::InvalidValue { param: "form", .. }]));
        let (request, _) = SearchRequest::parse(&format!("q=x&view={}", "a".repeat(5000)));
        assert_eq!(request.views.first().map(|v| v.len()), Some(MAX_VALUE_BYTES));
    }

    #[test]
    fn pairs_past_the_cap_are_not_read_and_are_reported() {
        let pads: String = (0..MAX_PAIRS - 1).map(|i| format!("p{i}=1&")).collect();
        let (request, notices) = SearchRequest::parse(&format!("q=x&{pads}form=norm"));
        assert_eq!(request.form, Form::Diplomatic);
        assert_eq!(notices, [UrlNotice::QueryTruncated]);
        let (request, notices) = SearchRequest::parse(&format!("{pads}q=x"));
        assert_eq!(request.q, "x");
        assert!(notices.is_empty(), "{notices:?}");
    }

    #[test]
    fn hit_indices_are_u32_and_the_span_is_capped() {
        let ok = format!("q=x&hit=1.5-{}", 5 + MAX_HIT_SPAN);
        assert!(Landing::parse(&ok).unwrap().0.hit.is_some());
        for hit in [
            format!("1.5-{}", 6 + MAX_HIT_SPAN),
            "1.0-4294967296".to_string(),
            "1.4294967296-4294967297".to_string(),
            "1.0-99999999999999999999".to_string(),
        ] {
            let (landing, notices) = Landing::parse(&format!("q=x&hit={hit}")).unwrap();
            assert_eq!(landing.hit, None, "{hit}");
            assert_eq!(
                notices,
                [UrlNotice::InvalidValue {
                    param: "hit",
                    value: hit.chars().take(NOTICE_VALUE_CHARS).collect()
                }]
            );
        }
    }

    #[test]
    fn notices_carry_a_bounded_char_safe_value() {
        let long = "é<script>".repeat(50);
        let (_, notices) =
            SearchRequest::parse(&format!("v={long}&syntax={long}&form={long}&view={long}&set={long}&q=x"));
        assert_eq!(notices.len(), 5);
        for notice in notices {
            let value = match notice {
                UrlNotice::UnknownVersion(v) | UrlNotice::UnknownSyntax(v) => v,
                UrlNotice::InvalidValue { value, .. } => value,
                other => panic!("{other:?}"),
            };
            assert_eq!(value.chars().count(), NOTICE_VALUE_CHARS);
        }
        let (_, notices) = Landing::parse(&format!("q=x&build={long}")).unwrap();
        assert_eq!(
            notices,
            [UrlNotice::InvalidValue {
                param: "build",
                value: long.chars().take(NOTICE_VALUE_CHARS).collect()
            }]
        );
    }

    #[test]
    fn filter_ids_and_values_read_sorted_once_and_normalised() {
        let request = parse("q=x&f.wit=b&f.wit=a&f.wit=b&f.book=x%20%20y&f.book=x+y&f.book=+&view=b&view=a&view=b");
        assert_eq!(request.to_query(), "v=1&q=x&view=a&view=b&f.book=x%20y&f.wit=a&f.wit=b");
    }

    #[test]
    fn a_filter_name_that_is_no_dimension_id_is_ignored_and_reported_once() {
        let (request, notices) = SearchRequest::parse("q=x&f.Wit=a&f.Wit=b&f.view=a&f.=a&f.ok=a");
        assert_eq!(request.filters.keys().collect::<Vec<_>>(), ["ok"]);
        assert_eq!(
            notices,
            [
                UrlNotice::InvalidFilter("f.Wit".into()),
                UrlNotice::InvalidFilter("f.view".into()),
                UrlNotice::InvalidFilter("f.".into()),
            ]
        );
    }

    #[test]
    fn an_empty_group_is_the_group_of_no_value() {
        let request = parse("q=x&set=verses&group=");
        let t = request.target.as_ref().unwrap();
        assert_eq!(t.group.as_deref(), Some(""));
        assert_eq!(request.to_query(), "v=1&q=x&set=verses&group=");
        assert_eq!(t.as_listing().group, Some(GroupKey::NoValue));
        let request = parse("q=x&set=verses&group=%20Ferrara%20%201553");
        let t = request.target.as_ref().unwrap();
        assert_eq!(t.as_listing().group, Some(GroupKey::Value("Ferrara 1553")));
    }

    #[test]
    fn an_invalid_in_drops_the_target_as_an_invalid_set_does() {
        let (request, notices) = SearchRequest::parse("q=x&in=Bad_Slug&set=verses&page=2");
        assert_eq!(request.target, None);
        assert!(matches!(notices.as_slice(), [UrlNotice::InvalidValue { param: "in", .. }]));
    }

    #[test]
    fn an_invalid_scope_is_reported_and_reads_as_the_project_search() {
        let (request, notices) = SearchRequest::parse("q=x&scope=Bad_Slug");
        assert_eq!(request.scope, None);
        assert!(matches!(notices.as_slice(), [UrlNotice::InvalidValue { param: "scope", .. }]));
        let (request, notices) = SearchRequest::parse("q=x&scope=briefe&scope=other");
        assert_eq!(request.scope.as_deref(), Some("briefe"));
        assert!(notices.is_empty());
    }

    /// The selected values of `request` as `(id, value)` pairs, the View
    /// filter as `view`.
    fn selection(request: &SearchRequest) -> BTreeSet<(String, String)> {
        let views = request.views.iter().map(|v| ("view".to_string(), v.clone()));
        let filters = request
            .filters
            .iter()
            .flat_map(|(id, values)| values.iter().map(move |v| (id.clone(), v.clone())));
        views.chain(filters).collect()
    }

    #[test]
    fn a_toggle_switches_exactly_one_value_keeps_the_target_and_starts_it_over() {
        let request = parse("q=x&view=a&f.wit=1&f.wit=2&f.book=GEN&in=a&set=verses&group=1&page=3&gpage=2");
        let before = selection(&request);
        for (next, changed) in [
            (request.toggle_filter("wit", "2"), ("wit", "2")),
            (request.toggle_filter("wit", "3"), ("wit", "3")),
            (request.toggle_filter("hand", "z"), ("hand", "z")),
            (request.toggle_filter("view", "a"), ("view", "a")),
            (request.toggle_filter("view", "b"), ("view", "b")),
        ] {
            let after = selection(&next);
            let diff: Vec<_> = before.symmetric_difference(&after).collect();
            assert_eq!(diff, [&(changed.0.to_string(), changed.1.to_string())]);
            let t = next.target.as_ref().unwrap();
            assert_eq!((t.listing.as_str(), t.group.as_deref()), ("verses", Some("1")));
            assert_eq!((t.page, t.groups_page), (None, None));
            // The href is canonical: parsed, it reads back the same.
            assert_eq!(parse(&next.to_query()), next);
        }
        // Switching the last value out removes the filter.
        assert!(!request.toggle_filter("book", "GEN").filters.contains_key("book"));
    }

    #[test]
    fn builders_normalise_so_their_hrefs_are_canonical() {
        let request = SearchRequest::new("x")
            .toggle_filter("wit", "  a \t b ")
            .toggle_filter("wit", "c")
            .toggle_filter("wit", "")
            .show_group("bible", "verses", " Ferrara  1553 ");
        assert_eq!(parse(&request.to_query()), request);
        assert_eq!(
            request.to_query(),
            "v=1&q=x&in=bible&set=verses&group=Ferrara%201553&f.wit=a%20b&f.wit=c"
        );
        // The same value, spelled otherwise, switches it out.
        let out = request.toggle_filter("wit", "a  b");
        assert_eq!(out.filters["wit"].iter().collect::<Vec<_>>(), ["c"]);
        // A blank group is the group of no value.
        let blank = request.show_group("bible", "verses", " ");
        assert_eq!(blank.target.unwrap().group.as_deref(), Some(""));
        assert_eq!(parse("q=x&set=verses&group=%20%20").target.unwrap().group.as_deref(), Some(""));
    }

    #[test]
    fn a_clear_removes_one_filter() {
        let request = parse("q=x&view=a&f.wit=1&f.wit=2&f.book=GEN&set=verses&page=2");
        let cleared = request.clear_filter("wit");
        assert_eq!(cleared.filters.keys().collect::<Vec<_>>(), ["book"]);
        assert_eq!(cleared.views, request.views);
        assert_eq!(cleared.target.as_ref().unwrap().page, None);
        let cleared = request.clear_filter("view");
        assert!(cleared.views.is_empty());
        assert_eq!(cleared.filters, request.filters);
    }

    #[test]
    fn a_selection_of_fifty_values_per_filter_reads_completely() {
        let mut request = SearchRequest::new("x");
        for id in ["a", "b", "c", "d", "e", "f", "g", "h"] {
            for v in 0..FILTER_VALUE_LIMIT {
                request = request.toggle_filter(id, &format!("value {v:02}"));
            }
        }
        for v in 0..FILTER_VALUE_LIMIT {
            request = request.toggle_filter("view", &format!("view-{v:02}"));
        }
        let request = request.show_group("view-00", "verses", "value 07").on_page(3);
        let hit = Hit { row: 1, first: 0, last: 0 };
        let href = landing_href("/p/v/chunk/1?w=3", &request, &build(), hit);
        let (landing, notices) = Landing::parse(href.split_once('?').unwrap().1).unwrap();
        assert!(notices.is_empty(), "{notices:?}");
        assert_eq!(landing.request, request);
        assert_eq!(landing.hit, Some(hit));
    }

    #[test]
    fn a_group_keeps_the_page_of_groups_it_is_shown_on_and_leads_back_to_it() {
        let groups = SearchRequest::new("x").show_all("bible", "verses").on_groups_page(3);
        let group = groups.show_group("bible", "verses", "Ferrara").on_page(2);
        assert_eq!(group.to_query(), "v=1&q=x&in=bible&set=verses&group=Ferrara&page=2&gpage=3");
        assert_eq!(group.overview(), groups);
        // From the first page of groups, or a listing's page, the overview.
        let first = SearchRequest::new("x").show_group("bible", "verses", "Ferrara");
        assert_eq!(first.overview(), SearchRequest::new("x"));
        assert_eq!(groups.overview(), SearchRequest::new("x"));
        // Another listing's page of groups is not carried.
        assert_eq!(groups.show_group("bible", "hands", "a").target.unwrap().groups_page, None);
    }

    #[test]
    fn back_to_results_from_a_grouped_paged_filtered_landing_is_the_results_url() {
        let results = parse("q=ojo&view=bible&f.wit=1726&f.book=GEN&in=bible&set=verses&group=1726&page=2&gpage=1");
        let hit = Hit { row: 9, first: 1, last: 1 };
        let href = landing_href("/p/bible/chunk/4", &results, &build(), hit);
        let (landing, _) = Landing::parse(href.split_once('?').unwrap().1).unwrap();
        assert_eq!(search_href(&root("p"), &landing.request), search_href(&root("p"), &results));
    }

    #[test]
    fn past_the_pair_cap_only_selections_are_cut() {
        let views: String = (0..MAX_PAIRS).map(|i| format!("&view=v-{i}")).collect();
        let request = SearchRequest { scope: Some("bible".into()), ..SearchRequest::new("x") }
            .show_group("bible", "verses", "a")
            .on_page(2);
        let raw = format!("{}{views}", request.to_query());
        let (read, notices) = SearchRequest::parse(&raw);
        assert_eq!(notices, [UrlNotice::QueryTruncated]);
        assert_eq!(read.target, request.target);
        assert_eq!(read.scope, request.scope);
        assert!(!read.views.is_empty() && read.views.len() < MAX_PAIRS);

        // A landing keeps its build and hit.
        let hit = Hit { row: 1, first: 0, last: 0 };
        let href = landing_href("/u", &read, &build(), hit);
        let (landing, _) = Landing::parse(href.split_once('?').unwrap().1).unwrap();
        assert_eq!((landing.build, landing.hit), (Some(build()), Some(hit)));
        assert_eq!(landing.request.target, request.target);
    }

    #[test]
    fn the_overview_keeps_the_selections() {
        let group = parse("q=x&view=a&f.wit=1&in=b&set=v&group=g&gpage=3");
        let back = group.overview();
        assert_eq!(
            (back.views.clone(), back.filters.clone()),
            (group.views.clone(), group.filters.clone())
        );
        assert_eq!(back.to_query(), "v=1&q=x&in=b&set=v&gpage=3&view=a&f.wit=1");
        // Without `in`, the page of groups is kept as it is.
        let back = parse("q=x&set=v&group=g&gpage=3").overview();
        assert_eq!(back.to_query(), "v=1&q=x&set=v&gpage=3");
    }

    #[test]
    fn a_group_keeps_only_the_page_of_groups_of_its_own_view_and_listing() {
        let groups = SearchRequest::new("x").show_all("bible", "verses").on_groups_page(3);
        let other_view = groups.show_group("other", "verses", "a");
        assert_eq!(other_view.target.unwrap().groups_page, None);
        let without_in = parse("q=x&set=verses&gpage=3").show_group("bible", "verses", "a");
        assert_eq!(without_in.target.unwrap().groups_page, None);
    }

    #[test]
    fn clearing_the_view_filter_starts_the_target_over() {
        let request = parse("q=x&view=a&view=b&f.wit=1&in=a&set=v&page=3&gpage=2");
        let cleared = request.clear_filter("view");
        assert!(cleared.views.is_empty());
        assert_eq!(cleared.filters, request.filters);
        let t = cleared.target.unwrap();
        assert_eq!((t.listing.as_str(), t.page, t.groups_page), ("v", None, None));
    }

    #[test]
    fn target_parameters_read_first_wins_and_report_what_they_cannot_take() {
        let request = parse("q=x&set=v&group=a&group=b");
        assert_eq!(request.target.unwrap().group.as_deref(), Some("a"));
        let (_, notices) = SearchRequest::parse("q=x&gpage=2");
        assert_eq!(notices, [UrlNotice::WithoutTarget("gpage")]);
        let (request, notices) = SearchRequest::parse("q=x&set=v&gpage=zwei");
        assert_eq!(request.target.unwrap().groups_page, None);
        assert_eq!(notices, [UrlNotice::InvalidValue { param: "gpage", value: "zwei".into() }]);
        let (_, notices) = SearchRequest::parse("q=x&view=Bad&view=Bad&view=ok");
        assert_eq!(notices.len(), 1, "{notices:?}");
    }

    #[test]
    fn notice_values_drop_control_and_direction_characters() {
        let (_, notices) =
            SearchRequest::parse(&format!("q=x&f.%E2%80%AEevil%0A=1&set=v&in=a%E2%81%A6b{}", "c".repeat(100)));
        let values: Vec<String> = notices
            .iter()
            .map(|n| match n {
                UrlNotice::InvalidFilter(v) | UrlNotice::InvalidValue { value: v, .. } => v.clone(),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(values[0].chars().count(), NOTICE_VALUE_CHARS);
        assert!(values[0].starts_with("abccc"));
        assert_eq!(values[1], "f.evil");
    }
}
