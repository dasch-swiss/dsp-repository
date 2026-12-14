mod http;
#[cfg(feature = "test-support")]
pub mod mock;
#[cfg(test)]
mod tests;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use identity_core::google::{
    AuthCode, Authorization, CsrfState, ExchangeError, GoogleClaims, GoogleSignIn, Nonce, PkceVerifier,
    ProviderUnavailable, DASCH_DOMAIN,
};
use openidconnect::core::{
    CoreAuthenticationFlow, CoreClient, CoreErrorResponseType, CoreGenderClaim, CoreJsonWebKeySet,
    CoreJweContentEncryptionAlgorithm, CoreJwsSigningAlgorithm, CoreProviderMetadata,
};
use openidconnect::{
    AdditionalClaims, AuthorizationCode, ClaimsVerificationError, ClientId, ClientSecret, CsrfToken, IdToken,
    IssuerUrl, PkceCodeChallenge, PkceCodeVerifier, RedirectUrl, RequestTokenError, Scope, SignatureVerificationError,
    TokenResponse,
};
use serde::{Deserialize, Serialize};

const GOOGLE_ISSUER: &str = "https://accounts.google.com";

pub const RETRY_INTERVAL: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, Deserialize, Serialize)]
struct HostedDomain {
    hd: Option<String>,
}

impl AdditionalClaims for HostedDomain {}

type GoogleIdToken = IdToken<HostedDomain, CoreGenderClaim, CoreJweContentEncryptionAlgorithm, CoreJwsSigningAlgorithm>;

#[derive(Debug, thiserror::Error)]
pub enum GoogleSetupError {
    #[error("the redirect URL is not a URL")]
    RedirectUrl,
    #[error("the HTTP client could not be built: {0}")]
    Http(#[source] reqwest::Error),
}

struct Throttle {
    interval: Duration,
    last: Mutex<Option<Instant>>,
}

impl Throttle {
    fn new(interval: Duration) -> Self {
        Self { interval, last: Mutex::new(None) }
    }

    fn ready(&self) -> bool {
        let last = self.last.lock().expect("the throttle lock is never poisoned");
        !last.is_some_and(|at| at.elapsed() < self.interval)
    }

    fn record(&self) {
        *self.last.lock().expect("the throttle lock is never poisoned") = Some(Instant::now());
    }
}

pub struct GoogleOidc {
    issuer: IssuerUrl,
    client_id: ClientId,
    client_secret: ClientSecret,
    redirect: RedirectUrl,
    http: reqwest::Client,
    provider: tokio::sync::Mutex<Option<Arc<CoreProviderMetadata>>>,
    refetch: tokio::sync::Mutex<()>,
    discovery: Throttle,
    key_refetch: Throttle,
}

impl std::fmt::Debug for GoogleOidc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GoogleOidc")
            .field("issuer", &self.issuer.as_str())
            .finish_non_exhaustive()
    }
}

impl GoogleOidc {
    pub fn google(client_id: &str, client_secret: &str, redirect_url: &str) -> Result<Self, GoogleSetupError> {
        Self::build(GOOGLE_ISSUER, client_id, client_secret, redirect_url, RETRY_INTERVAL)
    }

    fn build(
        issuer: &str,
        client_id: &str,
        client_secret: &str,
        redirect_url: &str,
        retry_interval: Duration,
    ) -> Result<Self, GoogleSetupError> {
        Ok(Self {
            issuer: IssuerUrl::new(issuer.to_string()).expect("the issuer is a URL"),
            client_id: ClientId::new(client_id.to_string()),
            client_secret: ClientSecret::new(client_secret.to_string()),
            redirect: RedirectUrl::new(redirect_url.to_string()).map_err(|_| GoogleSetupError::RedirectUrl)?,
            http: http::client().map_err(GoogleSetupError::Http)?,
            provider: tokio::sync::Mutex::new(None),
            refetch: tokio::sync::Mutex::new(()),
            discovery: Throttle::new(retry_interval),
            key_refetch: Throttle::new(retry_interval),
        })
    }

    async fn provider(&self) -> Result<Arc<CoreProviderMetadata>, ProviderUnavailable> {
        let mut cached = self.provider.lock().await;
        if let Some(provider) = cached.as_ref() {
            return Ok(Arc::clone(provider));
        }
        if !self.discovery.ready() {
            return Err(ProviderUnavailable);
        }
        let http = |request| http::send(self.http.clone(), request);
        let metadata = CoreProviderMetadata::discover_async(self.issuer.clone(), &http)
            .await
            .map_err(|error| {
                self.discovery.record();
                tracing::warn!(error = %error, "Google discovery failed");
                ProviderUnavailable
            })?;
        let metadata = Arc::new(metadata);
        *cached = Some(Arc::clone(&metadata));
        Ok(metadata)
    }

    async fn refetch_keys(&self, seen: &Arc<CoreProviderMetadata>) -> Option<Arc<CoreProviderMetadata>> {
        let _one_at_a_time = self.refetch.lock().await;
        let current = self.provider.lock().await.clone()?;
        if !Arc::ptr_eq(&current, seen) {
            return Some(current);
        }
        if !self.key_refetch.ready() {
            return None;
        }
        let http = |request| http::send(self.http.clone(), request);
        let fetched = CoreJsonWebKeySet::fetch_async(current.jwks_uri(), &http).await;
        self.key_refetch.record();
        let keys = fetched
            .map_err(|error| tracing::warn!(error = %error, "Google key set refetch failed"))
            .ok()?;
        let refreshed = Arc::new((*current).clone().set_jwks(keys));
        *self.provider.lock().await = Some(Arc::clone(&refreshed));
        Some(refreshed)
    }

    fn client(
        &self,
        metadata: CoreProviderMetadata,
    ) -> CoreClient<
        openidconnect::EndpointSet,
        openidconnect::EndpointNotSet,
        openidconnect::EndpointNotSet,
        openidconnect::EndpointNotSet,
        openidconnect::EndpointMaybeSet,
        openidconnect::EndpointMaybeSet,
    > {
        CoreClient::from_provider_metadata(metadata, self.client_id.clone(), Some(self.client_secret.clone()))
            .set_redirect_uri(self.redirect.clone())
    }

    fn verify(
        &self,
        metadata: CoreProviderMetadata,
        token: &GoogleIdToken,
        nonce: &openidconnect::Nonce,
    ) -> Result<GoogleClaims, ClaimsVerificationError> {
        let client = self.client(metadata);
        let claims = token.claims(&client.id_token_verifier(), nonce)?;
        if claims
            .authorized_party()
            .is_some_and(|azp| azp.as_str() != self.client_id.as_str())
        {
            return Err(ClaimsVerificationError::InvalidAudience("azp is another client".to_string()));
        }
        Ok(GoogleClaims {
            email: claims.email().map(|email| email.as_str().to_string()),
            email_verified: claims.email_verified(),
            hd: claims.additional_claims().hd.clone(),
            name: claims
                .name()
                .and_then(|name| name.get(None))
                .map(|name| name.as_str().to_string()),
        })
    }
}

#[async_trait]
impl GoogleSignIn for GoogleOidc {
    async fn authorization(&self) -> Result<Authorization, ProviderUnavailable> {
        let client = self.client((*self.provider().await?).clone());
        let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
        let (url, state, nonce) = client
            .authorize_url(
                CoreAuthenticationFlow::AuthorizationCode,
                || CsrfToken::new_random_len(32),
                || openidconnect::Nonce::new_random_len(32),
            )
            .add_scope(Scope::new("email".to_string()))
            .add_scope(Scope::new("profile".to_string()))
            .add_extra_param("hd", DASCH_DOMAIN)
            .set_pkce_challenge(challenge)
            .url();
        Ok(Authorization {
            url: url.to_string(),
            state: CsrfState::new(state.into_secret()),
            nonce: Nonce::new(nonce.secret().clone()),
            verifier: PkceVerifier::new(verifier.into_secret()),
        })
    }

    async fn exchange(
        &self,
        code: AuthCode,
        verifier: PkceVerifier,
        nonce: &Nonce,
    ) -> Result<GoogleClaims, ExchangeError> {
        let provider = self
            .provider()
            .await
            .map_err(|ProviderUnavailable| ExchangeError::Unavailable)?;
        let client = self.client((*provider).clone());
        let http = |request| http::send(self.http.clone(), request);
        let response = client
            .exchange_code(AuthorizationCode::new(code.secret().to_string()))
            .map_err(|_| {
                tracing::warn!("Google's metadata names no token endpoint");
                ExchangeError::Unavailable
            })?
            .set_pkce_verifier(PkceCodeVerifier::new(verifier.secret().to_string()))
            .request_async(&http)
            .await
            .map_err(|error| match error {
                RequestTokenError::ServerResponse(response)
                    if *response.error() == CoreErrorResponseType::InvalidGrant =>
                {
                    ExchangeError::InvalidGrant
                }
                error => {
                    tracing::warn!(error = exchange_failure(&error), "Google token request failed");
                    ExchangeError::Unavailable
                }
            })?;
        let token: GoogleIdToken = response
            .id_token()
            .and_then(|token| token.to_string().parse().ok())
            .ok_or_else(|| {
                tracing::warn!("Google's token response holds no readable ID token");
                ExchangeError::Unverifiable
            })?;
        let nonce = openidconnect::Nonce::new(nonce.secret().to_string());

        let result = match self.verify((*provider).clone(), &token, &nonce) {
            Err(ClaimsVerificationError::SignatureVerification(SignatureVerificationError::NoMatchingKey)) => {
                match self.refetch_keys(&provider).await {
                    Some(refreshed) => self.verify((*refreshed).clone(), &token, &nonce),
                    None => Err(ClaimsVerificationError::SignatureVerification(
                        SignatureVerificationError::NoMatchingKey,
                    )),
                }
            }
            result => result,
        };
        result.map_err(|error| {
            tracing::warn!(error = verification_failure(&error), "Google ID token refused");
            ExchangeError::Unverifiable
        })
    }
}

fn exchange_failure<RE: std::error::Error + 'static, T: openidconnect::ErrorResponse + 'static>(
    error: &RequestTokenError<RE, T>,
) -> &'static str {
    match error {
        RequestTokenError::ServerResponse(_) => "error_response",
        RequestTokenError::Request(_) => "transport",
        RequestTokenError::Parse(..) => "unparsable_response",
        RequestTokenError::Other(_) => "other",
    }
}

fn verification_failure(error: &ClaimsVerificationError) -> &'static str {
    match error {
        ClaimsVerificationError::Expired(_) => "expired",
        ClaimsVerificationError::InvalidAudience(_) => "audience",
        ClaimsVerificationError::InvalidIssuer(_) => "issuer",
        ClaimsVerificationError::InvalidNonce(_) => "nonce",
        ClaimsVerificationError::SignatureVerification(SignatureVerificationError::NoMatchingKey) => "no_matching_key",
        ClaimsVerificationError::SignatureVerification(_) => "signature",
        _ => "other",
    }
}
