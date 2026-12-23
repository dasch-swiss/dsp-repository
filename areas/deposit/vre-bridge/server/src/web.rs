//! The bridge's pages: [`VreBridge::router`], its route table and the [`Staff`] extractor. The
//! views are `vre-bridge-web`'s; who is asking comes through `vre-bridge-ports`.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::time::SystemTime;

use axum::extract::rejection::FormRejection;
use axum::extract::{Form, FromRequestParts, Path, Query, State as Shared};
use axum::http::header::COOKIE;
use axum::http::request::Parts;
use axum::http::{Method, StatusCode};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post, MethodRouter};
use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use deposit_shell::apps::{bridge_path, VRE_BRIDGE};
use deposit_shell::sign_in::{login_url, safe_next};
use deposit_shell::view::Home;
use maud::Markup;
use shared_names::is_shortcode;
use tracing::{error, info};
use vre_bridge_core::{
    Allowlist, AllowlistEntry, Applied, Delta, Difference, EmptyRecord, Outcome, Overrides, Refusal, ServerId,
};
use vre_bridge_ports::{
    has_editor_access, may_override, may_refresh, may_see_bridge, Authenticator, Directory, Principal,
};
use vre_bridge_store::history::{History, HistoryError, LeftOut};
use vre_bridge_store::{EmptyRecords, Space, TokenStatus};
use vre_bridge_web::history::{Listing, NoHistory};
use vre_bridge_web::overrides::{
    AddForm, Confirmation, Difference as ShownDifference, Drift, Field, Page as OverridesPage, Row, RowChange,
    CONFIRM_HREF, OVERRIDES_HREF,
};
use vre_bridge_web::status::{
    LastRefresh, LeftOut as ShownLeftOut, NextRun, Notice, ProjectRow, Running, Size, State as RowState, Status,
    Storage, Updated,
};
use vre_bridge_web::{Frame, HISTORY_HREF};

use crate::activity::Activity;
use crate::bridge::{Active, State, VreBridge};
use crate::clock::{Clock as _, SystemClock};
use crate::empty::read_empty_record;
use crate::history::HistoryState;
use crate::ledger::{ProjectState, Status as LedgerStatus};
use crate::page_refresh::PageRefresh;
use crate::schedule::next_run;
use crate::shown_history::{self, ShownEntry};
use crate::space::Location;
use crate::withhold::spawn_blocking;

/// What the bridge's pages take from the composition root.
pub struct BridgeWeb {
    pub authenticator: Arc<dyn Authenticator>,
    pub directory: Arc<dyn Directory>,
    /// Unhashed in dev, content-hashed in release.
    pub css_href: String,
    /// The request's W3C `traceparent`, for the document's `<meta>`: the root owns the OTel
    /// context.
    pub traceparent: fn() -> Option<String>,
}

#[derive(Clone)]
pub(crate) struct WebState {
    bridge: State,
    history: HistoryState,
    web: Arc<BridgeWeb>,
    /// Whether the override routes are mounted.
    overrides: bool,
}

impl WebState {
    /// The bridge's clock, the system's for an inactive bridge: what the pages read the history
    /// as of.
    fn now(&self) -> DateTime<Utc> {
        match &self.bridge {
            State::Active(active) => active.clock.now(),
            State::Inactive(_) => SystemClock.now(),
        }
    }
}

type Route = (&'static str, MethodRouter<WebState>);

/// The bridge's routes, declared once: [`VreBridge::router`] folds them and
/// [`VreBridge::route_paths`] lists their paths. The override routes exist only with `overrides`
/// on. Every route takes [`Staff`]; one that changes state is `POST`.
fn routes(overrides: bool) -> Vec<Route> {
    let mut routes = vec![
        (STATUS_HREF, get(status)),
        (HISTORY_HREF, get(history)),
        (bridge_path!("/projects/{shortcode}/refresh"), post(refresh)),
    ];
    if overrides {
        routes.push((OVERRIDES_HREF, get(overrides_page).post(apply)));
        routes.push((CONFIRM_HREF, get(confirm)));
    }
    routes
}

/// The status page, where a `POST` redirects to.
const STATUS_HREF: &str = VRE_BRIDGE;

impl VreBridge {
    /// The bridge's pages over this bridge, active or not. Untraced and without CSRF: the root
    /// wraps them in its layers.
    pub fn router(&self, web: BridgeWeb) -> axum::Router {
        let state = WebState {
            bridge: self.state.clone(),
            history: self.history.clone(),
            web: Arc::new(web),
            overrides: self.overrides,
        };
        routes(self.overrides)
            .into_iter()
            .fold(axum::Router::new(), |router, (path, handlers)| router.route(path, handlers))
            .with_state(state)
    }

    /// The paths of this bridge's routes: the override routes only with its overrides on. A path
    /// may repeat.
    pub fn route_paths(&self) -> impl Iterator<Item = &'static str> {
        routes(self.overrides).into_iter().map(|(path, _)| path)
    }

    /// The paths of every route a bridge may serve, the override routes included, for the root's
    /// page-URL normalizer, which is built before any bridge. A path may repeat.
    pub fn every_route_path() -> impl Iterator<Item = &'static str> {
        routes(true).into_iter().map(|(path, _)| path)
    }
}

/// A live session whose account may see the bridge, or the request never reaches the handler.
///
/// No session redirects to sign in, back to the page for a `GET` and to the status page
/// otherwise, since a `POST`'s destination is a side effect; any other account gets the 403
/// page, logged by account id and groups, never by address.
pub(crate) struct Staff {
    principal: Principal,
    path: String,
}

impl FromRequestParts<WebState> for Staff {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, state: &WebState) -> Result<Self, Self::Rejection> {
        let cookies: Vec<&str> = parts.headers.get_all(COOKIE).iter().filter_map(|v| v.to_str().ok()).collect();
        let path = parts.uri.path().to_owned();
        let Some(principal) = state.web.authenticator.authenticate(&cookies, SystemTime::now()).await else {
            let next = if parts.method == Method::GET {
                safe_next(&path)
            } else {
                Some(STATUS_HREF)
            };
            return Err(Redirect::to(&login_url(next)).into_response());
        };
        let staff = Self { principal, path };
        if may_see_bridge(staff.principal.groups) {
            return Ok(staff);
        }
        Err(forbidden(state, &staff))
    }
}

/// The 403 for an account without the right it asks for, logged by account id and groups.
fn forbidden(state: &WebState, staff: &Staff) -> Response {
    info!(
        auth.subject = %staff.principal.account_id,
        auth.groups = %staff.principal.groups,
        "refused a VRE bridge page to an account outside staff"
    );
    let home = if has_editor_access(staff.principal.groups) {
        Home::PROJECTS
    } else {
        Home::START
    };
    render(state, staff, StatusCode::FORBIDDEN, |frame| {
        vre_bridge_web::forbidden(frame, home)
    })
}

/// A page for `staff` as a response: the one place a view becomes one.
fn render(state: &WebState, staff: &Staff, status: StatusCode, view: impl FnOnce(&Frame<'_>) -> Markup) -> Response {
    let traceparent = (state.web.traceparent)();
    let frame = Frame {
        traceparent: traceparent.as_deref(),
        css_href: &state.web.css_href,
        name: &staff.principal.display_name,
        path: &staff.path,
        editor_link: has_editor_access(staff.principal.groups),
        overrides: state.overrides && matches!(state.bridge, State::Active(_)),
    };
    (status, Html(view(&frame).into_string())).into_response()
}

/// `GET /vre-bridge?notice=<why>&project=<SC>`: the status page, or the inactive page with its
/// shown reason (200 either way). A `notice` it does not know shows nothing, and a `project`
/// that fails `is_shortcode` is never shown.
async fn status(
    Shared(state): Shared<WebState>,
    staff: Staff,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    let project = query.get("project").map(String::as_str).filter(|p| is_shortcode(p));
    let notice = match query.get("notice").map(String::as_str) {
        Some(n) if n == PageRefresh::LockHeld.as_str() => Some(Notice::LockHeld { project }),
        Some(n) if n == PageRefresh::NotAllowlisted.as_str() => Some(Notice::NotAllowlisted { project }),
        Some(n) if n == PageRefresh::NoSpace.as_str() => Some(Notice::NoSpace { project }),
        Some(n) if n == PageRefresh::Failed.as_str() => Some(Notice::Failed { project }),
        _ => None,
    };
    match &state.bridge {
        State::Active(active) => active_status(&state, &staff, active, notice).await,
        State::Inactive(why) => {
            let reason = why.shown();
            render(&state, &staff, StatusCode::OK, |frame| {
                vre_bridge_web::status::page(frame, Status::Inactive { reason: &reason })
            })
        }
    }
}

/// An active bridge's status page. It reads the tokens and the empty records, the shipped inputs of
/// the projects a skipped refresh at start left outdated, and lists the two subtree roots in
/// `spawn_blocking`, and samples the free space of `sync` and `media` as the sampler does; it takes
/// no lock, writes nothing to disk and walks no generation.
async fn active_status(state: &WebState, staff: &Staff, active: &Arc<Active>, notice: Option<Notice<'_>>) -> Response {
    let allowlist = active.allowlist();
    let entries = allowlist.entries();
    let shortcodes = allowlist.shortcodes();
    let subtrees = active.subtrees.clone();
    let records = EmptyRecords::beside(&active.settings.lock_file);
    let read = spawn_blocking(move || {
        let tokens: Vec<(TokenStatus, Option<EmptyRecord>)> = shortcodes
            .iter()
            .map(|shortcode| match subtrees.token_status(shortcode) {
                TokenStatus::Offline => (TokenStatus::Offline, read_empty_record(&subtrees, &records, shortcode)),
                online_or_unreadable => (online_or_unreadable, None),
            })
            .collect();
        (tokens, subtrees.pending_removal(&shortcodes))
    })
    .await;
    let (tokens, pending_removal) = read.unwrap_or_else(|join| {
        error!(panicked = join.is_panic(), "reading the projects' tokens did not finish");
        (vec![(TokenStatus::Unreadable, None); entries.len()], Vec::new())
    });
    active.sample_spaces(&[Location::Sync, Location::Media]).await;
    let storage = shown_storage(
        active.spaces.get(Location::Sync).flatten(),
        active.spaces.get(Location::Media).flatten(),
    );

    let now = active.clock.now();
    let activity = active.activity();
    let since = activity.since().map(|at| at.format("%H:%M").to_string()).unwrap_or_default();
    let (running, refreshing) = match &activity {
        Activity::Nightly { project, .. } => {
            let project = project.as_deref();
            (Some(Running::Nightly { since: &since, project }), project)
        }
        Activity::Start { project, .. } => {
            let project = project.as_deref();
            (Some(Running::Start { since: &since, project }), project)
        }
        Activity::Page { project, name, .. } => {
            (Some(Running::Page { since: &since, project, name }), Some(project.as_str()))
        }
        Activity::Idle => (None, None),
    };
    let (recent, left_out) = recent(state).await;
    let shown: Vec<ShownProject> = entries
        .iter()
        .zip(tokens)
        .map(|(entry, tokens)| ShownProject::new(entry, tokens, active.ledger.get(&entry.shortcode), &left_out, now))
        .collect();
    let projects: Vec<ProjectRow<'_>> = shown
        .iter()
        .map(|project| project.row(refreshing == Some(project.shortcode.as_str())))
        .collect();

    let next = shown_next_run(now, active.settings.nightly_at, active.time_zone);
    let next_run = next
        .as_ref()
        .map(|(utc, local)| NextRun { utc: utc.as_str(), local: local.as_str() });
    let recent_entries = recent.as_deref().map(shown_history::entries).map_err(|why| *why);
    let drift = ShownDrift::of(active);
    let skipped_at_start = active.outdated_since_skip(entries).await;
    render(state, staff, StatusCode::OK, |frame| {
        vre_bridge_web::status::page(
            frame,
            Status::Active {
                next_run,
                storage,
                running,
                notice,
                skipped_at_start: &skipped_at_start,
                projects: &projects,
                pending_removal: &pending_removal,
                history: recent_entries.as_deref().map_err(|why| *why),
                drift: drift.as_ref().map(ShownDrift::drift),
            },
        )
    })
}

/// `POST /vre-bridge/projects/{shortcode}/refresh`: starts the member's forced refresh of an
/// allowlisted project and answers 303 to the status page at once, which shows it running; a
/// refusal, or a refresh that could not start, adds the `notice` and the project. An inactive
/// bridge answers 303 to its page; a segment that is not a shortcode is the 404. Nothing starts but
/// on an active bridge.
async fn refresh(Shared(state): Shared<WebState>, staff: Staff, Path(shortcode): Path<String>) -> Response {
    if !is_shortcode(&shortcode) {
        return not_found(&state, &staff);
    }
    if !may_refresh(staff.principal.groups) {
        return forbidden(&state, &staff);
    }
    let result = match &state.bridge {
        State::Active(active) => active.page_refresh(&shortcode, &staff.principal).await,
        State::Inactive(_) => PageRefresh::Inactive,
    };
    info!(
        project = %shortcode,
        vre_bridge.trigger = "page",
        auth.subject = %staff.principal.account_id,
        vre_bridge.result = result.as_str(),
        "a refresh was asked for from the page"
    );
    // `shortcode` passed `is_shortcode`, so it needs no escaping in the URL.
    let to = match result {
        PageRefresh::LockHeld | PageRefresh::NotAllowlisted | PageRefresh::NoSpace | PageRefresh::Failed => {
            format!("{STATUS_HREF}?notice={}&project={shortcode}", result.as_str())
        }
        PageRefresh::Started | PageRefresh::Inactive => STATUS_HREF.to_owned(),
    };
    Redirect::to(&to).into_response()
}

/// How many entries the status page shows.
const RECENT: u32 = 5;

/// The latest [`RECENT`] entries with their members' names, or why there are none to show.
async fn recent(state: &WebState) -> (Result<Vec<ShownEntry>, NoHistory>, Vec<LeftOut>) {
    let history = match kept(&state.history) {
        Ok(history) => history,
        Err(why) => return (Err(why), Vec::new()),
    };
    let now = state.now();
    let read = spawn_blocking(move || (history.recent(now, RECENT), history.left_out())).await;
    let (events, left_out) = match read {
        Ok(read) => read,
        Err(join) => {
            error!(panicked = join.is_panic(), "reading the recent history did not finish");
            return (Err(NoHistory::Unavailable), Vec::new());
        }
    };
    let left_out = left_out.unwrap_or_else(|e| {
        error!(error = %e, "how much of each project is left out cannot be read");
        Vec::new()
    });
    let entries = match events {
        Ok(events) => Ok(shown_history::shown(state.web.directory.as_ref(), events).await),
        Err(e) => {
            error!(error = %e, "the recent history cannot be read");
            Err(NoHistory::Unavailable)
        }
    };
    (entries, left_out)
}

/// How many entries one History page shows.
const PER_PAGE: u32 = 50;

/// `GET /vre-bridge/history?project=<SC>&page=<n>`: the history, newest first, [`PER_PAGE`] at
/// a time, of one project when `project` is given; for an active and an inactive bridge alike.
/// A `project` that is not a shortcode, or a `page` that is not a number from 1, is the 404.
async fn history(
    Shared(state): Shared<WebState>,
    staff: Staff,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    let project = query.get("project").map(String::as_str).filter(|p| !p.is_empty());
    let page = query.get("page").map_or(Some(1), |n| n.parse::<u64>().ok().filter(|n| *n >= 1));
    let offset = page.and_then(|n| (n - 1).checked_mul(u64::from(PER_PAGE)));
    let (Some(page), Some(offset)) = (page, offset) else {
        return not_found(&state, &staff);
    };
    if project.is_some_and(|p| !is_shortcode(p)) {
        return not_found(&state, &staff);
    }
    let drift = match &state.bridge {
        State::Active(active) => ShownDrift::of(active),
        State::Inactive(_) => None,
    };
    let drift = drift.as_ref().map(ShownDrift::drift);
    let history = match kept(&state.history) {
        Ok(history) => history,
        Err(why) => return no_history(&state, &staff, project, why, drift),
    };
    let filter = project.map(str::to_owned);
    let now = state.now();
    let read = spawn_blocking(move || {
        let events = history.page(now, filter.as_deref(), offset, PER_PAGE + 1)?;
        Ok::<_, HistoryError>((events, history.projects(now)?))
    })
    .await;
    let (mut events, in_history) = match read {
        Ok(Ok(read)) => read,
        Ok(Err(e)) => {
            error!(error = %e, "the history cannot be read");
            return no_history(&state, &staff, project, NoHistory::Unavailable, drift);
        }
        Err(join) => {
            error!(panicked = join.is_panic(), "reading the history did not finish");
            return no_history(&state, &staff, project, NoHistory::Unavailable, drift);
        }
    };
    let has_older = events.len() > PER_PAGE as usize;
    events.truncate(PER_PAGE as usize);
    // `project` passed `is_shortcode`, so it needs no escaping in the URL.
    let older = has_older.then(|| match project {
        Some(project) => format!("{HISTORY_HREF}?project={project}&page={}", page + 1),
        None => format!("{HISTORY_HREF}?page={}", page + 1),
    });
    let mut projects: BTreeSet<String> = in_history.into_iter().collect();
    if let State::Active(active) = &state.bridge {
        projects.extend(active.allowlist().shortcodes());
    }
    projects.extend(project.map(str::to_owned));
    let projects: Vec<String> = projects.into_iter().collect();
    let shown = shown_history::shown(state.web.directory.as_ref(), events).await;
    let entries = shown_history::entries(&shown);
    let listing = Listing {
        projects: &projects,
        entries: &entries,
        older: older.as_deref(),
    };
    render(&state, &staff, StatusCode::OK, |frame| {
        vre_bridge_web::history::page(frame, project, Ok(listing), drift)
    })
}

/// The history's handle, or why a page shows none.
fn kept(history: &HistoryState) -> Result<History, NoHistory> {
    match history {
        HistoryState::Kept(history) => Ok(history.clone()),
        HistoryState::Unavailable => Err(NoHistory::Unavailable),
        HistoryState::NotKept => Err(NoHistory::NotKept),
    }
}

fn no_history(
    state: &WebState,
    staff: &Staff,
    project: Option<&str>,
    why: NoHistory,
    drift: Option<Drift<'_>>,
) -> Response {
    render(state, staff, StatusCode::OK, |frame| {
        vre_bridge_web::history::page(frame, project, Err(why), drift)
    })
}

/// The bridge's 404, its home link the account's: the editor for one with editor access, else
/// the bridge.
fn not_found(state: &WebState, staff: &Staff) -> Response {
    let home = if has_editor_access(staff.principal.groups) {
        Home::PROJECTS
    } else {
        Home::BRIDGE
    };
    render(state, staff, StatusCode::NOT_FOUND, |frame| {
        vre_bridge_web::not_found(frame, home)
    })
}

/// One allowlisted project as the page shows it, owned for the view's borrowed row.
struct ShownProject {
    shortcode: String,
    server: String,
    tokens: TokenStatus,
    empty: bool,
    last_refresh: Option<Outcome>,
    last_write: Option<ShownWrite>,
    size: Size,
    left_out: ShownLeftOut,
}

/// The last write: how long ago, its UTC minute and its RFC 3339 instant.
struct ShownWrite {
    ago_secs: u64,
    utc: String,
    datetime: String,
}

impl ShownProject {
    fn new(
        entry: &AllowlistEntry,
        (tokens, empty): (TokenStatus, Option<EmptyRecord>),
        ledger: Option<ProjectState>,
        left_out: &[LeftOut],
        now: DateTime<Utc>,
    ) -> Self {
        let online = ledger.and_then(|state| match state.status {
            LedgerStatus::Online { last_write, sizes } => Some((last_write, sizes)),
            LedgerStatus::Unknown | LedgerStatus::Offline => None,
        });
        // The tokens are read now and the ledger at the last report: a project the tokens show
        // offline shows no write and the size None, whatever the ledger still holds.
        let online = online.filter(|_| tokens != TokenStatus::Offline);
        let last_write = online.and_then(|(at, _)| {
            let at = DateTime::<Utc>::from_timestamp(i64::try_from(at).ok()?, 0)?;
            Some(ShownWrite {
                ago_secs: u64::try_from((now - at).num_seconds()).unwrap_or(0),
                utc: at.format("%Y-%m-%d %H:%M UTC").to_string(),
                datetime: at.format("%Y-%m-%dT%H:%M:%SZ").to_string(),
            })
        });
        let size = match (&tokens, online) {
            (TokenStatus::Offline, _) => Size::None,
            (_, Some((_, Some(sizes)))) => Size::Bytes(sizes.sync.saturating_add(sizes.media)),
            _ => Size::NotMeasured,
        };
        let left_out = match &tokens {
            TokenStatus::Offline => {
                empty
                    .as_ref()
                    .map_or(ShownLeftOut::NothingOnline, |record| ShownLeftOut::Counted {
                        resources: record.left_out_resources,
                        values: record.left_out_values,
                    })
            }
            TokenStatus::Unreadable => ShownLeftOut::NotKnown,
            TokenStatus::Online(generation) => left_out
                .iter()
                .find(|of| of.project == entry.shortcode && of.generation == generation.as_str())
                .map_or(ShownLeftOut::NotKnown, |of| ShownLeftOut::Counted {
                    resources: of.resources,
                    values: of.values,
                }),
        };
        Self {
            shortcode: entry.shortcode.clone(),
            server: entry.server.as_str().to_owned(),
            tokens,
            empty: empty.is_some(),
            last_refresh: ledger.and_then(|state| state.last_outcome),
            last_write,
            size,
            left_out,
        }
    }

    fn row(&self, refreshing: bool) -> ProjectRow<'_> {
        let state = if refreshing {
            RowState::Refreshing
        } else {
            match &self.tokens {
                TokenStatus::Online(_) => RowState::Online,
                TokenStatus::Offline if self.empty => RowState::Empty,
                TokenStatus::Offline => RowState::Offline,
                TokenStatus::Unreadable => RowState::Unreadable,
            }
        };
        let last_refresh = match self.last_refresh {
            Some(Outcome::Failed(why)) => Some(LastRefresh::Failed(why.as_str())),
            Some(Outcome::Refused(why)) => Some(LastRefresh::Refused(why.as_str())),
            _ => None,
        };
        ProjectRow {
            shortcode: &self.shortcode,
            server: &self.server,
            state,
            last_refresh,
            last_updated: self.last_write.as_ref().map(|write| Updated {
                ago_secs: write.ago_secs,
                utc: &write.utc,
                datetime: &write.datetime,
            }),
            size: self.size,
            left_out: self.left_out,
        }
    }
}

/// The next nightly run as the page shows it, by the schedule's own computation: in UTC, and the
/// configured time zone's time with its name.
fn shown_next_run(now: DateTime<Utc>, at: chrono::NaiveTime, time_zone: Tz) -> Option<(String, String)> {
    let next = next_run(now, at, time_zone)?;
    Some((
        next.format("%Y-%m-%d %H:%M").to_string(),
        format!("{} {}", next.with_timezone(&time_zone).format("%H:%M"), time_zone.name()),
    ))
}

/// The storage bar of `sync` and `media`: their one file system when device and size match, else
/// the one with the smaller free fraction (`sync` on a tie); unreadable when either is.
pub(crate) fn shown_storage(sync: Option<Space>, media: Option<Space>) -> Storage {
    let (Some(sync), Some(media)) = (sync, media) else {
        return Storage::Unreadable;
    };
    let one = sync.device == media.device && sync.total == media.total;
    let sync_fuller =
        u128::from(sync.free) * u128::from(media.total) <= u128::from(media.free) * u128::from(sync.total);
    let shown = if one || sync_fuller { sync } else { media };
    Storage::Used { used: shown.used(), total: shown.total }
}

/// Where a change that changes nothing returns to.
const UNCHANGED_HREF: &str = bridge_path!("/overrides?notice=unchanged");

/// The active bridge whose allowlist `staff` may override, or the answer instead: the 403
/// without the right, 303 to the status page for an inactive bridge, which has no overrides.
fn overridable<'s>(state: &'s WebState, staff: &Staff) -> Result<&'s Arc<Active>, Box<Response>> {
    if !may_override(staff.principal.groups) {
        return Err(Box::new(forbidden(state, staff)));
    }
    match &state.bridge {
        State::Active(active) => Ok(active),
        State::Inactive(_) => Err(Box::new(Redirect::to(STATUS_HREF).into_response())),
    }
}

/// `GET /vre-bridge/overrides?notice=unchanged`: the effective allowlist, its form and the
/// banner; it changes nothing.
async fn overrides_page(
    Shared(state): Shared<WebState>,
    staff: Staff,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    let active = match overridable(&state, &staff) {
        Ok(active) => active,
        Err(answer) => return *answer,
    };
    let unchanged = query.get("notice").is_some_and(|notice| notice == "unchanged");
    overrides_view(&state, &staff, active, StatusCode::OK, unchanged, None)
}

/// `GET /vre-bridge/overrides/confirm?action=add|remove|server&shortcode=…&server=…`: the
/// confirmation of a change the rules allow now; it changes nothing. The page's one form sends
/// `add`, which for a listed project is a move, or nothing with the server it has. A refusal
/// re-renders the Overrides page, 409; an action outside the set is the 404.
async fn confirm(
    Shared(state): Shared<WebState>,
    staff: Staff,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    let active = match overridable(&state, &staff) {
        Ok(active) => active,
        Err(answer) => return *answer,
    };
    let Some(delta) = delta_of(&query) else {
        return not_found(&state, &staff);
    };
    let delta = match delta {
        Delta::Add { shortcode, server } => match active.entry(&shortcode) {
            Some(entry) if entry.server.as_str() == server => return Redirect::to(UNCHANGED_HREF).into_response(),
            Some(_) => Delta::Server { shortcode, server },
            None => Delta::Add { shortcode, server },
        },
        delta => delta,
    };
    match active.check(&delta).await {
        Ok(Applied::Changed(_)) => {}
        Ok(Applied::Unchanged) => return Redirect::to(UNCHANGED_HREF).into_response(),
        Err(refusal) => {
            return overrides_view(&state, &staff, active, StatusCode::CONFLICT, false, Some((&refusal, &delta)));
        }
    }
    let environment = active.environment_server(delta.shortcode());
    let environment = environment.as_ref().map(ServerId::as_str);
    let confirmation = match &delta {
        Delta::Add { shortcode, server } => Confirmation::Add {
            shortcode,
            server,
            online: is_online(active, shortcode).await,
            environment,
        },
        Delta::Server { shortcode, server } => Confirmation::Move {
            shortcode,
            server,
            online: is_online(active, shortcode).await,
            environment,
        },
        Delta::Remove { shortcode } => Confirmation::Remove { shortcode },
    };
    render(&state, &staff, StatusCode::OK, |frame| {
        vre_bridge_web::overrides::confirm(frame, confirmation)
    })
}

/// `POST /vre-bridge/overrides` with `action`, `shortcode` and `server`: applies the change, as
/// the rules allow it now, and answers 303 to the Overrides page, with `?notice=unchanged` when
/// it changes nothing by then. A refusal re-renders the page, 409, at this URL.
async fn apply(
    Shared(state): Shared<WebState>,
    staff: Staff,
    form: Result<Form<HashMap<String, String>>, FormRejection>,
) -> Response {
    let active = match overridable(&state, &staff) {
        Ok(active) => active,
        Err(answer) => return *answer,
    };
    let fields = match form {
        Ok(Form(fields)) => fields,
        Err(rejection) => return rejection.into_response(),
    };
    let Some(delta) = delta_of(&fields) else {
        return not_found(&state, &staff);
    };
    match active.apply(&delta, &staff.principal).await {
        Ok(Applied::Changed(_)) => Redirect::to(OVERRIDES_HREF).into_response(),
        Ok(Applied::Unchanged) => Redirect::to(UNCHANGED_HREF).into_response(),
        Err(refusal) => overrides_view(&state, &staff, active, StatusCode::CONFLICT, false, Some((&refusal, &delta))),
    }
}

/// The change `fields` name: `action` `add`, `remove` or `server`, with `shortcode` and, but for
/// a removal, `server`, each trimmed; `None` for any other action. A missing field is empty,
/// which the rules refuse.
fn delta_of(fields: &HashMap<String, String>) -> Option<Delta> {
    let field = |name: &str| fields.get(name).map(|value| value.trim().to_owned()).unwrap_or_default();
    let shortcode = field("shortcode");
    match fields.get("action")?.as_str() {
        "add" => Some(Delta::Add { shortcode, server: field("server") }),
        "remove" => Some(Delta::Remove { shortcode }),
        "server" => Some(Delta::Server { shortcode, server: field("server") }),
        _ => None,
    }
}

/// Whether `shortcode` has something online, by its tokens, read in `spawn_blocking`.
async fn is_online(active: &Active, shortcode: &str) -> bool {
    let (subtrees, shortcode) = (active.subtrees.clone(), shortcode.to_owned());
    match spawn_blocking(move || subtrees.token_status(&shortcode)).await {
        Ok(tokens) => matches!(tokens, TokenStatus::Online(_)),
        Err(e) => {
            error!(error = %e, "a project's tokens cannot be read for an override's confirmation");
            false
        }
    }
}

/// The Overrides page over the effective allowlist now; after a refusal, its reason (the
/// `Refusal`'s text alone) and, for an add or a move, the form's values with the field at fault.
fn overrides_view(
    state: &WebState,
    staff: &Staff,
    active: &Active,
    status: StatusCode,
    unchanged: bool,
    refused: Option<(&Refusal, &Delta)>,
) -> Response {
    let (effective, overrides) = active.effective();
    let drift = ShownDrift::from_parts(active, &effective, &overrides);
    let differences = drift.as_ref().map_or(&[][..], |drift| &drift.differences[..]);
    let rows: Vec<Row<'_>> = effective
        .entries()
        .iter()
        .map(|entry| Row {
            shortcode: &entry.shortcode,
            server: entry.server.as_str(),
            change: differences.iter().find_map(|difference| match difference {
                Difference::Added { shortcode, .. } if *shortcode == entry.shortcode => Some(RowChange::Added),
                Difference::Moved { shortcode, from, .. } if *shortcode == entry.shortcode => {
                    Some(RowChange::Was(from.as_str()))
                }
                _ => None,
            }),
        })
        .collect();
    let configured = active.configured_servers();
    let servers: Vec<&str> = configured.iter().map(|server| server.id.as_str()).collect();
    let reason = refused.map(|(refusal, _)| refusal.to_string());
    let form = match refused {
        Some((refusal, Delta::Add { shortcode, server } | Delta::Server { shortcode, server })) => {
            AddForm { shortcode, server, at_fault: at_fault(refusal) }
        }
        _ => AddForm::default(),
    };
    let drift = drift.as_ref().map(ShownDrift::drift);
    render(state, staff, status, |frame| {
        vre_bridge_web::overrides::page(
            frame,
            OverridesPage {
                drift,
                rows: &rows,
                servers: &servers,
                unchanged,
                refusal: reason.as_deref(),
                form,
            },
        )
    })
}

/// The add-or-move form's field a refusal is about; none for one about the whole list.
fn at_fault(refusal: &Refusal) -> Option<Field> {
    match refusal {
        Refusal::Shortcode | Refusal::Listed { .. } | Refusal::NotListed { .. } => Some(Field::Project),
        Refusal::UnknownServer | Refusal::NoIiifBase { .. } => Some(Field::Server),
        Refusal::Empty => None,
    }
}

/// The drift banner's parts, owned for the view's borrowed [`Drift`].
struct ShownDrift {
    differences: Vec<Difference>,
    /// The effective allowlist as an `EDITOR_VRE_BRIDGE_ALLOWLIST` value.
    target: String,
}

impl ShownDrift {
    /// `None` while the effective allowlist is the environment's.
    fn of(active: &Active) -> Option<Self> {
        let (effective, overrides) = active.effective();
        Self::from_parts(active, &effective, &overrides)
    }

    fn from_parts(active: &Active, effective: &Allowlist, overrides: &Overrides) -> Option<Self> {
        if overrides.is_empty() {
            return None;
        }
        let target = effective
            .entries()
            .iter()
            .map(|entry| format!("{}={}", entry.shortcode, entry.server))
            .collect::<Vec<_>>()
            .join(",");
        Some(Self { differences: active.differences(overrides), target })
    }

    fn drift(&self) -> Drift<'_> {
        let differences = self
            .differences
            .iter()
            .map(|difference| match difference {
                Difference::Added { shortcode, server } => {
                    ShownDifference::Added { shortcode, server: server.as_str() }
                }
                Difference::Removed { shortcode } => ShownDifference::Removed { shortcode },
                Difference::Moved { shortcode, from, to } => {
                    ShownDifference::Moved { shortcode, from: from.as_str(), to: to.as_str() }
                }
            })
            .collect();
        Drift { differences, target: &self.target }
    }
}

#[cfg(test)]
mod tests {
    use deposit_shell::apps::VRE_BRIDGE;

    use crate::bridge::VreBridge;

    #[test]
    fn test_every_route_path_lies_under_the_bridges_base() {
        for path in VreBridge::every_route_path() {
            let rest = path.strip_prefix(VRE_BRIDGE);
            assert!(
                rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/')),
                "{path} is outside {VRE_BRIDGE}"
            );
        }
    }
}
