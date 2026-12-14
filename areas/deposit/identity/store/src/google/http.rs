use std::time::Duration;

use openidconnect::{HttpRequest, HttpResponse};

const TIMEOUT: Duration = Duration::from_secs(10);

const MAX_BODY: usize = 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub(crate) enum HttpError {
    #[error(transparent)]
    Transport(#[from] reqwest::Error),
    #[error("the response is larger than {MAX_BODY} bytes")]
    TooLarge,
}

pub(crate) fn client() -> reqwest::Result<reqwest::Client> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(TIMEOUT)
        .build()
}

pub(crate) async fn send(client: reqwest::Client, request: HttpRequest) -> Result<HttpResponse, HttpError> {
    let mut response = client.execute(reqwest::Request::try_from(request)?).await?;
    let mut builder = openidconnect::http::Response::builder().status(response.status());
    if let Some(headers) = builder.headers_mut() {
        headers.extend(response.headers().iter().map(|(name, value)| (name.clone(), value.clone())));
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if body.len() + chunk.len() > MAX_BODY {
            return Err(HttpError::TooLarge);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(builder.body(body).expect("status and headers come from a parsed response"))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    use axum::http::{header, StatusCode};
    use axum::routing::get;
    use axum::Router;

    use super::*;

    #[tokio::test]
    async fn test_send_returns_a_redirect_without_following_it() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let followed = Arc::new(AtomicUsize::new(0));
        let hits = followed.clone();
        let app = Router::new()
            .route("/start", get(|| async { (StatusCode::FOUND, [(header::LOCATION, "/target")]) }))
            .route(
                "/target",
                get(move || {
                    hits.fetch_add(1, Ordering::SeqCst);
                    async { "followed" }
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("a loopback port");
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await });

        let request = openidconnect::http::Request::builder()
            .uri(format!("http://{address}/start"))
            .body(Vec::new())
            .unwrap();
        let response = send(client().unwrap(), request).await.unwrap();

        assert_eq!(response.status(), StatusCode::FOUND);
        assert_eq!(response.headers()[header::LOCATION], "/target");
        assert_eq!(followed.load(Ordering::SeqCst), 0, "the redirect must not be followed");
    }

    #[tokio::test]
    async fn test_send_refuses_a_body_over_the_cap() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let app = Router::new().route("/big", get(|| async { vec![b'x'; MAX_BODY + 1] }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("a loopback port");
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await });

        let request = openidconnect::http::Request::builder()
            .uri(format!("http://{address}/big"))
            .body(Vec::new())
            .unwrap();
        assert!(matches!(send(client().unwrap(), request).await, Err(HttpError::TooLarge)));
    }
}
