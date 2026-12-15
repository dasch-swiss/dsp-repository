//! The bridge's pages: [`VreBridge::router`], its route table and the [`Staff`] extractor. The
//! views are `vre-bridge-web`'s; who is asking comes through `vre-bridge-ports`.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::time::SystemTime;

use axum::extract::{FromRequestParts, Path, Query, State as Shared};
use axum::http::header::COOKIE;
use axum::http::request::Parts;
use axum::http::{Method, StatusCode};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post, MethodRouter};
use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use deposit_shell::sign_in::{login_url, safe_next};
use deposit_shell::view::Home;
use maud::Markup;
use shared_names::is_shortcode;
use tracing::{error, info};
use vre_bridge_core::{AllowlistEntry, Outcome};
use vre_bridge_ports::{has_editor_access, may_refresh, may_see_bridge, Authenticator, Directory, Principal};
use vre_bridge_store::history::History;
use vre_bridge_store::{Space, TokenStatus};
use vre_bridge_web::history::{Listing, NoHistory};
use vre_bridge_web::status::{
    LastRefresh, NextRun, Notice, ProjectRow, Running, Size, State as RowState, Status, Storage, Updated,
};
use vre_bridge_web::{Frame, HISTORY_HREF};

use crate::activity::Activity;
use crate::bridge::{Active, State, VreBridge};
use crate::clock::{Clock as _, SystemClock};
use crate::history::HistoryState;
use crate::ledger::{ProjectState, Status as LedgerStatus};
use crate::page_refresh::PageRefresh;
use crate::refresh::spawn_blocking;
use crate::schedule::next_run;
use crate::shown_history::{self, ShownEntry};
use crate::space::Location;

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
/// [`VreBridge::route_paths`] hands their paths to the root's page-URL normalizer. Every route
/// takes [`Staff`]; one that changes state is `POST`.
fn routes() -> Vec<Route> {
    vec![
        (STATUS_HREF, get(status)),
        (HISTORY_HREF, get(history)),
        ("/vre-bridge/projects/{shortcode}/refresh", post(refresh)),
    ]
}

/// The status page, where a `POST` redirects to.
const STATUS_HREF: &str = "/vre-bridge";

impl VreBridge {
    /// The bridge's pages over this bridge, active or not. Untraced and without CSRF: the root
    /// wraps them in its layers.
    pub fn router(&self, web: BridgeWeb) -> axum::Router {
        let state = WebState {
            bridge: self.state.clone(),
            history: self.history.clone(),
            web: Arc::new(web),
        };
        routes()
            .into_iter()
            .fold(axum::Router::new(), |router, (path, handlers)| router.route(path, handlers))
            .with_state(state)
    }

    /// The paths of the bridge's routes. A path may repeat.
    pub fn route_paths() -> impl Iterator<Item = &'static str> {
        routes().into_iter().map(|(path, _)| path)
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

/// An active bridge's status page. It reads the tokens and lists the two subtree roots in
/// `spawn_blocking`, and samples the free space of `sync` and `media` as the sampler does; it
/// takes no lock, writes nothing to disk and walks no generation. The rest comes from memory.
async fn active_status(state: &WebState, staff: &Staff, active: &Arc<Active>, notice: Option<Notice<'_>>) -> Response {
    let entries = active.settings.allowlist.entries().to_vec();
    let shortcodes: Vec<String> = entries.iter().map(|entry| entry.shortcode.clone()).collect();
    let subtrees = active.subtrees.clone();
    let read = spawn_blocking(move || {
        let tokens: Vec<TokenStatus> = shortcodes.iter().map(|shortcode| subtrees.token_status(shortcode)).collect();
        (tokens, subtrees.pending_removal(&shortcodes))
    })
    .await;
    let (tokens, pending_removal) = read.unwrap_or_else(|join| {
        error!(panicked = join.is_panic(), "reading the projects' tokens did not finish");
        (vec![TokenStatus::Unreadable; entries.len()], Vec::new())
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
        Activity::Page { project, name, .. } => {
            (Some(Running::Page { since: &since, project, name }), Some(project.as_str()))
        }
        Activity::Idle => (None, None),
    };
    let shown: Vec<ShownProject> = entries
        .iter()
        .zip(tokens)
        .map(|(entry, tokens)| ShownProject::new(entry, tokens, active.ledger.get(&entry.shortcode), now))
        .collect();
    let projects: Vec<ProjectRow<'_>> = shown
        .iter()
        .map(|project| project.row(refreshing == Some(project.shortcode.as_str())))
        .collect();

    let next = shown_next_run(now, active.settings.nightly_at, active.time_zone);
    let next_run = next
        .as_ref()
        .map(|(utc, local)| NextRun { utc: utc.as_str(), local: local.as_str() });
    let recent = recent(state).await;
    let recent_entries = recent.as_deref().map(shown_history::entries).map_err(|why| *why);
    render(state, staff, StatusCode::OK, |frame| {
        vre_bridge_web::status::page(
            frame,
            Status::Active {
                next_run,
                storage,
                running,
                notice,
                projects: &projects,
                pending_removal: &pending_removal,
                history: recent_entries.as_deref().map_err(|why| *why),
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
async fn recent(state: &WebState) -> Result<Vec<ShownEntry>, NoHistory> {
    let history = kept(&state.history)?;
    let now = state.now();
    let events = match spawn_blocking(move || history.recent(now, RECENT)).await {
        Ok(Ok(events)) => events,
        Ok(Err(e)) => {
            error!(error = %e, "the recent history cannot be read");
            return Err(NoHistory::Unavailable);
        }
        Err(join) => {
            error!(panicked = join.is_panic(), "reading the recent history did not finish");
            return Err(NoHistory::Unavailable);
        }
    };
    Ok(shown_history::shown(state.web.directory.as_ref(), events).await)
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
    let history = match kept(&state.history) {
        Ok(history) => history,
        Err(why) => return no_history(&state, &staff, project, why),
    };
    let filter = project.map(str::to_owned);
    let now = state.now();
    let read = spawn_blocking(move || {
        let events = history.page(now, filter.as_deref(), offset, PER_PAGE + 1)?;
        Ok::<_, vre_bridge_store::history::HistoryError>((events, history.projects(now)?))
    })
    .await;
    let (mut events, in_history) = match read {
        Ok(Ok(read)) => read,
        Ok(Err(e)) => {
            error!(error = %e, "the history cannot be read");
            return no_history(&state, &staff, project, NoHistory::Unavailable);
        }
        Err(join) => {
            error!(panicked = join.is_panic(), "reading the history did not finish");
            return no_history(&state, &staff, project, NoHistory::Unavailable);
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
        projects.extend(active.settings.allowlist.entries().iter().map(|e| e.shortcode.clone()));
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
        vre_bridge_web::history::page(frame, project, Ok(listing))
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

fn no_history(state: &WebState, staff: &Staff, project: Option<&str>, why: NoHistory) -> Response {
    render(state, staff, StatusCode::OK, |frame| {
        vre_bridge_web::history::page(frame, project, Err(why))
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
    last_refresh: Option<Outcome>,
    last_write: Option<ShownWrite>,
    size: Size,
}

/// The last write: how long ago, its UTC minute and its RFC 3339 instant.
struct ShownWrite {
    ago_secs: u64,
    utc: String,
    datetime: String,
}

impl ShownProject {
    fn new(entry: &AllowlistEntry, tokens: TokenStatus, ledger: Option<ProjectState>, now: DateTime<Utc>) -> Self {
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
        let size = match (tokens, online) {
            (TokenStatus::Offline, _) => Size::None,
            (_, Some((_, Some(sizes)))) => Size::Bytes(sizes.sync.saturating_add(sizes.media)),
            _ => Size::NotMeasured,
        };
        Self {
            shortcode: entry.shortcode.clone(),
            server: entry.server.as_str().to_owned(),
            tokens,
            last_refresh: ledger.and_then(|state| state.last_outcome),
            last_write,
            size,
        }
    }

    fn row(&self, refreshing: bool) -> ProjectRow<'_> {
        let state = if refreshing {
            RowState::Refreshing
        } else {
            match self.tokens {
                TokenStatus::Online => RowState::Online,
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
