use std::sync::Arc;

use axum::Router;
use identity_core::cookie::{LOGIN, SESSION};
use identity_core::repository::SessionRepository;
use identity_store::google::mock::{Claims, Signature, CLIENT_ID};
use identity_store::test_support::{find_user_by_email, seed_user, Faults, FaultyStore, UserRow};
use tower::ServiceExt;

use super::*;
use crate::fixtures::{
    body_string, capture_logs, cookie_set, get, google_state, google_state_over, location, post, test_app, test_state,
    with_cookie, GoogleFixture,
};

const MEMBER: &str = "ada@dasch.swiss";

async fn start_sign_in(app: &Router, next: Option<&str>, session: Option<&str>) -> Response {
    let uri = match next {
        Some(next) => format!("/login/google?next={next}"),
        None => "/login/google".to_string(),
    };
    let mut request = post(&uri, "");
    if let Some(session) = session {
        request = with_cookie(request, SESSION, session);
    }
    app.clone().oneshot(request).await.expect("the request should complete")
}

async fn at_google(authorization_url: &str) -> String {
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("a client builds");
    let response = client.get(authorization_url).send().await.expect("the mock issuer answers");
    let back = response.headers()["location"].to_str().expect("an ASCII Location").to_string();
    back.strip_prefix("http://127.0.0.1")
        .expect("the mock sends the browser to the registered callback")
        .to_string()
}

async fn callback(app: &Router, uri: &str, pre_auth: Option<&str>, session: Option<&str>) -> Response {
    let mut request = get(uri);
    if let Some(pre_auth) = pre_auth {
        request = with_cookie(request, GOOGLE, pre_auth);
    }
    if let Some(session) = session {
        request = with_cookie(request, SESSION, session);
    }
    let response = app.clone().oneshot(request).await.expect("the request should complete");
    assert_eq!(
        cookie_set(&response, GOOGLE).as_deref(),
        Some(""),
        "{uri}: pre-auth cookie not cleared"
    );
    assert_eq!(
        response.headers().get(REFERRER_POLICY).and_then(|v| v.to_str().ok()),
        Some("no-referrer"),
        "{uri}"
    );
    response
}

async fn at_callback(app: &Router, next: Option<&str>) -> (String, String) {
    let started = start_sign_in(app, next, None).await;
    assert_eq!(started.status(), StatusCode::SEE_OTHER, "start");
    let pre_auth = cookie_set(&started, GOOGLE).expect("start sets the pre-auth cookie");
    let uri = at_google(&location(&started).expect("start redirects")).await;
    (pre_auth, uri)
}

async fn sign_in(app: &Router, next: Option<&str>, session: Option<&str>) -> Response {
    let (pre_auth, uri) = at_callback(app, next).await;
    callback(app, &uri, Some(&pre_auth), session).await
}

async fn rows(fixture: &GoogleFixture) -> (i64, i64) {
    (
        fixture.store.count_rows("users").await,
        fixture.store.count_rows("sessions").await,
    )
}

fn query_value(url: &str, name: &str) -> Option<String> {
    reqwest::Url::parse(url)
        .expect("an absolute URL")
        .query_pairs()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.into_owned())
}

fn pre_auth(next: Option<&str>) -> PreAuth {
    PreAuth {
        state: CsrfState::new("c3RhdGU".to_string()),
        nonce: Nonce::new("bm9uY2U".to_string()),
        verifier: PkceVerifier::new("dmVyaWZpZXI-_".to_string()),
        next: next.map(str::to_owned),
    }
}

#[test]
fn test_pre_auth_round_trips_through_its_cookie_value() {
    for next in [None, Some("/editor/projects/0801"), Some("/editor/projects/a.b")] {
        let parsed: PreAuth = pre_auth(next).cookie_value().parse().unwrap();
        assert_eq!(parsed.state.secret(), "c3RhdGU");
        assert_eq!(parsed.nonce.secret(), "bm9uY2U");
        assert_eq!(parsed.verifier.secret(), "dmVyaWZpZXI-_");
        assert_eq!(parsed.next.as_deref(), next);
    }
}

#[test]
fn test_pre_auth_malformed_value_parses_as_none() {
    for value in ["", "a.b", "a.b.c", "a..c.", ".b.c.", "a.b.c=.", "a b.c.d.", "a.b.%41."] {
        assert_eq!(value.parse::<PreAuth>().ok().map(|_| ()), None, "{value}");
    }
}

#[test]
fn test_pre_auth_hostile_next_is_dropped() {
    for next in [
        "//evil.example",
        "https://evil.example",
        "/login",
        "/%2f%2fevil.example",
        "/a/../b",
    ] {
        let parsed: PreAuth = format!("a.b.c.{next}").parse().unwrap();
        assert_eq!(parsed.next, None, "{next}");
    }
}

#[tokio::test]
async fn test_middleware_moves_only_the_callback_query_into_the_extension() {
    use axum::body::Body;
    use axum::extract::{Extension, OriginalUri};
    use axum::routing::get;
    use tower::ServiceExt;

    async fn echo(uri: Uri, original: OriginalUri, query: Option<Extension<CallbackQuery>>) -> String {
        let query = query.map_or_else(|| "none".to_owned(), |Extension(query)| query.0);
        format!("{uri}|{}|{query}", original.0)
    }
    let app = axum::Router::new()
        .route(CALLBACK_PATH, get(echo))
        .route("/login", get(echo))
        .layer(axum::middleware::from_fn(keep_callback_query_out_of_spans));

    for (uri, expected) in [
        (
            "/login/google/callback?code=c0de&state=st4te",
            "/login/google/callback|/login/google/callback|code=c0de&state=st4te",
        ),
        ("/login/google/callback", "/login/google/callback|/login/google/callback|"),
        (
            "/login?next=/editor/projects",
            "/login?next=/editor/projects|/login?next=/editor/projects|none",
        ),
    ] {
        let request = axum::http::Request::builder().uri(uri).body(Body::empty()).unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        let body = axum::body::to_bytes(response.into_body(), 10_000).await.unwrap();
        assert_eq!(String::from_utf8_lossy(&body), expected, "{uri}");
    }
}

#[tokio::test]
async fn test_callback_without_the_query_middleware_refuses_and_names_it() {
    let fixture = google_state("google-no-middleware").await;
    let app = crate::routes::routes(true)
        .into_iter()
        .fold(axum::Router::new(), |router, (path, route)| router.route(path, route))
        .with_state(fixture.state.clone());
    let (logs, guard) = capture_logs();
    let (binding, uri) = at_callback(&test_app(&fixture.state), None).await;

    let response = callback(&app, &uri, Some(&binding), None).await;
    drop(guard);

    assert_refused(&fixture, response, StatusCode::BAD_REQUEST, Refusal::Expired, "no middleware").await;
    let logs = logs.lines().join("\n");
    assert!(logs.contains("keep_callback_query_out_of_spans"), "{logs}");
    assert!(logs.contains("error.type=callback_query_layer_missing"), "{logs}");
    assert_eq!(fixture.issuer.token_hits(), 0);
}

#[tokio::test]
async fn test_google_routes_without_configuration_answer_404_and_login_shows_no_link() {
    let (state, _) = test_state("google-unconfigured").await;
    let app = test_app(&state);

    let start = app.clone().oneshot(post("/login/google", "")).await.unwrap();
    assert_eq!(start.status(), StatusCode::NOT_FOUND);
    let back = app.clone().oneshot(get("/login/google")).await.unwrap();
    assert_eq!(back.status(), StatusCode::NOT_FOUND);
    let callback = app.clone().oneshot(get("/login/google/callback?code=x&state=y")).await.unwrap();
    assert_eq!(callback.status(), StatusCode::NOT_FOUND);
    let login = body_string(app.clone().oneshot(get("/login")).await.unwrap()).await;
    assert!(!login.contains("/login/google"), "{login}");
}

#[tokio::test]
async fn test_login_with_google_configured_offers_the_link_carrying_next() {
    let fixture = google_state("google-login-link").await;
    let app = test_app(&fixture.state);

    let login = body_string(app.oneshot(get("/login?next=/editor/projects/0801")).await.unwrap()).await;
    assert!(
        login.contains(r#"action="/login/google?next=/editor/projects/0801""#),
        "{login}"
    );
    assert!(login.contains("DaSCH member? Sign in with Google"), "{login}");
    assert_eq!(fixture.issuer.discovery_hits(), 0, "rendering the link reaches no issuer");
}

#[tokio::test]
async fn test_start_redirects_with_every_parameter_and_sets_the_pre_auth_cookie() {
    let fixture = google_state("google-start").await;
    let app = test_app(&fixture.state);

    let response = start_sign_in(&app, Some("/editor/projects/0801"), None).await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    let url = location(&response).unwrap();
    assert!(url.starts_with(&format!("{}/authorize?", fixture.issuer.url())), "{url}");
    for (name, value) in [
        ("response_type", "code"),
        ("client_id", CLIENT_ID),
        ("redirect_uri", crate::fixtures::GOOGLE_REDIRECT),
        ("scope", "openid email profile"),
        ("code_challenge_method", "S256"),
        ("hd", "dasch.swiss"),
    ] {
        assert_eq!(query_value(&url, name).as_deref(), Some(value), "{name}: {url}");
    }

    let set_cookie = response
        .headers()
        .get_all(SET_COOKIE)
        .iter()
        .map(|value| value.to_str().unwrap().to_string())
        .find(|value| value.starts_with("__Host-editor_google="))
        .expect("the pre-auth cookie");
    for attribute in ["Path=/", "Secure", "HttpOnly", "SameSite=Lax", "Max-Age=600"] {
        assert!(set_cookie.contains(attribute), "{attribute}: {set_cookie}");
    }
    assert!(!set_cookie.contains("Domain"), "{set_cookie}");

    let bound: PreAuth = cookie_set(&response, GOOGLE).unwrap().parse().unwrap();
    assert_eq!(query_value(&url, "state").as_deref(), Some(bound.state.secret()));
    assert_eq!(query_value(&url, "nonce").as_deref(), Some(bound.nonce.secret()));
    assert!(query_value(&url, "code_challenge").is_some(), "{url}");
    assert!(bound.verifier.secret().len() >= 43, "{bound:?}");
    assert_eq!(bound.next.as_deref(), Some("/editor/projects/0801"));

    let again: PreAuth = cookie_set(&start_sign_in(&app, None, None).await, GOOGLE)
        .unwrap()
        .parse()
        .unwrap();
    assert_ne!(again.state.secret(), bound.state.secret());
    assert_ne!(again.nonce.secret(), bound.nonce.secret());
    assert_ne!(again.verifier.secret(), bound.verifier.secret());
}

#[tokio::test]
async fn test_start_get_redirects_to_login() {
    let fixture = google_state("google-start-get").await;
    let response = test_app(&fixture.state).oneshot(get("/login/google")).await.unwrap();
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_eq!(location(&response).as_deref(), Some("/login"));
    assert_eq!(cookie_set(&response, GOOGLE), None);
}

#[tokio::test]
async fn test_start_with_the_issuer_unreachable_is_the_503_page() {
    let fixture = google_state("google-start-down").await;
    fixture.issuer.fail_discovery(true);
    let response = start_sign_in(&test_app(&fixture.state), None, None).await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(cookie_set(&response, GOOGLE), None);
    let body = body_string(response).await;
    assert!(body.contains("Sign-in with Google is not available right now."), "{body}");
}

#[tokio::test]
async fn test_callback_new_address_creates_one_staff_account_and_lands_on_the_root() {
    let fixture = google_state("google-new").await;
    let app = test_app(&fixture.state);

    let response = sign_in(&app, Some("/editor/projects/0801"), None).await;

    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        location(&response).as_deref(),
        Some("/"),
        "Staff lands on the root whatever next says"
    );
    assert!(cookie_set(&response, SESSION).is_some_and(|session| !session.is_empty()));
    let user = find_user_by_email(&fixture.store, MEMBER).await.expect("an account");
    assert_eq!((user.groups, user.name.as_str()), (vec!["staff"], "Ada Lovelace"));
    assert!(user.shortcodes.is_empty());
    assert_eq!(rows(&fixture).await, (1, 1));
}

#[tokio::test]
async fn test_callback_rdu_lands_on_next_as_rdu_whatever_the_claim_case() {
    let fixture = google_state("google-rdu").await;
    seed_user(&fixture.store, MEMBER, "Ada", "rdu", &[]).await;
    fixture.issuer.set_claims(Claims {
        email: Some("Ada@DaSCH.Swiss".to_string()),
        ..Claims::default()
    });
    let app = test_app(&fixture.state);

    let response = sign_in(&app, Some("/editor/projects/0801"), None).await;

    assert_eq!(location(&response).as_deref(), Some("/editor/projects/0801"));
    let user = find_user_by_email(&fixture.store, MEMBER).await.unwrap();
    assert_eq!(
        (user.groups, user.name.as_str()),
        (vec!["rdu"], "Ada"),
        "RDU is staff already, so nothing is added"
    );
    assert_eq!(rows(&fixture).await, (1, 1));
}

#[tokio::test]
async fn test_callback_lands_on_an_editor_page_and_on_a_path_without_the_base_as_carried() {
    // A carried path without `/editor` lands unchanged; the root's redirect takes it on.
    for next in ["/editor/review", "/projects/0801"] {
        let fixture = google_state("google-next").await;
        seed_user(&fixture.store, MEMBER, "Ada", "rdu", &[]).await;
        let app = test_app(&fixture.state);

        let response = sign_in(&app, Some(next), None).await;

        assert_eq!(response.status(), StatusCode::SEE_OTHER, "{next}");
        assert_eq!(location(&response).as_deref(), Some(next));
    }
}

#[tokio::test]
async fn test_callback_dasch_depositor_joins_staff_and_keeps_its_projects_and_next() {
    let fixture = google_state("google-depositor").await;
    let id = seed_user(&fixture.store, MEMBER, "A Depositor", "depositor", &["0801"]).await;
    let before = find_user_by_email(&fixture.store, MEMBER).await.unwrap();
    let app = test_app(&fixture.state);

    let response = sign_in(&app, Some("/editor/projects/0801"), None).await;

    assert_eq!(location(&response).as_deref(), Some("/editor/projects/0801"));
    let after = find_user_by_email(&fixture.store, MEMBER).await.unwrap();
    assert_eq!(after.groups, ["depositor", "staff"]);
    assert_eq!(UserRow { groups: before.groups.clone(), ..after.clone() }, before);
    assert_eq!(after.id, id);
    assert_eq!(rows(&fixture).await, (1, 1));
}

#[tokio::test]
async fn test_callback_session_lives_as_a_code_session_and_replaces_the_presented_one() {
    let fixture = google_state("google-session").await;
    let id = seed_user(&fixture.store, MEMBER, "Ada", "rdu", &[]).await;
    let old = crate::fixtures::a_session(&fixture.state, uuid::Uuid::parse_str(&id).unwrap()).await;
    let app = test_app(&fixture.state);

    let started = start_sign_in(&app, None, Some(&old)).await;
    let pre_auth = cookie_set(&started, GOOGLE).unwrap();
    let uri = at_google(&location(&started).unwrap()).await;
    let response = callback(&app, &uri, Some(&pre_auth), Some(&old)).await;

    let new = cookie_set(&response, SESSION).expect("a new session");
    assert_ne!(new, old);
    assert_eq!(SessionRepository::find(&*fixture.state.store, &old).await.unwrap(), None);
    let session = SessionRepository::find(&*fixture.state.store, &new).await.unwrap().unwrap();
    assert_eq!(
        std::time::Duration::try_from(session.expires_at.duration_since(session.created_at)).unwrap(),
        fixture.state.auth.session_absolute
    );
    let set_cookie = response
        .headers()
        .get_all(SET_COOKIE)
        .iter()
        .map(|value| value.to_str().unwrap().to_string())
        .find(|value| value.starts_with("__Host-editor_session="))
        .unwrap();
    assert!(
        set_cookie.contains(&format!("Max-Age={}", fixture.state.auth.session_absolute.as_secs())),
        "{set_cookie}"
    );
    assert_eq!(rows(&fixture).await, (1, 1));
}

#[tokio::test]
async fn test_callback_leaves_the_code_path_state_unchanged() {
    let fixture = google_state("google-code-state").await;
    let id = seed_user(&fixture.store, MEMBER, "Ada", "rdu", &[]).await;
    let app = test_app(&fixture.state);
    let issued = app.clone().oneshot(post("/login", "email=ada%40dasch.swiss")).await.unwrap();
    assert!(cookie_set(&issued, LOGIN).is_some());
    let now = Timestamp::now();
    identity_store::test_support::record_failed_login(
        &fixture.store,
        &id,
        now,
        now - jiff::SignedDuration::from_hours(1),
    )
    .await;
    let user_before = find_user_by_email(&fixture.store, MEMBER).await.unwrap();
    assert_eq!(user_before.failed_logins, 1);
    assert!(user_before.last_code_at.is_some());
    let codes = fixture.store.count_rows("login_codes").await;
    let sends = fixture.store.count_rows("mail_sends").await;
    assert_eq!((codes, sends), (1, 1));

    let response = sign_in(&app, None, None).await;

    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_eq!(find_user_by_email(&fixture.store, MEMBER).await.unwrap(), user_before);
    assert_eq!(fixture.store.count_rows("login_codes").await, codes);
    assert_eq!(fixture.store.count_rows("mail_sends").await, sends);
}

#[tokio::test]
async fn test_code_sign_in_works_with_the_issuer_unreachable() {
    let fixture = google_state("google-down-code").await;
    fixture.issuer.fail_discovery(true);
    seed_user(&fixture.store, "depositor@example.test", "A Depositor", "depositor", &[]).await;
    let app = test_app(&fixture.state);

    let issued = app
        .clone()
        .oneshot(post("/login", "email=depositor%40example.test"))
        .await
        .unwrap();
    let binding = cookie_set(&issued, LOGIN).unwrap();
    let code = fixture.mailer.last_code().expect("a code was sent");
    let response = app
        .clone()
        .oneshot(with_cookie(post("/login/code", &format!("code={code}")), LOGIN, &binding))
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert!(cookie_set(&response, SESSION).is_some_and(|session| !session.is_empty()));
    assert_eq!(fixture.issuer.discovery_hits(), 0, "the code path never asks Google");
}

async fn assert_refused(fixture: &GoogleFixture, response: Response, status: StatusCode, refusal: Refusal, case: &str) {
    assert_eq!(response.status(), status, "{case}");
    assert_eq!(cookie_set(&response, SESSION), None, "{case}");
    let body = body_string(response).await;
    assert!(body.contains(refusal.title()), "{case}: {body}");
    assert!(!body.contains(MEMBER), "{case}: {body}");
    assert_eq!(rows(fixture).await, (0, 0), "{case}");
}

#[tokio::test]
async fn test_callback_refused_claims_create_nothing_and_log_their_outcome() {
    let fixture = google_state("google-claims").await;
    let app = test_app(&fixture.state);
    let (logs, guard) = capture_logs();

    let gate = [
        ("hd absent", Claims { hd: None, ..Claims::default() }),
        ("hd other", Claims { hd: Some("example.org".to_string()), ..Claims::default() }),
        ("unverified", Claims { email_verified: Some(false), ..Claims::default() }),
        ("verification absent", Claims { email_verified: None, ..Claims::default() }),
        (
            "foreign domain",
            Claims {
                email: Some("ada@sub.dasch.swiss".to_string()),
                ..Claims::default()
            },
        ),
        ("no address", Claims { email: None, ..Claims::default() }),
    ];
    for (case, claims) in gate {
        fixture.issuer.set_claims(claims);
        let response = sign_in(&app, None, None).await;
        assert_refused(&fixture, response, StatusCode::FORBIDDEN, Refusal::NotMember, case).await;
    }

    let verification = [
        (
            "wrong aud",
            Claims { aud: Some("another-client".to_string()), ..Claims::default() },
        ),
        (
            "wrong iss",
            Claims {
                iss: Some("https://accounts.google.com".to_string()),
                ..Claims::default()
            },
        ),
        ("expired", Claims { expires_in: -600, ..Claims::default() }),
        ("bad signature", Claims { signature: Signature::Forged, ..Claims::default() }),
        (
            "nonce mismatch",
            Claims {
                nonce: Some("another-nonce".to_string()),
                ..Claims::default()
            },
        ),
        (
            "azp other",
            Claims { azp: Some("another-client".to_string()), ..Claims::default() },
        ),
    ];
    for (case, claims) in verification {
        fixture.issuer.set_claims(claims);
        let response = sign_in(&app, None, None).await;
        assert_refused(&fixture, response, StatusCode::BAD_REQUEST, Refusal::Expired, case).await;
    }

    drop(guard);
    let lines = logs.lines();
    let outcomes = |value: &str| {
        lines
            .iter()
            .filter(|line| line.contains(&format!("auth.outcome={value}")))
            .count()
    };
    assert_eq!(outcomes("domain_refused"), 6, "{lines:#?}");
    assert_eq!(outcomes("invalid_callback"), 6, "{lines:#?}");
    assert!(
        lines.iter().any(|line| line.contains("error.type=unverifiable_token")),
        "{lines:#?}"
    );
}

#[tokio::test]
async fn test_callback_unbound_or_mismatched_is_refused_as_expired() {
    let fixture = google_state("google-binding").await;
    let app = test_app(&fixture.state);

    let (_, uri) = at_callback(&app, None).await;
    let (other_binding, _) = at_callback(&app, None).await;
    let response = callback(&app, &uri, Some(&other_binding), None).await;
    assert_refused(&fixture, response, StatusCode::BAD_REQUEST, Refusal::Expired, "state mismatch").await;

    let (_, uri) = at_callback(&app, None).await;
    let response = callback(&app, &uri, None, None).await;
    assert_refused(&fixture, response, StatusCode::BAD_REQUEST, Refusal::Expired, "absent").await;

    let (_, uri) = at_callback(&app, None).await;
    let response = callback(&app, &uri, Some("not-a-binding"), None).await;
    assert_refused(&fixture, response, StatusCode::BAD_REQUEST, Refusal::Expired, "malformed").await;
    let (binding, _) = at_callback(&app, None).await;
    let response = callback(&app, CALLBACK_PATH, Some(&binding), None).await;
    assert_refused(&fixture, response, StatusCode::BAD_REQUEST, Refusal::Expired, "no query").await;

    assert_eq!(fixture.issuer.token_hits(), 0, "an unbound callback never spends the code");
}

#[tokio::test]
async fn test_callback_replayed_after_success_with_a_live_session_goes_home_and_writes_nothing() {
    let fixture = google_state("google-replay").await;
    let app = test_app(&fixture.state);
    let (pre_auth, uri) = at_callback(&app, None).await;
    let first = callback(&app, &uri, Some(&pre_auth), None).await;
    let session = cookie_set(&first, SESSION).unwrap();
    assert_eq!(rows(&fixture).await, (1, 1));

    let (logs, guard) = capture_logs();
    let again = callback(&app, &uri, None, Some(&session)).await;
    drop(guard);

    let logs = logs.lines().join("\n");
    assert!(logs.contains("auth.outcome=already_signed_in"), "{logs}");
    assert_eq!(again.status(), StatusCode::SEE_OTHER);
    assert_eq!(location(&again).as_deref(), Some("/"));
    assert_eq!(cookie_set(&again, SESSION), None);
    assert_eq!(rows(&fixture).await, (1, 1));
    assert_eq!(fixture.issuer.token_hits(), 1);
}

#[tokio::test]
async fn test_callback_provider_errors_get_their_pages_and_error_type() {
    let fixture = google_state("google-provider").await;
    let app = test_app(&fixture.state);
    let (logs, guard) = capture_logs();

    let (binding, _) = at_callback(&app, None).await;
    let state_value = binding.split('.').next().unwrap().to_string();
    let cancelled = callback(
        &app,
        &format!("{CALLBACK_PATH}?error=access_denied&state={state_value}"),
        Some(&binding),
        None,
    )
    .await;
    assert_refused(&fixture, cancelled, StatusCode::BAD_REQUEST, Refusal::Cancelled, "cancelled").await;
    let (binding, _) = at_callback(&app, None).await;
    let forged = callback(
        &app,
        &format!("{CALLBACK_PATH}?error=access_denied&state=forged"),
        Some(&binding),
        None,
    )
    .await;
    assert_refused(&fixture, forged, StatusCode::BAD_REQUEST, Refusal::Expired, "forged error").await;

    fixture.issuer.refuse_grant(true);
    let refused = sign_in(&app, None, None).await;
    assert_refused(&fixture, refused, StatusCode::BAD_REQUEST, Refusal::Expired, "invalid_grant").await;
    fixture.issuer.refuse_grant(false);

    fixture.issuer.fail_token(true);
    let down = sign_in(&app, None, None).await;
    assert_refused(
        &fixture,
        down,
        StatusCode::SERVICE_UNAVAILABLE,
        Refusal::Unavailable,
        "token 5xx",
    )
    .await;

    drop(guard);
    let lines = logs.lines();
    for expected in [
        "auth.outcome=cancelled",
        "error.type=invalid_grant",
        "auth.outcome=provider_unavailable",
        "error.type=provider_unavailable",
    ] {
        assert!(lines.iter().any(|line| line.contains(expected)), "{expected}: {lines:#?}");
    }
}

#[tokio::test]
async fn test_callback_store_failure_is_the_problem_page_with_no_session() {
    let fixture = google_state_over("google-store-fault", |store| {
        Arc::new(FaultyStore::new(
            store,
            Faults { find_or_create_staff: true, ..Faults::default() },
        ))
    })
    .await;
    let app = test_app(&fixture.state);
    let (logs, guard) = capture_logs();

    let response = sign_in(&app, None, None).await;
    drop(guard);

    let logs = logs.lines().join("\n");
    assert!(logs.contains("auth.outcome=store_failed"), "{logs}");
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(cookie_set(&response, SESSION), None);
    let body = body_string(response).await;
    assert!(body.contains("you are not signed in"), "{body}");
    assert_eq!(rows(&fixture).await, (0, 0));
}

#[tokio::test]
async fn test_hostile_next_never_reaches_location_through_the_form_or_the_cookie() {
    let fixture = google_state("google-next").await;
    seed_user(&fixture.store, MEMBER, "Ada", "rdu", &[]).await;
    let app = test_app(&fixture.state);

    for hostile in [
        "//evil.example",
        "https://evil.example",
        "/%2f%2fevil.example",
        "/login",
        "/a/../b",
        "/x?y=z",
    ] {
        let response = sign_in(&app, Some(hostile), None).await;
        assert_eq!(location(&response).as_deref(), Some("/"), "start form: {hostile}");
    }

    for hostile in [
        "//evil.example",
        "https:evil.example",
        "/%2f%2fevil.example",
        "/\\evil.example",
        "/login/code",
    ] {
        let (binding, uri) = at_callback(&app, None).await;
        let (bound, _) = binding.rsplit_once('.').unwrap();
        let altered = format!("{bound}.{hostile}");
        let response = callback(&app, &uri, Some(&altered), None).await;
        assert_eq!(response.status(), StatusCode::SEE_OTHER, "cookie: {hostile}");
        assert_eq!(location(&response).as_deref(), Some("/"), "cookie: {hostile}");
    }
}

#[tokio::test]
async fn test_callback_success_location_carries_nothing_from_the_query() {
    let fixture = google_state("google-location").await;
    seed_user(&fixture.store, MEMBER, "Ada", "rdu", &[]).await;
    let app = test_app(&fixture.state);
    let (binding, uri) = at_callback(&app, Some("/editor/projects/0801")).await;
    let uri = format!("{uri}&next=/editor/depositors&extra=1");

    let response = callback(&app, &uri, Some(&binding), None).await;

    assert_eq!(location(&response).as_deref(), Some("/editor/projects/0801"));
}

#[tokio::test]
async fn test_callback_get_without_a_matching_binding_creates_nothing() {
    let fixture = google_state("google-sr3").await;
    let app = test_app(&fixture.state);
    let (_, uri) = at_callback(&app, None).await;
    let (other, _) = at_callback(&app, None).await;

    for binding in [None, Some(other.as_str())] {
        let response = callback(&app, &uri, binding, None).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    }

    assert_eq!(rows(&fixture).await, (0, 0));
    assert_eq!(fixture.issuer.token_hits(), 0);
}

#[tokio::test]
async fn test_rate_limits_answer_429_without_writing_or_touching_the_pre_auth_cookie() {
    let fixture = google_state("google-limits").await;
    let app = test_app(&fixture.state);

    let mut last = None;
    for _ in 0..=crate::routes::ISSUE_BURST {
        last = Some(start_sign_in(&app, None, None).await);
    }
    let limited = last.unwrap();
    assert_eq!(limited.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(cookie_set(&limited, GOOGLE), None);

    let (binding, uri) = (String::from("a.b.c."), format!("{CALLBACK_PATH}?code=x&state=a"));
    let mut status = StatusCode::OK;
    let mut limited = None;
    for _ in 0..100 {
        let response = app.clone().oneshot(with_cookie(get(&uri), GOOGLE, &binding)).await.unwrap();
        status = response.status();
        if status == StatusCode::TOO_MANY_REQUESTS {
            limited = Some(response);
            break;
        }
    }
    let limited = limited.unwrap_or_else(|| panic!("the callback was never limited; last status {status}"));
    assert_eq!(cookie_set(&limited, GOOGLE), None);
    let body = body_string(limited).await;
    assert!(body.contains("Too Many Requests"), "{body}");
    assert_eq!(rows(&fixture).await, (0, 0));
}

#[tokio::test]
async fn test_no_address_or_secret_reaches_a_log_or_a_span_on_any_google_path() {
    let fixture = google_state("google-no-pii").await;
    seed_user(&fixture.store, "rdu@dasch.swiss", "Rdu Member", "rdu", &[]).await;
    seed_user(&fixture.store, "depositor@example.test", "A Depositor", "depositor", &[]).await;
    let app = test_app(&fixture.state);
    let mut lines = Vec::new();
    let mut secrets = Vec::new();

    for claims in [
        Claims::default(),
        Claims {
            email: Some("rdu@dasch.swiss".to_string()),
            ..Claims::default()
        },
        Claims { hd: None, ..Claims::default() },
        Claims {
            nonce: Some("another-nonce".to_string()),
            ..Claims::default()
        },
    ] {
        fixture.issuer.set_claims(claims);
        let (capture, guard) = capture_logs();
        let started = start_sign_in(&app, None, None).await;
        drop(guard);
        lines.extend(capture.lines());
        let binding = cookie_set(&started, GOOGLE).unwrap();
        let uri = at_google(&location(&started).unwrap()).await;
        let bound: PreAuth = binding.parse().unwrap();
        secrets.extend([
            bound.state.secret().to_string(),
            bound.nonce.secret().to_string(),
            bound.verifier.secret().to_string(),
            query_value(&format!("http://h{uri}"), "code").unwrap(),
        ]);
        let (capture, guard) = capture_logs();
        callback(&app, &uri, Some(&binding), None).await;
        drop(guard);
        lines.extend(capture.lines());
    }

    let (capture, guard) = capture_logs();
    let started = start_sign_in(&app, None, None).await;
    let binding = cookie_set(&started, GOOGLE).unwrap();
    let state_value = binding.split('.').next().unwrap().to_string();
    callback(
        &app,
        &format!("{CALLBACK_PATH}?error=access_denied&state={state_value}"),
        Some(&binding),
        None,
    )
    .await;
    callback(&app, &format!("{CALLBACK_PATH}?code=c0de-unbound&state=st4te"), None, None).await;
    drop(guard);
    lines.extend(capture.lines());
    secrets.push("c0de-unbound".to_string());
    fixture.issuer.fail_token(true);
    let (binding, uri) = at_callback(&app, None).await;
    let (capture, guard) = capture_logs();
    callback(&app, &uri, Some(&binding), None).await;
    drop(guard);
    lines.extend(capture.lines());

    let (capture, guard) = capture_logs();
    let issued = app
        .clone()
        .oneshot(post("/login", "email=depositor%40example.test"))
        .await
        .unwrap();
    let code = fixture.mailer.last_code().unwrap();
    app.clone()
        .oneshot(with_cookie(
            post("/login/code", &format!("code={code}")),
            LOGIN,
            &cookie_set(&issued, LOGIN).unwrap(),
        ))
        .await
        .unwrap();
    drop(guard);
    let code_lines = capture.lines();

    assert!(!lines.is_empty(), "the capture itself must be working");
    let rdu = find_user_by_email(&fixture.store, "rdu@dasch.swiss").await.unwrap();
    let staff = find_user_by_email(&fixture.store, MEMBER).await.unwrap();
    for subject in [&rdu.id, &staff.id] {
        assert!(
            lines.iter().any(|line| line.contains(&format!("auth.subject={subject}"))),
            "the account id is what correlates a sign-in: {lines:#?}"
        );
    }
    for outcome in [
        "signed_in",
        "account_created",
        "domain_refused",
        "cancelled",
        "provider_unavailable",
        "invalid_callback",
    ] {
        assert!(
            lines.iter().any(|line| line.contains(&format!("auth.outcome={outcome}"))),
            "{outcome}: {lines:#?}"
        );
    }
    assert!(
        lines
            .iter()
            .any(|line| line.starts_with("span callback") && line.contains("auth.method=google")),
        "{lines:#?}"
    );
    for name in ["span issue", "span verify"] {
        assert!(
            code_lines
                .iter()
                .any(|line| line.starts_with(name) && line.contains("auth.method=code")),
            "{name}: {code_lines:#?}"
        );
    }

    for line in &lines {
        let lowered = line.to_lowercase();
        for forbidden in ["ada@", "lovelace", "rdu@", "@dasch.swiss", "1234567890", "eyj"] {
            assert!(!lowered.contains(forbidden), "{forbidden} reached a log: {line}");
        }
        for secret in &secrets {
            assert!(!line.contains(secret.as_str()), "a secret reached a log: {line}");
        }
    }
}
