use std::time::Duration;

use identity_core::google::{AuthCode, ExchangeError, GoogleClaims, GoogleSignIn, ProviderUnavailable};
use openidconnect::url::Url;

use super::mock::{Claims, MockIssuer, Signature, CLIENT_ID};
use super::{GoogleOidc, RETRY_INTERVAL};

const REDIRECT: &str = "http://127.0.0.1/login/google/callback";

async fn issuer() -> MockIssuer {
    let _ = rustls::crypto::ring::default_provider().install_default();
    MockIssuer::start().await
}

fn query_value(url: &Url, name: &str) -> Option<String> {
    url.query_pairs()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.into_owned())
}

async fn sign_in(adapter: &GoogleOidc) -> Result<GoogleClaims, ExchangeError> {
    let authorization = adapter.authorization().await.expect("the issuer is up");
    let response = super::http::client().unwrap().get(&authorization.url).send().await.unwrap();
    let location = Url::parse(response.headers()["location"].to_str().unwrap()).unwrap();
    assert_eq!(query_value(&location, "state").as_deref(), Some(authorization.state.secret()));
    let code = AuthCode::new(query_value(&location, "code").expect("the mock issues a code"));
    adapter.exchange(code, authorization.verifier, &authorization.nonce).await
}

#[tokio::test]
async fn test_exchange_returns_the_verified_claims() {
    let issuer = issuer().await;
    let adapter = issuer.adapter(REDIRECT, RETRY_INTERVAL);

    let claims = sign_in(&adapter).await.unwrap();

    assert_eq!(
        claims,
        GoogleClaims {
            email: Some("ada@dasch.swiss".to_string()),
            email_verified: Some(true),
            hd: Some("dasch.swiss".to_string()),
            name: Some("Ada Lovelace".to_string()),
        }
    );
}

#[tokio::test]
async fn test_authorization_asks_for_a_code_with_pkce_s256_and_a_nonce() {
    let issuer = issuer().await;
    let authorization = issuer.adapter(REDIRECT, RETRY_INTERVAL).authorization().await.unwrap();
    let url = Url::parse(&authorization.url).unwrap();

    assert_eq!(query_value(&url, "response_type").as_deref(), Some("code"));
    assert_eq!(query_value(&url, "client_id").as_deref(), Some(CLIENT_ID));
    assert_eq!(query_value(&url, "redirect_uri").as_deref(), Some(REDIRECT));
    assert_eq!(query_value(&url, "code_challenge_method").as_deref(), Some("S256"));
    assert_eq!(query_value(&url, "scope").as_deref(), Some("openid email profile"));
    assert_eq!(query_value(&url, "nonce").as_deref(), Some(authorization.nonce.secret()));
    assert!(query_value(&url, "code_challenge").is_some());
    assert_eq!(query_value(&url, "hd").as_deref(), Some("dasch.swiss"));
    assert_eq!(authorization.state.secret().len(), 43);
    assert_eq!(authorization.nonce.secret().len(), 43);
}

#[tokio::test]
async fn test_exchange_an_unverifiable_token_is_refused_with_no_claims() {
    let issuer = issuer().await;
    let adapter = issuer.adapter(REDIRECT, RETRY_INTERVAL);
    let cases = [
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
            "azp another client",
            Claims { azp: Some("another-client".to_string()), ..Claims::default() },
        ),
    ];
    for (case, claims) in cases {
        issuer.set_claims(claims);
        assert_eq!(sign_in(&adapter).await, Err(ExchangeError::Unverifiable), "{case}");
    }
    assert_eq!(
        issuer.jwks_hits(),
        1,
        "a token from a known key id causes no refetch, forged or not"
    );

    issuer.set_claims(Claims { azp: None, ..Claims::default() });
    assert!(sign_in(&adapter).await.is_ok(), "a token without azp is accepted");
}

#[tokio::test]
async fn test_exchange_a_refused_code_is_invalid_grant_and_a_failing_endpoint_unavailable() {
    let issuer = issuer().await;
    let adapter = issuer.adapter(REDIRECT, RETRY_INTERVAL);

    issuer.refuse_grant(true);
    assert_eq!(sign_in(&adapter).await, Err(ExchangeError::InvalidGrant));
    issuer.refuse_grant(false);

    issuer.fail_token(true);
    assert_eq!(sign_in(&adapter).await, Err(ExchangeError::Unavailable));
}

#[tokio::test]
async fn test_exchange_a_replayed_code_is_invalid_grant() {
    let issuer = issuer().await;
    let adapter = issuer.adapter(REDIRECT, RETRY_INTERVAL);
    let authorization = adapter.authorization().await.unwrap();
    let response = super::http::client().unwrap().get(&authorization.url).send().await.unwrap();
    let location = Url::parse(response.headers()["location"].to_str().unwrap()).unwrap();
    let code = query_value(&location, "code").unwrap();

    let first = adapter
        .exchange(
            AuthCode::new(code.clone()),
            authorization.verifier.clone(),
            &authorization.nonce,
        )
        .await;
    let second = adapter
        .exchange(AuthCode::new(code), authorization.verifier, &authorization.nonce)
        .await;

    assert!(first.is_ok());
    assert_eq!(second, Err(ExchangeError::InvalidGrant));
}

#[tokio::test]
async fn test_discovery_is_lazy_and_retried_at_most_once_per_interval() {
    let issuer = issuer().await;
    issuer.fail_discovery(true);
    let interval = Duration::from_millis(500);

    let adapter = issuer.adapter(REDIRECT, interval);
    assert_eq!(issuer.discovery_hits(), 0, "construction fetches nothing");

    assert_eq!(adapter.authorization().await.err(), Some(ProviderUnavailable));
    assert_eq!(issuer.discovery_hits(), 1);

    issuer.fail_discovery(false);
    assert_eq!(adapter.authorization().await.err(), Some(ProviderUnavailable));
    assert_eq!(issuer.discovery_hits(), 1, "a second call within the interval makes no request");

    tokio::time::sleep(interval + Duration::from_millis(100)).await;
    assert!(
        adapter.authorization().await.is_ok(),
        "after the interval, with the issuer up, it succeeds"
    );
    assert!(adapter.authorization().await.is_ok());
    assert_eq!(issuer.discovery_hits(), 2, "the metadata is kept once fetched");
}

#[tokio::test]
async fn test_concurrent_first_calls_share_one_discovery() {
    let issuer = issuer().await;
    let adapter = std::sync::Arc::new(issuer.adapter(REDIRECT, RETRY_INTERVAL));

    let handles: Vec<_> = (0..8)
        .map(|_| {
            let adapter = std::sync::Arc::clone(&adapter);
            tokio::spawn(async move { adapter.authorization().await.map(|_| ()) })
        })
        .collect();
    for handle in handles {
        assert_eq!(handle.await.unwrap(), Ok(()));
    }
    assert_eq!(issuer.discovery_hits(), 1);
}

#[tokio::test]
async fn test_discovery_cancelled_mid_fetch_does_not_hold_off_the_next_attempt() {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("a loopback port");
    let address = listener.local_addr().unwrap();
    let accepted = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counter = std::sync::Arc::clone(&accepted);
    tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((stream, _)) = listener.accept().await {
            counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            held.push(stream);
        }
    });
    let adapter = GoogleOidc::build(&format!("http://{address}"), CLIENT_ID, "secret", REDIRECT, RETRY_INTERVAL)
        .expect("valid settings");

    for attempt in 1..=2 {
        let cancelled = tokio::time::timeout(Duration::from_millis(300), adapter.authorization()).await;
        assert!(cancelled.is_err(), "attempt {attempt} hangs until cancelled");
        assert_eq!(accepted.load(std::sync::atomic::Ordering::SeqCst), attempt, "attempt {attempt}");
    }
}

#[tokio::test]
async fn test_google_constructs_without_reaching_google() {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let adapter = GoogleOidc::google(CLIENT_ID, "secret", REDIRECT);
    assert!(adapter.is_ok(), "{adapter:?}");
}

#[tokio::test]
async fn test_a_rotated_key_is_fetched_once_and_an_unknown_key_within_the_interval_is_not() {
    let issuer = issuer().await;
    let adapter = issuer.adapter(REDIRECT, RETRY_INTERVAL);
    sign_in(&adapter).await.unwrap();
    assert_eq!(issuer.jwks_hits(), 1, "discovery fetches the key set");

    issuer.rotate_key();
    assert!(
        sign_in(&adapter).await.is_ok(),
        "a token from the rotated key verifies after one refetch"
    );
    assert_eq!(issuer.jwks_hits(), 2);

    issuer.set_claims(Claims { signature: Signature::UnknownKeyId, ..Claims::default() });
    assert_eq!(sign_in(&adapter).await, Err(ExchangeError::Unverifiable));
    assert_eq!(
        issuer.jwks_hits(),
        2,
        "a second unknown key within the interval causes no refetch"
    );
}

#[tokio::test]
async fn test_concurrent_sign_ins_after_a_rotation_share_one_refetch() {
    let issuer = issuer().await;
    let adapter = std::sync::Arc::new(issuer.adapter(REDIRECT, RETRY_INTERVAL));
    sign_in(&adapter).await.unwrap();
    issuer.rotate_key();

    let handles: Vec<_> = (0..8)
        .map(|_| {
            let adapter = std::sync::Arc::clone(&adapter);
            tokio::spawn(async move { sign_in(&adapter).await })
        })
        .collect();
    for handle in handles {
        assert!(handle.await.unwrap().is_ok(), "no sign-in is refused while another refetches");
    }
    assert_eq!(issuer.jwks_hits(), 2, "one refetch serves them all");
}

#[tokio::test]
async fn test_a_failed_refetch_refuses_the_token_and_counts_against_the_interval() {
    let issuer = issuer().await;
    let adapter = issuer.adapter(REDIRECT, RETRY_INTERVAL);
    sign_in(&adapter).await.unwrap();
    issuer.rotate_key();
    issuer.fail_jwks(true);

    assert_eq!(sign_in(&adapter).await, Err(ExchangeError::Unverifiable));
    assert_eq!(issuer.jwks_hits(), 2);

    issuer.fail_jwks(false);
    assert_eq!(sign_in(&adapter).await, Err(ExchangeError::Unverifiable));
    assert_eq!(issuer.jwks_hits(), 2, "no second attempt within the interval");
}
