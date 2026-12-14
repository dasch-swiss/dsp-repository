use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Form, Json, Router};
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use base64::Engine;
use openidconnect::core::{CoreJsonWebKey, CoreJsonWebKeySet, CoreJwsSigningAlgorithm, CoreRsaPrivateSigningKey};
use openidconnect::{JsonWebKeyId, PkceCodeChallenge, PkceCodeVerifier, PrivateSigningKey};
use serde::Deserialize;
use serde_json::json;

use super::GoogleOidc;

const TEST_ONLY_KEY_1: &str = include_str!("../../testdata/test-only-signing-key-1.pem");
const TEST_ONLY_KEY_2: &str = include_str!("../../testdata/test-only-signing-key-2.pem");

pub const CLIENT_ID: &str = "editor-test.apps.googleusercontent.com";
pub const CLIENT_SECRET: &str = "mock-client-secret";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signature {
    Valid,
    Forged,
    UnknownKeyId,
}

#[derive(Debug, Clone)]
pub struct Claims {
    pub email: Option<String>,
    pub email_verified: Option<bool>,
    pub hd: Option<String>,
    pub name: Option<String>,
    pub azp: Option<String>,
    pub aud: Option<String>,
    pub iss: Option<String>,
    pub nonce: Option<String>,
    pub expires_in: i64,
    pub signature: Signature,
}

impl Default for Claims {
    fn default() -> Self {
        Self {
            email: Some("ada@dasch.swiss".to_string()),
            email_verified: Some(true),
            hd: Some("dasch.swiss".to_string()),
            name: Some("Ada Lovelace".to_string()),
            azp: Some(CLIENT_ID.to_string()),
            aud: None,
            iss: None,
            nonce: None,
            expires_in: 300,
            signature: Signature::Valid,
        }
    }
}

#[derive(Clone)]
pub struct MockIssuer {
    inner: Arc<Inner>,
}

struct Inner {
    url: String,
    claims: Mutex<Claims>,
    keys: Mutex<Keys>,
    codes: Mutex<HashMap<String, Pending>>,
    fail_discovery: AtomicBool,
    fail_jwks: AtomicBool,
    fail_token: AtomicBool,
    refuse_grant: AtomicBool,
    discovery_hits: AtomicUsize,
    jwks_hits: AtomicUsize,
    token_hits: AtomicUsize,
}

struct Keys {
    current: CoreRsaPrivateSigningKey,
    current_id: String,
    other: CoreRsaPrivateSigningKey,
    published: Vec<CoreJsonWebKey>,
}

struct Pending {
    client_id: String,
    redirect_uri: String,
    nonce: Option<String>,
    challenge: Option<String>,
}

fn key(pem: &str, id: &str) -> CoreRsaPrivateSigningKey {
    CoreRsaPrivateSigningKey::from_pem(pem, Some(JsonWebKeyId::new(id.to_string()))).expect("a PKCS#1 test key")
}

impl MockIssuer {
    pub async fn start() -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("the mock issuer binds a loopback port");
        let address = listener.local_addr().expect("a bound listener has an address");
        let current = key(TEST_ONLY_KEY_1, "test-key-1");
        let published = vec![current.as_verification_key()];
        let issuer = Self {
            inner: Arc::new(Inner {
                url: format!("http://{address}"),
                claims: Mutex::new(Claims::default()),
                keys: Mutex::new(Keys {
                    current,
                    current_id: "test-key-1".to_string(),
                    other: key(TEST_ONLY_KEY_2, "test-key-2"),
                    published,
                }),
                codes: Mutex::new(HashMap::new()),
                fail_discovery: AtomicBool::new(false),
                fail_jwks: AtomicBool::new(false),
                fail_token: AtomicBool::new(false),
                refuse_grant: AtomicBool::new(false),
                discovery_hits: AtomicUsize::new(0),
                jwks_hits: AtomicUsize::new(0),
                token_hits: AtomicUsize::new(0),
            }),
        };
        let router = Router::new()
            .route("/.well-known/openid-configuration", get(discovery))
            .route("/jwks", get(jwks))
            .route("/authorize", get(authorize))
            .route("/token", post(token))
            .with_state(issuer.clone());
        tokio::spawn(async move { axum::serve(listener, router).await });
        issuer
    }

    pub fn url(&self) -> &str {
        &self.inner.url
    }

    pub fn adapter(&self, redirect_url: &str, retry_interval: Duration) -> GoogleOidc {
        GoogleOidc::build(self.url(), CLIENT_ID, CLIENT_SECRET, redirect_url, retry_interval)
            .expect("the mock's settings are valid")
    }

    pub fn set_claims(&self, claims: Claims) {
        *self.inner.claims.lock().unwrap() = claims;
    }

    pub fn rotate_key(&self) {
        let mut keys = self.inner.keys.lock().unwrap();
        let rotated = key(TEST_ONLY_KEY_2, "test-key-2");
        keys.published.push(rotated.as_verification_key());
        keys.other = std::mem::replace(&mut keys.current, rotated);
        keys.current_id = "test-key-2".to_string();
    }

    pub fn fail_discovery(&self, fail: bool) {
        self.inner.fail_discovery.store(fail, Ordering::SeqCst);
    }

    pub fn fail_jwks(&self, fail: bool) {
        self.inner.fail_jwks.store(fail, Ordering::SeqCst);
    }

    pub fn fail_token(&self, fail: bool) {
        self.inner.fail_token.store(fail, Ordering::SeqCst);
    }

    pub fn refuse_grant(&self, refuse: bool) {
        self.inner.refuse_grant.store(refuse, Ordering::SeqCst);
    }

    pub fn discovery_hits(&self) -> usize {
        self.inner.discovery_hits.load(Ordering::SeqCst)
    }

    pub fn jwks_hits(&self) -> usize {
        self.inner.jwks_hits.load(Ordering::SeqCst)
    }

    pub fn token_hits(&self) -> usize {
        self.inner.token_hits.load(Ordering::SeqCst)
    }
}

async fn discovery(State(issuer): State<MockIssuer>) -> Response {
    issuer.inner.discovery_hits.fetch_add(1, Ordering::SeqCst);
    if issuer.inner.fail_discovery.load(Ordering::SeqCst) {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let base = issuer.url();
    Json(json!({
        "issuer": base,
        "authorization_endpoint": format!("{base}/authorize"),
        "token_endpoint": format!("{base}/token"),
        "jwks_uri": format!("{base}/jwks"),
        "response_types_supported": ["code"],
        "subject_types_supported": ["public"],
        "id_token_signing_alg_values_supported": ["RS256"],
        "scopes_supported": ["openid", "email", "profile"],
        "token_endpoint_auth_methods_supported": ["client_secret_basic", "client_secret_post"],
        "code_challenge_methods_supported": ["S256"],
    }))
    .into_response()
}

async fn jwks(State(issuer): State<MockIssuer>) -> Response {
    issuer.inner.jwks_hits.fetch_add(1, Ordering::SeqCst);
    if issuer.inner.fail_jwks.load(Ordering::SeqCst) {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    Json(CoreJsonWebKeySet::new(issuer.inner.keys.lock().unwrap().published.clone())).into_response()
}

#[derive(Deserialize)]
struct AuthorizeQuery {
    client_id: String,
    redirect_uri: String,
    response_type: String,
    state: Option<String>,
    nonce: Option<String>,
    code_challenge: Option<String>,
    code_challenge_method: Option<String>,
}

async fn authorize(State(issuer): State<MockIssuer>, Query(query): Query<AuthorizeQuery>) -> Response {
    if query.response_type != "code" || query.client_id != CLIENT_ID {
        return StatusCode::BAD_REQUEST.into_response();
    }
    if query.code_challenge.is_some() && query.code_challenge_method.as_deref() != Some("S256") {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let code = uuid::Uuid::new_v4().to_string();
    let Ok(mut location) = openidconnect::url::Url::parse(&query.redirect_uri) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    location.query_pairs_mut().append_pair("code", &code);
    if let Some(state) = &query.state {
        location.query_pairs_mut().append_pair("state", state);
    }
    issuer.inner.codes.lock().unwrap().insert(
        code,
        Pending {
            client_id: query.client_id,
            redirect_uri: query.redirect_uri,
            nonce: query.nonce,
            challenge: query.code_challenge,
        },
    );
    (StatusCode::FOUND, [(header::LOCATION, location.to_string())]).into_response()
}

#[derive(Deserialize)]
struct TokenForm {
    grant_type: String,
    code: String,
    redirect_uri: Option<String>,
    code_verifier: Option<String>,
}

fn invalid(error: &'static str) -> Response {
    (StatusCode::BAD_REQUEST, Json(json!({ "error": error }))).into_response()
}

fn basic_credentials(headers: &HeaderMap) -> Option<(String, String)> {
    let encoded = headers.get(header::AUTHORIZATION)?.to_str().ok()?.strip_prefix("Basic ")?;
    let decoded = String::from_utf8(STANDARD.decode(encoded).ok()?).ok()?;
    let (id, secret) = decoded.split_once(':')?;
    Some((id.to_string(), secret.to_string()))
}

async fn token(State(issuer): State<MockIssuer>, headers: HeaderMap, Form(form): Form<TokenForm>) -> Response {
    issuer.inner.token_hits.fetch_add(1, Ordering::SeqCst);
    if issuer.inner.fail_token.load(Ordering::SeqCst) {
        return (StatusCode::INTERNAL_SERVER_ERROR, "token endpoint down").into_response();
    }
    if basic_credentials(&headers) != Some((CLIENT_ID.to_string(), CLIENT_SECRET.to_string())) {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "error": "invalid_client" }))).into_response();
    }
    if form.grant_type != "authorization_code" {
        return invalid("unsupported_grant_type");
    }
    let Some(pending) = issuer.inner.codes.lock().unwrap().remove(&form.code) else {
        return invalid("invalid_grant");
    };
    let verifier_matches = match (&pending.challenge, &form.code_verifier) {
        (Some(challenge), Some(verifier)) => {
            PkceCodeChallenge::from_code_verifier_sha256(&PkceCodeVerifier::new(verifier.clone())).as_str() == challenge
        }
        (None, _) => true,
        (Some(_), None) => false,
    };
    if issuer.inner.refuse_grant.load(Ordering::SeqCst)
        || pending.client_id != CLIENT_ID
        || form.redirect_uri.as_deref() != Some(pending.redirect_uri.as_str())
        || !verifier_matches
    {
        return invalid("invalid_grant");
    }
    Json(json!({
        "access_token": "mock-access-token",
        "token_type": "Bearer",
        "expires_in": 300,
        "id_token": issuer.id_token(pending.nonce),
    }))
    .into_response()
}

impl MockIssuer {
    fn id_token(&self, nonce: Option<String>) -> String {
        let claims = self.inner.claims.lock().unwrap().clone();
        let now = i64::try_from(SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs()).unwrap();
        let mut body = json!({
            "iss": claims.iss.as_deref().unwrap_or(self.url()),
            "sub": "1234567890",
            "aud": claims.aud.as_deref().unwrap_or(CLIENT_ID),
            "iat": now,
            "exp": now + claims.expires_in,
        });
        for (name, value) in [
            ("email", claims.email.map(serde_json::Value::from)),
            ("email_verified", claims.email_verified.map(serde_json::Value::from)),
            ("hd", claims.hd.map(serde_json::Value::from)),
            ("name", claims.name.map(serde_json::Value::from)),
            ("azp", claims.azp.map(serde_json::Value::from)),
            ("nonce", claims.nonce.or(nonce).map(serde_json::Value::from)),
        ] {
            if let Some(value) = value {
                body[name] = value;
            }
        }
        let keys = self.inner.keys.lock().unwrap();
        let (signer, key_id) = match claims.signature {
            Signature::Valid => (&keys.current, keys.current_id.as_str()),
            Signature::Forged => (&keys.other, keys.current_id.as_str()),
            Signature::UnknownKeyId => (&keys.current, "test-key-unknown"),
        };
        let header = json!({ "alg": "RS256", "typ": "JWT", "kid": key_id });
        let input = format!(
            "{}.{}",
            URL_SAFE_NO_PAD.encode(header.to_string()),
            URL_SAFE_NO_PAD.encode(body.to_string())
        );
        let signature = signer
            .sign(&CoreJwsSigningAlgorithm::RsaSsaPkcs1V15Sha256, input.as_bytes())
            .expect("a test key signs");
        format!("{input}.{}", URL_SAFE_NO_PAD.encode(signature))
    }
}
