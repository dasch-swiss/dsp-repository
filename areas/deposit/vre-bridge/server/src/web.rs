//! The bridge's pages: [`VreBridge::router`], its route table and the [`Staff`] extractor. The
//! views are `vre-bridge-web`'s; who is asking comes through `vre-bridge-ports`.

use std::sync::Arc;
use std::time::SystemTime;

use axum::extract::{FromRequestParts, State as Shared};
use axum::http::header::COOKIE;
use axum::http::request::Parts;
use axum::http::{Method, StatusCode};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, MethodRouter};
use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use deposit_shell::sign_in::{login_url, safe_next};
use deposit_shell::view::Home;
use maud::Markup;
use tracing::info;
use vre_bridge_ports::{has_editor_access, may_see_bridge, Authenticator, Directory, Principal};
use vre_bridge_web::status::{NextRun, Status};
use vre_bridge_web::Frame;

use crate::bridge::{State, VreBridge};
use crate::schedule::next_run;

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
    web: Arc<BridgeWeb>,
}

type Route = (&'static str, MethodRouter<WebState>);

/// The bridge's routes, declared once: [`VreBridge::router`] folds them and
/// [`VreBridge::route_paths`] hands their paths to the root's page-URL normalizer. Every route
/// takes [`Staff`]; one that changes state is `POST`.
fn routes() -> Vec<Route> {
    vec![("/vre-bridge", get(status))]
}

impl VreBridge {
    /// The bridge's pages over this bridge, active or not. Untraced and without CSRF: the root
    /// wraps them in its layers.
    pub fn router(&self, web: BridgeWeb) -> axum::Router {
        let state = WebState { bridge: self.0.clone(), web: Arc::new(web) };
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
                Some("/vre-bridge")
            };
            return Err(Redirect::to(&login_url(next)).into_response());
        };
        let staff = Self { principal, path };
        if may_see_bridge(staff.principal.groups) {
            return Ok(staff);
        }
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
        Err(render(state, &staff, StatusCode::FORBIDDEN, |frame| {
            vre_bridge_web::forbidden(frame, home)
        }))
    }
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

/// `GET /vre-bridge`: the summary row, or the inactive page with its shown reason (200 either way).
async fn status(Shared(state): Shared<WebState>, staff: Staff) -> Response {
    match &state.bridge {
        State::Active(active) => {
            let shown = shown_next_run(active.clock.now(), active.settings.nightly_at, active.time_zone);
            let next_run = shown
                .as_ref()
                .map(|(utc, local)| NextRun { utc: utc.as_str(), local: local.as_str() });
            render(&state, &staff, StatusCode::OK, |frame| {
                vre_bridge_web::status::page(frame, Status::Active { next_run })
            })
        }
        State::Inactive(why) => {
            let reason = why.shown();
            render(&state, &staff, StatusCode::OK, |frame| {
                vre_bridge_web::status::page(frame, Status::Inactive { reason: &reason })
            })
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
