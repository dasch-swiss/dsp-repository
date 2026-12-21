//! The projects' own files (a cover image), read once and served by lookup.
//!
//! A request is answered by looking its project segment and its path up as
//! strings. Neither is ever joined onto a directory, so no request can name a
//! file that discovery did not list under a project's `assets/` folder.

use std::collections::HashMap;
use std::sync::Arc;

use axum::body::Bytes;
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};

use crate::discovery::DiscoveredProject;
use crate::router::content_type;
use crate::static_files::{revalidated_by_tag, tag_of};

/// Sent with every asset, and with the SVG files of `static_files`. An SVG opened at its own URL is
/// a document of this origin: the policy keeps it usable as an image and lets no script in it run.
pub(crate) const ASSET_CSP: &str = "default-src 'none'; style-src 'unsafe-inline'; sandbox";

/// Every served project's asset files, by project id and then by the path a
/// `site.cover-image` value carries (`assets/cover.webp`, with the `assets/`
/// segment). Cheap to clone.
#[derive(Clone, Default)]
pub(crate) struct AssetInventory(Arc<HashMap<String, HashMap<String, Asset>>>);

struct Asset {
    body: Bytes,
    tag: String,
}

impl AssetInventory {
    /// Read the asset files of `projects` from disk.
    pub(crate) fn of(projects: &[DiscoveredProject]) -> Self {
        let by_project = projects
            .iter()
            .map(|project| {
                let files = project
                    .assets()
                    .into_iter()
                    .map(|(path, bytes)| {
                        let tag = tag_of(&bytes);
                        (path, Asset { body: Bytes::from(bytes), tag })
                    })
                    .collect();
                (project.id.clone(), files)
            })
            .collect();
        Self(Arc::new(by_project))
    }

    /// Answer `/{project_id}/_assets/{*path}`: the file, or 404 for anything
    /// that is not a key of the inventory.
    pub(crate) fn serve(&self, project_id: &str, path: &str, request: &HeaderMap) -> Response {
        match self.0.get(project_id).and_then(|files| files.get(path)) {
            Some(asset) => {
                let mut response = revalidated_by_tag(&asset.tag, asset.body.clone(), content_type(path), request);
                response
                    .headers_mut()
                    .insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(ASSET_CSP));
                response
            }
            None => StatusCode::NOT_FOUND.into_response(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::discovery::discover_sql_folders;
    use crate::tests::{config_for, fixture};

    fn fixture_assets() -> AssetInventory {
        AssetInventory::of(&discover_sql_folders(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/discovery"),
        ))
    }

    fn header_value(response: &Response, name: header::HeaderName) -> &str {
        response
            .headers()
            .get(name)
            .expect("the header is present")
            .to_str()
            .expect("the header is ASCII")
    }

    /// `uri` answered by CPE over the fixture projects: a project's files are
    /// routed under the project, so the route exists for a loaded project only.
    async fn get(uri: &str) -> (StatusCode, axum::http::HeaderMap) {
        let cpe = crate::Cpe::from_sql_folders(&config_for(&fixture()));
        let (status, headers, _) = crate::tests::get(&cpe, uri).await;
        (status, headers)
    }

    #[tokio::test]
    async fn serve_project_asset_returns_file_for_known_path() {
        let response = fixture_assets().serve("alpha", "assets/cover.webp", &HeaderMap::new());
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(header_value(&response, header::CONTENT_TYPE), "image/webp");
        assert_eq!(header_value(&response, header::X_CONTENT_TYPE_OPTIONS), "nosniff");
        assert_eq!(header_value(&response, header::CONTENT_SECURITY_POLICY), ASSET_CSP);

        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("response body is small and finite in tests");
        let on_disk = std::fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/discovery/alpha/assets/cover.webp"),
        )
        .expect("the fixture file is readable");
        assert_eq!(body.as_ref(), on_disk.as_slice());
    }

    /// The route half of the validator↔route agreement: a nested asset path
    /// is servable, which is why `DiscoveredProject::asset_files` walks
    /// `assets/` recursively. Change both together.
    #[test]
    fn serve_project_asset_returns_file_for_nested_path() {
        let response = fixture_assets().serve("alpha", "assets/covers/nested.webp", &HeaderMap::new());
        assert_eq!(response.status(), StatusCode::OK);
    }

    #[test]
    fn a_project_file_is_revalidated_with_an_etag() {
        let assets = fixture_assets();
        let response = assets.serve("alpha", "assets/cover.webp", &HeaderMap::new());
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(header_value(&response, header::CACHE_CONTROL), "no-cache");
        let etag = header_value(&response, header::ETAG).to_owned();

        let mut request = HeaderMap::new();
        request.insert(header::IF_NONE_MATCH, etag.parse().expect("an ETag is a header value"));
        let response = assets.serve("alpha", "assets/cover.webp", &request);
        assert_eq!(response.status(), StatusCode::NOT_MODIFIED);
        assert_eq!(header_value(&response, header::ETAG), etag);

        let other = assets.serve("alpha", "assets/covers/nested.webp", &request);
        assert_eq!(other.status(), StatusCode::OK);
    }

    #[test]
    fn serve_project_asset_returns_404_for_unknown_project() {
        let response = fixture_assets().serve("no-such-project", "assets/cover.webp", &HeaderMap::new());
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    #[test]
    fn serve_project_asset_returns_404_for_missing_file() {
        let response = fixture_assets().serve("alpha", "assets/nonexistent.webp", &HeaderMap::new());
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    #[test]
    fn serve_project_asset_rejects_path_traversal() {
        let assets = fixture_assets();
        for path in [
            "assets/../config.kdl",
            "../alpha/assets/cover.webp",
            "assets/./cover.webp",
        ] {
            assert_eq!(
                assets.serve("alpha", path, &HeaderMap::new()).status(),
                StatusCode::NOT_FOUND,
                "{path}"
            );
        }
    }

    /// `config.kdl` and `data.sql` are in the project folder and not under
    /// `assets/`, so the inventory does not hold them.
    #[test]
    fn serve_project_asset_never_reaches_non_asset_project_files() {
        let assets = fixture_assets();
        for path in ["config.kdl", "data.sql", "assets", ""] {
            assert_eq!(
                assets.serve("alpha", path, &HeaderMap::new()).status(),
                StatusCode::NOT_FOUND,
                "{path:?}"
            );
        }
    }

    #[tokio::test]
    async fn assets_route_serves_project_cover_image() {
        let (status, headers) = get("/alpha/_assets/assets/cover.webp").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(headers[header::CONTENT_TYPE], "image/webp");
        assert_eq!(headers[header::CONTENT_SECURITY_POLICY], ASSET_CSP);
        assert_eq!(headers[header::CACHE_CONTROL], "no-cache");
        assert!(headers.contains_key(header::ETAG));
    }

    /// A project's files are served under the project's own segment and at no other path.
    #[tokio::test]
    async fn the_assets_are_under_the_project_and_nowhere_else() {
        for uri in [
            "/_assets/alpha/assets/cover.webp",
            "/_assets/assets/cover.webp",
            "/delta/_assets/assets/cover.webp",
        ] {
            assert_eq!(get(uri).await.0, StatusCode::NOT_FOUND, "{uri}");
        }
    }

    /// The route decodes percent-escapes before the lookup, so each tail below
    /// reaches the inventory as `..`, a slash, a backslash, a NUL byte or an
    /// absolute path. None is a key. The first request shows that the route
    /// is reached at all.
    #[tokio::test]
    async fn assets_route_answers_404_to_every_tail_that_is_not_an_inventory_key() {
        assert_eq!(get("/alpha/_assets/assets/cover.webp").await.0, StatusCode::OK);
        for uri in [
            "/alpha/_assets/assets/../config.kdl",
            "/alpha/_assets/../alpha/config.kdl",
            "/alpha/_assets/../config.kdl",
            "/alpha/_assets/%2e%2e/alpha/assets/cover.webp",
            "/alpha/_assets/assets/%2e%2e/config.kdl",
            "/alpha/_assets/assets%2f..%2fconfig.kdl",
            "/alpha/_assets/..%2fconfig.kdl",
            "/alpha/_assets/assets%5c..%5cconfig.kdl",
            "/alpha/_assets/assets/..%5cconfig.kdl",
            "/alpha/_assets/assets/cover.webp%00",
            "/alpha/_assets/%00",
            "/alpha/_assets//etc/passwd",
            "/alpha/_assets/%2fetc%2fpasswd",
            "/alpha/_assets/config.kdl",
            "/%2e%2e/alpha/_assets/assets/cover.webp",
            "/..%2falpha/_assets/assets/cover.webp",
            "/no-such-project/_assets/assets/cover.webp",
            "/ALPHA/_assets/assets/cover.webp",
        ] {
            assert_eq!(get(uri).await.0, StatusCode::NOT_FOUND, "{uri}");
        }
    }
}
