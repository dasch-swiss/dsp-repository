use std::str::FromStr;
use std::time::Duration;

use axum::extract::{Extension, OriginalUri, Request, State};
use axum::http::header::{REFERRER_POLICY, SET_COOKIE};
use axum::http::uri::PathAndQuery;
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri};
use axum::middleware::Next;
use axum::response::{IntoResponse, Redirect, Response};
use deposit_shell::sign_in::safe_next;
use deposit_shell::view::Home;
use identity_core::cookie::GOOGLE;
use identity_core::google::{admit, AuthCode, CsrfState, ExchangeError, Nonce, PkceVerifier};
use identity_core::repository::{Signed, UserRepository};
use identity_core::{secret, session};
use jiff::Timestamp;
use serde::Deserialize;
use tracing::field::Empty;

use super::cookie;
use super::guard::next_from;
use crate::pages::google::Refusal;
use crate::shell::IdentityState;

const PRE_AUTH_TTL: Duration = Duration::from_secs(10 * 60);

pub(crate) const CALLBACK_PATH: &str = "/login/google/callback";

#[derive(Clone)]
pub struct CallbackQuery(String);

impl CallbackQuery {
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

pub async fn keep_callback_query_out_of_spans(mut request: Request, next: Next) -> Response {
    if request.uri().path() != CALLBACK_PATH {
        return next.run(request).await;
    }
    let query = request.uri().query().unwrap_or_default().to_owned();
    let mut parts = request.uri().clone().into_parts();
    parts.path_and_query = Some(PathAndQuery::from_static(CALLBACK_PATH));
    let Ok(stripped) = Uri::from_parts(parts) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    request.extensions_mut().insert(OriginalUri(stripped.clone()));
    request.extensions_mut().insert(CallbackQuery(query));
    *request.uri_mut() = stripped;
    next.run(request).await
}

#[derive(Debug)]
pub(crate) struct PreAuth {
    pub(crate) state: CsrfState,
    pub(crate) nonce: Nonce,
    pub(crate) verifier: PkceVerifier,
    pub(crate) next: Option<String>,
}

impl PreAuth {
    pub(crate) fn cookie_value(&self) -> String {
        format!(
            "{}.{}.{}.{}",
            self.state.secret(),
            self.nonce.secret(),
            self.verifier.secret(),
            self.next.as_deref().unwrap_or("")
        )
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Malformed;

impl FromStr for PreAuth {
    type Err = Malformed;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let mut parts = value.splitn(4, '.');
        let mut secret = || {
            parts
                .next()
                .filter(|part| !part.is_empty())
                .filter(|part| part.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'))
                .map(str::to_owned)
                .ok_or(Malformed)
        };
        let (state, nonce, verifier) = (secret()?, secret()?, secret()?);
        let next = parts.next().ok_or(Malformed)?;
        Ok(Self {
            state: CsrfState::new(state),
            nonce: Nonce::new(nonce),
            verifier: PkceVerifier::new(verifier),
            next: safe_next(next).map(str::to_owned),
        })
    }
}

pub(crate) async fn start_form() -> Redirect {
    Redirect::to("/login")
}

#[tracing::instrument(
    skip_all,
    fields(
        otel.kind = "internal",
        otel.name = "auth google start",
        otel.status_code = Empty,
        auth.method = "google",
        auth.outcome = Empty,
        error.type = Empty,
    )
)]
pub(crate) async fn start(State(state): State<IdentityState>, uri: Uri) -> Response {
    let span = tracing::Span::current();
    let Some(google) = state.google.as_deref() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let authorization = match google.authorization().await {
        Ok(authorization) => authorization,
        Err(error) => {
            fault(&span, "provider_unavailable");
            tracing::warn!(error = %error, "could not start a Google sign-in");
            return refuse(&state, Refusal::Unavailable);
        }
    };
    let pre_auth = PreAuth {
        state: authorization.state,
        nonce: authorization.nonce,
        verifier: authorization.verifier,
        next: next_from(&uri).map(str::to_owned),
    };
    span.record("auth.outcome", "started");
    tracing::info!("started a Google sign-in");
    let mut response = Redirect::to(&authorization.url).into_response();
    response
        .headers_mut()
        .append(SET_COOKIE, cookie::set(GOOGLE, &pre_auth.cookie_value(), PRE_AUTH_TTL));
    response
}

#[derive(Deserialize)]
struct Params {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
}

#[tracing::instrument(
    skip_all,
    fields(
        otel.kind = "internal",
        otel.name = "auth google callback",
        otel.status_code = Empty,
        auth.method = "google",
        auth.outcome = Empty,
        auth.subject = Empty,
        error.type = Empty,
    )
)]
pub(crate) async fn callback(
    State(state): State<IdentityState>,
    headers: HeaderMap,
    query: Option<Extension<CallbackQuery>>,
) -> Response {
    let mut response = finish(&state, &headers, query.as_ref().map(|Extension(query)| query)).await;
    let response_headers = response.headers_mut();
    response_headers.append(SET_COOKIE, cookie::clear(GOOGLE));
    response_headers.insert(REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    response
}

async fn finish(state: &IdentityState, headers: &HeaderMap, query: Option<&CallbackQuery>) -> Response {
    let span = tracing::Span::current();
    let invalid = |reason: &'static str| {
        span.record("auth.outcome", "invalid_callback");
        span.record("error.type", reason);
        tracing::info!(reason, "refused a Google sign-in callback");
        refuse(state, Refusal::Expired)
    };
    let Some(google) = state.google.as_deref() else {
        return StatusCode::NOT_FOUND.into_response();
    };

    let Some(pre_auth) = cookie::read(headers, GOOGLE).and_then(|value| value.parse::<PreAuth>().ok()) else {
        let now = Timestamp::now();
        if session::current(&*state.store, &state.auth, &cookie::values(headers), now)
            .await
            .is_some()
        {
            span.record("auth.outcome", "already_signed_in");
            tracing::info!("a Google callback without a binding reached a live session");
            return Redirect::to("/").into_response();
        }
        return invalid("no_binding");
    };
    let Some(query) = query else {
        span.record("otel.status_code", "ERROR");
        tracing::error!(
            "the Google callback reached its handler without identity_web::keep_callback_query_out_of_spans \
             in front of it; deposit-server's router applies it outermost of the OTel layers"
        );
        return invalid("callback_query_layer_missing");
    };
    let Ok(params) = serde_urlencoded::from_str::<Params>(query.as_str()) else {
        return invalid("bad_query");
    };

    let state_matches = params
        .state
        .as_deref()
        .is_some_and(|presented| secret::code_matches(presented, pre_auth.state.secret()));
    if !state_matches {
        return invalid("state_mismatch");
    }
    if params.error.is_some() {
        span.record("auth.outcome", "cancelled");
        tracing::info!("Google returned an error instead of a code");
        return refuse(state, Refusal::Cancelled);
    }
    let Some(code) = params.code else {
        return invalid("no_code");
    };

    let claims = match google.exchange(AuthCode::new(code), pre_auth.verifier, &pre_auth.nonce).await {
        Ok(claims) => claims,
        Err(ExchangeError::InvalidGrant) => return invalid("invalid_grant"),
        Err(ExchangeError::Unverifiable) => return invalid("unverifiable_token"),
        Err(ExchangeError::Unavailable) => {
            fault(&span, "provider_unavailable");
            tracing::warn!("Google could not be reached to finish a sign-in");
            return refuse(state, Refusal::Unavailable);
        }
    };
    let Ok(admitted) = admit(&claims) else {
        span.record("auth.outcome", "domain_refused");
        tracing::info!("refused a Google account outside the DaSCH Workspace");
        return refuse(state, Refusal::NotMember);
    };

    let now = Timestamp::now();
    let (user, outcome) = match UserRepository::find_or_create_staff(&*state.store, &admitted, now).await {
        Ok(Signed::Existing(user)) => (user, "signed_in"),
        Ok(Signed::Created(user)) => (user, "account_created"),
        Err(error) => {
            fault(&span, "store_failed");
            tracing::error!(error = %error, "could not find or create the account for a Google sign-in");
            return problem(state);
        }
    };
    span.record("auth.subject", tracing::field::display(user.id));

    let session = match super::login::replace_session(state, headers, user.id, now).await {
        Ok(session) => session,
        Err(error) => {
            fault(&span, "store_failed");
            tracing::error!(error = %error, "could not create a session for a Google sign-in");
            return problem(state);
        }
    };
    span.record("auth.outcome", outcome);
    tracing::info!("signed in with Google");

    let destination = if !user.groups.holds_rights() {
        "/"
    } else {
        pre_auth.next.as_deref().and_then(safe_next).unwrap_or("/")
    };
    let mut response = Redirect::to(destination).into_response();
    response
        .headers_mut()
        .append(SET_COOKIE, super::login::session_cookie(state, &session));
    response
}

fn fault(span: &tracing::Span, outcome: &'static str) {
    span.record("auth.outcome", outcome);
    span.record("error.type", outcome);
    span.record("otel.status_code", "ERROR");
}

fn refuse(state: &IdentityState, refusal: Refusal) -> Response {
    let status = match refusal {
        Refusal::NotMember => StatusCode::FORBIDDEN,
        Refusal::Cancelled | Refusal::Expired => StatusCode::BAD_REQUEST,
        Refusal::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
    };
    crate::shell::render(state, refusal.title(), status, None, crate::pages::google::refused(refusal))
}

fn problem(state: &IdentityState) -> Response {
    crate::shell::render(
        state,
        "Sign-in failed — DaSCH Metadata Editor",
        StatusCode::INTERNAL_SERVER_ERROR,
        None,
        deposit_shell::pages::problem::unavailable(
            "The editor could not reach its database, so you are not signed in. Try again; if it keeps \
             happening, the service needs attention.",
            Home::START,
        ),
    )
}

#[cfg(test)]
#[path = "google_tests.rs"]
mod tests;
